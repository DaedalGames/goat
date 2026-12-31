//! The hub of GOAT apps: what a person does with them in a GOAT window ([AppsHub::rpc]) and what agents
//! may call of them ([AppsHub::dispatch]). The registry and the files are in goat2-host-store, the frames
//! in goat2-host-assets, the HTTP routes in goat2-host-ws and the runner of programs in goat2-host-mcp.

mod configure;
mod manage;
mod requests;
pub mod sidecar;
pub mod source;
mod tools;

pub use tools::caller_of;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use goat2_contracts::goat_app::{GoatAppSlot, GoatAppWindowEvent};
use goat2_host_assets::artifact_render::{ArtifactRenderService, ToolAnswer};
use goat2_host_kit::primitives::now_ms;
use goat2_host_store::apps::{AppRecord, AppStore, AppStoreError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{RwLock, broadcast};

use crate::api::{ErrorCode, SurfaceError};
use requests::*;
use sidecar::SidecarRunner;
use source::{AppSource, GitHub};

pub struct AppsHub {
    store: Arc<AppStore>,
    /// None while the artifact store is off: then no app opens a window.
    render: Option<Arc<ArtifactRenderService>>,
    sidecars: Arc<dyn SidecarRunner>,
    source: Arc<dyn AppSource>,
    /// One lock per app. A person's change holds it alone. Opening a window or a program shares it from the
    /// look at the app to the moment a change would end what was opened.
    locks: Mutex<HashMap<String, Arc<RwLock<()>>>>,
    windows: broadcast::Sender<GoatAppWindowEvent>,
}

/// The hub of each data folder this process serves. The MCP host finds its own here, because the crates
/// between them do not know apps.
static HUBS: LazyLock<Mutex<HashMap<PathBuf, Weak<AppsHub>>>> = LazyLock::new(Mutex::default);

fn hubs() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Weak<AppsHub>>> {
    HUBS.lock().unwrap_or_else(|p| p.into_inner())
}

fn refusal(code: ErrorCode, reason: &str, message: &str) -> Box<SurfaceError> {
    Box::new(SurfaceError::new(code, reason, message, false))
}

fn invalid(message: impl std::fmt::Display) -> Box<SurfaceError> {
    let message = message.to_string();
    refusal(ErrorCode::InvalidRequest, "invalid_request", &message)
}

fn store_refusal(error: AppStoreError) -> Box<SurfaceError> {
    let (code, reason) = match &error {
        AppStoreError::NotFound => (ErrorCode::NotFound, "app_not_found"),
        AppStoreError::AlreadyInstalled { .. } => (ErrorCode::Conflict, "already_installed"),
        AppStoreError::Invalid(_) => (ErrorCode::InvalidRequest, "invalid_app"),
        AppStoreError::Corrupt | AppStoreError::Io(_) | AppStoreError::Database => {
            (ErrorCode::Internal, "app_store_failed")
        }
    };
    refusal(code, reason, &error.to_string())
}

fn read<T: DeserializeOwned>(body: Value) -> Result<T, Box<SurfaceError>> {
    serde_json::from_value(body).map_err(invalid)
}

impl AppsHub {
    pub fn new(
        store: Arc<AppStore>,
        render: Option<Arc<ArtifactRenderService>>,
        sidecars: Arc<dyn SidecarRunner>,
        source: Arc<dyn AppSource>,
    ) -> Arc<Self> {
        if let Some(render) = &render {
            render.set_apps(store.clone());
        }
        Arc::new(Self {
            store,
            render,
            sidecars,
            source,
            locks: Mutex::default(),
            windows: broadcast::Sender::new(64),
        })
    }

    /// The hub of a host on `data_dir`, with apps from GitHub. Without its store the host runs without apps.
    pub fn start(
        data_dir: &Path,
        render: Option<Arc<ArtifactRenderService>>,
        sidecars: Arc<dyn SidecarRunner>,
    ) -> Option<Arc<Self>> {
        let store = AppStore::open(data_dir, Arc::new(now_ms))
            .inspect_err(|error| tracing::warn!(%error, "GOAT apps are not available"))
            .ok()?;
        let hub = Self::new(Arc::new(store), render, sidecars, Arc::new(GitHub));
        hub.serve(data_dir);
        Some(hub)
    }

    /// Makes `self` the hub of `data_dir` for as long as somebody holds it.
    pub fn serve(self: &Arc<Self>, data_dir: &Path) {
        let mut hubs = hubs();
        hubs.retain(|_, hub| hub.strong_count() > 0);
        hubs.insert(data_dir.to_owned(), Arc::downgrade(self));
    }

    pub fn of(data_dir: &Path) -> Option<Arc<Self>> {
        hubs().get(data_dir).and_then(Weak::upgrade)
    }

    /// Ends every program of the hub of `data_dir`, before the host itself ends.
    pub async fn stop(data_dir: &Path) {
        if let Some(hub) = Self::of(data_dir) {
            hub.sidecars.stop_all().await;
        }
    }

    /// What the windows of this machine have to hear about apps from now on.
    pub fn window_events(&self) -> broadcast::Receiver<GoatAppWindowEvent> {
        self.windows.subscribe()
    }

    /// The answer to a change of `app`, of which every window hears.
    fn changed(&self, app: &AppRecord) -> Value {
        self.tell_changed(app.app_id());
        json!({ "app": app.info() })
    }

    fn tell_changed(&self, app_id: &str) {
        let app_id = Some(app_id.to_owned());
        // An error only says that no window is open.
        let _ = self.windows.send(GoatAppWindowEvent::Changed { app_id });
    }

    fn lock(&self, app_id: &str) -> Arc<RwLock<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|p| p.into_inner());
        locks.entry(app_id.to_owned()).or_default().clone()
    }

    /// Runs `work` where it may block: SQLite, files and archives.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T, Box<SurfaceError>> + Send + 'static,
    ) -> Result<T, Box<SurfaceError>> {
        let hub = self.clone();
        let done = tokio::task::spawn_blocking(move || work(&hub)).await;
        done.unwrap_or_else(|_| Err(store_refusal(AppStoreError::Database)))
    }

    /// One request of a GOAT window. The caller has checked that it comes from the person.
    pub async fn rpc(self: &Arc<Self>, op: &str, body: Value) -> Result<Value, Box<SurfaceError>> {
        match op {
            "list" => {
                let apps = |hub: &Self| hub.store.list().map_err(store_refusal);
                let apps = self.blocking(apps).await?;
                let apps: Vec<_> = apps.iter().map(AppRecord::info).collect();
                Ok(json!({ "apps": apps }))
            }
            "get" => {
                let AppRef { app_id } = read(body)?;
                let get = move |hub: &Self| hub.store.get(&app_id).map_err(store_refusal);
                Ok(json!({ "app": self.blocking(get).await?.info() }))
            }
            "preview_github" => self.preview_github(read(body)?).await,
            "install_github" => self.install_github(read(body)?).await,
            "preview_local" => self.preview_local(read(body)?).await,
            "install_local" => self.install_local(read(body)?).await,
            "update_sha" => self.update(read(body)?).await,
            "set_permissions" => self.set_permissions(read(body)?).await,
            "pin_rail" => self.pin(read(body)?).await,
            "set_bridge" => self.set_bridge(read(body)?).await,
            "bind_secret" => self.bind_secret(read(body)?).await,
            "bind_webhook" => self.bind_webhook(read(body)?).await,
            "remix_local" => self.remix(read(body)?).await,
            "uninstall" => self.uninstall(read(body)?).await,
            "publish_prepare" => self.publish_prepare(read(body)?).await,
            "open" => self.open(read(body)?).await,
            "close" => {
                let Close {
                    app_id,
                    frame_generation,
                } = read(body)?;
                if let Some(render) = &self.render {
                    render.close_app_frame(&app_id, frame_generation);
                }
                Ok(json!({ "ok": true }))
            }
            "call_tool" => self.call_for_person(read(body)?).await,
            "tool_result" => {
                let result: ToolResult = read(body)?;
                let answer = if result.ok {
                    ToolAnswer::Done(result.value)
                } else {
                    ToolAnswer::Failed {
                        code: result.code.unwrap_or_else(|| "tool_failed".into()),
                        message: result.message.unwrap_or_default(),
                    }
                };
                let call_id = result.call_id;
                let delivered =
                    (self.render.as_ref()).is_some_and(|r| r.answer_app_tool(&call_id, answer));
                Ok(json!({ "callId": call_id, "delivered": delivered }))
            }
            _ => {
                let message = "GOAT apps have no such request.";
                Err(refusal(ErrorCode::NotFound, "unknown_op", message))
            }
        }
    }

    async fn open(self: &Arc<Self>, request: Open) -> Result<Value, Box<SurfaceError>> {
        let Open {
            app_id,
            shell,
            slot,
        } = request;
        let sidebar = slot == Some(GoatAppSlot::Sidebar);
        let render = self.render.clone().ok_or_else(|| {
            let message = "Artifacts are turned off on this machine, and apps open the same way.";
            refusal(ErrorCode::Unavailable, "artifacts_disabled", message)
        })?;
        let lock = self.lock(&app_id);
        let _unchanged = lock.read().await;
        let open = move |_: &Self| {
            render.open_app(&app_id, &shell, sidebar).map_err(|e| {
                let refused = crate::artifact_host::render_error(e);
                refusal(refused.code, &refused.reason, &refused.message)
            })
        };
        let frame = self.blocking(open).await?;
        let mut answer = json!(frame);
        // A shell reads all rights of a frame in one place.
        answer["capabilities"]["composerChip"] = json!(frame.composer_chip);
        answer["capabilities"]["tools"] = json!(frame.tools);
        Ok(answer)
    }
}
