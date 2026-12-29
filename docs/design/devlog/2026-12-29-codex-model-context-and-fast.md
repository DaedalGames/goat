# Codex 0.180.0 Model Context Window Fallback & Priority Fast-Mode Detection

## Goal
Fix confirmed live-probe drift on `codex 0.180.0` so that:
1. Codex models whose `model/list` entries omit `contextWindow` fall back cleanly to per-slug `context_window` (and `auto_compact_token_limit` when `context_window` is absent/invalid) from `models_cache.json`, enforcing positive safe wire integer bounds (`1..=MAX_SAFE_WIRE_INTEGER`) and degrading gracefully when the cache is missing or corrupt.
2. Fast-capable models advertising `serviceTiers: [{ id: "priority" }]` and/or `additionalSpeedTiers: ["fast" | "ultrafast"]` report `supportsFastMode: true` in Rust (`goat2-engine-codex`) and `hasFast: true` in TypeScript (`@goat2/client`).

## Baseline & Audit Evidence
- Baseline commit: `fe74019ce3b39a95588a15278011a2475d2458b3` (`origin/goat2`, 2026-12-29).
- Observed in pinned schema `crates/goat2-engine-codex/schema/codex-0.180.0/v2/ModelListResponse.json:49-167`: `Model` defines `serviceTiers` and `additionalSpeedTiers`, and omits `contextWindow`.
- Observed in `crates/goat2-engine-codex/src/probe/models.rs:286-298`: `cache_fetched_at_ms` reads `models_cache.json` solely for `fetched_at` and discards per-model `context_window` and `auto_compact_token_limit`.
- Observed in `crates/goat2-engine-codex/src/probe/models.rs:439-509` and `602-605`: when `serviceTiers` is non-empty (live `codex 0.180.0` returns `[{ id: "priority", name: "Fast", ... }]`), `tiers` only stores `serviceTiers` ids and `supports_fast_mode` only checks `"fast"` / `"ultrafast"`, dropping `"priority"` and ignoring `additionalSpeedTiers: ["fast"]`.
- Observed in `crates/goat2-engine-codex/src/probe/models.rs:575-583`: `context_window_tokens` and `max_output_tokens` use `.or_else(...).and_then(Value::as_u64)`, which allows `0` or values above `MAX_SAFE_WIRE_INTEGER` and short-circuits on explicit JSON `null`.
- Observed in `packages/goat2-client/src/providerManifest.ts:293-305`: `summarizeModelCapabilities` only checks `serviceTier` option ids `"fast"` / `"ultrafast"`, missing `"priority"` and `additionalSpeedTiers`.

## Decisions
- **Work class / research gate:** C2 revertible fix with confirmed schema + live-cache root cause; no external facts needed beyond pinned `codex 0.180.0` schema and existing `models_cache.json` format.
- **Where to apply `models_cache.json` fallback:** Read `models_cache.json` once in `crates/goat2-engine-codex/src/probe.rs::discover` via `tokio::task::spawn_blocking` after `model_list` finishes (so ChatGPT catalog refresh has already settled and non-ChatGPT logins also benefit), guarded by non-empty `init.codex_home` and at least one model missing `context_window_tokens`. Bounded read (16 MiB cap) + per-entry tolerant decoding so corrupt/missing caches never fail probes.
- **Token limit precedence & bounds:** `model/list` (`contextWindow`, `contextWindowTokens`, `maxContextWindow`) wins when valid; otherwise fallback to `models_cache.json` per-slug `context_window`, then `auto_compact_token_limit`. All values validated to `1..=MAX_SAFE_WIRE_INTEGER`.
- **Fast-mode parity:** Treat `serviceTier` ids `"fast"`, `"ultrafast"`, `"priority"` (case-insensitive) and `additionalSpeedTiers` entries `"fast"`, `"ultrafast"` (case-insensitive) as fast-capable in both Rust (`probe/models.rs`) and TS (`providerManifest.ts`).

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `fix/codex-model-context-and-fast` | Codex model context & fast lane | `goat2-engine-codex` probe + `@goat2/client` `providerManifest` | In progress from `fe74019ce3b39a95588a15278011a2475d2458b3` (2026-12-29) |

## Verification Proofs
- Pending red-first test run, implementation, green verification, ratchets, and Opus 5.6 pre-PR review.
- `NOT RUN:` full workspace tests, live app E2E.

## Open Gaps
- Implement fixes, verify red -> green, run full required checks + Opus 5.6 review, push branch and open PR (Stage 1, do not merge).
