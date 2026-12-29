# Usage Ledger SQLite Rollup Dedup, `UsageProvider::from_stored`, and Monolith Splits (D4)

## Goal
Eliminate duplicated live/frozen rollup bucket SQL and `meta` helpers in
`crates/goat2-host-engines/src/providers/usage_ledger/`, fix the P2 `UsageProvider` stored-string
drift with an exhaustive round-trip guard, and split the two `>1,000`-line monoliths
(`ledger_db.rs` 1,803L and `ledger_db_rollup.rs` 1,769L) into cohesive child modules — clearing 2
files from `rust-file-lines-over-1000` while preserving 100% of C3 SQLite/rollup invariants.

## Baseline & Audit Evidence
- Baseline commit: `51d05d1650` on `origin/goat2` (2026-12-29).
- Observed baseline sizes (`wc -l`):
  - `crates/goat2-host-engines/src/providers/usage_ledger/ledger_db.rs`: 1,803 lines
  - `crates/goat2-host-engines/src/providers/usage_ledger/ledger_db_rollup.rs`: 1,769 lines
  - `crates/goat2-host-engines/src/providers/usage_ledger/ledger_db_query.rs`: 371 lines
  - `crates/goat2-host-engines/src/providers/usage_ledger/types.rs`: 810 lines
- Observed baseline ratchets (`pnpm check:ratchets` on `51d05d1650`):
  - `rust-file-lines-over-1000`: `116 / 118`
  - `rust-production-unwrap-expect`: `1222 / 1610`
  - `host-core-src-lines`: `81087 / 81182`
- Audited duplication & drift sites (`51d05d1650`):
  - Live vs frozen bucket upsert/load SQL: `ledger_db_rollup.rs:561-668` vs `ledger_db_rollup.rs:1377-1479`, plus repeated 20-column table DDL (`SCHEMA_FROZEN_ROLLUPS` vs `SCHEMA_V2`) and live bucket streaming (`query_snapshot_from_rollups` vs `query_bucket_from_rollups`).
  - Metadata helpers `meta_get`/`meta_set`: duplicated verbatim in `ledger_db.rs:391-405` and `ledger_db_rollup.rs:252-266`.
  - Hand-written `provider_from_str` tables: duplicated in `ledger_db_query.rs:41` and `ledger_db_rollup.rs:195` (used at `ledger_db_rollup.rs:982,996` and `ledger_db_query.rs:72`), drifting independently from `UsageProvider::as_str` in `types.rs:92`.
  - Research gate (`RESEARCH-GATE-01`): skipped external fan-out because this is a strictly internal revertible Rust refactor with pinned C3 invariants and zero external dependencies.

## Decisions
1. **Unified `BucketTable` enum (`ledger_db_rollup/bucket.rs`)**: Parameterize `load_bucket`, `upsert_bucket_row`, `read_rollup_row`, and `SELECT` queries over `BucketTable::{Live, Frozen}` using compile-time `concat!` SQL macros (zero runtime allocation for `prepare_cached`). Preserves the critical empty-bucket distinction: empty `Live` deletes its row from `rollup_session_buckets`, while empty `Frozen` is a no-op on `rollup_frozen_buckets`. Preserves 16-byte little-endian `i128` pico-dollar blobs, all cooperative cancellation checks (`SQLITE_INTERRUPT`), and `DB_SCHEMA_VERSION = 2`.
2. **Unified metadata & SQL helpers**: `meta_get` and `meta_set` live once in `ledger_db.rs` and are imported by `ledger_db_rollup.rs` and `ledger_db_rollup/prune.rs`; `cancelled_sql_error`, `to_i64`, `to_u64`, and `qualified_event_columns` are shared from `ledger_db_query.rs`; `rollup_bucket_table_ddl!` deduplicates the 20-column table DDL in `SCHEMA_FROZEN_ROLLUPS` and `SCHEMA_V2`; `stream_live_buckets` deduplicates live bucket streaming in `ledger_db_rollup/query.rs`; `run_with_valid_rollups` deduplicates read/rebuild transaction promotion in `ledger_db/query.rs`. Also removed 4 `.expect("loaded")` calls in `apply_cursor_delta` via `dirty_bucket_mut`.
3. **`UsageProvider::from_stored` beside `as_str` (`types.rs`)**: Added `UsageProvider::ALL` and `UsageProvider::from_stored(&str) -> Option<Self>` right beside `as_str`, with an exhaustive compile-time `match` + round-trip unit test (`usage_provider_stored_round_trip_is_exhaustive`). Deleted both duplicate `provider_from_str` helpers. Kept Muse mapped to `UsageProvider::Other` in `scanner/discover.rs` (untouched).
4. **Cohesive Rust 2018+ module splits (zero changes outside `UL/` write scope)**:
   - `ledger_db.rs` (296L) + `ledger_db/{cursors.rs (461L), lifecycle.rs (417L), query.rs (213L), scan.rs (482L)}`
   - `ledger_db_rollup.rs` (247L) + `ledger_db_rollup/{bucket.rs (560L, incl. 93L tests), maintenance.rs (309L), prune.rs (284L), query.rs (283L)}`
   - Net production lines in `ledger_db_rollup*`: `1,769 -> 1,590` (`-179` prod lines).
   - `scripts/ratchets.json` intentionally untouched (outside lane write scope; coordinator lowers ceilings on batch merge).

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/usage-ledger-rollup-dedup-and-splits` | D4 usage-ledger dedup & split lane | `crates/goat2-host-engines/src/providers/usage_ledger/{ledger_db*,types.rs}` + devlog | pending commit (2026-12-29) |

## Verification Proofs
Pre-commit checks on working tree (2026-12-29):
- `scripts/disk-preflight.sh` -> exit 0 (`115 GB free`, `kache 2.4.0` ok)
- `cargo fmt --all -- --check` -> exit 0
- `cargo clippy --locked --all-targets -p goat2-host-engines -- -D warnings` -> exit 0 (0 warnings)
- `RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-engines` -> exit 0 (`526` unit + `8` integration = `534` passed, `0` failed, incl. new `usage_provider_stored_round_trip_is_exhaustive` and `empty_live_bucket_deletes_row_while_empty_frozen_bucket_does_nothing`)
- `pnpm check:ratchets` -> exit 0 (`rust-file-lines-over-1000`: `116 -> 114 / 118`, 2 files cleared; `rust-production-unwrap-expect`: `1222 -> 1218 / 1610`; `host-core-src-lines`: `81087 / 81182`, 0 lines changed)
- `python3 scripts/check-layers.py --manifests` -> exit 0 (`80 crates, 0 without a layer, 0 layer violations`)
- Replacement check (`rg -n "fn provider_from_str|fn load_frozen_bucket|fn upsert_frozen_bucket_row|fn load_stored_bucket" crates/goat2-host-engines/src/providers/usage_ledger/` and `rg -n "fn meta_get|fn meta_set"`) -> `0` duplicate helpers remaining; single `meta_get`/`meta_set` in `ledger_db.rs:121,129`
- `.dSYM` check (`ls -d target/debug/deps/*.dSYM 2>/dev/null | wc -l`) -> `0`
- `NOT RUN:` `node scripts/check-discipline.ts origin/goat2 HEAD` (runs after commit); independent cross-model C3 review (next step); full workspace `cargo test --workspace` (scoped to `goat2-host-engines` per lane brief).

## Open Gaps
1. Commit changes, run `node scripts/check-discipline.ts origin/goat2 HEAD`, and run independent C3 pre-PR review on Codex `anthropic/claude-opus-5-6` (`high`).
2. Push branch `feat/usage-ledger-rollup-dedup-and-splits` and open PR against `goat2` (Stage 1 — do not merge).
