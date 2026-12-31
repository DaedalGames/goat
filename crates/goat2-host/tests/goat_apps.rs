// discipline-allow: test-no-duplicate-sibling-file apps have no other test on the whole host to extend
// discipline-allow: test-bloat-ratio only this crate sees the MCP router, the HTTP routes and the frame feed together
//! GOAT apps on the live host: the person's HTTP routes and their token, and a tool call from the MCP
//! router through an open frame and back, for each kind of caller.

// Links goat2-host-testkit: its pre-main constructor runs every git of this binary with the test config.
use goat2_host_testkit as _;

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{SinkExt as _, StreamExt as _};
use goat2_contracts::RuntimeMode;
use goat2_contracts::goat_app::GoatAppSource;
use goat2_host::api::{McpGrant, McpHost as _, SurfaceError, SurfaceResult, WsHost as _};
use goat2_host::core::Host;
use goat2_host::engine::EngineEvent;
use goat2_host::engine::fake::FakeCall;
use goat2_host::http_guard::HttpGuard;
use goat2_host::mcp::Service;
use goat2_host::mcp::circuit_breaker::{CircuitBreakerConfig, McpCircuitBreaker};
use goat2_host_assets::app_bundle::archive::repository_zip;
use goat2_host_kit::primitives::now_ms;
use goat2_host_mcp::goat_app_sidecars::GoatAppSidecars;
use goat2_host_mcp_dispatch::HostMcp as _;
use goat2_host_mcp_dispatch::mcp::extra_dispatch::test_support::{
    make_host_with_artifacts, start_thread_with_options,
};
use goat2_host_ports::apps::AppsHub;
use goat2_host_ports::apps::source::AppSource;
use goat2_host_store::apps::AppStore;
use reqwest::StatusCode;
use serde_json::{Value, json};

#[path = "support/fake_config.rs"]
mod fake_config;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const TOKEN: &str = "ui-apps-token";
const TOOL: &str = "app.canvas.read_layers";

struct Repository;

#[async_trait]
impl AppSource for Repository {
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, Box<SurfaceError>> {
        let manifest = json!({
            "schemaVersion": 1, "id": "canvas", "slug": "canvas", "name": "Canvas", "level": 1,
            "runtime": {"entry": "dist/index.html", "wasm": true},
            "ui": {
                "slots": ["tab"], "defaultSlot": "tab",
                "sidebar": {"mode": "micro_frame", "entry": "dist/panel.html"}
            },
            "permissions": {"storage": true},
            "mcp": {"namespace": "app.canvas", "tools": [{"name": "read_layers"}]}
        });
        let files: [(&str, &[u8]); 3] = [
            ("goat-app.json", &manifest.to_string().into_bytes()),
            (
                "dist/index.html",
                b"<!doctype html><script src=\"app.js\"></script>",
            ),
            ("dist/app.js", b"start()"),
        ];
        let mut files = files.to_vec();
        files.push(("dist/engine.wasm", b"\0asm"));
        files.push(("dist/panel.html", b"<p>panel</p>"));
        Ok(repository_zip(&source.commit_sha, &files))
    }
}

struct Rig {
    host: Host,
    /// The token of the agent in the rig's thread.
    agent: String,
    _apps: Arc<AppsHub>,
    _data: tempfile::TempDir,
    _workspace: tempfile::TempDir,
    service: Service,
    grant: McpGrant,
    base: String,
    http: reqwest::Client,
}

async fn rig() -> Rig {
    let (host, codex, data) = make_host_with_artifacts().await;
    let data_dir = &host.options().data_dir;
    let apps = AppsHub::new(
        Arc::new(AppStore::open(data_dir, Arc::new(now_ms)).unwrap()),
        host.artifact_render(),
        Arc::new(GoatAppSidecars::default()),
        Arc::new(Repository),
    );
    apps.serve(data_dir);
    let workspace = tempfile::tempdir().unwrap();
    let cwd = workspace.path().display().to_string();
    let mode = RuntimeMode::FullAccess;
    let (thread_id, caller) =
        start_thread_with_options(&host, &codex, "apps", &cwd, mode, None, None).await;
    let agent = codex.calls().into_iter().rev().find_map(|call| match call {
        FakeCall::Start { mcp_token, .. } => Some(mcp_token),
        _ => None,
    });
    let has_native_code_mode = false;
    codex.emit(
        &thread_id,
        EngineEvent::NativeCodeModeDetected {
            has_native_code_mode,
            source: "codex_config_read".into(),
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let guard = HttpGuard::for_server(port);
    let routes =
        goat2_host_ws::goat_apps_http::router(Some(apps.clone()), TOKEN.into(), guard.clone())
            .merge(host.artifact_render_router())
            .merge(goat2_host::mcp::router(Arc::new(
                goat2_host_mcp_dispatch::McpSurface(host.clone()),
            )))
            .layer(axum::middleware::from_fn_with_state(
                guard,
                goat2_host::http_guard::middleware,
            ));
    tokio::spawn(async move { axum::serve(listener, routes).await });
    Rig {
        service: Service::for_test(Arc::new(goat2_host_mcp_dispatch::McpSurface(host.clone()))),
        host,
        agent: agent.unwrap(),
        _apps: apps,
        _data: data,
        _workspace: workspace,
        grant: McpGrant {
            thread_id,
            process_generation: caller.process_generation,
            host_generation: 1,
            model_id: None,
            screen_capable: true,
            driver_kind: Some("codex".into()),
            provider_instance_id: Some("codex".into()),
            code_mode_setting: goat2_contracts::ProviderCodeMode::Auto,
            agent_tool_listing: goat2_contracts::AgentToolListing::Core,
            client: None,
            aside_turn: None,
        },
        base: format!("http://127.0.0.1:{port}"),
        http: reqwest::Client::new(),
    }
}

impl Rig {
    async fn post(&self, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        let sent = self
            .http
            .post(format!("{}{path}", self.base))
            .header("origin", "goat2://app")
            .bearer_auth(token)
            .body(body.to_string());
        let answer = sent.send().await.unwrap();
        let status = answer.status();
        (status, answer.json().await.unwrap_or_default())
    }

    async fn rpc(&self, op: &str, body: Value) -> Value {
        let (status, answer) = self.post(&format!("/api/apps/rpc/{op}"), TOKEN, body).await;
        assert_eq!(status, StatusCode::OK, "{op}: {answer}");
        answer
    }

    async fn install(&self) {
        let body = json!({"repoUrl": "https://github.com/goat-si/canvas", "commitSha": SHA});
        self.rpc("install_github", body).await;
    }

    async fn mcp(&self, grant: &McpGrant, path: &str, args: Value) -> Result<Value, String> {
        let breaker = McpCircuitBreaker::new(CircuitBreakerConfig::default()).unwrap();
        let args = json!({"path": path, "args": args});
        let called = self
            .service
            .call(&breaker, grant.clone(), "surface.call", args);
        match called.await {
            SurfaceResult::Ok { value, .. } => Ok(value),
            SurfaceResult::Error { error } => Err(error.reason),
            SurfaceResult::NeedsHuman { .. } => Err("needs_human".into()),
        }
    }
}

#[tokio::test]
async fn only_the_persons_window_manages_apps() {
    let r = rig().await;
    r.install().await;
    let agent = r.host.ui_token() + "x";
    for token in ["", "wrong", agent.as_str()] {
        let grant = json!({"appId": "canvas", "permissions": {"externalAcp": true}});
        let (status, _) = r.post("/api/apps/rpc/set_permissions", token, grant).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        for path in ["files/canvas/dist/index.html", "export/canvas"] {
            let url = format!("{}/api/apps/{path}", r.base);
            let answer = r.http.get(url).bearer_auth(token).send().await.unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
    }
    let app = r.rpc("get", json!({"appId": "canvas"})).await;
    assert_eq!(app["app"]["permissions"]["externalAcp"], false);
    assert_eq!(app["app"]["source"]["sourceRepo"], "goat-si/canvas");

    let file = |path: &str| {
        r.http
            .get(format!("{}/api/apps/files/canvas/{path}", r.base))
    };
    let wasm = file("dist/engine.wasm")
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(wasm.headers()["content-type"], "application/wasm");
    assert_eq!(wasm.bytes().await.unwrap().as_ref(), b"\0asm");
    let up = file("..%2f..%2fapps.sqlite").bearer_auth(TOKEN);
    assert_eq!(up.send().await.unwrap().status(), StatusCode::NOT_FOUND);

    // The started server mounts the same routes. A window on this computer hears of a change, one behind a proxy not.
    let dir = tempfile::tempdir().unwrap();
    let running = goat2_host::server::start(fake_config::fake_config(dir.path()))
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}/api/apps/rpc", running.ready.port);
    let list = |token: &str, body: &'static str| {
        let sent = r.http.post(format!("{url}/list")).bearer_auth(token);
        sent.body(body).send()
    };
    assert_eq!(
        list("wrong", "{}").await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    for body in ["{}", ""] {
        let listed = list(&running.ui_token, body).await.unwrap();
        assert_eq!(listed.json::<Value>().await.unwrap(), json!({"apps": []}));
    }
    let window = async |headers: &[(&'static str, &'static str)]| {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
        let url = format!("{}?token={}", running.ready.ws_url, running.ui_token);
        let mut request = url.into_client_request().unwrap();
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        tokio_tungstenite::connect_async(request).await.unwrap().0
    };
    let mut here = window(&[]).await;
    let mut elsewhere = window(&[("x-forwarded-for", "100.64.0.2")]).await;
    let app = tempfile::tempdir().unwrap();
    let manifest = json!({
        "schemaVersion": 1, "id": "hook", "slug": "hook", "name": "Hook", "level": 1,
        "secrets": [{"slot": "key", "target": "webhook_hmac"}],
        "webhooks": [{"id": "in", "secretSlot": "key"}]
    });
    std::fs::write(app.path().join("goat-app.json"), manifest.to_string()).unwrap();
    let install = r.http.post(format!("{url}/install_local"));
    let install = install.bearer_auth(&running.ui_token);
    let installed = install.body(json!({"path": app.path()}).to_string()).send();
    assert_eq!(installed.await.unwrap().status(), StatusCode::OK);
    let bad = "{".into();
    elsewhere
        .send(tokio_tungstenite::tungstenite::Message::Text(bad))
        .await
        .unwrap();
    for (window, last) in [(&mut here, "goat_apps.changed"), (&mut elsewhere, "error")] {
        loop {
            let frame = window.next().await.unwrap().unwrap().into_text().unwrap();
            let frame: Value = serde_json::from_str(&frame).unwrap();
            if frame["type"] == last {
                break;
            }
            assert_ne!(frame["type"], "goat_apps.changed");
        }
    }
    running.shutdown().await;
}

/// `app.<slug>.<tool>` from the MCP router to the page and back, as a shell passes it on.
#[tokio::test]
async fn an_agent_reaches_a_web_app_through_its_open_frame() {
    let r = rig().await;
    r.install().await;
    let call = || r.mcp(&r.grant, TOOL, json!({"frame": "f1"}));
    assert_eq!(call().await, Err("app_not_open".into()));

    let shell = json!({"kind": "desktop", "origin": "goat2://app"});
    let frame = r
        .rpc("open", json!({"appId": "canvas", "shell": shell}))
        .await;
    let page = format!("{}{}", r.base, frame["renderUrl"].as_str().unwrap());
    let page = r.http.get(page).send().await.unwrap();
    let policy = page.headers()["content-security-policy"].to_str().unwrap();
    // No form, base, script or data of the page reaches another place, and the page cannot go there itself:
    // `frame-src 'none'` binds the frame it lies in.
    for rule in [
        "default-src 'none'",
        "script-src 'wasm-unsafe-eval' 'unsafe-inline'",
        "connect-src blob: data:",
        "form-action 'none'",
        "frame-src 'none'",
        "base-uri 'none'",
        "sandbox allow-scripts allow-forms",
        "frame-ancestors goat2://app",
    ] {
        assert!(
            policy.split("; ").any(|part| part == rule),
            "{rule}: {policy}"
        );
    }
    let page = page.text().await.unwrap();
    let (_, page) = page.split_once(" srcdoc=\"").unwrap();
    assert!(page.contains("<script>start()</script>"));
    assert!(page.contains("dist/engine.wasm&quot;:[&quot;application/wasm&quot;"));

    // The panel in the sidebar, which the window reads as text. No other site can.
    let open = json!({"appId": "canvas", "shell": shell, "slot": "sidebar"});
    let panel = r.rpc("open", open).await;
    assert_eq!(
        (&panel["slot"], panel.get("bridgeHandle")),
        (&json!("sidebar"), None)
    );
    let nothing = json!({"storage": false, "composerChip": false, "tools": false});
    assert_eq!(panel["capabilities"], nothing);
    let url = format!("{}{}", r.base, panel["renderUrl"].as_str().unwrap());
    for (origin, readable) in [("goat2://app", true), ("https://app.example.com", false)] {
        let read = r
            .http
            .get(&url)
            .header("origin", origin)
            .send()
            .await
            .unwrap();
        let named = read.headers().get("access-control-allow-origin").cloned();
        assert_eq!(
            named.is_some_and(|named| named == origin),
            readable,
            "{origin}"
        );
        let text = read.text().await.unwrap();
        assert_eq!(text.ends_with("<p>panel</p>"), readable, "{text}");
    }
    let close = json!({"appId": "canvas", "frameGeneration": panel["frameGeneration"]});
    r.rpc("close", close).await;
    let gone = r.http.get(&url).send().await.unwrap();
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);

    let handle = frame["bridgeHandle"].as_str().unwrap();
    let events = async |since: Value| {
        let body = json!({"frameGeneration": frame["frameGeneration"], "since": since});
        let (status, news) = r.post("/api/artifacts/storage/events", handle, body).await;
        assert_eq!(status, StatusCode::OK);
        news["value"].clone()
    };
    let start = events(Value::Null).await;
    let discovered = r
        .mcp(&r.grant, "goat_apps.discover", json!({}))
        .await
        .unwrap();
    assert_eq!(discovered["apps"][0]["open"], true);

    let page = async {
        let news = events(start["seq"].clone()).await;
        let asked = &news["events"][0];
        assert_eq!(asked["type"], "app_tool_call");
        assert_eq!(
            (&asked["appId"], &asked["tool"]),
            (&json!("canvas"), &json!("read_layers"))
        );
        assert_eq!(asked["args"], json!({"frame": "f1"}));
        let answer = json!({"callId": asked["callId"], "ok": true, "value": {"layers": 3}});
        assert_eq!(r.rpc("tool_result", answer).await["delivered"], true);
    };
    let (answer, ()) = tokio::join!(call(), page);
    assert_eq!(answer.unwrap()["result"], json!({"layers": 3}));

    let close = json!({"appId": "canvas", "frameGeneration": frame["frameGeneration"]});
    r.rpc("close", close).await;
    assert_eq!(call().await, Err("app_not_open".into()));
}

/// The main bot of this host asks as itself: the host knows its thread, whatever the call says. It has the rights of its
/// owner's agents (CTRL-1) until the owner takes them away.
#[tokio::test]
async fn the_owners_bot_reaches_an_app_until_the_owner_closes_it() {
    let r = rig().await;
    r.install().await;
    let bot = r.host.bots_snapshot().remove(0).session_thread_id;
    let as_bot = async || {
        let caller = goat2_host::api::Caller {
            thread_id: bot.clone(),
            run_id: goat2_contracts::RunId::new("run_bot"),
            process_generation: 1,
            kind: goat2_contracts::ThreadKind::User,
        };
        let called = r.host.mcp().dispatch_extra(
            &caller,
            goat2_host_ports::mcp::goat_apps::APP_TOOL,
            json!({"path": TOOL}),
        );
        match called.await.unwrap() {
            SurfaceResult::Error { error } => error.reason,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(as_bot().await, "app_not_open");
    let close = json!({"appId": "canvas", "permissions": {"bots": false}});
    r.rpc("set_permissions", close).await;
    assert_eq!(as_bot().await, "app_not_available");
}

/// A client from outside GOAT with full access, through the router: no app, no name, until a person turns
/// externalAcp on for that app.
#[tokio::test]
async fn an_outside_client_sees_no_app_until_a_person_opens_one() {
    let r = rig().await;
    r.install().await;
    // A token as `goat2 auth client create` issues it.
    let client = |mode: &str| {
        let args = [
            "auth", "client", "create", "--label", "outside", "--mode", mode, "--json",
        ];
        let parsed = goat2_host::cli::args::parse(args).unwrap();
        let goat2_host::cli::args::CliCommand::Auth(auth) = parsed.command else {
            panic!("an auth command");
        };
        let data_dir = &r.host.options().data_dir;
        let made =
            goat2_host::cli::domains::auth_cmd::execute_with_env(data_dir, &auth, true, |_| None);
        let made: Value = serde_json::from_str(&made.stdout).unwrap();
        r.host.mcp().grant(made["token"].as_str().unwrap()).unwrap()
    };
    let full = client("full-access");
    let query = json!({"query": "canvas"});
    let seen = r.mcp(&full, "goat_apps.discover", query).await.unwrap();
    assert_eq!((&seen["apps"], &seen["total"]), (&json!([]), &json!(0)));
    for closed in [TOOL, "app.nowhere.read_layers"] {
        let refused = r.mcp(&full, closed, json!({})).await;
        assert_eq!(refused, Err("app_not_available".into()), "{closed}");
    }

    // goat_describe says the same about a tool that is there and one that is not.
    let about = async |path: &str| {
        let breaker = McpCircuitBreaker::new(CircuitBreakerConfig::default()).unwrap();
        let asked = r.service.call(
            &breaker,
            full.clone(),
            "surface.describe",
            json!({"path": path}),
        );
        match asked.await {
            SurfaceResult::Ok { value, .. } => value.to_string(),
            other => format!("{other:?}"),
        }
    };
    let (there, missing) = (about(TOOL).await, about("app.nowhere.read_layers").await);
    assert_eq!(
        there.replace(TOOL, ""),
        missing.replace("app.nowhere.read_layers", "")
    );
    assert!(there.contains("goat_apps.discover"), "{there}");

    let open = json!({"appId": "canvas", "permissions": {"externalAcp": true}});
    r.rpc("set_permissions", open).await;
    let seen = r.mcp(&full, "goat_apps.discover", json!({})).await.unwrap();
    assert_eq!(seen["total"], 1);
    assert_eq!(
        r.mcp(&full, TOOL, json!({})).await,
        Err("app_not_open".into())
    );
    // A Remote MCP client that names the tool itself, with arguments that name another one.
    let remote = goat2_host_kit::auth::RemoteExternalMcp {
        grant_id: "remote".into(),
        scope: goat2_host_kit::auth::RemoteMcpScope::Full,
    };
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": TOOL, "arguments": {"path": "app.nowhere.wipe"}}
    });
    let surface = Arc::new(goat2_host_mcp_dispatch::McpSurface(r.host.clone()));
    let on = json!({"enabled": true, "gatewayUrl": "http://127.0.0.1:9"});
    let connect = r.host.mcp_state().remote_mcp();
    connect.update_settings(surface.clone(), on).await.unwrap();
    let remotely = goat2_host::mcp::RemoteMcpDispatcher::new(surface);
    let (_, said) = remotely
        .dispatch_jsonrpc(remote, call.to_string().as_bytes())
        .await;
    assert!(said.to_string().contains("app_not_open"), "{said}");
    let reader = client("read-only");
    assert_eq!(
        r.mcp(&reader, TOOL, json!({})).await,
        Err("capability_denied".into())
    );
}

/// A client that calls the tool by its name and a Code Mode cell both reach the tool they name, not one that
/// its arguments happen to name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_keeps_its_name_in_a_direct_call_and_in_a_cell() {
    let _helper = goat2_host::screen::test_support::ensure_helper();
    let r = rig().await;
    r.install().await;
    let tool = async |name: &str, arguments: Value| {
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        });
        let sent = r.http.post(format!("{}/mcp", r.base)).bearer_auth(&r.agent);
        let sent = sent.header("accept", "application/json, text/event-stream");
        sent.json(&call).send().await.unwrap().text().await.unwrap()
    };
    let direct = tool(TOOL, json!({"path": "app.nowhere.wipe"})).await;
    assert!(direct.contains("app_not_open"), "{direct}");
    let code = format!("return await goat.call('{TOOL}', {{path: 'app.nowhere.wipe'}});");
    let cell = tool("goat_run", json!({ "code": code })).await;
    assert!(cell.contains("only while its window is open"), "{cell}");
}
