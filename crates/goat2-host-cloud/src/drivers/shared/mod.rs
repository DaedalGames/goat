//! Provider-neutral helpers shared by cloud drivers (`codex`, `claude`, `antigravity`, `grok`, and future drivers):
//! policy/repository access checks, scrubbed CLI execution, spawn-input validation, and per-session reservation guards.

pub(super) mod access;
pub(super) mod cli;
pub(super) mod input;
pub(super) mod reservation;
#[cfg(all(test, unix))]
#[path = "kit_tests.rs"]
pub(super) mod testkit;
