# ACP Deduplication: Secret Redaction Consolidation (C4)

## Goal

Consolidate six hand-rolled secret/token/URL-userinfo redactors across `goat2-engine-acp`,
`goat2-aside-acp`, and `goat2-host-engines` onto shared single-pass primitives in
`goat2-secret-redaction`, deleting all replaced private helpers (`redact_aside_text`,
`RemoteControlClient::scrub_token`, `scrub_url_userinfo`, `redact_url_user`) with zero remaining
production consumers, and exporting `secret_echo_forms` for future `sign_in.rs` deduplication.

## Baseline & Audit Evidence

- Baseline commit: `origin/goat2` at `46670886` (2026-12-29).
- Observed hand-rolled redactors at baseline:
  1. `crates/goat2-engine-acp/src/probe_aside.rs:91` (`redact_aside_text`): `raw.replace(secret, "[REDACTED]")` followed by `redact_diagnostic`.
  2. `crates/goat2-aside-acp/src/remote.rs:214` (`RemoteControlClient::scrub_token`): `text.replace(self.token.as_str(), "[REDACTED]")`.
  3. `crates/goat2-aside-acp/src/config.rs:156` (`AsideAcpConfig::without_token`): `text.replace(token, "[REDACTED]")` (public method with external callers in `server.rs`, `cli.rs`, `ext.rs`, and `crates/goat2-host-ws/src/aside_http.rs:483`).
  4. `crates/goat2-host-engines/src/providers/mcp_list.rs:211` (`redact_provider_text`): sequential `for secret in secrets { out = out.replace(...) }` loop vulnerable to unsorted overlap fragmentation and marker re-scanning (e.g., a secret containing `"REDACTED"`).
  5. `crates/goat2-aside-acp/src/errors.rs:194-209` (`sanitize_error_text`): manual `while let Some(idx) = rest.find("token=")` loop redundant with `packages/secret-redaction/rules.json` rules `query-secret-param`, `secret-assignment`, and `credential-field`.
  6. `crates/goat2-secret-redaction/src/argv.rs:289` (`scrub_url_userinfo`) and `crates/goat2-host-engines/src/providers/installer_output.rs:216` (`redact_url_user`): duplicate URL userinfo redactors with diverging delimiters, `git@` handling, and `user:pass` vs `token@` behavior.
- Observed echo-form duplication at baseline:
  - `crates/goat2-secret-redaction/src/live.rs:125` (`percent_encode_uri_component`) and `crates/goat2-engine-acp/src/sign_in.rs:454-484` (`percent_encode` / `echo_forms`, out of write scope for this lane).

## Decisions

- **Unified `redact_url_userinfo` & `redact_url_userinfo_with_replacement` in `crates/goat2-secret-redaction/src/lib.rs`**:
  - Preserves bare `git@` SSH userinfo (`git+ssh://git@host/...`, `ssh://git@host/...`) while redacting `git:password@host` (`git:[REDACTED]@host`) and `git:@host` (`[REDACTED]:@host`).
  - Handles `<`/`>` and Unicode whitespace authority boundaries (superset of `argv.rs` and `installer_output.rs`).
  - Hardens against multi-`@` credential smuggling (`tok1@tok2:part@host`): if the `user` portion before `:` contains `@`, the entire userinfo is replaced with the marker.
  - Leaves empty `https://@host` and `https://:@host` untouched.
- **Exported `secret_echo_forms` from `crates/goat2-secret-redaction/src/live.rs`** (re-exported at crate root):
  - Shares `percent_encode` / `percent_encode_uri_component` across RFC 3986 (`-._~`) and JS `encodeURIComponent` (`-_.!~*'()`) unreserved sets (both upper and lower hex), plus raw and JSON-escaped forms, sorted longest-first and deduplicated. Returns empty `Vec` on empty input.
  - `register_live_secret_variants` delegates to `secret_echo_forms` (still gated on `MIN_LIVE_SECRET_BYTES`).
- **Single-pass exact-needle + diagnostic consolidation**:
  - Deleted `redact_aside_text` (`probe_aside.rs`), `RemoteControlClient::scrub_token` (`remote.rs`), `scrub_url_userinfo` (`argv.rs`), and `redact_url_user` (`installer_output.rs`).
  - Replaced `AsideAcpConfig::without_token` body with `redact_exact_needles` + `redact_diagnostic`.
  - Replaced `redact_provider_text` sequential loop in `mcp_list.rs` with single-pass `redact_exact_needles`.
  - Deleted manual `while let Some(idx) = rest.find("token=")` loop in `errors.rs` (`sanitize_error_text` delegates to `redact_diagnostic(raw).trim().to_owned()`).

## Active Branches/SHAs

| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/acp-dedup-secret-redaction` | ACP dedup secret-redaction lane | 12 scoped Rust files + devlog | pending commit (2026-12-29) |

## Verification Proofs

- `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-secret-redaction -p goat2-aside-acp -p goat2-engine-acp --lib` -> PASS (`goat2-secret-redaction`: 68 passed; `goat2-aside-acp`: 48 passed; `goat2-engine-acp`: 967 passed; 0 failed).
- `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-host-engines --lib` -> PASS (525 passed; 0 failed).
- `CARGO_BUILD_JOBS=2 cargo clippy --locked --all-targets -p goat2-secret-redaction -p goat2-aside-acp -p goat2-engine-acp -p goat2-host-engines -- -D warnings` -> PASS (0 warnings).
- `cargo fmt --all -- --check` -> PASS.
- `pnpm check:ratchets` -> PASS (all ceilings met, 5 improved below ceiling).
- `python3 scripts/check-layers.py --manifests` -> PASS (80 crates, 0 without layer, 0 violations).
- `node scripts/check-secret-access.ts` -> PASS (49 pinned rows match all production readers).
- Replacement check (`! rg -n "redact_aside_text|scrub_token|scrub_url_userinfo|redact_url_user\b" crates/`) -> PASS (0 remaining consumers).
- `.dSYM` check (`ls -d target/debug/deps/*.dSYM`) -> 0 bundles.
- NOT RUN: `node scripts/check-discipline.ts origin/goat2 HEAD` (runs after commit), Opus 5.6 (`high`) C4 security review (pending round 1).

## Open Gaps

- Run `node scripts/check-discipline.ts origin/goat2 HEAD` after committing.
- Run independent Opus 5.6 (`high`) C4 security review (max 2 rounds, 0 P0/P1).
- Push branch or attach verified `git bundle` via `origin.report`.
