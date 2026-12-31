# Compact iOS reports and cross-thread messages

## Goal and audit

On `goat2_report-row-ios`, keep a report or delivery near 58pt at standard size.
At `fdf5020d277546f37dc11bd88f3a2c9fbf56e843`,
`apps/mobile-ios/Sources/Features/Threads/Detail/ThreadInternalDeliveryViews.swift:95-186,526-612`
placed a preview button below a 44pt header. The disclosure was only 32pt wide.
The handoff reported 88pt and 74pt in macOS SwiftUI at 360pt. The draft reassigned title taps
to expansion and grew the file, so it required revision.

GOAT 1 at `916b5ccc1b2b6d4ecd991ab1573172bab8fb1cc4`,
`apps/server/src/remoteReports/reportFrame.ts:23-30,80-87`, preserves the machine,
status, GOAT observation and quoted body. The iOS parser and thread index already handle
those fields. This change keeps their behavior and uses native SwiftUI geometry.

## Decisions

- Keep one quiet surface, a status dot with text, or the message glyph and time.
  The first line leads with the title. A second line pairs the machine with the preview.
  Both actions have separate 44pt targets. Title taps open the source and preview taps expand.
- Preserve localized open and disclosure actions, the complete expanded body, attachments,
  observed status and folded state. Stack content for accessibility and respect Reduce Motion.
- Exercise the parser with an isolated Replay seed using actual seeded thread IDs.
  At the baseline, `scripts/lib/mobile-e2e/fixtures.ts:76-86` puts instructions first,
  while `crates/goat2-client-core/src/internal_delivery/remote_reports.rs:418-423`
  expects the opening tag first. Keep this fixture adjustment out of the product.

At the baseline, `ThreadInternalDeliveryParser.swift:160-165,283-288` keeps a failed
workspace preparation reason in the body and sets the status independently.
`ThreadInternalDeliveryViews.swift:385-425,450-471,526-528,613-615` keeps the status
in the header and VoiceOver while expansion adds the report. This path stays separate.

## Verification

The baseline DevCutover Debug simulator build succeeded. Both Debug client libraries
passed the prelink check with 3,006 exported UniFFI functions and local SQLite symbols.
The simulator and macOS slices matched after syncing. No device or release build was needed.

NOT RUN: Candidate build, Swift tests, paired evidence, independent review and Stage 1 gates pending.
