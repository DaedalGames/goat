# Agents save and rotate Vault secrets without approval

## Goal

An agent or a bot that made or received a password, API key or token saves it in the Vault, or rotates a saved one, without an
approval card. No tool returns a saved value.

## Baseline & Audit Evidence

Base `c848569e7c`, read on 2026-12-31.

- Only a person's client could write to the Vault, through `create_secret`, `rotate_secret` and `revoke_secret`
  (`crates/goat2-host-core/src/core/commands/secrets.rs`).
- `ManagedSecretsVault::revoke` checks no kind, and the kind in the list on disk can be missing after an older build rewrote it.
- `secret.fetch` refuses a secret without a site.
- A `goat_run` cell records the start of the arguments of each inner call in the thread's log, and its code can appear on an
  approval card.

## Decisions

- JUN, 2026-12-31: agents and bots save and rotate without approval. Reading a saved value back stays impossible.
- `secret.set` creates or rotates, `secret.create` refuses a used name, `secret.rotate` refuses an unknown one. A save checks that the
  run is live, the thread is not archived or in Plan mode, and the thread has personal vaults access.
- `secret.delete` uses the `settings.write` gate: direct in full access, one approval card elsewhere.
- A site is taken only for a new secret, and the site of a saved one never changes. `agentAccess` and `allowedHosts` are not accepted.
- `ManagedSecretsVault::find_by_name` decides by the sealed kind and name, so a login, card or code generator is never found. It refuses
  an item that is never shared.
- Decode errors are fixed text. The key store and the reservation map get a digest of the value. The value is also a live redaction
  value until the run ends.
- The three saving tools are refused inside `goat_run`, and their arguments leave no summary.

## Verification Proofs

Commands and results are in the pull request.

## Open Gaps

- The engine drivers, the re-read of a tool call and `call_pipeline.rs` are closed by W1-E PR 3a. This work must land after it.
- Values under 8 bytes are not registered for live redaction, because they would be cut out of unrelated text.
- The approval card of `secret.delete` has the general settings text and does not name the secret.
- Copies of the arguments in the router's JSON are not wiped from memory. The engine's own transcript keeps what the model wrote.
- Whether agents may rotate or delete the keys of media and speech providers waits for a ruling. Today they may.
