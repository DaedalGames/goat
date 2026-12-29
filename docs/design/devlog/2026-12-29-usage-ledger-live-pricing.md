# Usage Ledger Live Pinned Pricing Alignment

## Goal
Align the pinned offline model pricing table in `crates/goat2-host-engines/src/providers/usage_ledger/pricing.rs` with live-verified first-party rates (`models.dev/api.json`, matching live `opencode models --verbose` and `devin models` / `muse 1.5.5`), fixing drifted rates (up to 25x off), adding active models not covered by `pricing_fallback.rs`, preventing prefix-suffix mispricing of distinct tiers (`-contributor`, `-free`, `-cyber`), and ensuring existing SQLite rollups and cached wire snapshots automatically re-price when pinned rates change — while keeping every modified/new prod `.rs` file <= 1,000 lines.

## Baseline & Audit Evidence
- Baseline commit: `fe74019ce3b39a95588a15278011a2475d2458b3` (`origin/goat2`), audited 2026-12-29.
- Observed now (`wc -l`, `rg`, `read_file` on `fe74019ce3b39a95588a15278011a2475d2458b3`):
  - `crates/goat2-host-engines/src/providers/usage_ledger/pricing.rs` is 980 lines (inline `#[cfg(test)] mod tests` occupies lines 644–976; `pricing_claude_5_6_tests.rs` is already externalized via `#[path = "..."]`).
  - `crates/goat2-host-engines/src/providers/usage_ledger/pricing_catalog.rs` is 1,290 lines (lines 694–970 LiteLLM parser, lines 1121–1290 inline `#[cfg(test)] mod tests`).
  - `ModelPricing` (`pricing.rs:41-50`) is a flat `Copy` struct with no `context_tiers` field; `pricing_catalog.rs:153-167` sets `context_tiers: Vec::new()` when converting `&ModelPricing`.
  - `pricing_auto_refresh` defaults to `false` (`types.rs:514`), so production offline lookups rely on `MODEL_PRICING` unless a remote catalog refresh or override is explicitly configured.
  - `PricingCatalog::fingerprint()` (`pricing_catalog.rs:580-599`) previously hashed only `overrides` and `cached`, NOT `pinned_model_pricing()`.
  - `pricing_fallback.rs:57-123` only falls back for **strictly newer** versions of known frontier `(family, tier)` tuples (`claude-{opus,sonnet,haiku,fable}`, `gpt-*-{astra,sol,terra}`, `gemini-*-{neon,argon,carbon,hydrogen}`, `grok-*`).
  - `pricing.rs:828`, `pricing.rs:953` previously used `"claude-opus-4-8"` as an unlisted older minor version returning `None`.
  - `pricing_claude_5_6_tests.rs:72-75` asserted stale 5.5 rates (`claude-opus-5-5` at `$5/$25` 10% cache read, `claude-sonnet-5-5` at `$3/$15` 10% cache read).
  - `usage_ledger/tests.rs:1973-1997` (outside write scope) pins exact USD assertions on `gemini-4-neon` (`$2/$0.20/$12`) and `gemini-pro-orchestrator` (`$2/$0.20/$12`).
- Observed now (`curl -fsSL https://models.dev/api.json`, 2026-12-29):
  - Drifted pinned rates confirmed identically against live `models.dev` first-party providers (`openai`, `anthropic`, `xai`):
    - `gpt-6-luna`: `$2.50/$0.25/$15.00` -> `$0.10/$0.01/$0.50` (`cache_write: $0.125`) — 25x–30x drift
    - `gpt-6-astra`: `$1.25/$0.125/$10.00` -> `$10.00/$1.00/$50.00` (`cache_write: $12.50`) — 5x–8x drift
    - `gpt-6-sol`: `$5.00/$0.50/$25.00` -> `$2.00/$0.20/$10.00` (`cache_write: $2.50`) — 2.5x drift
    - `gpt-6.1-terra`: `$2.50/$0.25/$15.00` -> `$1.00/$0.05/$5.00` (`cache_write: $1.25`) — 2.5x–5x drift
    - `gpt-6.2-sol`: `$5.00/$0.50/$25.00` -> `$2.00/$0.10/$10.00` (`cache_write: $2.50`) — 2.5x–5x drift
    - `gpt-6.2-astra` & `gpt-6.3-astra`: `$1.25/$0.125/$10.00` -> `$8.00/$0.40/$40.00` (`cache_write: $10.00`) — 4x–6.4x drift
    - `claude-opus-5-5`: `$5.00/$0.50/$25.00` -> `$4.00/$0.20/$20.00` (`cache_read` 5%, `cache_write` 5m `$5.00`, 1h `$8.00`)
    - `claude-sonnet-5-5`: `$3.00/$0.30/$15.00` -> `$2.00/$0.10/$10.00` (`cache_read` 5%, `cache_write` 5m `$2.50`, 1h `$4.00`)
    - `claude-haiku-5-5`: `$1.00/$0.10/$5.00` -> `$0.10/$0.01/$0.50` base (`cache_read` 10%, `cache_write` 5m `$0.125`, 1h `$0.20`; >100K tier `$0.50/$0.05/$2.50` not represented in flat `ModelPricing`)
    - `claude-fable-5-2`: `$5.00/$0.50/$25.00` -> `$8.00/$0.20/$40.00` (`cache_read` 2.5%, `cache_write` 5m `$10.00`, 1h `$16.00`)
    - `grok-4.7`: `$3.00/$0.75/$15.00` -> `$2.00/$0.50/$6.00`
  - Missing active models confirmed in live `models.dev`:
    - Anthropic: `claude-opus-5` (`$5/$0.50/$25`), `claude-opus-4-8` (`$5/$0.50/$25`), `claude-sonnet-5` (`$2/$0.20/$10`), `claude-fable-5` (`$10/$1.00/$50`), `claude-fable-5-1` (`$10/$0.25/$50`, 2.5% cache read), plus `x-0`/`x.0` aliases (`claude-opus-5-0`, `claude-sonnet-5-0`, `claude-fable-5-0`) matching `model-manifest.claudeAgent.json`.
    - xAI: `grok-4.6` (`$2/$0.50/$6`), `grok-4.5` (`$2/$0.30/$6`), `grok-4.3` (`$1.25/$0.20/$2.50`).
    - OpenAI: `gpt-5.5` (`$5/$0.50/$30`), `gpt-5.6` (`$5/$0.50/$30`, `cache_write: $6.25`), `gpt-5.6-sol` (`$5/$0.50/$30`, `cache_write: $6.25`), `gpt-5.6-terra` (`$2/$0.20/$12`, `cache_write: $2.50`), `gpt-5.6-luna` (`$0.20/$0.02/$1.20`, `cache_write: $0.25`), `gpt-6.1-sol` (`$2/$0.10/$10`, `cache_write: $2.50`).
    - Google: `gemini-helium` (`$1.50/$0.075/$7.50`), `gemini-3.1-flash-lite` (`$0.25/$0.025/$1.50`, emitted by `antigravity_proto.rs:74`), `gemini-3.5-flash-lite` (`$0.30/$0.03/$2.50`).
    - Meta / Muse (`UsageProvider::Other`, matching `provider_scanners.rs:1098`): `muse-spark-1.1` / `1.2` / `1.3` (`$1.25/$0.15/$4.25`), `muse-spark-1.2-contributor` / `1.3-contributor` (`$0.10/$0.002/$0.20`), `muse-ember-1.0` (`$0.10/$0.004/$0.50`), `muse-ember-1.1` (`$0.07/$0.002/$0.35`), `muse-wonder-1.0` (`$4.00/$0.20/$20.00`).

## A-Gate Plan Audit (Codex `anthropic/claude-opus-5-6`, `high`, 2026-12-29)
- Verdict: `NEEDS_CHANGES` (0 P0, 2 P1, 6 P2). All 2 P1s and all in-scope P2s accepted and folded into implementation:
  - **P1 #1 (accepted)**: Include `pinned_model_pricing()` in `PricingCatalog::fingerprint()` (`pricing_catalog.rs`, bumped to `pricing-fp-v2:`) so existing users' SQLite rollups (`<90d`) and cached wire snapshots automatically re-price instead of retaining stale 25x-off costs. To obey the 1,000-line prod `.rs` ratchet (and stay strictly within `usage_ledger/pricing*.rs`, zero overlap with sibling lanes), split `pricing_catalog.rs` (1,290 lines) into `pricing_catalog.rs` (~845 lines) + `pricing_catalog_litellm.rs` (~305 lines) + `pricing_catalog_tests.rs`. Note: frozen `>90d` rollup history survives rebuilds (`ledger_db_tests.rs:1484-1503`) and retains its previously materialized cost.
  - **P1 #2 (accepted)**: Add `"contributor"`, `"free"`, `"cyber"`, `"fable"`, `"astra"`, `"sol"`, `"terra"`, `"luna"` to `DISALLOWED_FALLBACK_SUFFIX_TOKENS` in `pricing.rs`, pin exact rows for `muse-spark-1.2-contributor` and `muse-spark-1.3-contributor` (`$0.10/$0.002/$0.20`), and add regression tests verifying free/cyber/unlisted-tier suffixes return `None`.
  - **P2 #3–#8 (accepted)**: Document offline >100K caveat honestly (`pricing_auto_refresh` defaults to `false`), document `x-ai/grok-4.20` caveat without pinning bare `grok-4.20`, add `claude-{opus,sonnet,fable}-5-0` display aliases, pin bare `gpt-5.6` safely after denying `cyber`/`astra`/`sol`/`terra`/`luna`, note & verify `goat2-host-memory` Dream model selection via `model_price_and_context`, and update `pricing_tests.rs` & `pricing_claude_5_6_tests.rs` explicitly.

## Decisions
1. **Extract inline unit tests & LiteLLM parser so every modified/new prod `.rs` stays <= 1,000 lines**:
   - `pricing.rs` (~675 lines) + `pricing_tests.rs` + `pricing_live_rates_tests.rs` + `pricing_claude_5_6_tests.rs`.
   - `pricing_catalog.rs` (~845 lines) + `pricing_catalog_litellm.rs` (~305 lines) + `pricing_catalog_tests.rs`.
   - Zero sibling-lane overlap (`mcp_list.rs`, `installer_output*.rs`, `settings.rs`, `install_recipes.rs` untouched).
2. **Keep `ModelPricing` flat (`Copy`) and document offline tier limit**: Because `ModelPricing` has no `context_tiers` field and `pricing_auto_refresh` defaults to `false` (`types.rs:514`), `claude-haiku-5-5` above 100K tokens will bill at its `$0.10/$0.01/$0.50` base rate offline (5x below the `>100K` tier) unless a remote catalog refresh is explicitly enabled or static context tiers are added in a follow-up.
3. **Add `standard_pricing_with_cache_write` helper for GPT-5.6 / GPT-6.x**: Matches live `models.dev` 1.25x cache-write billing for `gpt-5.6*` and `gpt-6*` while preserving `cache_write == input` for `gpt-5.5` and older GPT-5.x models.
4. **Hash `pinned_model_pricing()` in `PricingCatalog::fingerprint()` (`pricing-fp-v2:`)**: Ensures existing SQLite `<90d` rollups and cached wire snapshots automatically re-price after pinned rate updates. Frozen `>90d` history survives rebuilds (`ledger_db_tests.rs:1484-1503`) and keeps its prior cost.
5. **Add `"meta/"` and `"x-ai/"` to `PROVIDER_PREFIXES`, and deny distinct-tier suffixes (`contributor`, `free`, `cyber`, `fable`, `astra`, `sol`, `terra`, `luna`)**: Prevents 12.5x–75x overpricing of Muse contributor/free models and 2.5x underpricing of GPT cyber variants.
6. **Add `claude-{opus,sonnet,fable}-5-0` aliases to `canonical_display_alias`**: Achieves full parity with `crates/goat2-engine-claude/data/model-manifest.claudeAgent.json` (both dashed `-5-0` and dotted `-5.0` forms).
7. **Leave `gemini-4-{neon,argon,carbon,hydrogen}` and `gemini-3.{5..8}-flash` untouched**: `usage_ledger/tests.rs:1973-1997` (outside write scope) hardcodes exact USD assertions against `$2/$0.20/$12`.
8. **Note `model_price_and_context` -> Memory Dream ranking impact**: `providers/mod.rs:236-238` feeds `lookup_pricing(model).map(|p| p.input_per_million)` into `goat2-host-memory` Dream candidate ranking; cheaper `gpt-6-luna`, `claude-haiku-5-5`, and `muse-*` rows may rank higher as Tier 1 low-cost models.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `fix/usage-ledger-live-pricing` | usage-ledger live pricing lane | `crates/goat2-host-engines/src/providers/usage_ledger/pricing*.rs`, devlog | `fe74019ce3b` (baseline, 2026-12-29) |

## Verification Proofs
- Red-first proof (on baseline `fe74019ce3b` + `pricing_live_rates_tests.rs` before production fixes):
  - `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-host-engines live_rates_tests` -> **FAILED 4/4** (`gpt-6-luna` 25x drift `$2.50` vs `$0.10`, missing `claude-opus-5`, missing `muse-spark-1.2-contributor`, unchanged `PricingCatalog::fingerprint()` `"df76265cc9ecb4a8"`).
- Post-fix verification (working tree before commit, re-verified on exact head SHA below):
  - `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-host-engines usage_ledger` -> **126 passed, 0 failed**.
  - `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-host-engines price_context` -> **1 passed, 0 failed**.
  - `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-host-memory dream` -> **207 passed, 0 failed**.
  - `CARGO_BUILD_JOBS=2 cargo clippy --locked --all-targets -p goat2-host-engines -- -D warnings` -> **PASS (0 warnings)**.
  - `cargo fmt --all -- --check` -> **PASS**.
  - `pnpm check:ratchets` -> **PASS** (14,125 files scanned; `rust-file-lines-over-1000` lowered from 118 ceiling to 115).
  - `python3 scripts/check-layers.py --manifests` -> **PASS** (80 crates, 0 without a layer, 0 violations).
  - `find target -name '*.dSYM' | wc -l` -> **0**.
  - Line counts: `pricing.rs` = 783 lines, `pricing_catalog.rs` = 855 lines, `pricing_catalog_litellm.rs` = 303 lines (all modified/new prod `.rs` <= 1,000 lines).
  - `NOT RUN:` full workspace `cargo test --workspace` (targeted `goat2-host-engines` `usage_ledger` + `price_context` and `goat2-host-memory` `dream` ran); Electron/Web/Mobile UI tests (no UI/TS/Swift/Kotlin changes).

## Open Gaps
- Offline pinned `ModelPricing` does not carry `context_tiers` (`>100K` for `claude-haiku-5-5`, `>200K` for `grok-4.5/4.6/4.7`, `>272K` for `gpt-5.5/5.6/6.*`). Because `pricing_auto_refresh` defaults to `false`, `claude-haiku-5-5` above 100K tokens bills 5x low offline until remote refresh or static context tiers are added.
- Frozen `>90d` usage history in SQLite survives rollup rebuilds (`ledger_db_tests.rs:1484-1503`) and retains its previously materialized cost.
- `xai/grok-4.20` and `x-ai/grok-4.20` are interpreted by `pricing_fallback.rs:117-122` as version `(4, 20) > (4, 7)`, inheriting `grok-4.7` (`$2/$0.50/$6`) instead of `$1.25/$0.20/$2.50`; intentionally not pinning bare `grok-4.20` because that would make `grok-5` inherit from it and break `grok-4.8`. Fixing requires semantic version handling in `pricing_fallback.rs` (outside write scope).
- `pricing_fallback.rs:3-5` doc comment still mentions `claude-opus-4-8` as an unlisted example (outside write scope).
- `models.dev` `google` reports different rates for `gemini-4-{neon,argon,carbon,hydrogen}` and `gemini-3.{5..8}-flash` than the Antigravity-pinned rates asserted in `usage_ledger/tests.rs:1973-1997` (outside write scope).
- `gpt-5.5-pro` (`$30/$180` in `models.dev` `openai` without `cache_read`, `$30` `cache_read` in `opencode`, vs `$3.00` convention on `gpt-5.4-pro`) left unpinned pending cache-read clarification.
