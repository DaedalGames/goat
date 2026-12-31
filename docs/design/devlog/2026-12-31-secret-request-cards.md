# Secret request cards: saved cards

The card in a thread that asks for a password, a code or a payment card.

## Decisions

- **A saved card is picked first and sent with its security code.** The Vault keeps no security code, so the host takes a saved card
  only as `use_saved_card` with the code that the person types. The page sent a plain reference before, which the host refuses for a
  card (`crates/goat2-host-secrets/src/requests/answer.rs`), so a saved card could never be used.
- **Picking a card clears what was typed**, because a typed security code belongs to another card. A second press on the picked card
  brings all fields back.
- **The rule for `sandbox_bypass` is gone.** It hid the saved items and the switch that saves a value. No host sends that reason, and the
  host itself decides whether a picked item may be used. `crates/goat2-client-core` still has the same rule for the native apps.

## Known limits

- A login or a card that is typed here cannot be saved in the Vault from the card yet.
- A wrong security code gets the general message that the request could not be submitted.
- For a card the page says "Multiple accounts are saved for this site" when several cards fit.
