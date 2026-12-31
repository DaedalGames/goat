# W4-C: the phones ask for a moving picture of a browser tab

## Goal

The full view of a browser tab on iOS and Android follows the screencast of the host (`2026-12-31-browser-live-screencast.md`) and shows WebP
as well as JPEG.

## Baseline & Audit Evidence

Base `ebfcb0ba2d`, read from the code.

- iOS asked for 960 pixels every 200 ms, Android for the default. Neither sent a `frameCap`, so no host would ever send them a screencast.
- Both phones already decode by the bytes of a picture and not by its MIME type. The image decoders of iOS 14 and of Android read WebP.
- Android started to decode anew with every picture and dropped the one it was working on. When pictures come faster than one is decoded,
  the view stands still.
- The Android card in a thread and the full view used one subscription name for the same tab.

## Decisions

- Only the full view of a browser tab sends `frameCap.maxFps` 60. The cards in a thread and the view of a desktop ask as before.
- Width and interval stay as they were. A host without the screencast answers with the same polled JPEG as today, also when a screencast
  stops.
- Android decodes one picture to its end and then takes the newest. iOS keeps one waiting picture for a fast stream, where it keeps eight
  for a slow one. A slow phone skips pictures and does not fall behind.
- On Android the full view has a subscription name of its own, so the card can neither slow it down nor end it.
- An Android view hears that a connection is gone only for the connection that carries its stream. For a computer behind a hub that is the hub.

## Review

GPT-6.3 Astra at `7c487d10be`, round 1: NO-GO for one finding. On Android the view went blank when any other machine disconnected, because its
listener did not say which connection it belongs to. The polled picture came back by itself. A screencast does not send a page at rest
again, so the view would have stayed blank. Fixed, with a case of two machines that fails without the fix.

Also fixed: a picture of the tab before could show for a moment after a change of tabs, from a decode or a frame still on its way.

Round 2 at `081622924c`: NO-GO for one finding. When a machine came back, the view subscribed again and the replay of the core repeated that
subscription under a second id. Closing the view ended one of the two. The race is on `goat2` too, with a slow stream. The replay leaves
this topic out now, because no listener knows the id it would give. The case of two machines goes on with a reconnect, and fails without
the fix with one stream still running.

Round 3 at `db1b94e416`: GO, with the takeover below named as open.

The design audit of #8124 asked for that one before landing. When a second socket takes the place of the first without a break, the machine
never shows as away. The host ends the stream with the older socket, and the view kept its last picture. `goat2` sent the request again,
but under an id that no listener knew, so the picture stood still there too. A takeover now tells the live pictures of that connection that
they are cut off, and a view that hears so asks for its stream again at once. In a real disconnect that request finds no socket, and the
view waits for its machine as before. The picture is gone for a moment, and control has to be taken again.

## Verification Proofs

Linux x86_64.

- Android, preview debug, with the Rust library: `testPreviewDebugRustListUnitTest` 712 passed.
- Without it: `testPreviewDebugUnitTest` 4,582 run, 22 skipped, 0 failed, and `testPreviewDebugComposeUnitTest` 547 passed.
- A WebP picture shows in the full view, light and dark, rendered headless. The test for it is not committed.
- `check-discipline`, `check-ratchets` and `check-native-mobile-ratchets`: passed.

NOT RUN: iOS build and tests, because this machine has no Swift.
NOT RUN: a test that sends pictures faster than a phone decodes them. That the Android view stood still then is read from the code.
NOT RUN: a test of the change of tabs while a picture is on its way.
NOT RUN: the rate on a phone. The host part that lets a viewer follow the screencast is not in `goat2` yet.

## Open Gaps

- A moving page can take up to 6 MB a second, the limit of the host. The phones ask for the same rate on mobile data.
- Android makes a new bitmap for every picture.
- A socket that is replaced in the moment between the request for a stream and its listener is not heard of. The view then has no picture
  until its tab or machine changes. Read from the code.
