//! The native subagents and workflows of one engine session, as a host tracks them from
//! [crate::EngineEvent::SubagentUpdate] and their items. State only: the host redacts, stores and
//! sends.
//!
//! [NativeWorkList] holds what runs, [NativeWorkFeed] decides when a changed list is sent, and
//! [StartedRows] knows the started items whose end the host may have to store itself.

mod feed;
mod list;
mod rows;

pub use feed::{LIVE_WORK_EVERY, NativeTask, NativeTaskState, NativeWorkFeed, NextSend};
pub use list::{NativeWorkList, NewWork, Update, WorkChange};
pub use rows::{StartedRows, settle_row};

/// Most running tasks, and most started rows of a kind, kept for one thread.
const KEPT: usize = 1024;

#[cfg(test)]
#[path = "native_work/tests.rs"]
mod tests;
