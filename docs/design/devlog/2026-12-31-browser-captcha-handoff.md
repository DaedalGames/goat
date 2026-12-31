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
  and follow-up together. The proof is removed before ordinary answer handling. The follow-up asks for a new
  observation without repeating the refused operation. The review below covers its source.

### Boundaries of this change

- The browser router keeps the hold independently of the current run. Chrome still detaches idle debuggers at
  turn end. The router refuses another claim of the held tab. A person's Done can request only an observation
  through the existing route. Agent calls still pass the normal Chrome authorizer.
- Desktop tabs borrowed from a person have a separate claim. The release operation in
  `crates/goat2-contracts/src/screen_relay/request.rs` has one sequence cutoff for the whole thread.
  `apps/desktop/src/preview/automation/AutomationPersonTabs.ts` releases all claims through it.
  The router excludes borrowed tabs from CAPTCHA cards. The existing turn cleanup stays intact.
- The screen cell opens cards in `screen.run`. Code Mode can also send tab calls. A current hold blocks those
  actions at the router. The separate cell runner in `crates/goat2-host-mcp/src/mcp/code_run.rs` does not
  open a card for an initial refusal in Code Mode.

### Verification before review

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
  - Three external tab tests expected input to be sent. The fake transport gave no explicit clear answer.
    The review below covers the fixture fix.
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

### Review of the lease on 2026-12-31

The review started at `41399dfc4ecd762d71a8dfc48ae1932886534586`. The comparison base for this stack is
`d71827635f8eedbc759b5b6719bf84e53e348903`.

- `cc7b16354b` uses the installed Chrome authorizer at refusal. Only owner provenance for the same run
  can produce a user follow-up. A missing decision, a delegation or any other source gives a system follow-up.
- The observation in `crates/goat2-host-screen/src/direct_cdp/ops.rs` supplies a weak reference to the
  browser that answered. The proof checks the live tab, generation, lifecycle and active control after the
  read and again in the actor. A human controller alone can remain after release.
- The router remembers the returned tab reference of each successful built-in claim, including a selection
  by mention that Desktop turns into a claim. It excludes those Desktop tabs and CLI engines from holds.
  The ordinary refusal still reports `auth_wall` and `needsHuman`. Other tabs in the thread remain eligible.
- A lease expires before it can block a claim. The Chrome subscription starts with the hold. The relay
  gives the watcher the open tabs and a subscription under one lock. A missing or replaced tab ends the card.
- Before the fixes, the attached Chrome test accepted both a human takeover and a removal after the clear
  read. The CLI and borrowed Desktop tests both acquired holds. The closed and replaced tab checks both
  stayed pending, and the expired claim was blocked. The focused run on `cc7b16354b` passed all 25
  CAPTCHA and external-tab cases. The three original external-tab failures reproduced before `617e2c212d`.
  `0590a146f6` groups the fake replies by script so the probe precedes field collection.
- `33072bc5b2` releases leases for the resolution lines returned by a successful append. Both Stop and
  interrupted run completion use this path. `538cad2de3` uses the verified source for the wake.
- With the screen changes and the original actor, both MCP tests failed. The system run in
  `crates/goat2-host-mcp-dispatch/src/core/mcp_ops/handoffs.rs:610` woke as User. At line 618 the
  test injected a failed log sync during Stop. The thread fenced and the original card could no longer
  obtain a read because its lease had already been removed.
- On `538cad2de3` I removed each screen fix separately and ran the affected test with
  `cargo test --locked --lib -p goat2-host-screen --features goat2-host-kit/test-support`.
  The test in `crates/goat2-host-screen/src/direct_cdp/ops_observe_tests.rs:841` accepted a takeover
  and a removal without the live check. Without the engine filter it admitted a CLI hold.
  The test in `crates/goat2-host-screen/src/screen/handoff_lease.rs:422` admitted a borrowed tab without
  the Desktop exclusion and still blocked the expired claim without expiry pruning. Without the relay
  snapshot check that test missed a closed tab and `crates/goat2-host-screen/src/screen/tabs/tests.rs:5790`
  missed a newer generation. All changes were restored before the full run.

#### Final checks on code commit `538cad2de3`

- `RUST_TEST_THREADS=4 cargo test --locked --lib -p goat2-host-screen -p goat2-host-core -p goat2-host-mcp-dispatch --features goat2-host-kit/test-support --no-fail-fast`
  ended with status 101. Core passed 854 with three ignored. MCP passed 962 with one ignored, including
  both wake sources and the failed Stop sync. Screen passed 1,418 with one ignored. The two failures
  were the known `a_selector_does_not_reach_into_a_frame_an_observation_withholds` and
  `a_real_headless_page_draws_webgl_and_webgl2`. Both failed again in a serial rerun of those two tests.
  The closed-shadow and screenshot pixel tests passed. The final focused screen run passed all 25 cases.
- `node scripts/check-discipline.ts d71827635f8eedbc759b5b6719bf84e53e348903` reported zero findings.
  Net changes were +498 production lines, −14 test lines and −1 line in host-core.
  `node scripts/check-ratchets.ts` passed after grouping the fake replies. The checked files passed rustfmt
  and the diff passed the whitespace check.
- NOT RUN: the workspace suite and packaged app. Machine preflight reported missing kache, wrapper and
  OpenSSL development files. The scoped library suites built in the existing worktree target.
- NOT RUN: a live attached Chrome session, real phone or Desktop UI. The tests used local fixtures,
  the production transport event handler and the phone command path. No new live vendor checks were run.

### Who may choose Done, and a page that changes during the look

Code commit `88b15662f7556c8b78e16ab853f6fb2fd429ef63`, compared with goat2 at
`24877dd4b5f1a7957df2e0a37dbdac12c05f6e8c`, which already holds the detection change.

- Done on a CAPTCHA card is taken only from the app window of this computer and from a phone paired with this host.
  A browser that is only signed in to the account, a temporary web session and a browser that holds the token are
  refused in `crates/goat2-host-ws/src/ws/connection.rs` before the command runs. All of them can still dismiss the card.
  The rule matches the exact id prefix of these cards, so no other request is affected.
- The look for a CAPTCHA waits for the page. It ran after the last check that the page is still the same document, so a
  document that took over during the look could get the key press. In `crates/goat2-host-screen/src/direct_cdp/ops.rs` the
  document is now compared after the look. That check covers the ops that send input.
- Proof: `only_this_window_and_a_paired_phone_finish_a_captcha_card` fails without the refusal of an account browser and
  without the refusal of a token browser. `a_document_that_takes_over_during_the_captcha_look_gets_no_input` fails with
  the old order, where the key press was sent.
- Library suites with `--features goat2-host-kit/test-support`: host-ws 854 passed and one ignored, host-core 854 passed
  and three ignored, host-mcp-dispatch 962 passed and one ignored. Screen passed 1,424 with one ignored and failed the two
  known selector and WebGL cases.
- host-mcp passed 625 with one ignored and one failure, `dns_resolution_failure_keeps_pending_revocation_for_retry`. The
  resolver of the test machine answers `.invalid` names with an address, and the test needs that lookup to fail.
- After these suites a test-only commit gave the repeated values of `direct_cdp/contract_tests.rs` one name each, with every
  case and assertion kept. All 11 tests of that file passed again.
- Discipline reported zero findings and the ratchets passed.
- Desktop screen and preview automation tests: 344 passed and two failed. `AutomationSecretFence.test.ts` uses syntax that
  Node 22 on the test machine cannot parse, and the repository asks for Node 26. `AutomationFailedOpen.test.ts` failed its
  known case. Type check, build and the boot bundle test passed. The browser-core package passed 149.
- Left for a following change: a hold for Desktop tabs borrowed from a person, and a card for the first refusal in Code Mode.
- NOT RUN: the workspace suite, the packaged app, a real paired phone and an attached Chrome session.

### Second review on 2026-12-31

The review of `d6610746a94b4d49eee0200ca22eb1b260b5642d` failed with two blocking findings. Both were right. The fixes are in
`9df2cf5d955708c111408f45ae01375f613bf0ef`, and `1bd88c7f4caec9a8e94582232b43da4b9ac07fec` only shortens tests.

- The page is read once more between the document check and the input, so another document could still get an untargeted
  key. The document an op was admitted for now travels with it to `direct_cdp/ops_input/dispatch.rs`, and the first input goes
  out only while the tab still shows it. The answer is `unpainted_tab` with nothing sent. Paste and set value keep an unknown
  outcome, because they may have changed the page before. Later inputs of an op are not compared, because the first one may
  bring up another page.
- A timed click that waits for its element while a new page loads is refused now. Before, it could land on a page that was
  not checked for a CAPTCHA. The agent looks again and repeats it.
- The ref of a tab stays the same when it shows another page. Done now keeps the document and surface generation of the page
  that was read and compares both after the read and in the actor. A changed page asks the person to choose Done again.
- The read for Done no longer clears the note that the agent still has to look at the page itself. The stricter checks for a
  person's control apply to that read only, and an ordinary observation behaves as it did before this change.
- A tab that took the place of a held one gets a card only when a CAPTCHA was seen in it.
- Limit: the Desktop engine does not report a page generation with its answer. A page that changes there in the moment
  between the read and the actor is not noticed. The look before the agent's next action still finds a CAPTCHA.
- Proof: each of these fixes was taken out in turn and its test failed, in
  `a_document_that_takes_over_before_the_first_input_gets_none`,
  `captcha_done_rechecks_attached_chrome_after_the_read` and
  `captcha_claim_expires_and_a_closed_tab_ends_the_card_before_the_watcher_runs`. The matching change in
  `direct_cdp/port.rs` has no test of its own.
- Library suites: host-core 854 passed and three ignored, host-mcp-dispatch 962 passed and one ignored, host-ws 854 passed and
  one ignored. Screen passed 1,423 with one ignored and three failures, the two known ones and
  `closed_shadow_controls_take_select_select_text_and_checked`. That test passes alone and fails now and then when many browsers
  run. With only the direct_cdp tests it failed in two of three runs on the reviewed version and in two of two on this one.
- Net changes are +587 production lines, −2 test lines and −1 line in host-core. The production count is above the advisory 500.
- NOT RUN again: the Desktop and browser-core suites, because no TypeScript or page script changed after they ran.

### Third review on 2026-12-31

The review of `f29e807741789924c6eda3e255043a7946e29845` failed. It confirmed the check behind Done and found that the guard for a
changed page covered inputs only. The code below replaces that guard and the two notes on it above. Code and tests are at
`4ae697a71c15479f4ed813670260f0fe52a91175`.

- The guard now sits in `crates/goat2-host-screen/src/direct_cdp/tab.rs`, where every browser call of an op passes. From the
  moment an op was admitted until its first input, no call reaches another document. This includes scripts that select, set or
  paste, scrolling, and upload, which was not covered before.
- An input whose browser session is gone is not sent again to the new session. The outcome is unknown and the agent looks again.
- Nothing sent is claimed only for a click, hover, key, text or scroll without an element, because these only read before their
  input. Any other op may have scrolled the page or moved the focus, so its outcome stays unknown.
- An upload button is no longer clicked when its page navigated just before. The answer is `field_mismatch`.
- Evaluate is not covered, because its script may run for as long as the page takes to change. The limit about a challenge that
  appears between the look and the action still holds for it.
- Left for the following change: on Desktop the read for Done still counts as the look the agent owes. For Chrome the host keeps
  that note, and the extension is told of a look. The look for a CAPTCHA before each action does not depend on either.
- Proof: `a_document_that_takes_over_before_an_op_acts_gets_nothing` runs nine cases and accepts no call at all after the page
  changed. It fails without the guard and without the upload admission. `an_input_is_not_sent_again_to_a_new_session` fails when
  the second send is back.
- Library suites: host-core 854 passed and three ignored, host-mcp-dispatch 961 passed and one ignored, host-ws 854 passed and
  one ignored. Screen passed 1,424 with one ignored and failed the two known cases and the closed-shadow case that fails now and
  then. The run before it passed that case and had only the two known failures.
- Two handoff tests became one that runs the same three cases.
- Net changes are +596 production lines, −16 test lines and −1 line in host-core. The production count is above the advisory 500.

### Fourth review on 2026-12-31

The review of `34c8fed9777242db08f3a91b35d85611719882c7` failed with two gaps in the new guard. The fix is
`b171c1e22b99b64a6c4461de6625214f54577407`.

- A tab that got a new browser session keeps its document number. Only its surface generation moves, so a scroll whose first read
  lost the session could still go to the recovered tab. The guard compares both numbers now, taken at the start of the op.
- An event could bring up another page between the comparison and the moment the call was queued. Both now happen under the state
  lock, like the parts of an upload.
- Proof: `an_input_does_not_follow_the_tab_to_a_new_session` fails when the lock is released before the call is queued, and when the
  second send is back. The page is compared in two places. With the document number alone in one of them the other still stops
  the scroll. With it in both the scroll is sent and the test fails.
- The exact refusal and the check that no input was sent are back in `a_document_that_takes_over_before_an_op_acts_gets_nothing`.
- Not changed: the parts of one upload compare the page once for each batch. They go to an object of the original document, so they
  cannot reach another one.
- Library suites: the same results as after the third review. Screen passed 1,424 with one ignored and failed the two known cases
  and the closed-shadow case that fails now and then.
- Net changes are +610 production lines, −3 test lines and −1 line in host-core. The production count is above the advisory 500.

#### On goat2 at `29d3ebe39d765ead5e026620988d20cc54be5696`

Merged as `e0ba69cfd5f7beff92c69fe798f0c36e2a287b6f` without conflicts. Both sides had changed `core/actor/resolve.rs`,
`core/commands/execute_4_5.rs` and `ws/connection.rs`.

- goat2 now remembers which answers are the owner's own words. It does so before the proof of Done is taken out of the answer, so
  Done does not count as such words. After a CAPTCHA the agent may therefore be asked for an app approval again.
- The new GOAT Apps code has no way to answer a card.
- Library suites on the merge: host-core 854 passed and three ignored, host-mcp-dispatch 962 passed and one ignored, host-ws 859
  passed and one ignored. Screen passed 1,429 with one ignored and the same three failures as above.
