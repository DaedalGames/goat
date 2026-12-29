// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { scopeThreadRef } from "@goat2/client/scoped-refs";
import { ThreadId } from "@goat2/contracts";
import { GOAT2_ENVIRONMENT_ID } from "../environment";
import { HostClient } from "../host/client.ts";
import { demoWorld } from "../host/demoWorld.ts";
import { FakeHost } from "../host/fakeHost.ts";
import { HostProvider } from "../host/HostProvider.tsx";
import { memoryStorage } from "../host/outbox.ts";
import { V1Boundary } from "../V1Boundary.tsx";
import { V1FilesSurface } from "./V1FilesSurface.tsx";

// Stub heavy child panels so jsdom verifies V1FilesSurface selection persistence cleanly.
vi.mock("../components/files/FileBrowserPanel", () => ({
  default: ({ onOpenFile, selectedPath }: { onOpenFile: (path: string) => void; selectedPath: string | null }) =>
    createElement(
      "div",
      { "data-mock-file-tree": "", "data-selected-path": selectedPath ?? "" },
      createElement("button", { type: "button", "data-pick-file": "src/a.ts", onClick: () => onOpenFile("src/a.ts") }, "a.ts"),
      createElement("button", { type: "button", "data-pick-file": "src/b.ts", onClick: () => onOpenFile("src/b.ts") }, "b.ts"),
    ),
}));

vi.mock("../components/files/FilePreviewPanel", () => ({
  default: ({ relativePath }: { relativePath: string }) =>
    createElement("div", { "data-mock-file-preview": relativePath }, relativePath),
}));

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;
let client: HostClient;

beforeEach(() => {
  if (typeof window.matchMedia !== "function") {
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      value: () => ({
        matches: false,
        media: "",
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }),
    });
  }
  if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
  }
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  client = new HostClient(new FakeHost(demoWorld(), {}), {
    outbox: memoryStorage(),
    cache: null,
    demo: "test",
  });
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  client.close();
  container.remove();
  localStorage.clear();
});

const threadRef = scopeThreadRef(GOAT2_ENVIRONMENT_ID, ThreadId.make("t-files-persist"));

async function renderSurface(props: {
  surfaceId: string;
  initialPath?: string | null;
  initialLine?: number | null;
  initialRevealId?: number;
}) {
  await act(async () => {
    root.render(
      <HostProvider value={{ client, now: () => new Date(), desktop: false, build: null }}>
        <V1Boundary>
          <V1FilesSurface cwd="/demo/web-dashboard" threadRef={threadRef} {...props} />
        </V1Boundary>
      </HostProvider>,
    );
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("V1FilesSurface selected file persistence per surfaceId (#11b)", () => {
  it("restores the selected file across unmount/remount for the same surfaceId and isolates other surfaces", async () => {
    await renderSurface({ surfaceId: "files-tab-1" });
    expect(container.querySelector("[data-mock-file-preview]")).toBeNull();

    await act(async () => {
      container.querySelector<HTMLButtonElement>('[data-pick-file="src/b.ts"]')!.click();
      await Promise.resolve();
    });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/b.ts");

    // Simulate switching away to Diff/Terminal tab (unmount) and returning (remount).
    act(() => {
      root.unmount();
    });
    root = createRoot(container);
    await renderSurface({ surfaceId: "files-tab-1" });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/b.ts");

    // A different surfaceId starts empty without leaking files-tab-1's selection.
    act(() => {
      root.unmount();
    });
    root = createRoot(container);
    await renderSurface({ surfaceId: "files-tab-2" });
    expect(container.querySelector("[data-mock-file-preview]")).toBeNull();
  });

  it("does not overwrite a user's later file pick with a stale initialPath on remount", async () => {
    await renderSurface({
      surfaceId: "files-tab-link",
      initialPath: "src/a.ts",
      initialLine: 12,
      initialRevealId: 1,
    });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/a.ts");

    // User picks another file in the tree.
    await act(async () => {
      container.querySelector<HTMLButtonElement>('[data-pick-file="src/b.ts"]')!.click();
      await Promise.resolve();
    });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/b.ts");

    // Remount with the same stale initialPath/initialRevealId props -> keeps src/b.ts!
    act(() => {
      root.unmount();
    });
    root = createRoot(container);
    await renderSurface({
      surfaceId: "files-tab-link",
      initialPath: "src/a.ts",
      initialLine: 12,
      initialRevealId: 1,
    });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/b.ts");

    // A newer link click (initialRevealId=2) DOES reveal the newly linked file.
    await renderSurface({
      surfaceId: "files-tab-link",
      initialPath: "src/a.ts",
      initialLine: 25,
      initialRevealId: 2,
    });
    expect(container.querySelector("[data-mock-file-preview]")?.getAttribute("data-mock-file-preview")).toBe("src/a.ts");
  });
});
