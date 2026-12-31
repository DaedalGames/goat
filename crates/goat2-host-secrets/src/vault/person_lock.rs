//! The lock a person puts on the Vault, and how often a passphrase may be tried on it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, TryLockError};

use super::VaultError;

/// The longest pause after a wrong passphrase.
const LONGEST_PAUSE_MS: i64 = 60_000;

#[derive(Default)]
struct Wrong {
    pause_ms: i64,
    until: i64,
}

#[derive(Default)]
pub(crate) struct PersonLock {
    locked: AtomicBool,
    wrong: Mutex<Wrong>,
}

impl PersonLock {
    pub(super) fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    pub(super) fn lock(&self) {
        self.locked.store(true, Ordering::SeqCst);
    }

    /// Opens the lock when `is_right` says so. One try at a time, because each takes a lot of memory, and after a wrong one
    /// the next has to wait: 1 second, then twice as long each time.
    pub(super) fn open(
        &self,
        now: i64,
        is_right: impl FnOnce() -> Result<bool, VaultError>,
    ) -> Result<(), VaultError> {
        let mut wrong = match self.wrong.try_lock() {
            Ok(wrong) => wrong,
            Err(TryLockError::Poisoned(wrong)) => wrong.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(VaultError::TryLater),
        };
        // A clock that was set back does not make the pause longer.
        if now < wrong.until && wrong.until - now <= wrong.pause_ms {
            return Err(VaultError::TryLater);
        }
        if is_right()? {
            *wrong = Wrong::default();
            self.locked.store(false, Ordering::SeqCst);
        } else {
            wrong.pause_ms = (wrong.pause_ms * 2).clamp(1000, LONGEST_PAUSE_MS);
            wrong.until = now + wrong.pause_ms;
        }
        Ok(())
    }
}
