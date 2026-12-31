// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { HostClient } from "../../host/client.ts";
import { HostProvider } from "../../host/HostProvider.tsx";
import { V1I18n } from "../../i18n.tsx";
import { SecretsSettingsMain } from "../SecretsSettingsPage.tsx";
import { ForgetSecretValueOnFailure } from "./forgetOnFailure.ts";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let unmount = () => {};
beforeEach(() => {
  vi.useFakeTimers({ now: Date.parse("2026-12-31T00:00:10.000Z") });
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(() => {
  unmount();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const login = { id: "s1", name: "shop", scope: "global", source: "local_vault", createdAt: "2026-12-01T00:00:00.000Z", vault: { itemKind: "login", hasTotp: true } };
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

async function mount(answer: (body: { type: string; cursor?: string }) => unknown, remote = false) {
  const command = vi.fn(async (body: { type: string; cursor?: string }) => (body.type === "list_secrets" ? { ok: true, value: { secrets: [login] } } : answer(body)));
  const client = { command, getSnapshot: () => ({ connection: "open", state: { cards: {} } }), subscribe: () => () => {}, setDocumentHidden: () => {}, watchHostStatus: (receive: (status: unknown) => void) => (receive({ secrets: true }), () => {}) } as unknown as HostClient;
  const page = document.body.appendChild(document.createElement("div"));
  const root = createRoot(page);
  unmount = () => { act(() => root.unmount()); page.remove(); };
  await act(async () => root.render(<HostProvider value={{ client, now: () => new Date(0), desktop: false, build: null }} offline={null}><V1I18n><ForgetSecretValueOnFailure.Provider value={remote}><SecretsSettingsMain /></ForgetSecretValueOnFailure.Provider></V1I18n></HostProvider>));
  await wait(600);
  const button = (label: string) => [...page.querySelectorAll("button")].find((item) => item.textContent === label);
  const press = async (label: string) => { await act(async () => button(label)!.click()); await wait(1); };
  return { page, button, press, asked: () => command.mock.calls.map(([body]) => body).filter((body) => body.type !== "list_secrets") };
}

it("shows a sign-in code until it ends or the window loses the focus, and asks only on a click", async () => {
  const { page, press, asked } = await mount(() => ({ ok: true, value: { vault: { type: "totp_code", code: "482913", expiresAt: "2026-12-31T00:00:30.000Z" } } }));
  const code = () => page.querySelector("[data-secret-code-value]")?.textContent;
  await press("Show code");
  expect([code(), page.querySelector('[role="timer"]')?.textContent]).toEqual(["482913", "20 s left"]);
  act(() => { window.dispatchEvent(new Event("blur")); });
  expect(page.textContent).not.toContain("482913");
  act(() => { window.dispatchEvent(new Event("focus")); });
  await wait(600);
  await press("Show code");
  expect(code()).toBe("482913");
  await wait(20_000);
  expect(page.textContent).not.toContain("482913");
  await wait(60_000);
  expect(asked()).toEqual([{ type: "vault_totp_code", id: "s1" }, { type: "vault_totp_code", id: "s1" }]);
});

it("reads the activity page by page and keeps what it has when a page fails", async () => {
  const at = "2026-12-31T00:00:00.000Z";
  let refuse = true;
  const { page, press } = await mount(({ cursor }) => {
    if (!cursor) return { ok: true, value: { vault: { type: "audit", nextCursor: "c1", entries: [{ at, action: "filled", itemId: "s1", threadId: "t1", origin: "https://shop.example" }, { at, action: "deleted", itemId: "gone" }] } } };
    if (refuse) return { ok: false, error: { code: "internal", reason: "internal", message: "Not readable", retryable: false } };
    return { ok: true, value: { vault: { type: "audit", entries: [{ at, action: "from_a_newer_host", itemId: "s1" }] } } };
  });
  const lines = () => [...page.querySelectorAll("[data-vault-activity] > span")].map((line) => line.textContent);
  const first = ["shop Used on https://shop.example · Agent", "An entry that is no longer here Deleted"];
  await press("Activity");
  expect(lines()).toEqual(first);
  await press("Show earlier");
  expect([lines(), page.querySelector('[role="alert"]')?.textContent]).toEqual([first, "Not readable"]);
  refuse = false;
  await press("Try again");
  expect(lines()).toEqual([...first, "shop Something this version of GOAT doesn't know"]);
});

it("offers neither for another machine, whose Vault these commands do not reach", async () => {
  const { page, button } = await mount(() => null, true);
  expect([page.querySelectorAll("[data-secret-row]").length, button("Activity"), button("Show code")]).toEqual([1, undefined, undefined]);
});
