//! What the browser itself says about a page of an attached Chrome: content policy, CORS and mixed content.
//!
//! A page cannot notice `Log.enable`, unlike the console (ops_logs_console.rs). The extension tells three
//! kinds of messages in its own words, with nothing of the page in them (apps/chrome-extension/src/browserMessages.ts).

use super::super::network_record::same_origin;
use super::super::tab::{TabEntry, TabHandle};
use super::RequestOwner;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::Instant;

const ENABLE_BUDGET: Duration = Duration::from_secs(2);

/// Asks for them on every read: the extension may have let go of the tab since, and asking twice changes nothing.
/// Chrome repeats what it kept of the page before it answers, and the extension leaves out what is from before it had
/// the tab, so nothing comes twice.
pub(super) async fn enable(handle: &TabHandle) {
    if handle.with_tab(|t| t.dialog.is_none()) != Some(true) {
        return;
    }
    let until = handle.deadline.min(Instant::now() + ENABLE_BUDGET);
    let _ = handle.cdp_until("Log.enable", json!({}), until).await;
}

/// Keeps one message of an attached tab. One of another site's frame, or of nobody known, is only counted.
pub(crate) fn record(tab: &mut TabEntry, params: &Value) {
    let entry = &params["entry"];
    let (Some(text), Some(at)) = (entry["text"].as_str(), entry["timestamp"].as_f64()) else {
        return;
    };
    let logs = &mut tab.logs;
    if tab.external_tab_id.is_none() {
        return;
    }
    if !same_origin(&tab.url, entry["url"].as_str().unwrap_or_default()) {
        logs.dropped += 1;
        return;
    }
    let kind = match entry["level"].as_str() {
        Some("error") => "console.error",
        Some("warning") => "console.warn",
        Some("verbose") => "console.debug",
        _ => "console.info",
    };
    let logged = Some((at, None));
    logs.push(RequestOwner::default(), kind, text.to_owned(), None, logged);
}
