//! What a GOAT window does with apps, over HTTP:
//! - `POST /api/apps/rpc/{op}`: list, install, update, change, open and remove apps
//! - `GET /api/apps/files/{appId}/{path}`: one file of the bundle that runs
//! - `GET /api/apps/export/{appId}`: the app's code as a zip, without anything a person kept in it
//!
//! Only the person's window has the UI token every route needs, so no agent gives an app a permission here.
//! The frames of apps use the artifact routes and their own short-lived handles instead.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use goat2_contracts::goat_app::goat_app_mime;
use goat2_host_ports::apps::AppsHub;
use serde_json::Value;

use crate::api::{ErrorCode, SurfaceError};
use crate::http_common::{
    ErrorEnvelope, HttpAnswer, HttpSurfaceGuard, check_bearer_auth, error_json, finish_no_store,
    ok_json, preflight, read_bounded,
};
use crate::http_guard::HttpGuard;

/// A remix may carry a whole bundle as base64 text.
const MAX_BODY_BYTES: usize = 48 * 1024 * 1024;

#[derive(Clone)]
struct Routes {
    apps: Arc<AppsHub>,
    ui_token: String,
    http_guard: HttpGuard,
}

impl HttpSurfaceGuard for Routes {
    const ENVELOPE: ErrorEnvelope = ErrorEnvelope::Flat;
    fn http_guard(&self) -> Option<&HttpGuard> {
        Some(&self.http_guard)
    }
    fn ui_token(&self) -> Option<&str> {
        Some(&self.ui_token)
    }
}

/// No route at all on a host without apps.
pub fn router(apps: Option<Arc<AppsHub>>, ui_token: String, http_guard: HttpGuard) -> Router {
    let Some(apps) = apps else {
        return Router::new();
    };
    Router::new()
        .route("/api/apps/rpc/{op}", post(rpc).options(allow))
        .route("/api/apps/files/{app_id}/{*path}", get(file).options(allow))
        .route("/api/apps/export/{app_id}", get(export).options(allow))
        .with_state(Routes {
            apps,
            ui_token,
            http_guard,
        })
}

impl Routes {
    fn refused(&self, headers: &HeaderMap, error: &SurfaceError) -> Response {
        let status = match error.code {
            ErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
            ErrorCode::Conflict | ErrorCode::FailedPrecondition => StatusCode::CONFLICT,
            ErrorCode::Unavailable | ErrorCode::Timeout => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        error_json(self, headers, status, &error.reason, &error.message)
    }

    /// The bytes as a file of `mime`: never as a page of this origin.
    fn bytes(
        &self,
        headers: &HeaderMap,
        mime: &'static str,
        bytes: Result<Vec<u8>, Box<SurfaceError>>,
    ) -> Response {
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => return self.refused(headers, &error),
        };
        let mut response = bytes.into_response();
        let answer = response.headers_mut();
        answer.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
        answer.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox"),
        );
        finish_no_store(self, headers, response)
    }
}

async fn allow(State(routes): State<Routes>, headers: HeaderMap) -> Response {
    let methods = "GET, POST, OPTIONS";
    preflight(&routes, &headers, methods, "authorization, content-type")
}

async fn rpc(
    State(routes): State<Routes>,
    Path(op): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> HttpAnswer {
    check_bearer_auth(&routes, &headers)?;
    let body = read_bounded(&routes, &headers, body, MAX_BODY_BYTES).await?;
    // A request without parameters may leave the body out.
    let body = if body.is_empty() { "{}".into() } else { body };
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        let (status, message) = (StatusCode::BAD_REQUEST, "The body is not JSON.");
        let refused = error_json(&routes, &headers, status, "invalid_request", message);
        return Ok(refused);
    };
    // In a task of its own: a window that closes does not stop an install between two steps.
    let apps = routes.apps.clone();
    let done = tokio::spawn(async move { apps.rpc(&op, body).await }).await;
    let done = done.unwrap_or_else(|_| {
        let message = "The request stopped before it was done.";
        Err(Box::new(SurfaceError::new(
            ErrorCode::Internal,
            "internal",
            message,
            false,
        )))
    });
    Ok(match done {
        Ok(value) => ok_json(&routes, &headers, value),
        Err(error) => routes.refused(&headers, &error),
    })
}

async fn file(
    State(routes): State<Routes>,
    Path((app_id, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> HttpAnswer {
    check_bearer_auth(&routes, &headers)?;
    let mime = goat_app_mime(&path).unwrap_or("application/octet-stream");
    let bytes = routes.apps.file(app_id, path).await;
    Ok(routes.bytes(&headers, mime, bytes))
}

async fn export(
    State(routes): State<Routes>,
    Path(app_id): Path<String>,
    headers: HeaderMap,
) -> HttpAnswer {
    check_bearer_auth(&routes, &headers)?;
    let zip = routes.apps.export(app_id).await;
    Ok(routes.bytes(&headers, "application/zip", zip))
}
