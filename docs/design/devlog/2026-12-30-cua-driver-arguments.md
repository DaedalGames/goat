# Driver arguments on Windows and Linux

The 0.87 Windows and Linux drivers refuse a whole call over one argument they do not know. The host planned some calls
for the macOS driver on every OS, so a person's click, right-click, drag, scroll, typing and keys in live view were all
refused there. An agent's drag, scroll and hover by screenshot position were refused as well.

| Argument | Sent for | Windows 0.87 | Linux 0.87 | Now |
| --- | --- | --- | --- | --- |
| `post_action_wait` | all live view input | refused | refused | sent on macOS only |
| `window_basis` | live view pointer input | refused | refused | sent on macOS only, see below |
| `snapshot_id` | agent pointer input by screenshot position | `click`, `right_click` only | refused | checked by the host where the tool lacks it |
| `action` | agent click, right-click | `click` only | refused | refused by name, nothing sent |
| `count` | agent right-click | refused | refused | 1 is left out, more is refused by name |
| `replace` | agent typing | refused | refused | refused by name, points to setValue |
| key `plus` | live view | unknown key | known | `+` on Windows |

Both dropped checks protect against a click in the wrong place, so the host does them. For an agent the window must still
have the position and size it had in the screenshot. For live view the host reads the window right before the input and
compares its size. The driver takes the window's position itself when it sends the input. Control, stop and pause are
checked again after each added read.

NOT RUN: where a point lands on an unlocked Windows or Linux desktop. The test machine's screen was locked.
