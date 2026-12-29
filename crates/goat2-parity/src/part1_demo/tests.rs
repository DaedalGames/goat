use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

use crate::fake_codex::claim_count;

use super::atime::{access_times_work, age_logs, logs_read};
use super::criteria_storage::v1_size;
use super::criteria_wake::{
    RECORDED_ANSWER, WORKER_RESULT, initial_prompts_ok, wake_reaches_engine,
};
use super::fixtures::{
    host_text, native_thread, read_lines, remap, sessions, set_answer, split_first_turn, turn_text,
    with_mcp_call, write_transcript,
};
use super::host::token;
use super::workdir::{OWNER_MARK, owned_work_root, remove_owned};

fn simple() -> Vec<Value> {
    read_lines(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("scenarios/simple_turn/transcripts/codex.ndjson"),
    )
    .unwrap()
}

#[test]
fn remap_gives_each_copy_its_own_native_ids_and_keeps_named_ones() {
    let base = sessions(&simple()).remove(0);
    let original = native_thread(&base).unwrap();
    let a = remap(&base, 1, &HashSet::new());
    let b = remap(&base, 2, &HashSet::new());
    let (ta, tb) = (native_thread(&a).unwrap(), native_thread(&b).unwrap());
    assert!(ta != original && tb != original && ta != tb);
    assert_eq!(turn_text(&a), turn_text(&base), "texts are not ids");
    let kept = remap(&base, 3, &[original.clone()].into());
    assert_eq!(native_thread(&kept).unwrap(), original);
}

#[test]
fn the_mcp_call_comes_right_after_turn_started_and_host_text_marks_turn_start() {
    let base = sessions(&simple()).remove(0);
    let (_, turn) = split_first_turn(&base);
    assert_eq!(turn[0]["frame"]["method"], "turn/start");
    let with = with_mcp_call(&turn, "goat_call", json!({"path": "thread.start"}));
    let at = with
        .iter()
        .position(|r| r["type"] == "goat_mcp_call")
        .unwrap();
    assert_eq!(with[at - 1]["frame"]["method"], "turn/started");
    assert_eq!(with.len(), turn.len() + 1);
    let mut marked = turn.clone();
    host_text(&mut marked, &["x"]);
    assert_eq!(marked[0]["hostTextContains"], json!(["x"]));
    assert!(
        marked[1..]
            .iter()
            .all(|r| r.get("hostTextContains").is_none())
    );
}

/// Review r1: --work used to take an existing directory and remove it recursively.
#[test]
fn the_work_dir_is_a_new_child_and_cleanup_spares_the_base() {
    let base = std::env::temp_dir().join(format!(
        "goat2-part1-demo-base-{}-{}",
        std::process::id(),
        token()
    ));
    std::fs::create_dir_all(base.join("keep")).unwrap();
    std::fs::write(base.join("keep/user.txt"), "mine").unwrap();
    // An unmarked directory with the demo's name prefix is not ours either.
    std::fs::create_dir_all(base.join("goat2-part1-demo-not-mine")).unwrap();
    let root = owned_work_root(Some(base.clone())).unwrap();
    assert_eq!(root.parent(), Some(base.as_path()));
    std::fs::create_dir_all(root.join("c1-10/data")).unwrap();
    assert!(!remove_owned(&base), "the base has no owner mark");
    assert!(!remove_owned(&base.join("keep")));
    // A run that is still alive keeps its work dir (here: this test process owns it).
    let live = owned_work_root(Some(base.clone())).unwrap();
    assert!(root.exists() && live.exists(), "a live run's dir stays");
    // The next run removes the work dir an earlier, finished run left (scratch is overwritten),
    // and only it: mark root as made by a process that has exited.
    let mut done = Command::new("true").spawn().unwrap();
    let dead = done.id();
    done.wait().unwrap();
    std::fs::write(root.join(OWNER_MARK), dead.to_string()).unwrap();
    let other = owned_work_root(Some(base.clone())).unwrap();
    assert_ne!(root, other);
    assert!(!root.exists() && other.exists() && live.exists());
    assert!(base.join("goat2-part1-demo-not-mine").exists());
    assert_eq!(
        std::fs::read_to_string(base.join("keep/user.txt")).unwrap(),
        "mine"
    );
    assert!(remove_owned(&other));
    assert!(!other.exists());
    assert!(remove_owned(&live));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn initial_briefs_reject_surrogates_and_changed_authored_text() {
    let prompt = "synthetic task";
    let p = "## Standing instructions\nYou are GOAT Bot's working session\n## Standing notes\n(none)\n## Journal\n(none)\n## Recent conversation\n(none)\n## Open work\n(none)\n## Current message\nsynthetic task".to_owned();
    let w = "[GOAT: the agent in GOAT thread \"parent\" sent this message, not the user.]\n\nsynthetic task\n\n---\nThis work came in through GOAT from GOAT as worker thread child.\nLeave the bot's notes unchanged\nthread.report_result\nPersonal data rule: read browser memory or history".to_owned();
    assert!(initial_prompts_ok(
        std::slice::from_ref(&p),
        std::slice::from_ref(&w),
        prompt,
        "parent",
        "child"
    ));
    assert!(!initial_prompts_ok(
        &[prompt.into()],
        std::slice::from_ref(&w),
        prompt,
        "parent",
        "child"
    ));
    assert!(!initial_prompts_ok(
        std::slice::from_ref(&p),
        std::slice::from_ref(&w),
        "different",
        "parent",
        "child"
    ));
    assert!(!initial_prompts_ok(
        std::slice::from_ref(&p),
        &[w.replace("thread.report_result", "missing")],
        prompt,
        "parent",
        "child"
    ));
    assert!(!initial_prompts_ok(
        std::slice::from_ref(&p),
        &[w.replace("Personal data rule:", "missing:")],
        prompt,
        "parent",
        "child"
    ));
    assert!(!initial_prompts_ok(
        &[p],
        &[w],
        prompt,
        "other-parent",
        "child"
    ));
}

/// Review r1: a wrong worker result (or wake text) must fail criteria 4 and 5.
#[test]
fn a_wake_counts_only_with_the_result_in_the_stored_input_and_the_engine_prompt() {
    let must = [WORKER_RESULT, "finished: completed"];
    let good = format!("[child thread t \"task\" finished: completed]\n{WORKER_RESULT}");
    assert!(wake_reaches_engine(
        &good,
        std::slice::from_ref(&good),
        &must
    ));
    let mutated = "[child thread t \"task\" finished: completed]\nMUTATED WRONG RESULT";
    assert!(!wake_reaches_engine(mutated, &[mutated.to_owned()], &must));
    assert!(
        !wake_reaches_engine(&good, &[mutated.to_owned()], &must),
        "engine got another text"
    );
    assert!(
        !wake_reaches_engine(&good, &[], &must),
        "engine got nothing"
    );
    assert!(!wake_reaches_engine(
        &good,
        &[good.clone(), good.clone()],
        &must
    ));
    assert!(!wake_reaches_engine("", &[String::new()], &must));
}

#[test]
fn the_worker_answer_is_replaced_in_items_and_deltas() {
    let mut worker = sessions(&simple()).remove(0);
    set_answer(&mut worker, RECORDED_ANSWER, WORKER_RESULT);
    let text = serde_json::to_string(&worker).unwrap();
    assert!(!text.contains(&format!("\"{RECORDED_ANSWER}\"")));
    let deltas: String = worker
        .iter()
        .filter(|r| r["frame"]["method"] == "item/agentMessage/delta")
        .filter_map(|r| r["frame"]["params"]["delta"].as_str())
        .collect();
    assert_eq!(deltas, WORKER_RESULT);
    assert!(text.contains(WORKER_RESULT));
    assert_eq!(
        turn_text(&worker),
        turn_text(&sessions(&simple())[0]),
        "the prompt stays"
    );
}

/// Review r1: an invalid v1 measurement must not become a zero.
#[test]
fn a_v1_measurement_counts_only_when_complete_and_checkpointed() {
    let size = json!({"sends": 1, "dbBytes": 4096, "walBytes": 0, "checkpoint": {"busy": 0, "log": 0, "checkpointed": 0}});
    let trace = json!({"outcome": {"outcome": "ok"}, "incomplete": false, "events": [
        {"kind": "input.accepted"}, {"kind": "run.started"}, {"kind": "run.finished", "status": "done"}]});
    assert_eq!(v1_size(&size, &trace, 1), Ok(4096));
    let mut no_db = size.clone();
    no_db.as_object_mut().unwrap().remove("dbBytes");
    assert!(v1_size(&no_db, &trace, 1).is_err());
    let mut no_wal = size.clone();
    no_wal.as_object_mut().unwrap().remove("walBytes");
    assert!(v1_size(&no_wal, &trace, 1).is_err());
    let mut busy = size.clone();
    busy["checkpoint"]["busy"] = json!(1);
    assert!(v1_size(&busy, &trace, 1).is_err());
    let mut no_cp = size.clone();
    no_cp["checkpoint"] = Value::Null;
    assert!(v1_size(&no_cp, &trace, 1).is_err());
    assert!(v1_size(&size, &trace, 2).is_err(), "turn count");
    let mut incomplete = trace.clone();
    incomplete["incomplete"] = json!(true);
    assert!(v1_size(&size, &incomplete, 1).is_err());
    let mut failed = trace.clone();
    failed["events"][2]["status"] = json!("failed");
    assert!(v1_size(&size, &failed, 1).is_err());
    assert!(v1_size(&size, &Value::Null, 1).is_err());
}

#[test]
fn access_times_show_which_logs_were_read() {
    let dir = std::env::temp_dir().join(format!("goat2-part1-demo-atime-{}", token()));
    for t in ["a", "b"] {
        std::fs::create_dir_all(dir.join("threads").join(t)).unwrap();
        std::fs::write(dir.join("threads").join(t).join("goat.jsonl"), "{}\n").unwrap();
    }
    if !access_times_work(&dir).unwrap() {
        std::fs::remove_dir_all(&dir).unwrap();
        eprintln!("access times not recorded on this volume; skipped");
        return;
    }
    assert_eq!(age_logs(&dir).unwrap(), 2);
    assert!(logs_read(&dir).unwrap().is_empty());
    std::fs::read(dir.join("threads/b/goat.jsonl")).unwrap();
    assert_eq!(logs_read(&dir).unwrap(), ["b"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_composed_transcript_has_one_claim_per_session() {
    let rec = simple();
    let base = sessions(&rec).remove(0);
    let dir = std::env::temp_dir().join(format!("goat2-part1-demo-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.ndjson");
    let copies: Vec<Vec<Value>> = (1..=3).map(|c| remap(&base, c, &HashSet::new())).collect();
    write_transcript(&path, &rec[0], &copies, &dir).unwrap();
    let claims = claim_count(&path);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(claims.unwrap(), 3);
}
