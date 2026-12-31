//! What a GOAT window does with apps, over HTTP:
//! - `POST /api/apps/rpc/{op}`: list, install, update, change, open and remove apps
//! - `GET /api/apps/files/{appId}/{path}`: one file of the bundle that runs
//! - `GET /api/apps/export/{appId}`: the app's code as a zip, without anything a person kept in it
//!
//! Only the person's window has the UI token every route needs, so no agent gives an app a permission here.
//! The frames of apps use the artifact routes and their own short-lived handles instead.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use goat2_contracts::goat_app::goat_app_mime;
use goat2_host_kit::http_guard::constant_time_token_eq;
use goat2_host_ports::api::{ErrorCode, SurfaceError};
use goat2_host_ports::apps::AppsHub;
use serde_json::{Value, json};

use crate::control::fleet_http::{attach_origin_cors, cors_preflight_response};
use crate::http_guard::HttpGuard;

/// A remix may carry a whole bundle as base64 text.
const MAX_BODY_BYTES: usize = 48 * 1024 * 1024;

#[derive(Clone)]
struct Routes {
    apps: Arc<AppsHub>,
    ui_token: String,
    http_guard: HttpGuard,
}

pub fn router(apps: Option<Arc<AppsHub>>, ui_token: String, http_guard: HttpGuard) -> Router {
    let Some(apps) = apps else {
        return Router::new();
    };
    Router::new()
        .route(
            "/api/apps/rpc/{op}",
            post(rpc)
                .options(allow)
                .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route("/api/apps/files/{app_id}/{*path}", get(file).options(allow))
        .route("/api/apps/export/{app_id}", get(export).options(allow))
        .with_state(Routes {
            apps,
            ui_token,
            http_guard,
        })
}

impl Routes {
    fn is_person(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| constant_time_token_eq(token.trim(), &self.ui_token))
    }

    fn unauthorized(&self, headers: &HeaderMap) -> Response {
        let body =
            json!({ "code": "unauthorized", "message": "The UI token is missing or wrong." });
        self.finish(
            headers,
            (StatusCode::UNAUTHORIZED, Json(body)).into_response(),
        )
    }

    fn refused(&self, headers: &HeaderMap, error: SurfaceError) -> Response {
        let status = match error.code {
            ErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
            ErrorCode::Conflict | ErrorCode::FailedPrecondition => StatusCode::CONFLICT,
            ErrorCode::Unavailable | ErrorCode::Timeout => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let body = json!({ "code": error.reason, "message": error.message });
        self.finish(headers, (status, Json(body)).into_response())
    }

    /// `bytes` as a download or a file of `mime`: never as a page of this origin.
    fn bytes(&self, headers: &HeaderMap, mime: &'static str, bytes: Vec<u8>) -> Response {
        let mut response = bytes.into_response();
        let policy = HeaderValue::from_static("default-src 'none'; sandbox");
        let answer = response.headers_mut();
        answer.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
        answer.insert(header::CONTENT_SECURITY_POLICY, policy);
        self.finish(headers, response)
    }

    fn finish(&self, headers: &HeaderMap, mut response: Response) -> Response {
        let answer = response.headers_mut();
        answer.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        answer.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        attach_origin_cors(&self.http_guard, headers, &mut response);
        response
    }
}

async fn allow(State(routes): State<Routes>, headers: HeaderMap) -> Response {
    cors_preflight_response(
        &routes.http_guard,
        &headers,
        "GET, POST, OPTIONS",
        "authorization, content-type",
    )
}

async fn rpc(
    State(routes): State<Routes>,
    Path(op): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !routes.is_person(&headers) {
        return routes.unauthorized(&headers);
    }
    let body = if body.is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_slice::<Value>(&body)
    };
    let Ok(body) = body else {
        let message = "The body is not JSON.";
        let error = SurfaceError::new(ErrorCode::InvalidRequest, "invalid_request", message, false);
        return routes.refused(&headers, error);
    };
    // In a task of its own: a window that closes does not stop an install between two steps.
    let apps = routes.apps.clone();
    let done = tokio::spawn(async move { apps.rpc(&op, body).await }).await;
    match done {
        Ok(Ok(value)) => routes.finish(&headers, Json(value).into_response()),
        Ok(Err(error)) => routes.refused(&headers, error),
        Err(_) => {
            let message = "The request stopped before it was done.";
            let error = SurfaceError::new(ErrorCode::Internal, "internal", message, false);
            routes.refused(&headers, error)
        }
    }
}

async fn file(
    State(routes): State<Routes>,
    Path((app_id, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !routes.is_person(&headers) {
        return routes.unauthorized(&headers);
    }
    let mime = goat_app_mime(&path).unwrap_or("application/octet-stream");
    match routes.apps.file(app_id, path).await {
        Ok(bytes) => routes.bytes(&headers, mime, bytes),
        Err(error) => routes.refused(&headers, error),
    }
}

async fn export(
    State(routes): State<Routes>,
    Path(app_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !routes.is_person(&headers) {
        return routes.unauthorized(&headers);
    }
    match routes.apps.export(app_id).await {
        Ok(zip) => routes.bytes(&headers, "application/zip", zip),
        Err(error) => routes.refused(&headers, error),
    }
}
