// The host over an encrypted WebSocket, with the interface of a Native Messaging port, so NativePortManager runs the same
// protocol over either.
import { GOAT2_DEV_NOISE_PROTO, GOAT2_NOISE_PROTO } from "@goat2/pen-protocol/client/noise";
import { rejectDuplicateJsonObjectKeys } from "./framing.ts";
import { LINE_PROTOCOL, openLine, pairLine, type Line, type LineOptions, type Messages } from "./line.ts";
import { SYSTEM_CLOCK, type ClockAdapter } from "./nativePort.ts";

/** The listeners of crates/goat2-host-ws/src/chrome_bridge_ws.rs. */
export const LOCAL_HOSTS = {
  release: { url: "ws://127.0.0.1:17831/chrome-bridge", proto: GOAT2_NOISE_PROTO },
  dev: { url: "ws://127.0.0.1:17832/chrome-bridge", proto: GOAT2_DEV_NOISE_PROTO },
} as const;

/** The host allows as long from accepting the connection to the first frame. */
const OPEN_TIMEOUT_MS = 10_000;

/** A code a person typed. It is good for one try: NativePortManager reconnects by itself, and must not guess again. */
export class PairingCode {
  #code: string | null;

  constructor(code: string) {
    this.#code = code;
  }

  take(): string {
    const code = this.#code;
    this.#code = null;
    if (code === null) throw new Error("This pairing code was already used.");
    return code;
  }
}

export interface WsPortOptions extends LineOptions {
  readonly url: string;
  /** The paired host's key, or a code to pair with. */
  readonly trust: Uint8Array | PairingCode;
  /** The host accepted the pairing: from now on `trust` is this key. */
  readonly onPaired: (hostKey: Uint8Array) => void;
  /**
   * The WebSocket close code, to explain an end this side did not ask for. Anything that holds the port can send one, so
   * it never removes a pairing.
   */
  readonly onClosed: (code: number) => void;
  readonly createSocket?: (url: string, protocol: string) => WebSocket;
  readonly clock?: ClockAdapter;
}

type Listener<T extends readonly unknown[]> = (...args: T) => void;

function event<T extends readonly unknown[]>() {
  const listeners = new Set<Listener<T>>();
  return {
    emit: (...args: T) => listeners.forEach((listener) => listener(...args)),
    addListener: (listener: Listener<T>) => void listeners.add(listener),
    removeListener: (listener: Listener<T>) => void listeners.delete(listener),
  };
}

/** The socket's messages in order, and its end. */
function readSocket(socket: WebSocket, onClosed: (code: number) => void): Messages & { readonly opened: Promise<void> } {
  const inbox: Uint8Array[] = [];
  let ended: Error | null = null;
  let wake: () => void = () => {};
  socket.binaryType = "arraybuffer";
  const end = (message: string) => {
    ended ??= new Error(message);
    wake();
  };
  const opened = new Promise<void>((resolve, reject) => {
    socket.addEventListener("open", () => resolve());
    socket.addEventListener("close", (closed) => {
      end("The connection to GOAT ended.");
      reject(ended);
      onClosed(closed.code);
    });
  });
  socket.addEventListener("message", ({ data }: MessageEvent<unknown>) => {
    if (!(data instanceof ArrayBuffer)) return end("The host sent a message that is not valid.");
    inbox.push(new Uint8Array(data));
    wake();
  });
  return {
    opened,
    send: (message) => socket.send(new Uint8Array(message)),
    async next() {
      for (;;) {
        const message = inbox.shift();
        if (message !== undefined) return message;
        if (ended !== null) throw ended;
        await new Promise<void>((resolve) => (wake = resolve));
      }
    },
  };
}

/** Connects at once and returns the port, as `chrome.runtime.connectNative` does. */
export function connectWsPort(options: WsPortOptions): chrome.runtime.Port {
  const clock = options.clock ?? SYSTEM_CLOCK;
  const onMessage = event<[message: unknown]>();
  const onDisconnect = event<[]>();
  const createSocket = options.createSocket ?? ((url, protocol) => new WebSocket(url, protocol));
  const { trust } = options;
  const code = trust instanceof PairingCode ? trust.take() : "";
  const socket = createSocket(options.url, LINE_PROTOCOL);
  let line: Line | null = null;
  let waiting: Uint8Array[] = [];
  let left = false;
  const messages = readSocket(socket, (closed) => {
    if (!left) options.onClosed(closed);
  });
  const timer = clock.setTimeout(() => socket.close(), OPEN_TIMEOUT_MS);

  const post = (frame: Uint8Array) => {
    if (line === null) waiting.push(frame);
    else line.seal(frame).forEach(messages.send);
  };

  const run = async () => {
    await messages.opened;
    let hostKey: Uint8Array | null = null;
    if (trust instanceof PairingCode) {
      ({ line, hostKey } = await pairLine(messages, options, code));
    } else {
      line = await openLine(messages, options, trust);
    }
    waiting.forEach(post);
    waiting = [];
    for (;;) {
      const frame = line.open(await messages.next());
      if (frame === null) continue;
      clock.clearTimeout(timer);
      // The host answers a pairing only after it stored it.
      if (hostKey !== null) options.onPaired(hostKey);
      hostKey = null;
      const text = new TextDecoder("utf-8", { fatal: true }).decode(frame);
      rejectDuplicateJsonObjectKeys(text);
      if (!left) onMessage.emit(JSON.parse(text));
    }
  };
  void run()
    .catch(() => {})
    .finally(() => {
      clock.clearTimeout(timer);
      socket.close();
      if (!left) onDisconnect.emit();
    });

  return {
    name: LINE_PROTOCOL,
    postMessage: (message) => post(new TextEncoder().encode(JSON.stringify(message))),
    disconnect() {
      left = true;
      socket.close();
    },
    onMessage,
    onDisconnect,
  };
}
