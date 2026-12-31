//! A pause between the writes an agent makes on one tab, for sites that turn fast input away. Off unless
//! [PACE_ENV] is set. Reads never wait.

use super::args::refused;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// The host switch with the pause in milliseconds. Unset and 0 mean no pause, and more than [MAX_GAP] means that.
const PACE_ENV: &str = "GOAT2_BROWSER_PACE_MS";
const MAX_GAP: Duration = Duration::from_secs(5);

static PACE: LazyLock<Pace> = LazyLock::new(|| {
    let value = std::env::var(PACE_ENV).ok();
    Pace::new(parse_gap(value.as_deref()).unwrap_or_else(|unknown| {
        tracing::warn!(value = %unknown, "{PACE_ENV} is not a number of milliseconds; tab input is not paced");
        Duration::ZERO
    }))
});

/// The pause of this host.
pub(super) fn host_pace() -> &'static Pace {
    &PACE
}

fn parse_gap(value: Option<&str>) -> Result<Duration, String> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(Duration::ZERO),
        Some(raw) => match raw.parse() {
            Ok(ms) => Ok(Duration::from_millis(ms).min(MAX_GAP)),
            Err(_) => Err(raw.to_owned()),
        },
    }
}

/// When the last write on each tab ended, by thread and tab.
pub(super) struct Pace {
    gap: Duration,
    ended: Mutex<HashMap<(String, String), Instant>>,
}

impl Pace {
    fn new(gap: Duration) -> Self {
        Self {
            gap,
            ended: Mutex::default(),
        }
    }

    /// Waits until the pause after the last write on this tab is over. A pause that reaches the deadline of the
    /// cell is refused at once: the write could not be sent any more.
    pub(super) async fn wait(&self, thread: &str, tab: &str, deadline: Instant) -> Option<Value> {
        if self.gap.is_zero() {
            return None;
        }
        let key = (thread.to_owned(), tab.to_owned());
        let due = *self.ended.lock().unwrap().get(&key)? + self.gap;
        if due >= deadline && due > Instant::now() {
            return Some(refused(
                "not_sent",
                "This host pauses between writes on a tab, and the pause ends after the cell's deadline; nothing was sent.",
                "Run the remaining steps in a new cell.",
            ));
        }
        tokio::time::sleep_until(due).await;
        None
    }

    pub(super) fn wrote(&self, thread: &str, tab: &str) {
        if self.gap.is_zero() {
            return;
        }
        let now = Instant::now();
        let mut ended = self.ended.lock().unwrap();
        ended.retain(|_, at| now < *at + self.gap);
        ended.insert((thread.to_owned(), tab.to_owned()), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn writes_on_one_tab_are_spaced_and_other_tabs_and_an_unset_pause_never_wait() {
        let set = [None, Some(" "), Some("0"), Some("250"), Some("999999")];
        let gaps = set.map(|value| parse_gap(value).unwrap().as_millis());
        assert_eq!(gaps, [0, 0, 0, 250, 5_000]);
        assert_eq!(parse_gap(Some("fast")), Err("fast".to_owned()));

        let start = Instant::now();
        let deadline = start + Duration::from_secs(1);
        let pace = Pace::new(Duration::from_millis(400));
        // The tab, and when its write goes out. The pause starts when the write before has ended.
        for (tab, at) in [("a", 0), ("b", 0), ("a", 400), ("a", 800), ("b", 800)] {
            assert_eq!(pace.wait("t", tab, deadline).await, None);
            assert_eq!(start.elapsed(), Duration::from_millis(at), "{tab}");
            pace.wrote("t", tab);
        }
        assert_eq!(pace.wait("other", "a", deadline).await, None);
        let late = pace.wait("t", "a", deadline).await.unwrap();
        assert_eq!(late["error"]["code"], "not_sent");
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(800),
            "a refusal does not wait"
        );

        let off = Pace::new(Duration::ZERO);
        off.wrote("t", "a");
        assert_eq!(off.wait("t", "a", deadline).await, None);
        assert_eq!(start.elapsed(), Duration::from_millis(800));
    }
}
