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

`list_windows`, the screenshot and the tree read of the Windows driver report the same bounds for a normal, moved,
maximized and frameless window, one partly off the screen, and Edge. The invisible resize border is in none of them.
Only the picture is 2 pixels smaller, because the driver cuts 1 pixel from each side and adds it back for a point.

A resized window used to lock a person out of live view on Windows and Linux: the host kept the size of the agent's last
screenshot, and the agent cannot take one while the person has control. Now each live picture stores the window size from
its own driver reply. A click counts in the size handed out with control. When the window has another size, the click is
refused and control ends, and taking control again hands out the size of the newest picture.

On Windows a person's input in live view is still refused after this change. The driver trusts a connection as the host's
only if `CUA_DRIVER_EMBEDDED_HOST_PID` names the host process, and the Windows start does not set it. That is a separate
change.

NOT RUN: where a person's click lands on an unlocked Windows desktop. The test machine's screen was locked.
