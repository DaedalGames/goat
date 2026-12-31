use goat2_contracts::goat_app::GoatAppCaller::{Bot, ExternalAcp, LocalAgent};
use goat2_contracts::{RunId, ThreadKind};

use super::*;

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
