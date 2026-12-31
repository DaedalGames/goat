//! The router owns the live holds. A durable card alone never grants access after a restart.
use super::engines::RoutingTabPort;
use super::live_frames::BrowserLiveFramesHub;
use super::relay::{TabPort, TabRelay, TabSend};
use crate::util::new_id;
use goat2_contracts::screen_relay::{ScreenTabOutcome, ScreenTabRef, ScreenTabRefusalReason};
use goat2_contracts::{
    BrowserEngine, BrowserTabOwner, EngineBackend, HandoffLocation, HandoffNeed, HandoffTarget,
    HandoffTargetId, HandoffTargetKnown, HandoffTitle, RequestHandoff, RequestId, RequestKind,
    RequestOpened, RequestOrigin, ThreadId,
};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::oneshot;
use tokio::time::{Duration, Instant};

pub const WAKE: &str = "The person is done with the CAPTCHA. Observe the tab again before acting.";
pub const TITLE: &str = "Complete the CAPTCHA in this browser tab";
const GONE: &str =
    "This CAPTCHA handoff is no longer current. Dismiss it and observe the tab again.";
const CONTROL: &str = "Release control of this tab before choosing Done.";

pub fn is_captcha(r: &RequestOpened) -> bool {
    r.kind == RequestKind::Handoff
        && r.handoff
            .as_ref()
            .is_some_and(|h| h.need == Some(HandoffNeed::Captcha))
}

pub(crate) type Route = (u64, BrowserEngine, Option<EngineBackend>, Option<String>);

#[derive(Clone)]
struct Lease {
    thread: ThreadId,
    tab: ScreenTabRef,
    route: Option<Route>,
    generation: u64,
    id: RequestId,
    expires: chrono::DateTime<chrono::Utc>,
}

struct Entry {
    lease: Lease,
    check: Option<String>,
    verified: bool,
    opened: Option<oneshot::Sender<()>>,
    refused: bool,
}

#[derive(Default)]
pub struct Handoffs(Mutex<Vec<Entry>>);

tokio::task_local! { static CELL: (Arc<RoutingTabPort>, ThreadId); }

/// The refusal may be caught in JavaScript. Keep it with the cell until its row is written.
pub async fn scope<F: Future>(
    router: &Arc<RoutingTabPort>,
    thread: &ThreadId,
    cell: F,
) -> F::Output {
    CELL.scope((router.clone(), thread.clone()), cell).await
}

pub(crate) fn hold(tab: &ScreenTabRef, challenge: bool) -> bool {
    CELL.try_with(|(router, thread)| {
        let route = router.handoff_route(thread, tab);
        router.handoffs.reserve(thread, tab, route, challenge)
    })
    .unwrap_or(false)
}

impl Handoffs {
    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reserve(
        &self,
        thread: &ThreadId,
        tab: &ScreenTabRef,
        route: Option<Route>,
        challenge: bool,
    ) -> bool {
        let mut entries = self.entries();
        let now = chrono::Utc::now();
        let prior = entries
            .iter()
            .position(|e| e.lease.thread == *thread && e.lease.tab.tab_id == tab.tab_id);
        if let Some(i) = prior {
            let e = &mut entries[i];
            if e.lease.expires <= now && !challenge {
                entries.swap_remove(i);
                return false;
            }
            if e.lease.tab == *tab && e.lease.route == route && e.lease.expires > now {
                e.refused = true;
                return true;
            }
        } else if !challenge {
            return false;
        }
        let generation = prior.map_or(1, |i| entries.swap_remove(i).lease.generation + 1);
        entries.push(Entry {
            lease: Lease {
                thread: thread.clone(),
                tab: tab.clone(),
                route,
                generation,
                id: RequestId::new(new_id("captcha")),
                expires: now + chrono::Duration::minutes(30),
            },
            check: None,
            verified: false,
            opened: None,
            refused: true,
        });
        true
    }

    // The extension can detach its idle debugger. A claim of the same physical tab must still wait.
    pub(crate) fn claim_blocked(
        &self,
        request: &goat2_contracts::screen_relay::ScreenTabRequest,
    ) -> bool {
        use super::engines::chrome::parse_external_tab_id as number;
        use goat2_contracts::screen_relay::ScreenTabRequest::ClaimExternalTab;
        let ClaimExternalTab {
            engine,
            tab_id,
            profile,
            ..
        } = request
        else {
            return false;
        };
        let wanted = profile.as_ref().map(|p| p.as_str());
        self.entries().iter().any(|e| {
            let Some((_, bound, _, held)) = &e.lease.route else {
                return false;
            };
            let tab = &e.lease.tab.tab_id;
            engine == bound
                && (tab == tab_id
                    || (*engine == BrowserEngine::Chrome
                        && number(tab_id.as_str()).is_some()
                        && number(tab.as_str()) == number(tab_id.as_str())
                        && held.as_deref() == wanted))
        })
    }

    pub(crate) fn blocks(&self, tab: &ScreenTabRef) -> bool {
        super::tabs::ACTING
            .try_with(|acting| *acting)
            .unwrap_or(false)
            && self
                .entries()
                .iter()
                .any(|e| e.lease.tab.thread_id == tab.thread_id && e.lease.tab.tab_id == tab.tab_id)
    }

    pub(crate) fn closed(&self, tab: &ScreenTabRef) {
        self.entries().retain(|e| e.lease.tab != *tab);
    }

    pub fn resolved(&self, thread: &ThreadId, id: &RequestId) {
        let mut entries = self.entries();
        if let Some(i) = entries
            .iter()
            .position(|e| &e.lease.thread == thread && &e.lease.id == id)
            && let Some(tx) = entries.swap_remove(i).opened
        {
            let _ = tx.send(());
        }
    }

    pub fn pending(&self, thread: &ThreadId) -> Vec<Card> {
        let mut entries = self.entries();
        let mut cards = Vec::new();
        entries.retain_mut(|e| {
            let lease = &e.lease;
            if &lease.thread == thread && std::mem::take(&mut e.refused) {
                let Ok(request) = lease.request() else {
                    return false;
                };
                let watch = e.opened.is_none().then(|| {
                    let (tx, rx) = oneshot::channel();
                    e.opened = Some(tx);
                    rx
                });
                cards.push(Card {
                    request,
                    lease: lease.clone(),
                    watch,
                });
            }
            true
        });
        cards
    }
}

pub struct Card {
    pub request: RequestOpened,
    lease: Lease,
    pub watch: Option<oneshot::Receiver<()>>,
}

impl Card {
    /// A replacement, a close in a cell or a close in the person's browser ends the same card.
    pub async fn ended(self, router: &RoutingTabPort, relay: &TabRelay) -> bool {
        let Some(mut end) = self.watch else {
            return false;
        };
        let lease = self.lease;
        let tab = &lease.tab;
        if let Some((_, BrowserEngine::Chrome, _, Some(profile))) = &lease.route
            && let Some(broker) = router.chrome_bridge_broker()
            && let Some(id) = super::engines::chrome::parse_external_tab_id(tab.tab_id.as_str())
        {
            use crate::chrome_bridge::broker::ChromeBridgeEvent::TabRemoved;
            use crate::chrome_bridge::event_bus::BridgeDelivery;
            let removed = |event: &_| matches!(event, TabRemoved { profile_key, tab_id } if profile_key == profile && *tab_id == id);
            let mut events = broker.subscribe_reconciled(profile);
            loop {
                tokio::select! {
                    result = &mut end => return result.is_err(),
                    event = events.next() => match event {
                        Some(BridgeDelivery::Event(e)) if !removed(&e) => continue,
                        Some(BridgeDelivery::Gap { replay, .. }) if !replay.iter().any(removed) => continue,
                        _ => return true,
                    }
                }
            }
        }
        let mut changes = relay.subscribe_owners();
        loop {
            tokio::select! {
                result = &mut end => return result.is_err(),
                changed = changes.recv() => match changed {
                    Ok(o) if o.tab_ref != *tab || !o.closed => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let list = relay.watch_list(&lease.thread);
                        if list.complete && !list.owners.iter().any(|o| o.tab_ref == *tab) { return true; }
                    }
                    _ => return true,
                }
            }
        }
    }
}

impl Lease {
    fn request(&self) -> Result<RequestOpened, &'static str> {
        let tab_id = HandoffTargetId::parse(self.tab.tab_id.as_str())?;
        Ok(RequestOpened {
            request_id: self.id.clone(),
            kind: RequestKind::Handoff,
            summary: TITLE.into(),
            origin: Some(RequestOrigin::Agent),
            expires_at: Some(self.expires.to_rfc3339()),
            handoff: Some(RequestHandoff {
                target: HandoffTarget::Known(HandoffTargetKnown::Browser { tab_id }),
                title: HandoffTitle::parse(TITLE)?,
                location: HandoffLocation::parse("The agent's browser tab")?,
                need: Some(HandoffNeed::Captcha),
            }),
            response_mode: None,
            restart_questions: None,
            resumed_after_restart: None,
            opened_at: None,
            computer_use_app: None,
            run_id: None,
            item_id: None,
            context: None,
            options: None,
            recommended: None,
            item: None,
            secret: None,
            code_cell_approval: None,
        })
    }

    fn current(
        &self,
        router: &RoutingTabPort,
        relay: &TabRelay,
        frames: &BrowserLiveFramesHub,
    ) -> Result<(), &'static str> {
        let Some(route) = &self.route else {
            return Err("The browser route is unknown.");
        };
        if router.handoff_route(&self.thread, &self.tab).as_ref() != Some(route) {
            return Err("The browser route changed.");
        }
        if frames.is_human_takeover(&self.thread, self.tab.tab_id.as_str()) {
            return Err(CONTROL);
        }
        if route.1 == BrowserEngine::Builtin {
            let (owners, _) = relay.watch_owners(&self.thread);
            let owner = owners
                .iter()
                .find(|o| o.tab_ref == self.tab && !o.closed)
                .ok_or("The original tab is no longer open.")?;
            if route.2 == Some(EngineBackend::Desktop) && owner.owner != BrowserTabOwner::Agent {
                return Err(CONTROL);
            }
        }
        Ok(())
    }
}

pub struct Check<'a> {
    entries: &'a Handoffs,
    lease: Lease,
    proof: String,
}

impl Drop for Check<'_> {
    fn drop(&mut self) {
        if let Some(e) = self
            .entries
            .entries()
            .iter_mut()
            .find(|e| e.check.as_ref() == Some(&self.proof))
        {
            e.check = None;
            e.verified = false;
        }
    }
}

impl Check<'_> {
    pub fn proof(&self) -> String {
        self.proof.clone()
    }
}

impl RoutingTabPort {
    pub async fn verify_accept<'a>(
        &'a self,
        thread: &ThreadId,
        request: &RequestOpened,
        person: bool,
        relay: &TabRelay,
        frames: &BrowserLiveFramesHub,
    ) -> Result<Check<'a>, &'static str> {
        if !person {
            return Err("Only the local app or a paired phone can accept a CAPTCHA handoff.");
        }
        let check = {
            let mut entries = self.handoffs.entries();
            let e = entries
                .iter_mut()
                .find(|e| {
                    &e.lease.thread == thread
                        && e.lease.id == request.request_id
                        && e.lease.expires > chrono::Utc::now()
                        && e.opened.is_some()
                })
                .ok_or(GONE)?;
            if e.check.is_some() {
                return Err("This handoff is already being checked.");
            }
            let proof = new_id("done");
            e.check = Some(proof.clone());
            Check {
                entries: &self.handoffs,
                proof,
                lease: e.lease.clone(),
            }
        };
        let lease = &check.lease;
        lease.current(self, relay, frames)?;
        let until = Instant::now() + Duration::from_secs(5);
        let read = self.read_handoff(thread, &lease.tab, lease.route.as_ref(), until);
        match tokio::time::timeout_at(until, read).await {
            Ok(TabSend::Answered(ScreenTabOutcome::Ok {
                tab_ref,
                value: Some(value),
                ..
            })) => {
                let page = value.as_value();
                // Observe returns the tab inside the page. Reject any contradictory outer ref too.
                if tab_ref.is_some_and(|t| t != lease.tab)
                    || page["ref"] != serde_json::json!(lease.tab)
                {
                    return Err("The browser did not confirm the original tab.");
                }
                if page["challenge"] != false || !super::tabs::clear_address(page) {
                    return Err("The browser could not confirm that the CAPTCHA is gone.");
                }
            }
            Ok(TabSend::Answered(ScreenTabOutcome::Refused {
                reason: ScreenTabRefusalReason::UserInControl,
                ..
            })) => return Err(CONTROL),
            Ok(TabSend::Answered(ScreenTabOutcome::Refused {
                reason: ScreenTabRefusalReason::TabClosed,
                ..
            })) => {
                self.handoffs.entries().retain(|e| e.lease.id != lease.id);
                return Err("The tab closed.");
            }
            _ => return Err("The browser did not answer the page read."),
        }
        let mut entries = self.handoffs.entries();
        let e = entries
            .iter_mut()
            .find(|e| e.lease.id == lease.id && e.lease.generation == lease.generation)
            .ok_or(GONE)?;
        e.lease.current(self, relay, frames)?;
        e.verified = true;
        Ok(check)
    }

    pub fn checked(
        &self,
        thread: &ThreadId,
        request: &RequestOpened,
        proof: Option<&str>,
        relay: &TabRelay,
        frames: &BrowserLiveFramesHub,
    ) -> Result<(), &'static str> {
        let proof = proof.ok_or("Choose Done in the local app or on a paired phone.")?;
        let mut entries = self.handoffs.entries();
        let e = entries
            .iter_mut()
            .find(|e| {
                e.verified
                    && e.check.as_deref() == Some(proof)
                    && e.lease.thread == *thread
                    && e.lease.id == request.request_id
                    && e.lease.expires > chrono::Utc::now()
            })
            .ok_or(GONE)?;
        e.lease.current(self, relay, frames)?;
        e.verified = false;
        Ok(())
    }
}
