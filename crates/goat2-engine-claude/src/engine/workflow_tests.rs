//! Workflow runs against the driver's own state: liveness, the wake lease, what the host is told, who
//! owns a command or a request, and live option changes.

use super::flag_settings::flag_settings_change;
use super::tool_redaction_tests::test_inner_with_events;
use super::workflows::{WAKE_LEASE, parse_launch};
use super::*;

const RUN: &str = "wf-task";
const CALL: &str = "toolu_wf";

struct Fixture {
    inner: Arc<Inner>,
    events: mpsc::UnboundedReceiver<EngineEvent>,
}

impl Fixture {
    fn new() -> Self {
        let (inner, events) = test_inner_with_events("goat-session-tok-123", &["topsecret-9"]);
        Self {
            inner: Arc::new(inner),
            events,
        }
    }

    fn send(&self, frame: Value) {
        let mut state = self.inner.state.lock().unwrap();
        self.inner.on_message(&mut state, &frame);
    }

    fn system(&self, subtype: &str, more: Value) {
        let mut frame = json!({"type": "system", "subtype": subtype});
        let fields = frame.as_object_mut().unwrap();
        fields.extend(more.as_object().cloned().unwrap());
        self.send(frame);
    }

    fn begin_turn(&self, id: &str) {
        let mut state = self.inner.state.lock().unwrap();
        state.turn = Some(Turn::new(id.into(), None, None, None));
    }

    fn end_turn(&self) {
        self.send(
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok"}),
        );
    }

    /// A run launched by a `Workflow` call of turn `turn-1`.
    fn launch(&self, transcript_dir: &str) {
        self.begin_turn("turn-1");
        self.send(
            json!({"type": "assistant", "message": {"id": "m1", "content": [
            {"type": "tool_use", "id": CALL, "name": "Workflow",
             "input": {"name": "review", "description": "Review the crate"}}]}}),
        );
        self.start_run();
        self.send(json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": CALL, "content": "Workflow launched."}]},
            "tool_use_result": {"status": "async_launched", "taskId": RUN, "taskType": "local_workflow",
                "workflowName": "review", "runId": "wf_run_1", "transcriptDir": transcript_dir,
                "scriptPath": "/scripts/review.js"}}));
    }

    fn start_run(&self) {
        self.system(
            "task_started",
            json!({"task_id": RUN, "tool_use_id": CALL,
            "task_type": "local_workflow", "workflow_name": "review", "description": "Review"}),
        );
    }

    fn progress(&self, agents: Value) {
        self.system(
            "task_progress",
            json!({"task_id": RUN, "tool_use_id": CALL,
            "description": "Review", "workflow_progress": agents}),
        );
    }

    fn notify(&self, status: &str) {
        self.system(
            "task_notification",
            json!({"task_id": RUN, "tool_use_id": CALL,
            "status": status, "summary": "Closing words", "output_file": ""}),
        );
    }

    fn busy(&self) -> bool {
        self.inner.has_pending_background_work()
    }

    fn drain(&mut self) -> Vec<EngineEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }

    fn session(&self) -> ClaudeSession {
        ClaudeSession {
            inner: Arc::clone(&self.inner),
        }
    }
}

fn member(index: u64, id: &str, state: &str) -> Value {
    let mut entry = json!({"type": "workflow_agent", "index": index, "label": format!("review:{index}"),
        "state": state, "phaseIndex": 1, "phaseTitle": "Review"});
    if !id.is_empty() {
        entry["agentId"] = json!(id);
    }
    if state == "start" {
        entry["startedAt"] = json!(1000);
    }
    entry
}

/// (id, status) of every subagent update, in order.
fn updates(events: &[EngineEvent]) -> Vec<(String, TurnItemStatus)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::SubagentUpdate {
                subagent_id,
                status,
                ..
            } => Some((subagent_id.clone(), status.clone())),
            _ => None,
        })
        .collect()
}

fn completed_items(events: &[EngineEvent]) -> Vec<TurnItem> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ItemCompleted { item, .. } => Some((**item).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_running_workflow_keeps_the_process_and_refuses_a_reopen() {
    // Each frame that can be the first to show a run is enough.
    for shown_by in ["task_started", "launch", "roster", "progress"] {
        let f = Fixture::new();
        assert!(!f.busy());
        match shown_by {
            "task_started" => f.start_run(),
            "launch" => {
                f.begin_turn("turn-1");
                f.send(
                    json!({"type": "assistant", "message": {"id": "m", "content": [
                    {"type": "tool_use", "id": CALL, "name": "Workflow", "input": {}}]}}),
                );
                f.send(json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": CALL, "content": "ok"}]},
                    "tool_use_result": {"status": "remote_launched", "taskId": RUN,
                        "taskType": "remote_agent"}}));
                f.end_turn();
            }
            "roster" => f.system(
                "background_tasks_changed",
                json!({"tasks": [
                {"task_id": RUN, "task_type": "local_workflow", "description": "Review"}]}),
            ),
            _ => f.progress(json!([member(1, "a1", "start")])),
        }
        assert!(f.busy(), "{shown_by}");
        assert!(
            f.inner.bump_generation_unless_background().is_none(),
            "{shown_by}"
        );
        assert_eq!(f.inner.reopen_refusal(), WORKFLOW_BLOCKS_REOPEN);
        assert!(
            f.session()
                .should_defer_idle_cleanup(MAX_IDLE_PIN * 2, MAX_IDLE_PIN)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_wake_lease_ends_with_claudes_own_turn_or_runs_out() {
    let f = Fixture::new();
    f.launch("/t");
    f.end_turn();
    f.notify("completed");
    assert!(f.busy(), "kept for the summary turn");
    assert!(f.inner.bump_generation_unless_background().is_none());
    // Claude's own turn begins: the held wake keeps the process now, not the lease.
    f.system("init", json!({}));
    {
        let mut state = f.inner.state.lock().unwrap();
        assert!(state.wake_lease.is_none() && state.wake.is_some());
        state.wake = None;
    }
    assert!(!f.busy());

    let quiet = Fixture::new();
    quiet.launch("/t");
    quiet.end_turn();
    quiet.notify("failed");
    tokio::time::advance(WAKE_LEASE - Duration::from_millis(1)).await;
    assert!(quiet.busy());
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(
        !quiet.busy(),
        "no turn came, and the session is not stuck working"
    );
    assert!(quiet.inner.bump_generation_unless_background().is_some());
}

#[test]
fn a_run_the_user_stopped_leaves_no_lease() {
    for reported in ["stopped", "failed"] {
        let mut f = Fixture::new();
        f.launch("/t");
        f.end_turn();
        f.progress(json!([member(1, "a1", "error"), member(2, "a2", "start")]));
        assert_eq!(
            f.inner.note_user_stop(CALL).unwrap(),
            RUN,
            "by the id the host shows"
        );
        f.drain();
        f.notify(reported);
        assert!(!f.busy(), "{reported}");
        let told = updates(&f.drain());
        assert!(
            told.contains(&("a2".into(), TurnItemStatus::Cancelled)),
            "{told:?}"
        );
        assert!(
            told.contains(&(CALL.into(), TurnItemStatus::Cancelled)),
            "{told:?}"
        );
        let run = &f.session().workflows()[0];
        assert!(run.stopped_by_user);
        assert_eq!((run.phases[0].failed, run.phases[0].stopped), (1, 1));
        assert!(matches!(
            f.inner.note_user_stop(CALL),
            Err(EngineError::Unavailable(_))
        ));
    }
    // It finished before the stop reached it: Claude still answers it.
    let f = Fixture::new();
    f.launch("/t");
    f.end_turn();
    f.inner.note_user_stop(RUN).unwrap();
    f.notify("completed");
    assert!(f.busy());
    assert!(!f.session().workflows()[0].stopped_by_user);
}

#[test]
fn the_launch_row_stays_open_until_the_run_ends() {
    let mut f = Fixture::new();
    f.launch("/t");
    let events = f.drain();
    let started: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ItemStarted { item, .. } => Some(item),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].status, TurnItemStatus::Running);
    assert!(
        matches!(&started[0].body, TurnItemBody::Subagent { subagent_id, .. } if subagent_id == CALL)
    );
    assert!(
        completed_items(&events).is_empty(),
        "the launch answer closes nothing"
    );
    let (ordinal, at) = (started[0].ordinal, started[0].started_at.clone());

    f.end_turn();
    f.drain();
    f.begin_turn("turn-2");
    f.system(
        "task_updated",
        json!({"task_id": RUN, "patch": {"status": "completed"}}),
    );
    let ended = f.drain();
    assert!(
        completed_items(&ended).is_empty(),
        "the closing words are still to come"
    );
    assert_eq!(
        updates(&ended),
        vec![(CALL.into(), TurnItemStatus::Completed)]
    );
    f.notify("completed");
    let events = f.drain();
    let items = completed_items(&events);
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].ordinal, &items[0].started_at), (ordinal, &at));
    assert_eq!(
        items[0].provider_turn_id.as_deref(),
        Some("turn-1"),
        "the turn that launched it"
    );
    assert!(
        matches!(&items[0].body, TurnItemBody::Subagent { result: Some(text), .. } if text == "Closing words")
    );
    f.notify("completed");
    assert!(completed_items(&f.drain()).is_empty(), "once");
}

#[test]
fn a_subagent_shows_as_running_when_it_is_launched() {
    let mut f = Fixture::new();
    f.begin_turn("turn-1");
    f.send(
        json!({"type": "assistant", "message": {"id": "m1", "content": [
        {"type": "tool_use", "id": "toolu_a", "name": "Agent",
         "input": {"description": "Look", "prompt": "Look with topsecret-9"}}]}}),
    );
    let events = f.drain();
    let Some(EngineEvent::ItemStarted { item, .. }) = events.first() else {
        panic!("{events:?}");
    };
    let TurnItemBody::Subagent { prompt, .. } = &item.body else {
        panic!("{:?}", item.body);
    };
    assert!(!prompt.contains("topsecret-9"), "{prompt}");
    f.send(json!({"type": "user", "message": {"content": [
        {"type": "tool_result", "tool_use_id": "toolu_a", "content": "Found it"}]}}));
    let done = completed_items(&f.drain());
    assert_eq!(done[0].ordinal, item.ordinal);
    assert!(
        matches!(&done[0].body, TurnItemBody::Subagent { result: Some(text), .. } if text == "Found it")
    );
}

#[test]
fn each_agent_is_told_under_its_own_id() {
    let mut f = Fixture::new();
    f.launch("/t");
    f.drain();
    f.progress(json!([
        {"type": "workflow_phase", "index": 1, "title": "Review"},
        member(1, "a1", "start"), member(2, "a2", "start"), member(3, "", "queued"),
    ]));
    let events = f.drain();
    assert_eq!(
        updates(&events),
        vec![
            ("a1".into(), TurnItemStatus::Running),
            ("a2".into(), TurnItemStatus::Running),
            (CALL.into(), TurnItemStatus::Running),
        ],
        "a waiting member without an agent is only counted"
    );
    assert!(
        matches!(events.last(), Some(EngineEvent::SubagentUpdate { progress: Some(p), turn_id: Some(t), .. })
        if p == "Review 0/3 · 2 running · 1 queued" && t == "turn-1")
    );
    f.progress(json!([member(1, "a1", "start"), member(2, "a2", "start")]));
    assert!(f.drain().is_empty(), "nothing changed, nothing said");
    // The second member is retried by another agent, which waits before it runs.
    let mut retry = member(2, "", "start");
    retry["attempt"] = json!(2);
    retry.as_object_mut().unwrap().remove("startedAt");
    f.progress(json!([retry]));
    assert!(updates(&f.drain()).contains(&("a2".into(), TurnItemStatus::Failed)));
    let mut runs = member(2, "a2b", "start");
    runs["attempt"] = json!(2);
    f.progress(json!([runs]));
    assert!(updates(&f.drain()).contains(&("a2b".into(), TurnItemStatus::Running)));
    f.end_turn();
    f.drain();
    f.notify("completed");
    let told = updates(&f.drain());
    for id in ["a1", "a2b", CALL] {
        assert!(
            told.contains(&(id.into(), TurnItemStatus::Completed)),
            "{id}: {told:?}"
        );
    }
}

#[test]
fn frames_of_an_agent_inside_a_run_never_count_as_the_chats_subagents() {
    let mut f = Fixture::new();
    f.launch("/t");
    f.drain();
    f.system(
        "task_started",
        json!({"task_id": "child", "parent_task_id": RUN,
        "task_type": "local_agent", "description": "audit"}),
    );
    // Another one that names only the shared call.
    f.system(
        "task_started",
        json!({"task_id": "child-2", "tool_use_id": CALL,
        "task_type": "local_agent", "description": "audit 2"}),
    );
    f.system(
        "task_progress",
        json!({"task_id": "child", "description": "audit",
        "last_tool_name": "Grep", "usage": {"total_tokens": 5, "tool_uses": 1, "duration_ms": 2}}),
    );
    let events = f.drain();
    let told = updates(&events);
    assert!(told.contains(&("child".into(), TurnItemStatus::Running)));
    assert!(told.contains(&("child-2".into(), TurnItemStatus::Running)));
    assert!(events.iter().any(
        |event| matches!(event, EngineEvent::SubagentUpdate { subagent_id, progress: Some(p), .. }
        if subagent_id == "child" && p.starts_with("Grep: audit"))
    ));
    assert!(f.inner.state.lock().unwrap().live_subagent_tasks.is_empty());
    f.end_turn();
    f.notify("completed");
    f.drain();
    // A straggler of the ended run changes nothing.
    f.system(
        "task_progress",
        json!({"task_id": "child", "description": "audit"}),
    );
    assert!(f.drain().is_empty());
}

#[test]
fn a_run_missing_from_the_roster_is_over() {
    let mut f = Fixture::new();
    f.launch("/t");
    f.end_turn();
    // A roster from before the run was listed says nothing about it.
    f.system("background_tasks_changed", json!({"tasks": []}));
    assert!(f.busy());
    f.system(
        "background_tasks_changed",
        json!({"tasks": [
        {"task_id": RUN, "task_type": "local_workflow", "description": "Review"}]}),
    );
    f.drain();
    f.system("background_tasks_changed", json!({"tasks": []}));
    assert!(!f.busy());
    let items = completed_items(&f.drain());
    assert_eq!(items[0].status, TurnItemStatus::Interrupted);
    f.start_run();
    assert!(!f.busy(), "a late start does not revive it");
}

#[test]
fn a_resumed_task_is_followed_again() {
    let f = Fixture::new();
    let start = |run: &str| {
        f.system(
            "task_started",
            json!({"task_id": RUN, "run_id": run, "task_type": "local_workflow"}),
        )
    };
    start("run-1");
    f.system(
        "task_notification",
        json!({"task_id": RUN, "run_id": "run-1", "status": "stopped"}),
    );
    assert!(!f.busy());
    start("run-1");
    assert!(!f.busy());
    start("run-2");
    assert!(f.busy());
    f.system(
        "task_notification",
        json!({"task_id": RUN, "run_id": "run-1", "status": "stopped"}),
    );
    assert!(f.busy(), "the older run's end is late");
}

#[test]
fn commands_inside_a_workflow_are_the_workflows() {
    let bash = |id: &str, more: Value| {
        let mut task = json!({"task_id": id, "task_type": "local_bash", "is_backgrounded": true});
        task.as_object_mut()
            .unwrap()
            .extend(more.as_object().cloned().unwrap());
        task
    };
    let commands = |f: &Fixture| f.inner.state.lock().unwrap().background_commands.clone();
    let mut f = Fixture::new();
    f.launch("/t");
    f.drain();
    f.system(
        "task_started",
        json!({"task_id": "sub", "tool_use_id": "toolu_sub", "task_type": "local_agent"}),
    );
    f.system(
        "task_started",
        bash("inside", json!({"owned_by_subagent": true})),
    );
    f.system(
        "task_started",
        bash(
            "of-run",
            json!({"owned_by_subagent": true, "parent_task_id": RUN}),
        ),
    );
    f.system(
        "task_started",
        bash(
            "unknown-parent",
            json!({"owned_by_subagent": true, "parent_task_id": "gone"}),
        ),
    );
    f.system("task_started", bash("mine", json!({})));
    f.system(
        "task_started",
        bash(
            "of-subagent",
            json!({"owned_by_subagent": true, "parent_task_id": "sub"}),
        ),
    );
    let own: BTreeSet<String> = ["mine".to_owned(), "of-subagent".to_owned()].into();
    assert_eq!(commands(&f), own);
    assert!(f.drain().is_empty(), "no row in the chat");
    // A roster replaces both sets and may leave the owner out.
    f.system(
        "background_tasks_changed",
        json!({"tasks": [
            {"task_id": RUN, "task_type": "local_workflow"},
            bash("inside", json!({})), bash("unknown-parent", json!({})), bash("mine", json!({})),
            bash("new-inside", json!({"owned_by_subagent": true})),
        ]}),
    );
    assert_eq!(commands(&f), ["mine".to_owned()].into());
    f.system(
        "task_notification",
        json!({"task_id": "inside", "status": "completed"}),
    );
    f.system(
        "task_updated",
        json!({"task_id": "unknown-parent", "patch": {"status": "killed"}}),
    );
    // A second run may own them too: the first one's end releases nothing.
    f.system(
        "task_started",
        json!({"task_id": "wf-2", "task_type": "local_workflow"}),
    );
    f.system(
        "task_started",
        bash("either", json!({"owned_by_subagent": true})),
    );
    f.notify("stopped");
    assert_eq!(
        commands(&f),
        ["mine".to_owned(), "new-inside".to_owned()].into()
    );
    f.system(
        "task_notification",
        json!({"task_id": "wf-2", "status": "stopped"}),
    );
    assert_eq!(
        commands(&f),
        [
            "either".to_owned(),
            "mine".to_owned(),
            "new-inside".to_owned()
        ]
        .into(),
        "what still runs is the chat's again"
    );
    f.system(
        "task_started",
        bash("after", json!({"owned_by_subagent": true})),
    );
    assert!(commands(&f).contains("after"), "no workflow, no claim");
}

#[test]
fn a_crash_ends_runs_as_interrupted_and_keeps_the_resume_handles() {
    let mut f = Fixture::new();
    f.launch("/t");
    f.progress(json!([member(1, "a1", "start"), member(2, "a2", "done")]));
    f.end_turn();
    f.drain();
    f.inner
        .settle_exit(None, "Claude exited: bad token topsecret-9");
    let events = f.drain();
    assert_eq!(
        updates(&events),
        vec![
            ("a1".into(), TurnItemStatus::Interrupted),
            (CALL.into(), TurnItemStatus::Interrupted),
        ]
    );
    let items = completed_items(&events);
    assert_eq!(items[0].status, TurnItemStatus::Interrupted);
    let TurnItemBody::Subagent {
        result: Some(result),
        ..
    } = &items[0].body
    else {
        panic!("{:?}", items[0].body);
    };
    assert!(
        result.contains("session_restarted") && result.contains("wf_run_1"),
        "{result}"
    );
    assert!(!format!("{events:?}").contains("topsecret-9"));
    assert!(!f.busy());
    let run = &f.session().workflows()[0];
    assert_eq!(run.run_id.as_deref(), Some("wf_run_1"));
    assert_eq!(run.script_path.as_deref(), Some("/scripts/review.js"));
    assert!(
        run.end_reason
            .as_deref()
            .unwrap()
            .starts_with("session_restarted: ")
    );
}

#[test]
fn a_failed_launch_opens_no_run() {
    let mut f = Fixture::new();
    f.begin_turn("turn-1");
    f.send(
        json!({"type": "assistant", "message": {"id": "m", "content": [
        {"type": "tool_use", "id": CALL, "name": "Workflow", "input": {"script": "bad("}}]}}),
    );
    f.send(json!({"type": "user", "message": {"content": [
        {"type": "tool_result", "tool_use_id": CALL, "content": "SyntaxError"}]},
        "tool_use_result": {"status": "async_launched", "taskId": "", "error": "SyntaxError"}}));
    assert!(!f.busy());
    assert_eq!(completed_items(&f.drain()).len(), 1);
    // Another tool's result cannot open one by looking like a launch.
    let spoof = json!({"status": "async_launched", "taskId": "t", "runId": "r"});
    assert!(parse_launch("mcp__x__y", Some(&spoof)).is_none());
    assert!(parse_launch("Agent", Some(&spoof)).is_none());
}

#[tokio::test]
async fn details_come_from_transcripts_and_previews() {
    let dir = tempfile::tempdir().unwrap();
    let line = json!({"type": "assistant", "uuid": "u", "timestamp": "2026-12-27T00:00:00Z",
        "message": {"model": "claude-opus-5", "content": [{"type": "text", "text": "Read topsecret-9"}]}});
    std::fs::write(
        dir.path().join("workflow-agent-a1.jsonl"),
        format!("{line}\n"),
    )
    .unwrap();
    let output = dir.path().join("out.json");
    std::fs::write(
        &output,
        json!({"workflowProgress": [member(2, "a2", "error")]}).to_string(),
    )
    .unwrap();
    let f = Fixture::new();
    f.launch(dir.path().to_str().unwrap());
    let mut second = member(2, "a2", "start");
    second["promptPreview"] = json!("Second prompt");
    f.progress(json!([member(1, "a1", "start"), second]));
    let session = f.session();
    let first = session.read_subagent_detail("a1").await.unwrap().unwrap();
    assert_eq!(first.activity.steps.len(), 1);
    let answer = first.result.unwrap();
    assert!(
        answer.starts_with("Read ") && !answer.contains("topsecret-9"),
        "{answer}"
    );
    let previews = session.read_subagent_detail("a2").await.unwrap().unwrap();
    assert_eq!(
        previews.activity.steps[0].text.as_deref(),
        Some("Second prompt")
    );
    f.system(
        "task_notification",
        json!({"task_id": RUN, "status": "completed",
        "summary": "Closing words", "output_file": output.to_str().unwrap()}),
    );
    let run = session.read_subagent_detail(CALL).await.unwrap().unwrap();
    assert_eq!(run.result.as_deref(), Some("Closing words"));
    let listed: Vec<_> = run
        .activity
        .steps
        .iter()
        .filter_map(|s| s.text.as_deref())
        .collect();
    assert_eq!(
        listed[0], "Review / review:2: failed",
        "the output file knows how it ended"
    );
    assert!(
        session
            .read_subagent_detail("nobody")
            .await
            .unwrap()
            .is_none()
    );
}

fn ask(f: &Fixture, key: &str, more: Value) {
    let mut request = json!({"subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": format!("use-{key}"),
        "input": {"command": "cargo test"}});
    request
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().cloned().unwrap());
    f.inner.on_control_request(key, &request);
}

#[test]
fn background_requests_reach_the_person_between_turns() {
    let mut f = Fixture::new();
    let (writer, mut written) = mpsc::unbounded_channel();
    *f.inner.writer.lock().unwrap() = Some(writer);
    ask(&f, "idle", json!({}));
    assert!(
        written.try_recv().is_ok(),
        "with nothing running it is denied"
    );
    assert!(f.drain().is_empty());

    f.launch("/t");
    f.end_turn();
    f.drain();
    ask(&f, "bash", json!({"agent_id": "a1"}));
    ask(
        &f,
        "question",
        json!({"tool_name": "AskUserQuestion",
        "input": {"questions": [{"question": "Which one?", "header": "Pick", "options": []}]}}),
    );
    f.inner.on_control_request(
        "form",
        &json!({"subtype": "elicitation", "mode": "form",
        "message": "Name?", "requested_schema": {"properties": {"name": {"type": "string"}}}}),
    );
    f.inner.on_control_request(
        "confirm",
        &json!({"subtype": "elicitation", "mode": "url",
        "message": "Open?", "url": "https://example.com"}),
    );
    let opened: Vec<_> = f
        .drain()
        .into_iter()
        .map(|event| match event {
            EngineEvent::SessionRequestOpened {
                key,
                kind,
                item: Some(item),
                ..
            } => {
                assert_eq!(
                    (item.status, item.provider_turn_id),
                    (TurnItemStatus::Waiting, None)
                );
                (key, kind)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        opened,
        vec![
            ("bash".into(), RequestKind::Approval),
            ("question".into(), RequestKind::Question),
            ("form".into(), RequestKind::Question),
            ("confirm".into(), RequestKind::Approval),
        ]
    );
    assert!(written.try_recv().is_err(), "nothing was denied");
    // A turn that starts and ends meanwhile leaves them open.
    f.begin_turn("turn-2");
    ask(&f, "own", json!({}));
    f.end_turn();
    let closed: Vec<_> = f
        .drain()
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::RequestClosed { key } => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(closed, vec!["own".to_owned()]);
    assert_eq!(f.inner.state.lock().unwrap().pending.len(), 4);
}

#[test]
fn a_background_agents_request_does_not_belong_to_the_running_turn() {
    let mut f = Fixture::new();
    f.launch("/t");
    f.system(
        "task_started",
        json!({"task_id": "front", "tool_use_id": "toolu_front", "task_type": "local_agent"}),
    );
    f.send(
        json!({"type": "assistant", "message": {"id": "m2", "content": [
        {"type": "tool_use", "id": "toolu_front", "name": "Agent", "input": {}}]}}),
    );
    f.system(
        "task_progress",
        json!({"task_id": "front", "tool_use_id": "toolu_front"}),
    );
    f.drain();
    ask(&f, "of-workflow", json!({"agent_id": "a1"}));
    ask(&f, "of-front", json!({"agent_id": "front"}));
    let opened: Vec<_> = f.drain();
    assert!(
        matches!(&opened[0], EngineEvent::SessionRequestOpened { key, .. } if key == "of-workflow")
    );
    assert!(
        matches!(&opened[1], EngineEvent::RequestOpened { key, turn_id, .. } if key == "of-front" && turn_id == "turn-1")
    );
}

#[test]
fn init_says_what_the_cli_can_do() {
    let f = Fixture::new();
    f.system(
        "init",
        json!({"is_ultracode_active": false, "ultracode_unavailable": "org policy",
        "capabilities": ["interrupt_receipt_v1", "background_tasks_moves_bash_v1", "other"]}),
    );
    let facts = f.session().cli_facts();
    assert_eq!(facts.ultracode_active, Some(false));
    assert_eq!(facts.ultracode_unavailable.as_deref(), Some("org policy"));
    assert!(facts.interrupt_receipt && facts.background_tasks_moves_bash);
    f.system("init", json!({"is_ultracode_active": true}));
    let newest = f.session().cli_facts();
    assert_eq!(
        newest,
        ClaudeCliFacts {
            ultracode_active: Some(true),
            ..Default::default()
        }
    );
}

#[test]
fn only_live_options_change_without_a_new_process() {
    let model = |effort: Option<&str>, settings: &[(&str, bool)]| CompiledModel {
        effort: effort.map(str::to_owned),
        settings: settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), *v))
            .collect(),
        ..CompiledModel::compile(&goat2_contracts::ModelSelection {
            instance_id: ProviderInstanceId::new("claudeAgent"),
            model: "claude-opus-5".into(),
            options: None,
        })
    };
    let change = |a: &CompiledModel, b: &CompiledModel| {
        flag_settings_change(a, b, &Map::new()).map(Value::Object)
    };
    let base = model(Some("high"), &[("fastMode", false), ("ultracode", true)]);
    assert_eq!(change(&base, &base), Some(json!({})));
    assert_eq!(
        change(
            &base,
            &model(Some("low"), &[("fastMode", false), ("ultracode", true)])
        ),
        Some(json!({"effortLevel": "low", "ultracode": true})),
        "a new effort alone would turn ultracode off"
    );
    assert_eq!(
        change(&base, &model(None, &[("fastMode", true)])),
        Some(json!({"effortLevel": null, "ultracode": null, "fastMode": true}))
    );
    let thinking = model(
        Some("high"),
        &[
            ("fastMode", false),
            ("ultracode", true),
            ("alwaysThinkingEnabled", false),
        ],
    );
    assert_eq!(change(&base, &thinking), None);
    let launch = json!({"fastMode": true}).as_object().cloned().unwrap();
    let back = flag_settings_change(&base, &model(Some("high"), &[("ultracode", true)]), &launch);
    assert_eq!(
        back.map(Value::Object),
        Some(json!({"fastMode": true})),
        "back to the launch arguments"
    );
}
