//! Whether the page shows a CAPTCHA or bot challenge. Only a person answers one: the agent is told about it, and nothing it
//! sends reaches the page while it shows. Nothing here clicks, solves or waits for a challenge.

use super::super::tab::TabHandle;
use serde_json::Value;

const PROBE_FN: &str =
    include_str!("../../../../packages/browser-core/src/page-scripts/challenge_probe.js");

/// Ops that could act on the page, so also on a challenge. Reading, leaving the page and the person's own input stay
/// possible, and a saved login or secret keeps its own checks.
pub(super) fn could_act(op: &str) -> bool {
    matches!(
        op,
        "click"
            | "type_text"
            | "press_key"
            | "paste"
            | "set_value"
            | "select"
            | "drag"
            | "upload"
            | "evaluate"
            | "wait_for_function"
            | "route"
            | "clear_storage"
    )
}

/// The challenge a person sees on the page now. A page that cannot be read has none: a dialog blocks its scripts, and an op
/// that acts on it fails the same way.
pub(super) async fn visible(handle: &TabHandle) -> Option<Value> {
    let looked = super::race_with_dialog(handle, handle.call_world(PROBE_FN, &[])).await;
    looked
        .ok()
        .flatten()
        .filter(|shown| shown["vendor"].is_string())
}
