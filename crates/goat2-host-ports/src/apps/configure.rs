//! What the owner decides about an installed app: who may use it, where it is at hand, where it connects and what it is
//! given for that.

use std::sync::Arc;

use goat2_contracts::goat_app::GoatAppBridge;
use goat2_host_store::apps::{AppRecord, AppStoreError};
use serde_json::Value;

use super::requests::*;
use super::{AppsHub, invalid, store_refusal};
use crate::api::SurfaceError;

impl AppsHub {
    /// One change of an app's grants or settings. A window and a program that were opened with other rights than the app
    /// has now lose their handles with it. A page that is on screen keeps the policy it came with until its window
    /// loads it again.
    async fn configure(
        self: &Arc<Self>,
        app_id: String,
        change: impl FnOnce(&mut AppRecord) -> Result<(), AppStoreError> + Send + 'static,
    ) -> Result<Value, Box<SurfaceError>> {
        let lock = self.lock(&app_id);
        let _alone = lock.write().await;
        let id = app_id.clone();
        let configured = self.blocking(move |hub| {
            let before = hub.store.get(&id).map_err(store_refusal)?;
            let after = hub.store.configure(&id, change).map_err(store_refusal)?;
            Ok((before, after))
        });
        let (before, after) = configured.await?;
        let of_window = |app: &AppRecord| {
            let granted = &app.permissions;
            let bridges = (granted.storage, granted.composer_chip, app.runner());
            (bridges, app.origins())
        };
        if of_window(&before) != of_window(&after)
            && let Some(render) = &self.render
        {
            render.end_app(&app_id);
        }
        if !after.sidecar_consented() {
            self.sidecars.stop(&app_id).await;
        }
        Ok(self.changed(&after))
    }

    pub(super) async fn set_permissions(
        self: &Arc<Self>,
        request: SetPermissions,
    ) -> Result<Value, Box<SurfaceError>> {
        let SetPermissions {
            app_id,
            permissions,
            sidecar_consent,
            bundle_id,
        } = request;
        let change = move |app: &mut AppRecord| {
            // The person agreed to the program they were shown, which may be another by now.
            if sidecar_consent == Some(true) && bundle_id.as_ref() != Some(&app.bundle_id) {
                return Err(AppStoreError::Invalid(
                    "sidecarConsent needs the bundleId of the version that is installed".into(),
                ));
            }
            permissions.apply(app)?;
            if let Some(allowed) = sidecar_consent {
                app.consent(allowed);
            }
            Ok(())
        };
        self.configure(app_id, change).await
    }

    pub(super) async fn pin(
        self: &Arc<Self>,
        request: PinRail,
    ) -> Result<Value, Box<SurfaceError>> {
        let PinRail {
            app_id,
            slot,
            pinned,
        } = request;
        self.configure(app_id, move |app| app.pin(slot, pinned))
            .await
    }

    pub(super) async fn set_bridge(
        self: &Arc<Self>,
        request: SetBridge,
    ) -> Result<Value, Box<SurfaceError>> {
        let SetBridge {
            app_id,
            remote_mcp,
            network,
        } = request;
        if remote_mcp.is_none() && network.is_none() {
            return Err(invalid(
                "name remoteMcp, network or both. An empty network.allowlist alone disconnects the app",
            ));
        }
        let bridge = GoatAppBridge {
            remote_mcp,
            network: network.unwrap_or_default(),
        };
        self.configure(app_id, |app| app.set_bridge(bridge)).await
    }

    pub(super) async fn bind_secret(
        self: &Arc<Self>,
        request: BindSecret,
    ) -> Result<Value, Box<SurfaceError>> {
        let BindSecret {
            app_id,
            slot,
            vault_key_ref,
        } = request;
        let change = move |app: &mut AppRecord| app.bind_secret(&slot, vault_key_ref);
        self.configure(app_id, change).await
    }

    pub(super) async fn bind_webhook(
        self: &Arc<Self>,
        request: BindWebhook,
    ) -> Result<Value, Box<SurfaceError>> {
        let BindWebhook {
            app_id,
            hook_id,
            target,
        } = request;
        let change = move |app: &mut AppRecord| app.bind_webhook(&hook_id, target);
        self.configure(app_id, change).await
    }
}
