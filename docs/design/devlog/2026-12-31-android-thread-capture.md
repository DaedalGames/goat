# Android thread capture and report attachments

## Scope and plan

Base `bb7743ebc17a5aca5dfbb3517fb565afcf903f06`. The owner reported a crash when taking a screenshot
in an active chat and a file tile below a folded report. The image establishes the tile. No exception
trace came with the report.

| Boundary | Observation at the base | Verification |
|---|---|---|
| Host | `crates/goat2-host-mcp-dispatch/src/mcp/remote_dispatch/deliver_report.rs:196` delivers the report to the receiving agent. | Preserve files, history and agent access. |
| Core | `crates/goat2-client-core/src/internal_delivery.rs:450` classifies the frame. The parser returns reports and outside text. | Run the Rust client suite and exercise its Android bindings. |
| Clients | `apps/mobile-ios/Sources/Features/Threads/Detail/ThreadMessageComponents.swift:288` and `apps/web/src/components/chat/TimelineUserMessageRow.tsx:132` render the report alone. Android adds a separate strip in `ThreadInternalDeliveryViews.kt:141`. | Exercise a report between a real upload and a delivered file in the Android feed. |
| Platform | `apps/mobile-android/gradle/libs.versions.toml:4` selects Compose UI 1.7.6. The thread uses a reversed list and nested scrolling. | Exercise Android capture search and image requests separately during changes to the feed. Check normal rendering in both themes. |

GOAT 1 `bd37d35b333b06b79ef3de8c69716730300e1510` frames reports as text in
`apps/server/src/remoteReports/reportFrame.ts:80–87`. Ordinary attachments in
`apps/mobile/src/features/threads/ThreadFeed.tsx:1105` remain visible. That client's list at
lines 3089–3096 uses React Native, with no Compose capture implementation to lift.
