// @vitest-environment jsdom
import { act, createElement, useRef, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ComposerPromptEditor, type ComposerEditorHandle } from "./ComposerPromptEditor.tsx";
import { DESKTOP_PASTE_AS_TEXT_EVENT } from "./largePaste.ts";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;

function createClipboardEvent(opts: { plain?: string; html?: string; files?: File[] }): ClipboardEvent {
  const event = new Event("paste", { bubbles: true, cancelable: true }) as ClipboardEvent;
  const clipboardData = {
    getData: (type: string) => (type === "text/plain" ? (opts.plain ?? "") : type === "text/html" ? (opts.html ?? "") : ""),
    files: opts.files ?? [],
    items: [],
    types: [
      ...(opts.plain !== undefined ? ["text/plain"] : []),
      ...(opts.html !== undefined ? ["text/html"] : []),
    ],
  };
  Object.defineProperty(event, "clipboardData", { value: clipboardData });
  return event;
}

beforeEach(() => {
  window.localStorage.clear();
  if (typeof window.matchMedia !== "function") {
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      configurable: true,
      value: (query: string) => ({
        matches: false, media: query, onchange: null,
        addListener: () => {}, removeListener: () => {},
        addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => false,
      }),
    });
  }
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

describe("ComposerPromptEditor Korean IME Mod+Enter & deferred flush (P1 #5a)", () => {
  it("submits on Ctrl+Enter during active Korean IME composition in mod-enter mode and flushes deferred Hangul", () => {
    const submitted: Array<{ text: string; alternate: boolean }> = [];
    const changes: string[] = [];
    let handle: ComposerEditorHandle | null = null;

    function Harness() {
      const [value, setValue] = useState("안녕");
      const ref = useRef<ComposerEditorHandle | null>(null);
      return createElement(ComposerPromptEditor, {
        ref: (inst) => { ref.current = inst; handle = inst; },
        value,
        placeholder: "Message",
        sendShortcut: "mod-enter",
        onChange: (next) => { changes.push(next); setValue(next); },
        onSubmit: (opts) => submitted.push({ text: ref.current?.getValue() ?? value, alternate: opts?.alternateModifier === true }),
      });
    }

    act(() => root.render(createElement(Harness)));
    const textbox = host.querySelector<HTMLElement>('[role="textbox"]')!;

    // Simulate active IME composition (view.composing = true) with an intermediate deferred Hangul update
    act(() => {
      textbox.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      handle!.insertText("하세요");
    });
    // Plain Enter during composition must NOT submit
    act(() => {
      textbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, keyCode: 229, bubbles: true, cancelable: true }));
    });
    expect(submitted).toEqual([]);

    // Ctrl+Enter during active IME composition MUST flush and submit the full Korean text
    const modEnter = new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, isComposing: true, keyCode: 229, bubbles: true, cancelable: true });
    act(() => {
      textbox.dispatchEvent(modEnter);
    });
    expect(modEnter.defaultPrevented).toBe(true);
    expect(submitted).toEqual([{ text: "안녕하세요", alternate: false }]);
    expect(changes.at(-1)).toBe("안녕하세요");
  });

  it("flushes deferred IME Hangul before Mod+S stash and on blur (thread switch)", () => {
    const stashedValues: string[] = [];
    let latestValue = "초안";
    let handle: ComposerEditorHandle | null = null;

    function Harness() {
      const [value, setValue] = useState("초안");
      return createElement(ComposerPromptEditor, {
        ref: (inst) => { handle = inst; },
        value,
        placeholder: "Message",
        onChange: (next) => { latestValue = next; setValue(next); },
        onSubmit: () => {},
        onStash: () => { stashedValues.push(latestValue); return true; },
      });
    }

    act(() => root.render(createElement(Harness)));
    const textbox = host.querySelector<HTMLElement>('[role="textbox"]')!;

    // Deferred Hangul during composition -> Mod+S must flush BEFORE onStash runs
    act(() => {
      textbox.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      handle!.insertText("완성");
    });
    expect(latestValue).toBe("초안"); // still deferred while composing
    act(() => {
      textbox.dispatchEvent(new KeyboardEvent("keydown", { key: "s", code: "KeyS", ctrlKey: true, isComposing: true, bubbles: true, cancelable: true }));
    });
    expect(latestValue).toBe("초안완성");
    expect(stashedValues).toEqual(["초안완성"]);

    // Deferred Hangul during composition -> blur (clicking another thread) must flush before thread switch
    act(() => {
      handle!.insertText("추가");
    });
    expect(latestValue).toBe("초안완성"); // deferred while still composing
    act(() => {
      textbox.dispatchEvent(new FocusEvent("blur", { bubbles: true }));
    });
    expect(latestValue).toBe("초안완성추가");
  });

  it("clears the editor DOM when onStash or onSubmit clears React state during active IME composition (C-Gate P1 #1) and supports Linux/Win Process Enter", () => {
    const stashed: string[] = [];
    const submitted: string[] = [];
    let handle: ComposerEditorHandle | null = null;

    function ClearOnStateHarness() {
      const [value, setValue] = useState("안녕");
      const latestRef = useRef(value);
      latestRef.current = value;
      return createElement(ComposerPromptEditor, {
        ref: (inst) => { handle = inst; },
        value,
        placeholder: "Message",
        sendShortcut: "mod-enter",
        onChange: (next) => { latestRef.current = next; setValue(next); },
        onSubmit: () => { submitted.push(latestRef.current); setValue(""); },
        onStash: () => { stashed.push(latestRef.current); setValue(""); return true; },
      });
    }

    act(() => root.render(createElement(ClearOnStateHarness)));
    const textbox = host.querySelector<HTMLElement>('[role="textbox"]')!;

    // 1. Mod+S stash during active composition clears via React state (no imperative setValue(""))
    act(() => {
      textbox.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      handle!.insertText("하세요");
    });
    act(() => {
      textbox.dispatchEvent(new KeyboardEvent("keydown", { key: "s", code: "KeyS", ctrlKey: true, isComposing: true, bubbles: true, cancelable: true }));
    });
    expect(stashed).toEqual(["안녕하세요"]);
    expect(handle!.getValue()).toBe("");
    expect(textbox.textContent).toBe("");

    // 2. Mod+Enter submit during active composition (including Linux/Win key="Process", code="Enter", keyCode=229) clears via React state
    act(() => {
      handle!.setValue("테스트");
      textbox.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      handle!.insertText("중");
    });
    const processEnter = new KeyboardEvent("keydown", { key: "Process", code: "Enter", keyCode: 229, ctrlKey: true, isComposing: true, bubbles: true, cancelable: true });
    act(() => {
      textbox.dispatchEvent(processEnter);
    });
    expect(processEnter.defaultPrevented).toBe(true);
    expect(submitted).toEqual(["테스트중"]);
    expect(handle!.getValue()).toBe("");
    expect(textbox.textContent).toBe("");
  });
});

describe("composerPasteDispatch Finder non-media file paste (P1 #6)", () => {
  it("attaches Finder-copied PDF, CSV, ZIP, and code files when plainText is only their filenames", () => {
    const pastedFiles: File[][] = [];
    let handle: ComposerEditorHandle | null = null;

    function Harness() {
      const [value, setValue] = useState("");
      return createElement(ComposerPromptEditor, {
        ref: (inst) => { handle = inst; },
        value,
        placeholder: "Message",
        onChange: setValue,
        onSubmit: () => {},
        onPasteFiles: (files) => pastedFiles.push([...files]),
      });
    }

    act(() => root.render(createElement(Harness)));
    const textbox = host.querySelector<HTMLElement>('[role="textbox"]')!;

    // Single Finder non-media file: report.pdf
    const pdf = new File(["%PDF-1.4"], "report.pdf", { type: "application/pdf" });
    const pdfPaste = createClipboardEvent({ plain: "report.pdf", html: "", files: [pdf] });
    act(() => { textbox.dispatchEvent(pdfPaste); });
    expect(pdfPaste.defaultPrevented).toBe(true);
    expect(pastedFiles).toHaveLength(1);
    expect(pastedFiles[0]?.map((f) => f.name)).toEqual(["report.pdf"]);
    expect(handle!.getValue()).toBe("");

    // Multi-file Finder copy: data.csv + archive.zip + app.ts
    const csv = new File(["a,b\n1,2"], "data.csv", { type: "text/csv" });
    const zip = new File(["PK"], "archive.zip", { type: "application/zip" });
    const code = new File(["export const x = 1;"], "app.ts", { type: "text/plain" });
    const multiPaste = createClipboardEvent({ plain: "data.csv\narchive.zip\napp.ts", html: "", files: [csv, zip, code] });
    act(() => { textbox.dispatchEvent(multiPaste); });
    expect(multiPaste.defaultPrevented).toBe(true);
    expect(pastedFiles).toHaveLength(2);
    expect(pastedFiles[1]?.map((f) => f.name)).toEqual(["data.csv", "archive.zip", "app.ts"]);
    expect(handle!.getValue()).toBe("");

    // Cmd/Ctrl+Shift+V (paste as plain text) still pastes the filename as text instead of attaching
    act(() => {
      window.dispatchEvent(new Event(DESKTOP_PASTE_AS_TEXT_EVENT));
      textbox.dispatchEvent(createClipboardEvent({ plain: "report.pdf", html: "", files: [pdf] }));
    });
    expect(pastedFiles).toHaveLength(2);
    expect(handle!.getValue()).toBe("report.pdf");
  });
});
