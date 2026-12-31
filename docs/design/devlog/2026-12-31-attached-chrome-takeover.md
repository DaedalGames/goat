# Attached Chrome: noticing a person who takes over

## Goal
A person who starts to use a tab GOAT drives gets it at once, wherever they act. Builds on
[the lifecycle repairs](./2026-12-31-attached-chrome-lifecycle.md). The code is in
`apps/chrome-extension/src/takeoverGuards.ts`.

## Decisions
- Every frame has its own listener in GOAT's isolated world, also a frame of another site in its own process, an empty one
  and one whose document was written by a script. Before, a press or key inside a frame was never noticed.
- A frame does not know what the agent sent, so the extension tells the two apart: one press or key of the kind the agent
  sent counts as its own, for one second at most.
- After 30 idle seconds the debugger is let go, and the page's listeners stay behind. They leave a mark, and the next
  attachment reads it before any command runs. A turn that ended forgets the mark, because the tab is the person's then.
- In a popup window scrolling counts as well. Such a window shows one thing, often a consent or a payment, and reading it is
  part of deciding. In other windows scrolling still leaves the tab with the agent.
- The tabs a person has are also kept in `storage.local`, because an update empties `storage.session`. Tab ids last as
  long as the browser runs, so the kept ones are dropped when the browser starts.
- An attachment that took more than ten seconds of wall time is let go again: the computer slept meanwhile.
- No picture is taken or handed over once a person has the tab.

## Verification
Built on [#8085](https://github.com/goat-si/goat/pull/8085). Each part was switched off once, and a test failed each time
(29 of 29). In Chrome for Testing 159 through the real broker a probe compared both versions. Before, a press and a key in
a frame (same site and another site), a press while the tab was released, and scrolling in a popup went unnoticed. After,
each gave the tab to the person, and the agent's own press and scrolling did not. The frame and popup cases are part of
suite 7. The idle case waits 31 seconds and is covered with a fake clock instead.
- NOT RUN: a real update of the extension, a computer that sleeps during an attachment, Windows and Linux.

## Open gaps
1. In the second after the agent pressed on the page, one press of the person in a frame counts as the agent's. The next one
   does not.
2. What the person does with the browser itself while the tab is released, such as typing an address, leaves no mark.
3. A worker that Chrome stops while a tab is released forgets that it was in the middle of a turn.
4. An update still waits for as long as a person has a tab.
