import { CipherState } from "@goat2/pen-protocol/client/noise";
import { generateX25519 } from "@goat2/pen-protocol/client/crypto";
import { expect, it, vi } from "vitest";
import { startCpace } from "../cpace.ts";
import { Line } from "../line.ts";
import { MAX_HOST_FRAME_BYTES } from "../protocol.ts";
import { connectWsPort, LOCAL_HOSTS, PairingCode } from "../wsPort.ts";
import { FakeClock } from "./testHelpers.ts";
/** What the Rust host answered to the random values and the hello below: a pairing, then a second connection. */
import host from "./wsPortHost.json" with { type: "json" };

const EXTENSION_ID = "abcdefghijklmnopabcdefghijklmnop";
const HELLO = {
  v: 1, t: "hello", extensionId: EXTENSION_ID, extensionVersion: "0.1.0", protocolVersion: 1, browserFamily: "chrome",
  chromeVersion: "140", instanceId: "0123456789abcdef0123456789abcdef", profileLabel: "", clientNonce: "abcdefghijklmnop",
};
const bytes = (base64: string) => new Uint8Array(Buffer.from(base64, "base64"));
const hex = (text: string) => new Uint8Array(Buffer.from(text, "hex"));

function fixedRandom(seed: number) {
  let next = seed;
  return (length: number) => new Uint8Array(length).fill(next++);
}

/** Gives the recorded answers, one for each message that has one: the pairing share, message 1, and the hello. */
class RecordedHost extends EventTarget {
  binaryType = "";
  sent = 0;
  close = vi.fn(() => this.end(1005));
  readonly #answers: Uint8Array[];
  #ended = false;

  constructor(answers: Uint8Array[]) {
    super();
    this.#answers = answers;
    queueMicrotask(() => this.dispatchEvent(new Event("open")));
  }

  send(message: Uint8Array): void {
    this.sent += 1;
    // The empty record that confirms the keys has no answer.
    const answer = message.length === 16 ? undefined : this.#answers.shift();
    if (answer) queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", { data: answer.slice().buffer })));
  }

  end(code: number): void {
    if (this.#ended) return;
    this.#ended = true;
    queueMicrotask(() => this.dispatchEvent(Object.assign(new Event("close"), { code })));
  }
}

function dial(answers: Uint8Array[], trust: Uint8Array | PairingCode, seed: number) {
  const socket = new RecordedHost(answers);
  const clock = new FakeClock();
  const seen = { messages: [] as unknown[], paired: [] as Uint8Array[], closed: [] as number[], disconnected: 0 };
  const port = connectWsPort({
    ...LOCAL_HOSTS.release,
    extensionId: EXTENSION_ID,
    browserKey: generateX25519(fixedRandom(0x40)),
    random: fixedRandom(seed),
    trust,
    onPaired: (key) => seen.paired.push(key),
    onClosed: (code) => seen.closed.push(code),
    createSocket: () => socket as unknown as WebSocket,
    clock,
  });
  port.onMessage.addListener((message) => seen.messages.push(message));
  port.onDisconnect.addListener(() => (seen.disconnected += 1));
  port.postMessage(HELLO);
  return { port, socket, clock, seen };
}

it("computes the shares and key of the CPace draft (appendix B.3)", async () => {
  const input = {
    code: new TextEncoder().encode("Password"),
    channel: new TextEncoder().encode("oc\x0bB_responder\x0bA_initiator"),
    sid: hex("7e4b4791d6a8ef019b936c79fb7f2c57"),
    ada: new TextEncoder().encode("ADa"),
  };
  const ya = [...hex("da3d23700a9e5699258aef94dc060dfda5ebb61f02a5ea77fad53f4ff0976d08")];
  const cpace = await startCpace(input, ya.reduceRight((sum, byte) => (sum << 8n) | BigInt(byte), 0n));
  expect(cpace.share).toEqual(hex("d40fb265a7abeaee7939d91a585fe59f7053f982c296ec413c624c669308f87a"));
  const yb = hex("08bcf6e9777a9c313a3db6daa510f2d398403319c2341bd506a92e672eb7e307");
  expect(await cpace.key(yb, new TextEncoder().encode("ADb"))).toEqual(
    hex("4c5469a16b2364c4b944ebc1a79e51d1674ad47db26e8718154f59faebfaa52d8346f30aa58377117eb20d527f2cbc5c76381f7fd372e89df8239f87f2e02ed1"),
  );
  for (const refused of [new Uint8Array(32), yb.slice(1), new Uint8Array(32).fill(0xff)]) {
    await expect(cpace.key(refused, new Uint8Array())).rejects.toThrow();
  }
});

it("pairs with the host by code, then connects by its key", async () => {
  const first = dial(host.pairing.map(bytes), new PairingCode(host.code), 1);
  await vi.waitFor(() => expect(first.seen.messages).toMatchObject([{ t: "auth.challenge" }]));
  expect(first.seen.paired).toEqual([bytes(host.hostKey)]);
  // A port this side closed says nothing more.
  first.port.disconnect();
  await new Promise(setImmediate);
  expect(first.seen).toMatchObject({ closed: [], disconnected: 0 });

  const again = dial(host.again.map(bytes), bytes(host.hostKey), 0x20);
  await vi.waitFor(() => expect(again.seen.messages).toMatchObject([{ t: "auth.challenge" }]));
  expect(again.seen.paired).toEqual([]);
  // The challenge again: a repeated record ends the line.
  again.socket.dispatchEvent(new MessageEvent("message", { data: bytes(host.again[1]!).buffer }));
  await vi.waitFor(() => expect(again.seen.disconnected).toBe(1));
  expect(again.seen.messages).toHaveLength(1);
});

it("stores no pairing and passes nothing on unless the host proves the code or its key", async () => {
  const changed = (messages: string[], at: number) =>
    messages.map(bytes).map((message, i) => (i === at ? message.with(-1, message.at(-1)! ^ 1) : message));
  const refused = [
    ...[0, 1, 2].map((at) => () => dial(changed(host.pairing, at), new PairingCode(host.code), 1)),
    () => dial(host.pairing.map(bytes), new PairingCode("AAAAAA"), 1),
    ...[0, 1].map((at) => () => dial(changed(host.again, at), bytes(host.hostKey), 0x20)),
    () => dial(host.again.map(bytes), generateX25519(fixedRandom(9)).publicKey, 0x20),
  ];
  for (const [i, start] of refused.entries()) {
    const { seen, socket } = start();
    await vi.waitFor(() => expect(seen.disconnected, `case ${i}`).toBe(1));
    expect(seen, `case ${i}`).toMatchObject({ messages: [], paired: [] });
    expect(socket.close).toHaveBeenCalledTimes(1);
  }
});

it("offers a code once, reports why the host closed, and gives up on a silent host", async () => {
  const code = new PairingCode(host.code);
  const { seen, socket } = dial([], code, 1);
  await vi.waitFor(() => expect(socket.sent).toBe(1));
  socket.end(4403);
  await vi.waitFor(() => expect(seen).toMatchObject({ closed: [4403], disconnected: 1 }));
  expect(() => dial([], code, 1)).toThrow("already used");

  const silent = dial([], bytes(host.hostKey), 1);
  await vi.waitFor(() => expect(silent.socket.sent).toBe(1));
  silent.clock.advance(10_000);
  await vi.waitFor(() => expect(silent.seen.disconnected).toBe(1));
});

it("carries whole frames in records and refuses the rest", () => {
  const key = new Uint8Array(32).fill(1);
  const line = () => new Line({ handshakeHash: key, send: new CipherState(key), recv: new CipherState(key) });
  const frame = new Uint8Array(200_000).map((_, i) => i % 251);
  const [a, b] = [line(), line()];
  const opened = a.seal(frame).map((record) => b.open(record));
  expect(opened.slice(0, -1).every((part) => part === null)).toBe(true);
  expect(opened.at(-1)).toEqual(frame);
  expect(() => a.seal(new Uint8Array(0))).toThrow();
  const raw = (...parts: Uint8Array[]) => {
    const [sender, receiver] = [new CipherState(key), line()];
    return () => parts.map((part) => receiver.open(sender.seal(part)));
  };
  const long = new Uint8Array(65_000);
  for (const parts of [[Uint8Array.of(1)], [Uint8Array.of(0)], [Uint8Array.of(2, 1)], [new Uint8Array(0)]]) {
    expect(raw(...parts)).toThrow();
  }
  expect(raw(...Array.from({ length: Math.ceil(MAX_HOST_FRAME_BYTES / 64_999) + 1 }, () => long))).toThrow();
});
