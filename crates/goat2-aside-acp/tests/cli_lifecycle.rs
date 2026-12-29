//! The whole life of a session over a fake Aside CLI.
#![cfg(unix)]

mod support;

use std::path::{Path, PathBuf};

use goat2_aside_acp::config::AsideAcpConfig;
use goat2_aside_acp::state::{ActiveSessionJournalEntry, StateStore};
use serde_json::json;
use support::TestClient;

fn write_executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write script");
    let mut perms = std::fs::metadata(&path).expect("meta").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod");
    path
}

#[tokio::test]
async fn fake_cli_full_lifecycle_streaming_handoff_cancel_delete_and_orphan_sweep() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log_path = dir.path().join("cli.log");
    let started_flag = dir.path().join("hang-started");
    let fake_cli = write_executable_script(
        dir.path(),
        "fake-aside",
        &format!(
            r#"#!/bin/sh
echo "ARGV: $*" >> "{log}"
case "$1" in
  usage)
    echo '{{"plan":{{"slug":"free","name":"Free"}},"weekly":{{"remainingPercent":92}}}}'
    exit 0
    ;;
  exec)
    echo "created new session: ses_cli_001" >&2
    case "$*" in
      *HANG_PLEASE*)
        echo "started" > "{started}"
        trap 'exit 143' TERM
        while :; do :; done
        ;;
      *)
        echo "Thinking: checking workspace" >&2
        echo "browser_open(url: 'https://example.com') [tc_9]" >&2
        echo " > page loaded" >&2
        printf "Hello from fake aside!"
        exit 0
        ;;
    esac
    ;;
  session)
    sub="$2"
    case "$sub" in
      resume)
        echo "continuing existing session: $3" >&2
        printf "Resumed reply!"
        exit 0
        ;;
      stop|delete)
        echo '{{"outcome":"ok"}}'
        exit 0
        ;;
    esac
    ;;
esac
exit 0
"#,
            log = log_path.display(),
            started = started_flag.display()
        ),
    );

    let state_dir = dir.path().join("state");
    let models_path = dir.path().join("models.toml");
    std::fs::write(
        &models_path,
        r#"
[[sources]]
id = "opencodex"
label = "Opencodex"

[[models]]
id = "opencodex/gpt-6.1-terra"
name = "gpt-6.1-terra (native)"
short_name = "gpt-6.1-terra"
provider = "opencodex"
source_label = "Opencodex"
context_window_tokens = 400000
efforts = ["low", "medium", "high", "xhigh", "ultrabrowse"]
speeds = ["standard", "fast", "ultrafast"]
"#,
    )
    .expect("write models.toml");

    // Pre-seed a dead PID in the zombie recovery journal to verify startup sweep.
    let store = StateStore::new(state_dir.clone());
    store
        .record_active_session(ActiveSessionJournalEntry {
            acp_session_id: "acp_orphan".to_owned(),
            aside_session_id: "ses_orphan_999".to_owned(),
            transport: "cli_fallback".to_owned(),
            remote_host_id: None,
            pid: 999_999,
            profile_key: "u0".to_owned(),
            started_at_ms: 1,
        })
        .expect("seed orphan");

    let cfg = AsideAcpConfig {
        aside_bin: fake_cli,
        api_token: None,
        api_url: "https://api.aside.com".to_owned(),
        account: Some("u0".to_owned()),
        profile: None,
        host: None,
        caller_agent: "other".to_owned(),
        state_dir: state_dir.clone(),
        models_config_path: models_path,
        aside_home: None,
    };

    let mut client = TestClient::start(cfg);

    let (init_resp, _) = client
        .call("initialize", json!({ "protocolVersion": 1 }))
        .await;
    assert_eq!(init_resp["result"]["agentInfo"]["name"], "aside-acp");
    assert_eq!(
        init_resp["result"]["agentCapabilities"]["loadSession"],
        false
    );
    assert!(
        init_resp["result"]["agentCapabilities"]["sessionCapabilities"]
            .get("resume")
            .is_some()
    );

    let work_dir = dir.path().join("project-alpha");
    std::fs::create_dir_all(&work_dir).expect("mkdir");
    let (new_resp, _) = client
        .call(
            "session/new",
            json!({ "cwd": work_dir.to_string_lossy(), "mcpServers": [] }),
        )
        .await;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_owned();
    let cfg_opts = new_resp["result"]["configOptions"]
        .as_array()
        .expect("configOptions");
    let model_opt = cfg_opts
        .iter()
        .find(|o| o["id"] == "model")
        .expect("model opt");
    assert_eq!(
        model_opt["_meta"]["providerSources"][0]["label"],
        "Opencodex"
    );
    assert_eq!(
        model_opt["_meta"]["providerSources"][1]["label"],
        "Aside Free"
    );
    assert_eq!(
        model_opt["_meta"]["providerSources"][1]["remainingPercent"],
        92
    );

    // Update options before turn 1.
    let (set_resp, _) = client
        .call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": "thought_level", "value": "ultrabrowse" }),
        )
        .await;
    assert!(set_resp.get("error").is_none());
    let (set_speed, _) = client
        .call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": "serviceTier", "value": "fast" }),
        )
        .await;
    assert!(set_speed.get("error").is_none());

    // Turn 1: exec with explicit permission, model, effort, speed, cwd context, streaming chunks.
    let (prompt_resp, updates) = client
        .call(
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "Check status" }]
            }),
        )
        .await;
    assert_eq!(prompt_resp["result"]["stopReason"], "end_turn");
    assert!(
        updates
            .iter()
            .any(|u| { u["params"]["update"]["sessionUpdate"] == "agent_thought_chunk" })
    );
    assert!(updates.iter().any(|u| {
        u["params"]["update"]["sessionUpdate"] == "tool_call"
            && u["params"]["update"]["toolCallId"] == "tc_9"
    }));
    assert!(updates.iter().any(|u| {
        u["params"]["update"]["sessionUpdate"] == "tool_call_update"
            && u["params"]["update"]["status"] == "completed"
    }));
    assert!(updates.iter().any(|u| {
        u["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            && u["params"]["update"]["content"]["text"] == "Hello from fake aside!"
    }));
    assert!(store.load_active_journal().is_empty());

    // Turn 2 (same selection): resumes existing session.
    let (resume_resp, resume_updates) = client
        .call(
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "Follow up" }]
            }),
        )
        .await;
    assert_eq!(resume_resp["result"]["stopReason"], "end_turn");
    assert!(
        resume_updates
            .iter()
            .any(|u| { u["params"]["update"]["content"]["text"] == "Resumed reply!" })
    );

    // Turn 3 (mid-thread model switch): transparently starts fresh exec with handoff summary.
    let (switch_resp, _) = client
        .call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": "model", "value": "aside/normal" }),
        )
        .await;
    assert!(switch_resp.get("error").is_none());
    let (post_switch, _) = client
        .call(
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "Continue on Aside Normal" }]
            }),
        )
        .await;
    assert_eq!(post_switch["result"]["stopReason"], "end_turn");

    // Turn 4: cancellation (wait for started marker file, then send session/cancel).
    let (new_cancel_resp, _) = client
        .call("session/new", json!({ "cwd": work_dir.to_string_lossy() }))
        .await;
    let cancel_sid = new_cancel_resp["result"]["sessionId"]
        .as_str()
        .expect("cancel sid")
        .to_owned();
    let prompt_id = client
        .send_request(
            "session/prompt",
            json!({
                "sessionId": cancel_sid,
                "prompt": [{ "type": "text", "text": "HANG_PLEASE" }]
            }),
        )
        .await;
    // Wait until fake child proves startup via marker file (bounded polling, no fixed sleep).
    let mut waited = 0u32;
    while !started_flag.exists() && waited < 400 {
        tokio::task::yield_now().await;
        waited += 1;
        if !started_flag.exists() {
            // discipline-allow: test-fixed-sleep bounded readiness poll waiting on fake child start marker
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    assert!(started_flag.exists(), "fake child never wrote start marker");

    let cancel_req_id = client
        .send_request("session/cancel", json!({ "sessionId": cancel_sid }))
        .await;
    let mut saw_prompt_cancelled = false;
    let mut saw_cancel_ack = false;
    while !(saw_prompt_cancelled && saw_cancel_ack) {
        let msg = client.read_msg().await;
        if msg.get("id") == Some(&json!(cancel_req_id)) {
            saw_cancel_ack = true;
        } else if msg.get("id") == Some(&json!(prompt_id)) {
            assert_eq!(msg["result"]["stopReason"], "cancelled");
            saw_prompt_cancelled = true;
        }
    }

    // Delete session.
    let (del_resp, _) = client
        .call("session/delete", json!({ "sessionId": sid }))
        .await;
    assert!(del_resp.get("error").is_none());

    client.shutdown().await;

    let log_text = std::fs::read_to_string(&log_path).expect("read cli.log");
    assert!(
        log_text.contains("session stop --account u0 --json ses_orphan_999"),
        "expected startup zombie sweep in log:\n{log_text}"
    );
    assert!(
        log_text.contains("--permission full-access"),
        "expected explicit permission in log:\n{log_text}"
    );
    assert!(
        log_text.contains("session resume --account u0 ses_cli_001"),
        "expected session resume on turn 2:\n{log_text}"
    );
    assert!(
        log_text.contains("Continuing conversation after model/option change"),
        "expected mid-thread handoff summary after model change:\n{log_text}"
    );
    assert!(
        log_text.contains("session delete --account u0 --yes --json ses_cli_001"),
        "expected session delete:\n{log_text}"
    );
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks whether the process exists.
    if unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next())
                != Some('Z')
        }
        Err(_) => !cfg!(target_os = "linux"),
    }
}

async fn wait_for_file(path: &Path) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        // discipline-allow: test-fixed-sleep bounded poll waiting on child marker file
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

async fn wait_pid_gone(pid: i32, label: &str) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while pid_alive(pid) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{label} pid {pid} survived"
        );
        // discipline-allow: test-fixed-sleep bounded poll waiting on process exit
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

struct CleanupPids(Vec<i32>);
impl Drop for CleanupPids {
    fn drop(&mut self) {
        for &pid in &self.0 {
            if pid > 1 {
                // SAFETY: best-effort cleanup of test-spawned child/grandchild PIDs on panic.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
}

#[tokio::test]
async fn cancel_and_server_eof_terminate_entire_process_group_including_grandchildren() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("child.pid");
    let grandchild_pid_file = dir.path().join("grandchild.pid");
    let ready_file = dir.path().join("ready");
    let fake_cli = write_executable_script(
        dir.path(),
        "fake-aside-pgid",
        &format!(
            r#"#!/bin/sh
case "$1" in
  usage)
    echo '{{"plan":{{"slug":"free","name":"Free"}}}}'
    exit 0
    ;;
  exec)
    echo "created new session: ses_pg_001" >&2
    echo $$ > "{child_pid}"
    # Spawn a grandchild that ignores SIGTERM and holds stdout/stderr open.
    sh -c 'trap "" TERM; echo $$ > "{gc_pid}"; sleep 300' &
    while [ ! -s "{gc_pid}" ]; do :; done
    echo "ready" > "{ready}"
    trap 'exit 143' TERM
    while :; do sleep 1; done
    ;;
  session)
    echo '{{"outcome":"ok"}}'
    exit 0
    ;;
esac
exit 0
"#,
            child_pid = pid_file.display(),
            gc_pid = grandchild_pid_file.display(),
            ready = ready_file.display()
        ),
    );

    let cfg = AsideAcpConfig {
        aside_bin: fake_cli,
        api_token: None,
        api_url: "https://api.aside.com".to_owned(),
        account: Some("u0".to_owned()),
        profile: None,
        host: None,
        caller_agent: "other".to_owned(),
        state_dir: dir.path().join("state"),
        models_config_path: dir.path().join("models.toml"),
        aside_home: None,
    };

    let mut cleanup = CleanupPids(Vec::new());

    // 1. session/cancel kills BOTH child and SIGTERM-ignoring grandchild in its process group.
    let mut client = TestClient::start(cfg.clone());
    let _ = client
        .call("initialize", json!({ "protocolVersion": 1 }))
        .await;
    let (new_resp, _) = client.call("session/new", json!({ "cwd": "" })).await;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .expect("sid")
        .to_owned();
    let prompt_id = client
        .send_request(
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "hang" }] }),
        )
        .await;
    wait_for_file(&ready_file).await;
    let child_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let gc_pid: i32 = std::fs::read_to_string(&grandchild_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    cleanup.0.extend([child_pid, gc_pid]);

    let cancel_id = client
        .send_request("session/cancel", json!({ "sessionId": sid }))
        .await;
    let (mut got_cancel, mut got_prompt) = (false, false);
    while !(got_cancel && got_prompt) {
        let msg = client.read_msg().await;
        if msg.get("id") == Some(&json!(cancel_id)) {
            got_cancel = true;
        } else if msg.get("id") == Some(&json!(prompt_id)) {
            assert_eq!(msg["result"]["stopReason"], "cancelled");
            got_prompt = true;
        }
    }
    wait_pid_gone(child_pid, "cancelled child").await;
    wait_pid_gone(gc_pid, "cancelled grandchild").await;
    client.shutdown().await;

    // 2. Server stdin EOF cancels the active turn, kills child + grandchild, and exits cleanly.
    let _ = std::fs::remove_file(&pid_file);
    let _ = std::fs::remove_file(&grandchild_pid_file);
    let _ = std::fs::remove_file(&ready_file);
    let mut client2 = TestClient::start(cfg);
    let _ = client2
        .call("initialize", json!({ "protocolVersion": 1 }))
        .await;
    let (new_resp2, _) = client2.call("session/new", json!({ "cwd": "" })).await;
    let sid2 = new_resp2["result"]["sessionId"]
        .as_str()
        .expect("sid2")
        .to_owned();
    let _ = client2
        .send_request(
            "session/prompt",
            json!({ "sessionId": sid2, "prompt": [{ "type": "text", "text": "hang-eof" }] }),
        )
        .await;
    wait_for_file(&ready_file).await;
    let child_pid2: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let gc_pid2: i32 = std::fs::read_to_string(&grandchild_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    cleanup.0.extend([child_pid2, gc_pid2]);

    // Drop stdin (EOF) without sending session/cancel.
    client2.shutdown().await;
    wait_pid_gone(child_pid2, "eof child").await;
    wait_pid_gone(gc_pid2, "eof grandchild").await;
}

#[tokio::test]
async fn plain_stderr_diagnostics_and_multiline_error_blocks_are_preserved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fake_cli = write_executable_script(
        dir.path(),
        "fake-aside-stderr",
        r#"#!/bin/sh
case "$1" in
  usage)
    echo '{"plan":{"slug":"free","name":"Free"}}'
    exit 0
    ;;
  exec)
    case "$*" in
      *PLAIN_CLOSED*)
        echo "Aside isn't running. Open Aside and sign in first." >&2
        exit 1
        ;;
      *BULLET_MULTILINE*)
        echo "• Error" >&2
        echo "You are not signed in. Run aside login." >&2
        exit 1
        ;;
      *LOWER_ERROR*)
        echo "error: 429 rate limit exceeded" >&2
        exit 1
        ;;
    esac
    ;;
esac
exit 0
"#,
    );

    let cfg = AsideAcpConfig {
        aside_bin: fake_cli,
        api_token: None,
        api_url: "https://api.aside.com".to_owned(),
        account: Some("u0".to_owned()),
        profile: None,
        host: None,
        caller_agent: "other".to_owned(),
        state_dir: dir.path().join("state"),
        models_config_path: dir.path().join("models.toml"),
        aside_home: None,
    };

    let mut client = TestClient::start(cfg);
    let _ = client
        .call("initialize", json!({ "protocolVersion": 1 }))
        .await;
    let (new_resp, _) = client.call("session/new", json!({ "cwd": "" })).await;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .expect("sid")
        .to_owned();

    for (prompt, want_kind, want_substr) in [
        ("PLAIN_CLOSED", "browser_closed", "Aside isn't running"),
        ("BULLET_MULTILINE", "signed_out", "not signed in"),
        ("LOWER_ERROR", "rate_limited", "rate limit"),
    ] {
        let (resp, _) = client
            .call(
                "session/prompt",
                json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": prompt }] }),
            )
            .await;
        assert_eq!(
            resp["error"]["data"]["kind"], want_kind,
            "prompt {prompt} response: {resp}"
        );
        assert!(
            resp["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains(want_substr),
            "prompt {prompt} missing diagnostic: {resp}"
        );
    }

    client.shutdown().await;
}

#[tokio::test]
async fn dropped_short_command_kills_entire_process_group_including_grandchildren() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("short.pid");
    let gc_pid_file = dir.path().join("short-gc.pid");
    let ready_file = dir.path().join("short.ready");
    let fake_cli = write_executable_script(
        dir.path(),
        "fake-aside-short-drop",
        &format!(
            r#"#!/bin/sh
echo $$ > "{child_pid}"
sh -c 'trap "" TERM; echo $$ > "{gc_pid}"; sleep 300' &
while [ ! -s "{gc_pid}" ]; do :; done
echo "ready" > "{ready}"
sleep 300
"#,
            child_pid = child_pid_file.display(),
            gc_pid = gc_pid_file.display(),
            ready = ready_file.display()
        ),
    );
    let cfg = AsideAcpConfig {
        aside_bin: fake_cli,
        api_token: None,
        api_url: "https://api.aside.com".to_owned(),
        account: None,
        profile: None,
        host: None,
        caller_agent: "other".to_owned(),
        state_dir: dir.path().join("state"),
        models_config_path: dir.path().join("models.toml"),
        aside_home: None,
    };

    let mut cleanup = CleanupPids(Vec::new());
    let cfg_clone = cfg.clone();
    let task = tokio::spawn(async move { goat2_aside_acp::cli::probe_usage(&cfg_clone).await });
    wait_for_file(&ready_file).await;
    let child_pid: i32 = std::fs::read_to_string(&child_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let gc_pid: i32 = std::fs::read_to_string(&gc_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    cleanup.0.extend([child_pid, gc_pid]);

    task.abort();
    let _ = task.await;
    wait_pid_gone(child_pid, "dropped short-command child").await;
    wait_pid_gone(gc_pid, "dropped short-command grandchild").await;
}

#[tokio::test]
async fn leaked_pipe_fd_in_detached_process_does_not_deadlock_turn_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let holder_pid_file = dir.path().join("holder.pid");
    let fake_cli = write_executable_script(
        dir.path(),
        "fake-aside-leaked-fd",
        &format!(
            r#"#!/bin/sh
case "$1" in
  usage)
    echo '{{"plan":{{"slug":"free","name":"Free"}}}}'
    exit 0
    ;;
  exec)
    echo "created new session: ses_fd_leak" >&2
    printf "partial output"
    python3 -c 'import subprocess, sys; p = subprocess.Popen(["sleep", "60"], start_new_session=True); open(sys.argv[1], "w").write(str(p.pid))' "{holder}"
    exit 0
    ;;
esac
exit 0
"#,
            holder = holder_pid_file.display()
        ),
    );
    let cfg = AsideAcpConfig {
        aside_bin: fake_cli,
        api_token: None,
        api_url: "https://api.aside.com".to_owned(),
        account: Some("u0".to_owned()),
        profile: None,
        host: None,
        caller_agent: "other".to_owned(),
        state_dir: dir.path().join("state"),
        models_config_path: dir.path().join("models.toml"),
        aside_home: None,
    };

    let mut cleanup = CleanupPids(Vec::new());
    let mut client = TestClient::start(cfg);
    let _ = client
        .call("initialize", json!({ "protocolVersion": 1 }))
        .await;
    let (new_resp, _) = client.call("session/new", json!({ "cwd": "" })).await;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .expect("sid")
        .to_owned();
    let (prompt_resp, updates) = client
        .call(
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "hello" }] }),
        )
        .await;
    if let Ok(raw) = std::fs::read_to_string(&holder_pid_file)
        && let Ok(pid) = raw.trim().parse::<i32>()
    {
        cleanup.0.push(pid);
    }
    assert_eq!(prompt_resp["result"]["stopReason"], "end_turn");
    assert!(updates.iter().any(|u| {
        u["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            && u["params"]["update"]["content"]["text"] == "partial output"
    }));
    client.shutdown().await;
}
