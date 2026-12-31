//! Frames of installed apps: storage, the live feed and the relay of tool calls.

use goat2_contracts::goat_app::GoatAppSource;
use goat2_host_store::apps::{AppFile, Remix};
use goat2_host_store::artifacts::ArtifactStoreConfig;

use std::time::Duration;

use super::*;

struct Fixture {
    _dir: tempfile::TempDir,
    apps: Arc<AppStore>,
    svc: Arc<ArtifactRenderService>,
}

const PAGE: &str = "<!doctype html><p>canvas</p>";

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = ArtifactStore::open(ArtifactStoreConfig::new(dir.path(), "host-a"))
        .unwrap()
        .0;
    let apps = Arc::new(AppStore::open(dir.path(), system_clock()).unwrap());
    let manifest = json!({
        "schemaVersion": 1, "id": "canvas", "slug": "canvas", "name": "Canvas", "level": 1,
        "runtime": {"entry": "index.html", "wasm": true},
        "ui": {"slots": ["tab"], "defaultSlot": "tab"},
        "permissions": {"storage": true, "composerChip": true},
        "mcp": {"namespace": "app.canvas", "tools": [{"name": "read"}]}
    });
    let source = GoatAppSource {
        owner: "goat-si".into(),
        repo: "canvas".into(),
        commit_sha: "a".repeat(40),
    };
    let page = AppFile {
        path: "index.html".into(),
        bytes: PAGE.into(),
    };
    apps.install(&manifest.to_string(), &source, &[page])
        .unwrap();
    let svc = Arc::new(ArtifactRenderService::new(store, false));
    svc.set_apps(apps.clone());
    Fixture {
        _dir: dir,
        apps,
        svc,
    }
}

impl Fixture {
    fn open(&self) -> AppRender {
        let shell = ArtifactRenderShell {
            kind: ArtifactShellKind::Desktop,
            origin: Some("goat2://app".into()),
        };
        self.svc.open_app("canvas", &shell).unwrap()
    }

    fn call(&self, frame: &AppRender, op: &str, mut body: Value) -> Result<Value, StorageRefusal> {
        body["frameGeneration"] = json!(frame.render.frame_generation);
        self.svc
            .storage(handle(frame), op, body.to_string().as_bytes())
            .map(|answer| answer.value["value"].clone())
    }

    async fn events(&self, frame: &AppRender, since: Option<u64>) -> Result<Value, StorageRefusal> {
        let body = json!({"frameGeneration": frame.render.frame_generation, "since": since});
        self.svc
            .events(handle(frame), body.to_string().as_bytes())
            .await
            .map(|answer| answer.value["value"].clone())
    }
}

fn handle(frame: &AppRender) -> Option<&str> {
    frame.render.bridge_handle.as_deref()
}

#[test]
fn an_app_frame_keeps_its_own_storage_until_the_app_changes() {
    let f = fixture();
    let (one, two) = (f.open(), f.open());
    assert!(one.composer_chip && one.tools);
    let token = one.render.render_url.split('/').nth(4).unwrap();
    let (html, _) = f.svc.serve(token, RENDER_SLUG).unwrap();
    // The app's page lies whole inside the page that keeps it from going elsewhere.
    let (seal, page) = html.split_once(" srcdoc=\"").unwrap();
    assert!(seal.contains("parent.postMessage(ev.data,\"goat2://app\",ev.ports)"));
    assert!(seal.ends_with("<iframe sandbox=\"allow-scripts allow-forms\""));
    let page = page.strip_suffix("\"></iframe>").unwrap();
    assert!(
        !page.contains('"'),
        "nothing in the page ends its attribute"
    );
    let page = page.replace("&quot;", "\"").replace("&amp;", "&");
    assert!(page.starts_with("<!doctype html>"));
    assert!(page.contains("bridges:[\"storage\",\"composer\",\"tools\"]"));
    assert!(page.contains("__goatSandboxEgressLocked"));
    assert!(page.ends_with("<p>canvas</p>"));
    assert!(f.svc.runs_wasm(token));

    let set = |frame, value: &str, rev: u64, keep: bool| {
        let body = json!({"key": "doc", "value": value, "expectedRev": rev, "keepConflict": keep});
        f.call(frame, "set", body)
    };
    assert_eq!(set(&one, "a", 0, false).unwrap(), json!({"rev": 1}));
    let refused = set(&two, "b", 0, true).unwrap_err();
    assert_eq!((refused.status, refused.code), (409, "conflict"));
    assert_eq!(
        f.call(&two, "getWithRev", json!({"key": "doc"})).unwrap(),
        json!({"value": "a", "rev": 1})
    );
    let copies = f.call(&two, "keys", json!({"prefix": "conflict/doc/"}));
    assert_eq!(copies.unwrap().as_array().unwrap().len(), 1);
    // No artifact of this host holds any of it.
    assert_eq!(
        f.svc.store.kv().keys(&one.render.artifact_id).unwrap(),
        [""; 0]
    );

    // Changed code ends the frames of the old code.
    let remix = Remix::from([("index.html".into(), Some(b"<p>mine</p>".to_vec()))]);
    f.apps.remix("canvas", Some(&remix)).unwrap();
    assert_eq!(f.svc.serve(token, RENDER_SLUG), Err(RenderError::NotFound));
    f.svc.end_app("canvas");
    assert_eq!(set(&one, "c", 1, false), Err(StorageRefusal::FORBIDDEN));
    assert!(f.svc.state().generations.is_empty());
}

#[tokio::test]
async fn the_feed_names_who_changed_a_key() {
    let f = fixture();
    let (one, two) = (f.open(), f.open());
    let start = f.events(&one, None).await.unwrap()["seq"].as_u64();
    let waiting = f.events(&one, start);
    let writes = async {
        tokio::task::yield_now().await;
        f.call(&two, "set", json!({"key": "doc", "value": "x"}))
            .unwrap();
    };
    let (news, ()) = tokio::join!(waiting, writes);
    let news = news.unwrap();
    assert_eq!(
        news["events"],
        json!([{"type": "kv_changed", "appId": "canvas", "key": "doc", "rev": 1, "op": "set", "source": "frame"}])
    );
    f.call(&one, "delete", json!({"key": "doc", "expectedRev": 1}))
        .unwrap();
    let news = f.events(&one, news["seq"].as_u64()).await.unwrap();
    assert_eq!(news["events"][0]["op"], "delete");
    assert_eq!(news["events"][0]["source"], "self");
    // A position of another run of the host.
    assert_eq!(f.events(&one, Some(99)).await.unwrap()["reset"], true);
}

#[tokio::test]
async fn a_tool_call_goes_to_the_newest_open_frame_and_only_an_answer_ends_it_well() {
    let f = fixture();
    let call = |patience| {
        let args = json!({"page": 1});
        f.svc
            .call_app_tool("canvas", "read", args, Duration::from_millis(patience))
    };
    let older = f.open();
    let newest = f.open();
    // An open frame whose shell never waits cannot be reached.
    assert_eq!(call(50).await, Err(RelayError::NotOpen));
    let since = f.events(&older, None).await.unwrap()["seq"].as_u64();
    f.events(&newest, None).await.unwrap();

    let shell = async {
        let news = f.events(&newest, since).await.unwrap();
        let asked = news["events"][0].clone();
        assert_eq!(asked["type"], "app_tool_call");
        assert_eq!(
            (&asked["tool"], &asked["args"]),
            (&json!("read"), &json!({"page": 1}))
        );
        let id = asked["callId"].as_str().unwrap().to_owned();
        assert!(
            !f.svc
                .answer_app_tool("guess", ToolAnswer::Done(Value::Null))
        );
        assert!(
            f.svc
                .answer_app_tool(&id, ToolAnswer::Done(json!(["layer"])))
        );
        assert!(!f.svc.answer_app_tool(&id, ToolAnswer::Done(Value::Null)));
    };
    let (answer, ()) = tokio::join!(call(5_000), shell);
    assert_eq!(answer, Ok(json!(["layer"])));

    assert_eq!(call(50).await, Err(RelayError::Timeout));
    // The call that nobody waits for any more is not handed out later.
    assert_eq!(f.events(&newest, None).await.unwrap()["events"], json!([]));

    let closing = async {
        tokio::task::yield_now().await;
        f.svc.close_app_frame(handle(&newest).unwrap());
    };
    let (answer, ()) = tokio::join!(call(5_000), closing);
    assert_eq!(answer, Err(RelayError::NotOpen));
}
