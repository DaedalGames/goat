//! Authenticated local HTTP control route for `goat2 repl` (`POST /api/repl/run`).
//!
//! Routes CLI REPL invocations directly into the same sandboxed `ScreenSupervisor` (`goat_screen_run`)
//! engine used by agent turns — preserving QuickJS isolation, secret redaction, workspace upload
//! boundaries, and deterministic receipts without bypassing host permissions.

use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use goat2_contracts::{ThreadId, ThreadKind};
use goat2_host_kit::http_guard::HttpGuard;
use serde::Deserialize;
use serde_json::json;

use crate::api::WsHost;
use crate::control::fleet_http::cors_preflight_response;
use crate::control::redact_host_text;
use crate::core::Host;

mod response;
use response::{attach_no_store_headers, build_run_response, error_response};

/// Local control route path for REPL cell execution.
pub const REPL_RUN_PATH: &str = "/api/repl/run";
/// Maximum request body size (`64 KiB` source + JSON envelope).
const REPL_MAX_BODY_BYTES: usize = 128 * 1024;
/// Minimum allowed cell timeout (milliseconds).
pub const REPL_MIN_TIMEOUT_MS: u32 = 100;
/// Maximum allowed cell timeout (milliseconds).
pub const REPL_MAX_TIMEOUT_MS: u32 = 120_000;
/// Maximum length of a `sessionId` or `threadId` selector.
const MAX_IDENTIFIER_LEN: usize = 128;
/// Reserved lease-key prefix for ephemeral/named REPL sessions (never valid as a `threadId`).
const REPL_SESSION_PREFIX: &str = "repl-session:";
/// Hands-free delegation guidance returned when direct CLI REPL encounters a secret/auth wall.
pub const REPL_SECRET_DELEGATION_HINT: &str = "Direct CLI REPL runs without secret-vault access. Delegate sign-in, password autofill, or OTP/2FA to an authenticated GOAT 2 agent run first so it can authenticate autonomously via zero-exposure handle autofill; only surface a concrete blocker to the user if the authenticated agent hits an unrecoverable policy or hardware wall.";

#[derive(Clone)]
struct ReplControlState {
    host: Host,
    http_guard: HttpGuard,
}

/// RAII guard guaranteeing `Host::finish_cursor_run` runs when a REPL request completes, errors,
/// panics, or is cancelled mid-flight (HTTP client disconnect dropping the handler future).
struct ReplCursorRunGuard {
    host: Host,
    run_id: String,
}

impl Drop for ReplCursorRunGuard {
    fn drop(&mut self) {
        self.host.finish_cursor_run(&self.run_id);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplRunRequest {
    code: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u32>,
    #[serde(default)]
    reset: bool,
}

/// Validates a safe ASCII session/thread identifier (`[A-Za-z0-9._:-]{1,128}`, no `..`).
fn is_valid_identifier(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_IDENTIFIER_LEN
        && !raw.contains("..")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn bearer_authorized(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|presented| goat2_host_kit::util::token_eq(presented, expected))
}

async fn preflight(State(state): State<ReplControlState>, headers: HeaderMap) -> Response {
    let mut response = cors_preflight_response(
        &state.http_guard,
        &headers,
        "POST, OPTIONS",
        "authorization, content-type",
    );
    if response.status() == StatusCode::NO_CONTENT {
        attach_no_store_headers(&mut response);
    }
    response
}

async fn post_run(
    State(state): State<ReplControlState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let started = Instant::now();
    let bad = |st, code, msg: String| error_response(&state, &headers, st, code, msg, None, 0);
    let expected = WsHost::ui_token(&state.host);
    if !bearer_authorized(&headers, &expected) {
        return bad(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid host credential".into(),
        );
    }

    let bytes = match axum::body::to_bytes(body, REPL_MAX_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return bad(
                StatusCode::PAYLOAD_TOO_LARGE,
                "body_too_large",
                "REPL request body exceeds maximum size (128 KiB)".into(),
            );
        }
    };

    let req: ReplRunRequest = match serde_json::from_slice(&bytes) {
        Ok(req) => req,
        Err(err) => {
            return bad(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!(
                    "invalid JSON payload: {}",
                    redact_host_text(&state.host, &err.to_string())
                ),
            );
        }
    };

    if req.code.trim().is_empty() {
        return bad(
            StatusCode::BAD_REQUEST,
            "invalid_argument",
            "REPL code cannot be empty".into(),
        );
    }
    if req.code.len() > goat2_contracts::SCREEN_SOURCE_BYTES as usize {
        return bad(
            StatusCode::BAD_REQUEST,
            "source_limit_exceeded",
            "REPL source exceeds the 64 KiB limit".into(),
        );
    }

    if req.thread_id.is_some() && req.session_id.is_some() {
        return bad(
            StatusCode::BAD_REQUEST,
            "invalid_argument",
            "pass either threadId or sessionId, not both".into(),
        );
    }
    if let Some(tid) = req.thread_id.as_deref() {
        if !is_valid_identifier(tid) {
            return bad(
                StatusCode::BAD_REQUEST,
                "invalid_argument",
                "invalid threadId; expected ASCII letters, digits, '-', '_', '.', or ':'".into(),
            );
        }
        if tid.starts_with(REPL_SESSION_PREFIX) {
            return bad(
                StatusCode::BAD_REQUEST,
                "invalid_argument",
                "threadId cannot use the reserved 'repl-session:' prefix".into(),
            );
        }
    }
    if let Some(sid) = req.session_id.as_deref()
        && !is_valid_identifier(sid)
    {
        return bad(
            StatusCode::BAD_REQUEST,
            "invalid_argument",
            "invalid sessionId; expected ASCII letters, digits, '-', '_', '.', or ':'".into(),
        );
    }

    let timeout_ms = req
        .timeout_ms
        .unwrap_or(goat2_contracts::SCREEN_CELL_WALL_MS);
    if !(REPL_MIN_TIMEOUT_MS..=REPL_MAX_TIMEOUT_MS).contains(&timeout_ms) {
        return bad(
            StatusCode::BAD_REQUEST,
            "invalid_argument",
            format!("timeoutMs must be between {REPL_MIN_TIMEOUT_MS} and {REPL_MAX_TIMEOUT_MS} ms"),
        );
    }

    let (session_id, lease_key, upload_card) = if let Some(tid) = req.thread_id {
        let Some(card) = state.host.store().card(&ThreadId::from(tid.as_str())) else {
            return bad(
                StatusCode::NOT_FOUND,
                "thread_not_found",
                "specified threadId does not exist".into(),
            );
        };
        if card.kind != ThreadKind::User {
            return bad(
                StatusCode::FORBIDDEN,
                "unauthorized_thread",
                "REPL thread binding is restricted to user threads".into(),
            );
        }
        (tid.clone(), tid, Some(card))
    } else {
        let sid = req
            .session_id
            .unwrap_or_else(|| format!("repl-{}", uuid::Uuid::new_v4().simple()));
        let key = format!("{REPL_SESSION_PREFIX}{sid}");
        (sid, key, None)
    };

    if state.host.is_computer_use_emergency_stopped() {
        return error_response(
            &state,
            &headers,
            StatusCode::CONFLICT,
            "computer_use_emergency_stopped",
            "Computer use is halted by an emergency stop; resume computer use explicitly before running screen automation.",
            Some(&session_id),
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
    }

    let ticket = match state.host.screen_state().supervisor().admit(&lease_key) {
        Ok(ticket) => ticket,
        Err(err) => {
            return error_response(
                &state,
                &headers,
                StatusCode::CONFLICT,
                "screen_pending_limit",
                redact_host_text(&state.host, &err.to_string()),
                Some(&session_id),
                started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
        }
    };
    if state.host.is_computer_use_emergency_stopped() {
        return error_response(
            &state,
            &headers,
            StatusCode::CONFLICT,
            "computer_use_emergency_stopped",
            "Computer use is halted by an emergency stop; resume computer use explicitly before running screen automation.",
            Some(&session_id),
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
    }

    let opts = state.host.options();
    let home = crate::screen::upload_guard::resolve_host_home(opts.skills_home_dir.as_deref());
    let (cwd, scratch) = match upload_card.as_ref() {
        Some(card) => (
            crate::worktree::wiring::resolve_thread_cwd(card).await.ok(),
            crate::core::actor::resolve_thread_scratch_dir(
                card.workspace.as_ref(),
                "",
                home.as_deref(),
                &opts.data_dir,
            ),
        ),
        None => (None, None),
    };
    let upload_roots = crate::screen::upload_guard::resolve_for_thread(
        &lease_key,
        cwd.as_deref(),
        scratch.as_deref(),
        home.as_deref(),
        &opts.data_dir,
    );

    let landed_calls = ticket.landed_calls();
    let cell_actions = ticket.actions();
    let run_id = format!("repl-run-{}", uuid::Uuid::new_v4().simple());
    let cursor_run_guard = ReplCursorRunGuard {
        host: state.host.clone(),
        run_id: run_id.clone(),
    };
    let turn_id = format!("repl-turn-{}", uuid::Uuid::new_v4().simple());
    let cell_id = format!("cell-{}", uuid::Uuid::new_v4().simple());
    let limits = json!({ "cellWallMs": timeout_ms });
    let binding_hints = crate::screen::ScreenBindingHints::default();

    // Direct CLI REPL is strictly zero-vault: enforce `SecretVaultPolicy::Disabled` structurally
    // at the ScreenSupervisor / ScreenChild dispatch layer so secret-vault autofill APIs are
    // refused regardless of global `secret_requests` state or guest property obfuscation.
    let outcome = state
        .host
        .screen_state()
        .supervisor()
        .run_with_secret_policy(
            ticket,
            crate::screen::child::CellRequest {
                run_id: &run_id,
                turn_id: &turn_id,
                cell_id: &cell_id,
                code: &req.code,
                reset: req.reset,
                limits,
                wall_ms: u64::from(timeout_ms),
                mode: crate::screen::goat_port::CellMode::Screen,
                code_ctx: None,
                binding_hints: &binding_hints,
                upload_roots: &upload_roots,
                brain_deadline: None,
            },
            crate::screen::supervisor::SecretVaultPolicy::Disabled {
                next_step: REPL_SECRET_DELEGATION_HINT,
            },
        )
        .await;
    drop(cursor_run_guard);

    build_run_response(
        &state,
        &headers,
        session_id,
        cell_id,
        started,
        outcome,
        landed_calls,
        cell_actions,
    )
}

/// Mounts the authenticated local `POST /api/repl/run` endpoint.
pub fn router(host: Host, http_guard: HttpGuard) -> Router {
    Router::new()
        .route(REPL_RUN_PATH, post(post_run).options(preflight))
        .with_state(ReplControlState { host, http_guard })
}

#[cfg(test)]
mod tests;
