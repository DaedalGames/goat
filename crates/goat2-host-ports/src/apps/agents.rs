//! What the owner's agents and bots do with apps over MCP. Every action is the request a window sends, but for the two
//! that only a window can carry out: for those an agent asks the windows. The caller of this module has checked who asks.

use std::sync::Arc;

use goat2_contracts::goat_app::{
    GoatAppBridge, GoatAppSecretTarget, GoatAppWebhookTarget, GoatAppWindowEvent,
};
use goat2_host_store::apps::{AppRecord, PinSlot};
use serde_json::{Value, json};

use super::requests::*;
use super::{AppsHub, invalid, read, refusal, store_refusal};
use crate::api::{ErrorCode, SurfaceError};
use crate::mcp::goat_apps::{ACTIONS, ListArgs, ManageArgs};

/// Most origins or files that a question names one by one.
const NAMED: usize = 8;

/// The parts of an app that a change is about. `goat_apps.list` with its appId has all of it.
fn brief(mut app: Value) -> Value {
    let mut manifest = app["manifest"].take();
    for field in [
        "id", "slug", "name", "level", "secrets", "webhooks", "network",
    ] {
        if !manifest[field].is_null() {
            app[field] = manifest[field].take();
        }
    }
    if !manifest["runtime"]["remoteMcp"].is_null() {
        app["remoteMcp"] = manifest["runtime"]["remoteMcp"].take();
    }
    let tools = manifest["mcp"]["tools"].as_array();
    app["tools"] = tools
        .into_iter()
        .flatten()
        .map(|t| t["name"].clone())
        .collect();
    if let Some(app) = app.as_object_mut() {
        app.remove("manifest");
        app.remove("sidebarItems");
    }
    app
}

/// `items` as quoted text, so that none of them passes for words of GOAT.
fn quoted<T: AsRef<str>>(items: &[T]) -> String {
    let shown = items.iter().take(NAMED);
    let shown: Vec<_> = shown.map(|item| format!("{:?}", item.as_ref())).collect();
    match items.len().saturating_sub(NAMED) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

fn name(app: &AppRecord) -> String {
    format!("the GOAT app {:?} ({})", app.manifest.name, app.app_id())
}

/// Where `app` will connect with `bridge`, and which secret goes along.
fn connection(app: &AppRecord, bridge: GoatAppBridge) -> Result<String, Box<SurfaceError>> {
    let mut then = app.clone();
    then.set_bridge(bridge).map_err(store_refusal)?;
    let bridge = then.bridge();
    let name = name(app);
    if bridge.is_empty() {
        return Ok(format!("disconnect {name} from everything outside."));
    }
    let origins = &bridge.network.allowlist;
    let mut change = match &bridge.remote_mcp {
        Some(server) => format!("connect {name} to the server {:?}.", server.url),
        None => format!("let {name} reach other places without a server."),
    };
    if !origins.is_empty() {
        change.push_str(&format!(" Its pages may reach {}.", quoted(origins)));
    }
    let slot = bridge
        .remote_mcp
        .as_ref()
        .and_then(|s| then.manifest.bearer_slot(s));
    if let Some(slot) = slot.filter(|slot| then.vault_key(slot).is_some()) {
        change.push_str(&format!(" The secret of its slot {slot:?} goes there."));
    }
    Ok(change)
}

impl AppsHub {
    /// Every installed app in short, or one of them as a window sees it.
    pub async fn list(self: &Arc<Self>, args: Value) -> Result<Value, Box<SurfaceError>> {
        let ListArgs { app_id } = read(args)?;
        if let Some(app_id) = app_id {
            return self.rpc("get", json!({ "appId": app_id })).await;
        }
        let mut listed = self.rpc("list", json!({})).await?;
        for app in listed["apps"].as_array_mut().into_iter().flatten() {
            *app = brief(app.take());
        }
        Ok(listed)
    }

    pub async fn manage(self: &Arc<Self>, call: ManageArgs) -> Result<Value, Box<SurfaceError>> {
        let ManageArgs { action, args, .. } = call;
        let mut done = match action.as_str() {
            "open" => self.ask_windows(read(args)?, true).await?,
            "close" => self.ask_windows(read(args)?, false).await?,
            action if ACTIONS.contains(&action) => self.rpc(action, args).await?,
            _ => return Err(unknown_action()),
        };
        if !done["app"].is_null() {
            done["app"] = brief(done["app"].take());
        }
        Ok(done)
    }

    /// Asks the windows of this machine to show an app or to close it. The agent gets no address of a page and no handle.
    async fn ask_windows(
        self: &Arc<Self>,
        request: AskWindow,
        open: bool,
    ) -> Result<Value, Box<SurfaceError>> {
        let AskWindow { app_id, slot } = request;
        let app = self.record(&app_id).await?;
        if app.manifest.ui.is_none() {
            let message = "This app has no page. Its tools work without one.";
            return Err(refusal(
                ErrorCode::FailedPrecondition,
                "app_has_no_page",
                message,
            ));
        }
        let render = self.parts.render.as_ref();
        let is_open = render.is_some_and(|render| render.app_is_open(&app_id));
        let id = app_id.clone();
        let asked = (self.windows).send(GoatAppWindowEvent::Window {
            app_id: id,
            open,
            slot,
        });
        // An error only says that no window is open.
        Ok(json!({ "appId": app_id, "askedWindows": asked.unwrap_or(0), "isOpenNow": is_open }))
    }

    async fn record(self: &Arc<Self>, app_id: &str) -> Result<AppRecord, Box<SurfaceError>> {
        let app_id = app_id.to_owned();
        self.blocking(move |hub| hub.store.get(&app_id).map_err(store_refusal))
            .await
    }

    /// What `call` changes, in words for the person who may be asked first. None: it changes nothing.
    pub async fn describe(
        self: &Arc<Self>,
        call: &ManageArgs,
    ) -> Result<Option<String>, Box<SurfaceError>> {
        let args = call.args.clone();
        Ok(Some(match call.action.as_str() {
            "preview_github" | "preview_local" => return Ok(None),
            "publish_prepare" => {
                let request: PublishPrepare = read(args)?;
                let Some(folder) = request.folder else {
                    return Ok(None);
                };
                let name = name(&self.record(&request.app_id).await?);
                format!("write the code of {name} into the new folder {folder:?}.")
            }
            "install_github" => {
                let source = read::<GitHubRef>(args)?.source()?;
                let (repo, commit) = (source.canonical_repo(), source.commit_sha);
                format!(
                    "install the GOAT app of the GitHub repository {repo} at the commit {commit}."
                )
            }
            "install_local" => {
                let FolderRef { path, bundle_id } = read(args)?;
                let version = bundle_id.map(|id| format!(" in the version {id:?}"));
                let version = version.unwrap_or_default();
                format!("install the GOAT app in the folder {path:?}{version}.")
            }
            "update_sha" => {
                let UpdateSha { app_id, commit_sha } = read(args)?;
                let name = name(&self.record(&app_id).await?);
                format!("update {name} to the commit {commit_sha:?}.")
            }
            "uninstall" => {
                let AppRef { app_id } = read(args)?;
                let name = name(&self.record(&app_id).await?);
                format!("remove {name} with everything it stored.")
            }
            "set_permissions" => {
                let request: SetPermissions = read(args)?;
                let app = self.record(&request.app_id).await?;
                let mut change = format!("change what {} may do.", name(&app));
                for (permission, on) in request.permissions.named() {
                    let on = if on { "on" } else { "off" };
                    change.push_str(&format!(" {permission} goes {on}."));
                }
                match (request.sidecar_consent, &app.manifest.runtime.sidecar) {
                    (Some(true), Some(program)) => {
                        request.is_for(&app).map_err(store_refusal)?;
                        let command = [std::slice::from_ref(&program.command), &program.args];
                        let command = command.concat();
                        let line = quoted(&command);
                        change.push_str(&format!(" Its program {line} may run on this computer, outside any sandbox, in the version {}.", app.bundle_id));
                    }
                    (Some(false), _) => change.push_str(" Its program may no longer run."),
                    _ => {}
                }
                change
            }
            "set_bridge" => {
                let request: SetBridge = read(args)?;
                let app = self.record(&request.app_id).await?;
                connection(&app, request.bridge()?)?
            }
            "bind_secret" => {
                let request: BindSecret = read(args)?;
                let app = self.record(&request.app_id).await?;
                let (name, slot) = (name(&app), &request.slot);
                let Some(key) = request.vault_key_ref else {
                    return Ok(Some(format!(
                        "take the secret of the slot {slot:?} away from {name}."
                    )));
                };
                let use_ = match app.manifest.secret_target(slot) {
                    Some(GoatAppSecretTarget::RemoteMcpBearer) => {
                        let server = app.bridge().remote_mcp;
                        server.map_or_else(
                            || "The first server it is connected to gets it.".to_owned(),
                            |server| format!("Its server {:?} gets it.", server.url),
                        )
                    }
                    Some(GoatAppSecretTarget::SidecarEnv) => "Its program gets it.".to_owned(),
                    Some(GoatAppSecretTarget::WebhookHmac) => {
                        "GOAT checks its webhooks with it.".to_owned()
                    }
                    None => return Err(invalid("the app has no secret slot of this name")),
                };
                let label = move |hub: &Self| hub.parts.vault.label(&key);
                let label = self.blocking(label).await?;
                format!("use the Vault entry {label:?} for the slot {slot:?} of {name}. {use_}")
            }
            "bind_webhook" => {
                let request: BindWebhook = read(args)?;
                let name = name(&self.record(&request.app_id).await?);
                let hook = &request.hook_id;
                match request.target {
                    None => format!("let the webhook {hook:?} of {name} wake nobody."),
                    Some(GoatAppWebhookTarget::Bot { bot_id }) => {
                        format!(
                            "let the webhook {hook:?} of {name} wake the bot {:?}.",
                            bot_id.as_str()
                        )
                    }
                    Some(GoatAppWebhookTarget::Thread { thread_id }) => {
                        format!(
                            "let the webhook {hook:?} of {name} wake the thread {:?}.",
                            thread_id.as_str()
                        )
                    }
                }
            }
            "pin_rail" => {
                let request: PinRail = read(args)?;
                let name = name(&self.record(&request.app_id).await?);
                let place = match request.slot {
                    PinSlot::Rail => "rail",
                    PinSlot::Sidebar => "sidebar",
                };
                if request.pinned {
                    format!("pin {name} to the {place}.")
                } else {
                    format!("take {name} off the {place}.")
                }
            }
            "remix_local" => {
                let request: RemixLocal = read(args)?;
                let name = name(&self.record(&request.app_id).await?);
                match request.step()? {
                    RemixStep::Start => format!("mark this copy of {name} as the owner's own."),
                    RemixStep::Reset => format!("drop every change of this computer to {name}."),
                    RemixStep::Change(files) => {
                        let paths: Vec<_> = files.keys().collect();
                        format!("change the code of {name} in {}.", quoted(&paths))
                    }
                }
            }
            action @ ("open" | "close") => {
                let request: AskWindow = read(args)?;
                let name = name(&self.record(&request.app_id).await?);
                format!("{action} the window of {name}.")
            }
            _ => return Err(unknown_action()),
        }))
    }
}

fn unknown_action() -> Box<SurfaceError> {
    let message = format!("goat_apps.manage has the actions {}.", ACTIONS.join(", "));
    refusal(ErrorCode::InvalidRequest, "unknown_action", &message)
}

#[cfg(test)]
#[path = "agents_tests.rs"]
mod tests;
