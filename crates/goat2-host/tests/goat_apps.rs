//! GOAT apps on the live host: the person's HTTP routes and their token, a level 1 tool call from the MCP
//! router through an open frame and back, and the program of a level 2 app from its first call to its end.

// Links goat2-host-testkit: its pre-main constructor runs every git of this binary with the test config.
use goat2_host_testkit as _;

use std::sync::Arc;

use async_trait::async_trait;
use goat2_contracts::RuntimeMode;
use goat2_contracts::goat_app::GoatAppSource;
use goat2_host::api::{McpGrant, McpHost as _, SurfaceError, SurfaceResult, WsHost as _};
use goat2_host::core::Host;
use goat2_host::http_guard::HttpGuard;
use goat2_host::mcp::Service;
use goat2_host::mcp::circuit_breaker::{CircuitBreakerConfig, McpCircuitBreaker};
use goat2_host_assets::app_bundle::archive::repository_zip;
use goat2_host_mcp_dispatch::HostMcp as _;
use goat2_host_mcp_dispatch::mcp::extra_dispatch::test_support::{
    make_host_with_artifacts, start_thread_with_options,
};
use goat2_host_ports::apps::AppsHub;
use goat2_host_ports::apps::source::AppSource;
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
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, SurfaceError> {
        let manifest = json!({
            "schemaVersion": 1, "id": "canvas", "slug": "canvas", "name": "Canvas", "level": 1,
            "runtime": {"entry": "dist/index.html", "wasm": true},
            "ui": {"slots": ["tab"], "defaultSlot": "tab"},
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
        Ok(repository_zip(&source.commit_sha, &files))
    }
}

struct Rig {
    host: Host,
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
    let apps = goat2_host::apps::start_with(&host, Arc::new(Repository)).unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let cwd = workspace.path().display().to_string();
    let mode = RuntimeMode::FullAccess;
    let (thread_id, caller) =
        start_thread_with_options(&host, &codex, "apps", &cwd, mode, None, None).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let guard = HttpGuard::for_server(port);
    let routes = goat2_host::apps::router(Some(apps.clone()), TOKEN.into(), guard.clone())
        .merge(host.artifact_render_router())
        .layer(axum::middleware::from_fn_with_state(
            guard,
            goat2_host::http_guard::middleware,
        ));
    tokio::spawn(async move { axum::serve(listener, routes).await });
    Rig {
        service: Service::for_test(Arc::new(goat2_host_mcp_dispatch::McpSurface(host.clone()))),
        host,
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
    let up = file("dist/%2e%2e/%2e%2e/apps.sqlite").bearer_auth(TOKEN);
    assert_eq!(up.send().await.unwrap().status(), StatusCode::NOT_FOUND);

    // The started server mounts the same routes.
    let dir = tempfile::tempdir().unwrap();
    let running = goat2_host::server::start(fake_config::fake_config(dir.path()))
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{}/api/apps/rpc/list", running.ready.port);
    let list = |token: &str| r.http.post(&url).bearer_auth(token).send();
    assert_eq!(
        list("wrong").await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let listed: Value = list(&running.ui_token).await.unwrap().json().await.unwrap();
    assert_eq!(listed, json!({"apps": []}));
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

    r.rpc("close", json!({"bridgeHandle": handle})).await;
    assert_eq!(call().await, Err("app_not_open".into()));
}

/// The main bot of this host asks as itself: the host knows its thread, whatever the call says.
#[tokio::test]
async fn a_bot_reaches_no_app_until_a_person_lets_bots_in() {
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
        let called = r.host.mcp().dispatch_extra(&caller, TOOL, json!({}));
        match called.await.unwrap() {
            SurfaceResult::Error { error } => error.reason,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(as_bot().await, "app_not_available");
    let open = json!({"appId": "canvas", "permissions": {"bots": true}});
    r.rpc("set_permissions", open).await;
    assert_eq!(as_bot().await, "app_not_open");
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

    let open = json!({"appId": "canvas", "permissions": {"externalAcp": true}});
    r.rpc("set_permissions", open).await;
    let seen = r.mcp(&full, "goat_apps.discover", json!({})).await.unwrap();
    assert_eq!(seen["total"], 1);
    assert_eq!(
        r.mcp(&full, TOOL, json!({})).await,
        Err("app_not_open".into())
    );
    let reader = client("read-only");
    assert_eq!(
        r.mcp(&reader, TOOL, json!({})).await,
        Err("capability_denied".into())
    );
}

/// Started by the first call, shared by the next, gone after its idle time and started again by the call
/// after that. It refuses calls before the end of the handshake, as servers of the Python SDK do.
#[cfg(unix)]
#[tokio::test]
async fn a_program_starts_with_the_first_call_and_ends_when_nobody_uses_it() {
    use goat2_host_ports::apps::sidecar::{SidecarRunner as _, SidecarSpec, Unpack};
    use std::time::Duration;

    const PROGRAM: &str = r#"ready=no
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":"\([^"]*\)".*/\1/')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":"%s","result":{}}\n' "$id";;
    *'"method":"notifications/initialized"'*) ready=yes;;
    *) printf '{"jsonrpc":"2.0","id":"%s","result":{"pid":%s,"ready":"%s","host":"%s"}}\n' "$id" "$$" "$ready" "$GOAT2_DATA_DIR";;
  esac
done
"#;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("server.js"), PROGRAM).unwrap();
    let sidecars = goat2_host::apps::StdioSidecars::default();
    let spec = SidecarSpec {
        app_id: "sheets".into(),
        bundle_id: "one".into(),
        command: "sh".into(),
        args: vec!["server.js".into()],
        idle_timeout: Duration::from_millis(300),
    };
    let folder = dir.path().to_path_buf();
    let unpack = || -> Unpack {
        let folder = folder.clone();
        Box::new(move || Ok(folder))
    };
    let call = async || {
        let program = sidecars.start(&spec, unpack()).await.unwrap();
        program.call("sum", json!({})).await.unwrap()
    };
    // SAFETY: signal 0 only asks whether the process is there.
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    let gone = async |pid: i32| {
        let start = std::time::Instant::now();
        while alive(pid) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{pid} still runs"
            );
            tokio::time::sleep(Duration::from_millis(20)).await; // discipline-allow: test-fixed-sleep bounded poll of a condition, never a fixed wait
        }
    };

    let (one, two) = tokio::join!(call(), call());
    assert_eq!(one, two, "both calls reached one program");
    assert_eq!((&one["ready"], &one["host"]), (&json!("yes"), &json!("")));
    let first = one["pid"].as_i64().unwrap() as i32;
    let held = sidecars.start(&spec, unpack()).await.unwrap();
    tokio::time::sleep(spec.idle_timeout * 2).await; // discipline-allow: test-fixed-sleep the idle time itself passes while the program is in use
    assert!(alive(first), "a program in use is not idle");
    drop(held);
    gone(first).await;

    let again = call().await["pid"].as_i64().unwrap() as i32;
    assert_ne!(first, again);
    let _busy = sidecars.start(&spec, unpack()).await.unwrap();
    sidecars.stop("sheets").await;
    assert!(!alive(again), "stop returns once the program is gone");
}
