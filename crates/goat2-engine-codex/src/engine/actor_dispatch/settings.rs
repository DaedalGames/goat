//! Settings that change while the session runs: the runtime mode, and Codex's own turn and thread
//! settings.

use super::*;

/// Runs a request up to its first wait, which writes its frame before anything sent later, and
/// leaves the answer to a task.
async fn write_then_wait(request: impl Future<Output = ()> + Send + 'static) {
    let mut request = Box::pin(request);
    let waits =
        std::future::poll_fn(|cx| std::task::Poll::Ready(request.as_mut().poll(cx).is_pending()))
            .await;
    if waits {
        tokio::spawn(request);
    }
}

/// Whether turn/settings/update can turn `active` into `next`: it cannot clear an effort, and
/// persistence mode starts and ends only with a turn.
fn can_change_in_turn(active: &ActiveTurnSettings, next: &ActiveTurnSettings) -> bool {
    let persistent = |s: &ActiveTurnSettings| s.effort.as_deref() == Some("persistent");
    (next.effort.is_some() || active.effort.is_none()) && persistent(active) == persistent(next)
}

/// Whether this Codex process will refuse the method every time: it does not know it (0.180 answers
/// that as an invalid request), or turn changes are behind a feature that is off.
fn is_unsupported(result: &Result<Value, CallError>) -> bool {
    matches!(result, Err(CallError::Rpc(e)) if e.code == crate::protocol::METHOD_NOT_FOUND
        || e.message.contains("unknown variant")
        || e.message.contains("step_model_switching"))
}

impl Actor {
    /// v1 endSessionApprovalsOnModeChange (CodexAdapterV2.ts:1150-1158): a mode change ends every
    /// session allowance, so A -> B -> A does not bring A's allowances back.
    pub(super) fn change_runtime_mode(&mut self, mode: &RuntimeMode) {
        if *mode != self.runtime_mode {
            self.allowance = SessionAllowance::default();
            self.subagent_allowances.clear();
            self.allowance_epoch += 1;
            self.runtime_mode = mode.clone();
        }
    }

    /// Settings for the next turn. The runtime mode counts at once for the approvals GOAT answers
    /// itself; the running turn changes too where Codex can do that, and `reply` waits for it, so
    /// a steer sent after it goes into a turn with these settings or is queued.
    pub(in crate::engine) async fn set_config(
        &mut self,
        settings: TurnSettings,
        reply: oneshot::Sender<Result<(), EngineError>>,
    ) {
        let next = ActiveTurnSettings::from_selection(&settings.model_selection);
        self.configured_settings = Some(next.clone());
        let old_mode = self.runtime_mode.clone();
        if !self.bot_api_confined {
            self.change_runtime_mode(&settings.runtime_mode);
        }
        let old_reviewer = runtime::runtime_defaults(old_mode).approvals_reviewer;
        let defaults = runtime::runtime_defaults(self.runtime_mode.clone());
        let waits_for_codex_turn = self.owned.as_ref().is_none_or(|o| o.hold.is_some());
        if waits_for_codex_turn {
            if self.dispatch.is_none()
                && !self.bot_api_confined
                && self.strict_mcp_only_tools.is_none()
                && !self.thread_settings_unsupported
            {
                self.update_thread_settings(next, defaults).await;
            }
            let _ = reply.send(Ok(()));
            return;
        }
        // An unanswered change can still turn the settings into something else.
        let unsettled = self.turn_settings_in_flight > 0;
        let running = self
            .owned
            .as_ref()
            .filter(|o| o.started && !o.interrupting && o.pending_finish.is_none())
            .filter(|_| !self.turn_settings_unsupported);
        let Some(owned) = running else {
            let _ = reply.send(Ok(()));
            return;
        };
        let selection = owned.active_settings.as_ref().is_some_and(|active| {
            (unsettled || *active != next) && can_change_in_turn(active, &next)
        });
        if !selection && !unsettled && defaults.approvals_reviewer == old_reviewer {
            let _ = reply.send(Ok(()));
            return;
        }
        let turn_id = owned.turn_id.clone();
        let params = crate::protocol::client::TurnSettingsUpdateParams {
            thread_id: self.codex_thread.clone(),
            turn_id: turn_id.clone(),
            model: selection.then(|| next.model.clone()),
            effort: next.effort.clone().filter(|_| selection),
            service_tier: selection.then(|| next.service_tier.clone()),
            approvals_reviewer: defaults.approvals_reviewer.to_owned(),
        };
        self.turn_settings_in_flight += 1;
        let conn = self.conn.clone();
        let answers = self.settings_answers.clone();
        write_then_wait(async move {
            let result = conn
                .request_without_probe(
                    methods::TURN_SETTINGS_UPDATE,
                    &params,
                    SETTINGS_UPDATE_LIMIT,
                )
                .await;
            let _ = answers.send(SettingsAnswer::Turn {
                turn_id,
                settings: selection.then_some(next),
                reply,
                result,
            });
        })
        .await;
    }

    /// Codex starts turns by itself too (a goal's next one): they run with the thread's settings.
    /// GOAT's own turn/start carries everything, so an answer changes nothing.
    async fn update_thread_settings(
        &mut self,
        next: ActiveTurnSettings,
        defaults: runtime::RuntimeDefaults,
    ) {
        let params = crate::protocol::client::ThreadSettingsUpdateParams {
            thread_id: self.codex_thread.clone(),
            model: next.model,
            effort: next.effort,
            service_tier: next.service_tier,
            approval_policy: defaults.approval_policy,
            approvals_reviewer: defaults.approvals_reviewer.to_owned(),
            sandbox_policy: sandbox_policy(
                defaults.sandbox_policy,
                &self.additional_workspace_roots,
            ),
        };
        let conn = self.conn.clone();
        let answers = self.settings_answers.clone();
        write_then_wait(async move {
            let result = conn
                .request_without_probe(
                    methods::THREAD_SETTINGS_UPDATE,
                    &params,
                    SETTINGS_UPDATE_LIMIT,
                )
                .await;
            let _ = answers.send(SettingsAnswer::Thread { result });
        })
        .await;
    }

    pub(in crate::engine) fn on_settings_answer(&mut self, answer: SettingsAnswer) {
        match answer {
            SettingsAnswer::Thread { result } => {
                self.thread_settings_unsupported |= is_unsupported(&result);
            }
            SettingsAnswer::Turn {
                turn_id,
                settings,
                reply,
                result,
            } => {
                self.turn_settings_in_flight = self.turn_settings_in_flight.saturating_sub(1);
                self.turn_settings_unsupported |= is_unsupported(&result);
                // Anything but "applied" leaves the turn's settings as they are known, so a steer
                // that needs the new ones waits for the next turn.
                let applied = result.is_ok_and(|v| v["status"] == "applied");
                if applied
                    && let Some(settings) = settings
                    && let Some(owned) = self.owned.as_mut().filter(|o| o.turn_id == turn_id)
                {
                    if owned.model.is_some() {
                        owned.model = Some(settings.model.clone());
                    }
                    self.subagents.set_default_model(&settings.model);
                    owned.active_settings = Some(settings.clone());
                    self.last_turn_settings = Some(settings);
                }
                let _ = reply.send(Ok(()));
            }
        }
    }
}
