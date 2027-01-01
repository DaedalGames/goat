//! Who may work in the page of a GOAT App with the mouse and the keyboard. The rules are those of the app's tools
//! ([crate::goat_apps]), asked again for every step.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use goat2_contracts::ThreadId;
use goat2_host_core::core::{Host, Inner};
use goat2_host_core::screen::engines::app_pages::AppPageAuthorizer;

use crate::api::Caller;
use crate::goat_apps;

/// Off until all of it is proven on every system. The desktop that starts this host reads the same switch.
const SWITCH: &str = "GOAT2_APP_PAGE_VIEWS";

struct AppPages(Weak<Inner>);

pub(crate) fn install(host: &Host) {
    if std::env::var(SWITCH).as_deref() == Ok("1") {
        let inner = Arc::downgrade(&host.inner);
        let router = host.screen_state().engine_router();
        router.set_app_pages(|| Arc::new(AppPages(inner)));
    }
}

fn closed() -> String {
    "app_not_available".to_owned()
}

impl AppPages {
    fn host(&self) -> Result<Host, String> {
        let inner = self.0.upgrade().ok_or_else(closed)?;
        Ok(Host { inner })
    }
}

/// The run that works in a thread now. One that is being stopped starts nothing more.
fn caller(host: &Host, thread: &ThreadId) -> Option<Caller> {
    let runtime = host.runtime_of(thread)?;
    let run_id = runtime.active_run.clone()?;
    let card = host.store().card(thread)?;
    let goes_on = !runtime.stopping && runtime.fenced.is_none();
    (goes_on && card.active_run_id.as_ref() == Some(&run_id)).then(|| Caller {
        thread_id: thread.clone(),
        run_id,
        process_generation: runtime.process_generation,
        kind: card.kind,
    })
}

#[async_trait]
impl AppPageAuthorizer for AppPages {
    async fn open(&self, thread: &ThreadId, app_id: &str) -> Result<(), String> {
        // First, so that nobody who may not use an app makes a window open it.
        self.check(thread, app_id).await?;
        let apps = goat_apps::hub(&self.host()?).map_err(|e| e.reason.clone())?;
        let opened = apps.open_for_control(app_id, thread.as_str()).await;
        opened.map_err(|e| e.reason.clone())
    }

    async fn check(&self, thread: &ThreadId, app_id: &str) -> Result<(), String> {
        let host = self.host()?;
        let caller = caller(&host, thread).ok_or_else(closed)?;
        let apps = goat_apps::hub(&host).map_err(|e| e.reason.clone())?;
        let user = goat_apps::user_of_page(&host, &apps, &caller, app_id).await;
        apps.may_control(user, app_id)
            .await
            .map_err(|e| e.reason.clone())
    }
}
