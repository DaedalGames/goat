// @vitest-environment jsdom
import type { MouseEvent as ReactMouseEvent } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { isDiffHeaderSelectionClick } from "./DiffPanel.tsx";

afterEach(() => {
  window.getSelection()?.removeAllRanges();
  document.body.innerHTML = "";
});

function makeReactClick(
  currentTarget: HTMLElement,
  detail = 1,
  composedPath: EventTarget[] = [currentTarget],
): ReactMouseEvent<HTMLElement> {
  return {
    detail,
    currentTarget,
    nativeEvent: { composedPath: () => composedPath },
  } as unknown as ReactMouseEvent<HTMLElement>;
}

describe("isDiffHeaderSelectionClick (#11d)", () => {
  it("blocks header click when dragging to select text inside a light DOM diff header", () => {
    const wrapper = document.createElement("div");
    const header = document.createElement("div");
    header.setAttribute("data-diffs-header", "");
    const title = document.createElement("span");
    title.setAttribute("data-title", "");
    const text = document.createTextNode("src/components/DiffPanel.tsx");
    title.appendChild(text);
    header.appendChild(title);
    wrapper.appendChild(header);
    document.body.appendChild(wrapper);

    // No selection -> normal click proceeds.
    expect(isDiffHeaderSelectionClick(makeReactClick(wrapper), [title, header, wrapper])).toBe(false);

    // Non-collapsed selection inside the header -> click is ignored so drag-select doesn't collapse/open.
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, 14);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    expect(isDiffHeaderSelectionClick(makeReactClick(wrapper), [title, header, wrapper])).toBe(true);

    // Keyboard activation (detail === 0) is never blocked by selection.
    expect(isDiffHeaderSelectionClick(makeReactClick(wrapper, 0), [title, header, wrapper])).toBe(false);
  });

  it("blocks header click when selection lives inside a Pierre Shadow DOM root", () => {
    const wrapper = document.createElement("div");
    const host = document.createElement("diffs-container");
    const shadow = host.shadowRoot ?? host.attachShadow({ mode: "open" });
    const header = document.createElement("div");
    header.setAttribute("data-diffs-header", "");
    const title = document.createElement("span");
    title.setAttribute("data-title", "");
    title.textContent = "apps/web/src/components/DiffPanel.tsx";
    header.appendChild(title);
    shadow.appendChild(header);
    wrapper.appendChild(host);
    document.body.appendChild(wrapper);

    // Emulate Chromium ShadowRoot.getSelection() returning a non-collapsed selection.
    Object.defineProperty(shadow, "getSelection", {
      configurable: true,
      value: () => ({ isCollapsed: false, rangeCount: 1 }),
    });

    expect(
      isDiffHeaderSelectionClick(makeReactClick(wrapper), [title, header, shadow, host, wrapper]),
    ).toBe(true);
  });
});
