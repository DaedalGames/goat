import { describe, expect, it, vi } from "vitest";
import {
  applyTerminalAttachStreamEvent,
  combineTerminalSessionState,
  EMPTY_TERMINAL_BUFFER_STATE,
  INITIAL_TERMINAL_OUTPUT_CURSOR,
  nextTerminalAttachSeedState,
} from "@goat2/client/runtime/state/terminalSession";

import {
  DEFAULT_RESOLVED_KEYBINDINGS,
  compileResolvedKeybindingsConfig,
} from "@goat2/client/runtime/shared/keybindings";
import {
  shouldHandleTerminalExit,
  shouldYieldTerminalKeyEvent,
  synchronizeTerminalOutput,
  synchronizeTerminalSession,
} from "./ThreadTerminalDrawer";

describe("terminal selection actions", () => {
  it("handles an exit that lands while the terminal surface is still loading", () => {
    expect(shouldHandleTerminalExit("exited", "running", false, 1)).toBe(true);
    expect(shouldHandleTerminalExit("exited", "exited", false, 1)).toBe(false);
    expect(shouldHandleTerminalExit("closed", "running", true, 1)).toBe(false);
  });
});

const decodeOutput = (value: unknown): unknown =>
  value instanceof Uint8Array ? new TextDecoder().decode(value) : value;

it("retains visible output and selection until a replacement subscription receives its snapshot", () => {
  const terminal = {
    resetAndWrite: vi.fn(),
    write: vi.fn(),
    getSelection: vi.fn(() => "selected"),
    getSelectionCellCount: vi.fn(() => 8),
    clearSelection: vi.fn(),
  };
  const snapshot = {
    threadId: "thread",
    terminalId: "term-1",
    cwd: "/repo",
    worktreePath: null,
    status: "running" as const,
    pid: 123,
    history: "host output",
    exitCode: null,
    exitSignal: null,
    label: "Terminal 1",
    updatedAt: "2026-09-05T00:00:00.000Z",
  };
  const attached = applyTerminalAttachStreamEvent(nextTerminalAttachSeedState(), {
    type: "snapshot",
    snapshot,
  });
  const cursor = synchronizeTerminalOutput(terminal, attached, INITIAL_TERMINAL_OUTPUT_CURSOR);
  expect(decodeOutput(terminal.resetAndWrite.mock.calls.at(-1)?.[0])).toBe("host output");
  terminal.resetAndWrite.mockClear();
  terminal.clearSelection.mockClear();

  const pending = combineTerminalSessionState(
    { ...snapshot, hasRunningSubprocess: false },
    EMPTY_TERMINAL_BUFFER_STATE,
  );
  expect(pending.status).toBe("running");
  expect(synchronizeTerminalOutput(terminal, pending, cursor)).toBe(cursor);
  expect(terminal.resetAndWrite).not.toHaveBeenCalled();
  expect(terminal.write).not.toHaveBeenCalled();
  expect(terminal.clearSelection).not.toHaveBeenCalled();

  const observed = applyTerminalAttachStreamEvent(nextTerminalAttachSeedState(), {
    type: "snapshot",
    snapshot: { ...snapshot, history: "host output\nobserved output" },
  });
  const observedCursor = synchronizeTerminalOutput(terminal, observed, cursor);
  expect(decodeOutput(terminal.resetAndWrite.mock.calls.at(-1)?.[0])).toBe(
    "host output\nobserved output",
  );

  const cleared = applyTerminalAttachStreamEvent(observed, {
    type: "cleared",
    threadId: "thread",
    terminalId: "term-1",
  });
  terminal.resetAndWrite.mockClear();
  synchronizeTerminalOutput(terminal, cleared, observedCursor);
  expect(terminal.resetAndWrite).not.toHaveBeenCalled();
  expect(decodeOutput(terminal.write.mock.calls.at(-1)?.[0])).toBe("\u001b[H\u001b[2J\u001b[3J");
});

it("reports an attach failure that leaves the output unchanged", () => {
  const terminal = {
    resetAndWrite: vi.fn(),
    write: vi.fn(),
    getSelection: vi.fn(() => "selected"),
    getSelectionCellCount: vi.fn(() => 8),
    clearSelection: vi.fn(),
  };
  const previous = { ...EMPTY_TERMINAL_BUFFER_STATE, error: null };
  const failed = { ...previous, error: "Terminal attach failed" };

  expect(
    synchronizeTerminalSession(terminal, previous, failed, INITIAL_TERMINAL_OUTPUT_CURSOR),
  ).toBe(INITIAL_TERMINAL_OUTPUT_CURSOR);
  expect(terminal.write).toHaveBeenCalledWith("\r\n[terminal] Terminal attach failed\r\n");
  expect(terminal.resetAndWrite).not.toHaveBeenCalled();
  expect(terminal.getSelection).not.toHaveBeenCalled();
  expect(terminal.getSelectionCellCount).not.toHaveBeenCalled();
  expect(terminal.clearSelection).not.toHaveBeenCalled();
});

describe("shouldYieldTerminalKeyEvent (#8)", () => {
  const key = (
    keyName: string,
    mods: Partial<{
      code: string;
      metaKey: boolean;
      ctrlKey: boolean;
      altKey: boolean;
      shiftKey: boolean;
      repeat: boolean;
    }> = {},
  ) => ({
    key: keyName,
    code: mods.code ?? keyName,
    metaKey: mods.metaKey ?? false,
    ctrlKey: mods.ctrlKey ?? false,
    altKey: mods.altKey ?? false,
    shiftKey: mods.shiftKey ?? false,
    repeat: mods.repeat ?? false,
  });

  it("yields F6 / Shift+F6 / Mod+F6 workspace focus chords (including repeat) so Ghostty never types ~", () => {
    for (const platform of ["MacIntel", "Linux x86_64"]) {
      expect(shouldYieldTerminalKeyEvent(key("F6"), DEFAULT_RESOLVED_KEYBINDINGS, {}, platform)).toBe(true);
      expect(shouldYieldTerminalKeyEvent(key("F6", { repeat: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, platform)).toBe(true);
      expect(shouldYieldTerminalKeyEvent(key("F6", { shiftKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, platform)).toBe(true);
      expect(
        shouldYieldTerminalKeyEvent(
          key("F6", platform === "MacIntel" ? { metaKey: true } : { ctrlKey: true }),
          DEFAULT_RESOLVED_KEYBINDINGS,
          {},
          platform,
        ),
      ).toBe(true);
      expect(
        shouldYieldTerminalKeyEvent(
          key("F6", platform === "MacIntel" ? { metaKey: true, shiftKey: true } : { ctrlKey: true, shiftKey: true }),
          DEFAULT_RESOLVED_KEYBINDINGS,
          {},
          platform,
        ),
      ).toBe(true);
    }
  });

  it("yields workspace/right-panel/terminalFocus chords while preserving PTY control keys", () => {
    // macOS Cmd chords active in terminal
    expect(shouldYieldTerminalKeyEvent(key("b", { code: "KeyB", metaKey: true, altKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("b", { code: "KeyB", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("o", { code: "KeyO", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("\\", { code: "Backslash", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("j", { code: "KeyJ", metaKey: true, shiftKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("t", { code: "KeyT", metaKey: true, shiftKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("j", { code: "KeyJ", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("d", { code: "KeyD", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("n", { code: "KeyN", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("[", { code: "BracketLeft", metaKey: true, shiftKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(true);
    expect(shouldYieldTerminalKeyEvent(key("1", { code: "Digit1", metaKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, { isDesktop: true, isWeb: false, modelPickerOpen: false }, "MacIntel")).toBe(true);

    // Custom rightPanel.toggleMaximized binding yields in terminal
    const withMaximize = [
      ...DEFAULT_RESOLVED_KEYBINDINGS,
      ...compileResolvedKeybindingsConfig([{ key: "mod+shift+y", command: "rightPanel.toggleMaximized" }]),
    ];
    expect(shouldYieldTerminalKeyEvent(key("y", { code: "KeyY", metaKey: true, shiftKey: true }), withMaximize, {}, "MacIntel")).toBe(true);

    // Linux/Windows Ctrl+B (tmux), Ctrl+O (shell), Ctrl+\ (SIGQUIT), Ctrl+C, Escape, and plain typing stay in PTY
    expect(shouldYieldTerminalKeyEvent(key("b", { code: "KeyB", ctrlKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "Linux x86_64")).toBe(false);
    expect(shouldYieldTerminalKeyEvent(key("o", { code: "KeyO", ctrlKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "Linux x86_64")).toBe(false);
    expect(shouldYieldTerminalKeyEvent(key("\\", { code: "Backslash", ctrlKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "Linux x86_64")).toBe(false);
    expect(shouldYieldTerminalKeyEvent(key("c", { code: "KeyC", ctrlKey: true }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "Linux x86_64")).toBe(false);
    expect(shouldYieldTerminalKeyEvent(key("Escape"), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(false);
    expect(shouldYieldTerminalKeyEvent(key("a", { code: "KeyA" }), DEFAULT_RESOLVED_KEYBINDINGS, {}, "MacIntel")).toBe(false);
  });
});
