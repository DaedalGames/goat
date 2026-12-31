# W4-C: pay with a saved card from the phone

## Goal

An agent asks for a card. The person has one in the Vault of the computer. On the phone they pick it, type its security code and confirm that it is
them.

## Baseline & Audit Evidence

Base `24641117d7`, read from the code.

- The host offers the cards saved for the site in its reply to `open_secret_intake`, with id, name, site and source, and no number (`saved_items.rs` in
  `crates/goat2-host-secrets`). It takes `use_saved_card` with the id and the security code. The Vault keeps no code.
- Both phone apps read that list and dropped it for a card.
- The host refuses a saved item that comes through another computer (`secret_intake/command.rs` in `crates/goat2-host-mesh`), so this works on a direct
  connection only. The apps already hide saved items on a sealed way through a hub.

## Decisions

- Android first. iOS is a pull request of its own.
- No card is picked in advance, also when there is just one. A picked card leaves one field, the security code. Picking another card or the form clears
  what was typed, so that the code of one card cannot go out with another one.
- Before the answer leaves, Android asks for the fingerprint, face or screen lock. It names the card, the site and the computer. When the phone has no
  such lock, a saved card cannot be used there, and the person can type a card.
- The way of the answer and the offer are checked before the question and again after it. When the card is no longer offered or has another name, or
  the answer would go to another computer or through a hub, nothing is sent. A new connection to the same computer does not count as a change.
- The list has only cards that the computer that asks sent itself, over a direct connection, for the address on screen. A hub that the person trusts
  could otherwise make up a list and get the security code before the computer behind it refuses the answer. A picked card is dropped when a check
  finds a hub in between. The first version left this to the host, and the review found it.
- The confirmation is a rule of this phone. The host does not learn of it and does not ask for one.
- The texts are in Korean and English, like all texts of this sheet.

## Known limits

- The list shows names. The host sends no last digits, so two cards need different names.
- A card behind a hub has to be typed.

## Verification Proofs

Linux x86_64.

- With the Rust library: `testPreviewDebugRustListUnitTest` 745 passed.
- Without it: `testPreviewDebugUnitTest` 4,553 run, 22 skipped, 0 failed. `testPreviewDebugComposeUnitTest` 557 run, 4 failed. Those four, three in
  `Beta22BotsAndNotesTest` and one in `LiveTF3AndroidGoatBotParityTest`, fail in the same way on the base without this change.
- The new test in `SecretAnswerFlowTest` fails when any one of these is taken out: the question, the second check of the way, the comparison of the card
  after the question, the comparison of its site, the rule for a direct connection, the clearing behind a hub. An earlier run showed the same for the
  clearing of the code when another card is picked. It also covers a cancelled question and a phone without a lock.
- `check-discipline`, `check-ratchets`, `check-native-mobile-ratchets` and `check-surface-parity` passed.
- NOT RUN: the system prompt itself, a real phone and a live host.
