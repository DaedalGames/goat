import { describe, expect, it, vi } from "vitest";
import { findComposerSecrets, formatMaskedSecretPreview, isSafeSecretName } from "./composerSecretIsolation.ts";
import { normalizeComposerSecretScope, threadKeyForSecretScope } from "./composerSecretScope.ts";
import { readSite } from "./composerSecretSite.ts";
import { beginShieldCheck, dropSecretShield, replaceComposerSecrets } from "./composerSecretShield.ts";

const OPENAI = "sk-proj-1234567890abcdef9876";
const GITHUB = "ghp_1234567890abcdefghij432100";
const GOOGLE = "AIzaSyD1234567890abcdef1234567890abcd77";
const AWS = "AKIAIOSFODNN7EXAMPLE";

it("finds known keys in env lines, JSON, headers and links, and leaves the text around them", () => {
  const text = ["OPENAI_API_KEY=" + OPENAI, '{"token":"' + GITHUB + '"}', 'curl -H "Authorization: Bearer ' + OPENAI + '" https://example.com?key=' + GOOGLE, "AWS=" + AWS].join("\n");
  const matches = findComposerSecrets(text);
  expect(matches.map((match) => match.rawValue)).toEqual([OPENAI, GITHUB, OPENAI, GOOGLE, AWS]);
  expect(matches[2]?.suggestedName).toBe(matches[0]?.suggestedName);
  expect(replaceComposerSecrets(text, matches, () => "#")).toBe('OPENAI_API_KEY=#\n{"token":"#"}\ncurl -H "Authorization: Bearer #" https://example.com?key=#\nAWS=#');
});

it("takes no guess at a value that has no known key shape", () => {
  for (const text of ["d=[1, 2, 3]", "DB_PASSWORD=hunter2-hunter2-hunter2", "const token = getToken()", "class sk-button-primary-large-rounded"]) {
    expect(findComposerSecrets(text), text).toEqual([]);
  }
});

it("shows no inner part of a key and nothing of a private key", () => {
  expect(formatMaskedSecretPreview(OPENAI, "openai-style-key")).toBe("sk-••••9876");
  expect(formatMaskedSecretPreview("-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----", "pem-private-key-block")).toBe("PEM •••• KEY");
  expect(formatMaskedSecretPreview("short", "bearer-auth")).toBe("••••••••");
});

it("takes a name only when it gives nothing of the value away", () => {
  expect(isSafeSecretName("DEPLOY", ["correct-horse-battery"])).toBe(true);
  for (const name of ["correct-horse-battery", "horse-battery", "X_correct-horse-battery"]) expect(isSafeSecretName(name, ["correct-horse-battery"]), name).toBe(false);
});

it("knows the thread of each composer, and that a bot, an edit and a new thread have none", () => {
  const thread = (identity: string | null) => threadKeyForSecretScope(normalizeComposerSecretScope(identity, "i"));
  expect(["thread:thr_1:draft", "side:thr_2:draft"].map(thread)).toEqual(["thr_1", "thr_2"]);
  expect(["bot:b1:draft", "thread:thr_1:msg_9", "thread:new:draft", null].map(thread)).toEqual([null, null, null, null]);
});

it("forgets a paste that is still being checked when its composer closes", () => {
  const [closed, open] = [beginShieldCheck("draft:a"), beginShieldCheck("draft:b")];
  dropSecretShield("draft:a");
  expect([closed(), open()]).toEqual([false, true]);
});

it("puts a paste into no other thread when the person moves on during the first check", async () => {
  for (const moved of [false, true]) {
    vi.resetModules();
    const { handleComposerEditorPaste } = await import("./composerPasteDispatch.ts");
    const insertText = vi.fn();
    const view = { isDestroyed: false, dispatch: () => {}, focus: () => {}, state: { doc: { textContent: "" }, selection: { from: 0, to: 0, $from: { depth: 0 } }, schema: { nodes: {} }, tr: { insertText } } };
    const clipboardData = { getData: (kind: string) => (kind === "text/plain" ? "a note about task-list" : ""), files: [], items: [], types: ["text/plain"] };
    let secretScopeKey = "draft:a";
    const callbacks = () => ({ disabled: false, hasChipExtensions: false, hostClient: null, secretScopeKey });
    expect(handleComposerEditorPaste(view as never, { clipboardData, preventDefault: () => {} } as never, {} as never, callbacks, false)).toBe(true);
    if (moved) secretScopeKey = "draft:b";
    await vi.dynamicImportSettled();
    expect(insertText).toHaveBeenCalledTimes(moved ? 0 : 1);
  }
});

it("finds a key that is split and one that is glued to a word in the same text, at their real places", () => {
  const split = GITHUB.slice(0, 8) + "\u200B" + GITHUB.slice(8);
  const text = "token\u200B" + OPENAI + " and " + split + " with \u0645\u200C\u06CC";
  const matches = findComposerSecrets(text);
  expect(matches.map((match) => match.rawValue)).toEqual([OPENAI, GITHUB]);
  expect(replaceComposerSecrets(text, matches, () => "#")).toBe("token\u200B# and # with \u0645\u200C\u06CC");
});

it("takes a quoted private key as a whole", () => {
  const key = "> -----BEGIN PRIVATE KEY-----\n> " + "MIIEvQIBADANBgkqhkiG9w0BAQEF".repeat(2) + "\n> c2hvcnQ=\n> -----END PRIVATE KEY-----";
  const text = "see\n" + key + "\nthanks";
  expect(replaceComposerSecrets(text, findComposerSecrets(text), () => "#")).toBe("see\n> #\nthanks");
  const cut = "-----BEGIN PRIVATE KEY----- is how it starts\nthanks";
  expect(replaceComposerSecrets(cut, findComposerSecrets(cut), () => "#")).toBe("# is how it starts\nthanks");
});

it("stores a site as the host compares it, and nothing that can never match", () => {
  expect(["", " API.Example.com/v1?x=1 ", "https://git.example.com:8443", "https://b\u00FCcher.example"].map(readSite)).toEqual(["", "api.example.com", "https://git.example.com:8443", "xn--bcher-kva.example"]);
  for (const typed of ["*.example.com", "1234", "10.0.0.1", "[::1]", "localhost", "https:/a.com", "http://a.example.com", "https://me:pw@a.example.com", "two words"]) expect(readSite(typed), typed).toBeNull();
});

describe("a message sent while the detector loads", () => {
  const setup = async () => {
    vi.resetModules();
    const { holdMessage } = await import("./composerSendCheck.ts");
    const { dropSecretShield: drop } = await import("./composerSecretShield.ts");
    let text = "a task-list";
    const read = () => ({ descendants: (visit: (node: object, at: number) => void) => { visit({ isTextblock: true }, 0); visit({ isText: true, text }, 1); } }) as never;
    return { drop, hold: (send: () => void) => holdMessage("draft:a", read, send), write: (next: string) => { text = next; } };
  };

  it("goes out once, the way that was asked for last", async () => {
    const { hold } = await setup();
    const [first, last] = [vi.fn(), vi.fn()];
    expect([hold(first), hold(last)]).toEqual([true, true]);
    await vi.dynamicImportSettled();
    expect([first.mock.calls.length, last.mock.calls.length]).toEqual([0, 1]);
    expect(hold(last)).toBe(false);
  });

  it("stays when the person left or wrote on", async () => {
    for (const change of ["left", "wrote"]) {
      const { drop, hold, write } = await setup();
      const send = vi.fn();
      hold(send);
      if (change === "left") drop("draft:a");
      else write("a task-list and mo");
      await vi.dynamicImportSettled();
      expect(send, change).not.toHaveBeenCalled();
    }
  });

  it("is never stuck when the detector does not come", async () => {
    const { hold } = await setup();
    vi.useFakeTimers();
    const send = vi.fn(() => { expect(hold(send)).toBe(false); });
    hold(send);
    vi.advanceTimersByTime(3_000);
    expect(send).toHaveBeenCalledTimes(1);
    vi.useRealTimers();
    await vi.dynamicImportSettled();
    expect(send).toHaveBeenCalledTimes(1);
  });
});
