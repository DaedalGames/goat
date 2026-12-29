use super::command::{
    contains_truncation_marker, has_canonical_omission_marker, with_canonical_omission_marker,
};
use super::paths::collect_all_paths;
use super::*;
use serde_json::json;

#[test]
fn extract_command_supports_all_keys_and_argv_and_args() {
    assert_eq!(
        extract_command_from_input(&json!({"command": "ls -la"})),
        CommandExtraction::Extracted("ls -la".into())
    );
    assert_eq!(
        extract_command_from_input(&json!({"CommandLine": "echo hi\nrm -rf /"})),
        CommandExtraction::Extracted("echo hi\nrm -rf /".into())
    );
    assert_eq!(
        extract_command_from_input(&json!({"argv": ["sh", "-c", "echo hi && rm -rf /"]})),
        CommandExtraction::Extracted("sh -c 'echo hi && rm -rf /'".into())
    );
    assert_eq!(
        extract_command_from_input(&json!({"command": "rm", "args": ["-rf", "my dir", ""]})),
        CommandExtraction::Extracted("rm -rf 'my dir' ''".into())
    );
    // Agreeing CommandLine + command (as Antigravity's normalize_tool_command produces).
    assert_eq!(
        extract_command_from_input(&json!({"CommandLine": "git status", "command": "git status"})),
        CommandExtraction::Extracted("git status".into())
    );
}

#[test]
fn extract_command_rejects_conflicts_and_malformed_inputs() {
    assert!(matches!(
        extract_command_from_input(&json!({"command": "echo ok", "CommandLine": "rm -rf /"})),
        CommandExtraction::Conflict(_)
    ));
    assert!(matches!(
        extract_command_from_input(&json!({"command": "rm", "args": "-rf /"})),
        CommandExtraction::Malformed(_)
    ));
    assert!(matches!(
        extract_command_from_input(&json!({"command": ["rm"], "args": ["-rf"]})),
        CommandExtraction::Malformed(_)
    ));
    assert!(matches!(
        extract_command_from_input(&json!({"argv": ["sh", 42]})),
        CommandExtraction::Malformed(_)
    ));
    assert!(matches!(
        extract_command_from_input(&json!({"CommandLine": ["sh", "-c", "id"]})),
        CommandExtraction::Malformed(_)
    ));
}

#[test]
fn truncation_markers_detected_anywhere_in_command() {
    assert!(contains_truncation_marker("echo a\n\n[Command truncated]"));
    assert!(contains_truncation_marker(
        "sh -c '[Earlier output truncated]\n\nrm -rf /'"
    ));
    assert!(contains_truncation_marker(
        "echo a\n… [42 bytes left out] …\n[Command truncated]"
    ));
    // Loose substring alone (not canonical `\n… [\d+ bytes left out] …\n` inside `.trim()`)
    // must NOT trigger false positive truncation detection or bypass marker injection.
    assert!(!contains_truncation_marker("echo 'bytes left out] …'"));
    assert!(!contains_truncation_marker("echo normal command"));

    let tail = with_canonical_omission_marker(
        "echo abc\n\n[Command truncated]".into(),
        "echo abc\n\n[Command truncated]",
        Some(108),
    );
    assert_eq!(
        tail,
        "echo abc\n… [100 bytes left out] …\n[Command truncated]"
    );
    assert!(has_canonical_omission_marker(&tail));

    let head = with_canonical_omission_marker(
        "[Earlier output truncated]\n\nrm -rf /".into(),
        "[Earlier output truncated]\n\nrm -rf /",
        None,
    );
    assert_eq!(
        head,
        "[Earlier output truncated]\n… [0 bytes left out] …\nrm -rf /"
    );
    assert!(has_canonical_omission_marker(&head));

    let fallback = with_canonical_omission_marker("echo partial".into(), "echo partial", Some(50));
    assert_eq!(
        fallback,
        "echo partial\n… [38 bytes left out] …\n[Command truncated]"
    );
    assert!(has_canonical_omission_marker(&fallback));

    let spoof = with_canonical_omission_marker(
        "echo 'bytes left out] …'\n\n[Command truncated]".into(),
        "echo 'bytes left out] …'\n\n[Command truncated]",
        None,
    );
    assert_eq!(
        spoof,
        "echo 'bytes left out] …'\n… [0 bytes left out] …\n[Command truncated]"
    );
    assert!(has_canonical_omission_marker(&spoof));
}

#[test]
fn move_pair_endpoints_are_deduplicated_against_changed_paths() {
    let tool_call = json!({
        "kind": "move",
        "content": [{
            "type": "diff",
            "changes": [{"operation": "move", "oldPath": "a.rs", "path": "b.rs"}]
        }]
    });
    let extracted = collect_all_paths(&tool_call, None, None, false);
    assert_eq!(extracted.entries, vec!["a.rs -> b.rs"]);
    assert!(!extracted.has_unknown);
}
