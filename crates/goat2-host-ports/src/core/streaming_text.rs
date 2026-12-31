//! The live text of an unfinished item and its offsets. Moved unchanged from goat2-host-core `core/mod.rs`.

use goat2_contracts::{ContentStreamKind, ItemId, text::utf16_len};

/// Text of an unfinished item, with where its item began: the log head and the time of its first
/// delta (a side chat places it among the parent's messages, side_chat.rs).
///
/// A stream is live while it is in its thread's `LiveThread::streaming`. It leaves that list
/// BEFORE the line that ends it is appended (stream_done before the item's item.completed,
/// stream_clear before the run's cut items and run.finished, actor.rs), so a subscriber that
/// finds it live (`Host::live_streams`) and sends its text sends it before that line. Command and
/// file-change output streams are never persisted (no item.completed is written for them); they
/// only leave the live list at the run's end.
#[derive(Clone)]
pub struct StreamingText {
    pub item_id: ItemId,
    /// Host-unique ([STREAM_IDS]): what a subscriber asks `Host::live_streams` about.
    pub stream: u64,
    pub kind: ContentStreamKind,
    /// The stream from `base` on: all of it, except a `command_output` item keeps its last
    /// [goat2_contracts::limits::COMMAND_OUTPUT_TAIL_UTF16] units (v1 CommandOutputHub.ts).
    pub text: String,
    /// UTF-16 units of the whole stream so far: the next append's offset.
    pub units: u64,
    /// UTF-16 units dropped before `text`.
    pub base: u64,
    /// When it was last written, for the live command limit (least recently written loses its
    /// tail).
    pub written: u64,
    pub after_seq: u64,
    pub at: String,
    pub secret_tail: (zeroize::Zeroizing<String>, bool),
    pub genui_gate: Option<goat2_host_kit::genui_sanitize::GenUiStreamGate>,
    /// Kept for a cut answer but never sent: nobody knows yet whether it is for the person
    /// (`Runtime::run_has_person`).
    pub hidden: bool,
}

/// Orders streaming writes host-wide ([StreamingText::written]).
static STREAM_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Stream ids, host-wide and never reused while the host runs ([StreamingText::stream]).
pub static STREAM_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl StreamingText {
    /// Append `text` and keep a `command_output` item to its tail; returns the offset it went at.
    pub fn push(&mut self, text: &str) -> u64 {
        let offset = self.units;
        self.text.push_str(text);
        self.units += utf16_len(text);
        self.written = STREAM_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.kind == ContentStreamKind::CommandOutput {
            let max = goat2_contracts::limits::COMMAND_OUTPUT_TAIL_UTF16 as u64;
            if self.units - self.base > max + crate::util::command_tail_slack() {
                self.base +=
                    crate::util::keep_utf16_tail(&mut self.text, self.units - self.base, max);
            }
        }
        offset
    }

    pub fn gate_emit(&mut self, text: Option<&str>) -> Option<(u64, String)> {
        use goat2_secret_redaction::{live, replacement};
        use zeroize::Zeroize;
        let ready =
            goat2_host_kit::genui_sanitize::GenUiStreamGate::step_opt(&mut self.genui_gate, text);
        let (tail, matched) = &mut self.secret_tail;
        let mut out = if tail.is_empty() {
            ready?
        } else {
            let mut part = ready.unwrap_or_default();
            let mut joined = String::with_capacity(tail.len() + part.len());
            // A full first line may have been held for a longer, multiline match.
            if *matched && live::find_first_live_secret_offset(tail.as_bytes()).is_none() {
                joined.push_str(replacement());
            } else {
                joined.push_str(tail);
            }
            tail.zeroize();
            joined.push_str(&part);
            part.zeroize();
            joined
        };
        if live::live_secret_count() != 0 {
            let (redacted, end) =
                live::redact_prefix(&out, replacement().as_bytes(), text.is_none());
            if end < out.len() {
                tail.push_str(&out[end..]);
                *matched = live::find_first_live_secret_offset(tail.as_bytes()).is_some();
            }
            if end < out.len() || redacted.is_some() {
                let clean = redacted.unwrap_or_else(|| out[..end].to_owned());
                out.zeroize();
                out = clean;
            }
            if out.is_empty() {
                return None;
            }
        }
        Some((self.push(&out), out))
    }

    /// What a snapshot sends: at most the limit's tail, with its base.
    pub fn sendable(&self) -> (u64, &str) {
        if self.kind != ContentStreamKind::CommandOutput {
            return (self.base, &self.text);
        }
        let max = goat2_contracts::limits::COMMAND_OUTPUT_TAIL_UTF16 as u64;
        let (cut, dropped) = crate::util::utf16_tail(&self.text, self.units - self.base, max);
        (self.base + dropped, &self.text[cut..])
    }

    pub fn holds_command_tail(&self) -> bool {
        self.kind == ContentStreamKind::CommandOutput && !self.text.is_empty()
    }
}
