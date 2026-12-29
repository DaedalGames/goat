//! Per-session in-flight reservation guards shared by cloud drivers. Ensures at most one
//! message or control step is in flight per `(account, session)` pair at a time.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// An account and one of its sessions.
pub(in crate::drivers) type SessionKey = (String, String);

pub(in crate::drivers) fn session_key(account: &str, session: &str) -> SessionKey {
    (account.to_owned(), session.to_owned())
}

/// Tracks `(account, session)` pairs with an in-flight step, optionally holding pending
/// driver-specific state `P` attached while reserved. Its lock is never held across an await.
pub(in crate::drivers) struct ReservationTable<P = ()> {
    reserved: Mutex<HashMap<SessionKey, Option<P>>>,
}

impl<P> Default for ReservationTable<P> {
    fn default() -> Self {
        Self {
            reserved: Mutex::default(),
        }
    }
}

impl<P> ReservationTable<P> {
    fn lock(&self) -> MutexGuard<'_, HashMap<SessionKey, Option<P>>> {
        self.reserved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves `(account, session)` if it is not already reserved and `is_busy` returns false.
    /// `is_busy` runs while the reservation lock is held so external turn-state transitions that
    /// release a reservation after recording active state cannot race with a new reservation.
    pub(in crate::drivers) fn try_reserve_when(
        &'static self,
        account: &str,
        session: &str,
        is_busy: impl FnOnce(&SessionKey) -> bool,
    ) -> Option<Reserved<P>> {
        let key = session_key(account, session);
        let mut reserved = self.lock();
        match reserved.entry(key.clone()) {
            Entry::Occupied(_) => None,
            Entry::Vacant(free) => {
                if is_busy(&key) {
                    return None;
                }
                free.insert(None);
                Some(Reserved { table: self, key })
            }
        }
    }

    /// Reserves `(account, session)` when no other step is currently reserved for it.
    pub(in crate::drivers) fn reserve(
        &'static self,
        account: &str,
        session: &str,
    ) -> Option<Reserved<P>> {
        self.try_reserve_when(account, session, |_| false)
    }

    /// Whether a step for `(account, session)` is currently reserved.
    pub(in crate::drivers) fn is_reserved(&self, account: &str, session: &str) -> bool {
        self.lock().contains_key(&session_key(account, session))
    }

    /// Reads a clone of any pending value attached to an active reservation.
    pub(in crate::drivers) fn pending(&self, account: &str, session: &str) -> Option<P>
    where
        P: Clone,
    {
        self.lock()
            .get(&session_key(account, session))
            .and_then(Option::as_ref)
            .cloned()
    }
}

/// Guard for one in-flight step on `(account, session)`. Free again when dropped.
pub(in crate::drivers) struct Reserved<P: 'static = ()> {
    table: &'static ReservationTable<P>,
    key: SessionKey,
}

impl<P: 'static> Reserved<P> {
    pub(in crate::drivers) fn key(&self) -> &SessionKey {
        &self.key
    }

    /// Attaches pending driver state to this reservation while it is held.
    pub(in crate::drivers) fn attach(&self, value: P) {
        if let Some(slot) = self.table.lock().get_mut(&self.key) {
            *slot = Some(value);
        }
    }
}

impl<P: 'static> Drop for Reserved<P> {
    fn drop(&mut self) {
        self.table.lock().remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;

    #[test]
    fn reservation_blocks_duplicates_and_releases_on_drop() {
        static TABLE: LazyLock<ReservationTable<u32>> = LazyLock::new(ReservationTable::default);

        assert!(!TABLE.is_reserved("acct", "sess"));
        assert_eq!(TABLE.pending("acct", "sess"), None);

        let guard = TABLE.reserve("acct", "sess").unwrap();
        assert_eq!(guard.key(), &session_key("acct", "sess"));
        assert!(TABLE.is_reserved("acct", "sess"));
        assert!(TABLE.reserve("acct", "sess").is_none());

        guard.attach(42);
        assert_eq!(TABLE.pending("acct", "sess"), Some(42));

        drop(guard);
        assert!(!TABLE.is_reserved("acct", "sess"));
        assert_eq!(TABLE.pending("acct", "sess"), None);

        let again = TABLE.reserve("acct", "sess");
        assert!(again.is_some());
    }

    #[test]
    fn try_reserve_when_respects_external_busy_predicate() {
        static TABLE: LazyLock<ReservationTable> = LazyLock::new(ReservationTable::default);

        assert!(TABLE.try_reserve_when("acct", "busy", |_| true).is_none());
        assert!(!TABLE.is_reserved("acct", "busy"));

        let guard = TABLE.try_reserve_when("acct", "busy", |_| false);
        assert!(guard.is_some());
        assert!(TABLE.is_reserved("acct", "busy"));
    }
}
