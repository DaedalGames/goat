// The dictation shortcut as the composer matches it. Settings › Voice records it with the same key reading.
import { parseKeybindingShortcut, type KeybindingShortcutParts } from "@goat2/client/keybinding-shortcut";
import { isMacPlatform, matchesKeybindingShortcut, type ShortcutEventLike } from "@goat2/client/runtime/shared/keybindings";

/** Alt+Space opens the window menu on Windows and its keydown never reaches the page (electron/electron#49956). */
export function defaultDictationShortcut(platform: string): string {
  return isMacPlatform(platform) ? "alt+space" : "mod+shift+y";
}

export function dictationShortcut(chosen: string | null, platform: string): KeybindingShortcutParts | null {
  return parseKeybindingShortcut(chosen ?? defaultDictationShortcut(platform));
}

const HIDDEN_KEYS: ReadonlySet<string> = new Set(["Process", "Unidentified", "Dead"]);

/** An IME reports "Process" and macOS Option+Space a no-break space, so those keys are read from their position. */
export function dictationKeyEvent(event: KeyboardEvent): ShortcutEventLike & { readonly code: string } {
  const { code, metaKey, ctrlKey, altKey, shiftKey } = event;
  const physical = /^Key[A-Z]$/.test(code) ? code.slice(3).toLowerCase() : code;
  const key = code === "Space" ? " " : HIDDEN_KEYS.has(event.key) ? physical : event.key;
  return { key, code, metaKey, ctrlKey, altKey, shiftKey, getModifierState: (name) => event.getModifierState(name) };
}

export function matchesDictationShortcut(event: KeyboardEvent, chosen: string | null, platform: string): boolean {
  const shortcut = dictationShortcut(chosen, platform);
  return shortcut !== null && matchesKeybindingShortcut(dictationKeyEvent(event), shortcut, platform);
}
