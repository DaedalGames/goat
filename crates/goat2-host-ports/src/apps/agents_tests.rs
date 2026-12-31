use super::super::manage::tests::*;
use super::*;

/// An agent manages apps in the words of a window. What a person would be asked says what changes, and nothing the agent
/// gets back opens a page.
#[tokio::test]
async fn an_agent_manages_apps_without_a_window() {
    let r = rig(&[(SHA_1, web_app(), "")]);
    r.install().await;
    r.bridge().await;
    let call = |action: &str, args: Value| ManageArgs {
        action: action.into(),
        args,
        client_request_id: "key".into(),
    };
    let bridge =
        |url: &str| json!({"appId": "bridge", "remoteMcp": {"url": url, "auth": "bearer_secret"}});
    let (here, there) = ("https://a.example.com/mcp", "https://b.example.com/mcp");
    r.rpc("set_bridge", bridge(here)).await.unwrap();
    let token = json!({"appId": "bridge", "slot": "token", "vaultKeyRef": "TOKEN"});
    let nowhere = json!({"appId": "bridge", "network": {"allowlist": []}});
    let outside = json!({"appId": "bridge", "permissions": {"externalAcp": true}});
    for (action, args, says) in [
        ("preview_local", json!({"path": "/nowhere"}), ""),
        ("publish_prepare", json!({"appId": "bridge"}), ""),
        (
            "set_bridge",
            bridge(here),
            r#"connect the GOAT app "Bridge" (bridge) to the server "https://a.example.com/mcp". Its pages may reach "https://a.example.com". The secret of its slot "token" goes there."#,
        ),
        (
            "set_bridge",
            bridge(there),
            r#"connect the GOAT app "Bridge" (bridge) to the server "https://b.example.com/mcp". Its pages may reach "https://b.example.com"."#,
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
            outside,
            r#"change what the GOAT app "Bridge" (bridge) may do. externalAcp goes on."#,
        ),
    ] {
        let described = r.hub.describe(&call(action, args)).await.unwrap();
        assert_eq!(described.unwrap_or_default(), says, "{action}");
    }

    let mut events = r.hub.window_events();
    let tab = json!({"appId": "goat-canvas", "slot": "tab"});
    let open = r.hub.manage(call("open", tab)).await.unwrap();
    let answer = json!({"appId": "goat-canvas", "askedWindows": 1, "isOpenNow": false});
    assert_eq!(open, answer);
    assert_eq!(
        json!(events.try_recv().unwrap()),
        json!({"type": "goat_apps.window", "appId": "goat-canvas", "open": true, "slot": "tab"})
    );

    let out = r.dir.path().join("out");
    let publish = || {
        let publish = json!({"appId": "goat-canvas", "folder": out});
        r.hub.manage(call("publish_prepare", publish))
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
        let refused = r.hub.manage(call(window_only, json!({}))).await;
        assert_eq!(refused.unwrap_err().reason, "unknown_action");
    }
}
