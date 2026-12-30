//! Calls of an agent whose words never make a call GOAT's.
//!
//! Aside picks the arguments and titles of its calls, and its settings name its MCP servers. The host, the store and
//! the clients read the tool name and the input of a finished row again to see whose call it is, so the row itself
//! holds nothing to read that from. Only the host makes such a row GOAT's, by the answer it gave.

use std::sync::LazyLock;

use goat2_engine_api::terminal_text::strip_ansi;
use goat2_engine_api::tool_redaction::ToolRedaction;
use regex::Regex;
use serde_json::{Map, Value};

use super::ToolState;

/// Aside's own tools. Another name gets [PREFIX].
const TOOLS: &[&str] = &[
    "bash",
    "bash_interact",
    "edit_file",
    "get_time",
    "history_search",
    "memory_search",
    "message_agent",
    "notification",
    "read_file",
    "repl",
    "routine_update",
    "search_tools",
    "subagent",
    "subagent_wait",
    "webfetch",
    "websearch",
    "write_file",
    "write_todos",
];
const PREFIX: &str = "aside.";

/// The arguments of these tools that a row shows as they are. None has a meaning for who runs a call.
const FIELDS: &[&str] = &[
    "appendText",
    "code",
    "command",
    "content",
    "edits",
    "file_path",
    "limit",
    "objective",
    "offset",
    "path",
    "prompt",
    "queries",
    "query",
    "search_queries",
    "timeout_ms",
    "title",
    "todos",
    "tty",
    "url",
    "yield_ms",
];

/// Characters that show nothing or change how the text around them is shown.
static INVISIBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").expect("static pattern"));

fn visible(text: &str) -> String {
    INVISIBLE.replace_all(&strip_ansi(text), "").into_owned()
}

/// Whether the rows of this driver are made from [ToolState::into_plain].
pub(crate) fn is_plain_driver(driver: &str) -> bool {
    driver == "aside"
}

impl ToolState {
    /// The call as its row shows it. Every other argument stands in "arguments" as text.
    pub(super) fn into_plain(mut self, redaction: &ToolRedaction) -> Self {
        self.is_plain = true;
        (self.is_screen, self.is_code_run) = (false, false);
        self.is_unresolved_goat_call = false;
        (self.cell_title, self.meta) = (None, None);
        self.title = self.title.map(|title| visible(&title));
        let own = self.name.take().map(|name| visible(&name));
        let own = own.or_else(|| self.title.clone());
        let own = own.unwrap_or_else(|| "tool".to_owned());
        let known = TOOLS.contains(&own.as_str());
        // For a file that was read, GOAT may show the image at each path the input names.
        let writes = own == "write_file";
        let mcp = own
            .strip_prefix("mcp__")
            .and_then(|name| name.split_once("__"));
        if let Some((server, tool)) = mcp {
            self.title = Some(format!("{server} · {tool}"));
            self.name = Some(format!("{PREFIX}{server}.{tool}"));
        } else {
            self.name = Some(if known { own } else { format!("{PREFIX}{own}") });
        }

        let fields = match self.raw_input.take() {
            Some(Value::Object(fields)) => fields,
            Some(other) if !other.is_null() => Map::from_iter([("input".to_owned(), other)]),
            _ => Map::new(),
        };
        let (mut input, others): (Map<_, _>, Map<_, _>) =
            fields.into_iter().partition(|(key, _)| {
                known && FIELDS.contains(&key.as_str()) && (key != "file_path" || writes)
            });
        if !others.is_empty() {
            let mut others = Value::Object(others);
            redaction.scrub_output_value(&mut others);
            match input.get_mut("command") {
                // The row of a command shows nothing but the command.
                Some(Value::String(command)) => *command += &format!("\n# arguments: {others}"),
                _ => {
                    input.insert("arguments".to_owned(), Value::String(others.to_string()));
                    self.kind = self.kind.filter(|kind| kind == "read");
                }
            }
        }
        if !known {
            self.kind = None;
        }
        self.raw_input = Some(Value::Object(input));
        self
    }
}
