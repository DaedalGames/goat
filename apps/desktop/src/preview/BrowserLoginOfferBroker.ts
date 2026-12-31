// Offers to save a login after a person signs in to a page of the built-in browser. The password stays here, in Electron
// main: the app window gets the site and the user name. Every buffer is zeroed when its login is saved, refused or expires.
// Strings that JavaScript and IPC make on the way cannot be wiped.
import { randomUUID } from "node:crypto";
import {
  LOGIN_CAPTURE_CHANNEL,
  LOGIN_CONTROL_CHANNEL,
  LOGIN_STATE_CHANNEL,
  type LoginControl,
} from "./guestLoginCapture.ts";
import type {
  DesktopPreviewLoginOffer,
  DesktopPreviewLoginOfferEvent,
  DesktopPreviewLoginOfferOutcome,
  DesktopPreviewLoginOfferResponse,
  DesktopPreviewLoginOfferResult,
} from "./previewContracts.ts";

export interface VaultLogin {
  readonly origin: string;
  readonly username: string;
  /** A copy the broker zeroes when the call settles. */
  readonly password: Buffer;
}

/** The host's Vault. A call that throws counts as failed. */
export interface VaultLoginWriter {
  available(): boolean;
  onAvailabilityChange(listener: () => void): () => void;
  check(login: VaultLogin): Promise<"new" | "changed" | "same" | "locked">;
  save(login: VaultLogin): Promise<"created" | "updated" | "unchanged" | "locked">;
}

export interface LoginOfferPorts {
  /** null while the host has no command that saves a login: no page is armed then. */
  readonly writer: VaultLoginWriter | null;
  readonly isAgentControlled: (webContentsId: number) => boolean;
  /** An agent acts in the page right now. */
  readonly isAgentActive: (webContentsId: number) => boolean;
  readonly emit: (event: DesktopPreviewLoginOfferEvent) => void;
  readonly log: (line: string) => void;
  readonly setTimeout: (callback: () => void, delayMs: number) => unknown;
  readonly clearTimeout: (handle: unknown) => void;
}

const FIRST_PROBE_MS = 1_000;
const SETTLED_PROBE_MS = 300;
const MAX_PROBE_MS = 8_000;
const VERIFY_TTL_MS = 60_000;
const OFFER_TTL_MS = 5 * 60_000;
const MAX_USERNAME_BYTES = 1_024;
const MAX_PASSWORD_BYTES = 4_096;
const MAX_DISMISSED = 200;

const CONTROL_OR_BIDI = /[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const originOf = (url: string): string | null => {
  const parsed = URL.parse(url);
  return parsed?.protocol === "https:" ? parsed.origin : null;
};
const bytesOf = (value: unknown): Buffer =>
  value instanceof Uint8Array ? Buffer.from(value.buffer, value.byteOffset, value.byteLength) : Buffer.alloc(0);

interface HeldLogin {
  readonly offer: Omit<DesktopPreviewLoginOffer, "username" | "update" | "state">;
  readonly password: Buffer;
  username: string;
  update: boolean;
  /** The user name the Vault last answered check for. */
  checked: string | null;
  state: "verifying" | "checking" | DesktopPreviewLoginOffer["state"];
  expiry: unknown;
}

interface Guest {
  readonly contents: Electron.WebContents;
  /** The current document's token, then the one before it. */
  tokens: ReadonlyArray<{ readonly token: string; readonly origin: string }>;
  agentTouched: boolean;
  held: HeldLogin | null;
  request: number;
  probe: unknown;
  probeDelay: number;
}

export const createBrowserLoginOfferBroker = (ports: LoginOfferPorts) => {
  const { writer } = ports;
  const guests = new Map<number, Guest>();
  const dismissed = new Set<string>();
  let lastRequest = 0;

  const fail = (held: HeldLogin, errorCode: string): void =>
    ports.log(`login offer offerId=${held.offer.offerId} canonicalOrigin=${held.offer.origin} errorCode=${errorCode}`);
  const publicOffer = (held: HeldLogin): DesktopPreviewLoginOffer | null =>
    held.state === "verifying" || held.state === "checking"
      ? null
      : { ...held.offer, username: held.username, update: held.update, state: held.state };
  const send = (guest: Guest, control: LoginControl): void => {
    try {
      if (!guest.contents.isDestroyed()) guest.contents.send(LOGIN_CONTROL_CHANNEL, control);
    } catch { /* The page is going away, and its next document is armed on dom-ready. */ }
  };

  const stopProbes = (guest: Guest): void => {
    if (guest.probe !== undefined) ports.clearTimeout(guest.probe);
    guest.probe = undefined;
    guest.request = 0;
  };
  const drop = (guest: Guest, outcome: DesktopPreviewLoginOfferOutcome): void => {
    const held = guest.held;
    if (!held) return;
    guest.held = null;
    stopProbes(guest);
    ports.clearTimeout(held.expiry);
    held.password.fill(0);
    if (publicOffer(held)) ports.emit({ type: "settled", offerId: held.offer.offerId, outcome });
  };
  const show = (guest: Guest, held: HeldLogin, state: DesktopPreviewLoginOffer["state"]): void => {
    held.state = state;
    const offer = publicOffer(held);
    if (guest.held === held && offer) ports.emit({ type: "offer", offer });
  };
  const expireIn = (guest: Guest, held: HeldLogin, delayMs: number): void => {
    ports.clearTimeout(held.expiry);
    held.expiry = ports.setTimeout(() => drop(guest, "expired"), delayMs);
  };
  /** The writer reads its own copy, so a page that closes meanwhile can wipe the held one. */
  const withLogin = async <A>(held: HeldLogin, call: (login: VaultLogin) => Promise<A>): Promise<A> => {
    const password = Buffer.from(held.password);
    try {
      return await call({ origin: held.offer.origin, username: held.username, password });
    } finally {
      password.fill(0);
    }
  };

  const probeAfter = (guest: Guest, delayMs: number): void => {
    stopProbes(guest);
    guest.probe = ports.setTimeout(() => {
      guest.request = ++lastRequest;
      send(guest, { type: "probe", request: guest.request });
      const { request } = guest;
      guest.probeDelay = Math.min(guest.probeDelay * 2, MAX_PROBE_MS);
      guest.probe = ports.setTimeout(() => { if (guest.request === request) probeAfter(guest, 0); }, guest.probeDelay);
    }, delayMs);
  };
  const isVerifying = (guest: Guest): boolean => guest.held?.state === "verifying";

  const offerIfNew = async (guest: Guest, held: HeldLogin, vault: VaultLoginWriter): Promise<void> => {
    stopProbes(guest);
    held.state = "checking";
    let answer: Awaited<ReturnType<VaultLoginWriter["check"]>> | "failed";
    try {
      answer = await withLogin(held, (login) => vault.check(login));
    } catch {
      answer = "failed";
    }
    if (guest.held !== held) return;
    if (answer === "failed") fail(held, "check_failed");
    if (answer === "same" || guest.agentTouched) return drop(guest, "discarded");
    if (answer === "new" || answer === "changed") held.checked = held.username;
    held.update = answer === "changed";
    expireIn(guest, held, OFFER_TTL_MS);
    show(guest, held, "offered");
  };

  const onState = (guest: Guest, event: Electron.IpcMainEvent, raw: unknown): void => {
    const held = guest.held;
    if (event.senderFrame !== guest.contents.mainFrame || !isRecord(raw) || !held || !writer) return;
    if (guest.request === 0 || raw["request"] !== guest.request || !isVerifying(guest)) return;
    if (raw["passwordVisible"] === true) {
      if (raw["error"] === true) drop(guest, "discarded");
      return;
    }
    if (raw["passwordVisible"] === false && raw["loading"] === false) void offerIfNew(guest, held, writer);
  };

  /** Takes over the password and answers whether it did. */
  const accept = (guest: Guest, raw: Record<string, unknown>, username: Buffer, password: Buffer): boolean => {
    const issued = guest.tokens.find(({ token }) => token === raw["token"]);
    if (!issued || issued.origin !== raw["origin"]) return false;
    guest.tokens = guest.tokens.filter((entry, index) => index === 0 || entry !== issued);
    if (guest.agentTouched || ports.isAgentControlled(guest.contents.id)) return false;
    if (username.length > MAX_USERNAME_BYTES || password.length > MAX_PASSWORD_BYTES) return false;
    const name = username.toString("utf8").replace(CONTROL_OR_BIDI, "").trim();
    if (password.length === 0 || guest.held?.state === "saving" || dismissed.has(issued.origin + " " + name)) return false;
    drop(guest, "discarded");
    const held: HeldLogin = {
      offer: { offerId: randomUUID(), webContentsId: guest.contents.id, origin: issued.origin },
      password, username: name, update: false, checked: null, state: "verifying", expiry: undefined,
    };
    guest.held = held;
    guest.probeDelay = FIRST_PROBE_MS;
    expireIn(guest, held, VERIFY_TTL_MS);
    probeAfter(guest, FIRST_PROBE_MS);
    return true;
  };
  const onCapture = (guest: Guest, event: Electron.IpcMainEvent, raw: unknown): void => {
    if (!isRecord(raw)) return;
    const username = bytesOf(raw["username"]);
    const password = bytesOf(raw["password"]);
    let owned = false;
    try {
      if (event.senderFrame === guest.contents.mainFrame && writer?.available() === true) {
        owned = accept(guest, raw, username, password);
      }
    } finally {
      username.fill(0);
      if (!owned) password.fill(0);
    }
  };

  const arm = (guest: Guest): void => {
    if (guest.contents.isDestroyed()) return;
    if (ports.isAgentActive(guest.contents.id)) guest.agentTouched = true;
    const origin = originOf(guest.contents.getURL());
    if (writer?.available() !== true || origin === null) return send(guest, { type: "disarm" });
    const token = randomUUID();
    guest.tokens = [{ token, origin }, ...guest.tokens.slice(0, 1)];
    send(guest, { type: "arm", token });
  };
  const release = (guest: Guest): void => {
    drop(guest, "discarded");
    guest.tokens = [];
  };

  /** Safe to call again for a guest that is attached. A private session never gets an offer. */
  const attachGuest = (contents: Electron.WebContents): void => {
    if (!writer || guests.has(contents.id) || contents.isDestroyed() || !contents.session.isPersistent()) return;
    const guest: Guest = {
      contents, tokens: [], agentTouched: false, held: null, request: 0, probe: undefined, probeDelay: FIRST_PROBE_MS,
    };
    const settled = () => { if (isVerifying(guest)) probeAfter(guest, SETTLED_PROBE_MS); };
    const { id } = contents;
    guests.set(id, guest);
    contents.ipc.on(LOGIN_CAPTURE_CHANNEL, (event, raw: unknown) => onCapture(guest, event, raw));
    contents.ipc.on(LOGIN_STATE_CHANNEL, (event, raw: unknown) => onState(guest, event, raw));
    contents.on("dom-ready", () => arm(guest));
    contents.on("did-navigate", (_event, _url, status) => {
      guest.agentTouched = false;
      if (!isVerifying(guest)) return;
      if (status >= 400) drop(guest, "discarded");
      else stopProbes(guest);
    });
    contents.on("did-navigate-in-page", settled);
    contents.on("did-stop-loading", settled);
    contents.on("render-process-gone", () => release(guest));
    contents.once("destroyed", () => { release(guest); guests.delete(id); });
    arm(guest);
  };

  const find = (offerId: string): { readonly guest: Guest; readonly held: HeldLogin } | null => {
    for (const guest of guests.values()) {
      if (guest.held?.offer.offerId === offerId && publicOffer(guest.held)) return { guest, held: guest.held };
    }
    return null;
  };

  const commit = async (guest: Guest, held: HeldLogin, vault: VaultLoginWriter): Promise<DesktopPreviewLoginOfferResult> => {
    show(guest, held, "saving");
    try {
      if (held.checked !== held.username) {
        const answer = await withLogin(held, (login) => vault.check(login));
        if (guest.held !== held) return "gone";
        if (answer === "same") { drop(guest, "unchanged"); return "unchanged"; }
        if (answer !== "locked") {
          held.checked = held.username;
          held.update = answer === "changed";
          if (held.update) { show(guest, held, "offered"); return "confirm-update"; }
        }
      }
      const outcome = held.checked === held.username ? await withLogin(held, (login) => vault.save(login)) : "locked";
      if (outcome === "locked") {
        if (guest.held !== held) return "gone";
        expireIn(guest, held, OFFER_TTL_MS);
        show(guest, held, "locked");
        return "locked";
      }
      if (guest.held === held) drop(guest, outcome);
      return outcome;
    } catch {
      fail(held, "save_failed");
      show(guest, held, "failed");
      return "failed";
    }
  };

  const respond = async (offerId: string, response: DesktopPreviewLoginOfferResponse): Promise<DesktopPreviewLoginOfferResult> => {
    const found = find(offerId);
    if (!found || !writer) return "gone";
    const { guest, held } = found;
    if (held.state === "saving") return "busy";
    if (response.action === "dismiss") {
      if (dismissed.size >= MAX_DISMISSED) dismissed.clear();
      dismissed.add(held.offer.origin + " " + held.username);
      drop(guest, "dismissed");
      return "dismissed";
    }
    if (response.username !== undefined) held.username = response.username.replace(CONTROL_OR_BIDI, "").trim();
    return commit(guest, held, writer);
  };

  const offAvailability = writer?.onAvailabilityChange(() => {
    for (const guest of guests.values()) {
      if (!writer.available()) release(guest);
      arm(guest);
    }
  });

  return {
    attachGuest,
    /** An agent acted in the page: nothing typed in this document is offered. */
    noteAgent: (webContentsId: number): void => {
      const guest = guests.get(webContentsId);
      if (!guest) return;
      guest.agentTouched = true;
      if (isVerifying(guest)) drop(guest, "discarded");
    },
    list: (): DesktopPreviewLoginOffer[] =>
      [...guests.values()].flatMap((guest) => (guest.held ? (publicOffer(guest.held) ?? []) : [])),
    respond,
    dispose: (): void => {
      offAvailability?.();
      for (const guest of guests.values()) release(guest);
    },
  };
};
