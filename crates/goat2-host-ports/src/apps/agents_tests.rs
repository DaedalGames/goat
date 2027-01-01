use super::super::manage::tests::*;
use super::*;

/// An agent manages apps in the words of a window. What a person would be asked says what changes, and nothing the agent
/// gets back opens a page.
#[tokio::test]
async fn an_agent_manages_apps_without_a_window() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    r.bridge().await;
    let bridge =
        |url: &str| json!({"appId": "bridge", "remoteMcp": {"url": url, "auth": "bearer_secret"}});
    let (here, there) = ("https://a.example.com/mcp", "https://b.example.com/mcp");
    r.rpc("set_bridge", bridge(here)).await.unwrap();
    let token = json!({"appId": "bridge", "slot": "token", "vaultKeyRef": "TOKEN"});
    let nowhere = json!({"appId": "bridge", "network": {"allowlist": []}});
    let more = json!({"appId": "bridge", "permissions": {"externalAcp": true, "network": true}});
    for (action, args, says) in [
        ("preview_local", json!({"path": "/nowhere"}), ""),
        ("publish_prepare", json!({"appId": "bridge"}), ""),
        (
            "set_bridge",
            bridge(here),
            r#"connect the GOAT app "Bridge" (bridge). Its server is "https://a.example.com/mcp". Its pages may reach "https://a.example.com". The secret of its slot "token" goes to that server."#,
        ),
        (
            "set_bridge",
            bridge(there),
            r#"connect the GOAT app "Bridge" (bridge). Its server is "https://b.example.com/mcp". Its pages may reach "https://b.example.com". The secret of its slot "token" was for another server and is unbound."#,
        ),
        (
            "open",
            json!({"appId": "bridge", "slot": "sidebar"}),
            r#"open the window of the GOAT app "Bridge" (bridge) in its slot "sidebar"."#,
        ),
        (
            "set_bridge",
            nowhere,
            r#"disconnect the GOAT app "Bridge" (bridge) from everything outside."#,
        ),
        (
            "bind_secret",
            token,
            r#"use the Vault entry "TOKEN" for the slot "token" of the GOAT app "Bridge" (bridge). Its server "https://a.example.com/mcp" gets it."#,
        ),
        (
            "set_permissions",
            more,
            r#"change what the GOAT app "Bridge" (bridge) may do. network goes on. Its server is "https://a.example.com/mcp". Its pages may reach "https://a.example.com". The secret of its slot "token" goes to that server. externalAcp goes on."#,
        ),
    ] {
        let described = r.hub.describe(&mut call(action, args)).await.unwrap();
        assert_eq!(described.unwrap_or_default(), says, "{action}");
    }

    let ask = |action| {
        let tab = json!({"appId": "goat-canvas", "slot": "tab"});
        r.hub.manage(call(action, tab), None, Some("thr_1"))
    };
    // Without a window there is nowhere to open it.
    assert_eq!(ask("open").await.unwrap_err().reason, "app_not_open");
    let (mut window, _other) = (r.hub.window_events(), r.hub.window_events());
    let window_opens = async {
        let asked = asked(&mut window).await;
        r.opens(&asked).await;
        asked
    };
    let (open, asked_for) = tokio::join!(ask("open"), window_opens);
    let answer =
        json!({"appId": "goat-canvas", "threadId": "thr_1", "askedWindows": 2, "isOpenNow": true});
    assert_eq!(open.unwrap(), answer);
    let heard = json!([asked_for["threadId"], asked_for["open"], asked_for["show"]]);
    assert_eq!(heard, json!(["thr_1", true, true]));
    // It is the page of this thread, and no other has one.
    for (thread, is_open) in [(Some("thr_1"), true), (Some("thr_2"), false), (None, false)] {
        let apps = r.hub.dispatch(
            goat2_contracts::goat_app::GoatAppCaller::LocalAgent,
            thread,
            "goat_apps.discover",
            json!({"query": "canvas"}),
        );
        assert_eq!(
            apps.await.unwrap().0["apps"][0]["open"],
            is_open,
            "{thread:?}"
        );
    }
    let shell = json!({"kind": "desktop", "origin": "goat2://app"});
    let archived = json!({"appId": "goat-canvas", "shell": shell, "threadId": "archived"});
    assert_eq!(r.rpc("open", archived).await, Err("thread_gone".into()));
    // A page with words of the person that are not stored stays, and the agent hears why.
    let keep = async {
        let asked = asked(&mut window).await;
        let keep = json!({"request": asked["request"], "refused": "unsaved_input"});
        r.rpc("answer_page", keep).await.unwrap();
    };
    let (closed, ()) = tokio::join!(ask("close"), keep);
    assert_eq!(closed.unwrap_err().reason, "app_has_unsaved_input");

    let out = r.dir.path().join("out");
    let publish = || {
        let publish = json!({"appId": "goat-canvas", "folder": out});
        r.hub.manage(call("publish_prepare", publish), None, None)
    };
    publish().await.unwrap();
    let page = std::fs::read_to_string(out.join("dist/index.html"));
    assert_eq!(page.unwrap(), "<p>page</p>");
    assert_eq!(publish().await.unwrap_err().reason, "invalid_request");

    let listed = r.hub.list(json!({})).await.unwrap()["apps"].clone();
    assert_eq!(
        (&listed[0]["id"], &listed[0]["tools"]),
        (&json!("bridge"), &json!(["send"]))
    );
    let listed = listed.to_string();
    assert!(!listed.contains(BEARER) && !listed.contains(KEY));
    for window_only in ["tool_result", "call_tool", "list"] {
        let refused = r.hub.manage(call(window_only, json!({})), None, None).await;
        assert_eq!(refused.unwrap_err().reason, "unknown_action");
    }
}

fn call(action: &str, args: Value) -> ManageArgs {
    ManageArgs {
        action: action.into(),
        args,
        client_request_id: "key".into(),
    }
}

/// What was agreed to is what happens. When the app, its server or the folder changed since, or when the call says
/// something GOAT does not know, nothing does.
#[tokio::test]
async fn only_what_was_agreed_to_happens() {
    let r = rig(&[]);
    r.bridge().await;
    let agree = async |action: &str, args: Value| {
        let mut call = call(action, args);
        let change = r.hub.describe(&mut call).await.unwrap().unwrap();
        (call, change)
    };
    let done = async |(call, change): (ManageArgs, String)| {
        let done = r.hub.manage(call, Some(change), None).await;
        done.map(|done| done["app"].clone()).map_err(|e| e.reason)
    };
    let refused = |reason: &str| Err(reason.to_owned());

    // Agreed to for the server the app has, while another call connects it to a second one.
    let to = |url: &str| json!({"remoteMcp": {"url": url, "auth": "bearer_secret"}});
    r.set("set_bridge", to("https://a.example.com/mcp"))
        .await
        .unwrap();
    let bind = json!({"appId": "bridge", "slot": "token", "vaultKeyRef": "TOKEN"});
    let for_a = agree("bind_secret", bind).await;
    let app = r.set("set_bridge", to("https://b.example.com/mcp")).await;
    assert_eq!(app.unwrap()["secretBindings"].get("token"), None);
    assert_eq!(done(for_a).await, refused("app_changed"));
    let app = r.hub.store.get("bridge").unwrap();
    assert_eq!(app.vault_key("token"), None);

    let project = r.dir.path().join("sheets");
    let mut program = program_app();
    let args: Vec<_> = (1..=12).map(|n| format!("--part-{n}")).collect();
    program["runtime"]["sidecar"]["args"] = json!(args);
    let path = folder(&project, &program, "v1");
    let install = async || agree("install_local", json!({"path": path})).await;
    let first = install().await;
    assert!(
        first
            .1
            .starts_with(r#"install the GOAT app "Sheets" (sheets) from"#)
    );
    folder(&project, &program, "v2");
    assert_eq!(done(first).await, refused("bundle_changed"));
    let (second, twin) = (install().await, install().await);
    let app = done(second).await.unwrap();
    // Now the same call replaces nothing, which it did not say either.
    assert_eq!(done(twin).await, refused("app_changed"));
    let mut same = call("install_local", json!({"path": path}));
    assert_eq!(r.hub.describe(&mut same).await.unwrap(), None);
    r.programs();
    let again = r.hub.manage(same.clone(), None, None).await.unwrap();
    assert_eq!((&again["app"], r.programs()), (&app, vec![]));
    folder(&project, &program, "v3");
    let newer = r.rpc("install_local", json!({"path": path})).await;
    let app = newer.unwrap()["app"].clone();
    folder(&project, &program, "v2");
    // Nobody was asked, because the app was this version then.
    let unasked = r.hub.manage(same, None, None).await;
    assert_eq!(unasked.unwrap_err().reason, "app_changed");
    folder(&project, &program, "v4");
    let next = install().await;
    let replaces = r#"replace the GOAT app "Sheets" (sheets) by the code from"#;
    assert!(
        next.1.starts_with(replaces) && next.1.ends_with(KEEPS),
        "{}",
        next.1
    );
    let consent = json!({"appId": "sheets", "sidecarConsent": true, "bundleId": app["bundleId"]});
    let (_, asked) = agree("set_permissions", consent).await;
    assert!(
        asked.contains(r#""node", "--part-1""#) && asked.contains("\"--part-12\""),
        "{asked}"
    );

    let elsewhere = json!({"appId": "bridge", "host": "other-mac"});
    let misspelled = json!({"appId": "bridge", "remoteMCP": null, "network": {"allowlist": []}});
    let empty = json!({"appId": "bridge", "network": {"allowList": ["https://a.example.com"]}});
    for (action, args) in [
        ("uninstall", elsewhere),
        ("set_bridge", misspelled),
        ("set_bridge", empty),
    ] {
        let unknown = r.hub.describe(&mut call(action, args)).await;
        assert_eq!(unknown.unwrap_err().reason, "invalid_request", "{action}");
    }
}
