// The pairing of this browser profile for the encrypted WebSocket, and the port it gives NativePortManager. Off until a
// person types a code from GOAT; then it replaces Native Messaging until the person forgets the pairing.
import { generateX25519, x25519PublicKey } from "@goat2/pen-protocol/client/crypto";
import { base64UrlDecode, base64UrlEncode, type KeyValueStorage } from "./auth.ts";
import { isRecord } from "./protocol.ts";
import { connectWsPort, LOCAL_HOSTS, PairingCode, type WsPortOptions } from "./wsPort.ts";

export const STORAGE_KEY_WS = "goatBridge.ws";
/** The host's alphabet: no I, O, 0 or 1. */
const CODE = /^[A-HJ-NP-Z2-9]{6}$/;
const FAILED = "Pairing did not work. Check the code and use a new one from GOAT.";
const FAILURES: Readonly<Record<number, string>> = {
  1006: "GOAT did not answer on this computer. Turn on the browser connection in GOAT first.",
  4401: "GOAT did not accept this browser profile. Another profile or a phone may already use its place.",
  4403: "This code is no longer valid. Get a new one in GOAT.",
  4410: "The browser connection was turned off in GOAT.",
  4426: "Update GOAT and this extension to the same version.",
  4429: "GOAT is busy. Wait a minute and use a new code.",
};

export type HostChannel = keyof typeof LOCAL_HOSTS;

interface Saved {
  /** This profile's private key. It stays over every pairing, so the host replaces its entry. */
  readonly browserKey: string;
  readonly channel: HostChannel;
  /** Set once a host accepted the pairing. */
  readonly hostKey?: string;
}

export interface WsCarrierDeps {
  readonly storage: KeyValueStorage;
  readonly getExtensionId: () => string;
  /** Drops the current port and asks for a new one at once. */
  readonly reconnect: () => Promise<void>;
  readonly createSocket?: WsPortOptions["createSocket"];
}

interface Attempt {
  readonly code: PairingCode;
  readonly saved: Saved;
  readonly end: (failure: string | null) => void;
}

const random = (length: number) => crypto.getRandomValues(new Uint8Array(length));

function readSaved(value: unknown): Saved | null {
  if (!isRecord(value)) return null;
  const { browserKey, channel, hostKey } = value;
  const isKey = (key: unknown) => typeof key === "string" && /^[A-Za-z0-9_-]{43}$/.test(key);
  if (!isKey(browserKey) || (channel !== "release" && channel !== "dev")) return null;
  return { browserKey: browserKey as string, channel, ...(isKey(hostKey) ? { hostKey: hostKey as string } : {}) };
}

export class WsCarrier {
  readonly #deps: WsCarrierDeps;
  #saved: Saved | null = null;
  /** Waits for its port. */
  #next: Attempt | null = null;
  /** Has its port. */
  #running: Attempt | null = null;

  constructor(deps: WsCarrierDeps) {
    this.#deps = deps;
  }

  async load(): Promise<void> {
    this.#saved = readSaved((await this.#deps.storage.get([STORAGE_KEY_WS]))[STORAGE_KEY_WS]);
  }

  isPaired(): boolean {
    return this.#saved?.hostKey !== undefined;
  }

  /** The port for the next connection, or null when this profile uses Native Messaging. */
  connect(): chrome.runtime.Port | null {
    this.#running?.end(FAILED);
    const attempt = (this.#running = this.#next);
    this.#next = null;
    const saved = attempt?.saved ?? this.#saved;
    const trust = attempt?.code ?? (saved?.hostKey === undefined ? null : base64UrlDecode(saved.hostKey));
    if (saved === null || trust === null) return null;
    const privateKey = base64UrlDecode(saved.browserKey);
    const { createSocket } = this.#deps;
    return connectWsPort({
      ...LOCAL_HOSTS[saved.channel],
      extensionId: this.#deps.getExtensionId(),
      browserKey: { privateKey, publicKey: x25519PublicKey(privateKey) },
      random,
      trust,
      onPaired: (hostKey) => {
        void this.#save({ ...saved, hostKey: base64UrlEncode(hostKey) }).then(
          () => attempt?.end(null),
          () => attempt?.end("The pairing could not be saved. Remove it in GOAT and pair again."),
        );
      },
      onClosed: (code) => attempt?.end(FAILURES[code] ?? FAILED),
      ...(createSocket === undefined ? {} : { createSocket }),
    });
  }

  /** Pairs with the GOAT that shows `typed`. Returns why it failed, or null. An earlier pairing stays until this works. */
  async pair(typed: string, channel: HostChannel): Promise<string | null> {
    const code = typed.replace(/[\s-]/g, "").toUpperCase();
    if (!CODE.test(code)) return "A code has six letters and numbers.";
    const browserKey = this.#saved?.browserKey ?? base64UrlEncode(generateX25519(random).privateKey);
    // Before the host learns the key: it must be the same one after a failure.
    if (this.#saved === null) await this.#save({ browserKey, channel });
    this.#next?.end(FAILED);
    const failure = new Promise<string | null>((end) => {
      this.#next = { code: new PairingCode(code), saved: { browserKey, channel }, end };
    });
    await this.#deps.reconnect();
    return failure;
  }

  /** Back to Native Messaging. The key stays, so a later pairing takes the same place in GOAT. */
  async forget(): Promise<void> {
    if (this.#saved === null) return;
    const { browserKey, channel } = this.#saved;
    await this.#save({ browserKey, channel });
    await this.#deps.reconnect();
  }

  async #save(saved: Saved): Promise<void> {
    await this.#deps.storage.set({ [STORAGE_KEY_WS]: saved });
    this.#saved = saved;
  }
}
