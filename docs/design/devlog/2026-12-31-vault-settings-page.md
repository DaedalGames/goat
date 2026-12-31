# The Vault page in Settings

The page shows the groups of the Vault beside its entries, and a person can change the name, description, kind, agent rule and
other sites of an entry. Its value is never part of that form.

- **It stays inside the 720 px column.** The settings pages have one column (DESIGN.md 6.2). The groups take 148 px of it, and in a
  narrow window they stand above the entries.
- **The form sends only what changed.** A kind or rule from a newer host stays as it is.
- **The form offers only what the host accepts.** A plain value and an API key can become each other, only an API key has other
  sites, and a card is never used without asking. Only a single value has a Rotate button: the host refuses it for a login, a card
  and a code generator.
- **"Once in each thread" is not offered.** The host asks for every request under that rule. Where it is set already the page
  says "Ask first".
- **No editing on another machine.** `update_secret_metadata` has no machine field, so the page says to open GOAT there.
- **The texts say when GOAT asks.** Values are encrypted before they are saved. In a full access run that a person started GOAT asks
  only when the rule of the secret says so. The Vault fence plays no part in that, so its card no longer says it does. For another machine the page does not claim encryption, because that host can be older.
- **No site is shown as "None".** The `*` read as any site, but `secret.fetch` refuses an entry without one.
- **Close keeps what was typed besides the value, and Cancel forgets it**, as before.

## Known limits

- The page does not say whether the Vault is locked, because no client can read that yet.
- Logins, cards and 2FA codes are shown but cannot be added here. That needs `create_vault_item`.
- A browser that is not on this computer sees Edit, and the host refuses the change with a clear message.
- The list of other sites is replaced as a whole, so an older open form can bring back a site that was removed elsewhere.
- A rule cannot be taken back to "no rule", because the command has no way to say so.
