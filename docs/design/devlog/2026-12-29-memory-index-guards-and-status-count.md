# Memory: index guards and the status file count

Follow-up to `2026-12-29` Wave 4 memory work merged as `6106c3b4856d` (#7743). Scope: `crates/goat2-memory`.

## Problem

1. A page edited outside GOAT with a secret or a forgotten sentence was refused by the per-file path
   (`record_external_change_with_history`), and then copied into `.index/fts.sqlite` and the vectors by the
   refresh that follows, because `load_searchable_docs` applies no such check. The same held for the full
   rebuild and for the single-file reindex helpers.
2. `status_snapshot` called `list_files` for a number, which reads, hashes and labels every page.

## Decisions

- `index_guard.rs` applies the rules of a write through GOAT (`scan_for_secrets`, `check_anti_resurrection`)
  to everything copied into either index. A refused page is left out whole; for daily logs that is the day.
- A refused outside edit also drops the page's existing text rows and vectors at once.
- **Exact search is unchanged.** It reads the person's own files, so it still finds a page the indexes leave out.
- Pages over the size cap are still indexed by a refresh, as before. That was not part of this change.
- A sentence forgotten by one bot or thread keeps matching pages of the others out of the indexes. Writes
  already followed that rule.
- Verdicts are remembered in memory per page revision. A refresh checks changed pages, and newly forgotten
  items on the rest. They are not stored on disk: a stored verdict would outlive a change of the secret rules.
- The sentence matcher splits a page once and compares raw digests. A test compares it with the first version.
  For several stored hashes it checks 3-word windows only, the only kind `compute_salted_shingles` produces then.
- `list_files` and the count share one walk (`page_paths`). The count no longer fails on a page that exists but
  cannot be read; a symlinked page is still refused.
- The daily-log sample in `tests/index_refresh.rs` was not parsed as an entry, so those cases compared empty
  days. It now uses the real log writer.

## Measurements

`index_guard_bench`, opt-level 2, pages of 8 KB, 10 forgotten sentences, on a shared 4-core Linux host. Before
and after ran in turns: three runs each with 1,000 pages (median shown), one run each with 124 pages.

| Step | 1,000 before | 1,000 after | 124 before | 124 after |
|---|---|---|---|---|
| status snapshot | 72 ms, 8 MB read | 12 ms, 7 KB read | 16 ms, 1 MB read | 2 ms, 7 KB read |
| refresh, 1 page edited | 915 ms | 1,018 ms | 1,318 ms | 150 ms |
| refresh, nothing edited | 760 ms | 983 ms | 565 ms | 96 ms |
| collect vector chunks | 206 ms | 320 ms | 71 ms | 26 ms |
| first build | 3,248 ms | 7,604 ms | 874 ms | 887 ms |
| first refresh after a restart | 732 ms | 4,632 ms | 476 ms | 532 ms |
| refresh after one more forgotten sentence | 790 ms | 1,478 ms | 156 ms | 185 ms |

The host is noisy: single refresh runs ranged from 734 to 1,998 ms before and 840 to 1,440 ms after, so a
normal refresh is unchanged within noise. The status gain and the one-time check are far outside it. That
check runs once per start and holds the store lock, and it grows with pages times forgotten sentences.
Checking every page on every refresh with the old matcher would have cost about 77 s for 1,000 pages.

## Checks

- `cargo test -p goat2-memory`: all passed. `cargo test -p goat2-host-memory`: 471 passed, 1 ignored.
- 5 of the 6 tests in `tests/index_guards.rs` fail on the source before this change. The sixth pins exact search.
- Clippy with `-D warnings` on both crates, `cargo fmt --check`, layer check and ratchets: passed.
- NOT RUN: macOS and Windows, the workspace test suite, a live host with the real embedding model.
