// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { item, line } from "../host/fakeHost.ts";
import { closeThreadFind, openThreadFind, useThreadFindStore } from "../components/chat/threadFindStore.ts";
import { projectGoat2Thread } from "./testing/projectGoat2Thread.ts";
import { ThreadFind } from "./ThreadFind.tsx";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const time = "2026-12-29T01:00:00.000Z";
const items = projectGoat2Thread({
  threadId: "t",
  streaming: {},
  lines: [
    line(1, time, { type: "run.started", runId: "r-1", inputIds: [], generation: 1, engineRef: null }),
    line(2, time, {
      type: "item.completed",
      runId: "r-1",
      engineLocator: null,
      item: item("t", "r-1", "item-0", time, {
        type: "assistant_message",
        messageId: "m-0",
        text: "hello world needle",
        streaming: false,
      }),
    }),
  ],
}).visibleTurnItems;

afterEach(() => {
  closeThreadFind();
  document.body.innerHTML = "";
});

function mountThreadFind() {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => openThreadFind("t"));
  act(() => {
    root.render(
      createElement(ThreadFind, {
        enabled: true,
        threadKey: "t",
        items,
        hasOlder: false,
        loading: false,
        pageError: null,
        onLoadOlder: () => {},
        connected: true,
        children: null,
      }),
    );
  });
  return { host, unmount: () => act(() => root.unmount()) };
}

function dispatchEscape(target: EventTarget): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key: "Escape",
    bubbles: true,
    cancelable: true,
    composed: true,
  });
  act(() => {
    target.dispatchEvent(event);
  });
  return event;
}

describe("ThreadFind Escape surface exemptions (#9a)", () => {
  it("does not hijack Escape pressed inside terminal surfaces (Ghostty / xterm / terminal owner)", () => {
    const { unmount } = mountThreadFind();
    const selectors = [
      { attr: "data-terminal-surface", value: "true" },
      { attr: "data-ghostty-terminal", value: "true" },
      { attr: "data-terminal-owner", value: "right-panel" },
      { className: "xterm" },
    ];
    for (const spec of selectors) {
      const container = document.createElement("div");
      if ("attr" in spec && spec.attr) container.setAttribute(spec.attr, spec.value ?? "");
      if ("className" in spec && spec.className) container.className = spec.className;
      const textarea = document.createElement("textarea");
      container.appendChild(textarea);
      document.body.appendChild(container);

      const event = dispatchEscape(textarea);
      expect(event.defaultPrevented).toBe(false);
      expect(useThreadFindStore.getState().threadKey).toBe("t");
      container.remove();
    }
    unmount();
  });

  it("does not hijack Escape pressed inside file/code/markdown editors or diff comment annotations", () => {
    const { unmount } = mountThreadFind();

    // Diff comment editor
    const diffComment = document.createElement("div");
    diffComment.setAttribute("data-diff-comment-annotation", "");
    const commentTextarea = document.createElement("textarea");
    diffComment.appendChild(commentTextarea);
    document.body.appendChild(diffComment);
    expect(dispatchEscape(commentTextarea).defaultPrevented).toBe(false);
    expect(useThreadFindStore.getState().threadKey).toBe("t");
    diffComment.remove();

    // Markdown WYSIWYG editor
    const wysiwyg = document.createElement("div");
    wysiwyg.setAttribute("data-file-markdown-wysiwyg", "");
    const canvas = document.createElement("div");
    canvas.setAttribute("contenteditable", "true");
    wysiwyg.appendChild(canvas);
    document.body.appendChild(wysiwyg);
    expect(dispatchEscape(canvas).defaultPrevented).toBe(false);
    expect(useThreadFindStore.getState().threadKey).toBe("t");
    wysiwyg.remove();

    // CodeMirror editor
    const cm = document.createElement("div");
    cm.className = "cm-editor";
    const cmContent = document.createElement("div");
    cmContent.setAttribute("contenteditable", "true");
    cm.appendChild(cmContent);
    document.body.appendChild(cm);
    expect(dispatchEscape(cmContent).defaultPrevented).toBe(false);
    expect(useThreadFindStore.getState().threadKey).toBe("t");
    cm.remove();

    // Pierre Shadow DOM file editor (<diffs-container> with [data-content])
    const filesSurface = document.createElement("div");
    filesSurface.setAttribute("data-files-surface", "");
    const diffsHost = document.createElement("diffs-container");
    const shadow = diffsHost.attachShadow({ mode: "open" });
    const content = document.createElement("div");
    content.setAttribute("data-content", "");
    content.setAttribute("contenteditable", "true");
    shadow.appendChild(content);
    filesSurface.appendChild(diffsHost);
    document.body.appendChild(filesSurface);
    expect(dispatchEscape(content).defaultPrevented).toBe(false);
    expect(useThreadFindStore.getState().threadKey).toBe("t");
    filesSurface.remove();

    unmount();
  });

  it("still closes ThreadFind when Escape is pressed inside the find bar, timeline body, or main composer", () => {
    const { host, unmount } = mountThreadFind();
    const input = host.querySelector<HTMLInputElement>('input[aria-label="Find in thread"]')!;
    const event = dispatchEscape(input);
    expect(event.defaultPrevented).toBe(true);
    expect(useThreadFindStore.getState().threadKey).toBeNull();
    unmount();

    // Main thread composer (.composer-tiptap.ProseMirror[data-goat2-composer-editor="true"]) must close Find
    // instead of letting Escape fall through to Tier-8 stop_turn.
    const second = mountThreadFind();
    const composer = document.createElement("div");
    composer.className = "composer-tiptap ProseMirror";
    composer.setAttribute("data-goat2-composer-editor", "true");
    composer.setAttribute("contenteditable", "true");
    document.body.appendChild(composer);
    const composerEvent = dispatchEscape(composer);
    expect(composerEvent.defaultPrevented).toBe(true);
    expect(useThreadFindStore.getState().threadKey).toBeNull();
    composer.remove();
    second.unmount();
  });
});
