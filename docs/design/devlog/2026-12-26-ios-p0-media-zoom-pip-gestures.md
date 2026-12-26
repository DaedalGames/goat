# iOS P0 UX audit: media zoom, browser float, dictation, chart and terminal gestures, artifact machine name

## Goal

Fix six verified iOS P0 findings from the UX audit on `origin/goat2`:

- P0-07: every sent photo and generated image opened a viewer that could not zoom.
- P0-2 / P0-4: the browser float's close mark closed the tab on the computer, the float listed the person's own tabs, stacked
  several cards and showed an empty white card before the first frame.
- P0-03: dictation Cancel and Confirm touched (0 pt apart), so a small slip discarded a recording.
- P0-16: inline charts took every touch, so a vertical swipe that landed on a chart froze the transcript scroll.
- P0-17: the terminal's scroll pan took the left-edge swipe, so iOS swipe back did not work from a terminal.
- P0-12: the artifact viewer showed the raw machine id as its subtitle and in its version line.

## Baseline

Branch `fix/ios-media-zoom-pip-and-gestures` from `origin/goat2` 9ec4b97e2f. Findings were reported by the
coordinator's audit and re-read in code (inferred from reading code at 9ec4b97e2f):

- `ThreadMessageAttachmentsView.swift` and `ThreadMediaGenCardView.swift` opened `SentMediaGallery`, a
  paged `TabView` of `SentAttachmentContent` whose image was `resizable().scaledToFit()` only, with no share in the
  gallery. `SentAttachmentDestination.swift` drew the pushed attachment screen the same way.
- `RemoteBrowserThreadFloat.swift` showed one card per shown tab (person tabs included) and its close mark called
  `LiveBrowserFloatFeeder.close`, which called `service.closeTab`. `RemoteBrowserScreenView.swift` closed the active tab from the
  tabs menu with no confirmation and for any owner.
- `ComposerDictationControl.swift` laid Cancel and Confirm in `HStack(spacing: 0)` with the same icon tint.
- `NativeChartCardView.swift`, `+Plots.swift` and `+Scatter.swift` used `.gesture(DragGesture(minimumDistance: 0))`.
- `GoatTerminalCoreView.swift`'s `scrollPanGesture` had no delegate.
- `GoatBotRouteScreen.swift` passed `artifact.machineLabel`, which `GoatBotPageProjection+Helpers.swift` filled with
  the machine id when the payload had no label.

## Decisions

- P0-07 reuses `ThreadMediaViewer` (pinch, double tap, pan while zoomed, swipe down to close, paging, Copy image and Save
  or share). Sent images become `.deferred` items read through the same byte cache as the thumbnail
  (`ThreadToolImageMedia.attachmentSource`, shared with tool screenshots). The zoom gestures moved out of the private
  `ThreadZoomableImage` into `ThreadZoomableContent`, which the pushed attachment screen now uses too; at 1x its drag is
  masked off so swipe back still works. `SentMediaGallery` stays for documents.
- P0-2 / P0-4: the float's mark hides the preview on this phone. Hidden tabs are kept per thread for the app session in
  `RemoteBrowserFloatDismissals`, so reopening the thread does not bring them back. The float lists agent tabs only,
  shows one card with a "+N" badge, and streams frames only for that card. Before the first frame the card shows a recessed
  fill with a globe (lock when curtained). Close tab in the live view is offered only for agent tabs, asks in a
  confirmation dialog, and `closeTab` refuses a non-agent tab.
- P0-03: 12 pt between the two 44 pt touch areas; Cancel is a muted mark and Confirm a filled ink disc.
- P0-16: charts select on tap and on a drag that starts sideways. On iOS the drag is a UIKit pan whose
  `gestureRecognizerShouldBegin` refuses vertical movement (the same approach as `MediaDismissPanGesture`); the donut
  selects on tap only.
- P0-17: `scrollPanGesture` refuses to begin when the touch started within 24 pt of the leading window edge (trailing
  edge in right-to-left layouts).
- P0-12: the route screen passes the resolved machine's name; the payload decoder no longer uses the machine id as a label,
  and the version line drops the machine part when the label is empty.

## Verification

Filled in at the end of the cycle (see below).
