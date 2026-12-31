# W4-C: the phones find keys with the shared Rust rules

## Goal

Delete the two key scanners in Swift and Kotlin. Rust finds and names keys and reads the references in a message, with the rules of
`packages/secret-redaction/rules.json`. The same change gives the apps the data for hand-offs, saved items and page curtains, which the
next two pull requests show.

## Baseline & Audit Evidence

Base `31e4a6814f`.

- `ComposerSecretScanner.swift` (424 lines) and `ComposerSecretScanner.kt` (386 lines) each had their own list of key shapes. They
  differed from each other and from `rules.json`.
- Android sent every chip as `[secret:NAME]`, also a 1Password chip. The computer never got the `op://` reference. iOS sends it.
- `rules.json` was open to other crates for the first match only.

| Rule | iOS before | Android before | Now |
|---|---|---|---|
| Password after `NAME=`, in JSON or in an address | yes | no | yes |
| Key that is still being typed, for saved drafts | yes | no | in the core, used by iOS drafts |
| Public variables | `VITE_`, `NEXT_PUBLIC_` | nine prefixes | nine prefixes, for their own value only |
| Name of a plain `sk-` key | `API_KEY` | `OPENAI_API_KEY` | `API_KEY`. `sk-proj-`, `sk-ant-` and `sk-or-` name their provider |
| Longest name | 128 | 64 | 64, which every client reads |
| 1Password account tokens and secret keys | no | no | yes, from `rules.json` |

## Decisions

- `find_secret_matches` returns every match. The rules did not change.
- The core adds what only a composer needs: names, placeholders, public values and unfinished keys. An unfinished key is found by completing
  the word and asking the same rules, so there is no second list of shapes. Google's `AQ.` keys stand in the core, because `rules.json`
  does not list them.
- Values are found by their name (`API_KEY=...`, `"apiKey": "..."`) in one pass of the core, with the names of the `secret-assignment` rules.
  The rules need a closing quote and do not know `"privateKey"` or `"passphrase"` in JSON, which the Swift scanner found.
- If a scan fails, the whole text counts as a key. A build without the library, which only tests use, finds no key and accepts no name.
- `ComposerSecretScanner` keeps its name in both apps as a thin call, so its callers did not change.
- The wire has `captcha`, `auth_wall`, `oauth`, `two_factor`, `payment` and `custom`. The apps get `captcha`, `sign_in` (`auth_wall` and
  `oauth`), `mfa`, `payment` and `other`.
- The host sends no summary of a card. `cardSummary` is the name of the saved card when just one fits.
- Version 2 envelopes stay out. A host takes them from another host only, so no phone could send one.

## Review

GPT-6.3 Astra at `c1ad655341`, round 1: NO-GO. Fixed, each scanner finding with a case:

- Unclosed quoted values and the JSON names `privateKey`, `accessKey`, `signingKey`, `authKey` and `passphrase` were missed. A password in an
  address that starts like a token was cut after the token. A key of nine characters was stored while it was typed.
- A paste on Android stopped the app when the library was missing. The key is dropped now.
- Many values or references in one text without spaces were read again and again, in Rust and in two Kotlin loops.
- `Debug` of a saved item printed its name. One iOS test was missing in the list and one stood under the wrong class.

Then 250,000 random texts went through the deleted Kotlin scanner and the new one, 268,205 findings. What the old one found and the new one
does not are public variables in the middle of a line, which iOS already left alone, characters after a complete Slack or AWS key, and a cut
off private key glued to another key. The comparison is not committed.

## Verification Proofs

Linux x86_64.

- `cargo test --locked -p goat2-secret-redaction -p goat2-client-core -p goat2-client-ffi`: 1,866 passed. Clippy with
  `-D warnings` on all targets of the three crates: passed. Eight tests in `cloud_auth_ffi` need umask 022 and fail with 0002.
- Android, preview debug:

| Task | Library | Run | Skipped | Failed |
|---|---|---|---|---|
| `testPreviewDebugUnitTest` | no | 4540 | 22 | 0 |
| `testPreviewDebugComposeUnitTest` | no | 546 | 0 | 0 |
| `testPreviewDebugRustListUnitTest` | yes | 743 | 0 | 0 |
| `contactSheetPreviewDebug --tests '*SecretVaultGalleryTest'` | yes | passed | | |

- The run with the library found that a key file in a folder of its thread was no longer read as a reference. It is fixed, with a case in Rust.
- The timing test found that many open `goat-context` links were read again and again. The lookup now ends after 200 characters, as on Android.
- Time of one scan, release build: 7 ms for the first one, which compiles the rules, then 5 µs for 200 bytes and 16 ms for 1 MB of code.
- `check-discipline`, `check-ratchets`, `check-surface-parity` and `check-layers`: passed.

The cases of the two deleted scanner tests are in `composer_subagent/secret_scan.rs` and `secret_refs.rs`. The apps keep a few cases for what they add: offsets,
masks and unique names.

NOT RUN: iOS build and tests, because this machine has no Swift. The iOS tests that need the core were chosen by reading them.
NOT RUN: the dev, dev cutover and production flavors, an emulator or a phone.

## Open Gaps

- The web keeps its own scanner in `packages/goat2-client/src/secrets/secretPaste.ts`. It names a plain `sk-` key `OPENAI_API_KEY`.
- Android checks a typed `op://` path with its own pattern in `InboxCardRules.kt`, which another lane owns.
