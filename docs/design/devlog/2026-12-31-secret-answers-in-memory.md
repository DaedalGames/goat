# Answers to secret requests stay in memory

2026-12-31, `crates/goat2-host-secrets`.

**Before.** What a person typed into a secret request was a plaintext file, `secrets/secret-request-<id>.bin`, for up to 24 hours.

**Now.** `HeldStore` keeps answers in the memory of the host.

| Answer | Longest life |
|---|---|
| Login, secret | 15 minutes |
| Value from another machine's Vault | 10 minutes, or the end of the run |
| Card, sign-in code | 5 minutes |
| Security code of a card | 1 minute |

- Nothing done with an answer makes it last longer. The wall clock and a timer both end it.
- A thread has at most four unused answers. A fifth is refused and its card stays open.
- A restart of the host ends every answer.
- The host deletes answer files of older versions when it opens the store, and again with every sweep.
- `FileSecretStore` refuses to take an answer, so no caller can bring the files back.

**Unchanged.** A request with `delivery: file` still writes its value to an owner-only file for up to an hour, because the
agent's own shell reads it. The salt that names those files stays on disk.

**Known limits.** A fifth answer shows the general text "Could not store the secret." A schedule whose approval takes longer than 15
minutes needs its webhook secret again. `CardDetails` in `goat2-contracts` does not wipe itself when a card is invalid.
