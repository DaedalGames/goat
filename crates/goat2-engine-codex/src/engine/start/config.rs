//! Session start configuration helpers: instructions, open modes, MCP filtering, and skill roots.

use super::super::*;

/// GOAT's instructions go into Codex's developer instructions (its system slot) on thread/start
/// and thread/resume. Codex has a system slot, so a first-message preamble goes there too.
/// GOAT's instruction text for this session (the host's appended system prompt and first-message
/// preamble), sent as turn/start additionalContext (crate::context).
pub(in crate::engine) fn goat_instructions(spec: &SessionSpec) -> Option<String> {
    let parts: Vec<&str> = spec
        .instructions
        .iter()
        .flat_map(|i| {
            [
                i.append_system_prompt.as_deref(),
                i.first_message_preamble.as_deref(),
            ]
        })
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// How a Codex thread is opened. Strict MCP keeps one allow-listed GOAT server and is
/// ephemeral. Bot API confinement has zero tools and zero MCP servers, and stays resumable.
#[derive(Clone, Debug)]
pub(in crate::engine) enum CodexOpenMode {
    Normal,
    StrictMcp(Vec<String>),
    BotApiConfined,
}

impl CodexOpenMode {
    pub(super) fn parts(&self) -> (Option<Vec<String>>, bool) {
        match self {
            Self::Normal => (None, false),
            Self::StrictMcp(tools) => (Some(tools.clone()), false),
            Self::BotApiConfined => (None, true),
        }
    }
}

/// Extracts `/config/mcp_servers` from a Codex `config/read` response (v1
/// `goatCodexMcpServers.ts:74-81` @ `916b5ccc1b2`).
///
/// - `Ok(Some(map))`: user's `config.mcp_servers` object.
/// - `Ok(None)`: `config` is an object and `mcp_servers` is absent (empty user map).
/// - `Err(())`: `config` is missing/non-object or `mcp_servers` is not an object (fail-safe:
///   skip all external MCP servers).
pub(in crate::engine) fn extract_codex_user_mcp_servers(
    response: &Value,
) -> Result<Option<&Map<String, Value>>, ()> {
    let Some(config) = response.get("config").and_then(Value::as_object) else {
        return Err(());
    };
    match config.get("mcp_servers") {
        None => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(()),
    }
}

/// Extracts Codex's native Code Mode feature flag from a `config/read` response
/// (`D-2026-12-01-R` §9.5 #4 Layer-1 capability probe).
///
/// Checks, in priority order:
/// - `/config/features/code_mode` (boolean)
/// - `/config/features/codeMode` (boolean)
/// - `/features/code_mode` (boolean)
pub fn extract_codex_native_code_mode(config_read_reply: &Value) -> Option<bool> {
    for pointer in [
        "/config/features/code_mode",
        "/config/features/codeMode",
        "/features/code_mode",
    ] {
        if let Some(flag) = config_read_reply.pointer(pointer).and_then(Value::as_bool) {
            return Some(flag);
        }
    }
    None
}

/// Filters resolved external MCP servers against Codex's user-configured `config.mcp_servers`
/// (v1 `goatCodexMcpServers.ts:82-95` @ `916b5ccc1b2`).
///
/// - `configured == None`: `config/read` failed or returned an unusable shape; fail-safe skips all.
/// - `configured == Some(None)`: user has no `mcp_servers`; keep all non-`"goat"` servers.
/// - `configured == Some(Some(map))`: skip any server whose `provider_name` already exists in `map`
///   (matched case-insensitively).
/// - Always skips blank/dotted names, built-in `"goat"` / `"goat-direct"` (case-insensitive), and
///   duplicate external entries colliding case-insensitively.
pub(in crate::engine) fn filter_external_mcp_servers(
    servers: &[goat2_engine_api::ResolvedExternalMcpServer],
    configured: Option<Option<&Map<String, Value>>>,
) -> (
    Vec<goat2_engine_api::ResolvedExternalMcpServer>,
    Vec<String>,
) {
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    let mut seen_lower = HashSet::new();
    for server in servers {
        if server.provider_name.trim().is_empty()
            || server.provider_name.contains('.')
            || server
                .provider_name
                .eq_ignore_ascii_case(crate::protocol::client::GOAT_MCP_SERVER)
            || server
                .provider_name
                .eq_ignore_ascii_case(crate::protocol::client::GOAT_DIRECT_MCP_SERVER)
        {
            skipped.push(server.provider_name.clone());
            continue;
        }
        let available = match configured {
            None => false,
            Some(None) => true,
            Some(Some(map)) => !map
                .keys()
                .any(|key| key.eq_ignore_ascii_case(&server.provider_name)),
        };
        if available && seen_lower.insert(server.provider_name.to_ascii_lowercase()) {
            kept.push(server.clone());
        } else {
            skipped.push(server.provider_name.clone());
        }
    }
    (kept, skipped)
}

/// Codex app-server v2 method that registers additional read-only skill root directories
/// (`schema/codex-0.180.0/v2/SkillsExtraRootsSetParams.json`).
pub(in crate::engine) const SKILLS_EXTRA_ROOTS_SET: &str = "skills/extraRoots/set";

/// Bounded wait for `skills/extraRoots/set` during thread open so an older or stalled server can
/// never block startup indefinitely.
pub(in crate::engine) const SKILLS_EXTRA_ROOTS_TIMEOUT: Duration = Duration::from_secs(10);

/// Collect deduplicated, existing, absolute skill root directories from `SessionSkills` for
/// Codex's `skills/extraRoots/set` (`SkillsExtraRootsSetParams.extraRoots: AbsolutePathBuf[]`).
///
/// Codex's `readOnly` and `workspaceWrite` sandboxes already allow reading these paths; we
/// deliberately never add skill directories to `writableRoots` so built-in and global skills stay
/// read-only.
pub(in crate::engine) fn collect_codex_skill_extra_roots(
    skills: &goat2_engine_api::SessionSkills,
) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    let mut canonical_roots: Vec<PathBuf> = Vec::new();
    let mut push_dir = |dir: &std::path::Path, skip_if_covered: bool| {
        if dir.as_os_str().is_empty() || !dir.is_dir() {
            return;
        }
        let Ok(absolute) = std::path::absolute(dir) else {
            return;
        };
        let canonical = std::fs::canonicalize(&absolute).unwrap_or_else(|_| absolute.clone());
        let duplicate = if skip_if_covered {
            canonical_roots
                .iter()
                .any(|existing| canonical == *existing || canonical.starts_with(existing))
        } else {
            canonical_roots.contains(&canonical)
        };
        if !duplicate {
            roots.push(absolute.to_string_lossy().into_owned());
            canonical_roots.push(canonical);
        }
    };
    for dir in &skills.skill_dirs {
        push_dir(dir, false);
    }
    for path in [
        skills.screen_code_skill_path.as_deref(),
        skills.browser_skill_path.as_deref(),
        skills.computer_use_skill_path.as_deref(),
        skills.phone_use_skill_path.as_deref(),
        skills.code_mode_skill_path.as_deref(),
        skills.artifacts_skill_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(parent) = path.parent() {
            push_dir(parent, true);
        }
    }
    roots
}
