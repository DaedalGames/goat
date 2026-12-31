// A real goat2-host on a scratch data folder for the GOAT Apps suite, the built web app in front of it, and an agent whose
// every tool call the test names. Nothing here is a mock of the host, of an app or of its bridge.
import { spawn, type ChildProcess } from "node:child_process";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { createServer as createTcpServer, type AddressInfo } from "node:net";
import { homedir } from "node:os";
import { extname, join, normalize, resolve } from "node:path";
import { HostSocket } from "../../../../scripts/lib/mobile-e2e/host-client.ts";
import { assertIsolatedDataDir, hostEnv, replayProviderInstance, scratchProviderInstances } from "../../../../scripts/mobile-paired-e2e.ts";

const root = resolve(import.meta.dirname, "../../../..");
const scratch = join(homedir(), ".cache/goat2/scratch");
const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".json": "application/json",
  ".svg": "image/svg+xml", ".wasm": "application/wasm", ".woff2": "font/woff2", ".ico": "image/x-icon", ".png": "image/png",
};

/** The dev origin from which a debug host lets frames be shown. */
const WEB_PORT = 5733;

export const AGENT = { instanceId: "replay-dev", model: "replay-dev" } as const;

type Rpc = { readonly status: number; readonly json: Record<string, any> };

async function freePort(): Promise<number> {
  const server = createTcpServer();
  await new Promise<void>(done => server.listen(0, "127.0.0.1", done));
  const { port } = server.address() as AddressInfo;
  await new Promise(done => server.close(done));
  return port;
}

export async function until<T>(what: string, read: () => Promise<T | undefined> | T | undefined, ms = 30_000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    const value = await read();
    if (value !== undefined) return value;
    if (Date.now() > end) throw new Error("timed out waiting for " + what);
    await new Promise(done => setTimeout(done, 50));
  }
}

export class AppsRig {
  readonly dir: string;
  readonly dataDir: string;
  readonly log: string;
  webUrl = "";
  ws!: HostSocket;
  readonly cards = new Map<string, Record<string, any>>();
  private host: ChildProcess | undefined;
  private web: Server | undefined;
  private port = 0;

  constructor(name: string) {
    this.dir = join(scratch, "goat-apps-e2e", name);
    this.dataDir = assertIsolatedDataDir(join(this.dir, ".goat2-dev"), { home: homedir(), scratchRoots: [scratch] });
    this.log = join(this.dir, "host.log");
  }

  async start() {
    rmSync(this.dir, { recursive: true, force: true });
    mkdirSync(this.dataDir, { recursive: true, mode: 0o700 });
    const agent = replayProviderInstance(process.execPath, join(import.meta.dirname, "toolCallAgent.ts"), "none");
    writeFileSync(join(this.dataDir, "provider-instances.json"), JSON.stringify(scratchProviderInstances(agent)));
    this.port = await freePort();
    this.serveWeb();
    await this.startHost();
    await this.ws.command({ type: "client_settings_update", patch: { onboardingCompletedAt: new Date().toISOString() } });
  }

  get base() { return "http://127.0.0.1:" + this.port; }
  private get token(): string { return JSON.parse(readFileSync(join(this.dataDir, "host.json"), "utf8")).token; }

  async startHost() {
    rmSync(join(this.dataDir, "host.json"), { force: true });
    this.webUrl = "http://127.0.0.1:" + WEB_PORT;
    const env = { ...hostEnv(process.env, this.dataDir), GOAT2_HOST_PORT: String(this.port), GOAT2_WEB_URL: this.webUrl, GOAT2_SHELL_PROBE: "0" };
    const out = openSync(this.log, "a");
    const host = spawn(process.env.GOAT2_REAL_HOST_BIN ?? join(root, "target/debug/goat2-host"), ["serve"], { env, stdio: ["ignore", out, out] });
    closeSync(out);
    this.host = host;
    await until("the host", async () => {
      if (host.exitCode !== null) throw new Error("goat2-host ended early, see " + this.log);
      if (!existsSync(join(this.dataDir, "host.json"))) return undefined;
      return (await fetch(this.base + "/health").catch(() => null))?.ok ? true : undefined;
    }, 90_000);
    this.ws = await HostSocket.connect(this.port, this.token);
    this.ws.listen(frame => {
      const card = frame.card as { id: string } | undefined;
      if (frame.type === "card_changed" && card) this.cards.set(card.id, card);
    });
    await this.ws.subscribe({ type: "subscribe_cards" }, "cards_caught_up", 60_000);
  }

  async stopHost() {
    const host = this.host;
    this.ws?.close();
    if (!host || host.exitCode !== null || host.signalCode !== null) return;
    const gone = new Promise<void>(done => host.once("exit", () => done()));
    host.kill("SIGTERM");
    const kill = setTimeout(() => host.kill("SIGKILL"), 20_000);
    await gone;
    clearTimeout(kill);
  }

  async stop() {
    await this.stopHost();
    this.web?.closeAllConnections();
    await new Promise<void>(done => this.web ? this.web.close(() => done()) : done());
  }

  /** The built app, told where its host is the way the desktop preload tells it. */
  private serveWeb() {
    const dist = join(root, "apps/web/dist");
    const shellPolicy = /\/artifact-shell\.html\n((?: {2}.*\n)+)/.exec(readFileSync(join(dist, "_headers"), "utf8"))?.[1] ?? "";
    this.web = createServer((request, response) => {
      const path = normalize(new URL(request.url ?? "/", "http://local").pathname);
      const file = join(dist, path);
      const known = path !== "/" && file.startsWith(dist) && existsSync(file) && extname(file) !== "";
      response.setHeader("content-type", known ? TYPES[extname(file)] ?? "application/octet-stream" : "text/html; charset=utf-8");
      if (path === "/artifact-shell.html") {
        for (const line of shellPolicy.trim().split("\n").filter(line => !line.trim().startsWith("!"))) {
          const at = line.indexOf(":");
          response.setHeader(line.slice(0, at).trim(), line.slice(at + 1).trim());
        }
      }
      if (known) return void response.end(readFileSync(file));
      const config = JSON.stringify({ wsUrl: "ws://127.0.0.1:" + this.port + "/ws", token: existsSync(join(this.dataDir, "host.json")) ? this.token : "" });
      const page = readFileSync(join(dist, "index.html"), "utf8");
      response.end(page.replace("<head>", "<head><script>window.goat2Host=" + config + "</script>"));
    });
    this.web.listen(WEB_PORT, "127.0.0.1");
  }

  async rpc(op: string, body: Record<string, unknown> = {}): Promise<Rpc> {
    const response = await fetch(this.base + "/api/apps/rpc/" + op, {
      method: "POST", headers: { authorization: "Bearer " + this.token, "content-type": "application/json" }, body: JSON.stringify(body),
    });
    return { status: response.status, json: await response.json() as Record<string, any> };
  }

  /** Starts a thread whose agent makes exactly these calls, and gives what the host answered to each. */
  async agent(calls: ReadonlyArray<AgentCall>, options: Record<string, unknown> = {}) {
    const started = await this.ws.command({ type: "start_thread", kind: "user", title: "Apps agent", cwd: this.dir, modelSelection: AGENT, text: prompt(calls), ...options });
    const threadId = String(started.threadId);
    return { threadId, answers: await this.answers(threadId, calls.length) };
  }

  async tell(threadId: string, calls: ReadonlyArray<AgentCall>) {
    const before = (await this.lines(threadId)).length;
    await this.ws.command({ type: "send_input", threadId, text: prompt(calls), mode: "followup" });
    return this.answers(threadId, calls.length, before);
  }

  async lines(threadId: string): Promise<Array<Record<string, any>>> {
    const lines: Array<Record<string, any>> = [];
    const stop = this.ws.listen(frame => {
      if (frame.threadId !== threadId) return;
      if (frame.type === "thread_event") lines.push(frame.line as Record<string, any>);
      if (frame.type === "thread_event_batch") lines.push(...frame.lines as Array<Record<string, any>>);
    });
    const { subId } = await this.ws.subscribe({ type: "subscribe_thread", threadId, after: null }, "thread_caught_up");
    stop();
    this.ws.send({ type: "unsubscribe", subId });
    return lines;
  }

  private answers(threadId: string, count: number, after = 0) {
    return until("the answers of the agent in " + threadId, async () => {
      const text = JSON.stringify((await this.lines(threadId)).slice(after));
      const found = [...text.matchAll(/E2E_ANSWER ([A-Za-z0-9+/=]+) END/g)].map(match => Buffer.from(match[1] ?? "", "base64").toString("utf8"));
      const each = [...new Set(found)].map(answer => JSON.parse(answer) as AgentAnswer);
      return each.length >= count ? each.sort((a, b) => a.n - b.n) : undefined;
    }, 90_000);
  }
}

export type AgentCall = { readonly path: string; readonly args?: Record<string, unknown> };
export type AgentAnswer = { readonly n: number; readonly path: string; readonly ok: boolean; readonly text: string };

export function prompt(calls: ReadonlyArray<AgentCall>) {
  return "E2E_CALLS " + Buffer.from(JSON.stringify({ at: Date.now() + Math.random(), calls })).toString("base64") + " END";
}
