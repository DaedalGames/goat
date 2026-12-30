# Live view on Windows, wheel and modifier keys

A person who controls a window in live view could not scroll it on Windows, and Ctrl+A or Shift+Home did nothing. The 0.87
driver refuses both in the background with `background_unavailable` and takes them only in the foreground. The host never asked
for that.

## Rule

- The background comes first. Only a refusal with `background_unavailable` that proves nothing was sent lets the same input go out
  once more, in the foreground. An input that was sent, or may have been, is never repeated.
- This applies to wheel turns, to keys held with Ctrl or Alt, and to named keys such as Home, Tab or F5 held with Shift alone.
  The person chose the window and holds control, so there is no further question. The right ends with the control. No foreground right is kept, for the person or for the agent.
- Never in the foreground: the Windows key, and Ctrl and Alt together. Windows takes the first itself, and other apps register
  the second for the whole system. Ctrl+Esc opens the Start menu and is now blocked in live view on Windows.
- All gates are checked again right before the foreground input: stop, pause, lock, app permission and control. The host waits
  for a busy window before that check, so giving back control during the wait stops the input.
- A removed phone loses control at once, also while its connection is busy writing. This covers every live view input.
- Giving back control ends the right at once, although the release itself waits behind the inputs before it. Text typed before
  that still arrives, such as a Korean syllable that the same click commits.
- A wheel turn that comes while another input is under way is dropped. None is queued, so none plays after the hand stopped.
- The driver refuses with `foreground_user_active` when someone used that machine in the last second. The viewer reads that
  someone is using the computer. There is no retry, and wheel turns in the next second are dropped.

## Typed characters

The Windows driver presses a character as a key with the held modifiers. The keyboard layout of that computer then decided what
arrived, so / from a German keyboard became ? on a US one. A character typed with a modifier now goes out as that text, in the
background only.

- Without a modifier a character stays a key press. Terminals always refuse background text, and WPF windows refuse it without an
  element, but both take keys. The driver itself sends the character as text when the layout there has no plain key for it.
- With Shift, every character is text. With Alt, or Ctrl and Alt together, an ASCII letter or digit stays a shortcut. Any other
  character is text: it comes from the Option key of a Mac, such as @ from Option+L on a German one, or from AltGr.
- An uppercase A to Z without Shift comes from Caps Lock. It goes out as text, because the driver presses A as a.
- Some windows, such as LibreOffice, refuse a key in the background but take text. When the driver refuses a plain character there
  and proves that nothing was sent, the host sends it once as text, also in the background and after the same checks.
- The web view sends a typed key as one key event that also carries the text. The host uses the key and ignores that text, so the
  character arrives once. Composed text, such as a Korean syllable, comes as a text event without a key event.

There is no setting for the whole machine that forbids foreground input. The question exists only per agent run.

## What a person at that machine sees

For each wheel turn or key with a modifier the window comes to the front for a moment. A wheel turn also moves the mouse
pointer there. The driver then puts the pointer and the window that was in front back.

## Limits

- A dropped wheel turn loses its distance. With a window that needs 150 ms per input, 60 turns over two seconds gave 11.
- The time per turn with a real window is not measured yet.
- A terminal or a WPF window refuses a capital letter or a sign typed with a modifier, and the person gets the refusal. No window
  comes to the front for a typed character.
- A character held down with a modifier can keep typing for a moment after it is let go, because text takes longer than a key.
- Caps Lock on the Windows computer still changes a plain letter, because that letter is a key press.
- Polish AltGr+C is blocked, because live view blocks Ctrl+Alt+C as a developer tools shortcut.
- Alt with a sign, such as Alt+. from a Windows keyboard, types the sign and is no shortcut any more.
- macOS and Linux still press a typed character as a key, so with another keyboard layout a wrong one can arrive there.
- The driver call asks once more whether the window answers. A window that gets busy right after the check can still take the one
  input up to two seconds later. The first try in the background has no check after its wait either.
- An input that the driver already has is not called back when a phone is removed.

## Seeing it in the log

The tool, the delivery mode and the refusal code of each input are logged at debug level, without text or titles. This needs both
names: GOAT2_LOG=goat2_host::cua=debug,goat2_host_cua=debug.

NOT RUN: the unlocked desktop, Linux and macOS.
