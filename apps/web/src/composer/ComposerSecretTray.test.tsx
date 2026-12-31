// @vitest-environment jsdom
// A key on its way into a message, through the real editor: it waits in the bar until the person decides.
import { act, createRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { registerVisibleSecretCard, secretRequestDraftKey, secretRequestDrafts } from "../dock/secretRequestDraftStore.ts";
import { HostProvider } from "../host/HostProvider.tsx";
import type { HostClient } from "../host/client.ts";
import { V1I18n } from "../i18n.tsx";
import { ComposerPromptEditor, type ComposerEditorHandle } from "./ComposerPromptEditor.tsx";
import { clearComposerDraft, composerDraftKeyForThread, flushComposerDraftPersistence, getComposerDraft, setComposerDraft } from "./composerDraftStore.ts";
import { readDraftChips } from "./composerDraftChips.ts";
import { withoutExpiredSecrets } from "./composerSecretAtom.ts";
import { closeAddSecretDialog, dismissSentSecretNotice, noteSentSecrets } from "./composerSecretUi.ts";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const THREAD = "thr_tray_test";
const DRAFT = composerDraftKeyForThread(THREAD);
const KEY = "ghp_abcdefghij1234567890klmnop";
const OTHER_KEY = "sk-proj-99887766554433221100abcd";
const HELD = "secret-ref:0123456789abcdef0123456789abcdef";

let cleanup: (() => void) | null = null;
afterEach(() => {
  act(() => {
    closeAddSecretDialog();
    dismissSentSecretNotice("draft:" + THREAD);
  });
  cleanup?.();
  cleanup = null;
  clearComposerDraft(DRAFT);
  window.localStorage.clear();
  document.body.innerHTML = "";
});

type Answer = { ok: boolean; value?: unknown; error?: { reason: string; message: string } };

function mount(options: { readonly hold?: () => Answer; readonly create?: (name: string) => Answer; readonly identity?: string } = {}) {
  const created: Array<{ name: unknown; value: unknown }> = [];
  const holdComposerSecret = vi.fn(async (_thread: string, _value: string, _id: string) => options.hold?.() ?? { ok: false, error: { reason: "not_available", message: "" } });
  const client = {
    getSnapshot: () => ({ connection: "open", state: { cards: {} } }),
    subscribe: () => () => {},
    setDocumentHidden: () => {},
    watchHostStatus: (cb: (status: Record<string, unknown>) => void) => (cb({ secrets: true }), () => {}),
    holdComposerSecret,
    command: async (body: Record<string, unknown>) => {
      created.push({ name: body.name, value: body.value });
      const answer = options.create?.(String(body.name)) ?? { ok: true };
      return answer.ok ? { ok: true, value: { secret: { id: "v", name: body.name, scope: "global", source: "local_vault", createdAt: "2026-12-20T00:00:00.000Z" } } } : answer;
    },
  } as unknown as HostClient;
  const editor = createRef<ComposerEditorHandle>();
  const large: string[] = [];
  function Harness() {
    const [value, setValue] = useState("");
    return (
      <V1I18n>
        <HostProvider value={{ client, now: () => new Date(0), desktop: false, build: null }} offline={null}>
          <ComposerPromptEditor
            ref={editor}
            draftIdentity={options.identity ?? "thread:" + THREAD + ":draft"}
            value={value}
            placeholder="Write a message"
            enableInlineChips
            onChange={(next) => {
              setValue(next);
              setComposerDraft(DRAFT, { text: next });
            }}
            onLargePaste={(text) => large.push(text)}
            onRemoveLargePaste={() => {}}
            onSubmit={() => {}}
          />
        </HostProvider>
      </V1I18n>
    );
  }
  const container = document.body.appendChild(document.createElement("div"));
  const root = createRoot(container);
  cleanup = () => act(() => root.unmount());
  act(() => root.render(<Harness />));
  const prose = container.querySelector<HTMLElement>(".ProseMirror")!;
  const transfer = async (type: "paste" | "drop", text: string) => {
    const event = new Event(type, { bubbles: true, cancelable: true });
    const data = { getData: (kind: string) => (kind === "text/plain" ? text : ""), files: [], items: [], types: ["text/plain"] };
    Object.defineProperties(event, { clipboardData: { value: data }, dataTransfer: { value: data }, clientX: { value: 0 }, clientY: { value: 0 } });
    await act(async () => {
      prose.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
      await vi.dynamicImportSettled();
    });
    await act(async () => { await vi.dynamicImportSettled(); });
  };
  return { client, container, created, editor, holdComposerSecret, large, transfer, text: () => editor.current!.getValue() };
}

const action = (name: string) => document.querySelector<HTMLButtonElement>('[data-shield-action="' + name + '"]');
async function choose(name: string) {
  await act(async () => {
    action(name)!.click();
    await vi.dynamicImportSettled();
  });
}
const stored = () => Object.values({ ...window.localStorage }).join("\n");

describe("a pasted key", () => {
  it("reaches no editor text, draft, storage or attribute before a choice, also behind hidden characters", async () => {
    const view = mount();
    const states: string[] = [];
    const observer = new MutationObserver(() => states.push(document.body.innerHTML));
    observer.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    await view.transfer("paste", "Deploy with sk-\u202Eproj-99887766554433221100abcd now");
    flushComposerDraftPersistence();
    observer.disconnect();
    expect(view.text()).toBe("");
    expect(view.container.textContent).toContain("sk-••••abcd");
    expect(states.filter((html) => html.includes("99887766554433221100abcd"))).toEqual([]);
    expect(stored()).not.toContain("99887766554433221100abcd");
    await choose("redact");
    expect(view.text()).toBe("Deploy with [REDACTED:openai-style-key] now");
    expect(document.querySelector("[data-composer-secret-shield]")).toBeNull();
  });

  it("waits the same way when it is dropped, and goes in as text only on request", async () => {
    document.elementFromPoint ??= () => null;
    const view = mount();
    await view.transfer("drop", "token " + KEY);
    expect(view.text()).toBe("");
    await choose("ignore");
    expect(view.text()).toBe("token " + KEY);
  });

  it("is saved under the chosen name, once also when another key fails first, and the message carries the references", async () => {
    let taken = true;
    const view = mount({ create: (name) => (taken && name === "DEPLOY" ? { ok: false, error: { reason: "already_exists", message: "taken" } } : { ok: true }) });
    await view.transfer("paste", "use " + OTHER_KEY + " and " + KEY);
    await choose("save");
    const names = document.querySelectorAll<HTMLInputElement>("[data-composer-secret-shield] input");
    expect(document.activeElement).toBe(names[0]);
    names[0]!.value = "FIRST";
    names[1]!.value = "DEPLOY";
    await choose("save");
    expect(document.querySelector("[data-composer-secret-shield] [role=alert]")?.textContent).toContain("DEPLOY");
    expect(view.text()).toBe("");
    taken = false;
    await choose("save");
    expect(view.created).toEqual([{ name: "FIRST", value: OTHER_KEY }, { name: "DEPLOY", value: KEY }, { name: "DEPLOY", value: KEY }]);
    expect(view.text()).toBe("use vault:FIRST and vault:DEPLOY");
    expect([...view.container.querySelectorAll('[data-composer-chip="secret"]')].map((chip) => chip.firstElementChild?.textContent)).toEqual(["FIRST", "DEPLOY"]);
  });

  it("is held once with one request id for every try, and the message carries the host's id", async () => {
    let full = true;
    const view = mount({ hold: () => (full ? { ok: false, error: { reason: "store_failed", message: "" } } : { ok: true, value: { vault: { type: "held", heldId: HELD, expiresAt: "2099-01-01T00:00:00Z" } } }) });
    await view.transfer("paste", KEY);
    await choose("hold");
    expect(view.text()).toBe("");
    full = false;
    await choose("hold");
    expect(view.text()).toBe(HELD);
    expect(new Set(view.holdComposerSecret.mock.calls.map((call) => call[2])).size).toBe(1);
    expect(view.holdComposerSecret.mock.calls[0]?.slice(0, 2)).toEqual([THREAD, KEY]);
  });

  it("offers no hold where the host cannot do it", async () => {
    const view = mount();
    await view.transfer("paste", KEY);
    await choose("hold");
    expect(action("hold")).toBeNull();
    expect(action("save")).not.toBeNull();
    cleanup?.();
    const fresh = mount({ identity: "thread:new:draft" });
    await fresh.transfer("paste", KEY);
    expect(action("hold")).toBeNull();
  });

  it("stays out of a collapsed paste, with every key replaced", async () => {
    const view = mount();
    const lines = Array.from({ length: 28 }, (_, i) => "LINE_" + i + "=value_" + i);
    lines[4] = "A=" + OTHER_KEY;
    lines[9] = "B=" + KEY;
    await view.transfer("paste", lines.join("\n"));
    expect(view.large).toEqual([]);
    await choose("redact");
    expect(view.large).toHaveLength(1);
    expect(view.large[0]).toContain("A=[REDACTED:openai-style-key]");
    expect(view.large[0]).toContain("B=[REDACTED:github-token]");
  });

  it("fills the one open card and leaves nothing in the message", async () => {
    const request = secretRequestDraftKey(THREAD, "req_1");
    const form = document.body.appendChild(document.createElement("form"));
    form.id = "card-form";
    form.appendChild(document.createElement("input"));
    const view = mount();
    const unregister = registerVisibleSecretCard({ threadId: THREAD, requestKey: request, formId: "card-form" });
    await view.transfer("paste", KEY);
    let other = () => {};
    act(() => { other = registerVisibleSecretCard({ threadId: THREAD, requestKey: "second", formId: "none" }); });
    expect(action("fill")).toBeNull();
    act(() => other());
    await choose("fill");
    expect(secretRequestDrafts.read(request).secret).toBe(KEY);
    expect(view.text()).toBe("");
    act(() => {
      unregister();
      secretRequestDrafts.clear(request);
    });
  });
});

it("asks where a key from the Add secret dialog goes, and never shows it", async () => {
  const view = mount();
  await act(async () => {
    view.editor.current!.openAddSecret!();
    await vi.dynamicImportSettled();
  });
  const [value, name] = document.querySelectorAll<HTMLInputElement>("[data-add-secret-dialog] input");
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(value, "STRIPE_KEY=plain-value-1234");
    value!.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(name!.value).toBe("STRIPE_KEY");
  await act(async () => { value!.form!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); });
  expect(document.body.innerHTML).not.toContain("plain-value-1234");
  await choose("save");
  await choose("save");
  expect(view.created).toEqual([{ name: "STRIPE_KEY", value: "plain-value-1234" }]);
  expect(view.text().trim()).toBe("vault:STRIPE_KEY");
});

it("drops a held reference from a restored draft once the host has forgotten it", () => {
  const chip = { source: HELD, label: "KEY", expiresAt: "2026-12-31T10:15:00Z" };
  const chips = readDraftChips({ pullRequestChips: [], skillChips: [], secretChips: [chip, { source: 1 }] })!.secretChips!;
  expect(chips).toEqual([chip]);
  const before = Date.parse("2026-12-31T10:14:59Z");
  expect(withoutExpiredSecrets("use " + HELD, chips, before)).toBe("use " + HELD);
  expect(withoutExpiredSecrets("use " + HELD, chips, before + 1000)).toBe("use ");
  expect(withoutExpiredSecrets("use " + HELD, [], before)).toBe("use ");
  setComposerDraft(DRAFT, { text: "vault:NAME" });
  expect(getComposerDraft(DRAFT).text).toBe("vault:NAME");
});

it("warns after a key was sent, names the provider and never shows the key", async () => {
  const view = mount();
  await act(async () => {
    await noteSentSecrets(THREAD, "here it is " + KEY);
    await vi.dynamicImportSettled();
  });
  const notice = view.container.querySelector("[data-sent-secret-notice]");
  expect(notice?.textContent).toContain("GitHub");
  expect(notice?.textContent).not.toContain(KEY);
});
