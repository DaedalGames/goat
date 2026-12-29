// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { attachTimelineViewport } from "./timelineViewport.ts";

afterEach(() => {
  window.getSelection()?.removeAllRanges();
  document.body.innerHTML = "";
});

function createScrollableNode(): { node: HTMLDivElement; textNode: Text } {
  const node = document.createElement("div");
  const paragraph = document.createElement("p");
  const textNode = document.createTextNode("Streaming assistant message text to copy");
  paragraph.appendChild(textNode);
  node.appendChild(paragraph);
  document.body.appendChild(node);
  Object.defineProperty(node, "scrollHeight", { configurable: true, get: () => 2000 });
  Object.defineProperty(node, "clientHeight", { configurable: true, get: () => 500 });
  Object.defineProperty(node, "scrollTop", { configurable: true, get: () => 1500, set: () => {} });
  Object.defineProperty(node, "offsetWidth", { configurable: true, get: () => 800 });
  Object.defineProperty(node, "clientWidth", { configurable: true, get: () => 784 });
  node.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      right: 800,
      bottom: 500,
      width: 800,
      height: 500,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
  return { node, textNode };
}

describe("timelineViewport drag-selection pause (#11a)", () => {
  it("pauses live follow/end-pin while dragging or holding a text selection inside the timeline", () => {
    const { node, textNode } = createScrollableNode();
    const viewport = attachTimelineViewport(node);
    const changes: boolean[] = [];
    const unsubscribe = viewport.onSelectionActiveChange?.((active) => changes.push(active));

    expect(viewport.isSelectionActive?.()).toBe(false);

    // Bare click (0px drag, no selection) must NOT pause follow.
    node.firstElementChild!.dispatchEvent(
      new MouseEvent("pointerdown", { button: 0, clientX: 100, clientY: 100, bubbles: true }),
    );
    window.dispatchEvent(new MouseEvent("pointerup", { button: 0, clientX: 100, clientY: 100 }));
    expect(viewport.isSelectionActive?.()).toBe(false);

    // Drag gesture (>= 3px) pauses immediately before pointerup.
    node.firstElementChild!.dispatchEvent(
      new MouseEvent("pointerdown", { button: 0, clientX: 100, clientY: 100, bubbles: true }),
    );
    window.dispatchEvent(
      new MouseEvent("pointermove", { button: 0, buttons: 1, clientX: 140, clientY: 100 }),
    );
    expect(viewport.isSelectionActive?.()).toBe(true);
    expect(changes).toContain(true);

    // Create a non-collapsed DOM text selection inside the timeline, then release pointer.
    const range = document.createRange();
    range.setStart(textNode, 0);
    range.setEnd(textNode, 15);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    document.dispatchEvent(new Event("selectionchange"));
    window.dispatchEvent(new MouseEvent("pointerup", { button: 0, clientX: 140, clientY: 100 }));

    // Remains paused while text selection is still highlighted for Cmd+C.
    expect(viewport.isSelectionActive?.()).toBe(true);

    // Clearing selection resumes live follow.
    sel.removeAllRanges();
    document.dispatchEvent(new Event("selectionchange"));
    expect(viewport.isSelectionActive?.()).toBe(false);
    expect(changes.at(-1)).toBe(false);

    unsubscribe?.();
    viewport.dispose();
  });
});
