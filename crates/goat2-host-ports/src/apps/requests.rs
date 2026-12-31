//! The bodies of `/api/apps/rpc/{op}`.

use base64::Engine as _;
use goat2_contracts::ArtifactRenderShell;
use goat2_contracts::goat_app::{GoatAppPermissions, GoatAppSource};
use goat2_host_store::apps::{AppRecord, AppStoreError, Remix};
use serde::Deserialize;
use serde_json::Value;

use super::invalid;
use crate::api::SurfaceError;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppRef {
    pub app_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GitHubRef {
    repo_url: String,
    commit_sha: String,
}

impl GitHubRef {
    pub fn source(&self) -> Result<GoatAppSource, Box<SurfaceError>> {
        GoatAppSource::from_url(&self.repo_url, &self.commit_sha).map_err(invalid)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateSha {
    pub app_id: String,
    pub commit_sha: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetPermissions {
    pub app_id: String,
    #[serde(default)]
    pub permissions: PermissionsPatch,
    /// Allows or forbids the program of a level 2 app.
    #[serde(default)]
    pub sidecar_consent: Option<bool>,
    /// The bundle the person was shown.
    #[serde(default)]
    pub bundle_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(super) struct PermissionsPatch {
    storage: Option<bool>,
    composer_chip: Option<bool>,
    network: Option<bool>,
    local_agent: Option<bool>,
    bots: Option<bool>,
    external_acp: Option<bool>,
}

impl PermissionsPatch {
    pub fn apply(&self, app: &AppRecord) -> Result<GoatAppPermissions, AppStoreError> {
        let refused = |message: &str| Err(AppStoreError::Invalid(message.into()));
        if self.network == Some(true) {
            return refused("this version of GOAT gives no app the network");
        }
        let asked = &app.manifest.permissions;
        if (self.storage == Some(true) && !asked.storage)
            || (self.composer_chip == Some(true) && !asked.composer_chip)
        {
            return refused("the app does not ask for this permission");
        }
        let now = app.permissions;
        Ok(GoatAppPermissions {
            storage: self.storage.unwrap_or(now.storage),
            composer_chip: self.composer_chip.unwrap_or(now.composer_chip),
            network: false,
            local_agent: self.local_agent.unwrap_or(now.local_agent),
            bots: self.bots.unwrap_or(now.bots),
            external_acp: self.external_acp.unwrap_or(now.external_acp),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemixLocal {
    pub app_id: String,
    /// `reset` drops every change of this machine.
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    files: Vec<RemixFile>,
}

/// New `text` or `contentBase64` of a file, or neither to take it away.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemixFile {
    path: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    content_base64: Option<String>,
}

impl RemixLocal {
    pub fn remix(&self) -> Result<Option<Remix>, Box<SurfaceError>> {
        if self.action.as_deref() == Some("reset") {
            return Ok(None);
        }
        if self.files.is_empty() {
            return Err(invalid("files is empty: name the files to change"));
        }
        let changed = self.files.iter().map(|file| {
            let bytes = match (&file.text, &file.content_base64) {
                (Some(text), None) => Some(text.clone().into_bytes()),
                (None, Some(data)) => Some(
                    (base64::engine::general_purpose::STANDARD.decode(data)).map_err(invalid)?,
                ),
                (None, None) => None,
                _ => return Err(invalid("pass text or contentBase64, not both")),
            };
            Ok((file.path.clone(), bytes))
        });
        changed.collect::<Result<_, _>>().map(Some)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PublishPrepare {
    pub app_id: String,
    #[serde(default)]
    pub visibility: Visibility,
    #[serde(default)]
    pub repo_name: Option<String>,
}

#[derive(Default, Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Visibility {
    #[default]
    Private,
    Public,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Open {
    pub app_id: String,
    pub shell: ArtifactRenderShell,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Close {
    pub bridge_handle: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ToolResult {
    pub call_id: String,
    pub ok: bool,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}
