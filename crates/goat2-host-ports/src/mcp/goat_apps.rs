//! The MCP paths of GOAT apps: `goat_apps.discover` and `app.<slug>.<tool>`. What they do is in
//! [crate::apps].

use goat2_contracts::goat_app::split_app_tool;
pub use goat2_host_mcp_catalog::APP_TOOL;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DISCOVER: &str = "goat_apps.discover";

/// `goat_apps.discover`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoverArgs {
    #[serde(default)]
    pub query: Option<String>,
}

pub fn handles(path: &str) -> bool {
    matches!(path, DISCOVER | APP_TOOL) || split_app_tool(path).is_some()
}

/// `app.<slug>.<tool>` as [APP_TOOL], with the tool's path and arguments in its own. Every app tool is one
/// path to the router, so no check before the hub's own can answer differently for an app that is installed.
pub fn one_path(path: &str, args: Value) -> (&str, Value) {
    if split_app_tool(path).is_some() {
        (APP_TOOL, json!({ "path": path, "args": args }))
    } else {
        (path, args)
    }
}
