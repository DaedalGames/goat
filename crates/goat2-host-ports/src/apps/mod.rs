//! The hub of GOAT apps: what a person does with them in a GOAT window ([AppsHub::rpc]) and what agents
//! may call of them ([AppsHub::dispatch]). The registry and the files are in goat2-host-store, the frames
//! in goat2-host-assets, and goat2-host gives the hub its HTTP routes and runs the programs of level 2 apps.

mod requests;
pub mod sidecar;
pub mod source;
#[cfg(test)]
mod tests;
mod tools;

pub use tools::caller_of;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use goat2_contracts::goat_app::{GoatAppManifest, GoatAppSource};
use goat2_host_assets::app_bundle;
use goat2_host_assets::artifact_render::{ArtifactRenderService, ToolAnswer};
use goat2_host_kit::primitives::now_ms;
use goat2_host_store::apps::{AppFile, AppRecord, AppStore, AppStoreError, Remix};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api::{ErrorCode, SurfaceError};
use requests::*;
use sidecar::SidecarRunner;
use source::AppSource;

pub struct AppsHub {
    store: Arc<AppStore>,
    /// None while the artifact store is off: then no app opens a window.
    render: Option<Arc<ArtifactRenderService>>,
    sidecars: Arc<dyn SidecarRunner>,
    source: Arc<dyn AppSource>,
    /// Held by a person's change of an app, and shared by calls while they start its program, so a
    /// program never starts from what was just forbidden or removed.
    changes: tokio::sync::RwLock<()>,
}

/// The hub of each data folder this process serves. The MCP host finds its own here, because the crates
/// between them do not know apps.
static HUBS: LazyLock<Mutex<HashMap<PathBuf, Weak<AppsHub>>>> = LazyLock::new(Mutex::default);

fn hubs() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Weak<AppsHub>>> {
    HUBS.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn refusal(code: ErrorCode, reason: &str, message: &str) -> SurfaceError {
    SurfaceError::new(code, reason, message, false)
}

fn invalid(message: impl std::fmt::Display) -> SurfaceError {
    refusal(
        ErrorCode::InvalidRequest,
        "invalid_request",
        &message.to_string(),
    )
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

/// The code of one commit, checked and ready to install.
struct Fetched {
    source: GoatAppSource,
    manifest: GoatAppManifest,
    manifest_text: String,
    files: Vec<AppFile>,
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
        let hub = Self {
            store,
            render,
            sidecars,
            source,
            changes: tokio::sync::RwLock::new(()),
        };
        for app in hub.store.list().unwrap_or_default() {
            register_tools(&app);
        }
        Arc::new(hub)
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

    /// Ends every program, before the host itself ends.
    pub async fn stop(&self) {
        self.sidecars.stop_all().await;
    }

    fn is_open(&self, app_id: &str) -> bool {
        (self.render.as_ref()).is_some_and(|render| render.app_is_open(app_id))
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
            "preview_github" => {
                let fetched = self.fetch(read::<GitHubRef>(body)?.source()?).await?;
                let bytes: usize = fetched.files.iter().map(|file| file.bytes.len()).sum();
                Ok(json!({ "preview": {
                    "source": fetched.source.info(),
                    "manifest": fetched.manifest,
                    "bundleBytes": bytes,
                    "files": fetched.files.iter().map(|file| &file.path).collect::<Vec<_>>(),
                } }))
            }
            "install_github" => {
                let fetched = self.fetch(read::<GitHubRef>(body)?.source()?).await?;
                let install = move |hub: &Self| {
                    let Fetched {
                        source,
                        manifest_text,
                        files,
                        ..
                    } = &fetched;
                    (hub.store.install(manifest_text, source, files)).map_err(store_refusal)
                };
                let app = self.blocking(install).await?;
                register_tools(&app);
                Ok(app_answer(&app))
            }
            "update_sha" => self.update(read(body)?).await,
            "set_permissions" => self.set_permissions(read(body)?).await,
            "remix_local" => self.remix(read(body)?).await,
            "uninstall" => {
                let AppRef { app_id } = read(body)?;
                let id = app_id.clone();
                self.change(&app_id, move |hub| hub.store.uninstall(&id))
                    .await?;
                Ok(json!({ "appId": app_id }))
            }
            "publish_prepare" => self.publish_prepare(read(body)?).await,
            "open" => {
                let Open { app_id, shell } = read(body)?;
                let render = self.render.clone().ok_or_else(|| {
                    let message =
                        "Artifacts are turned off on this machine, and apps open the same way.";
                    refusal(ErrorCode::Unavailable, "artifacts_disabled", message)
                })?;
                let open = move |_: &Self| {
                    render.open_app(&app_id, &shell).map_err(|e| {
                        let refused = crate::artifact_host::render_error(e);
                        refusal(refused.code, &refused.reason, &refused.message)
                    })
                };
                Ok(json!(self.blocking(open).await?))
            }
            "close" => {
                let Close { bridge_handle } = read(body)?;
                if let Some(render) = &self.render {
                    render.close_app_frame(&bridge_handle);
                }
                Ok(json!({ "ok": true }))
            }
            "tool_result" => {
                let result: ToolResult = read(body)?;
                let call_id = result.call_id.clone();
                let answer = if result.ok {
                    ToolAnswer::Done(result.value)
                } else {
                    ToolAnswer::Failed {
                        code: result.code.unwrap_or_else(|| "tool_failed".into()),
                        message: result.message.unwrap_or_default(),
                    }
                };
                let delivered =
                    (self.render.as_ref()).is_some_and(|r| r.answer_app_tool(&call_id, answer));
                Ok(json!({ "callId": call_id, "delivered": delivered }))
            }
            _ => Err(refusal(
                ErrorCode::NotFound,
                "unknown_op",
                "GOAT apps have no such request.",
            )),
        }
    }

    /// The code at `source`, refused here when it could not run once it is installed.
    async fn fetch(self: &Arc<Self>, source: GoatAppSource) -> Result<Fetched, SurfaceError> {
        let archive = self.source.archive(&source).await?;
        self.blocking(move |_| {
            let app = app_bundle::unpack(&archive, &source.commit_sha).map_err(invalid)?;
            if !app.manifest.runs_on(&goat2_host_kit::build_info::version()) {
                let needed = app.manifest.min_goat_version.as_deref().unwrap_or_default();
                return Err(refusal(
                    ErrorCode::FailedPrecondition,
                    "goat_too_old",
                    &format!("This app needs GOAT {needed} or newer."),
                ));
            }
            if let Some(entry) = &app.manifest.runtime.entry {
                let files = app.files.iter();
                let bundle = files.map(|f| (f.path.clone(), f.bytes.clone())).collect();
                app_bundle::check_page(entry, &bundle).map_err(invalid)?;
            }
            Ok(Fetched {
                source,
                manifest: app.manifest,
                manifest_text: app.manifest_text,
                files: app.files,
            })
        })
        .await
    }

    /// A change of an installed app: its windows and its program are of the app as it was, so they end.
    async fn change(
        self: &Arc<Self>,
        app_id: &str,
        change: impl FnOnce(&Self) -> Result<AppRecord, AppStoreError> + Send + 'static,
    ) -> Result<AppRecord, SurfaceError> {
        // A program that hangs in its start would hold the lock.
        self.sidecars.stop(app_id).await;
        let _alone = self.changes.write().await;
        // Before the change too: a window that still writes would bring a removed app's storage back.
        self.end(app_id).await;
        let app = self
            .blocking(move |hub| change(hub).map_err(store_refusal))
            .await;
        self.end(app_id).await;
        let app = app?;
        register_tools(&app);
        Ok(app)
    }

    async fn end(&self, app_id: &str) {
        if let Some(render) = &self.render {
            render.end_app(app_id);
        }
        self.sidecars.stop(app_id).await;
    }

    async fn update(self: &Arc<Self>, request: UpdateSha) -> Result<Value, SurfaceError> {
        let UpdateSha { app_id, commit_sha } = request;
        let id = app_id.clone();
        let get = move |hub: &Self| hub.store.get(&id).map_err(store_refusal);
        let source = GoatAppSource {
            commit_sha,
            ..self.blocking(get).await?.source
        };
        source.validate().map_err(invalid)?;
        let fetched = self.fetch(source).await?;
        if fetched.manifest.id != app_id {
            return Err(invalid("the new version has another app id"));
        }
        let update = move |hub: &Self| {
            (hub.store).update(&fetched.manifest_text, &fetched.source, &fetched.files)
        };
        Ok(app_answer(&self.change(&app_id, update).await?))
    }

    async fn set_permissions(
        self: &Arc<Self>,
        request: SetPermissions,
    ) -> Result<Value, SurfaceError> {
        let app_id = request.app_id.clone();
        let forbids = request.sidecar_consent == Some(false);
        let change = move |hub: &Self| -> Result<_, AppStoreError> {
            let SetPermissions {
                app_id,
                permissions,
                sidecar_consent,
                bundle_id,
            } = request;
            let grants = |app: &AppRecord| {
                // The person agreed to the program they were shown, which may be another by now.
                if sidecar_consent == Some(true) && bundle_id.as_ref() != Some(&app.bundle_id) {
                    return Err(AppStoreError::Invalid(
                        "sidecarConsent needs the bundleId of the version that is installed".into(),
                    ));
                }
                permissions.apply(app)
            };
            let before = hub.store.get(&app_id)?;
            let after = (hub.store).set_permissions(&app_id, grants, sidecar_consent)?;
            Ok((before, after))
        };
        if forbids {
            self.sidecars.stop(&app_id).await;
        }
        let _alone = self.changes.write().await;
        let changed = self.blocking(move |hub| change(hub).map_err(store_refusal));
        let (before, after) = changed.await?;
        // Who may call the tools changes nothing for a window or a program that runs.
        let of_window = |app: &AppRecord| (app.permissions.storage, app.permissions.composer_chip);
        if of_window(&before) != of_window(&after)
            && let Some(render) = &self.render
        {
            render.end_app(&app_id);
        }
        if !after.sidecar_consented() {
            self.sidecars.stop(&app_id).await;
        }
        Ok(app_answer(&after))
    }

    async fn remix(self: &Arc<Self>, request: RemixLocal) -> Result<Value, SurfaceError> {
        let app_id = request.app_id.clone();
        let remix = request.remix()?;
        let change = move |hub: &Self| {
            let app = hub.store.get(&app_id)?;
            if let (Some(remix), Some(entry)) = (&remix, &app.manifest.runtime.entry) {
                hub.check_remix(&app, remix, entry)?;
            }
            hub.store.remix(&app_id, remix.as_ref())
        };
        let app = self.change(&request.app_id, change).await?;
        let info = app.info();
        let remix = info.remix.as_ref();
        Ok(json!({
            "app": info,
            "remix": {
                "appId": app.app_id(),
                "modifiedFiles": app.modified,
                "diffSummary": remix.map_or("", |remix| &remix.diff_summary),
                "updatedAtMs": app.updated_at_ms,
            },
        }))
    }

    /// Whether the page still runs with `remix` over it.
    fn check_remix(
        &self,
        app: &AppRecord,
        remix: &Remix,
        entry: &str,
    ) -> Result<(), AppStoreError> {
        let mut bundle = app_bundle::document::Bundle::new();
        for (path, file) in &app.files {
            bundle.insert(path.clone(), self.store.read_file(file)?);
        }
        for (path, bytes) in remix {
            match bytes {
                Some(bytes) => bundle.insert(path.clone(), bytes.clone()),
                None => bundle.remove(path),
            };
        }
        app_bundle::check_page(entry, &bundle).map_err(|e| AppStoreError::Invalid(e.0))
    }

    async fn publish_prepare(
        self: &Arc<Self>,
        request: PublishPrepare,
    ) -> Result<Value, SurfaceError> {
        self.blocking(move |hub| {
            let app = hub.store.get(&request.app_id).map_err(store_refusal)?;
            let kept = hub.store.kv().keys(&app.storage_id());
            let kept = kept.map_err(|_| store_refusal(AppStoreError::Database))?;
            let mut files = vec!["goat-app.json"];
            files.extend(app.files.keys().map(String::as_str));
            Ok(json!({ "publish": {
                "appId": app.app_id(),
                "visibility": request.visibility,
                "repoName": request.repo_name.as_deref().unwrap_or(app.app_id()),
                "files": files,
                "excludedUserDataKeys": kept.len(),
                "commitMessage": format!("Publish {}", app.manifest.name),
                "archiveUrl": format!("/api/apps/export/{}", app.app_id()),
                "preparedAtMs": now_ms(),
            } }))
        })
        .await
    }

    /// The app as a zip of its repository: the manifest and the code that runs here. What the person
    /// keeps in the app is in another store, which this never opens.
    pub async fn export(self: &Arc<Self>, app_id: String) -> Result<Vec<u8>, SurfaceError> {
        self.blocking(move |hub| {
            let app = hub.store.get(&app_id).map_err(store_refusal)?;
            let files = (app.files.iter())
                .map(|(path, file)| {
                    let bytes = hub.store.read_file(file)?;
                    let path = path.clone();
                    Ok(AppFile { path, bytes })
                })
                .collect::<Result<Vec<_>, AppStoreError>>()
                .map_err(store_refusal)?;
            app_bundle::pack(&app.manifest_text, &files).map_err(|e| store_refusal(e.into()))
        })
        .await
    }

    /// One file of the bundle that runs.
    pub async fn file(
        self: &Arc<Self>,
        app_id: String,
        path: String,
    ) -> Result<Vec<u8>, SurfaceError> {
        self.blocking(move |hub| {
            let app = hub.store.get(&app_id).map_err(store_refusal)?;
            let file = app.files.get(&path).ok_or(AppStoreError::NotFound);
            (file.and_then(|file| hub.store.read_file(file))).map_err(store_refusal)
        })
        .await
    }
}

fn read<T: DeserializeOwned>(body: Value) -> Result<T, SurfaceError> {
    serde_json::from_value(body).map_err(invalid)
}

fn app_answer(app: &AppRecord) -> Value {
    json!({ "app": app.info() })
}

fn register_tools(app: &AppRecord) {
    let slug = &app.manifest.slug;
    let tools = app.manifest.tools().iter();
    let paths: Vec<_> = tools.map(|t| format!("app.{slug}.{}", t.name)).collect();
    goat2_host_mcp_catalog::register_app_tools(paths.iter().map(String::as_str));
}
