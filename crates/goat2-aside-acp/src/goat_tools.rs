//! Whether Aside has GOAT's MCP server among its own. Aside takes no MCP servers for one session, so without
//! that entry its agent has no GOAT tools.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;

use crate::cli;
use crate::config::AsideAcpConfig;
use crate::server::ServerContext;

const TIMEOUT: Duration = Duration::from_secs(2);
/// How long a found entry counts without another look.
const FOUND_FOR: Duration = Duration::from_secs(600);

/// Prints no sign-in, no name and no query of an address: other servers may keep secrets there.
const LIST_SERVERS: &str = r"const mcp = aside.settings.get('mcp') ?? {};
const servers = Object.entries(mcp.servers ?? {}).filter(([, server]) => URL.canParse(server.url));
console.log(JSON.stringify(servers.map(([name, { enabled, url }]) => {
  const { protocol, host, pathname } = new URL(url);
  const tools = (mcp.inventories?.[name]?.tools ?? []).map((tool) => tool.name ?? tool);
  return { on: enabled !== false, url: protocol + '//' + host + pathname, goat: tools.includes('goat_call') };
})));";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoatTools {
    Connected,
    Missing,
    Off,
    /// The entry is on, but Aside lists no GOAT tool for it.
    NoTools,
}

#[derive(Deserialize)]
struct Server {
    on: bool,
    url: String,
    goat: bool,
}

/// None when it is not known. Opens no closed app and gives up on a slow answer.
pub async fn check(cfg: &AsideAcpConfig) -> Option<GoatTools> {
    let ask = async {
        let goat = address(cfg.goat_mcp_url.as_deref()?)?;
        if !cfg.on_this_machine() {
            return None;
        }
        crate::status::current_cli(cfg).await.ok()?;
        crate::status::app_open(cfg).await.ok()?;
        let printed = cli::run_repl(cfg, LIST_SERVERS).await.ok()?;
        let mut servers: Vec<Server> = serde_json::from_str(printed.trim()).ok()?;
        servers.retain(|server| address(&server.url).as_ref() == Some(&goat));
        Some(if servers.is_empty() {
            GoatTools::Missing
        } else if !servers.iter().any(|server| server.on) {
            GoatTools::Off
        } else if servers.iter().any(|server| server.on && server.goat) {
            GoatTools::Connected
        } else {
            GoatTools::NoTools
        })
    };
    tokio::time::timeout(TIMEOUT, ask).await.ok().flatten()
}

/// What two addresses of one server have in common, whatever they call this machine.
fn address(url: &str) -> Option<(String, Option<u16>, String)> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.replace("localhost", "127.0.0.1");
    let path = url.path().trim_end_matches('/').to_owned();
    Some((
        format!("{}://{host}", url.scheme()),
        url.port_or_known_default(),
        path,
    ))
}

/// Says in the thread, once, that its agent has no GOAT tools.
pub(crate) async fn tell(ctx: &ServerContext, session_id: &str) {
    let found = |at: Instant| at.elapsed() < FOUND_FOR;
    if ctx.goat_tools_found.lock().await.is_some_and(found)
        || (ctx.sessions.lock().await.get(session_id)).is_none_or(|live| live.told_goat_tools)
    {
        return;
    }
    let (title, description) = match check(&ctx.config).await {
        None => return,
        Some(GoatTools::Connected) => {
            *ctx.goat_tools_found.lock().await = Some(Instant::now());
            return;
        }
        Some(GoatTools::Missing) => (
            "This Aside agent has no GOAT tools. Settings > Providers > Aside says how to add them.",
            "Aside does not have GOAT's MCP server yet. The tools are there from the first message after you add it.",
        ),
        Some(GoatTools::Off) => (
            "GOAT tools are switched off in Aside. Switch them on in the MCP settings of Aside.",
            "The tools are there from the first message after that.",
        ),
        Some(GoatTools::NoTools) => (
            "This Aside agent has no GOAT tools. Check GOAT's entry in the MCP settings of Aside.",
            "Aside has GOAT's MCP server but lists no tools for it. Its key may be wrong or expired.",
        ),
    };
    if let Some(live) = ctx.sessions.lock().await.get_mut(session_id) {
        live.told_goat_tools = true;
    }
    let notice = json!({
        "sessionUpdate": "notice",
        "severity": "warning",
        "title": title,
        "description": description
    });
    ctx.send_session_update(session_id, notice);
}
