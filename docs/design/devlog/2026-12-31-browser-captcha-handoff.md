# CAPTCHAs in ordinary pages go to the person

GOAT knew a CAPTCHA only by the address of the page. One inside an ordinary page looked like any other button, so an agent
could click it.

## Rule

GOAT detects a challenge and hands it to the person. It never clicks, answers, avoids or waits out one.

## Decisions

- One page script (page-scripts/challenge_probe.js) looks for reCAPTCHA, hCaptcha, Cloudflare Turnstile and its full page,
  DataDome, PerimeterX and Arkose. Both engines run the same file in their isolated world.
- A challenge counts when a person can see it (30 by 30 pixels or more) and it is not answered yet. An invisible widget does
  not count, its open puzzle does. The script reads whether a token is there and never the token.
- A widget counts as answered only by a field that is surely its own. Turnstile puts the widget's id into its field, so a widget
  rendered by script is found by that field. The whole page is looked at, whatever its size.
- The engine looks right before each call that could act on the page. The host also remembers a refusal until the person
  hands the tab back or the request closes.
- While a challenge shows, click, typing, keys, paste, set value, select, drag, upload, evaluate, wait for function, route,
  clear storage, hover, scroll, text selection and emulation are refused as auth_wall with nothing sent. This holds for the
  whole page, also when the widget belongs to one form. Reading, leaving the page and saved logins and secrets stay possible.
- A page that cannot be looked at gets no such call either: an open dialog, open developer tools, a lost tab, or no answer in
  time (three seconds on Desktop). The dialog call itself still works, because it is how the page gets readable again.
- A checked click that did not take is tried once more. The engine looks again before that second click.
- Hover, scroll, text selection and emulation press nothing, but a challenge watches the pointer and the browser. They are
  refused on a page whose address is a challenge as well. On sign-in and payment pages they stay possible. Taking an emulation
  back is always allowed, because the host does it after every cell and otherwise could not clean up.
- An observation names the challenge as authWall, kind bot_challenge, like a page whose address is a challenge.
- The script is on the list of reads that the host declares to the Chrome extension, so an attached tab does not take it for
  an action.

## Limits

- A widget inside a closed shadow root or inside a frame of another site is not found, unless its container or its field names
  it. So a Turnstile widget rendered by script and set up without a field is missed.
- A Turnstile container set up without a field never counts as answered, so the refusal lasts until the page changes.
- A challenge that appears between the look and the action, or between the steps of one action, is not seen by that action.
- The note of a challenge is left out of an observation that would otherwise be too large. The refusal does not depend on it.
- A page can forge the signs of an answered widget. That stops the refusal for its own challenge.

## Checks

- a_challenge_is_named_and_nothing_that_could_act_on_the_page_is_sent runs the direct engine in real Chrome. It fails when the
  check before an action is taken out.
- ScreenTabChromium.test.ts shows the Desktop engine 21 pages in real Chrome, with the vendors' addresses blocked.
- The first review found an unreadable page taken for one without a challenge, a second click after the first brought up a
  challenge, a widget hidden by its neighbour's answer, and paste missing on Desktop. Each is fixed. Each fix except paste
  was taken out in turn, and a test failed every time. The paste test failed before its fix.
- Desktop: Chrome can give an element's old place right after the page moved, so a click there is refused as occluded with
  nothing sent. This is older than this change. The test uses the click's own timeoutMs.
- The second review found that a widget with an answer of its own could still cover for a neighbour without a field. A look at
  the real widgets then showed that Turnstile rendered by script was not found at all.
- The script was run beside the real Turnstile, hCaptcha and reCAPTCHA widgets with the vendors' test keys, in 10 setups and
  without any input. It was right in 9. It missed the Turnstile widget rendered by script without a field (see Limits).
- The third review found that the host used an old address for those four calls after a redirect, and that its own emulation
  reset was refused. Both are fixed.
- NOT RUN: DataDome, PerimeterX, Arkose and a full Cloudflare page as the vendors serve them, the packaged Desktop app and an
  attached Chrome tab.
- NOT RUN: the whole workspace Rust build and tests, because the machine lacks the OpenSSL headers.

## Handoff after a refusal

Base `df8f2552a85534f29b008d492ef3ace121cc1f9f`. The probe change in
`c5398ef7a2eaca7981d747903123bc34032b85e2` makes both engines say `false` for a clear page.
The host removes that field before presenting an observation. A missing answer cannot clear the hold.
`daff89e53bd112b16e0bd2e76b7f3fe785cb2e8d` shares the existing app grant command handling.
`574e8135586c30d4fc89457fc355441a1f6681e9` connects the hold, the card and Done.
`9800ee272d811a2764c60547bd1ba51a5db2cf9b` extends the wake test through turn cleanup.

- `crates/goat2-host-screen/src/screen/handoff_lease.rs` keeps the tab, thread, route and generation on the host.
  A new request gets a random id. An open card recovered on another host start cannot prove anything about a tab.
- `crates/goat2-host-mcp-dispatch/src/core/mcp_ops/handoffs.rs` writes the pending cards with the screen cell row.
  A catch in JavaScript cannot suppress the card. The fixed title contains no page text.
- The card uses the agent ask expiry timer. Dismissal, expiry and Stop do not send a follow-up. The 30 minutes
  match GOAT 1 at `916b5ccc1b2:apps/server/src/preview/PreviewHandoffs.ts:45`.
- The local app or paired phone requests one full observation. Both engines return the original tab as
  `value.ref`. Done requires that exact reference, an explicit clear answer and an address outside the challenge pages.
  Active person control prevents acceptance. A released headless tab may still have a human controller.
- `crates/goat2-host-core/src/core/actor/resolve.rs` consumes a one-use proof of that read and writes the answer
  and follow-up together. The proof is removed before ordinary answer handling. The fixed follow-up is a person
  input under `crates/goat2-host-mcp-dispatch/src/chrome_authorizer.rs`. It asks for a new observation, without
  repeating the refused operation.

### Boundaries of this change

- The browser router keeps the hold independently of the current run. Chrome still detaches idle debuggers at
  turn end. The router refuses another claim of the held tab. A person's Done can request only an observation
  through the existing route. Agent calls still pass the normal Chrome authorizer.
- Desktop tabs borrowed from a person have a separate claim. The release operation in
  `crates/goat2-contracts/src/screen_relay/request.rs` has one sequence cutoff for the whole thread.
  `apps/desktop/src/preview/automation/AutomationPersonTabs.ts` releases all claims through it.
  Keeping one borrowed tab across turns requires a per-tab exception in that protocol. This change leaves
  the other tabs' cleanup intact.
- The screen cell opens cards in `screen.run`. Code Mode can also send tab calls. A current hold blocks those
  actions at the router. The separate cell runner in `crates/goat2-host-mcp/src/mcp/code_run.rs` does not
  open a card for an initial refusal in Code Mode.

### Verification

- The screen test fails separately when the post-read lease comparison, person check, observation reference,
  takeover check or explicit clear check is removed. It also exercises cancellation during the read and a
  replacement while a read is outstanding.
- The MCP test catches the refusal inside a cell, verifies a single open card, rejects an internal command
  and a forged actor answer, and checks one wake after the phone accepts and the app tries again.
- Desktop screen, preview automation and boot bundle tests ran with Chrome. 348 passed and the two known failures
  were `AutomationFailedOpen.test.ts` and `AutomationSecretFence.test.ts`.
- The final screen test also changes the route alone. `cargo test --locked -p goat2-host-screen` had 1,412
  passes, six failures and one ignored test. The last screen test binary ran again after tightening the
  route and close checks. It had 1,411 passes, seven failures and one ignored test.
  - Both runs failed the known selector, closed-shadow and WebGL cases.
  - Three external tab tests expected input to be sent. The transport in
    `crates/goat2-host-screen/src/direct_cdp/external_tab_tests.rs:66-92` gives no explicit clear answer.
    It needs to return false for the probe before the general field handler. The file was outside the edit list.
  - The second run also hit the cell deadline in `screen/tabs/shot_browser_tests.rs:130` on cell 55.
    The isolated rerun timed out on the same cell. The first run passed it.
- `cargo test --locked -p goat2-host-core --lib --features goat2-host-kit/test-support` passed 854 tests with three
  ignored. The test support feature matched local dependencies. Both host libraries passed `cargo check`.
- The initial focused MCP test passed. The same MCP binary ran 960 tests successfully with one ignored
  and one failure at `crates/goat2-host-mcp-dispatch/src/core/context_screen_tests.rs:203`. The log length
  changed from three to five. The case passed in isolation.
- `node scripts/check-ratchets.ts` passed. `node scripts/check-discipline.ts df8f2552a8` found zero issues.
  The default comparison starts at `fdf5020d277546f37dc11bd88f3a2c9fbf56e843`, includes the preceding
  change and reports 704 production lines. Against the reviewed base the change adds 467 production lines,
  removes 11 test lines and reduces host-core by 11 lines.
- NOT RUN: rebuilding the final MCP test after the additional checks and turn-end simulation. A separate
  concurrent build under the worktree target pushed total build output above the lane budget. Its files were
  left alone. The application, a real paired phone, an attached Chrome session and a full host restart
  were not exercised. Restart rejection was tested with a fresh router.
