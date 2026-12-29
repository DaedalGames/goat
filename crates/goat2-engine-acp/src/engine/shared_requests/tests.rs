use super::super::test_support::{active_turn, test_responder, test_shared};
use super::super::*;
use crate::computer_use::{self, ComputerUseArbitration};
use crate::flavor::SubagentUpdate;

/// The subagent `child-1` of turn 1 still works after that turn ended.
fn with_background_child(shared: &Shared) {
    let turn_id = turn_id_of(&shared.session_id(), &shared.launch_nonce, 1);
    let mut guard = shared.state();
    let state = &mut *guard;
    state.turn_counter = 1;
    state.subagents.set_session("sess-1");
    let mut first = active_turn(1, "go");
    first.turn_id = turn_id;
    let launch = SubagentUpdate {
        native_task_id: "task-1".into(),
        child_session_id: Some("child-1".into()),
        prompt: "look around".into(),
        title: None,
        model: None,
        status: TurnItemStatus::Running,
        result: None,
    };
    let mut owner = Some(TurnRef {
        turn_id: &first.turn_id,
        projector: &mut first.projector,
    });
    let flavor = Arc::clone(&shared.flavor);
    state
        .subagents
        .apply(flavor.as_ref(), launch, &mut owner, &mut Vec::new());
}

/// Between turns no notice can reach the thread, so not even full access lets a subagent use the desktop
/// beside GOAT without a word: the person gets the approval with its warning.
#[tokio::test]
async fn a_background_subagent_never_shares_the_desktop_unnoticed() {
    let (mut shared, mut events) = test_shared();
    let fields = Arc::get_mut(&mut shared).unwrap();
    fields.flavor = Arc::new(
        crate::registry::RegistryAgentFlavor::new(
            "devin",
            crate::LaunchCommand::new("devin", [] as [&str; 0]),
            false,
        )
        .with_computer_use_arbitration(ComputerUseArbitration::Warn),
    );
    fields.desktop_control = Some(Arc::new(|| true));
    fields.policy.get_mut().unwrap().runtime_mode = goat2_contracts::RuntimeMode::FullAccess;
    with_background_child(&shared);
    let params = json!({
        "sessionId": "child-1",
        "toolCall": {"toolCallId": "c-1", "title": "Tool", "kind": "other",
            "_meta": {"cognition.ai/inferenceToolName": "computer"},
            "rawInput": {"action": "left_click"}},
        "options": [
            {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
            {"optionId": "no", "name": "Reject", "kind": "reject_once"}
        ]
    });
    let (responder, _lines) = test_responder("session/request_permission", params.clone()).await;
    shared.on_permission(params, responder);
    let card = std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
        EngineEvent::SessionRequestOpened { item, .. } => serde_json::to_string(&item).ok(),
        _ => None,
    });
    let card = card.expect("the person is asked");
    assert!(
        card.contains(computer_use::DESKTOP_SHARED_WARNING),
        "{card}"
    );
}

/// The person answers a background subagent's request while a later turn runs: that turn did
/// nothing they declined, whatever the request was for.
#[tokio::test]
async fn an_answer_to_a_background_request_leaves_a_later_turn_alone() {
    for (kind, input) in [
        ("edit", json!({"path": "/w/a.rs"})),
        ("execute", json!({"command": "make"})),
    ] {
        let (shared, mut events) = test_shared();
        shared.policy.lock().unwrap().runtime_mode = goat2_contracts::RuntimeMode::ApprovalRequired;
        let turn = |counter| turn_id_of(&shared.session_id(), &shared.launch_nonce, counter);
        with_background_child(&shared);
        let params = json!({
            "sessionId": "child-1",
            "toolCall": {"toolCallId": "c-1", "title": "Change it", "kind": kind,
                "rawInput": input},
            "options": [
                {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                {"optionId": "no", "name": "Reject", "kind": "reject_once"}
            ]
        });
        let (responder, _lines) =
            test_responder("session/request_permission", params.clone()).await;
        shared.on_permission(params, responder);
        let key = loop {
            match events.try_recv().expect("the request is opened") {
                EngineEvent::SessionRequestOpened { key, .. } => break key,
                _ => continue,
            }
        };
        {
            let mut state = shared.state();
            state.turn_counter = 2;
            let mut later = active_turn(1, "next");
            later.turn_id = turn(2);
            state.turn = Some(later);
        }
        let session = AcpSession {
            shared: Arc::clone(&shared),
        };
        let decline = RequestAnswer {
            outcome: RequestOutcome::Decline,
            text: None,
            answers: None,
        };
        session.answer_request(&key, decline).await.unwrap();
        let state = shared.state();
        assert!(
            state.turn.as_ref().unwrap().permission_decline.is_none(),
            "{kind}"
        );
    }
}
