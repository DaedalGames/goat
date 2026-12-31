import { useEffect, useRef, type RefObject } from "react";
import { matchesDictationShortcut } from "../voice/dictationShortcut.ts";
import { useVoicePreferences } from "../voice/voicePreferences.ts";

/** The shortcut listens only to key presses inside the composer that holds the voice control. */
const COMPOSER_SCOPE = "[data-chat-composer-form]";
const MODIFIERS = ["altKey", "ctrlKey", "metaKey", "shiftKey"] as const;

/** The one voice control that is recording, however it was started. A toggle press anywhere stops it. */
let recording: { readonly rootRef: RefObject<HTMLElement | null>; readonly stop: () => void } | null = null;

interface DictationShortcutTarget {
  readonly rootRef: RefObject<HTMLElement | null>;
  readonly disabled: boolean;
  readonly phase: string;
  readonly start: () => void;
  /** Ends a recording, or drops one whose microphone is still opening. */
  readonly stop: () => void;
}

/** Hold mode records while the shortcut is down. Toggle mode records from one press to the next. */
export function useDictationShortcut({ rootRef, disabled, phase, start, stop }: DictationShortcutTarget): void {
  const { pushToTalkEnabled, shortcut, shortcutMode } = useVoicePreferences();
  const held = useRef<KeyboardEvent | null>(null);
  // ratchet-allow react-effect-hooks -- Subscribe to the dictation shortcut while Settings › Voice turns it on.
  useEffect(() => {
    const active = phase === "starting" || phase === "listening";
    if (active) {
      // Only another control can still own it here: this one's cleanup has run.
      recording?.stop();
      recording = { rootRef, stop };
    }
    // A held shortcut is always released by its key-up or by leaving the window, even when the shortcut was turned
    // off (in another window) or the composer was disabled while it was held.
    const release = () => {
      if (held.current === null) return;
      held.current = null;
      stop();
    };
    const handleUp = (event: KeyboardEvent) => {
      const down = held.current;
      if (down === null) return;
      if (event.code === down.code || MODIFIERS.some((name) => down[name] && !event[name])) release();
    };
    document.addEventListener("keyup", handleUp, true);
    window.addEventListener("blur", release);
    const stopRelease = () => {
      if (recording?.rootRef === rootRef) recording = null;
      document.removeEventListener("keyup", handleUp, true);
      window.removeEventListener("blur", release);
    };
    if (!pushToTalkEnabled || disabled) return stopRelease;
    // The microphone button knows whether the host can transcribe; the shortcut starts only what a click could.
    const microphoneReady = () =>
      rootRef.current?.querySelector("[data-composer-voice-button]")?.getAttribute("data-voice-state") === "ready";
    const handleDown = (event: KeyboardEvent) => {
      const { target } = event;
      if (!(target instanceof HTMLElement) || !matchesDictationShortcut(event, shortcut, navigator.platform)) return;
      const stops = active && shortcutMode === "toggle";
      if (!stops && rootRef.current?.closest(COMPOSER_SCOPE)?.contains(target) !== true) return;
      // The shortcut belongs to dictation here, so it never types into the prompt.
      event.preventDefault();
      if (event.repeat) return;
      if (stops) {
        // The composer that has the focus must not take the same press as its start.
        event.stopImmediatePropagation();
        stop();
        return;
      }
      if (recording !== null || phase !== "idle" || !microphoneReady()) return;
      if (event.isComposing) {
        // Leaving the field commits the text being composed, so the transcript cannot land inside it.
        target.blur();
        target.focus();
      }
      if (shortcutMode === "hold") held.current = event;
      start();
    };
    document.addEventListener("keydown", handleDown, true);
    return () => {
      document.removeEventListener("keydown", handleDown, true);
      stopRelease();
    };
  }, [pushToTalkEnabled, shortcut, shortcutMode, disabled, phase]);
}
