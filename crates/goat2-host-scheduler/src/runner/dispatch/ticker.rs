//! Scheduled task background ticker loop and Hub-gated due-task claiming (split from
//! runner/dispatch.rs).

use super::super::*;
use super::{bot_target, check_target};
use goat2_host_ports::scheduled_tasks::TimerClaim;

impl Runner {
    /// Never advance an archived copy or admit a bot firing across cutover.
    /// The ordinary claim still quarantines corrupt rows and runs unrelated
    /// timers while the Hub is unavailable. No store lock spans a quorum call.
    pub(in crate::runner) async fn claim_due(
        &self,
        host: &Host,
        now: i64,
    ) -> Result<Vec<TaskRecord>, ScheduleError> {
        self.claim_due_gated(
            host,
            now,
            true,
            async |claim: &mut (dyn FnMut() + Send + '_),
                   release: &mut (dyn FnMut(&str) + Send + '_)| {
                host.bot_runtime()
                    .claim_bot_timers(host, claim, release)
                    .await
            },
        )
        .await
    }

    /// [Self::claim_due] with a stand-in Hub claim and no backoff, for tests that retry at once.
    #[cfg(test)]
    pub(crate) async fn claim_due_with(
        &self,
        host: &Host,
        now: i64,
        claim_bot_timers: impl AsyncFnOnce(
            &mut (dyn FnMut() + Send + '_),
            &mut (dyn FnMut(&str) + Send + '_),
        ) -> Result<(), String>,
    ) -> Result<Vec<TaskRecord>, ScheduleError> {
        self.claim_due_gated(host, now, false, claim_bot_timers)
            .await
    }

    /// `backoff`: the ticker's path. After a Hub claim fails, bot timers stay due without asking
    /// the Hub until [goat2_host_ports::scheduled_tasks::guards::HubClaimBackoff] allows it.
    pub(crate) async fn claim_due_gated(
        &self,
        host: &Host,
        now: i64,
        backoff: bool,
        claim_bot_timers: impl AsyncFnOnce(
            &mut (dyn FnMut() + Send + '_),
            &mut (dyn FnMut(&str) + Send + '_),
        ) -> Result<(), String>,
    ) -> Result<Vec<TaskRecord>, ScheduleError> {
        let pending = std::cell::RefCell::new(std::collections::BTreeMap::new());
        let mut claimed = self
            .store()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .claim_due_tasks_if(now, |task| {
                if let Some(id) = bot_target(host, task) {
                    pending.borrow_mut().insert(task.id.clone(), id);
                    false
                } else {
                    true
                }
            })?;
        let hub_claims = || {
            self.hub_claim_backoff()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        };
        if backoff && !pending.borrow().is_empty() && hub_claims().blocked(now) {
            tracing::debug!("Hub timer claim waits after a failure; bot timers stay due");
            return Ok(claimed);
        }
        let mut allowed = std::collections::BTreeMap::new();
        for (key, id) in pending.into_inner() {
            match check_target(host, &id).await {
                Ok(()) => {
                    allowed.insert(key, id);
                }
                Err(err) => tracing::debug!(task_id = %key, %err, "Hub timer target unavailable"),
            }
        }
        if allowed.is_empty() {
            return Ok(claimed);
        }
        // Only the runtime knows when it can seal a timer claim. Until it calls
        // us the occurrence must remain due, even if another writer is active.
        let bots = std::sync::Mutex::new(None);
        let mut claim = || {
            let due = std::cell::RefCell::new(std::collections::BTreeMap::new());
            let tasks = self
                .store()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .claim_due_tasks_if(now, |task| {
                    let allow = allowed.get(&task.id).is_some_and(|id| {
                        task.bound_thread_id.as_deref() == Some(id.as_str())
                            && !host.bot_runtime().bot_writes_frozen(host)
                            && crate::bot::output_still_valid(host, id).is_ok()
                    });
                    if allow && let Some(at) = task.next_run_at_ms {
                        due.borrow_mut().insert(task.id.clone(), at);
                    }
                    allow
                });
            *bots.lock().unwrap_or_else(|p| p.into_inner()) = Some((tasks, due.into_inner()));
        };
        // A claim the Hub could not seal fired nothing. Make it due again and say why, so
        // the occurrence is retried and the failure shows on the routine (#6215).
        let mut release = |error: &str| {
            let claimed = bots.lock().unwrap_or_else(|p| p.into_inner());
            let Some((Ok(tasks), due)) = claimed.as_ref() else {
                return;
            };
            let claims: Vec<_> = tasks
                .iter()
                .filter_map(|t| Some(TimerClaim::new(t, *due.get(&t.id)?)))
                .collect();
            if claims.is_empty() {
                return;
            }
            let message = format!("The Hub could not confirm this run, so it stays due: {error}");
            match self
                .store()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .release_claimed_tasks(&claims, &message, now)
            {
                Ok(released) => tracing::warn!(released, %error, "Hub timer claim released"),
                Err(err) => {
                    tracing::error!(%err, %error, "cannot release an unsealed Hub timer claim")
                }
            }
        };
        let sealed = claim_bot_timers(&mut claim, &mut release).await;
        if backoff {
            hub_claims().record(now, sealed.is_ok());
        }
        let bots = bots
            .into_inner()
            .unwrap_or_else(|p| p.into_inner())
            .map(|(tasks, _)| tasks);
        if let Err(err) = &sealed {
            let phase = if bots.is_some() { "seal" } else { "admission" };
            tracing::warn!(phase, %err, "Hub timer claim failed");
        }
        // An uncertain seal must never be compensated by firing the old copy.
        match bots {
            Some(Ok(tasks)) if sealed.is_ok() => claimed.extend(tasks),
            Some(Err(err)) => tracing::warn!(%err, "Hub timer store claim failed"),
            None if sealed.is_ok() => {
                tracing::error!("Hub returned success without claiming timers")
            }
            _ => {}
        }
        Ok(claimed)
    }

    /// The routine still exists, its end has not come, and an automatic run was not given a later start since
    /// `claimed` was read. A manual run may start one that is off or whose start is ahead (`schedule run` in the
    /// terminal comes through the ticker, with that start already on the claimed record).
    pub(super) fn check_still_runs(
        &self,
        store: &ScheduleStore,
        claimed: &TaskRecord,
        automatic: bool,
    ) -> Result<(), ScheduleError> {
        let id = &claimed.id;
        let task = store
            .get_task(id)?
            .ok_or_else(|| ScheduleError::NotFound(format!("scheduled task '{id}' was deleted")))?;
        let now_ms = self.now_ms();
        if automatic && task.starts_at_ms != claimed.starts_at_ms && !task.started_at(now_ms) {
            return Err(ScheduleError::PermissionDenied(
                goat2_host_ports::scheduled_tasks::starts::NOT_STARTED.to_owned(),
            ));
        }
        if task.expired_at(now_ms) {
            return Err(ScheduleError::PermissionDenied(
                goat2_host_ports::scheduled_tasks::expiry::EXPIRED.to_owned(),
            ));
        }
        Ok(())
    }

    pub(in crate::runner) async fn ticker_loop(self: Arc<Self>, host: Host) {
        let mut last_maintenance_ms = self.now_ms();
        let mut error_backoff: Option<Duration> = None;
        loop {
            if host.is_shutting_down() {
                let mut store = self.store().lock().unwrap_or_else(|p| p.into_inner());
                store.maintain(true);
                return;
            }

            // Register wakeup interest BEFORE querying the store so a concurrent create/update/poke
            // cannot slip between the query and sleeping.
            let notified = self.wake().notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let now_ms = self.now_ms();
            if now_ms.saturating_sub(last_maintenance_ms) >= STORE_MAINTENANCE_INTERVAL_MS {
                let mut store = self.store().lock().unwrap_or_else(|p| p.into_inner());
                store.maintain(true);
                last_maintenance_ms = now_ms;
            }

            // Before the claim: an expired routine is never due.
            let expired = self.expire_due();
            if let Err(err) = &expired {
                tracing::warn!(%err, "expired scheduled tasks were not turned off");
            }
            // The ticker wakes at least every [MAX_TICK_SLEEP], so an endpoint opens within that of its start.
            if let Err(err) = self.open_started() {
                tracing::warn!(%err, "webhook endpoints of started scheduled tasks were not opened");
            }
            let (earliest, first_end) = {
                let store = self.store().lock().unwrap_or_else(|p| p.into_inner());
                (store.earliest_next_run_ms(), store.earliest_expiry_ms())
            };

            let earliest = match earliest {
                Ok(v) => v,
                Err(err) => {
                    tracing::warn!(%err, "scheduled tasks ticker failed to query earliest next_run_at_ms");
                    let backoff = next_tick_backoff(error_backoff);
                    error_backoff = Some(backoff);
                    tokio::select! {
                        _ = notified => {}
                        _ = tokio::time::sleep(backoff) => {}
                    }
                    continue;
                }
            };

            let now_ms = self.now_ms();
            if let Some(next_ms) = earliest
                && next_ms <= now_ms
            {
                #[cfg(test)]
                self.tick_claim_attempts().fetch_add(1, Ordering::SeqCst);
                let claim_result = self.claim_due(&host, now_ms).await;

                match claim_result {
                    Ok(claimed) if !claimed.is_empty() => {
                        error_backoff = None;
                        for task in claimed {
                            if host.is_shutting_down() {
                                return;
                            }
                            let svc = Arc::clone(&self);
                            let dispatch_host = host.clone();
                            let dispatch_handle = tokio::spawn(async move {
                                if let Err(err) =
                                    svc.dispatch_task(&dispatch_host, task, now_ms).await
                                {
                                    tracing::warn!(%err, "scheduled task dispatch failed");
                                }
                            });
                            host.track(&dispatch_handle);
                        }
                        continue;
                    }
                    Ok(_) => {
                        let backoff = next_tick_backoff(error_backoff);
                        error_backoff = Some(backoff);
                        tokio::select! {
                            _ = notified => {}
                            _ = tokio::time::sleep(backoff) => {}
                        }
                        continue;
                    }
                    Err(err) => {
                        tracing::warn!(%err, "scheduled tasks ticker failed to claim due tasks");
                        let backoff = next_tick_backoff(error_backoff);
                        error_backoff = Some(backoff);
                        tokio::select! {
                            _ = notified => {}
                            _ = tokio::time::sleep(backoff) => {}
                        }
                        continue;
                    }
                }
            }

            error_backoff = None;
            // After a failure the next ordinary wake-up tries again, not a past end at once.
            let next_end = expired.and(first_end).ok().flatten();
            let sleep_dur = match earliest.into_iter().chain(next_end).min() {
                Some(next_ms) => {
                    let delta_ms = next_ms.saturating_sub(now_ms).max(1) as u64;
                    Duration::from_millis(delta_ms).min(MAX_TICK_SLEEP)
                }
                None => MAX_TICK_SLEEP,
            };

            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(sleep_dur) => {}
            }
        }
    }
}
