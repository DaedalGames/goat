# Attached Chrome: lifecycle repairs

## Goal
GOAT acts on the page it looked at, reports nothing about pages a person visited, and leaves no tab, pause or update
behind when a connection or the debugger is lost. Builds on [the method list](./2026-12-31-attached-chrome-allowlist.md).

## Decisions
- The broker stamps input and uploads with the loader id of the main document it saw last. The extension refuses what
  starts an input when its own id differs (`stale_generation`, nothing sent). A release, a key coming up and a cancelled
  drag pass on any page. This covers the time a command is on its way. The ids belong to one connection, and an unknown id
  on either side never refuses.
- A screenshot that a navigation overtook is refused, and does not end the wait for a new look.
- `Page.getNavigationHistory` answers ids and addresses, without titles and typed addresses.
- `Page.bringToFront` changes nothing. The tab a person looks at stays in front. The activation code is deleted.
- A command may say who acts. For the agent, the extension refuses copy, cut and paste keys and middle clicks. The host
  does not say so yet, so nothing changes until it does. Otherwise a person using live view would lose these keys.
- A host that goes away, also one that stops while the port stays open, closes the tab it was just opening. A tab the
  person went to stays.
- An update waits for running commands, attached tabs, tabs being opened and tabs a person has. The wait survives a restart
  of the worker.
- Grouping and closing a tab is tried once more after 300 ms while a person drags it.
- After two losses of the debugger within ten seconds a third one is not undone. The next command takes the tab back. The
  host is not told, because it would wait for a reattach that does not come. An attempt overtaken by a newer loss ends
  quietly. Before, it could record that the person had taken the tab.

## Verification
Each repair was switched off once, and a test failed each time (20 of 20). Chrome for Testing 159 through the real broker:
9 of 9 suites. Exact commands are in the pull request.

## Open gaps
1. The host turns both refusals into "unknown" for input and "unavailable" for a screenshot. A mapping to a plain refusal and
   a retry follows in its own pull request.
2. The host does not name the actor yet, so the clipboard rule is off.
3. A tab left paused holds an update back for as long as it stays paused.
4. Chrome may show a prerendered page without a navigation event. Its document is then not noticed.
