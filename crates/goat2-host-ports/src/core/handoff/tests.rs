use std::sync::Arc;

use goat2_contracts::{
    Actor, AssistantMessagePhase, ContextHandoffId, CreationSource, DeliveredAs, DeliveryOutcome,
    EngineConfig, EngineDriver, EngineRef, FollowUpMode, HandoffStrategy, InputAccepted,
    InputChanged, InputDelivered, InputMode, InputSource, ItemCompleted, ItemId, MessageId,
    ModelSelection, ProviderFailure, ProviderFailureClass, ProviderInstanceId, RunFinished,
    RunOutcome, RunStarted, RuntimeMode, ThreadCreated, ThreadKind, TurnItem, TurnItemBody,
    TurnItemStatus, UserMessageInputIntent,
};
use goat2_host_store::LaneAStore;

use super::extract::format_user_input;
use super::items::MAX_HANDOFF_ITEM_JSON_BYTES;
use super::*;

fn test_store() -> (LaneAStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = LaneAStore::open(dir.path()).unwrap();
    (store, dir)
}

fn accepted(input_id: &str, text: &str) -> LogEvent {
    LogEvent::InputAccepted(InputAccepted {
        context_records: Vec::new(),
        input_id: InputId::new(input_id),
        from: InputSource::User,
        mode: InputMode::Followup,
        text: text.into(),
        attachments: Vec::new(),
        client_request_id: format!("req-{input_id}"),
        kind: None,
        source: None,
        request_hash: None,
        starts_run: false,
        created_by: None,
        creation_source: None,
        sender_thread_id: None,
        model_override: None,
        quoted_message: None,
        trigger: None,
    })
}

fn test_card(store: &LaneAStore, id: &ThreadId) -> ThreadCard {
    store
        .create(
            id,
            ThreadCreated {
                capability_ceiling: None,
                kind: ThreadKind::User,
                title: "handoff-unit".into(),
                project_id: None,
                bot_id: None,
                parent: None,
                launched_by: None,
                side_chat_of: None,
                forked_from: None,
                engine_ref: None,
                workspace: None,
                client_request_id: None,
                request_hash: None,
                engine: EngineConfig {
                    additional_workspace_roots: None,
                    interaction_mode: None,
                    provider_instance_id: ProviderInstanceId::new("codex"),
                    model_selection: ModelSelection {
                        instance_id: ProviderInstanceId::new("codex"),
                        model: "gpt-6.1-terra".into(),
                        options: None,
                    },
                    runtime_mode: RuntimeMode::ApprovalRequired,
                    cwd: "/tmp".into(),
                },
                follow_up_mode: FollowUpMode::Steer,
                bot_work_kind: None,
                google_workspace_connectors: None,
            },
        )
        .unwrap()
        .card
}

fn pending_handoff() -> PendingHandoff {
    PendingHandoff {
        context_handoff_id: ContextHandoffId::new("handoff_1"),
        from_provider_instance_id: ProviderInstanceId::new("codex"),
        from_model_selection: ModelSelection {
            instance_id: ProviderInstanceId::new("codex"),
            model: "gpt-6.1-terra".into(),
            options: None,
        },
        to_provider_instance_id: ProviderInstanceId::new("claudeAgent"),
        strategy: HandoffStrategy::FullThreadSummary,
        at: "2026-12-01T00:00:00Z".into(),
    }
}

fn append_turn(
    store: &LaneAStore,
    id: &ThreadId,
    input_id: &str,
    run_id: &str,
    user_text: &str,
    assistant_text: &str,
) {
    let input_id_typed = InputId::new(input_id);
    let run_id = RunId::new(run_id);
    store
        .append(
            id,
            vec![
                accepted(input_id, user_text),
                LogEvent::RunStarted(RunStarted {
                    run_id: run_id.clone(),
                    input_ids: vec![input_id_typed.clone()],
                    generation: 1,
                    engine_ref: Some(EngineRef {
                        driver: EngineDriver::Codex,
                        id: "eng-1".into(),
                    }),
                }),
                LogEvent::InputDelivered(InputDelivered {
                    input_id: input_id_typed,
                    run_id: run_id.clone(),
                    delivered_as: DeliveredAs::Turn,
                    outcome: DeliveryOutcome::Accepted,
                }),
                LogEvent::ItemCompleted(Box::new(ItemCompleted {
                    run_id: run_id.clone(),
                    item: TurnItem {
                        id: ItemId::new(format!("asst-{run_id}")),
                        thread_id: id.clone(),
                        run_id: Some(run_id.clone()),
                        provider_thread_id: None,
                        provider_turn_id: None,
                        native_item_ref: None,
                        parent_item_id: None,
                        ordinal: 1,
                        status: TurnItemStatus::Completed,
                        title: None,
                        started_at: None,
                        completed_at: Some("2026-12-01T00:00:00Z".into()),
                        updated_at: "2026-12-01T00:00:00Z".into(),
                        body: TurnItemBody::AssistantMessage {
                            phase: Some(AssistantMessagePhase::FinalAnswer),
                            delivery: None,
                            message_id: MessageId::new(format!("msg-{run_id}")),
                            text: assistant_text.into(),
                            attachments: None,
                            streaming: false,
                        },
                    },
                    blob: None,
                    full_item: None,
                    engine_locator: None,
                })),
                LogEvent::RunFinished(RunFinished {
                    run_id,
                    outcome: RunOutcome::Completed,
                    reason: None,
                    stopped_by: None,
                    token_usage: None,
                    model_unavailable: None,
                }),
            ],
        )
        .unwrap();
}

#[test]
fn slash_command_deferral_matches_only_compact_without_attachments() {
    let mk = |text: &str, with_attachment: bool| QueuedInput {
        context_records: Vec::new(),
        input_id: InputId::new("in-1"),
        text: text.into(),
        mode: InputMode::Followup,
        source: InputSource::User,
        attachments: if with_attachment {
            vec![goat2_contracts::ChatAttachment {
                kind: goat2_contracts::ChatAttachmentType::File,
                id: "att-1".into(),
                name: "a.txt".into(),
                mime_type: "text/plain".into(),
                size_bytes: 1,
                blob: None,
                duration_ms: None,
                width: None,
                height: None,
            }]
        } else {
            Vec::new()
        },
        created_by: None,
        creation_source: None,
        sender_thread_id: None,
        model_override: None,
        quoted_message: None,
    };
    assert!(is_deferred_slash_command(&[mk("/compact", false)]));
    assert!(is_deferred_slash_command(&[mk("/COMPACT focus", false)]));
    assert!(!is_deferred_slash_command(&[mk("  /compact", false)]));
    assert!(!is_deferred_slash_command(&[mk("/compact", true)]));
    assert!(!is_deferred_slash_command(&[mk(
        "/Users/me/file.rs",
        false
    )]));
    assert!(!is_deferred_slash_command(&[mk("please /compact", false)]));
    assert!(!is_deferred_slash_command(&[
        mk("/compact", false),
        mk("more", false)
    ]));
}

/// Reasoning a provider wrote into its reply text belongs to the turn that thought it.
#[test]
fn earlier_reasoning_stays_out_of_a_handoff() {
    let (store, _dir) = test_store();
    let id = ThreadId::new("thr-reasoning");
    let card = test_card(&store, &id);
    let values = ApprovalValues::default();
    append_turn(
        &store,
        &id,
        "in-1",
        "run-1",
        "What does <thinking>x</thinking> mean?",
        "<thinking>\nPRIVATE-ONE\n</thinking>\n\nThe parser is fixed.",
    );
    append_turn(
        &store,
        &id,
        "in-2",
        "run-2",
        "And now?",
        r#"[{"type":"redacted_thinking","data":"PRIVATE-TWO"},{"type":"reasoning","text":"PRIVATE-THREE"},{"type":"text","text":"Tests pass."}]"#,
    );
    for strategy in [
        HandoffStrategy::FullThreadSummary,
        HandoffStrategy::CheckpointSummary,
    ] {
        let prepared = prepare_provider_handoff(
            &store,
            &id,
            &card,
            &PendingHandoff {
                strategy: strategy.clone(),
                ..pending_handoff()
            },
            &RunId::new("run-now"),
            &[],
            &values,
        )
        .unwrap();
        let context = prepared.prompt_context.unwrap();
        assert!(!context.contains("PRIVATE-"), "{strategy:?}: {context}");
        assert!(context.contains("The parser is fixed."), "{context}");
        assert!(context.contains("Tests pass."), "{context}");
        assert!(
            context.contains("What does <thinking>x</thinking> mean?"),
            "the person's own words stay: {context}"
        );
    }
}

#[test]
fn prepares_redacted_history_covering_prior_runs_and_skips_current_run() {
    let (store, _dir) = test_store();
    let id = ThreadId::new("thr-1");
    let _ = test_card(&store, &id);
    let values = Arc::new(ApprovalValues::default());
    let _guard = values.register("SUPER_LIVE_SECRET_9999");

    append_turn(
        &store,
        &id,
        "in-1",
        "run-1",
        "Fix auth with SUPER_LIVE_SECRET_9999 and Authorization: Bearer sk-abcdef1234567890",
        "Updated src/auth.rs",
    );
    // Edit an input before its delivery on run-2, plus add a command and error item.
    store
        .append(
            &id,
            vec![
                accepted("in-2", "initial draft"),
                LogEvent::InputChanged(InputChanged {
                    input_id: InputId::new("in-2"),
                    text: Some("Run tests now".into()),
                    mode: None,
                    cancelled: None,
                    position: None,
                    starts_run: None,
                }),
                LogEvent::RunStarted(RunStarted {
                    run_id: RunId::new("run-2"),
                    input_ids: vec![InputId::new("in-2")],
                    generation: 1,
                    engine_ref: None,
                }),
                LogEvent::InputDelivered(InputDelivered {
                    input_id: InputId::new("in-2"),
                    run_id: RunId::new("run-2"),
                    delivered_as: DeliveredAs::Turn,
                    outcome: DeliveryOutcome::Accepted,
                }),
                LogEvent::ItemCompleted(Box::new(ItemCompleted {
                    run_id: RunId::new("run-2"),
                    item: TurnItem {
                        id: ItemId::new("cmd-2"),
                        thread_id: id.clone(),
                        run_id: Some(RunId::new("run-2")),
                        provider_thread_id: None,
                        provider_turn_id: None,
                        native_item_ref: None,
                        parent_item_id: None,
                        ordinal: 1,
                        status: TurnItemStatus::Completed,
                        title: None,
                        started_at: None,
                        completed_at: Some("2026-12-01T00:00:00Z".into()),
                        updated_at: "2026-12-01T00:00:00Z".into(),
                        body: TurnItemBody::CommandExecution {
                            input: "cargo test".into(),
                            command_actions: None,
                            output: Some("ok 12 passed".into()),
                            output_omitted: None,
                            output_indicates_failure: None,
                            exit_code: Some(0),
                        },
                    },
                    blob: None,
                    full_item: None,
                    engine_locator: None,
                })),
                LogEvent::ItemCompleted(Box::new(ItemCompleted {
                    run_id: RunId::new("run-2"),
                    item: TurnItem {
                        id: ItemId::new("err-2"),
                        thread_id: id.clone(),
                        run_id: Some(RunId::new("run-2")),
                        provider_thread_id: None,
                        provider_turn_id: None,
                        native_item_ref: None,
                        parent_item_id: None,
                        ordinal: 2,
                        status: TurnItemStatus::Failed,
                        title: None,
                        started_at: None,
                        completed_at: Some("2026-12-01T00:00:00Z".into()),
                        updated_at: "2026-12-01T00:00:00Z".into(),
                        body: TurnItemBody::Error {
                            failure: ProviderFailure {
                                class: ProviderFailureClass::UsageLimit,
                                code: Some("rate_limit".into()),
                                message: "hit limit".into(),
                                retryable: Some(true),
                                reset_at: None,
                                log: None,
                            },
                            retry: None,
                        },
                    },
                    blob: None,
                    full_item: None,
                    engine_locator: None,
                })),
                LogEvent::RunFinished(RunFinished {
                    run_id: RunId::new("run-2"),
                    outcome: RunOutcome::Failed,
                    reason: Some("hit limit".into()),
                    stopped_by: None,
                    token_usage: None,
                    model_unavailable: None,
                }),
            ],
        )
        .unwrap();

    // Current run on new provider has already written run.started.
    let current_run = RunId::new("run-3");
    let current_input = InputId::new("in-3");
    store
        .append(
            &id,
            vec![
                accepted("in-3", "continue on claude"),
                LogEvent::RunStarted(RunStarted {
                    run_id: current_run.clone(),
                    input_ids: vec![current_input.clone()],
                    generation: 1,
                    engine_ref: None,
                }),
            ],
        )
        .unwrap();

    let card = store.card(&id).unwrap();
    let prepared = prepare_provider_handoff(
        &store,
        &id,
        &card,
        &pending_handoff(),
        &current_run,
        &[current_input],
        &values,
    )
    .unwrap();

    assert_eq!(
        prepared.covered_run_ordinals,
        Some(CoveredRunOrdinals { from: 1, to: 2 })
    );
    let prompt = prepared.prompt_context.as_deref().unwrap();
    assert!(prompt.contains("Covered app runs: 1-2."));
    assert!(prompt.contains("Updated src/auth.rs"));
    assert!(prompt.contains("Run tests now"));
    assert!(!prompt.contains("initial draft"));
    assert!(prompt.contains("Command: cargo test\nExit code: 0\nok 12 passed"));
    assert!(prompt.contains("hit limit"));
    assert!(!prompt.contains("continue on claude"));
    // Redaction verified in both prompt_context and summary.
    for surface in [prompt, prepared.summary.as_deref().unwrap()] {
        assert!(!surface.contains("SUPER_LIVE_SECRET_9999"));
        assert!(!surface.contains("sk-abcdef1234567890"));
    }
}

#[test]
fn selection_keeps_latest_user_latest_assistant_earliest_user_in_chronological_order() {
    let (store, _dir) = test_store();
    let id = ThreadId::new("thr-prio");
    let _ = test_card(&store, &id);
    let values = ApprovalValues::default();

    append_turn(
        &store,
        &id,
        "in-1",
        "run-1",
        "EARLIEST_GOAL_MARKER",
        &"m".repeat(700),
    );
    append_turn(
        &store,
        &id,
        "in-2",
        "run-2",
        &"u".repeat(700),
        &"a".repeat(700),
    );
    append_turn(
        &store,
        &id,
        "in-3",
        "run-3",
        "LATEST_USER_MARKER",
        "LATEST_ASSISTANT_MARKER",
    );

    let card = store.card(&id).unwrap();
    let prepared = prepare_provider_handoff_with_budget(
        &store,
        &id,
        &card,
        &pending_handoff(),
        &RunId::new("run-4"),
        &[],
        &values,
        1_850,
    )
    .unwrap();

    let prompt = prepared.prompt_context.unwrap();
    let first_pos = prompt
        .find("EARLIEST_GOAL_MARKER")
        .expect("earliest user preserved");
    let latest_user_pos = prompt
        .find("LATEST_USER_MARKER")
        .expect("latest user preserved");
    let latest_asst_pos = prompt
        .find("LATEST_ASSISTANT_MARKER")
        .expect("latest assistant preserved");
    assert!(
        first_pos < latest_user_pos && latest_user_pos < latest_asst_pos,
        "selected entries must be emitted chronologically"
    );
    assert!(prompt.contains("Omitted item IDs, newest last:"));
    assert!(prompt.contains("in-2") || prompt.contains("asst-run-2"));
}

#[test]
fn completed_handoff_item_fits_below_blob_threshold_even_with_escaping() {
    let (store, _dir) = test_store();
    let id = ThreadId::new("thr-size");
    let card = test_card(&store, &id);
    let values = ApprovalValues::default();
    // Pathological control characters expand 6x in JSON (\u0001).
    let huge = "\u{0001}".repeat(20_000);
    let prepared = PreparedHandoff {
        prompt_context: Some(huge.clone()),
        summary: Some(huge),
        covered_run_ordinals: Some(CoveredRunOrdinals { from: 1, to: 1 }),
    };
    let completed = completed_handoff_item(
        &id,
        &RunId::new("run-2"),
        &card,
        &pending_handoff(),
        Ok(&prepared),
        &values,
        "2026-12-01T00:00:00Z",
    );
    let encoded = serde_json::to_vec(&completed).unwrap();
    assert!(
        encoded.len() <= MAX_HANDOFF_ITEM_JSON_BYTES,
        "serialized size {} exceeded safe bound {}",
        encoded.len(),
        MAX_HANDOFF_ITEM_JSON_BYTES
    );
}

#[test]
fn dedupes_user_message_item_when_same_text_was_delivered_in_run() {
    let (store, _dir) = test_store();
    let id = ThreadId::new("thr-dedupe");
    let _ = test_card(&store, &id);
    let values = ApprovalValues::default();

    append_turn(&store, &id, "in-1", "run-1", "hello once", "world");
    store
        .append(
            &id,
            vec![LogEvent::ItemCompleted(Box::new(ItemCompleted {
                run_id: RunId::new("run-1"),
                item: TurnItem {
                    id: ItemId::new("u-item-1"),
                    thread_id: id.clone(),
                    run_id: Some(RunId::new("run-1")),
                    provider_thread_id: None,
                    provider_turn_id: None,
                    native_item_ref: None,
                    parent_item_id: None,
                    ordinal: 0,
                    status: TurnItemStatus::Completed,
                    title: None,
                    started_at: None,
                    completed_at: Some("2026-12-01T00:00:00Z".into()),
                    updated_at: "2026-12-01T00:00:00Z".into(),
                    body: TurnItemBody::UserMessage {
                        created_by: Actor::User,
                        creation_source: CreationSource::Web,
                        message_id: MessageId::new("m1"),
                        sender_thread_id: None,
                        input_intent: UserMessageInputIntent::TurnStart,
                        text: "hello once".into(),
                        attachments: Vec::new(),
                    },
                },
                blob: None,
                full_item: None,
                engine_locator: None,
            }))],
        )
        .unwrap();

    let card = store.card(&id).unwrap();
    let prepared = prepare_provider_handoff(
        &store,
        &id,
        &card,
        &pending_handoff(),
        &RunId::new("run-2"),
        &[],
        &values,
    )
    .unwrap();
    let prompt = prepared.prompt_context.unwrap();
    assert_eq!(prompt.matches("hello once").count(), 1);
}

#[test]
fn handoff_format_user_input_preserves_external_channel_provenance() {
    let slack = InputSource::Slack {
        connection_id: "slack-main".into(),
        team_id: "T01".into(),
        team_name: Some("Lidge Studio".into()),
        channel_id: "C01".into(),
        channel_name: Some("eng".into()),
        user_id: "U01".into(),
        user_name: Some("Jun".into()),
        is_direct_message: Some(false),
        thread_ts: Some("1.1".into()),
        message_ts: "1.2".into(),
        reply_address: goat2_contracts::ReplyAddress {
            channel_id: "C01".into(),
            thread_ts: Some("1.1".into()),
            team_id: Some("T01".into()),
            reply_broadcast: false,
        },
    };
    let rendered = format_user_input(&slack, "ship it");
    assert!(rendered.contains("platform: Slack"), "{rendered}");
    assert!(rendered.contains("Lidge Studio"), "{rendered}");
    assert!(rendered.contains("eng"), "{rendered}");
    assert!(rendered.contains("Jun"), "{rendered}");
    assert!(rendered.ends_with("\n\nship it"), "{rendered}");
}
