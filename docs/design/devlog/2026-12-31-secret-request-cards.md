# Secret request cards: saved cards

The card in a thread that asks for a password, a code or a payment card.

## Decisions

- **A saved card is picked first and sent with its security code.** The Vault keeps no security code, so the host takes a saved card
  only as `use_saved_card` with the code that the person types. The page sent a plain reference before, which the host refuses for a
  card (`crates/goat2-host-secrets/src/requests/answer.rs`), so a saved card could never be used.
- **Picking a card clears what was typed**, because a typed security code belongs to another card. A second press on the picked card
  brings all fields back.
- **A picked card that the host no longer offers is dropped with its code**, so that the code cannot go out with another card.
- **Only a code of three or four digits can be sent.** The host refuses anything else before it reads the command, and the card would
  wait 15 seconds for a reply.

## Known limits

- A login or a card that is typed here cannot be saved in the Vault from the card yet.
- A code that the host refuses gets the general message that the request could not be submitted.
- For a card the page says "Multiple accounts are saved for this site" when several cards fit.
- No host sends the reason `sandbox_bypass`. The page still hides the saved items for it, as the native apps do. Taking it out has to
  happen in the contract and in every client at once.
