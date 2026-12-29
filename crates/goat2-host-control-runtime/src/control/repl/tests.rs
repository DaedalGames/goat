use axum::http::HeaderValue;
use goat2_contracts::{
    EngineConfig, FollowUpMode, ModelSelection, ProviderInstanceId, RuntimeMode, ThreadCreated,
};
use goat2_host_kit::http_guard::{HttpGuard, HttpGuardConfig};
use serde_json::{Value, json};

use super::*;

async fn spawn_test_server() -> (
    String,
    String,
    Host,
    tempfile::TempDir,
    tokio::task::JoinHandle<()>,
) {
    use std::sync::Arc;
    let _helper = crate::screen::test_support::ensure_helper();
    let dir = tempfile::tempdir().unwrap();
    let token = "repl-test-token-1234567890".to_owned();
    let store: Arc<dyn crate::store::ThreadStore> =
        Arc::new(crate::store::LaneAStore::open(dir.path()).unwrap().0);
    let opts = crate::core::HostOptions::new(
        dir.path().to_path_buf(),
        1,
        token.clone(),
        dir.path().to_string_lossy().into_owned(),
    );
    let fake = Arc::new(crate::engine::fake::FakeEngine::new(
        crate::engine::fake::FakeScript::default(),
    ));
    let stall = crate::stall::StallRecorder::open(dir.path()).unwrap();
    let host = Host::open(opts, store, fake, stall).unwrap();
    // Arm the global ScreenSupervisor with live SecretRequests (matching Host::start)
    // so tests prove per-run `SecretVaultPolicy::Disabled` overrides global vault state.
    if let Some(secrets) = host.secret_requests() {
        host.screen_state()
            .supervisor()
            .set_secret_requests(secrets.clone());
    }
    let guard = HttpGuard::new(HttpGuardConfig::for_server(None));
    let app = router(host.clone(), guard);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (
        format!("http://127.0.0.1:{}", addr.port()),
        token,
        host,
        dir,
        handle,
    )
}

fn seed_thread(host: &Host, id: &str, kind: ThreadKind, cwd: &str) {
    host.store()
        .create(
            &ThreadId::from(id),
            ThreadCreated {
                kind,
                title: format!("test-{id}"),
                capability_ceiling: None,
                project_id: None,
                bot_id: None,
                parent: None,
                launched_by: None,
                side_chat_of: None,
                forked_from: None,
                engine_ref: None,
                workspace: None,
                client_request_id: None,
                request_hash: None,
                engine: EngineConfig {
                    additional_workspace_roots: None,
                    interaction_mode: None,
                    provider_instance_id: ProviderInstanceId::new("codex"),
                    model_selection: ModelSelection {
                        instance_id: ProviderInstanceId::new("codex"),
                        model: "gpt-5".into(),
                        options: None,
                    },
                    runtime_mode: RuntimeMode::ApprovalRequired,
                    cwd: cwd.into(),
                },
                follow_up_mode: FollowUpMode::Steer,
                bot_work_kind: None,
                google_workspace_connectors: None,
            },
        )
        .unwrap();
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn repl_route_rejects_missing_or_wrong_bearer_token() {
    let (base, _token, _host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    let unauth = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .json(&json!({"code": "return 1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let wrong = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", "Bearer wrong-token")
        .json(&json!({"code": "return 1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    handle.abort();
}

#[tokio::test]
async fn repl_route_cors_preflight_enforces_exact_origin_allowlist() {
    let (base, _token, _host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    let rejected = client
        .request(reqwest::Method::OPTIONS, format!("{base}{REPL_RUN_PATH}"))
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    assert!(
        rejected
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );

    let allowed_origin = HttpGuardConfig::base(None, true)
        .allowed_origins
        .into_iter()
        .next()
        .expect("default allowed origin");
    let ok = client
        .request(reqwest::Method::OPTIONS, format!("{base}{REPL_RUN_PATH}"))
        .header("origin", &allowed_origin)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        ok.headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(allowed_origin.as_str())
    );
    assert_eq!(
        ok.headers().get("vary").and_then(|v| v.to_str().ok()),
        Some("Origin")
    );
    assert_eq!(
        ok.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        ok.headers().get("pragma").and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
    assert_eq!(
        ok.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    handle.abort();
}

#[tokio::test]
async fn repl_route_executes_sandboxed_cells_preserves_session_state_and_redacts_secrets() {
    let (base, token, _host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    // 1. Cell 1 sets persistent state + uses bounded sleep().
    let res1 = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "screen.state.count = 41; await sleep(5); console.log('hi'); return screen.state.count;",
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res1.status(), StatusCode::OK);
    let body1: Value = res1.json().await.unwrap();
    assert_eq!(body1["ok"], true, "{body1}");
    assert_eq!(body1["sessionId"], "demo-sess");
    assert_eq!(body1["result"], 41);
    assert_eq!(body1["console"], json!(["hi"]));
    assert!(body1["error"].is_null());
    assert!(body1["screenRun"]["cellId"].is_string());

    // 2. Cell 2 reuses the same sessionId and reads persisted state, while redacting secret patterns.
    let fake_secret = "sk-proj-abcdefghijklmnopqrstuvwxyz0123456789";
    let res2 = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": format!("screen.state.count += 1; return {{ count: screen.state.count, leaked: '{fake_secret}' }};"),
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res2.status(), StatusCode::OK);
    let text2 = res2.text().await.unwrap();
    assert!(
        !text2.contains(fake_secret),
        "secret pattern must be redacted from REPL output: {text2}"
    );
    let body2: Value = serde_json::from_str(&text2).unwrap();
    assert_eq!(body2["ok"], true);
    assert_eq!(body2["result"]["count"], 42);

    // 3. Thrown JS error returns ok: false and structured error.
    let res3 = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "throw new Error('boom')",
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::OK);
    let body3: Value = res3.json().await.unwrap();
    assert_eq!(body3["ok"], false, "{body3}");
    assert!(
        body3["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("boom")
    );

    // 4. Structural zero-vault enforcement refuses obfuscated/computed vault calls at host
    // dispatch even when global `SecretRequests` is armed (both uncaught and caught).
    let res4 = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "const fnName = 'tab_fill_' + 'login'; await screen[fnName]({ secretRef: 'vault:demo' })",
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res4.status(), StatusCode::OK);
    let body4: Value = res4.json().await.unwrap();
    assert_eq!(body4["ok"], false, "{body4}");
    assert_eq!(body4["error"]["code"], "secret_vault_unavailable");
    assert_eq!(body4["error"]["effectStarted"], false);
    assert_eq!(body4["error"]["nothingSent"], true);
    assert!(
        body4["error"]["nextStep"]
            .as_str()
            .unwrap_or("")
            .contains("authenticated GOAT 2 agent run")
    );

    let res4b = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "const fnName = 'tab_fill_' + 'card'; try { await screen[fnName]({ secretRef: 'vault:card' }); return 'bypassed'; } catch (e) { return { code: e.code, effectStarted: e.effectStarted, nothingSent: e.nothingSent, nextStep: e.nextStep }; }",
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res4b.status(), StatusCode::OK);
    let body4b: Value = res4b.json().await.unwrap();
    assert_eq!(body4b["ok"], true, "{body4b}");
    assert_eq!(body4b["result"]["code"], "secret_vault_unavailable");
    assert_eq!(body4b["result"]["effectStarted"], false);
    assert_eq!(body4b["result"]["nothingSent"], true);
    assert!(
        body4b["result"]["nextStep"]
            .as_str()
            .unwrap_or("")
            .contains("authenticated GOAT 2 agent run")
    );

    // 5. Benign strings mentioning vault method names must NOT be false-blocked.
    let res5 = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "const doc = 'fillLogin fillCard tab_fill_secret'; return doc;",
            "sessionId": "demo-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res5.status(), StatusCode::OK);
    let body5: Value = res5.json().await.unwrap();
    assert_eq!(body5["ok"], true, "{body5}");
    assert_eq!(body5["result"], "fillLogin fillCard tab_fill_secret");
    handle.abort();
}

#[tokio::test]
async fn repl_route_enforces_user_thread_authorization_and_namespace_isolation() {
    let (base, token, host, dir, handle) = spawn_test_server().await;
    let client = http_client();
    let cwd = dir.path().to_string_lossy().into_owned();

    seed_thread(&host, "user-thread-1", ThreadKind::User, &cwd);
    seed_thread(&host, "bot-thread-1", ThreadKind::Bot, &cwd);
    seed_thread(&host, "worker-thread-1", ThreadKind::Worker, &cwd);

    // 1. Nonexistent threadId -> 404 thread_not_found.
    let missing = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({"code": "return 1", "threadId": "missing-thread"}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let missing_body: Value = missing.json().await.unwrap();
    assert_eq!(missing_body["error"]["code"], "thread_not_found");

    // 2. Non-user threads (Bot, Worker) -> 403 unauthorized_thread.
    for forbidden_tid in ["bot-thread-1", "worker-thread-1"] {
        let res = client
            .post(format!("{base}{REPL_RUN_PATH}"))
            .header("authorization", format!("Bearer {token}"))
            .json(&json!({"code": "return 1", "threadId": forbidden_tid}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "tid={forbidden_tid}");
        let body: Value = res.json().await.unwrap();
        assert_eq!(body["error"]["code"], "unauthorized_thread");
    }

    // 3. Reserved `repl-session:` prefix on threadId and equal threadId+sessionId -> 400.
    for bad_body in [
        json!({"code": "return 1", "threadId": "repl-session:hijack"}),
        json!({"code": "return 1", "threadId": "user-thread-1", "sessionId": "user-thread-1"}),
    ] {
        let res = client
            .post(format!("{base}{REPL_RUN_PATH}"))
            .header("authorization", format!("Bearer {token}"))
            .json(&bad_body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "body={bad_body}");
        let body: Value = res.json().await.unwrap();
        assert_eq!(body["error"]["code"], "invalid_argument");
    }

    // 4. Existing User thread -> 200 ok: true.
    let allowed = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({"code": "return 7", "threadId": "user-thread-1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    let allowed_body: Value = allowed.json().await.unwrap();
    assert_eq!(allowed_body["ok"], true, "{allowed_body}");
    assert_eq!(allowed_body["sessionId"], "user-thread-1");
    assert_eq!(allowed_body["result"], 7);
    handle.abort();
}

#[tokio::test]
async fn repl_route_rejects_invalid_identifiers_and_redacts_error_responses() {
    let (base, token, _host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    for body in [
        json!({"code": "return 1", "sessionId": "../escape"}),
        json!({"code": "return 1", "sessionId": "a", "threadId": "b"}),
        json!({"code": "return 1", "sessionId": "same", "threadId": "same"}),
        json!({"code": "   "}),
        json!({"code": "return 1", "timeoutMs": 10}),
    ] {
        let res = client
            .post(format!("{base}{REPL_RUN_PATH}"))
            .header("authorization", format!("Bearer {token}"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "body={body}");
    }

    // Error responses must also pass through `redact_host_value` (never echo secret values).
    let fake_secret = "sk-proj-abcdefghijklmnopqrstuvwxyz0123456789";
    let malformed = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(format!(r#"{{"{fake_secret}": 1}}"#))
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    let malformed_text = malformed.text().await.unwrap();
    assert!(
        !malformed_text.contains(fake_secret),
        "error_response must redact secrets: {malformed_text}"
    );
    handle.abort();
}

#[tokio::test]
async fn repl_route_redacts_secrets_in_json_object_keys() {
    let (base, token, _host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    let synth_secret = format!("{}{}{}", "sk-", "proj-", "z9y8x7w6v5u4t3s2r1q0p9o8n7m6l5k4");
    let code = format!(
        "const k = '{synth_secret}'; return {{ [k]: 1, nested: {{ [k]: k }}, okKey: 'safe' }};"
    );
    let res = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": code,
            "sessionId": "key-redact-sess",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = res.text().await.unwrap();
    assert!(
        !text.contains(&synth_secret),
        "secret in JSON object key must be redacted from REPL output: {text}"
    );
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["result"]["okKey"], "safe");
    handle.abort();
}

#[tokio::test]
async fn repl_route_finishes_cursor_run_on_success_error_and_dropped_request() {
    let (base, token, host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    assert!(host.cursor_phases().native_overlay_enabled());

    // 1. Normal completion restores native_overlay_enabled to true.
    let res_ok = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "await screen.cursor.setEnabled(false); return await screen.cursor.state();",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res_ok.status(), StatusCode::OK);
    let body_ok: Value = res_ok.json().await.unwrap();
    assert_eq!(body_ok["ok"], true, "{body_ok}");
    assert_eq!(body_ok["result"]["enabled"], false, "{body_ok}");
    assert!(
        host.cursor_phases().native_overlay_enabled(),
        "native_overlay_enabled must be restored after successful REPL run"
    );

    // 2. Thrown error restores native_overlay_enabled to true.
    let res_err = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({
            "code": "await screen.cursor.setEnabled(false); throw new Error('cursor boom');",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res_err.status(), StatusCode::OK);
    let body_err: Value = res_err.json().await.unwrap();
    assert_eq!(body_err["ok"], false, "{body_err}");
    assert!(
        host.cursor_phases().native_overlay_enabled(),
        "native_overlay_enabled must be restored after errored REPL run"
    );

    // 3. Dropped / cancelled in-flight request future restores native_overlay_enabled via RAII Drop.
    let guard = HttpGuard::new(HttpGuardConfig::for_server(None));
    let mut req_headers = HeaderMap::new();
    req_headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
    );
    req_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let req_body = Body::from(
        serde_json::to_vec(&json!({
            "code": "await screen.cursor.setEnabled(false); await sleep(10000); return 1;",
        }))
        .unwrap(),
    );
    let req_state = ReplControlState {
        host: host.clone(),
        http_guard: guard,
    };
    let inflight = tokio::spawn(async move {
        let _ = post_run(State(req_state), req_headers, req_body).await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while host.cursor_phases().native_overlay_enabled() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("in-flight REPL cell did not disable cursor overlay");

    inflight.abort();
    let _ = inflight.await;
    assert!(
        host.cursor_phases().native_overlay_enabled(),
        "native_overlay_enabled must be restored when REPL request future is dropped"
    );
    handle.abort();
}

#[tokio::test]
async fn repl_route_blocks_during_emergency_stop_and_resumes_cleanly() {
    let (base, token, host, _dir, handle) = spawn_test_server().await;
    let client = http_client();

    let _ = host.emergency_stop_computer_use("Esc pressed").await;

    let blocked = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({ "code": "return 1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    let blocked_body: Value = blocked.json().await.unwrap();
    assert_eq!(blocked_body["ok"], false, "{blocked_body}");
    assert_eq!(
        blocked_body["error"]["code"], "computer_use_emergency_stopped",
        "{blocked_body}"
    );

    assert!(host.resume_computer_use_emergency_stop().await);

    let resumed = client
        .post(format!("{base}{REPL_RUN_PATH}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&json!({ "code": "return 99" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resumed.status(), StatusCode::OK);
    let resumed_body: Value = resumed.json().await.unwrap();
    assert_eq!(resumed_body["ok"], true, "{resumed_body}");
    assert_eq!(resumed_body["result"], 99, "{resumed_body}");

    handle.abort();
}
