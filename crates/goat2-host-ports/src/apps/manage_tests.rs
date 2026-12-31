use async_trait::async_trait;
use goat2_contracts::goat_app::GoatAppCaller::{self, Bot, ExternalAcp, LocalAgent, Person};
use goat2_contracts::goat_app::GoatAppSource;
use goat2_host_assets::app_bundle::archive::{names_and_text, repository_zip};
use goat2_host_store::apps::storage_id;
use goat2_host_store::artifacts::{ArtifactStore, ArtifactStoreConfig};

use super::super::sidecar::{Sidecar, SidecarError, SidecarSpec, Unpack};
use super::super::*;

const SHA_1: &str = "1111111111111111111111111111111111111111";
const SHA_2: &str = "2222222222222222222222222222222222222222";

/// GitHub with one repository per commit.
struct Commits(HashMap<&'static str, Vec<u8>>);

#[async_trait]
impl AppSource for Commits {
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, Box<SurfaceError>> {
        let archive = self.0.get(source.commit_sha.as_str()).cloned();
        archive.ok_or_else(|| refusal(ErrorCode::NotFound, "source_not_found", ""))
    }
}

/// Programs that answer with the code they were started with.
#[derive(Default)]
struct Programs(Mutex<Vec<String>>);

struct Program(Unpack);

#[async_trait]
impl SidecarRunner for Programs {
    async fn open(
        &self,
        spec: SidecarSpec,
        unpack: Unpack,
    ) -> Result<Arc<dyn Sidecar>, SidecarError> {
        self.0
            .lock()
            .unwrap()
            .push(format!("open {}", spec.command));
        Ok(Arc::new(Program(unpack)))
    }
    async fn stop(&self, app_id: &str) {
        self.0.lock().unwrap().push(format!("stop {app_id}"));
    }
    async fn stop_all(&self) {}
}

#[async_trait]
impl Sidecar for Program {
    async fn call(&self, tool: &str, _args: Value) -> Result<Value, SidecarError> {
        let code = std::fs::read_to_string((self.0)()?.join("server.js"));
        Ok(json!([tool, code.unwrap()]))
    }
}

fn web_app() -> Value {
    json!({
        "schemaVersion": 1, "id": "goat-canvas", "slug": "goat_canvas", "name": "GOAT Canvas",
        "description": "Design canvas", "level": 1, "runtime": {"entry": "dist/index.html"},
        "ui": {"slots": ["tab"], "defaultSlot": "tab"},
        "permissions": {"storage": true, "bots": true, "externalAcp": true},
        "mcp": {"namespace": "app.goat_canvas", "tools": [
            {"name": "read_layers", "description": "Read the layers", "inputSchema": {"type": "object", "properties": {"frame": {}}}}
        ]}
    })
}

fn program_app() -> Value {
    json!({
        "schemaVersion": 1, "id": "sheets", "slug": "sheets", "name": "Sheets", "level": 2,
        "runtime": {"sidecar": {"command": "node", "args": ["server.js"]}},
        "ui": {"slots": ["tab"], "defaultSlot": "tab"},
        "mcp": {"namespace": "app.sheets", "tools": [{"name": "sum"}]}
    })
}

struct Rig {
    _dir: tempfile::TempDir,
    hub: Arc<AppsHub>,
    programs: Arc<Programs>,
}

fn rig(commits: &[(&'static str, Value, &str)]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let commits = commits.iter().map(|(sha, manifest, code)| {
        let manifest = manifest.to_string();
        let files: [(&str, &[u8]); 3] = [
            ("goat-app.json", manifest.as_bytes()),
            ("dist/index.html", b"<p>page</p>"),
            ("server.js", code.as_bytes()),
        ];
        (*sha, repository_zip(sha, &files))
    });
    let artifacts = ArtifactStore::open(ArtifactStoreConfig::new(dir.path(), "host")).unwrap();
    let render = Arc::new(ArtifactRenderService::new(artifacts.0, false));
    let store = Arc::new(AppStore::open(dir.path(), Arc::new(now_ms)).unwrap());
    let programs = Arc::new(Programs::default());
    let source = Arc::new(Commits(commits.collect()));
    let hub = AppsHub::new(store, Some(render), programs.clone(), source);
    Rig {
        _dir: dir,
        hub,
        programs,
    }
}

impl Rig {
    async fn rpc(&self, op: &str, body: Value) -> Result<Value, String> {
        self.hub.rpc(op, body).await.map_err(|e| e.reason)
    }

    async fn install(&self) -> Value {
        let body = json!({"repoUrl": "https://github.com/goat-si/app", "commitSha": SHA_1});
        self.rpc("install_github", body).await.unwrap()["app"].clone()
    }

    async fn call(&self, who: GoatAppCaller, path: &str) -> Result<Value, String> {
        let done = self.hub.dispatch(who, path, json!({})).await;
        done.map(|v| v["result"].clone()).map_err(|e| e.reason)
    }

    async fn seen(&self, who: GoatAppCaller, query: &str) -> Value {
        let args = json!({ "query": query });
        let found = self.hub.dispatch(who, "goat_apps.discover", args);
        found.await.unwrap()["apps"].clone()
    }

    fn programs(&self) -> Vec<String> {
        std::mem::take(&mut self.programs.0.lock().unwrap())
    }
}

/// The owner's bots reach an app like the owner's agents. An outside client sees and reaches it only after a person
/// says so, whatever the manifest wishes, and until then it looks as if it were not installed.
#[tokio::test]
async fn an_app_is_there_only_for_the_callers_a_person_let_in() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    const TOOL: &str = "app.goat_canvas.read_layers";
    for (who, open) in [
        (Person, true),
        (LocalAgent, true),
        (Bot, true),
        (ExternalAcp, false),
    ] {
        let seen = r.seen(who, "").await;
        assert_eq!(seen.as_array().unwrap().len(), usize::from(open), "{who:?}");
        let expected = if open {
            "app_not_open"
        } else {
            "app_not_available"
        };
        assert_eq!(r.call(who, TOOL).await, Err(expected.into()), "{who:?}");
    }
    let bots_off = json!({"appId": "goat-canvas", "permissions": {"bots": false}});
    r.rpc("set_permissions", bots_off).await.unwrap();
    let missing = r.hub.dispatch(Bot, "app.nowhere.read_layers", json!({}));
    let closed = r.hub.dispatch(Bot, TOOL, json!({}));
    assert_eq!(missing.await.unwrap_err(), closed.await.unwrap_err());

    for (grant, who, other) in [
        ("externalAcp", ExternalAcp, Bot),
        ("bots", Bot, ExternalAcp),
    ] {
        let set = |on| json!({"appId": "goat-canvas", "permissions": {grant: on}});
        r.rpc("set_permissions", set(true)).await.unwrap();
        assert_eq!(r.call(who, TOOL).await, Err("app_not_open".into()));
        assert_eq!(r.seen(other, "canvas").await, json!([]), "{grant}");
        r.rpc("set_permissions", set(false)).await.unwrap();
    }
    let network = json!({"appId": "goat-canvas", "permissions": {"network": true}});
    assert_eq!(
        r.rpc("set_permissions", network).await,
        Err("invalid_app".into())
    );

    // The list stays short; one named tool brings its arguments.
    let listed = r.seen(LocalAgent, "design canvas").await;
    assert_eq!(listed[0]["slots"], json!(["tab"]));
    assert_eq!(listed[0]["tools"][0]["path"], TOOL);
    assert!(listed[0]["tools"][0].get("inputSchema").is_none());
    let named = r.seen(LocalAgent, TOOL).await;
    assert!(named[0]["tools"][0]["inputSchema"]["properties"]["frame"].is_object());
    assert_eq!(r.seen(LocalAgent, "spreadsheet").await, json!([]));
}

#[tokio::test(start_paused = true)]
async fn an_open_frame_that_never_answers_is_a_timeout() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    let shell = json!({"kind": "desktop", "origin": "goat2://app"});
    let open = json!({"appId": "goat-canvas", "shell": shell});
    let frame = r.rpc("open", open).await.unwrap();
    assert_eq!(frame["tools"], true);
    let poll = json!({"frameGeneration": frame["frameGeneration"]}).to_string();
    let render = r.hub.render.as_ref().unwrap();
    let handle = frame["bridgeHandle"].as_str();
    render.events(handle, poll.as_bytes()).await.unwrap();
    let called = r.call(LocalAgent, "app.goat_canvas.read_layers").await;
    assert_eq!(called, Err("app_tool_timeout".into()));
}

/// The program of an app starts only after a person allowed that exact bundle, and ends with every change.
#[tokio::test]
async fn a_program_runs_only_the_code_a_person_agreed_to() {
    let mut wider = program_app();
    wider["runtime"]["sidecar"]["args"] = json!(["server.js", "--all"]);
    let r = rig(&[(SHA_1, program_app(), "v1"), (SHA_2, wider, "v2")]);
    let app = r.install().await;
    assert_eq!(app["notGranted"], json!(["sidecar"]));
    const SUM: &str = "app.sheets.sum";
    let needs_consent = Err("sidecar_consent_required".into());
    assert_eq!(r.call(LocalAgent, SUM).await, needs_consent);

    let consent =
        |bundle: &Value| json!({"appId": "sheets", "sidecarConsent": true, "bundleId": bundle});
    let blind = r.rpc("set_permissions", consent(&json!("other"))).await;
    assert_eq!(blind, Err("invalid_app".into()));
    assert!(r.programs().iter().all(|p| !p.starts_with("open")));
    r.rpc("set_permissions", consent(&app["bundleId"]))
        .await
        .unwrap();
    assert_eq!(r.call(LocalAgent, SUM).await, Ok(json!(["sum", "v1"])));

    let update = json!({"appId": "sheets", "commitSha": SHA_2});
    let updated = r.rpc("update_sha", update).await.unwrap();
    assert_eq!(updated["app"]["sidecarConsentAccepted"], false);
    assert!(r.programs().ends_with(&["stop sheets".into()]));
    assert_eq!(r.call(LocalAgent, SUM).await, needs_consent);

    r.rpc("uninstall", json!({"appId": "sheets"}))
        .await
        .unwrap();
    assert_eq!(
        r.call(LocalAgent, SUM).await,
        Err("app_not_available".into())
    );
}

/// What a person keeps in an app never leaves with its code.
#[tokio::test]
async fn publishing_exports_the_code_and_none_of_the_storage() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    let id = storage_id("goat-canvas");
    let private = "a private drawing";
    r.hub.store.kv().set(&id, "doc-of-jun", private).unwrap();
    let ready = r.rpc("publish_prepare", json!({"appId": "goat-canvas"}));
    let ready = ready.await.unwrap()["publish"].clone();
    assert_eq!(ready["files"], json!(["goat-app.json", "dist/index.html"]));
    assert_eq!(ready["excludedUserDataKeys"], 1);
    assert_eq!(ready["visibility"], "private");
    let zip = r.hub.export("goat-canvas".into()).await.unwrap();
    let mut exported = names_and_text(&zip);
    exported.sort();
    assert_eq!(exported.len(), 2);
    assert_eq!(
        exported[0],
        ("dist/index.html".into(), "<p>page</p>".into())
    );
    assert!(
        exported
            .iter()
            .all(|(name, text)| !name.contains("doc-of-jun") && !text.contains(private))
    );
}

/// Writes a project folder with this manifest and one program file.
fn folder(dir: &Path, manifest: &Value, code: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("goat-app.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("server.js"), code).unwrap();
    dir.display().to_string()
}

/// A folder is installed only as it was previewed. The same folder again is the app's next version, and what a person
/// allowed for the program before does not count for the new one.
#[tokio::test]
async fn a_folder_installs_what_was_previewed_and_updates_itself() {
    let r = rig(&[]);
    let mut events = r.hub.window_events();
    let at = r._dir.path().join("project");
    let path = folder(&at, &program_app(), "v1");
    let preview = r.rpc("preview_local", json!({"path": path})).await.unwrap();
    assert_eq!(preview["path"], path);
    assert_eq!(preview["bundleBytes"], 2);
    assert_eq!(preview["manifest"]["mcp"]["namespace"], "app.sheets");
    let install = |bundle: &Value| json!({"path": path, "bundleId": bundle});
    folder(&at, &program_app(), "v2");
    let stale = r.rpc("install_local", install(&preview["bundleId"])).await;
    assert_eq!(stale, Err("bundle_changed".into()));

    let preview = r.rpc("preview_local", json!({"path": path})).await.unwrap();
    let installed = r.rpc("install_local", install(&preview["bundleId"])).await;
    let app = installed.unwrap()["app"].clone();
    assert_eq!(app["bundleId"], preview["bundleId"]);
    assert_eq!(app["source"]["kind"], "local_dir");
    let heard = events.try_recv().unwrap();
    assert_eq!(
        json!(heard),
        json!({"type": "goat_apps.changed", "appId": "sheets"})
    );
    let consent = json!({"appId": "sheets", "sidecarConsent": true, "bundleId": app["bundleId"]});
    r.rpc("set_permissions", consent).await.unwrap();
    let sum = || r.call(LocalAgent, "app.sheets.sum");
    assert_eq!(sum().await, Ok(json!(["sum", "v2"])));

    folder(&at, &program_app(), "v3");
    let next = r.rpc("install_local", json!({"path": path})).await.unwrap();
    assert_ne!(next["app"]["bundleId"], app["bundleId"]);
    assert_eq!(sum().await, Err("sidecar_consent_required".into()));
    let by_commit = json!({"appId": "sheets", "commitSha": SHA_1});
    assert_eq!(
        r.rpc("update_sha", by_commit).await,
        Err("invalid_request".into())
    );
    let elsewhere = folder(&r._dir.path().join("copy"), &program_app(), "v3");
    let taken = r.rpc("install_local", json!({"path": elsewhere})).await;
    assert_eq!(taken, Err("already_installed".into()));

    let remix = async |body: Value| r.rpc("remix_local", body).await;
    assert!(remix(json!({"appId": "sheets"})).await.is_err());
    let mine = remix(json!({"appId": "sheets", "action": "enable"})).await;
    let mine = mine.unwrap()["app"]["remix"].clone();
    assert_eq!(
        (&mine["active"], &mine["modifiedFiles"]),
        (&json!(true), &json!([]))
    );
    r.rpc("install_local", json!({"path": path})).await.unwrap();
    let files = json!([{"path": "server.js", "text": "mine"}]);
    let own = json!({"appId": "sheets", "files": files});
    let own = remix(own).await.unwrap();
    assert_eq!(own["app"]["remix"]["modifiedFiles"], json!(["server.js"]));
    assert_eq!(own["remix"]["modifiedFiles"], json!(["server.js"]));
    let again = r.rpc("install_local", json!({"path": path})).await;
    assert_eq!(again, Err("remix_active".into()));
    let reset = remix(json!({"appId": "sheets", "action": "reset"})).await;
    assert_eq!(reset.unwrap()["app"].get("remix"), None);
}

/// An app without a page or a program, and everything its owner sets in a window.
#[tokio::test]
async fn an_owner_connects_an_app_that_has_no_page() {
    let r = rig(&[]);
    let manifest = json!({
        "schemaVersion": 1, "id": "bridge", "slug": "bridge", "name": "Bridge", "level": 2,
        "runtime": {"remoteMcp": {"url": "https://a.example.com/mcp", "auth": "bearer_secret"}},
        "secrets": [
            {"slot": "token", "target": "remote_mcp_bearer"}, {"slot": "key", "target": "webhook_hmac"}
        ],
        "webhooks": [{"id": "in", "secretSlot": "key"}],
        "mcp": {"namespace": "app.bridge", "tools": [{"name": "send"}]}
    });
    let path = folder(&r._dir.path().join("bridge"), &manifest, "");
    let app = r.rpc("install_local", json!({"path": path})).await.unwrap()["app"].clone();
    assert_eq!(app["manifest"].get("ui"), None);
    assert_eq!(
        (&app["bundleBytes"], &app["railPinned"]),
        (&json!(0), &json!(false))
    );

    let set = async |op: &str, mut body: Value| {
        body["appId"] = json!("bridge");
        r.rpc(op, body).await.map(|done| done["app"].clone())
    };
    let refused = |reason: &str| Err(reason.into());
    let pin = json!({"slot": "rail", "pinned": true});
    assert_eq!(set("pin_rail", pin).await, refused("invalid_app"));
    let bound = set(
        "bind_secret",
        json!({"slot": "token", "vaultKeyRef": "bridge-token"}),
    )
    .await;
    assert_eq!(
        bound.unwrap()["secretBindings"],
        json!({"token": "bridge-token"})
    );
    let no_ref = json!({"slot": "token", "vaultKey": "bridge-token"});
    assert_eq!(set("bind_secret", no_ref).await, refused("invalid_request"));

    let allow = json!({"network": {"allowlist": ["https://a.example.com"]}});
    let mut server = json!({"url": "https://a.example.com/v2/mcp", "auth": "oauth2"});
    let bridge = json!({"remoteMcp": server, "network": {"allowlist": []}});
    let app = set("set_bridge", bridge).await.unwrap();
    // The answer names the secret that goes there, also when the owner did not.
    server["secretSlot"] = json!("token");
    assert_eq!(app["manifest"]["runtime"]["remoteMcp"], server);
    assert_eq!(app["manifest"]["network"], allow["network"]);
    assert_eq!(app["permissions"]["network"], true);
    assert_eq!(app["secretBindings"], json!({"token": "bridge-token"}));
    assert_eq!(
        set("set_bridge", json!({})).await,
        refused("invalid_request")
    );
    let away = json!({"network": {"allowlist": []}});
    let app = set("set_bridge", away).await.unwrap();
    assert_eq!(app["permissions"]["network"], false);
    let on = json!({"permissions": {"network": true}});
    assert_eq!(set("set_permissions", on).await, refused("invalid_app"));

    let wake = json!({"hookId": "in", "target": {"threadId": "thr_1"}});
    let app = set("bind_webhook", wake).await.unwrap();
    assert_eq!(app["webhookBindings"], json!({"in": {"threadId": "thr_1"}}));
    let nobody = json!({"hookId": "in", "target": null});
    let app = set("bind_webhook", nobody).await.unwrap();
    assert_eq!(app["webhookBindings"], json!({}));
    let tool = |name: &str| json!({"tool": name, "args": {}});
    assert_eq!(
        set("call_tool", tool("wipe")).await,
        refused("app_not_available")
    );
    assert_eq!(
        set("call_tool", tool("send")).await,
        refused("app_not_connected")
    );
}
