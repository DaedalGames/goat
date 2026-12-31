# GOAT Apps Wave 2: owner control and bridges in the host

## Goal

The owner's agents and bots manage apps the way a person does in the window. An app can live on another server or
have no page at all. It gets its secrets from the Vault only at the moment they are used, and a signed webhook of
its server wakes the bot or the thread the owner chose. This entry covers the host. The window is
[Wave 2-Web](https://github.com/goat-si/goat/tree/feat/goat-apps-wave2-sidebar-bridge-web), the base is
[Wave 1](2026-12-31-goat-apps-platform-core.md).

## Baseline & Audit Evidence

- Baseline `005c7ecbbf7` (2026-12-31), the tip of `feat/goat-apps-platform-core`. GOAT 1 has no apps.
- The client this has to match is `ea0c316f8d7` (`apps/web/src/goat-apps/{appsApi,types}.ts`).
- Read from code: the Wave 1 host and that client disagree in seven places, whatever Wave 2 adds.

| # | Client at `ea0c316f8d7` | Host at `005c7ecbbf7` | Now |
|---|---|---|---|
| 1 | `close` sends `appId` and `frameGeneration` | wants `bridgeHandle`, and every app frame had generation 1 | takes the client's form, and a generation names one frame |
| 2 | reads `manifest.remixOf.commitSha` | sends `sha` | `commitSha`, `sha` is still read |
| 3 | refuses a preview without `mcp` | leaves it out when there are no tools | always there |
| 4 | needs `bundleId` in the preview of a level 2 app | not sent | sent, the same id the installed app has |
| 5 | enables a remix without files | refuses it | answers the app with `remix.active` |
| 6 | reads sidebar pages with `fetch` | no CORS on the render route | the shell the page was opened for may read it |
| 7 | writes such a page into its own frame page, whose lockdown removes every child frame | puts each page inside a sealing frame | a page that is read comes without the seal |

## Decisions

The plan was audited three times by a reviewer who did not write it (3 P1, then 1 P1, then PASS). What decides:

- **The author's manifest never changes.** The owner's settings lie over it in what a window sees: the endpoint and the
  list of origins (`set_bridge`), pins, rows and bindings. They are in a table of their own, so an older build still
  opens the file. What protects a secret is checked when the secret is used, because such a build updates an app
  without knowing the table.
- **A binding belongs to a place.** It keeps the slot's target and, for a bearer, the origin it was bound for. If either
  differs at use, the app has no secret. `set_bridge` to another origin unbinds it.
- **Nothing outside without the owner.** `set_bridge` is the network grant. A manifest names public https names only. A
  server on this machine counts only when the owner set it. The caller is the guard of the MCP sign-in: one name
  resolution, pinned, no redirect, no proxy.
- **One webhook check in the repository.** The gateway's constant-time HMAC runs for one endpoint and one request and
  keeps neither. The signed text is `<timestamp>.<body>` when the sender sends a timestamp, else the body, which then
  has to be a JSON object. A delivery that was accepted is remembered only after the thread took it.
- **A webhook speaks for nobody.** Its text reaches the thread in the frame for outside data, as a run of its own that
  no rule counts as a person's. Managing an app from such a run asks with a card, also in full access.
- **One owner.** Bots of the owner and agents of the owner have the same rights (CTRL-1). A thread whose lineage the
  owner does not own is outside, also when it is a bot's.
- **Window events are not part of the mobile contract.** `goat_apps.changed` and `goat_apps.window` go only to the
  windows of this machine, as a type of their own.

## Active Branches/SHAs

| Branch | Owner | Scope | Tip |
|---|---|---|---|
| `feat/goat-apps-wave2-ctrl-bridge-core` | Wave 2-Core | this entry | in work |

## Verification Proofs

NOT RUN: everything, the work has just started.

## Open Gaps

1. The pull request will be over the 500-line limit, as Wave 1 was.
2. The hosted web has no route to any request of apps over Pen. It was so in Wave 1.
3. The web client does not know `goat_apps.window` yet, so an agent that opens an app asks a window that does not
   answer. An app that declares `ui.sidebar` is written into the client's own frame page. That page's policy and lockdown
   come first, so there the allowlist, WebAssembly and `fetch` of bundle files do not work.
4. A server elsewhere reaches the webhook route only through a tunnel that keeps the local Host name. The isolated
   listener and the Pen relay serve `/v1/hooks` only.
5. MCP servers that speak only revision 2026-07-28, which has no `initialize`, are refused.
6. A server can hand a secret it was given back in pieces. Scrubbing covers whole values only.
