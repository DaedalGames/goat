import assert from "node:assert/strict";
import { it } from "node:test";
import { calls, flush, makeListenedWebContents, makeTestPort } from "../test-fixtures/previewTestkit.ts";
import { createBrowserLoginOfferBroker, type VaultLoginWriter } from "./BrowserLoginOfferBroker.ts";
import { installBrowserLoginOffers } from "./loginOfferIpc.ts";
import type { DesktopPreviewLoginOfferEvent } from "./previewContracts.ts";

const setup = (vault: Partial<VaultLoginWriter> = {}) => {
  const { port, clock, logs } = makeTestPort();
  const { listeners, ipcListeners, webContents } = makeListenedWebContents(9);
  const guest = Object.assign(webContents, { session: { isPersistent: () => true } });
  const events: DesktopPreviewLoginOfferEvent[] = [];
  const asked: string[] = [];
  const agents = new Set<number>();
  const broker = createBrowserLoginOfferBroker({
    writer: {
      available: () => true, onAvailabilityChange: () => () => undefined,
      check: async () => "new", save: async ({ username, password }) => { asked.push(username + ":" + password.toString()); return "created"; }, ...vault,
    },
    isAgentControlled: (id) => agents.has(id), isAgentActive: () => false, emit: (event) => { events.push(event); },
    log: port.log, setTimeout: port.setTimeout, clearTimeout: port.clearTimeout,
  });
  broker.attachGuest(guest as never);
  const last = (type: string) => calls(guest.send).map((args) => args[1] as { type: string; token: string; request: number }).findLast((sent) => sent.type === type)!;
  const fromGuest = (channel: string, message: object, senderFrame: unknown = guest.mainFrame) =>
    (ipcListeners.get(channel) as (event: object, raw: object) => void)({ senderFrame }, message);
  const submit = (over: object = {}, frame?: unknown) => {
    const password = Buffer.from("hunter2!");
    fromGuest("preview:login-capture", { token: last("arm").token, origin: "https://example.com", username: Buffer.from("ann"), password, ...over }, frame);
    return password;
  };
  const page = async (state: object, wait = 1_000) => {
    clock.advance(wait);
    fromGuest("preview:login-state", { request: last("probe").request, passwordVisible: false, error: false, loading: false, ...state });
    await flush();
  };
  const fire = (event: string, ...args: unknown[]) => (listeners.get(event) as (...all: unknown[]) => void)({}, ...args);
  return { broker, guest, last, events, asked, agents, logs, clock, submit, page, fire };
};
const wiped = (password: Buffer) => password.every((byte) => byte === 0);

it("offers a login that worked without its password, saves it once and wipes it", async () => {
  const h = setup();
  const password = h.submit();
  await h.page({ passwordVisible: true });
  assert.deepEqual(h.events, []);
  await h.page({}, 2_000);
  const [offer] = h.broker.list();
  assert.deepEqual({ ...offer, offerId: "" }, { offerId: "", webContentsId: 9, origin: "https://example.com", username: "ann", update: false, state: "offered" });
  const saves = await Promise.all([h.broker.respond(offer!.offerId, { action: "save" }), h.broker.respond(offer!.offerId, { action: "save" })]);
  assert.deepEqual([saves, h.asked, h.broker.list(), wiped(password)], [["created", "busy"], ["ann:hunter2!"], [], true]);
  assert.equal(JSON.stringify([h.events, h.logs]).includes("hunter2"), false);
});

it("wipes every login that failed, was agent work, expired or came from the wrong place", async () => {
  const ends: Record<string, (h: ReturnType<typeof setup>) => unknown> = {
    "wrong password": (h) => h.page({ passwordVisible: true, error: true }),
    "HTTP error": (h) => h.fire("did-navigate", "https://example.com/", 401),
    "agent input": (h) => h.broker.noteAgent(9),
    "form still there": (h) => h.clock.advance(60_000),
    "offer ignored": async (h) => { await h.page({}); h.clock.advance(5 * 60_000); },
    crash: (h) => h.fire("render-process-gone"),
    closed: (h) => h.fire("destroyed"),
    quit: (h) => h.broker.dispose(),
  };
  for (const [name, end] of Object.entries(ends)) {
    const h = setup();
    const password = h.submit();
    assert.equal(wiped(password), false, name);
    await end(h);
    assert.deepEqual([wiped(password), h.broker.list()], [true, []], name);
  }
  const h = setup();
  for (const refused of [h.submit({ token: "x" }), h.submit({ origin: "https://evil.test" }), h.submit({}, {})]) assert.ok(wiped(refused));
  h.agents.add(9);
  assert.ok(wiped(h.submit()));
});

it("asks before it replaces a password, keeps a login for a locked Vault and never repeats a known one", async () => {
  const answers = { check: "same" as "same" | "new" | "changed", save: "locked" as "locked" | "updated" };
  const h = setup({ check: async () => answers.check, save: async () => answers.save });
  assert.ok((h.submit(), await h.page({}), h.events.length === 0));
  answers.check = "new";
  h.submit();
  await h.page({});
  const { offerId } = h.broker.list()[0]!;
  assert.equal(await h.broker.respond(offerId, { action: "save" }), "locked");
  answers.check = "changed";
  assert.equal(await h.broker.respond(offerId, { action: "save", username: "bob" }), "confirm-update");
  assert.deepEqual([h.broker.list()[0]!.update, h.broker.list()[0]!.username], [true, "bob"]);
  answers.save = "updated";
  assert.equal(await h.broker.respond(offerId, { action: "save" }), "updated");
});

it("takes one late sign-in of the page before, ignores old answers and survives a failed save and a lost Vault", async () => {
  let open = true;
  let changed = () => {};
  const h = setup({ available: () => open, onAvailabilityChange: (listener) => { changed = listener; return () => undefined; }, save: async () => { throw new Error("hunter2!"); } });
  const { token } = h.last("arm");
  h.fire("dom-ready");
  h.submit({ token });
  await h.page({ request: 0 });
  assert.equal(h.events.length, 0);
  h.clock.advance(2_000);
  await h.page({}, 0);
  const { offerId } = h.broker.list()[0]!;
  assert.equal(await h.broker.respond(offerId, { action: "save" }), "failed");
  assert.deepEqual(h.logs, ["login offer offerId=" + offerId + " canonicalOrigin=https://example.com errorCode=save_failed"]);
  assert.ok(wiped(h.submit({ token })), "a token of the page before works once");
  open = false;
  changed();
  assert.deepEqual([h.broker.list(), h.last("disarm").type, wiped(h.submit())], [[], "disarm", true]);
});

it("answers the main window only, and arms no page without a writer", () => {
  const handlers = new Map<string, (event: object, payload?: unknown) => unknown>();
  const main = {};
  const { webContents } = makeListenedWebContents(9);
  const manager = { mainWindowContents: () => main, subscribeStateChanges: () => () => undefined, isAgentControlledWebContents: () => false };
  const offers = installBrowserLoginOffers({ ipcMain: { handle: (channel: string, handler: never) => handlers.set(channel, handler) }, app: { once: () => undefined }, manager, trustedInvoke: () => true, contentsOf: () => webContents, writer: null, log: () => undefined } as never);
  offers.attachGuest(9);
  assert.equal(calls(webContents.send).length, 0);
  assert.throws(() => handlers.get("goat2:login-offer-respond")!({ sender: {} }, { offerId: "x", response: { action: "dismiss" } }), /refused/u);
});
