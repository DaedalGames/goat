use std::sync::Arc;

use goat2_contracts::goat_app::{GoatAppBridge, GoatAppSource};
use serde_json::json;

use super::*;

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn store() -> (tempfile::TempDir, AppStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStore::open(dir.path(), Arc::new(|| 7)).unwrap();
    (dir, store)
}

fn manifest(id: &str, max_bytes: u64) -> String {
    let slug = id.replace('-', "_");
    json!({
        "schemaVersion": 1, "id": id, "slug": slug, "name": id, "level": 2,
        "runtime": {"entry": "index.html", "bundleMaxBytes": max_bytes, "sidecar": {"command": "node"}},
        "ui": {"slots": ["tab"], "defaultSlot": "tab"},
        "permissions": {"storage": true}
    })
    .to_string()
}

fn source(commit_sha: &str) -> GoatAppOrigin {
    let source = GoatAppSource {
        owner: "goat-si".into(),
        repo: "app".into(),
        commit_sha: commit_sha.into(),
    };
    source.into()
}

fn file(path: &str, text: &str) -> AppFile {
    AppFile {
        path: path.into(),
        bytes: text.into(),
    }
}

fn blob_count(dir: &tempfile::TempDir) -> usize {
    fn walk(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| if path.is_dir() { walk(&path) } else { 1 })
            .sum()
    }
    walk(&dir.path().join("apps/blobs"))
}

#[test]
fn equal_files_are_stored_once_and_go_with_their_last_app() {
    let (dir, store) = store();
    let page = file("index.html", "<p>same</p>");
    for id in ["one", "two"] {
        let own = file("own.js", id);
        store
            .install(&manifest(id, 1000), &source(SHA_A), &[page.clone(), own])
            .unwrap();
    }
    assert_eq!(blob_count(&dir), 3);
    assert!(matches!(
        store.install(&manifest("one", 1000), &source(SHA_B), std::slice::from_ref(&page)),
        Err(AppStoreError::AlreadyInstalled { place, .. }) if place == "goat-si/app"
    ));
    let kept = |app: &str| store.kv().get(&storage_id(app), "doc").unwrap();
    store.kv().set(&storage_id("one"), "doc", "mine").unwrap();
    store.kv().set(&storage_id("two"), "doc", "too").unwrap();
    store.uninstall("one").unwrap();
    assert_eq!((kept("one"), kept("two")), (None, Some("too".into())));
    let two = store.get("two").unwrap();
    assert_eq!(
        store.read_file(&two.files["index.html"]).unwrap(),
        page.bytes
    );
    store.uninstall("two").unwrap();
    assert_eq!(blob_count(&dir), 0);
}

#[test]
fn a_bundle_over_its_limit_or_with_another_kind_of_file_is_refused() {
    let (dir, store) = store();
    let page = file("index.html", "12345");
    let install = |files: &[AppFile]| store.install(&manifest("app", 8), &source(SHA_A), files);
    for extra in [
        file("a.js", "1234"),
        file("run.exe", "1"),
        file("../up.js", "1"),
        file("goat-app.json", "1"),
    ] {
        assert!(matches!(
            install(&[page.clone(), extra]),
            Err(AppStoreError::Invalid(_))
        ));
    }
    assert_eq!(blob_count(&dir), 0);
    install(&[page, file("a.js", "123")]).unwrap();
    // A remix cannot pass the limit either, and a refused one changes nothing.
    let more = Remix::from([("b.js".into(), Some(b"1".to_vec()))]);
    assert!(store.remix("app", Some(&more)).is_err());
    assert!(store.get("app").unwrap().modified.is_empty());
    drop(store);
    std::fs::write(dir.path().join("apps/blobs/sha256/.DS_Store"), b"Finder").unwrap();
    let store = AppStore::open(dir.path(), Arc::new(|| 7)).unwrap();
    std::fs::remove_file(dir.path().join("apps/blobs/sha256/.DS_Store")).unwrap();
    assert_eq!(
        blob_count(&dir),
        2,
        "the refused file is gone after a restart"
    );
    assert_eq!(store.list().unwrap().len(), 1);
}

/// A remix lies over the pin and survives an update. Consent to run the program is for one exact
/// bundle, so either change ends it.
#[test]
fn a_remix_keeps_the_pin_and_other_code_ends_the_consent() {
    let (_dir, store) = store();
    let app = manifest("app", 1000);
    let v1 = [file("index.html", "v1"), file("server.js", "run v1")];
    store.install(&app, &source(SHA_A), &v1).unwrap();
    let consent = || {
        let allow = |app: &mut AppRecord| {
            app.consent(true);
            Ok(())
        };
        store.configure("app", allow).unwrap()
    };
    let installed = store.get("app").unwrap();
    assert_eq!(bundle_id(&app, &v1).unwrap(), installed.bundle_id);
    assert!(!store.get("app").unwrap().sidecar_consented());
    assert!(consent().sidecar_consented());

    let mine = Remix::from([("server.js".into(), Some(b"run mine".to_vec()))]);
    let remixed = store.remix("app", Some(&mine)).unwrap();
    assert_eq!(remixed.source, source(SHA_A));
    assert_eq!(remixed.modified, ["server.js"]);
    assert!(!remixed.sidecar_consented());

    assert!(consent().sidecar_consented());
    let v2 = [file("index.html", "v2"), file("server.js", "run v2")];
    let mut wider: serde_json::Value = serde_json::from_str(&app).unwrap();
    wider["mcp"] = json!({"namespace": "app.app", "tools": [{"name": "wipe"}]});
    let updated = store
        .update(&wider.to_string(), &source(SHA_B), &v2)
        .unwrap();
    assert!(!updated.sidecar_consented());
    assert!(updated.permissions.storage && !updated.permissions.local_agent);
    assert_eq!(updated.info().not_granted, ["localAgent", "sidecar"]);
    let text = |app: &AppRecord, path: &str| store.read_file(&app.files[path]).unwrap();
    assert_eq!(text(&updated, "index.html"), b"v2");
    assert_eq!(text(&updated, "server.js"), b"run mine");

    let reset = store.remix("app", None).unwrap();
    assert_eq!(text(&reset, "server.js"), b"run v2");
    let elsewhere = GoatAppOrigin::Folder {
        path: "/other".into(),
    };
    assert!(store.update(&app, &elsewhere, &v2).is_err());
}

fn bridge_manifest(url: &str) -> String {
    json!({
        "schemaVersion": 1, "id": "app", "slug": "app", "name": "app", "level": 2,
        "runtime": {"remoteMcp": {"url": url, "auth": "bearer_secret"}},
        "secrets": [
            {"slot": "token", "target": "remote_mcp_bearer"}, {"slot": "key", "target": "webhook_hmac"}
        ],
        "webhooks": [{"id": "in", "secretSlot": "key"}],
        "permissions": {"network": true}
    })
    .to_string()
}

fn bridge_to(url: &str) -> GoatAppBridge {
    let bridge = json!({"remoteMcp": {"url": url, "auth": "bearer_secret"}});
    serde_json::from_value(bridge).unwrap()
}

/// The owner binds a secret for the place they see. Neither another address, nor an update, nor an older GOAT that
/// updates the app without knowing the settings takes it elsewhere.
#[test]
fn a_bearer_stays_with_the_origin_it_was_bound_for() {
    let (dir, store) = store();
    let (one, two) = ("https://one.example.com/mcp", "https://two.example.com/mcp");
    store
        .install(&bridge_manifest(one), &source(SHA_A), &[])
        .unwrap();
    let bind = |app: &mut AppRecord| {
        app.bind_secret("token", Some("bridge-token".into()))?;
        app.bind_secret("key", Some("bridge-key".into()))
    };
    let app = store.configure("app", bind).unwrap();
    assert_eq!(app.vault_key("token"), Some("bridge-token"));
    assert_eq!(
        app.server(),
        None,
        "nothing is reached before the owner says so"
    );
    assert_eq!(app.info().not_granted, ["network"]);
    assert!(
        store
            .configure("app", |app| app.bind_secret("other", None))
            .is_err()
    );

    // The author moves the server. The network and the secret stay behind.
    let set = |url: &'static str| move |app: &mut AppRecord| app.set_bridge(bridge_to(url));
    let allow = |app: &mut AppRecord| {
        app.permissions.network = true;
        Ok(())
    };
    store.configure("app", allow).unwrap();
    let moved = (store.update(&bridge_manifest(two), &source(SHA_B), &[])).unwrap();
    assert_eq!((moved.server(), moved.vault_key("token")), (None, None));
    assert_eq!(moved.vault_key("key"), Some("bridge-key"));
    let back = store.configure("app", set(one)).unwrap();
    assert_eq!(back.server().unwrap().url, one);
    assert_eq!(back.vault_key("token"), Some("bridge-token"));
    // The owner's own address outlives an update, and the window reads it in the manifest.
    let updated = (store.update(&bridge_manifest(two), &source(SHA_A), &[])).unwrap();
    let info = json!(updated.info());
    assert_eq!(info["manifest"]["runtime"]["remoteMcp"]["url"], one);
    assert_eq!(
        info["manifest"]["network"]["allowlist"],
        json!(["https://one.example.com"])
    );
    assert_eq!(
        info["secretBindings"],
        json!({"token": "bridge-token", "key": "bridge-key"})
    );
    assert!(updated.manifest_text.contains(two));

    // A store of the older GOAT: the same file, without the table.
    store.db().execute_batch("DROP TABLE app_settings").unwrap();
    drop(store);
    let store = AppStore::open(dir.path(), Arc::new(|| 7)).unwrap();
    let app = store.get("app").unwrap();
    assert_eq!(
        (app.vault_key("key"), app.settings.clone()),
        (None, AppSettings::default())
    );
    // Bound before there is a server: the first address the owner names gets it, the next one does not.
    let unset = GoatAppBridge::default();
    store.configure("app", |app| app.set_bridge(unset)).unwrap();
    let bound = store.configure("app", bind).unwrap();
    assert!(!bound.permissions.network);
    let here = "http://127.0.0.1:4000/mcp";
    let first = store.configure("app", set(here)).unwrap();
    assert_eq!(first.vault_key("token"), Some("bridge-token"));
    let second = store.configure("app", set(two)).unwrap();
    assert_eq!(second.vault_key("token"), None);
    store.uninstall("app").unwrap();
    let left = store
        .db()
        .query_row("SELECT count(*) FROM app_settings", [], |row| row.get(0));
    assert_eq!(left, Ok(0));

    // Bound while the app had no server. An update brings one, and the owner reads "unbound" beside it. Saving that
    // address does not bring the secret back.
    let mut without: serde_json::Value = serde_json::from_str(&bridge_manifest(one)).unwrap();
    without["runtime"] = json!({});
    let without = without.to_string();
    store.install(&without, &source(SHA_A), &[]).unwrap();
    store.configure("app", bind).unwrap();
    let brought = (store.update(&bridge_manifest(one), &source(SHA_B), &[])).unwrap();
    assert_eq!(brought.vault_key("token"), None);
    let saved = store.configure("app", set(one)).unwrap();
    assert_eq!(saved.vault_key("token"), None);
    assert_eq!(saved.vault_key("key"), Some("bridge-key"));
}
