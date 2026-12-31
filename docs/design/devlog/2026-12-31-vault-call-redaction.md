# Vault calls in engine and host output

## Scope and audit

W1-E PR 3a starts on goat2 at fdf5020d2775. The landing prerequisites in #8053
(713402c0be8d) and #8100 (6d4c12e5fa) cover arguments that reach the timeline
before a value can be registered. PR 2c owns held answer storage and registration.
The baseline has no HeldSecret type.

Observed in source at that base, crates/goat2-host-core/src/core/actor/engine_events.rs:111,171
and crates/goat2-thread-store/src/blob.rs:57 already call the shared item sanitizer.
The detail merge in crates/goat2-host-ports/src/core/turn_item.rs:316 can restore engine input.
GOAT 1 at bd37d35b333b applies credential rules at apps/server/src/orchestration-v2/EventStore.ts:117
and projects typed input at apps/server/src/orchestration-v2/WireProjection.ts:223.
The new call identities have no v1 equivalent to lift.

## C4 plan

- Classify raw calls before bounding or projecting them. Remove all provider-controlled display
  fields for sensitive operations, including commands and approval text. Leave dispatch intact.
- Apply the rule on live rows, durable events, requests, parent routing and expanded details.
  Keep cell argument previews and in-memory retry state free of plaintext.
- Cover registered values in streams, metadata, logs and diagnostics, including split echoes.
  Keep secret buffers scoped to registrations and stream lifetimes. Preserve UTF-16 offsets.
- Run red-first store, host, MCP and redaction cases, then affected Rust tests, fmt, Clippy,
  discipline and ratchets. Review the final commit independently before Stage 1 delivery.
  No schema migration, permission change or new dependency.
