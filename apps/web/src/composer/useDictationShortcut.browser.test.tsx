import { createRef, useRef } from "react";
import { createRoot } from "react-dom/client";
import { cdp, page } from "vitest/browser";
import { afterEach, expect, it, vi } from "vitest";
import { V1Boundary } from "../V1Boundary.tsx";
import { DEFAULT_VOICE_PREFERENCES, writeVoicePreferences } from "../voice/voicePreferences.ts";
import { ComposerPromptEditor, type ComposerEditorHandle } from "./ComposerPromptEditor.tsx";
import { useDictationShortcut } from "./useDictationShortcut.ts";

interface InputCdp { send(method: string, params: Record<string, unknown>): Promise<unknown> }

afterEach(() => localStorage.clear());

it("commits the syllable being composed, then inserts the transcript after it", async () => {
  writeVoicePreferences({ ...DEFAULT_VOICE_PREFERENCES, pushToTalkEnabled: true, shortcut: "f4" });
  const editor = createRef<ComposerEditorHandle>();
  const start = vi.fn();
  const composing: boolean[] = [];
  function Composer() {
    const root = useRef<HTMLSpanElement>(null);
    useDictationShortcut({ rootRef: root, disabled: false, phase: "idle", start, stop: () => editor.current?.insertTextAtCursor("말하기") });
    return <V1Boundary><form data-chat-composer-form="true">
      <ComposerPromptEditor ref={editor} value="" placeholder="Message" sendShortcut="enter" onChange={() => {}} onSubmit={() => {}} />
      <span ref={root}><button type="button" data-composer-voice-button="" data-voice-state="ready">Voice</button></span>
    </form></V1Boundary>;
  }
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const note = (event: KeyboardEvent) => composing.push(event.isComposing);
  const committed = vi.fn();
  window.addEventListener("keydown", note, true);
  host.addEventListener("compositionend", committed);
  try {
    root.render(<Composer />);
    const box = page.getByRole("textbox");
    await box.click();
    const input = cdp() as unknown as InputCdp;
    await input.send("Input.imeSetComposition", { text: "한", selectionStart: 1, selectionEnd: 1 });
    await expect.element(box).toHaveTextContent("한");
    const f4 = { key: "F4", code: "F4", windowsVirtualKeyCode: 115 };
    await input.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...f4 });
    expect(composing).toEqual([true]);
    expect(start).toHaveBeenCalledOnce();
    expect(committed).toHaveBeenCalledOnce();
    await input.send("Input.dispatchKeyEvent", { type: "keyUp", ...f4 });
    await expect.element(box).toHaveTextContent("한말하기");
    expect(editor.current?.getValue()).toBe("한말하기");
    expect(box.element().contains(document.activeElement)).toBe(true);
  } finally {
    window.removeEventListener("keydown", note, true);
    root.unmount();
    host.remove();
  }
});
