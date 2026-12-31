//! `goat-app.json` v1: what a GOAT app declares, who may use it and where its code comes from.
//! A manifest is written by a stranger: [GoatAppPermissions::granted_at_install] never gives an app what
//! only a person may give it. A field this build does not know is ignored, so it grants nothing.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const GOAT_APP_SCHEMA_VERSION: u32 = 1;
pub const GOAT_APP_MANIFEST_FILE: &str = "goat-app.json";
pub const GOAT_APP_MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const GOAT_APP_MAX_BUNDLE_BYTES: u64 = 32 * 1024 * 1024;
pub const GOAT_APP_MAX_FILES: usize = 512;
pub const GOAT_APP_MAX_TOOLS: usize = 64;
const MAX_TOOL_SCHEMA_BYTES: usize = 16 * 1024;
const IDLE_TIMEOUT_SECS: std::ops::RangeInclusive<u64> = 5..=3600;
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

/// Why a manifest, a source or a path was refused, in words for the person who installs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoatAppInvalid(pub String);

impl std::fmt::Display for GoatAppInvalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GoatAppInvalid {}

fn invalid<T>(message: impl Into<String>) -> Result<T, GoatAppInvalid> {
    Err(GoatAppInvalid(message.into()))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppManifest {
    pub schema_version: u32,
    /// Kebab-case, e.g. `goat-canvas`.
    pub id: String,
    /// The MCP namespace segment, e.g. `goat_canvas`.
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    /// 1: a sandboxed web page. 2: a local MCP program, with or without a page.
    pub level: u8,
    /// The oldest GOAT it runs on, `major.minor.patch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_goat_version: Option<String>,
    /// The app this one was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remix_of: Option<GoatAppRemixOf>,
    pub runtime: GoatAppRuntime,
    pub ui: GoatAppUi,
    #[serde(default)]
    pub permissions: GoatAppPermissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<GoatAppMcp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoatAppRemixOf {
    /// `owner/repo` on GitHub.
    pub repo: String,
    pub sha: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppRuntime {
    /// The page, relative to the repository root. Level 1 needs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default = "max_bundle_bytes")]
    pub bundle_max_bytes: u64,
    #[serde(default)]
    pub wasm: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<GoatAppSidecar>,
}

fn max_bundle_bytes() -> u64 {
    GOAT_APP_MAX_BUNDLE_BYTES
}

/// The `lazy_stdio` MCP program of a level 2 app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppSidecar {
    /// A program name found on PATH, never a path.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout_secs: u64,
}

fn default_idle_timeout() -> u64 {
    DEFAULT_IDLE_TIMEOUT_SECS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoatAppSlot {
    Rail,
    RightDock,
    Tab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppUi {
    pub slots: Vec<GoatAppSlot>,
    pub default_slot: GoatAppSlot,
    #[serde(default)]
    pub icon: String,
}

/// What an app may do and who may call its tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GoatAppPermissions {
    pub storage: bool,
    pub composer_chip: bool,
    pub network: bool,
    pub local_agent: bool,
    pub bots: bool,
    pub external_acp: bool,
}

impl Default for GoatAppPermissions {
    fn default() -> Self {
        Self {
            storage: false,
            composer_chip: false,
            network: false,
            local_agent: true,
            bots: false,
            external_acp: false,
        }
    }
}

/// Who calls an app's tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GoatAppCaller {
    /// The person, in the app's own window.
    Person,
    /// An agent in a thread a person started.
    LocalAgent,
    /// A bot, or work a bot started.
    Bot,
    /// An MCP or ACP client from outside GOAT.
    ExternalAcp,
}

impl GoatAppPermissions {
    /// The grants of a fresh install: what the manifest asks for, except the three a person alone decides.
    pub fn granted_at_install(self) -> Self {
        Self {
            network: false,
            bots: false,
            external_acp: false,
            ..self
        }
    }

    /// The grants after an update from `old` to `new`. A permission the old version did not ask for stays
    /// off, and new or widened tools close the app to every caller until the person opens it again.
    pub fn after_update(self, old: &GoatAppManifest, new: &GoatAppManifest) -> Self {
        let asked = |wish: fn(&Self) -> bool| wish(&old.permissions) && wish(&new.permissions);
        let known = |tool: &GoatAppTool| {
            let same = |was: &&GoatAppTool| was.name == tool.name;
            (old.tools().iter().find(same)).is_some_and(|was| tool.read_only || !was.read_only)
        };
        let same_tools = new.tools().iter().all(known);
        Self {
            storage: self.storage && asked(|p| p.storage),
            composer_chip: self.composer_chip && asked(|p| p.composer_chip),
            network: false,
            local_agent: self.local_agent && same_tools && asked(|p| p.local_agent),
            bots: self.bots && same_tools,
            external_acp: self.external_acp && same_tools,
        }
    }

    pub fn allows(&self, caller: GoatAppCaller) -> bool {
        match caller {
            GoatAppCaller::Person => true,
            GoatAppCaller::LocalAgent => self.local_agent,
            GoatAppCaller::Bot => self.bots,
            GoatAppCaller::ExternalAcp => self.external_acp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppMcp {
    pub namespace: String,
    #[serde(default)]
    pub tools: Vec<GoatAppTool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// What the author says: a hint for the reader, never a reason to skip a check.
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
}

/// The one commit of a public GitHub repository an app's code comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppSource {
    pub owner: String,
    pub repo: String,
    pub commit_sha: String,
}

impl GoatAppSource {
    /// `https://github.com/<owner>/<repo>` at one commit.
    pub fn from_url(repo_url: &str, commit_sha: &str) -> Result<Self, GoatAppInvalid> {
        let repo = repo_url.trim().trim_end_matches('/');
        let named = (repo.strip_suffix(".git").unwrap_or(repo))
            .strip_prefix("https://github.com/")
            .and_then(|name| name.split_once('/'));
        let Some((owner, repo)) = named else {
            return invalid("repoUrl must be https://github.com/<owner>/<repo>");
        };
        let source = Self {
            owner: owner.into(),
            repo: repo.into(),
            commit_sha: commit_sha.into(),
        };
        source.validate()?;
        Ok(source)
    }

    /// `owner/repo` as GitHub compares it, without regard to case.
    pub fn canonical_repo(&self) -> String {
        format!("{}/{}", self.owner, self.repo).to_ascii_lowercase()
    }

    pub fn info(&self) -> GoatAppSourceInfo {
        GoatAppSourceInfo {
            kind: "github",
            source_repo: self.canonical_repo(),
            repo_url: format!("https://github.com/{}/{}", self.owner, self.repo),
            commit_sha: self.commit_sha.clone(),
        }
    }

    /// A branch, a tag or a short SHA can point somewhere else tomorrow, so only a full one is taken.
    pub fn validate(&self) -> Result<(), GoatAppInvalid> {
        let name = |s: &str, max: usize| {
            !s.is_empty()
                && s.len() <= max
                && !s.starts_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        if !name(&self.owner, 39) || !name(&self.repo, 100) {
            return invalid("owner and repo must name a GitHub repository");
        }
        let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if self.commit_sha.len() != 40 || !self.commit_sha.bytes().all(hex) {
            return invalid("commitSha must be the full 40-character lowercase commit SHA");
        }
        Ok(())
    }
}

/// An installed app as a window sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppInfo {
    pub manifest: GoatAppManifest,
    pub source: GoatAppSourceInfo,
    pub permissions: GoatAppPermissions,
    /// A person allowed the program of a level 2 app, in exactly this version.
    pub sidecar_consent_accepted: bool,
    /// What the app asks for and does not have: new wishes of an update, or what a person turned off.
    pub not_granted: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remix: Option<GoatAppRemix>,
    /// SHA-256 over the manifest and the files that run, own changes included.
    pub bundle_id: String,
    pub bundle_bytes: u64,
    pub installed_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppSourceInfo {
    pub kind: &'static str,
    /// `owner/repo` in lower case. It, not the slug, says whose app this is.
    pub source_repo: String,
    pub repo_url: String,
    pub commit_sha: String,
}

/// This machine's own changes, which lie over the pinned code and never move the pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoatAppRemix {
    pub active: bool,
    pub modified_files: Vec<String>,
    pub diff_summary: String,
}

/// The MIME type of a file an app may ship; none for every other kind.
pub fn goat_app_mime(path: &str) -> Option<&'static str> {
    let (_, extension) = path.rsplit_once('.')?;
    Some(match extension {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => return None,
    })
}

/// Whether `path` stays inside the folder it is joined to, on every system GOAT runs on.
pub fn goat_app_path_ok(path: &str) -> bool {
    path.len() <= 256
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                && !part.contains(char::is_control)
        })
}

/// `app.<slug>.<tool>` as its slug and tool.
pub fn split_app_tool(path: &str) -> Option<(&str, &str)> {
    let (slug, tool) = path.strip_prefix("app.")?.split_once('.')?;
    (is_snake(slug, 40) && is_snake(tool, 64)).then_some((slug, tool))
}

fn is_snake(s: &str, max: usize) -> bool {
    let part = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
    !s.is_empty() && s.len() <= max && s.bytes().all(part)
}

fn is_kebab(s: &str) -> bool {
    let part = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= 64
        && s.split('-')
            .all(|word| !word.is_empty() && word.bytes().all(part))
}

/// The numbers of `major.minor.patch`, without a pre-release or build part.
fn release(version: &str) -> Option<(u32, u32, u32)> {
    let mut numbers = version.split(['-', '+']).next()?.split('.');
    let mut next = || numbers.next()?.parse().ok();
    let release = (next()?, next()?, next()?);
    numbers.next().is_none().then_some(release)
}

fn plain(field: &str, text: &str, max_chars: usize) -> Result<(), GoatAppInvalid> {
    if text.chars().count() > max_chars || text.contains(char::is_control) {
        return invalid(format!(
            "{field} must be one line of at most {max_chars} characters"
        ));
    }
    Ok(())
}

impl GoatAppManifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, GoatAppInvalid> {
        if bytes.len() > GOAT_APP_MAX_MANIFEST_BYTES {
            return invalid("goat-app.json is too large");
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|e| GoatAppInvalid(format!("goat-app.json is not valid: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), GoatAppInvalid> {
        if self.schema_version != GOAT_APP_SCHEMA_VERSION {
            return invalid("schemaVersion must be 1");
        }
        if !is_kebab(&self.id) {
            return invalid("id must be kebab-case, at most 64 characters");
        }
        if !is_snake(&self.slug, 40) {
            return invalid("slug must be a-z, 0-9 and _, at most 40 characters");
        }
        if self.name.trim().is_empty() {
            return invalid("name is empty");
        }
        plain("name", &self.name, 80)?;
        plain("description", &self.description, 1000)?;
        plain("version", &self.version, 64)?;
        plain("ui.icon", &self.ui.icon, 64)?;
        if self
            .min_goat_version
            .as_deref()
            .is_some_and(|v| release(v).is_none())
        {
            return invalid("minGoatVersion must be major.minor.patch");
        }
        if let Some(from) = &self.remix_of {
            GoatAppSource::from_url(&format!("https://github.com/{}", from.repo), &from.sha)
                .map_err(|e| GoatAppInvalid(format!("remixOf: {e}")))?;
        }
        self.validate_runtime()?;
        let slots: BTreeSet<_> = self.ui.slots.iter().collect();
        if slots.len() != self.ui.slots.len() || !slots.contains(&self.ui.default_slot) {
            return invalid("ui.slots must be distinct and hold ui.defaultSlot");
        }
        self.mcp
            .as_ref()
            .map_or(Ok(()), |mcp| self.validate_mcp(mcp))
    }

    fn validate_runtime(&self) -> Result<(), GoatAppInvalid> {
        let runtime = &self.runtime;
        if !(1..=GOAT_APP_MAX_BUNDLE_BYTES).contains(&runtime.bundle_max_bytes) {
            return invalid("runtime.bundleMaxBytes must be at most 33554432 (32 MiB)");
        }
        if let Some(entry) = &runtime.entry
            && !(goat_app_path_ok(entry) && entry.ends_with(".html"))
        {
            return invalid("runtime.entry must be a relative path to an .html file");
        }
        match (self.level, &runtime.sidecar) {
            (1, None) if runtime.entry.is_some() => Ok(()),
            (1, None) => invalid("a level 1 app needs runtime.entry"),
            (1, Some(_)) => invalid("only a level 2 app may have runtime.sidecar"),
            (2, Some(sidecar)) => sidecar.validate(),
            (2, None) => invalid("a level 2 app needs runtime.sidecar"),
            _ => invalid("level must be 1 or 2"),
        }
    }

    fn validate_mcp(&self, mcp: &GoatAppMcp) -> Result<(), GoatAppInvalid> {
        if mcp.namespace != format!("app.{}", self.slug) {
            return invalid(format!("mcp.namespace must be app.{}", self.slug));
        }
        if mcp.tools.len() > GOAT_APP_MAX_TOOLS {
            return invalid(format!("an app has at most {GOAT_APP_MAX_TOOLS} tools"));
        }
        let mut names = BTreeSet::new();
        for tool in &mcp.tools {
            if !is_snake(&tool.name, 64) || !names.insert(&tool.name) {
                return invalid("tool names must be distinct, in a-z, 0-9 and _");
            }
            plain("a tool description", &tool.description, 1000)?;
            if let Some(schema) = &tool.input_schema
                && (!schema.is_object() || schema.to_string().len() > MAX_TOOL_SCHEMA_BYTES)
            {
                return invalid("a tool's inputSchema must be an object of at most 16 KiB");
            }
        }
        Ok(())
    }

    /// Whether the GOAT release `version` is new enough. A build without a release number runs everything.
    pub fn runs_on(&self, version: &str) -> bool {
        let needed = self.min_goat_version.as_deref().and_then(release);
        let have = release(version.strip_prefix("goat2-v").unwrap_or(version));
        match (needed, have) {
            (Some(needed), Some(have)) => have == (0, 0, 0) || have >= needed,
            _ => true,
        }
    }

    pub fn tools(&self) -> &[GoatAppTool] {
        self.mcp.as_ref().map_or(&[], |mcp| &mcp.tools)
    }
}

impl GoatAppSidecar {
    fn validate(&self) -> Result<(), GoatAppInvalid> {
        let command = &self.command;
        let named = !command.is_empty()
            && command.len() <= 64
            && !command.starts_with(['.', '-'])
            && command
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !named {
            return invalid("runtime.sidecar.command must be a program name, not a path");
        }
        let long = |arg: &String| arg.len() > 1024 || arg.contains(char::is_control);
        if self.args.len() > 32 || self.args.iter().any(long) {
            return invalid("runtime.sidecar.args are too many or too long");
        }
        if !IDLE_TIMEOUT_SECS.contains(&self.idle_timeout_secs) {
            return invalid("runtime.sidecar.idleTimeoutSecs must be 5 to 3600");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn canvas() -> Value {
        json!({
            "schemaVersion": 1, "id": "goat-canvas", "slug": "goat_canvas", "name": "GOAT Canvas",
            "description": "Design canvas", "version": "0.1.0", "level": 1,
            "runtime": {"entry": "dist/index.html", "bundleMaxBytes": 33554432, "wasm": false},
            "ui": {"slots": ["rail", "right_dock", "tab"], "defaultSlot": "right_dock", "icon": "canvas"},
            "permissions": {"storage": true, "composerChip": true, "bots": true, "externalAcp": true, "network": true},
            "mcp": {"namespace": "app.goat_canvas", "tools": [{"name": "list_frames", "description": "List"}]}
        })
    }

    fn parse(value: &Value) -> Result<GoatAppManifest, GoatAppInvalid> {
        GoatAppManifest::parse(value.to_string().as_bytes())
    }

    /// A stranger's manifest cannot open an app to bots, outside clients or the network.
    #[test]
    fn a_manifest_cannot_grant_what_a_person_decides() {
        let granted = parse(&canvas()).unwrap().permissions.granted_at_install();
        assert!(granted.storage && granted.composer_chip && granted.local_agent);
        assert!(!granted.network);
        for (caller, allowed) in [
            (GoatAppCaller::Person, true),
            (GoatAppCaller::LocalAgent, true),
            (GoatAppCaller::Bot, false),
            (GoatAppCaller::ExternalAcp, false),
        ] {
            assert_eq!(granted.allows(caller), allowed, "{caller:?}");
        }
    }

    /// Each change breaks one rule of schema version 1.
    #[test]
    fn a_manifest_that_breaks_one_rule_is_refused() {
        let sidecar = json!({"command": "node", "args": ["server.js"], "idleTimeoutSecs": 300});
        let mut level2 = canvas();
        level2["level"] = json!(2);
        level2["runtime"] = json!({"sidecar": sidecar});
        assert!(parse(&level2).is_ok());
        for (base, pointer, bad) in [
            (canvas(), "/schemaVersion", json!(2)),
            (canvas(), "/id", json!("Goat_Canvas")),
            (canvas(), "/slug", json!("goat-canvas")),
            (canvas(), "/level", json!(3)),
            (canvas(), "/level", json!(2)),
            (canvas(), "/runtime/entry", json!("../index.html")),
            (canvas(), "/runtime/bundleMaxBytes", json!(33554433)),
            (canvas(), "/ui/slots", json!(["tab"])),
            (canvas(), "/ui/slots/0", json!("modal")),
            (canvas(), "/mcp/namespace", json!("app.other")),
            (canvas(), "/mcp/tools/0/name", json!("list.frames")),
            (level2.clone(), "/runtime/sidecar/command", json!("/bin/sh")),
            (level2.clone(), "/runtime/sidecar/idleTimeoutSecs", json!(0)),
            (level2, "/level", json!(1)),
        ] {
            let mut manifest = base;
            *manifest.pointer_mut(pointer).unwrap() = bad;
            assert!(parse(&manifest).is_err(), "{pointer}");
        }
        // A field of a later GOAT is ignored and grants nothing.
        let mut later = canvas();
        later["postinstall"] = json!("curl");
        later["permissions"]["camera"] = json!(true);
        assert_eq!(parse(&later), parse(&canvas()));
        later["minGoatVersion"] = json!("2.4.0");
        let later = parse(&later).unwrap();
        for (version, runs) in [
            ("goat2-v2.4.0", true),
            ("goat2-v2.10.1-nightly.3", true),
            ("goat2-v2.3.9", false),
            ("0.0.0+abc", true),
        ] {
            assert_eq!(later.runs_on(version), runs, "{version}");
        }
    }

    /// An update cannot bring its own approval: what it adds or widens is off until a person turns it on.
    #[test]
    fn an_update_loses_what_it_widens() {
        let all_on = GoatAppPermissions {
            storage: true,
            composer_chip: true,
            network: false,
            local_agent: true,
            bots: true,
            external_acp: true,
        };
        let mut old = canvas();
        old["permissions"] = json!({"storage": true});
        old["mcp"]["tools"][0]["readOnly"] = json!(true);
        let after = |change: fn(&mut Value)| {
            let mut new = old.clone();
            change(&mut new);
            let granted = GoatAppPermissions {
                composer_chip: false,
                ..all_on
            };
            granted.after_update(&parse(&old).unwrap(), &parse(&new).unwrap())
        };
        let kept = GoatAppPermissions {
            composer_chip: false,
            ..all_on
        };
        assert_eq!(after(|_| {}), kept);
        assert_eq!(
            after(|m| m["permissions"]["composerChip"] = json!(true)),
            kept
        );
        assert!(!after(|m| m["permissions"]["storage"] = json!(false)).storage);
        let closed = GoatAppPermissions {
            local_agent: false,
            bots: false,
            external_acp: false,
            ..kept
        };
        let more = json!([{"name": "list_frames", "readOnly": true}, {"name": "wipe"}]);
        let mut wider = old.clone();
        wider["mcp"]["tools"] = more;
        let (was, wider) = (parse(&old).unwrap(), parse(&wider).unwrap());
        assert_eq!(kept.after_update(&was, &wider), closed);
        assert_eq!(
            after(|m| m["mcp"]["tools"][0]["readOnly"] = json!(false)),
            closed
        );
    }

    /// Only a full commit SHA pins code.
    #[test]
    fn only_a_full_commit_sha_is_a_source() {
        let source = |owner: &str, sha: &str| GoatAppSource {
            owner: owner.into(),
            repo: "goat-canvas".into(),
            commit_sha: sha.into(),
        };
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert!(source("goat-si", sha).validate().is_ok());
        for bad in ["main", "v1.0.0", &sha[..12], &sha.to_uppercase()] {
            assert!(source("goat-si", bad).validate().is_err(), "{bad}");
        }
        assert!(source("goat-si/../evil", sha).validate().is_err());
        for path in [
            "../x.js",
            "/x.js",
            "a//b.js",
            "a\\b.js",
            "C:x.js",
            ".git/x.js",
            "",
        ] {
            assert!(!goat_app_path_ok(path), "{path}");
        }
    }
}
