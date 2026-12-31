use async_trait::async_trait;
use goat2_contracts::goat_app::GoatAppCaller::{self, Bot, ExternalAcp, LocalAgent, Person};
use goat2_contracts::goat_app::GoatAppSource;
use goat2_contracts::{RunId, ThreadCard, ThreadId, ThreadKind};
use goat2_host_assets::app_bundle::archive::{names_and_text, repository_zip};
use goat2_host_store::apps::storage_id;
use goat2_host_store::artifacts::{ArtifactStore, ArtifactStoreConfig};

use super::sidecar::{Sidecar, SidecarError, SidecarSpec, Unpack};
use super::*;
use crate::api::Caller;

const SHA_1: &str = "1111111111111111111111111111111111111111";
const SHA_2: &str = "2222222222222222222222222222222222222222";

/// GitHub with one repository per commit.
struct Commits(HashMap<&'static str, Vec<u8>>);

#[async_trait]
impl AppSource for Commits {
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, SurfaceError> {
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

/// The manifest wishes for bots and outside clients. They see and reach the app only after a person says so,
/// and until then it looks to them as if it were not installed.
#[tokio::test]
async fn an_app_is_there_only_for_the_callers_a_person_let_in() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    const TOOL: &str = "app.goat_canvas.read_layers";
    for (who, open) in [
        (Person, true),
        (LocalAgent, true),
        (Bot, false),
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

#[test]
fn an_agent_counts_as_whoever_started_its_thread() {
    let card = |id: &str, patch: Value| -> ThreadCard {
        let mut card = json!({
            "id": id, "kind": "worker", "title": id, "projectId": null, "botId": null, "parent": null,
            "engine": {
                "providerInstanceId": "codex", "runtimeMode": "full-access", "cwd": "/repo",
                "modelSelection": { "instanceId": "codex", "model": "m" }
            },
            "status": "idle", "needsYou": null, "latestAnswerExcerpt": "", "followUpMode": "steer",
            "engineRef": null, "archivedAt": null, "createdAt": "2026-12-01T00:00:00Z",
            "updatedAt": "2026-12-01T00:00:00Z", "latestRunCompletedAt": null,
            "children": { "running": 0, "total": 0 }, "epoch": "e", "appliedSeq": 1, "cardSeq": 1
        });
        for (key, field) in patch.as_object().unwrap() {
            card[key] = field.clone();
        }
        serde_json::from_value(card).unwrap()
    };
    let below = |parent: &str| json!({"parent": {"threadId": parent, "byItemId": "item"}});
    let client = json!({"key": "oc_1", "label": "outside", "kind": "other", "transport": "mcp"});
    let launch = |by: &str, machine: Value| {
        json!({"kind": "user", "launchedBy": {
            "kind": "launch", "threadId": by, "environmentId": machine,
            "environmentLabel": null, "threadTitle": null
        }})
    };
    let cards = [
        card("person", json!({"kind": "user"})),
        card("child", below("person")),
        card("launched", launch("child", Value::Null)),
        card("outside", json!({"kind": "user", "originClient": client})),
        card("grandchild", below("outside")),
        card("orphan", below("deleted")),
        card("elsewhere", launch("person", json!("another-machine"))),
        card("bot", json!({"kind": "bot"})),
        card("work", launch("bot", Value::Null)),
    ];
    let who = |id: &str| {
        let caller = Caller {
            thread_id: ThreadId::new(id),
            run_id: RunId::new("run"),
            process_generation: 1,
            kind: ThreadKind::Worker,
        };
        let find = |id: &ThreadId| cards.iter().find(|card| card.id == *id).cloned();
        caller_of(&caller, find, |card| card.kind == ThreadKind::Bot)
    };
    for (expected, threads) in [
        (LocalAgent, ["person", "child", "launched"].as_slice()),
        (Bot, &["bot", "work"]),
        (
            ExternalAcp,
            &["outside", "grandchild", "orphan", "elsewhere", "unknown"],
        ),
    ] {
        for thread in threads {
            assert_eq!(who(thread), expected, "{thread}");
        }
    }
}
