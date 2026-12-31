//! Frames of installed apps. They use the claims, handles and routes of artifact frames, so one sandbox,
//! one storage bridge and one set of checks serve both.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use goat2_contracts::{
    ARTIFACT_RENDER_TTL_MS, ArtifactRender, ArtifactRenderShell, ArtifactVersionId,
};
use goat2_host_store::apps::{AppStore, AppStoreError, storage_id};
use serde::Serialize;
use serde_json::Value;

use super::{
    ArtifactRenderService, FrameBridges, Mint, OwnerSession, RelayError, RenderError, Source,
    ToolAnswer, shell_ancestor,
};
use crate::app_bundle::document::{AppPage, Bundle, app_page};

/// Frames opened over HTTP have no socket whose number they could use. Every open is a session of its
/// own, above every socket's number, so two windows of one app do not end each other.
static SESSIONS: AtomicU64 = AtomicU64::new(1 << 63);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRender {
    #[serde(flatten)]
    pub render: ArtifactRender,
    pub app_id: String,
    /// The frame may put a chip into the composer.
    pub composer_chip: bool,
    /// The frame answers the app's tool calls, so its shell has to wait on the event feed.
    pub tools: bool,
}

/// Lets a page compile the WebAssembly its bundle holds. Nothing else changes.
pub(super) fn allow_wasm(headers: &mut [(&'static str, String)]) {
    for (name, value) in headers {
        if *name == "content-security-policy" {
            *value = value.replacen("script-src ", "script-src 'wasm-unsafe-eval' ", 1);
        }
    }
}

/// The app's page inside a page of GOAT's. A sandboxed page may still send itself anywhere, with data in the
/// address, and only the `frame-src` of the page around it forbids that. A shell may have to allow other
/// sites there, so this page, whose policy has `frame-src 'none'`, stands between them. It hands the first
/// hello of the app's page on to `shell`, with its port.
pub(super) fn sealed(page: &str, shell: &str) -> String {
    let page = page.replace('&', "&amp;").replace('"', "&quot;");
    let shell = serde_json::json!(shell).to_string().replace('<', "\\u003c");
    format!(
        "<!doctype html><meta charset=\"utf-8\"><style>html,body,iframe{{margin:0;border:0;width:100%;height:100%;display:block}}body{{overflow:hidden}}</style>\
<script>(function(){{\"use strict\";var done=false;addEventListener(\"message\",function(ev){{var app=document.querySelector(\"iframe\");\
if(done||!app||ev.source!==app.contentWindow||!ev.data||ev.data.type!==\"goat.bridge.hello\")return;done=true;parent.postMessage(ev.data,{shell},ev.ports);}});}})();</script>\
<iframe sandbox=\"allow-scripts allow-forms\" srcdoc=\"{page}\"></iframe>"
    )
}

impl ArtifactRenderService {
    /// Turns the frames of installed apps on. The first call wins.
    pub fn set_apps(&self, apps: Arc<AppStore>) {
        let _ = self.apps.set(apps);
    }

    /// A frame of the app as it is installed now (blocking: reads the store).
    pub fn open_app(
        &self,
        app_id: &str,
        shell: &ArtifactRenderShell,
    ) -> Result<AppRender, RenderError> {
        let ancestor = shell_ancestor(shell, self.allow_dev_origins)?;
        let apps = self.apps.get().ok_or(RenderError::NotFound)?;
        let app = apps.get(app_id).map_err(|_| RenderError::NotFound)?;
        if app.manifest.runtime.entry.is_none() {
            return Err(RenderError::NotRenderable);
        }
        let granted = FrameBridges {
            storage: app.permissions.storage,
            ai: false,
            composer: app.permissions.composer_chip,
            tools: app.manifest.level == 1 && !app.manifest.tools().is_empty(),
        };
        let render = self.mint(Mint {
            owner: OwnerSession {
                conn_id: SESSIONS.fetch_add(1, Ordering::Relaxed),
                alive: Arc::new(AtomicBool::new(true)),
            },
            ancestor,
            asked: true,
            granted,
            version: 1,
            version_id: ArtifactVersionId::new(format!(
                "{}{}",
                ArtifactVersionId::PREFIX,
                &app.bundle_id[..32]
            )),
            content_sha256: app.bundle_id.clone(),
            artifact_id: storage_id(app_id),
            source: Source::App {
                app_id: app_id.to_owned(),
                bundle_id: app.bundle_id,
            },
        });
        self.forget_ended_apps();
        if let Some(handle) = &render.bridge_handle {
            self.relay.opened(handle, app_id);
        }
        Ok(AppRender {
            composer_chip: granted.composer && render.bridge_handle.is_some(),
            tools: granted.tools && render.bridge_handle.is_some(),
            render,
            app_id: app_id.to_owned(),
        })
    }

    pub(super) fn app_page(&self, app_id: &str, bundle_id: &str) -> Result<AppPage, RenderError> {
        let apps = self.apps.get().ok_or(RenderError::NotFound)?;
        let app = apps.get(app_id).map_err(|_| RenderError::NotFound)?;
        let Some(entry) =
            (app.manifest.runtime.entry.as_ref()).filter(|_| app.bundle_id == bundle_id)
        else {
            return Err(RenderError::NotFound);
        };
        let bundle = (app.files.iter())
            .map(|(path, file)| Ok((path.clone(), apps.read_file(file)?)))
            .collect::<Result<Bundle, AppStoreError>>()
            .map_err(|_| RenderError::NotRenderable)?;
        app_page(entry, &bundle).map_err(|_| RenderError::NotRenderable)
    }

    pub(super) fn runs_wasm(&self, token: &str) -> bool {
        let source = self
            .state()
            .claims
            .get(token)
            .map(|claim| claim.source.clone());
        let Some(Source::App { app_id, .. }) = source else {
            return false;
        };
        let app = self.apps.get().and_then(|apps| apps.get(&app_id).ok());
        app.is_some_and(|app| app.manifest.runtime.wasm)
    }

    /// An app frame lives as long as its shell waits on the feed, not one fixed hour.
    pub(super) fn renew(&self, token: &str) {
        let expires_at_ms = self.now().saturating_add(ARTIFACT_RENDER_TTL_MS);
        if let Some(handle) = self.state().handles.get_mut(token)
            && handle.app_id.is_some()
        {
            handle.expires_at_ms = expires_at_ms;
        }
    }

    /// The person closed one frame.
    pub fn close_app_frame(&self, handle: &str) {
        self.state().handles.remove(handle);
        self.forget_ended_apps();
    }

    /// Ends every frame of an app that was changed, restricted or removed.
    pub fn end_app(&self, app_id: &str) {
        let of_app = |claimed: Option<&str>| claimed == Some(app_id);
        let mut state = self.state();
        state.handles.retain(|_, h| !of_app(h.app_id.as_deref()));
        state.claims.retain(|_, claim| match &claim.source {
            Source::App { app_id, .. } => !of_app(Some(app_id)),
            _ => true,
        });
        drop(state);
        self.forget_ended_apps();
    }

    fn forget_ended_apps(&self) {
        let mut state = self.state();
        let sessions: std::collections::HashSet<u64> =
            state.handles.values().map(|h| h.owner.conn_id).collect();
        (state.generations)
            .retain(|(session, _), _| *session < 1 << 63 || sessions.contains(session));
        // Still under the lock, so that a frame opened right now is not taken for an ended one.
        self.relay
            .retain(|handle| state.handles.contains_key(handle));
    }

    pub fn app_is_open(&self, app_id: &str) -> bool {
        self.relay.is_open(app_id)
    }

    /// Asks an open frame of `app_id` to run `tool`.
    pub async fn call_app_tool(
        &self,
        app_id: &str,
        tool: &str,
        args: Value,
        patience: Duration,
    ) -> Result<Value, RelayError> {
        self.relay.call(app_id, tool, args, patience).await
    }

    pub fn answer_app_tool(&self, call_id: &str, answer: ToolAnswer) -> bool {
        self.relay.answer(call_id, answer)
    }
}
