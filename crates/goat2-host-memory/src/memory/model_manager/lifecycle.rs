//! Runtime embedder access, prewarm, unload, memory-pressure backoff, and idle reaper for
//! [`BekkoModelManager`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use goat2_contracts::{MemorySemanticState, MemorySemanticStatus};
use goat2_memory::semantic::{BekkoOnnxEmbedder, Embedder};
use tokio::time::Instant;

use super::{BEKKO_ESTIMATED_RAM_BYTES, BekkoModelManager};

fn is_failed_state(state: MemorySemanticState) -> bool {
    matches!(
        state,
        MemorySemanticState::Error | MemorySemanticState::FallbackFtsOnly
    )
}

impl BekkoModelManager {
    fn last_used_elapsed(&self) -> Duration {
        self.last_used_at
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .elapsed()
    }

    /// Runs `f` with the loaded Bekko embedder when semantic search is enabled and warm, or with
    /// `None` (Exact + FTS5 lanes only) otherwise.
    pub fn with_ready_embedder<R>(&self, f: impl FnOnce(Option<&dyn Embedder>) -> R) -> R {
        if !self.is_vector_ready() {
            return f(None);
        }
        // A vector rebuild calls this once per batch: let a waiting search take the lock between
        // batches instead of queueing behind the whole rebuild.
        let yield_until = std::time::Instant::now() + Duration::from_millis(5);
        while self.search_waiters.load(Ordering::SeqCst) > 0
            && std::time::Instant::now() < yield_until
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.run_with_embedder(self.lock_embedder(), f)
    }

    /// Search's form of [`Self::with_ready_embedder`]: waits at most `wait` for the embedder (a
    /// vector rebuild may hold it for a batch) and runs `f` with `None` (Exact + FTS5 lanes) when
    /// it is still busy. `f` also gets the time spent waiting, so the search can shrink its budget.
    pub fn with_ready_embedder_within<R>(
        &self,
        wait: Duration,
        f: impl FnOnce(Option<&dyn Embedder>, Duration) -> R,
    ) -> R {
        if !self.is_vector_ready() {
            return f(None, Duration::ZERO);
        }
        let started = std::time::Instant::now();
        self.search_waiters.fetch_add(1, Ordering::SeqCst);
        struct Waiting<'a>(&'a AtomicUsize);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let waiting = Waiting(&self.search_waiters);
        let guard = loop {
            match self.embedder.try_lock() {
                Ok(guard) => break Some(guard),
                Err(std::sync::TryLockError::Poisoned(p)) => break Some(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) if started.elapsed() >= wait => {
                    break None;
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        };
        drop(waiting);
        let waited = started.elapsed();
        match guard {
            Some(guard) => self.run_with_embedder(guard, |emb| f(emb, waited)),
            None => f(None, waited),
        }
    }

    fn run_with_embedder<R>(
        &self,
        guard: std::sync::MutexGuard<'_, BekkoOnnxEmbedder>,
        f: impl FnOnce(Option<&dyn Embedder>) -> R,
    ) -> R {
        let mut guard = guard;
        self.touch_used();
        let out = if guard.is_ready() {
            f(Some(&*guard as &dyn Embedder))
        } else {
            f(None)
        };
        // Stamp the end of the use too, before the lock is released: an embedding longer than
        // the idle timeout is not idle the moment it finishes.
        self.touch_used();
        // The session went away under a loaded model (an embedding worker crashed or timed out):
        // drop to ReadyUnloaded so the next search rewarms it in the background, and search keeps
        // the Exact + FTS5 lanes meanwhile.
        if self.loaded.load(Ordering::SeqCst) && !guard.is_ready() {
            self.unload_locked(&mut guard);
            drop(guard);
            goat2_host_kit::heap::release_free_heap();
        }
        out
    }

    /// Installs a lock-free/cheap predicate reporting whether host memory pressure is active.
    pub fn set_memory_pressure_probe(&self, probe: Arc<dyn Fn() -> bool + Send + Sync>) {
        *self
            .memory_pressure_probe
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(probe);
    }

    /// Suppresses automatic background prewarm and vector sync for at least `duration`
    /// (called when the H-23 low-memory watchdog triggers).
    pub fn suppress_prewarm_for(&self, duration: Duration) {
        let until = std::time::Instant::now() + duration;
        let mut slot = self
            .pressure_suppress_until
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if slot.is_none_or(|cur| until > cur) {
            *slot = Some(until);
        }
    }

    /// True when host memory pressure is active or a recent H-23 watchdog suppression window holds.
    pub fn is_memory_pressure_active(&self) -> bool {
        let suppressed = {
            let mut slot = self
                .pressure_suppress_until
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(until) = *slot {
                if std::time::Instant::now() < until {
                    true
                } else {
                    *slot = None;
                    false
                }
            } else {
                false
            }
        };
        if suppressed {
            return true;
        }
        let probe = self
            .memory_pressure_probe
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        probe.is_some_and(|p| p())
    }

    /// Triggers a single-flight, off-thread unload in response to low-memory pressure and
    /// suppresses automatic re-prewarm for `suppress_for`. Safe to invoke from a synchronous
    /// watchdog hook without blocking `pressure::Monitor`.
    pub fn trigger_pressure_unload(self: &Arc<Self>, suppress_for: Duration) {
        self.suppress_prewarm_for(suppress_for);
        // A held embedder can be a load in progress: the unload then waits for it.
        if !self.loaded.load(Ordering::SeqCst) && self.embedder.try_lock().is_ok() {
            return;
        }
        if self
            .pressure_unload_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let mm = Arc::clone(self);
        let run_unload = move || {
            struct ResetGuard<'a>(&'a AtomicBool);
            impl Drop for ResetGuard<'_> {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::SeqCst);
                }
            }
            let _guard = ResetGuard(&mm.pressure_unload_in_flight);
            mm.unload_if_loaded();
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn_blocking(run_unload);
        } else if std::thread::Builder::new()
            .name("bekko-pressure-unload".to_owned())
            .spawn(run_unload)
            .is_err()
        {
            self.pressure_unload_in_flight
                .store(false, Ordering::SeqCst);
            self.unload_if_loaded();
        }
    }

    fn unload_if_loaded(&self) {
        let mut embedder = self.lock_embedder();
        if self.loaded.load(Ordering::SeqCst) {
            self.unload_locked(&mut embedder);
            drop(embedder);
            goat2_host_kit::heap::release_free_heap();
        }
    }

    /// Moves a failed state (`Error` / `FallbackFtsOnly`) back to `ReadyUnloaded` when the attached
    /// backend says its failure may be retried now ([`goat2_memory::semantic::BekkoInferenceBackend::can_retry_load`]), so the
    /// next search rewarms the model. Returns `true` when it re-armed. The idle reaper calls it.
    pub fn maybe_rearm_after_backend_failure(&self) -> bool {
        if !self.is_enabled() || self.loaded.load(Ordering::SeqCst) {
            return false;
        }
        if !is_failed_state(self.status().state) {
            return false;
        }
        let backend = self
            .backend
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if !backend.is_some_and(|b| b.can_retry_load()) || !self.is_installed_on_disk() {
            return false;
        }
        self.status_tx.send_if_modified(|st| {
            if !is_failed_state(st.state)
                || !self.is_enabled()
                || self.loaded.load(Ordering::SeqCst)
            {
                return false;
            }
            st.state = MemorySemanticState::ReadyUnloaded;
            st.error = None;
            true
        })
    }

    /// Marks the model warm in memory if all artifacts are already installed on disk.
    ///
    /// Never blocks on network downloads: if the model is not installed yet, transitions to
    /// `FallbackFtsOnly` (or preserves `Downloading`).
    pub fn prewarm(&self) -> MemorySemanticStatus {
        if !self.is_enabled() {
            return self.status();
        }
        let status = self.prewarm_locked(&mut self.lock_embedder());
        // Parsing tokenizer.json peaks near 400 MB and glibc keeps that heap after the parse.
        goat2_host_kit::heap::release_free_heap();
        status
    }

    fn prewarm_locked(&self, embedder: &mut BekkoOnnxEmbedder) -> MemorySemanticStatus {
        if !self.is_installed_on_disk() {
            self.loaded.store(false, Ordering::SeqCst);
            embedder.unload();
            return self.update_status(|st| {
                st.ram_bytes = 0;
                if self.is_enabled() && st.state != MemorySemanticState::Downloading {
                    st.state = MemorySemanticState::FallbackFtsOnly;
                }
            });
        }
        // Two callers can find the model cold at once; the second must not load it again.
        let result = if !self.is_enabled() || embedder.is_ready() {
            Ok(())
        } else {
            embedder.prewarm().inspect(|()| self.touch_used())
        };
        // Turned off before the lock or during the load.
        if !self.is_enabled() {
            return self.unload_locked(embedder);
        }
        self.loaded.store(result.is_ok(), Ordering::SeqCst);
        match result {
            Ok(()) => self.update_status(|st| {
                st.state = MemorySemanticState::ReadyWarm;
                st.download_percent = Some(100);
                st.ram_bytes = match embedder.ram_bytes() {
                    0 => BEKKO_ESTIMATED_RAM_BYTES,
                    bytes => bytes,
                };
                st.error = None;
            }),
            Err(err) => {
                let broken = self.has_inference_backend()
                    && embedder.semantic_state() == MemorySemanticState::Error;
                self.update_status(|st| {
                    st.state = if broken {
                        MemorySemanticState::Error
                    } else {
                        MemorySemanticState::FallbackFtsOnly
                    };
                    st.download_percent = Some(100);
                    st.ram_bytes = 0;
                    st.error = Some(err.to_string());
                })
            }
        }
    }

    /// Unloads the model from memory (`ReadyUnloaded`, `ram_bytes = 0`). Waits for a load or an
    /// embedding in progress, so async callers run it on the blocking pool.
    pub fn unload(&self) -> MemorySemanticStatus {
        let status = self.unload_locked(&mut self.lock_embedder());
        goat2_host_kit::heap::release_free_heap();
        status
    }

    /// Unloads the model ONLY when loaded and `idle_unload_after` has elapsed since the last embedding
    /// use, active engine sessions or not. Returns `true` if the model was unloaded. Skips a contended
    /// embedder lock (e.g. a vector rebuild in progress): it is in use, and the caller must not wait.
    pub fn maybe_unload_if_idle(&self) -> bool {
        if !self.loaded.load(Ordering::SeqCst) {
            return false;
        }
        if self.last_used_elapsed() < self.idle_unload_after {
            return false;
        }
        let Ok(mut guard) = self.embedder.try_lock() else {
            return false;
        };
        // An embedding may have run and finished between the check above and the lock.
        if self.last_used_elapsed() < self.idle_unload_after {
            return false;
        }
        self.unload_locked(&mut guard);
        drop(guard);
        goat2_host_kit::heap::release_free_heap();
        true
    }

    /// Reaps a loaded model at its idle deadline and retries a failed backend while needed.
    /// Stops when the owning manager is dropped.
    pub fn start_idle_reaper(
        self: &Arc<Self>,
        check_interval: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        let wake = Arc::clone(&self.reaper_wake);
        let mut status = self.watch_status();
        let interval = check_interval.max(Duration::from_millis(5));
        tokio::spawn(async move {
            let mut retry_at = None;
            loop {
                let Some(mgr) = weak.upgrade() else { break };
                let loaded = mgr.loaded.load(Ordering::SeqCst);
                let deadline = if loaded {
                    retry_at = None;
                    let last = *mgr.last_used_at.lock().unwrap_or_else(|p| p.into_inner());
                    Some((last + mgr.idle_unload_after).max(Instant::now()))
                } else if mgr.is_enabled() && is_failed_state(mgr.status().state) {
                    // The backend exposes only a boolean retry predicate, not its next deadline.
                    Some(*retry_at.get_or_insert_with(|| Instant::now() + interval))
                } else {
                    retry_at = None;
                    None
                };
                drop(mgr);
                tokio::select! {
                    changed = status.changed() => {
                        if changed.is_err() { break; }
                        status.borrow_and_update();
                    }
                    _ = wake.notified() => {}
                    _ = async {
                        match deadline {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        retry_at = None;
                        let Some(mgr) = weak.upgrade() else { break };
                        #[cfg(test)]
                        mgr.reaper_ticks.fetch_add(1, Ordering::SeqCst);
                        let unload_due = loaded && mgr.last_used_elapsed() >= mgr.idle_unload_after;
                        let rearm_due = !loaded
                            && mgr.is_enabled()
                            && is_failed_state(mgr.status().state);
                        // Offload unload (`guard.unload()`, `malloc_trim(0)`, disk stat) and
                        // backend rearm off the Tokio async worker thread.
                        let unloaded = if unload_due || rearm_due {
                            let mgr_blocking = Arc::clone(&mgr);
                            match tokio::task::spawn_blocking(move || {
                                let unloaded = mgr_blocking.maybe_unload_if_idle();
                                mgr_blocking.maybe_rearm_after_backend_failure();
                                unloaded
                            })
                            .await
                            {
                                Ok(unloaded) => unloaded,
                                Err(err) => {
                                    tracing::warn!(%err, "bekko idle reaper blocking task failed");
                                    false
                                }
                            }
                        } else {
                            false
                        };
                        // A busy embedder can outlive the deadline; wait before trying again.
                        let still_due = mgr.last_used_elapsed() >= mgr.idle_unload_after;
                        if loaded && !unloaded && mgr.loaded.load(Ordering::SeqCst) && still_due {
                            drop(mgr);
                            tokio::select! {
                                _ = tokio::time::sleep(interval) => {},
                                _ = wake.notified() => {},
                                changed = status.changed() => if changed.is_err() { break; },
                            }
                        }
                    }
                }
            }
        })
    }
}
