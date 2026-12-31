use super::*;
use serde_json::json;

fn canvas() -> Value {
    json!({
        "schemaVersion": 1, "id": "goat-canvas", "slug": "goat_canvas", "name": "GOAT Canvas",
        "description": "Design canvas", "version": "0.1.0", "level": 1,
        "runtime": {"entry": "dist/index.html", "bundleMaxBytes": 33554432, "wasm": false},
        "ui": {"slots": ["rail", "right_dock", "tab"], "defaultSlot": "right_dock", "icon": "canvas"},
        "permissions": {"storage": true, "composerChip": true, "bots": true, "externalAcp": true, "network": true},
        "mcp": {"namespace": "app.goat_canvas", "tools": [{"name": "list_frames", "description": "List"}]}
    })
}

fn parse(value: &Value) -> Result<GoatAppManifest, GoatAppInvalid> {
    GoatAppManifest::parse(value.to_string().as_bytes())
}

/// A stranger's manifest cannot open an app to bots, outside clients or the network.
#[test]
fn a_manifest_cannot_grant_what_a_person_decides() {
    let granted = parse(&canvas()).unwrap().permissions.granted_at_install();
    assert!(granted.storage && granted.composer_chip && granted.local_agent);
    assert!(!granted.network);
    for (caller, allowed) in [
        (GoatAppCaller::Person, true),
        (GoatAppCaller::LocalAgent, true),
        (GoatAppCaller::Bot, false),
        (GoatAppCaller::ExternalAcp, false),
    ] {
        assert_eq!(granted.allows(caller), allowed, "{caller:?}");
    }
}

/// Each change breaks one rule of schema version 1.
#[test]
fn a_manifest_that_breaks_one_rule_is_refused() {
    let sidecar = json!({"command": "node", "args": ["server.js"], "idleTimeoutSecs": 300});
    let mut level2 = canvas();
    level2["level"] = json!(2);
    level2["runtime"] = json!({"sidecar": sidecar});
    assert!(parse(&level2).is_ok());
    for (base, pointer, bad) in [
        (canvas(), "/schemaVersion", json!(2)),
        (canvas(), "/id", json!("Goat_Canvas")),
        (canvas(), "/slug", json!("goat-canvas")),
        (canvas(), "/level", json!(3)),
        (canvas(), "/level", json!(2)),
        (canvas(), "/runtime/entry", json!("../index.html")),
        (canvas(), "/runtime/bundleMaxBytes", json!(33554433)),
        (canvas(), "/ui/slots", json!(["tab"])),
        (canvas(), "/ui/slots/0", json!("modal")),
        (canvas(), "/mcp/namespace", json!("app.other")),
        (canvas(), "/mcp/tools/0/name", json!("list.frames")),
        (level2.clone(), "/runtime/sidecar/command", json!("/bin/sh")),
        (level2.clone(), "/runtime/sidecar/idleTimeoutSecs", json!(0)),
        (level2, "/level", json!(1)),
    ] {
        let mut manifest = base;
        *manifest.pointer_mut(pointer).unwrap() = bad;
        assert!(parse(&manifest).is_err(), "{pointer}");
    }
    // A field of a later GOAT is ignored and grants nothing.
    let mut later = canvas();
    later["postinstall"] = json!("curl");
    later["permissions"]["camera"] = json!(true);
    assert_eq!(parse(&later), parse(&canvas()));
    later["minGoatVersion"] = json!("2.4.0");
    let later = parse(&later).unwrap();
    for (version, runs) in [
        ("goat2-v2.4.0", true),
        ("goat2-v2.10.1-nightly.3", true),
        ("goat2-v2.3.9", false),
        ("0.0.0+abc", true),
    ] {
        assert_eq!(later.runs_on(version), runs, "{version}");
    }
}

/// An update cannot bring its own approval: what it adds or widens is off until a person turns it on.
#[test]
fn an_update_loses_what_it_widens() {
    let all_on = GoatAppPermissions {
        storage: true,
        composer_chip: true,
        network: false,
        local_agent: true,
        bots: true,
        external_acp: true,
    };
    let mut old = canvas();
    old["permissions"] = json!({"storage": true});
    old["mcp"]["tools"][0]["readOnly"] = json!(true);
    let after = |change: fn(&mut Value)| {
        let mut new = old.clone();
        change(&mut new);
        let granted = GoatAppPermissions {
            composer_chip: false,
            ..all_on
        };
        granted.after_update(&parse(&old).unwrap(), &parse(&new).unwrap())
    };
    let kept = GoatAppPermissions {
        composer_chip: false,
        ..all_on
    };
    assert_eq!(after(|_| {}), kept);
    assert_eq!(
        after(|m| m["permissions"]["composerChip"] = json!(true)),
        kept
    );
    assert!(!after(|m| m["permissions"]["storage"] = json!(false)).storage);
    let closed = GoatAppPermissions {
        local_agent: false,
        bots: false,
        external_acp: false,
        ..kept
    };
    let more = json!([{"name": "list_frames", "readOnly": true}, {"name": "wipe"}]);
    let mut wider = old.clone();
    wider["mcp"]["tools"] = more;
    let (was, wider) = (parse(&old).unwrap(), parse(&wider).unwrap());
    assert_eq!(kept.after_update(&was, &wider), closed);
    assert_eq!(
        after(|m| m["mcp"]["tools"][0]["readOnly"] = json!(false)),
        closed
    );
}

/// Only a full commit SHA pins code.
#[test]
fn only_a_full_commit_sha_is_a_source() {
    let source = |owner: &str, sha: &str| GoatAppSource {
        owner: owner.into(),
        repo: "goat-canvas".into(),
        commit_sha: sha.into(),
    };
    let sha = "0123456789abcdef0123456789abcdef01234567";
    assert!(source("goat-si", sha).validate().is_ok());
    for bad in ["main", "v1.0.0", &sha[..12], &sha.to_uppercase()] {
        assert!(source("goat-si", bad).validate().is_err(), "{bad}");
    }
    assert!(source("goat-si/../evil", sha).validate().is_err());
    for path in [
        "../x.js",
        "/x.js",
        "a//b.js",
        "a\\b.js",
        "C:x.js",
        ".git/x.js",
        "a/NUL.js",
        "com1/x.js",
        "",
    ] {
        assert!(!goat_app_path_ok(path), "{path}");
    }
}
