use serde_json::{Value, json};

use crate::registry::inline_schema_defs;
use crate::{
    SCREEN_TARGET_API, SCREEN_TARGET_API_APP, SCREEN_TARGET_API_CORE, SCREEN_TARGET_API_ERRORS,
    SCREEN_TARGET_API_PHONE, SCREEN_TARGET_API_TAB, SCREEN_TARGET_API_TOPICS, entry, is_resource,
    listed, registry, screen_target_api_topic,
};

/// Most bytes of one tool as an engine lists it (name, description, input schema; what the
/// Full tool listing sends per tool). Codex cuts the middle out of a resident entry over
/// 4,000 B, and Antigravity's 8 KiB tool-result cap (goat_describe detail:"full") is held by
/// goat2-host-mcp's describe tests, so every listed tool stays under the tighter one.
const LISTED_TOOL_MAX_BYTES: usize = 4_000;

#[test]
fn indexed_lookup_matches_linear_scan_for_every_entry_and_unknown() {
    let linear = |name: &str| {
        registry().iter().find(|e| {
            e["path"] == name
                || e["name"] == name
                || e["path"]
                    .as_str()
                    .is_some_and(|p| format!("goat_{}", p.replace('.', "_")) == name)
                || e["aliases"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == name))
        })
    };
    let mut keys = vec![
        "".into(),
        "unknown.path".into(),
        "goat_no_such_tool".into(),
        "none".into(),
    ];
    for e in registry() {
        if let Some(p) = e["path"].as_str() {
            keys.push(p.to_owned());
            keys.push(format!("goat_{}", p.replace('.', "_")));
            if let Some(res) = p.split('.').next() {
                assert!(is_resource(res), "resource {res}");
            }
        }
        if let Some(n) = e["name"].as_str() {
            keys.push(n.to_owned());
        }
        if let Some(aliases) = e["aliases"].as_array() {
            keys.extend(aliases.iter().filter_map(Value::as_str).map(str::to_owned));
        }
    }
    assert!(!is_resource("unknown_res") && !is_resource(""));
    for key in &keys {
        let expected = linear(key);
        let actual = entry(key);
        assert_eq!(actual.is_some(), expected.is_some(), "presence for {key}");
        if let (Some(a), Some(b)) = (actual, expected) {
            assert!(std::ptr::eq(a, b), "entry({key}) ptr mismatch");
        }
        assert_eq!(
            listed(key),
            registry().iter().any(|e| e["path"] == *key),
            "listed({key})"
        );
    }
}

#[test]
fn pull_request_create_is_a_keyed_local_thread_write() {
    let tool = entry("pull_request.create").expect("pull_request.create is listed");
    assert_eq!(tool["name"], "goat_pull_request_create");
    assert_eq!(tool["effect"], "write");
    assert_eq!(tool["requires"], "thread");
    assert_eq!(tool["capability"], "pr.open");
    assert_eq!(tool["requiresApproval"], true);
    assert_eq!(tool["idempotency"], "key");
    assert_eq!(tool["keyRequired"], true);
    assert_eq!(tool["reconcile"], "pull_request.list");
    assert_ne!(tool["hostRoutable"], true);
    assert!(tool["guide"].as_str().unwrap().contains("scope search"));
    let schema = &tool["inputSchema"];
    let generated =
        goat2_contracts::codegen::schema_value::<goat2_contracts::PullRequestCreateMcpInput>();
    assert_eq!(schema, &inline_schema_defs(generated));
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], json!(["title", "clientRequestId"]));
    assert_eq!(schema["properties"]["threadId"]["type"], "string");
    assert_eq!(schema["properties"]["body"]["maxLength"], 65536);
    assert_eq!(schema["properties"]["draft"]["type"], "boolean");
    assert_eq!(schema["properties"]["link"]["type"], "boolean");
    assert!(!schema.to_string().contains("$ref"));
}

#[test]
fn every_listed_tool_fits_the_4_000_byte_ceiling() {
    let over: Vec<(String, usize)> = registry()
        .iter()
        .map(|e| {
            let tool = json!({"name": e["name"], "description": e["description"], "inputSchema": e["inputSchema"]});
            (e["path"].as_str().unwrap_or_default().to_owned(), tool.to_string().len())
        })
        .filter(|(_, bytes)| *bytes > LISTED_TOOL_MAX_BYTES)
        .collect();
    assert!(
        over.is_empty(),
        "listed tools over {LISTED_TOOL_MAX_BYTES} B: {over:?}"
    );
}

#[test]
fn origin_report_catalog_advertises_4000_utf16_summary_limit() {
    let tool = entry("origin.report").expect("origin.report is listed");
    let desc = tool["description"].as_str().expect("description");
    assert!(
        desc.contains("4000") && desc.contains("UTF-16"),
        "origin.report description must advertise the 4000 UTF-16 char limit: {desc}"
    );
    let summary = &tool["inputSchema"]["properties"]["summary"];
    assert_eq!(summary["type"], "string");
    assert_eq!(summary["minLength"], 1);
    assert_eq!(summary["maxLength"], 4000);
    let summary_desc = summary["description"]
        .as_str()
        .expect("summary description");
    assert!(
        summary_desc.contains("4000") && summary_desc.contains("UTF-16"),
        "origin.report summary schema description must advertise 4000 UTF-16 limit: {summary_desc}"
    );
    let guide = tool["guide"].as_str().expect("guide");
    assert!(
        guide.contains("4000") && guide.contains("UTF-16"),
        "origin.report guide must advertise 4000 UTF-16 limit: {guide}"
    );
}

/// R1-L2: project.read/create/update output schemas stay typed contracts after the Antigravity
/// 8 KiB compaction: every `Project` field, its required set, and a type on every field.
#[test]
fn project_output_schemas_keep_every_typed_project_field() {
    let generated = goat2_contracts::codegen::schema_value::<goat2_contracts::Project>();
    let keys = |v: &Value| -> std::collections::BTreeSet<String> {
        v["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .cloned()
            .collect()
    };
    let fields = keys(&generated);
    for path in ["project.read", "project.create", "project.update"] {
        let out = &entry(path).expect("project entry")["outputSchema"];
        let mut have = keys(out);
        if path == "project.create" {
            assert!(
                have.remove("commitError"),
                "project.create lost commitError"
            );
        }
        assert_eq!(have, fields, "{path} outputSchema fields");
        assert_eq!(out["required"], generated["required"], "{path} required");
        assert_eq!(out["type"], "object", "{path}");
        for (name, schema) in out["properties"].as_object().expect("properties") {
            assert!(
                ["type", "anyOf", "$ref"]
                    .iter()
                    .any(|key| schema.get(*key).is_some()),
                "{path}.{name} has no type"
            );
        }
    }
}

#[test]
fn fork_and_merge_back_offer_only_the_source_points_they_serve() {
    for path in ["thread.fork", "thread.merge_back"] {
        let tool = entry(path).expect("in catalog");
        let kinds: Vec<_> = tool["inputSchema"]["properties"]["sourcePoint"]["oneOf"]
            .as_array()
            .expect("source points")
            .iter()
            .map(|point| point["properties"]["type"]["const"].clone())
            .collect();
        assert_eq!(kinds, ["latest_stable", "run"], "{path}");
        let guide = tool["guide"].as_str().expect("guide").to_lowercase();
        assert!(!guide.contains("checkpoint"), "{path}: {guide}");
    }
}

#[test]
fn computer_use_catalog_allows_foreground_and_never_recommends_excluded_apps() {
    let req = entry("computer_use.request").expect("computer_use.request in catalog");
    let guide = req["guide"].as_str().expect("guide string");
    let guide_lower = guide.to_lowercase();
    for stale_false_claim in [
        "not available yet",
        "returns unavailable",
        "foreground:true) is not available",
        "foreground: true) is not available",
    ] {
        assert!(
            !guide_lower.contains(stale_false_claim),
            "DF-601 regression: computer_use.json guide must not claim `{stale_false_claim}`:\n{guide}"
        );
    }
    assert!(
        guide.contains("foreground: true"),
        "computer_use.json guide must document foreground: true approval:\n{guide}"
    );
    assert!(
        guide.contains("needs_human"),
        "computer_use.json guide must document needs_human approval flow:\n{guide}"
    );

    let examples = req["examples"].as_array().expect("examples array");
    assert!(
        examples
            .iter()
            .any(|ex| ex["args"]["foreground"] == json!(true)),
        "computer_use.json should include a foreground: true example"
    );
    for ex in examples {
        if let Some(apps) = ex["args"]["apps"].as_array() {
            for app in apps {
                let app_str = app.as_str().unwrap_or("").to_lowercase();
                for excluded in [
                    "system settings",
                    "com.apple.systempreferences",
                    "1password",
                    "bitwarden",
                    "keepass",
                    "keychain",
                    "si.goat.goat2",
                ] {
                    assert!(
                        !app_str.contains(excluded),
                        "computer_use.json example must not target excluded app `{excluded}`: {ex}"
                    );
                }
            }
        }
    }
}

#[test]
fn screen_target_api_catalog_documents_refused_result_and_desktop_methods() {
    // The phone verbs the cell exposes are listed in the full API, the compact core and the
    // phone topic alike, the waitAuth human handoff included.
    for verb in [
        "pressKey(",
        "waitFor(",
        "waitGone(",
        "waitStable(",
        "waitAuth(",
        "releaseHid(",
    ] {
        for (name, text) in [
            ("SCREEN_TARGET_API", SCREEN_TARGET_API),
            ("SCREEN_TARGET_API_CORE", SCREEN_TARGET_API_CORE),
            ("SCREEN_TARGET_API_PHONE", SCREEN_TARGET_API_PHONE),
        ] {
            assert!(text.contains(verb), "{name} must document phone {verb}");
        }
    }
    assert!(
        SCREEN_TARGET_API_CORE.len() <= 2_400,
        "SCREEN_TARGET_API_CORE must stay compact (<= 2,400 B), got {} B",
        SCREEN_TARGET_API_CORE.len()
    );
    for (name, slice) in [
        ("SCREEN_TARGET_API", SCREEN_TARGET_API),
        ("SCREEN_TARGET_API_CORE", SCREEN_TARGET_API_CORE),
        ("SCREEN_TARGET_API_ERRORS", SCREEN_TARGET_API_ERRORS),
    ] {
        assert!(
            slice.contains("RefusedResult"),
            "{name} must document RefusedResult"
        );
        assert!(
            slice.contains("throwOnRefusal"),
            "{name} must document throwOnRefusal opt-in"
        );
    }
    for (name, slice) in [
        ("SCREEN_TARGET_API", SCREEN_TARGET_API),
        ("SCREEN_TARGET_API_CORE", SCREEN_TARGET_API_CORE),
    ] {
        for method in [
            "bringToFront(",
            "endForeground(",
            "menuBarExtras(",
            "listTabs(",
            "keep(",
            "select(",
            "values:",
        ] {
            assert!(
                slice.contains(method),
                "{name} missing live method/property `{method}`"
            );
        }
    }
    assert!(SCREEN_TARGET_API_APP.contains("bringToFront()"));
    assert!(SCREEN_TARGET_API_APP.contains("endForeground()"));
    assert!(SCREEN_TARGET_API_APP.contains("menuBarExtras"));
    for text in [SCREEN_TARGET_API, SCREEN_TARGET_API_APP] {
        for required in [
            "waitForSettle",
            "quietMs",
            "noisyCeilingMs",
            "noisy_ceiling",
        ] {
            assert!(text.contains(required), "app contract misses {required}");
        }
    }
    assert!(SCREEN_TARGET_API_APP.contains("stale_basis"));
    assert!(SCREEN_TARGET_API_APP.contains("background_unavailable"));
}

#[test]
fn catalog_has_zero_goat_preview_leaks_and_matches_runtime_contracts() {
    // P0 #1: zero stale GOAT 1 `goat_preview_*` references anywhere in registry or screen API.
    for e in registry() {
        let serialized = serde_json::to_string(e).expect("serialize catalog entry");
        assert!(
            !serialized.contains("goat_preview_"),
            "catalog entry `{}` still references deleted GOAT 1 tool `goat_preview_*`",
            e["path"]
        );
    }
    for (name, slice) in [
        ("SCREEN_TARGET_API", SCREEN_TARGET_API),
        ("SCREEN_TARGET_API_CORE", SCREEN_TARGET_API_CORE),
        ("SCREEN_TARGET_API_TAB", SCREEN_TARGET_API_TAB),
        ("SCREEN_TARGET_API_APP", SCREEN_TARGET_API_APP),
        ("SCREEN_TARGET_API_PHONE", SCREEN_TARGET_API_PHONE),
        ("SCREEN_TARGET_API_ERRORS", SCREEN_TARGET_API_ERRORS),
    ] {
        assert!(
            !slice.contains("goat_preview_"),
            "{name} must never reference deleted `goat_preview_*`"
        );
    }

    // handoff.create references live goat_screen_run fill methods and alone-in-turn rule.
    let handoff = entry("handoff.create").expect("handoff.create in catalog");
    let handoff_guide = handoff["guide"].as_str().expect("handoff guide");
    for required in [
        "alone in its turn",
        "tab.fillSecret(target, secretRef)",
        "tab.fillLogin(secretRef, target?)",
        "tab.fillOneTimeCode(secretRef, target?)",
        "tab.fillCard(secretRef, target?)",
        "app.fillSecret(target, secretRef)",
        "app.fillLogin(secretRef, usernameTarget?, passwordTarget?)",
        "phone.fillSecret(handle, mode?, target?)",
    ] {
        assert!(
            handoff_guide.contains(required),
            "handoff.create guide missing `{required}`"
        );
    }

    // P0 #2: screen.phone() + topic="phone" + arg-order trap + device.json cross-links.
    assert!(SCREEN_TARGET_API_TOPICS.contains(&"phone"));
    let phone_doc = screen_target_api_topic("phone").expect("phone topic");
    assert!(
        SCREEN_TARGET_API_CORE.contains("screen.phone")
            || SCREEN_TARGET_API_CORE.contains("phone(q?:any):Promise<Phone>")
    );
    for required in [
        "screen.phone(",
        "phone.claimControl()",
        "phone.type(target, text)",
        "TARGET FIRST",
        "phone.fillSecret(",
        "taint_abort",
        "privacy_curtain_active",
        "stale_control_epoch",
        "control_locked",
        "control_paused",
        "emergency_stopped",
        "tainted_session",
        "stale_reference",
        "wait_auth_pending",
        "incoming_call_active",
        "no_secure_target_detected",
        "device_not_found",
        "invalid_argument",
        "policy_denied",
    ] {
        assert!(
            phone_doc.contains(required),
            "SCREEN_TARGET_API_PHONE missing `{required}`"
        );
    }
    for path in ["device.list", "device.open", "device.screenshot"] {
        let guide = entry(path).expect(path)["guide"].as_str().expect("guide");
        assert!(
            guide.contains("screen.phone("),
            "{path} guide should cross-link screen.phone()"
        );
    }

    // P0 #3: RefusedResult exact fields matching prelude.js.
    for (name, slice) in [
        ("SCREEN_TARGET_API", SCREEN_TARGET_API),
        ("SCREEN_TARGET_API_CORE", SCREEN_TARGET_API_CORE),
        ("SCREEN_TARGET_API_ERRORS", SCREEN_TARGET_API_ERRORS),
    ] {
        for field in [
            "recoverable",
            "effectStarted",
            "nothingSent",
            "code",
            "refusalCode",
            "recoveryAction",
            "reason",
            "nextStep",
            "nextCall",
            "playbook",
            "retryAfterMs",
            "warnings",
            "result",
        ] {
            assert!(
                slice.contains(field),
                "{name} RefusedResult missing exact prelude.js field `{field}`"
            );
        }
    }

    // P0 #5: tab.waitFor({ download: true }) must NOT be advertised as working.
    for (name, slice) in [
        ("SCREEN_TARGET_API", SCREEN_TARGET_API),
        ("SCREEN_TARGET_API_TAB", SCREEN_TARGET_API_TAB),
    ] {
        assert!(
            !slice.contains("{ download: true }"),
            "{name} must not advertise unsupported tab.waitFor({{ download: true }})"
        );
        assert!(
            !slice.contains("download?: object"),
            "{name} must not advertise unsupported download return field"
        );
        assert!(
            slice.contains("refuse"),
            "{name} should note that tabs refuse waitFor({{ download }})"
        );
    }
}
