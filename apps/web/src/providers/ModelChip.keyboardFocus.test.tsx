// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { demoProviderEntries } from "../host/fakeProviders.ts";
import { ProvidersProvider } from "./context.tsx";
import type { HostProviderPort } from "./hostProviderPort.ts";
import { ModelChip, type Selection } from "./ModelChip.tsx";
import type { ServerProviderEntry } from "./wire.ts";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let cleanup: (() => void) | null = null;
const origScrollIntoView = HTMLElement.prototype.scrollIntoView;

function makePort(entries: ServerProviderEntry[]): HostProviderPort {
  return {
    subscribe: (listener: (list: ReadonlyArray<ServerProviderEntry>) => void) => {
      listener(entries);
      return () => {};
    },
    onRefused: () => () => {},
    watchState: () => () => {},
    call: vi.fn().mockResolvedValue(undefined) as unknown as HostProviderPort["call"],
  } as unknown as HostProviderPort;
}

function keyDownEvent(key: string): KeyboardEvent {
  return new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
}

beforeAll(() => import("./deferredModelPicker.ts").then((m) => m.ModelPicker.preload()));

beforeEach(() => {
  document.body.innerHTML = "";
  HTMLElement.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  HTMLElement.prototype.scrollIntoView = origScrollIntoView;
  vi.restoreAllMocks();
});

describe("ModelChip keyboard open focus & Escape restoration (P1 #7)", () => {
  const entries = demoProviderEntries("2026-11-30T11:55:00.000Z");
  const initialSelection: Selection = { instanceId: "codex", model: "gpt-6.1-sol" };

  it("moves focus out of the composer into the picker on keyboard openRequestNonce and restores focus to composer on Escape", () => {
    let bumpNonce!: () => void;
    const composerEnters = vi.fn();
    const port = makePort(entries);

    function Harness() {
      const [nonce, setNonce] = useState(0);
      bumpNonce = () => setNonce((n) => n + 1);
      return (
        <ProvidersProvider port={port}>
          <div>
            <textarea
              data-test-composer=""
              onKeyDown={(e) => { if (e.key === "Enter") composerEnters(); }}
            />
            <ModelChip
              selection={initialSelection}
              onChange={vi.fn()}
              label="Thread"
              openRequestNonce={nonce}
            />
          </div>
        </ProvidersProvider>
      );
    }

    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<Harness />));
    cleanup = () => { act(() => root.unmount()); host.remove(); };

    const composer = host.querySelector<HTMLTextAreaElement>("[data-test-composer]")!;
    composer.focus();
    expect(document.activeElement).toBe(composer);

    // Keyboard open (Cmd+Shift+M / /model increments openRequestNonce)
    act(() => { bumpNonce(); });
    const popup = document.querySelector<HTMLElement>("[data-model-chip-popup]");
    const panel = document.querySelector<HTMLElement>("[data-model-panel]");
    expect(popup).not.toBeNull();
    expect(panel).not.toBeNull();
    // [data-model-panel] MUST stay a direct child of [data-goat2-popup] so popupPolish.css max-height constraints apply
    expect(panel!.parentElement).toBe(popup);

    // Focus MUST leave the composer and land directly on the selected model row (never search or Favorites rail)
    expect(document.activeElement).not.toBe(composer);
    expect(panel!.contains(document.activeElement)).toBe(true);
    expect((document.activeElement as HTMLElement).matches('button[data-model-row][aria-pressed="true"]')).toBe(true);
    const search = document.querySelector<HTMLInputElement>('input[aria-label="Search models"]');
    expect(document.activeElement).not.toBe(search);

    // Pressing Enter while the picker is focused must NOT hit the composer behind it
    act(() => {
      (document.activeElement as HTMLElement).dispatchEvent(keyDownEvent("Enter"));
    });
    expect(composerEnters).not.toHaveBeenCalled();

    // Pressing Escape closes the picker AND restores focus directly back to the composer
    act(() => {
      document.dispatchEvent(keyDownEvent("Escape"));
    });
    expect(document.querySelector("[data-model-panel]")).toBeNull();
    expect(document.activeElement).toBe(composer);
  });

  it("restores focus to the trigger button (never document.body) when Escape closes a click-opened picker", () => {
    const port = makePort(entries);
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(
      <ProvidersProvider port={port}>
        <ModelChip selection={initialSelection} onChange={vi.fn()} label="Thread" />
      </ProvidersProvider>,
    ));
    cleanup = () => { act(() => root.unmount()); host.remove(); };

    const trigger = host.querySelector<HTMLButtonElement>("button[data-model-chip-trigger]")!;
    trigger.focus();
    act(() => { trigger.click(); });
    expect(document.querySelector("[data-model-panel]")).not.toBeNull();

    // ArrowDown into a model row inside the popup
    act(() => { trigger.dispatchEvent(keyDownEvent("ArrowDown")); });
    const activeRow = document.activeElement as HTMLElement;
    expect(activeRow.matches("button[data-model-row]")).toBe(true);

    // Escape closes the popup and restores focus to trigger (not document.body)
    act(() => { document.dispatchEvent(keyDownEvent("Escape")); });
    expect(document.querySelector("[data-model-panel]")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("restores focus to trigger (never document.body) when opened while document.body is active, and focuses row if openRequestNonce fires while already open (C-Gate P1 #2)", () => {
    let bumpNonce!: () => void;
    const port = makePort(entries);
    function Harness() {
      const [nonce, setNonce] = useState(0);
      bumpNonce = () => setNonce((n) => n + 1);
      return (
        <ProvidersProvider port={port}>
          <ModelChip selection={initialSelection} onChange={vi.fn()} label="Thread" openRequestNonce={nonce} />
        </ProvidersProvider>
      );
    }

    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<Harness />));
    cleanup = () => { act(() => root.unmount()); host.remove(); };

    const trigger = host.querySelector<HTMLButtonElement>("button[data-model-chip-trigger]")!;

    // 1. Click trigger while document.activeElement === document.body (macOS/WebKit click on button)
    expect(document.activeElement).toBe(document.body);
    act(() => { trigger.click(); });
    expect(document.querySelector("[data-model-panel]")).not.toBeNull();
    // Increment openRequestNonce while already open -> moves focus into selected model row
    act(() => { bumpNonce(); });
    expect((document.activeElement as HTMLElement).matches('button[data-model-row][aria-pressed="true"]')).toBe(true);
    // Escape must restore focus to trigger, NOT document.body
    act(() => { document.dispatchEvent(keyDownEvent("Escape")); });
    expect(document.querySelector("[data-model-panel]")).toBeNull();
    expect(document.activeElement).toBe(trigger);

    // 2. Keyboard openRequestNonce while document.activeElement === document.body
    trigger.blur();
    expect(document.activeElement).toBe(document.body);
    act(() => { bumpNonce(); });
    expect((document.activeElement as HTMLElement).matches('button[data-model-row][aria-pressed="true"]')).toBe(true);
    act(() => { document.dispatchEvent(keyDownEvent("Escape")); });
    expect(document.querySelector("[data-model-panel]")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });
});
