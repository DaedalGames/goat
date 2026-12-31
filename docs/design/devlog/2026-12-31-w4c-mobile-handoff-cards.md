# W4-C: solve a step in the agent's browser from the thread card

## Goal

An agent that meets a captcha, a sign-in, a code or a payment asks the person. On a phone the card in the thread says which of these it is, opens
the agent's browser tab, and a button there tells the agent to go on.

## Baseline & Audit Evidence

Base `fdf5020d27`, read from the code.

- The host already sends why it needs a person (`HandoffNeed` in `crates/goat2-contracts/src/handoff_request.rs`) and the tab. The phones dropped both.
- The card could take the step over, but the person had to find the browser tab, come back and confirm on the card.
- On Android a thread's card is built from the inbox item, so the reason and the tab have to go through the inbox models.

## Decisions

- One pull request for Android and one for iOS. Together they are over 500 net lines, most of them texts in nine languages.
- "Solve in Browser" takes the step over and opens the tab at once. The tab can be seen before the machine has answered. "Done, Resume Agent" waits
  for that answer, because the machine takes no completion of a step that nobody took over.
- "Done, Resume Agent" gives back control of the browser and completes the same request as the button on the card. The view closes when the machine
  has accepted it. If it refuses, the view stays open and says why.
- A route carries plain data only, so the card leaves the step in `RemoteBrowserHandoffs` for the view it opens. It is taken once, and only by a view
  of the same thread. A view that is opened in another way has no such button.
- When the system ends the app in the background, the view comes back without the button. The card in the thread still has its own.
- The cards of the inbox stay as they are. That is a pull request of its own.

## Verification Proofs

Linux x86_64, at `d70fdbb369`.

- With the Rust library: `testPreviewDebugRustListUnitTest` 712 passed.
- Without it: `testPreviewDebugUnitTest` 4,582 run, 22 skipped, 0 failed, and `testPreviewDebugComposeUnitTest` 547 passed.
- Tests: the reason and the tab from the message of the host to the inbox item and to the card, the button on the card, and "Done, Resume Agent" with
  a refusal that stays and an acceptance that closes.
- `check-discipline`, `check-ratchets`, `check-native-mobile-ratchets` and `check-surface-parity`: passed.

NOT RUN: a real phone or an emulator with a live host. The captures are rendered headless.
NOT RUN: a test of the way from the button on the card through the navigation to the view. Its parts are tested one by one.

## Open Gaps

- iOS follows in its own pull request.
