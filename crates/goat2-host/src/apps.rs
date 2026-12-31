//! GOAT apps on the running host: the hub (goat2-host-ports) with its store, the runner of level 2
//! programs and the HTTP routes.

mod http;
mod sidecar;

use std::path::Path;
use std::sync::Arc;

use goat2_host_kit::primitives::now_ms;
use goat2_host_ports::api::WsHost;
use goat2_host_ports::apps::AppsHub;
use goat2_host_ports::apps::source::{AppSource, GitHub};
use goat2_host_store::apps::AppStore;

pub use http::router;
pub use sidecar::StdioSidecars;

use crate::core::Host;

/// The hub of this host. Without its store the host runs on without apps.
pub fn start(host: &Host) -> Option<Arc<AppsHub>> {
    start_with(host, Arc::new(GitHub))
}

/// [start] with another place the code of apps comes from, for tests.
pub fn start_with(host: &Host, source: Arc<dyn AppSource>) -> Option<Arc<AppsHub>> {
    let data_dir: &Path = &host.options().data_dir;
    let store = AppStore::open(data_dir, Arc::new(now_ms))
        .inspect_err(|error| tracing::warn!(%error, "GOAT apps are not available"))
        .ok()?;
    let render = WsHost::artifact_render(host);
    let sidecars = Arc::new(StdioSidecars::default());
    let hub = AppsHub::new(Arc::new(store), render, sidecars, source);
    hub.serve(data_dir);
    Some(hub)
}
