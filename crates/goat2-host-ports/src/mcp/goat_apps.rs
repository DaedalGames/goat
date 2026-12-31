//! The MCP paths of GOAT apps: `goat_apps.discover` and `app.<slug>.<tool>`. What they do is in
//! [crate::apps].

use goat2_contracts::goat_app::split_app_tool;

pub const DISCOVER: &str = "goat_apps.discover";

pub fn handles(path: &str) -> bool {
    path == DISCOVER || split_app_tool(path).is_some()
}
