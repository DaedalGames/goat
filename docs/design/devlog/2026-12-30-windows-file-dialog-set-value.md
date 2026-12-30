# setValue in the Windows file dialog (2026-12-30)

**Seen on a Windows 11 desktop, driver 0.87.0-goat.1.** `app.setValue` on the file name field answered
`unknown_outcome` and the field stayed empty. `app.type` into the same field worked.

**Cause.** The driver answers with an error. Which one is not known, its text was not recorded. Both an error the
driver marks as uncertain and a plain error without a code reach the cell as `unknown_outcome`. The host reads a
written field back, but skipped that after such an answer.

**Decision.** Read the window once more after an uncertain `set_value` answer.

- The field holds the text: `confirmed`.
- The field and every listed control are unchanged: `ax_value_not_applied`, marked as possibly sent. The cell sends no
  input until it has observed again, because the text can still arrive late.
- Anything else stays `unknown_outcome`.

The Windows driver leaves an empty value out. A field counts as empty only if it takes `set_value` and neither read
names a `provider_failure`. A value with a `secure_rule` is a fixed text, so it is not compared.

**Open**

- `app.batch` keeps `unknown_outcome` here, and its own read-back does not look at `secure_rule`.
- The driver error itself. A debug line now names it (`goat2_host::cua=debug`).

NOT RUN: the real Windows file dialog, the pinned driver.
