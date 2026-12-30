# Live view on Windows, wheel and modifier keys

A person who controls a window in live view could not scroll it on Windows, and Ctrl+A or Shift+Home did nothing. The 0.87
driver refuses both in the background with `background_unavailable` and takes them only in the foreground. The host never asked
for that.

## Rule

- The background comes first. Only a refusal with `background_unavailable` that proves nothing was sent lets the same input go out
  once more, in the foreground. An input that was sent, or may have been, is never repeated.
- This applies to wheel turns and to keys held with Ctrl, Alt or Shift. The person chose the window and holds control, so there
  is no further question. The right ends with the control. No foreground right is kept, for the person or for the agent.
- Never in the foreground: the Windows key, and Ctrl and Alt together. Windows takes the first itself, and other apps register
  the second for the whole system. Ctrl+Esc opens the Start menu and is now blocked in live view on Windows.
- All gates are checked again right before the foreground input: stop, pause, lock, app permission and control.
- Giving back control ends the right at once, although the release itself waits behind the inputs before it. Text typed before
  that still arrives, such as a Korean syllable that the same click commits.
- A wheel turn that comes while another input is under way is dropped. None is queued, so none plays after the hand stopped.
- The driver refuses with `foreground_user_active` when someone used that machine in the last second. The viewer reads that
  someone is using the computer. There is no retry, and wheel turns in the next second are dropped.

There is no setting for the whole machine that forbids foreground input. The question exists only per agent run.

## What a person at that machine sees

For each wheel turn or key with a modifier the window comes to the front for a moment. A wheel turn also moves the mouse
pointer there. The driver then puts the pointer and the window that was in front back.

## Limits

- A dropped wheel turn loses its distance. With a window that needs 150 ms per input, 60 turns over two seconds gave 11.
- The time per turn with a real window is not measured yet.

NOT RUN: the unlocked desktop, Linux and macOS.
