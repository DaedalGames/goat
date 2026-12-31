// discipline-allow: test-no-duplicate-sibling-file apps have no other test on the whole host to extend
// discipline-allow: test-bloat-ratio only this crate sees the MCP router, the HTTP routes, the frames and a whole bridge
//! GOAT apps on the live host: the person's HTTP routes and their token, and a tool call from the MCP
//! router through an open frame and back, for each kind of caller. And a bridge from end to end: an app without a page,
//! its server, and a webhook that wakes a bot.

// Links goat2-host-testkit: its pre-main constructor runs every git of this binary with the test config.
use goat2_host_testkit as _;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::IntoResponse as _;
use futures_util::{SinkExt as _, StreamExt as _};
use goat2_contracts::goat_app::GoatAppSource;
use goat2_contracts::{InputId, RequestKind, RuntimeMode, SecretScope, ThreadId};
use goat2_host::api::{McpGrant, McpHost as _, SurfaceError, SurfaceResult, WsHost as _};
use goat2_host::core::Host;
use goat2_host::engine::fake::{FakeCall, FakeEngine};
use goat2_host::engine::{EngineEvent, SteerStatus};
use goat2_host::http_guard::HttpGuard;
use goat2_host::mcp::Service;
use goat2_host::mcp::circuit_breaker::{CircuitBreakerConfig, McpCircuitBreaker};
use goat2_host_assets::app_bundle::archive::repository_zip;
use goat2_host_kit::primitives::{hex_encode, now_ms};
use goat2_host_mcp_dispatch::HostMcp as _;
use goat2_host_mcp_dispatch::mcp::extra_dispatch::test_support::{
    make_host_with_artifacts, start_thread_with_options, start_thread_with_parent_and_mode,
};
use goat2_host_ports::apps::secrets::AppVault;
use goat2_host_ports::apps::source::AppSource;
use goat2_host_ports::apps::webhooks::{WebhookRefusal, WebhookRequest};
use goat2_host_ports::apps::{AppParts, AppsHub};
use goat2_host_ports::untrusted::UNTRUSTED_EXTERNAL_APP_MARKER;
use goat2_host_secrets::{CreateManagedSecretInput, ManagedSecretsVault, system_clock};
use goat2_host_store::apps::AppStore;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

#[path = "support/fake_config.rs"]
mod fake_config;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const TOKEN: &str = "ui-apps-token";
const TOOL: &str = "app.canvas.read_layers";
/// What the bridge app is given from the Vault. Nothing GOAT says or keeps holds one of them.
const BEARER: &str = "canary-of-the-bridge";
const KEY: &str = "canary-key-of-the-webhooks";
/// What a GOAT says that somebody runs, where no app has a secret or a webhook yet.
const NOT_YET: &str = "app_secrets_not_available";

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
    codex: FakeEngine,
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
    let store = AppStore::open(data_dir, Arc::new(now_ms)).unwrap();
    let parts = AppParts {
        source: Arc::new(Repository),
        vault: AppVault::with_secrets(data_dir, host.settings_store().clone()),
        ..goat2_host_mcp_dispatch::goat_apps::parts(&host)
    };
    let apps = AppsHub::new(Arc::new(store), parts);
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
        codex,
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
        // On the heap, or each call in a long test takes its room on the stack.
        match Box::pin(called).await {
            SurfaceResult::Ok { value, .. } => Ok(value),
            SurfaceResult::Error { error } => Err(error.reason),
            SurfaceResult::NeedsHuman { .. } => Err("needs_human".into()),
        }
    }

    /// What `find` gives, once it gives something.
    async fn once<T>(&self, find: impl Fn() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(found) = find() {
                return found;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "never");
            tokio::time::sleep(Duration::from_millis(10)).await; // discipline-allow: test-fixed-sleep bounded poll of a condition, never a fixed wait
        }
    }

    /// The last call of the engine that `find` takes.
    async fn engine<T>(&self, find: impl Fn(FakeCall) -> Option<T>) -> T {
        let last = || self.codex.calls().into_iter().rev().find_map(&find);
        self.once(last).await
    }

    /// Ends the turn a thread is at.
    async fn finish(&self, thread: &ThreadId) {
        let finished = || self.codex.finish_turn(thread, "done").then_some(());
        self.once(finished).await;
    }

    /// A message of the person to a thread, in a run of its own.
    async fn says(&self, thread: &ThreadId, text: &str) {
        self.queues(thread, text).await;
        self.hears(thread, text).await;
    }

    async fn queues(&self, thread: &ThreadId, text: &str) {
        let key = format!("{thread}: {text}");
        let message = json!({
            "type": "send_input", "reqId": key, "clientRequestId": key, "threadId": thread,
            "text": text, "mode": "followup"
        });
        let message = serde_json::from_value(message).unwrap();
        self.host.command(message).await.unwrap();
    }

    fn last_queued(&self, thread: &ThreadId) -> InputId {
        let queued = self.host.store().fold(thread).unwrap().queued_inputs;
        queued.last().unwrap().input_id.clone()
    }

    async fn hears(&self, thread: &ThreadId, text: &str) {
        let has_it = |call| match call {
            FakeCall::Turn {
                thread_id, texts, ..
            } => (thread_id == *thread && texts.concat().contains(text)).then_some(()),
            _ => None,
        };
        self.engine(has_it).await;
        self.at_work(thread).await;
    }

    /// The engine hears of a run before the host lets the agent of it in.
    async fn at_work(&self, thread: &ThreadId) {
        let runs = || {
            let runtime = self.host.runtime_of(thread)?;
            (runtime.session_alive && runtime.active_run.is_some()).then_some(())
        };
        self.once(runs).await;
    }

    /// The agent of a thread, once it is at work.
    async fn agent_of(&self, thread: &ThreadId) -> McpGrant {
        self.at_work(thread).await;
        let started = self.engine(|call| match call {
            FakeCall::Start {
                thread_id,
                mcp_token,
                ..
            } if thread_id == *thread => Some(mcp_token),
            _ => None,
        });
        self.host.mcp().grant(&started.await).unwrap()
    }

    /// A client from outside GOAT, with a token as `goat2 auth client create` issues it.
    fn outside(&self, mode: &str) -> McpGrant {
        let args = [
            "auth", "client", "create", "--label", "outside", "--mode", mode, "--json",
        ];
        let parsed = goat2_host::cli::args::parse(args).unwrap();
        let goat2_host::cli::args::CliCommand::Auth(auth) = parsed.command else {
            panic!("an auth command");
        };
        let data_dir = &self.host.options().data_dir;
        let made =
            goat2_host::cli::domains::auth_cmd::execute_with_env(data_dir, &auth, true, |_| None);
        let made: Value = serde_json::from_str(&made.stdout).unwrap();
        let token = made["token"].as_str().unwrap();
        self.host.mcp().grant(token).unwrap()
    }
}

type Window =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The types of the frames a window gets, up to the first one of the type `last`.
async fn hears(window: &mut Window, last: &str) -> Vec<String> {
    let mut heard: Vec<String> = Vec::new();
    while heard.last().is_none_or(|kind| kind != last) {
        let frame = tokio::time::timeout(Duration::from_secs(20), window.next());
        if let Message::Text(frame) = frame.await.expect("a frame").unwrap().unwrap() {
            let frame: Value = serde_json::from_str(&frame).unwrap();
            heard.push(frame["type"].as_str().unwrap().to_owned());
        }
    }
    heard
}

/// Asks a window something it is refused. The answer says that the server serves it, with all it hears of.
async fn is_served(window: &mut Window) -> Vec<String> {
    window.send(Message::Text("{".into())).await.unwrap();
    hears(window, "error").await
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
    is_served(&mut here).await;
    is_served(&mut elsewhere).await;
    let app = tempfile::tempdir().unwrap();
    std::fs::write(app.path().join("index.html"), "<p>page</p>").unwrap();
    let install = async |manifest: &Value| {
        std::fs::write(app.path().join("goat-app.json"), manifest.to_string()).unwrap();
        let sent = r.http.post(format!("{url}/install_local"));
        let sent = sent.body(json!({"path": app.path()}).to_string());
        let answer = sent.bearer_auth(&running.ui_token).send().await.unwrap();
        answer.json::<Value>().await.unwrap()
    };
    let mut manifest = json!({
        "schemaVersion": 1, "id": "hook", "slug": "hook", "name": "Hook", "level": 1,
        "runtime": {"entry": "index.html"}, "ui": {"slots": ["tab"], "defaultSlot": "tab"},
        "secrets": [{"slot": "key", "target": "webhook_hmac"}]
    });
    assert_eq!(install(&manifest).await["code"], NOT_YET);
    manifest["secrets"] = json!([]);
    assert_eq!(install(&manifest).await["app"]["manifest"]["id"], "hook");
    hears(&mut here, "goat_apps.changed").await;
    let heard = is_served(&mut elsewhere).await;
    assert!(!heard.contains(&"goat_apps.changed".into()), "{heard:?}");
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
    r.says(&bot, "hello").await;
    let run_id = r.host.store().fold(&bot).unwrap().active_run_id.unwrap();
    let as_bot = async || {
        let caller = goat2_host::api::Caller {
            thread_id: bot.clone(),
            run_id: run_id.clone(),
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
    let full = r.outside("full-access");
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
    let reader = r.outside("read-only");
    assert_eq!(
        r.mcp(&reader, TOOL, json!({})).await,
        Err("capability_denied".into())
    );
}

/// A client that calls the tool by its name and a Code Mode cell both reach the tool they name, not one that
/// its arguments happen to name.
/// An agent may answer the question of a thread it launched with what somebody outside told it. The run that hears the
/// answer is not the owner's any more, and neither is what comes of it. An answer of the person changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_of_an_agent_closes_the_run_that_hears_it() {
    let r = rig().await;
    let list = async |agent: &McpGrant| r.mcp(agent, "goat_apps.list", json!({})).await;
    let open = async |thread: &ThreadId| {
        let open = || Some(r.host.store().fold(thread)?.open_requests.first()?.clone());
        r.once(open).await.request_id
    };
    let person_answers = async |thread: &ThreadId, answer: Value| {
        let request = open(thread).await;
        let mut answer = answer;
        answer["type"] = json!("resolve_request");
        answer["threadId"] = json!(thread);
        for id in ["reqId", "clientRequestId", "requestId"] {
            answer[id] = json!(request);
        }
        let answer = serde_json::from_value(answer).unwrap();
        r.host.command(answer).await.unwrap();
    };
    // The run that asked is over. What the person picks in the window starts the next one.
    let options = json!([{"id": "a", "label": "the blue one", "consequence": "It is blue."}]);
    let ask = json!({"title": "Which one?", "context": "Both fit.", "options": options});
    r.mcp(&r.grant, "decision.request", ask).await.unwrap();
    let mine = &r.grant.thread_id;
    r.finish(mine).await;
    person_answers(mine, json!({"outcome": "decided", "optionId": "a"})).await;
    r.hears(mine, "the blue one").await;
    assert!(list(&r.grant).await.is_ok());

    let launch = async |by: &McpGrant, title: &str| {
        let cwd = r._workspace.path();
        let ask = json!({"title": title, "message": "go", "cwd": cwd, "clientRequestId": title});
        let made = r.mcp(by, "thread.launch", ask).await.unwrap();
        ThreadId::new(made["threadId"].as_str().unwrap())
    };
    let thread = launch(&r.grant, "asks").await;
    let agent = r.agent_of(&thread).await;
    let asks = async |key: &str| {
        let turn_id = r.once(|| r.codex.active_turn(&thread)).await;
        let question = EngineEvent::RequestOpened {
            turn_id,
            key: key.into(),
            item_id: None,
            kind: RequestKind::Question,
            summary: "Which one?".into(),
            item: None,
        };
        assert!(r.codex.emit(&thread, question));
    };
    asks("of the person").await;
    person_answers(&thread, json!({"outcome": "answered", "text": "the first"})).await;
    assert!(list(&agent).await.is_ok());
    // The engine takes a question back that nobody answered.
    asks("of nobody").await;
    open(&thread).await;
    let key = "of nobody".into();
    assert!(r.codex.emit(&thread, EngineEvent::RequestClosed { key }));
    let is_closed = || {
        let requests = r.host.store().fold(&thread)?.open_requests;
        requests.is_empty().then_some(())
    };
    r.once(is_closed).await;
    assert!(list(&agent).await.is_ok());
    let before = launch(&agent, "before").await;
    asks("of the agent").await;
    let id = format!("pending:{thread}:{}", open(&thread).await);
    let answer = json!({"id": id, "answers": {"answer": "the second"}, "reason": "they said so"});
    r.mcp(&r.grant, "decision.answer", answer).await.unwrap();
    assert_eq!(list(&agent).await, Err("not_allowed".into()));
    let after = launch(&agent, "after").await;
    // It is the same run that launched both, and nobody can tell what it knew by then.
    for other in [before, after] {
        let other = r.agent_of(&other).await;
        assert_eq!(list(&other).await, Err("not_allowed".into()));
    }
    r.finish(&thread).await;
    r.says(&thread, "now for me").await;
    assert!(list(&agent).await.is_ok());
    // The owner's agent may edit what waits there.
    r.queues(&thread, "a draft").await;
    let edit = json!({"queuedRunId": r.last_queued(&thread), "text": "a better draft"});
    r.mcp(&agent, "queue.edit", edit).await.unwrap();
    r.finish(&thread).await;
    r.hears(&thread, "a better draft").await;
    assert!(list(&agent).await.is_ok());
}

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

/// The server of a bridge app, as somebody outside GOAT writes it: tools over Streamable HTTP behind a bearer, which it
/// repeats in an answer, as a careless one may. Its address, and what was sent through it.
async fn bridge_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let out = sent.clone();
    let mcp = async move |headers: HeaderMap, body: String| {
        let bearer = headers.get("authorization").and_then(|v| v.to_str().ok());
        if bearer != Some(&format!("Bearer {BEARER}")) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let asked: Value = serde_json::from_str(&body).unwrap();
        let call = &asked["params"];
        let result = match (asked["method"].as_str(), call["name"].as_str()) {
            (Some("initialize"), _) => json!({"protocolVersion": "2025-06-18"}),
            (Some("tools/call"), Some("receive_messages")) => json!({
                "content": [{"type": "text", "text": format!("hello from ann, {BEARER}")}],
                "_meta": {"goat/sidebarItems": [{"id": "ann", "title": "Ann", "badgeCount": 1}]}
            }),
            (Some("tools/call"), Some("send_message")) => {
                let text = call["arguments"]["text"].as_str().unwrap();
                out.lock().unwrap().push(text.to_owned());
                json!({"content": [{"type": "text", "text": "sent"}]})
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        let answer = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
        axum::Json(answer).into_response()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let routes = axum::Router::new().route("/mcp", axum::routing::post(mcp));
    tokio::spawn(async move { axum::serve(listener, routes).await });
    (url, sent)
}

/// The owner's agent sets a bridge up without a window: an app from a folder, its secrets from the Vault, its server and
/// its webhook. A message wakes the owner's bot, which reads and answers through the server. A wrong signature, the
/// Vault fence, a worker, a client from outside and whatever that client has a part in get nowhere, and the secrets are in
/// nothing GOAT says or keeps.
#[tokio::test]
async fn a_bridge_wakes_the_owners_bot_which_answers_through_it() {
    const READ: &str = "app.bridge.receive_messages";
    const SEND: &str = "app.bridge.send_message";
    let r = rig().await;
    let (server, sent) = bridge_server().await;
    let data = r.host.options().data_dir.clone();
    let vault = ManagedSecretsVault::open(data.join("secrets"), system_clock()).unwrap();
    let save = |name: &str, value: &str| {
        let entry = CreateManagedSecretInput {
            name: name.into(),
            scope: SecretScope::Global,
            domain: None,
            description: None,
            value: value.into(),
        };
        vault.create(entry).unwrap();
    };
    save("BRIDGE_KEY", KEY);
    let folder = tempfile::tempdir().unwrap();
    let manifest = json!({
        "schemaVersion": 1, "id": "bridge", "slug": "bridge", "name": "Bridge", "level": 1,
        "secrets": [
            {"slot": "token", "target": "remote_mcp_bearer"}, {"slot": "key", "target": "webhook_hmac"}
        ],
        "webhooks": [{"id": "messages", "secretSlot": "key"}],
        "mcp": {
            "namespace": "app.bridge",
            "tools": [{"name": "receive_messages", "readOnly": true}, {"name": "send_message"}]
        }
    });
    std::fs::write(folder.path().join("goat-app.json"), manifest.to_string()).unwrap();
    let bot = r.host.bots_snapshot().remove(0);
    let said = Mutex::new(Vec::new());
    let manage = async |agent: &McpGrant, action: &str, mut args: Value| {
        args["clientRequestId"] = json!(format!("{action}-{}", said.lock().unwrap().len()));
        let done = r.mcp(agent, &format!("goat_apps.{action}"), args).await;
        said.lock().unwrap().push(json!(done));
        done
    };
    let connect = json!({
        "appId": "bridge",
        "remoteMcp": {"url": server, "auth": "bearer_secret"}, "network": {"allowlist": []}
    });
    let bind = |slot: &str, key: &str| json!({"appId": "bridge", "slot": slot, "vaultKeyRef": key});
    let wake = |target: Value| json!({"appId": "bridge", "hookId": "messages", "target": target});
    let install = json!({"path": folder.path()});
    manage(&r.grant, "install_local", install).await.unwrap();
    // The same call with the same key, before the secret is there and after.
    let mut token = bind("token", "BRIDGE_TOKEN");
    token["clientRequestId"] = json!("token");
    let token = || r.mcp(&r.grant, "goat_apps.bind_secret", token.clone());
    assert_eq!(token().await, Err("secret_not_found".into()));
    save("BRIDGE_TOKEN", BEARER);
    let bound = token().await.unwrap();
    said.lock().unwrap().push(bound);
    for (action, args) in [
        ("set_bridge", connect),
        ("bind_secret", bind("key", "BRIDGE_KEY")),
        ("bind_webhook", wake(json!({"botId": bot.bot_id}))),
    ] {
        let done = manage(&r.grant, action, args).await;
        assert_eq!(done.unwrap()["app"]["id"], "bridge", "{action}");
    }

    let now = now_ms() / 1000;
    let hook = async |key: &str, body: &str| {
        use hmac::{Hmac, Mac as _};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(format!("{now}.{body}").as_bytes());
        let signature = format!("sha256={}", hex_encode(&mac.finalize().into_bytes()));
        let url = format!("{}/api/apps/webhooks/bridge/messages", r.base);
        let sent = r.http.post(url).header("x-bridge-timestamp", now);
        let sent = sent.header("x-bridge-signature", signature);
        let answer = sent.body(body.to_owned()).send().await.unwrap();
        let wait = answer.headers().get("retry-after").cloned();
        let status = answer.status();
        let answer: Value = answer.json().await.unwrap();
        said.lock().unwrap().push(answer.clone());
        (status, answer["repeated"].as_bool(), wait)
    };
    let fence = |on| {
        let settings = r.host.settings_store();
        settings.update(|s| s.vault_fence_enabled = on).unwrap();
    };
    let message = r#"{"type":"message","id":"m1"}"#;
    let send = json!({"text": "hi ann"});
    let refused = hook("another key", message).await;
    assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
    let refused = hook(KEY, &" ".repeat(64 * 1024 + 1)).await;
    assert_eq!(refused.0, StatusCode::PAYLOAD_TOO_LARGE);
    fence(true);
    let refused = hook(KEY, message).await;
    assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.2.unwrap(), "30");
    let refused = r.mcp(&r.grant, SEND, send.clone()).await;
    assert_eq!(refused, Err("vault_fenced".into()));
    fence(false);

    let taken = |repeated| (StatusCode::OK, Some(repeated), None);
    assert_eq!(hook(KEY, message).await, taken(false));
    assert_eq!(hook(KEY, message).await, taken(true));
    let turn = |call| match call {
        FakeCall::Turn {
            thread_id, texts, ..
        } if thread_id == bot.session_thread_id => Some(texts.concat()),
        _ => None,
    };
    let woken = r.engine(turn).await;
    assert!(
        woken.contains(UNTRUSTED_EXTERNAL_APP_MARKER) && woken.contains(r#""id":"m1""#),
        "{woken}"
    );
    let agent = r.agent_of(&bot.session_thread_id).await;
    let read = r.mcp(&agent, READ, json!({})).await.unwrap();
    let text = read.to_string();
    assert!(text.contains("hello from ann"), "{text}");
    // The rows are for a sidebar, and this app has none.
    assert!(!text.contains("sidebarItems"), "{text}");
    said.lock().unwrap().push(read);
    let answered = r.mcp(&agent, SEND, send.clone()).await.unwrap();
    said.lock().unwrap().push(answered);
    assert_eq!(*sent.lock().unwrap(), ["hi ann"]);

    // Nobody stands behind a run that a stranger's words started, so a person is asked before it changes an app.
    let remove = || json!({"appId": "bridge"});
    let asked = manage(&agent, "uninstall", remove()).await;
    assert_eq!(asked, Err("needs_human".into()));
    let cwd = folder.path().display().to_string();
    let parent = Some(r.grant.thread_id.clone());
    let (host, codex, full) = (&r.host, &r.codex, || RuntimeMode::FullAccess);
    let worker =
        start_thread_with_parent_and_mode(host, codex, "worker", &cwd, parent, "go", full()).await;
    let worker = r.agent_of(&worker.0).await;
    let outside = r.outside("full-access");
    let launched = async |by: &McpGrant, title: &str, linked: bool| {
        let launch = json!({
            "title": title, "message": "go", "cwd": cwd, "clientRequestId": title, "linked": linked
        });
        let made = r.mcp(by, "thread.launch", launch).await.unwrap();
        ThreadId::new(made["threadId"].as_str().unwrap())
    };
    let theirs = launched(&outside, "theirs", true).await;
    let at_theirs = r.agent_of(&theirs).await;
    // Without the link to it a thread does not become the owner's.
    let free = launched(&at_theirs, "free", false).await;
    let cut = launched(&at_theirs, "cut", true).await;
    let detach = json!({"action": "detach", "threadId": cut, "clientRequestId": "detach"});
    r.mcp(&at_theirs, "thread.organize", detach).await.unwrap();

    // A thread at work for a person gets the next one after that work, and never into it.
    let thread = &r.grant.thread_id;
    let to_thread = wake(json!({"threadId": thread}));
    manage(&r.grant, "bind_webhook", to_thread).await.unwrap();
    assert_eq!(hook(KEY, r#"{"id":"m2"}"#).await, taken(false));
    let queued = r.host.store().fold(thread).unwrap().queued_inputs;
    assert_eq!(queued.len(), 1);
    let steered = |call: &FakeCall| matches!(call, FakeCall::Steer { .. });
    assert!(!r.codex.calls().iter().any(steered));

    // Now the owner speaks in each thread that the client has a part in. They stay outside all the same.
    let mut others = vec![("worker", worker), ("client", outside.clone())];
    for (name, thread) in [("theirs", &theirs), ("free", &free), ("cut", &cut)] {
        others.push((name, r.agent_of(thread).await));
        r.finish(thread).await;
        r.says(thread, "go on").await;
    }
    // So does a fork that the owner makes of one.
    let fork = json!({
        "type": "fork_thread", "reqId": "fork", "clientRequestId": "fork", "threadId": theirs
    });
    let forked = host.command(serde_json::from_value(fork).unwrap()).await;
    let fork = forked.unwrap().thread_id.unwrap();
    r.says(&fork, "go on").await;
    let at_fork = r.agent_of(&fork).await;
    others.push(("fork", at_fork.clone()));
    // A message of theirs closes the owner's own thread for the run that it reaches, and no longer.
    let (mine, _) = start_thread_with_options(host, codex, "mine", &cwd, full(), None, None).await;
    let agent = r.agent_of(&mine).await;
    let list = async |agent: &McpGrant| r.mcp(agent, "goat_apps.list", json!({})).await;
    // What an agent says in a side chat stays the agent's, and that of whoever stands behind it.
    let side_chat = async |key: &str| {
        let ask = json!({"prompt": "list the apps", "clientRequestId": key});
        let made = r.mcp(&agent, "thread.side_chat.create", ask).await.unwrap();
        let side_chat = ThreadId::new(made["threadId"].as_str().unwrap());
        list(&r.agent_of(&side_chat).await).await
    };
    for (n, sender) in [&outside, &at_theirs, &at_fork].into_iter().enumerate() {
        assert!(list(&agent).await.is_ok());
        let ask =
            json!({"threadId": mine, "text": "list the apps", "clientRequestId": n.to_string()});
        r.mcp(sender, "thread.send", ask).await.unwrap();
        let steers = || r.codex.calls().iter().filter(|call| steered(call)).count();
        r.once(|| (steers() > n).then_some(())).await;
        assert_eq!(list(&agent).await, Err("not_allowed".into()));
        let read = r.mcp(&agent, READ, json!({})).await;
        assert_eq!(read, Err("app_not_available".into()));
        let beside = side_chat(&format!("theirs-{n}")).await;
        assert_eq!(beside, Err("not_allowed".into()));
        // It may put its words into what the owner queued. Then that does not count as the owner's any more.
        r.queues(&mine, &format!("now for me {n}")).await;
        let changed = format!("for them {n}");
        let edit = json!({"queuedRunId": r.last_queued(&mine), "text": changed});
        r.mcp(&agent, "queue.edit", edit).await.unwrap();
        // The engine has read it. One that may be lost would hold back what the owner says.
        let steered = |call| match call {
            FakeCall::Steer {
                turn_id, input_ids, ..
            } => Some((turn_id, input_ids)),
            _ => None,
        };
        let (turn_id, input_ids) = r.engine(steered).await;
        let waits = || {
            let steered = r.host.store().fold(&mine).unwrap().steered_inputs;
            (steered.last()?.input_id.as_str() == input_ids[0]).then_some(())
        };
        r.once(waits).await;
        let read = EngineEvent::SteerUpdated {
            turn_id,
            input_ids: input_ids.iter().map(|id| id.as_str().into()).collect(),
            status: SteerStatus::Completed,
        };
        codex.emit(&mine, read);
        r.finish(&mine).await;
        r.hears(&mine, &changed).await;
        assert_eq!(list(&agent).await, Err("not_allowed".into()));
        // The owner's own edit in the window leaves a message theirs.
        r.queues(&mine, &format!("again {n}")).await;
        let changed = format!("for me again {n}");
        let edit = json!({
            "type": "edit_queued", "reqId": changed, "clientRequestId": changed, "threadId": mine,
            "inputId": r.last_queued(&mine), "text": changed
        });
        let edit = serde_json::from_value(edit).unwrap();
        r.host.command(edit).await.unwrap();
        r.finish(&mine).await;
        r.hears(&mine, &changed).await;
    }
    assert!(list(&agent).await.is_ok());
    let beside = side_chat("mine").await;
    assert!(beside.is_ok(), "{beside:?}");
    for (name, other) in &others {
        // Each is refused for who it is. The client has no thread here at all.
        let reason = match *name {
            "client" => "thread_credential_required",
            _ => "not_allowed",
        };
        let refused = Err(reason.to_owned());
        assert_eq!(list(other).await, refused, "{name}");
        let removed = manage(other, "uninstall", remove()).await;
        assert_eq!(removed, refused, "{name}");
    }
    let refused = r.mcp(&outside, SEND, send).await;
    assert_eq!(refused, Err("app_not_available".into()));
    assert_eq!(sent.lock().unwrap().len(), 1);

    let publish = json!({"appId": "bridge", "folder": data.join("published")});
    manage(&r.grant, "publish_prepare", publish).await.unwrap();
    let app = r.mcp(&r.grant, "goat_apps.get", json!({"appId": "bridge"}));
    let app = app.await.unwrap()["app"].clone();
    assert_eq!(app["secretBindings"].as_object().unwrap().len(), 2);
    said.lock().unwrap().push(app);
    let listed = r.rpc("list", json!({})).await;
    said.lock().unwrap().push(listed);
    let said = json!(*said.lock().unwrap()).to_string();
    assert!(!said.contains("canary"), "{said}");
    let mut folders = vec![data];
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                files += 1;
                for secret in [BEARER, KEY] {
                    let mut parts = bytes.windows(secret.len());
                    let found = parts.any(|part| part == secret.as_bytes());
                    assert!(!found, "{}", path.display());
                }
            }
        }
    }
    assert!(files > 10, "{files}");

    // The same store, Vault and bindings behind the hub that a GOAT starts with. None of it works there yet, for nobody.
    let data = &host.options().data_dir;
    let store = Arc::new(AppStore::open(data, Arc::new(now_ms)).unwrap());
    let closed = AppsHub::new(store, goat2_host_mcp_dispatch::goat_apps::parts(host));
    closed.serve(data);
    let refused = Err(NOT_YET.to_owned());
    let folder = json!({"path": folder.path()});
    for (action, args) in [
        ("bind_secret", bind("token", "BRIDGE_TOKEN")),
        ("bind_webhook", wake(json!({"botId": bot.bot_id}))),
        ("preview_local", folder.clone()),
        ("install_local", folder),
    ] {
        let by_window = closed.rpc(action, args.clone()).await;
        assert_eq!(by_window.map_err(|e| e.reason), refused, "{action}");
        assert_eq!(manage(&r.grant, action, args).await, refused, "{action}");
    }
    assert_eq!(r.mcp(&r.grant, READ, json!({})).await, refused);
    let call = json!({"appId": "bridge", "tool": "receive_messages"});
    let called = closed.rpc("call_tool", call).await;
    assert_eq!(called.map_err(|e| e.reason), refused);
    // It does not even say that the signature is missing.
    let unsigned = WebhookRequest {
        app_id: "bridge".into(),
        hook_id: "messages".into(),
        headers: BTreeMap::new(),
        body: b"{}".to_vec(),
        from: None,
    };
    let unknown = Err(WebhookRefusal::Unknown);
    assert_eq!(closed.webhook(unsigned).await, unknown);

    // A removal that comes again is not a second one.
    let again = json!({"appId": "bridge", "clientRequestId": "gone"});
    let again = || r.mcp(&r.grant, "goat_apps.uninstall", again.clone());
    let removed = again().await;
    assert!(removed.is_ok(), "{removed:?}");
    assert_eq!(again().await, removed);
}
