//! What a person changes: install, update, permissions, own changes, removal and publishing.

use std::sync::Arc;

use goat2_contracts::goat_app::{GoatAppManifest, GoatAppSource};
use goat2_host_assets::app_bundle::{self, document::Bundle};
use goat2_host_kit::primitives::now_ms;
use goat2_host_store::apps::{AppFile, AppRecord, AppStoreError, storage_id};
use serde_json::{Value, json};

use super::requests::*;
use super::{AppsHub, app_answer, invalid, refusal, store_refusal};
use crate::api::{ErrorCode, SurfaceError};

/// The code of one commit, checked and ready to install.
struct Fetched {
    source: GoatAppSource,
    manifest: GoatAppManifest,
    manifest_text: String,
    files: Vec<AppFile>,
    /// Files of the app's folder that GOAT does not take.
    skipped: Vec<String>,
}

impl AppsHub {
    /// The code at `source`, refused here when it could not run once it is installed.
    async fn fetch(self: &Arc<Self>, source: GoatAppSource) -> Result<Fetched, Box<SurfaceError>> {
        let archive = self.source.archive(&source).await?;
        self.blocking(move |_| {
            let app = app_bundle::unpack(&archive, &source.commit_sha).map_err(invalid)?;
            if !app.manifest.runs_on(&goat2_host_kit::build_info::version()) {
                let needed = app.manifest.min_goat_version.as_deref().unwrap_or_default();
                let message = format!("This app needs GOAT {needed} or newer.");
                return Err(refusal(
                    ErrorCode::FailedPrecondition,
                    "goat_too_old",
                    &message,
                ));
            }
            check_page(&app.manifest, &bundle(&app.files)).map_err(store_refusal)?;
            Ok(Fetched {
                source,
                manifest: app.manifest,
                manifest_text: app.manifest_text,
                files: app.files,
                skipped: app.skipped,
            })
        })
        .await
    }

    pub(super) async fn preview(
        self: &Arc<Self>,
        request: GitHubRef,
    ) -> Result<Value, Box<SurfaceError>> {
        let app = self.fetch(request.source()?).await?;
        let bytes: usize = app.files.iter().map(|file| file.bytes.len()).sum();
        Ok(json!({ "preview": {
            "source": app.source.info(),
            "manifest": app.manifest,
            "bundleBytes": bytes,
            "files": app.files.iter().map(|file| &file.path).collect::<Vec<_>>(),
            "skippedFiles": app.skipped,
        } }))
    }

    pub(super) async fn install(
        self: &Arc<Self>,
        request: GitHubRef,
    ) -> Result<Value, Box<SurfaceError>> {
        let app = self.fetch(request.source()?).await?;
        let install = move |hub: &Self| {
            let installed = (hub.store).install(&app.manifest_text, &app.source, &app.files);
            installed.map_err(store_refusal)
        };
        Ok(app_answer(&self.blocking(install).await?))
    }

    /// One change of an installed app. The windows and the program of the app as it was end with it, and
    /// none opens before it is done. A refused change ends nothing.
    async fn change(
        self: &Arc<Self>,
        app_id: &str,
        change: impl FnOnce(&Self) -> Result<AppRecord, AppStoreError> + Send + 'static,
    ) -> Result<AppRecord, Box<SurfaceError>> {
        let lock = self.lock(app_id);
        let _alone = lock.write().await;
        let app = self
            .blocking(move |hub| change(hub).map_err(store_refusal))
            .await?;
        self.end(app_id).await;
        Ok(app)
    }

    async fn end(&self, app_id: &str) {
        if let Some(render) = &self.render {
            render.end_app(app_id);
        }
        self.sidecars.stop(app_id).await;
    }

    pub(super) async fn update(
        self: &Arc<Self>,
        request: UpdateSha,
    ) -> Result<Value, Box<SurfaceError>> {
        let UpdateSha { app_id, commit_sha } = request;
        let id = app_id.clone();
        let get = move |hub: &Self| hub.store.get(&id).map_err(store_refusal);
        let source = GoatAppSource {
            commit_sha,
            ..self.blocking(get).await?.source
        };
        source.validate().map_err(invalid)?;
        let new = self.fetch(source).await?;
        if new.manifest.id != app_id {
            return Err(invalid("the new version has another app id"));
        }
        let update = move |hub: &Self| {
            let old = hub.store.get(&new.manifest.id)?;
            let mut files = bundle(&new.files);
            for path in &old.modified {
                match old.files.get(path) {
                    Some(own) => files.insert(path.clone(), hub.store.read_file(own)?),
                    None => files.remove(path),
                };
            }
            check_page(&new.manifest, &files)?;
            hub.store
                .update(&new.manifest_text, &new.source, &new.files)
        };
        Ok(app_answer(&self.change(&app_id, update).await?))
    }

    pub(super) async fn set_permissions(
        self: &Arc<Self>,
        request: SetPermissions,
    ) -> Result<Value, Box<SurfaceError>> {
        let app_id = request.app_id.clone();
        let change = move |hub: &Self| {
            let SetPermissions {
                app_id,
                permissions,
                sidecar_consent,
                bundle_id,
            } = request;
            let before = hub.store.get(&app_id)?;
            // The person agreed to the program they were shown, which may be another by now.
            if sidecar_consent == Some(true) && bundle_id.as_ref() != Some(&before.bundle_id) {
                return Err(AppStoreError::Invalid(
                    "sidecarConsent needs the bundleId of the version that is installed".into(),
                ));
            }
            let grants = permissions.apply(&before)?;
            let after = (hub.store).set_permissions(&app_id, &grants, sidecar_consent)?;
            Ok((before, after))
        };
        let lock = self.lock(&app_id);
        let _alone = lock.write().await;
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

    pub(super) async fn remix(
        self: &Arc<Self>,
        request: RemixLocal,
    ) -> Result<Value, Box<SurfaceError>> {
        let app_id = request.app_id.clone();
        let remix = request.remix()?;
        let change = move |hub: &Self| {
            let app = hub.store.get(&app_id)?;
            if let Some(remix) = &remix {
                let mut files = Bundle::new();
                for (path, file) in &app.files {
                    files.insert(path.clone(), hub.store.read_file(file)?);
                }
                for (path, bytes) in remix {
                    match bytes {
                        Some(bytes) => files.insert(path.clone(), bytes.clone()),
                        None => files.remove(path),
                    };
                }
                check_page(&app.manifest, &files)?;
            }
            hub.store.remix(&app_id, remix.as_ref())
        };
        let app = self.change(&request.app_id, change).await?;
        let info = app.info();
        let diff = info.remix.as_ref().map(|remix| remix.diff_summary.clone());
        Ok(json!({
            "app": info,
            "remix": {
                "appId": app.app_id(),
                "modifiedFiles": app.modified,
                "diffSummary": diff.unwrap_or_default(),
                "updatedAtMs": app.updated_at_ms,
            },
        }))
    }

    pub(super) async fn uninstall(
        self: &Arc<Self>,
        request: AppRef,
    ) -> Result<Value, Box<SurfaceError>> {
        let AppRef { app_id } = request;
        let lock = self.lock(&app_id);
        let _alone = lock.write().await;
        // First, because a window that still writes would bring the storage back.
        self.end(&app_id).await;
        let id = app_id.clone();
        self.blocking(move |hub| hub.store.uninstall(&id).map_err(store_refusal))
            .await?;
        Ok(json!({ "appId": app_id }))
    }

    pub(super) async fn publish_prepare(
        self: &Arc<Self>,
        request: PublishPrepare,
    ) -> Result<Value, Box<SurfaceError>> {
        self.blocking(move |hub| {
            let app = hub.store.get(&request.app_id).map_err(store_refusal)?;
            let kept = hub.store.kv().keys(&storage_id(app.app_id()));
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
    pub async fn export(self: &Arc<Self>, app_id: String) -> Result<Vec<u8>, Box<SurfaceError>> {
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
    ) -> Result<Vec<u8>, Box<SurfaceError>> {
        self.blocking(move |hub| {
            let app = hub.store.get(&app_id).map_err(store_refusal)?;
            let file = app.files.get(&path).ok_or(AppStoreError::NotFound);
            (file.and_then(|file| hub.store.read_file(file))).map_err(store_refusal)
        })
        .await
    }
}

fn bundle(files: &[AppFile]) -> Bundle {
    let files = files.iter();
    files
        .map(|file| (file.path.clone(), file.bytes.clone()))
        .collect()
}

/// Whether the page of an app, when it has one, runs with exactly these files.
fn check_page(manifest: &GoatAppManifest, files: &Bundle) -> Result<(), AppStoreError> {
    let Some(entry) = &manifest.runtime.entry else {
        return Ok(());
    };
    app_bundle::check_page(entry, files).map_err(|e| AppStoreError::Invalid(e.0))
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
