//! The hub of GOAT apps: what a person does with them in a GOAT window ([AppsHub::rpc]) and what agents
//! may call of them ([AppsHub::dispatch]). The registry and the files are in goat2-host-store, the frames
//! in goat2-host-assets, the HTTP routes in goat2-host-ws and the runner of programs in goat2-host-mcp.

mod manage;
mod requests;
pub mod sidecar;
pub mod source;
mod tools;

pub use tools::caller_of;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use goat2_host_assets::artifact_render::{ArtifactRenderService, ToolAnswer};
use goat2_host_kit::primitives::now_ms;
use goat2_host_store::apps::{AppRecord, AppStore, AppStoreError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::RwLock;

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
}

/// The hub of each data folder this process serves. The MCP host finds its own here, because the crates
/// between them do not know apps.
static HUBS: LazyLock<Mutex<HashMap<PathBuf, Weak<AppsHub>>>> = LazyLock::new(Mutex::default);

fn hubs() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Weak<AppsHub>>> {
    HUBS.lock().unwrap_or_else(|p| p.into_inner())
}

fn refusal(code: ErrorCode, reason: &str, message: &str) -> SurfaceError {
    SurfaceError::new(code, reason, message, false)
}

fn invalid(message: impl std::fmt::Display) -> SurfaceError {
    let message = message.to_string();
    refusal(ErrorCode::InvalidRequest, "invalid_request", &message)
}

fn store_refusal(error: AppStoreError) -> SurfaceError {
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

fn read<T: DeserializeOwned>(body: Value) -> Result<T, SurfaceError> {
    serde_json::from_value(body).map_err(invalid)
}

fn app_answer(app: &AppRecord) -> Value {
    json!({ "app": app.info() })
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

    fn lock(&self, app_id: &str) -> Arc<RwLock<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|p| p.into_inner());
        locks.entry(app_id.to_owned()).or_default().clone()
    }

    /// Runs `work` where it may block: SQLite, files and archives.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> Result<T, SurfaceError> + Send + 'static,
    ) -> Result<T, SurfaceError> {
        let hub = self.clone();
        let done = tokio::task::spawn_blocking(move || work(&hub)).await;
        done.unwrap_or_else(|_| Err(store_refusal(AppStoreError::Database)))
    }

    /// One request of a GOAT window. The caller has checked that it comes from the person.
    pub async fn rpc(self: &Arc<Self>, op: &str, body: Value) -> Result<Value, SurfaceError> {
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
                Ok(app_answer(&self.blocking(get).await?))
            }
            "preview_github" => self.preview(read(body)?).await,
            "install_github" => self.install(read(body)?).await,
            "update_sha" => self.update(read(body)?).await,
            "set_permissions" => self.set_permissions(read(body)?).await,
            "remix_local" => self.remix(read(body)?).await,
            "uninstall" => self.uninstall(read(body)?).await,
            "publish_prepare" => self.publish_prepare(read(body)?).await,
            "open" => self.open(read(body)?).await,
            "close" => {
                let Close { bridge_handle } = read(body)?;
                if let Some(render) = &self.render {
                    render.close_app_frame(&bridge_handle);
                }
                Ok(json!({ "ok": true }))
            }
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

    async fn open(self: &Arc<Self>, request: Open) -> Result<Value, SurfaceError> {
        let Open { app_id, shell } = request;
        let render = self.render.clone().ok_or_else(|| {
            let message = "Artifacts are turned off on this machine, and apps open the same way.";
            refusal(ErrorCode::Unavailable, "artifacts_disabled", message)
        })?;
        let lock = self.lock(&app_id);
        let _unchanged = lock.read().await;
        let open = move |_: &Self| {
            render.open_app(&app_id, &shell).map_err(|e| {
                let refused = crate::artifact_host::render_error(e);
                refusal(refused.code, &refused.reason, &refused.message)
            })
        };
        Ok(json!(self.blocking(open).await?))
    }
}

#[cfg(test)]
#[path = "apps_tests.rs"]
mod tests;
