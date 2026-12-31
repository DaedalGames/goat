# GOAT's tools in Aside: noticing, and later connecting

## Goal
A person learns that their Aside agent has no GOAT tools, and can connect them with one button that only a person can press.

## Baseline & Audit Evidence
Baseline `31e4a6814f`, CLI 2.26.1224.1830 on macOS.

- Aside takes no MCP servers for one session, so GOAT gives its bridge none (`BuiltinMcpTransport::None`). The agent has GOAT's
  tools only when Aside itself has an entry for GOAT's MCP server. Without it nothing said so.
- `aside repl` can read the entries with `aside.settings.get('mcp')`: address, on or off, and the tools Aside last listed. Seen: 145 ms.
- The CLI has no command that adds an entry. Opening the MCP settings from `aside repl` brought Aside's own settings window to the
  front, and the CLI could neither fill nor close it. So a person has to add the entry.
- Tools of a new entry were seen from the next message on, not in the running turn.

## Decisions
1. Notice (this change). GOAT compares the address of its own MCP server with the entries. The name does not count, and
   `localhost` is `127.0.0.1`. States: connected, missing, off, no tools listed, another GOAT on this computer, wrong address
   (`[::1]`, where the host does not listen). Anything else is unknown, shows nothing and is not kept: the next turn or
   the next visit of the page asks again.
   The host has two MCP addresses. Its own agents get one on a random port, and programs outside GOAT use the one on the main port.
   Aside is such a program, so the thread and Settings both compare with the second one.
2. The script prints no sign-in, no name and no query of an address, because other servers may keep secrets there.
3. It runs only with a current CLI, for the Aside of this machine and while the app runs. It gives up after 2 s. In a thread it runs
   beside the turn and is dropped with it. A found entry counts for 10 minutes.
4. A thread says it once. Settings > Providers > Aside shows a problem above the account, and a working connection in Details. No button is shown before it works.
5. Next, a client token of a new kind for this one purpose. Alone it lists GOAT's tools. With the ID of a running Aside turn it
   has the rights of that thread. Today only a full-access token can act as an Aside thread.
6. Then the button. GOAT opens Aside's settings, shows the values to copy, and the person adds the entry. It is not reachable for an agent.
   A token that is never used is revoked. Entries GOAT did not make are never changed.

## Verification
- The script as it is in the code, read-only against a real Aside with two local HTTP entries: only GOAT's was recognised.
- With a fake CLI: all four states, an answer that is no list, two entries for one address, and one notice in two turns of a thread.
- A throwaway host with a fake CLI and the address the host itself gives the bridge: Settings and the thread agreed for a missing
  entry, one that is off, one without tools, one of another GOAT, one with `[::1]`, a correct one, and a correct one after
  a restart of the host. The first version gave the bridge the random address, and a correct entry would have been called missing.
  `asides_tool_list_does_not_depend_on_a_running_turn` now fails when that happens.
- A throwaway host with a fake CLI: the notice came once in two turns, the route and the settings row said missing. The first run
  showed no notice, because the engine drops one without a severity. The bridge test now asks for it.
- Tests and clippy with `--all-targets` of the changed crates on macOS, web tests of the providers, typecheck, translations.
- NOT RUN: a real Aside turn, Linux, Windows, web tests that need a Playwright browser.

## Known limits
- A key that GOAT refuses is not told apart yet. Aside keeps its last list of tools, so such an entry can still count as connected.
- A slow computer that needs more than 2 s for the first questions shows nothing until the next look.
- A session on another machine (`--host`) is not checked.
