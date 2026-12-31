// Types secrets, logins and cards with fill_fields.js. It checks the origins and types in one call in an isolated world, so
// no navigation or page script comes between the two.
import { readFileSync } from "node:fs";
import { isIP } from "node:net";
import CARD_GATEWAYS from "../../../../../packages/browser-core/src/page-scripts/card_gateways.json" with { type: "json" };
import type { DebuggerSend, DomFillOutcome, LiveSession, SessionLookup } from "./AutomationDomHelpers.ts";
import { FILL_FIELDS_SCRIPT, isolatedWorld, readTopFrameId, resolveInWorld } from "./AutomationPortShared.ts";
import { agentPolicyRefusal } from "./browserPolicy.ts";
import type { DomSnapshot } from "./ObservationDraftBuilder.ts";
import type { OpenFrame } from "./OopifRouting.ts";

const FILL_WORLD_NAME = "goat2-fill-fields";
const FRAME_PROOF_SCRIPT = readFileSync(new URL("../../../../../packages/browser-core/src/page-scripts/fill_frame_proof.js", import.meta.url), "utf8").trim();
const CARD_FRAME_SCRIPT = readFileSync(new URL("../../../../../packages/browser-core/src/page-scripts/card_frame.js", import.meta.url), "utf8").trim();
const PROVEN_FILL_SCRIPT = `function (args, target) { return ${FRAME_PROOF_SCRIPT}(args) || ${FILL_FIELDS_SCRIPT.trim()}(args, target); }`;

// target_gone means nothing was typed. With unknown_after_effect the page may have received the fill.
export type FillRefusal = "field_mismatch" | "origin_mismatch" | "top_origin_mismatch" | "card_form_unclear" | "redaction_refused" | "target_gone" | "unknown_after_effect" | "devtools_open" | "unavailable" | null;

interface FillInput {
  readonly tabId: string;
  readonly backendNodeId: number | undefined;
  readonly frameId: string | undefined;
  /** What fill_fields.js takes. A value that is not given is left out. */
  readonly args: { readonly kind: "secret" | "one_time_code" | "login" | "card"; readonly origin: string } & Readonly<Record<string, string | boolean | undefined>>;
}

interface FillTarget {
  readonly session: LiveSession;
  readonly frameId: string;
  /** Whether the documents around the frame may surround it. Left out for the page itself. */
  readonly admits?: (around: readonly unknown[]) => boolean | Promise<boolean>;
}

type CardParts = Readonly<Partial<Record<"number" | "expiryMonth" | "expiryYear" | "cvc" | "name", string | undefined>>>;
/** A part's key in the arguments of fill_fields.js, and its name in the answer. */
const CARD_PARTS = [["number", "number"], ["expiryMonth", "expMonth"], ["expiryYear", "expYear"], ["cvc", "cvc"], ["name", "name"]] as const;
const PROBE = { ...Object.fromEntries(CARD_PARTS.map(([key]) => [key, ""])), probe: true, seen: true };
/** How long a frame may take to say which parts it asks for. */
const ASK_MS = 3_000;
const MAX_IFRAMES = 64;

/** A payment gateway's frame a person can see on the page, and the parts of a card it shows fields for. */
interface CardGateway {
  readonly target: FillTarget;
  readonly origin: string;
  readonly asked: readonly string[];
  readonly x: number;
  readonly y: number;
}
interface CardFramePlace {
  readonly src: string;
  readonly shown: boolean;
  readonly gift: boolean;
  readonly x: number;
  readonly y: number;
}

/** The registrable domain of an https origin, or null. Different customers of a shared host are different sites. */
function secureSite(origin: string, isPublicSuffix: (domain: string) => boolean): string | null {
  const { protocol, hostname } = new URL(origin);
  if (protocol !== "https:" || isIP(hostname) !== 0) return null;
  const labels = hostname.split(".");
  const suffix = labels.findIndex((_, at) => isPublicSuffix(labels.slice(at).join(".")));
  return suffix < 1 ? null : labels.slice(suffix - 1).join(".");
}

/** Whether every document around the frame belongs to its site. An opaque origin is "null", which is no address. */
async function surroundedByOwnSite(origin: string, around: readonly unknown[]): Promise<boolean> {
  if (around.length === 0) return true;
  // The suffix list is large, so it loads with the first frame that needs it.
  const policy = await import("../../passkeys/policy.ts").catch(() => null);
  if (policy === null) return false;
  const { isPublicSuffix } = policy;
  const site = secureSite(origin, isPublicSuffix);
  return around.every((ancestor) => typeof ancestor === "string" && URL.canParse(ancestor) && site !== null && secureSite(ancestor, isPublicSuffix) === site);
}

/** Whether a url is on a listed payment gateway, over https and on its usual port. A host the person blocked is not. */
function isCardGateway(address: string): boolean {
  if (!URL.canParse(address)) return false;
  const { protocol, port, hostname } = new URL(address);
  return protocol === "https:" && port === "" && CARD_GATEWAYS.some((host) => hostname === host || hostname.endsWith("." + host)) && agentPolicyRefusal(address) === null;
}

/** What work answers, or null when it fails or takes too long. */
async function answerOf<T>(work: Promise<T>): Promise<T | null> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<null>((resolve) => (timer = setTimeout(() => resolve(null), ASK_MS)));
  return Promise.race([work.catch(() => null), late]).finally(() => clearTimeout(timer));
}

/** The page's iframes: the element, the frame that holds it, and what it shows when that is in the page's own process. */
async function iframesOf(send: DebuggerSend) {
  const { documents, strings } = (await send("DOMSnapshot.captureSnapshot", { computedStyles: [] })) as DomSnapshot;
  return documents.flatMap(({ frameId, nodes }) => {
    const inside = new Map(nodes.contentDocumentIndex?.index.map((node, at) => [node, documents[nodes.contentDocumentIndex?.value[at] ?? -1]]));
    return (nodes.nodeName ?? []).flatMap((name, node) => {
      if (strings[name] !== "IFRAME") return [];
      const shows = inside.get(node);
      return [{ element: nodes.backendNodeId?.[node] ?? 0, holder: strings[frameId] ?? "", shows: shows && { frameId: strings[shows.frameId] ?? "", url: strings[shows.documentURL] ?? "" } }];
    });
  });
}

/** What the page shows of an iframe. Nothing secret is sent for this. */
async function placeOf(send: DebuggerSend, holder: string, element: number): Promise<CardFramePlace | null> {
  const world = await isolatedWorld(send, holder, FILL_WORLD_NAME);
  const objectId = world === null ? null : await resolveInWorld(send, element, world);
  if (objectId === null) return null;
  try {
    const reply = (await send("Runtime.callFunctionOn", { objectId, functionDeclaration: CARD_FRAME_SCRIPT, returnByValue: true })) as { readonly result?: { readonly value?: CardFramePlace } } | null;
    return reply?.result?.value ?? null;
  } finally {
    await send("Runtime.releaseObject", { objectId }).catch(() => undefined);
  }
}

export function createCredentialFillHelpers(sessionFor: SessionLookup) {
  const targetOf = async (
    tabId: string,
    backendNodeId: number | undefined,
    frameId: string | undefined,
    origin: string,
  ): Promise<FillTarget | FillRefusal> => {
    const top = await sessionFor(tabId);
    if (top === null || typeof top === "string") return top;
    const topFrameId = await readTopFrameId((method, params) => top.send(method, params)).catch(() => null);
    // Observed main-frame refs carry the top frame's id.
    if (frameId === undefined || frameId === topFrameId) return topFrameId === null ? "origin_mismatch" : { session: top, frameId: topFrameId };
    // A frame alone names no field, and the focused element is looked up in the top document only.
    if (backendNodeId === undefined) return "field_mismatch";
    const session = await sessionFor(tabId, frameId);
    return session === null || typeof session === "string" ? session : { session, frameId, admits: (around) => surroundedByOwnSite(origin, around) };
  };

  const runFill = async (input: FillInput, known?: FillTarget): Promise<DomFillOutcome | FillRefusal> => {
    const target = known ?? (await targetOf(input.tabId, input.backendNodeId, input.frameId, input.args.origin));
    if (target === null || typeof target === "string") return target;
    const { session } = target;
    const send = (method: string, params: Record<string, unknown>) => session.send(method, params);
    let objectId: string | null = null;
    let started = false;
    try {
      const executionContextId = await isolatedWorld(send, target.frameId, FILL_WORLD_NAME);
      if (executionContextId === null) return "origin_mismatch";
      if (input.backendNodeId !== undefined) {
        // The world belongs to the document of the frame. A node of another document cannot be resolved in it.
        objectId = await resolveInWorld(send, input.backendNodeId, executionContextId).catch((error: unknown) => {
          if (/no node|could not find node/i.test(error instanceof Error ? error.message : String(error))) throw error;
          return null;
        });
        if (objectId === null) return "origin_mismatch";
      }
      let ancestors: readonly unknown[] | undefined;
      if (target.admits) {
        // Nothing secret is sent for this.
        const proof = (await send("Runtime.callFunctionOn", {
          executionContextId,
          functionDeclaration: FRAME_PROOF_SCRIPT,
          arguments: [{ value: { origin: input.args.origin } }],
          returnByValue: true,
        })) as { readonly exceptionDetails?: unknown; readonly result?: { readonly value?: { readonly ancestors?: readonly unknown[] } | null } } | null;
        if (!proof || proof.exceptionDetails !== undefined) return "top_origin_mismatch";
        ancestors = proof.result?.value?.ancestors ?? [];
        if (!(await target.admits(ancestors))) return "top_origin_mismatch";
      }
      started = true;
      const reply = (await send("Runtime.callFunctionOn", {
        executionContextId,
        functionDeclaration: ancestors ? PROVEN_FILL_SCRIPT : FILL_FIELDS_SCRIPT,
        arguments: [{ value: { ...input.args, ...(ancestors ? { ancestors } : {}) } }, ...(objectId === null ? [] : [{ objectId }])],
        returnByValue: true,
      })) as { readonly exceptionDetails?: unknown; readonly result?: { readonly value?: unknown } } | null;
      // The script can throw after a value was written: never report that as nothing typed.
      return reply?.exceptionDetails === undefined ? readAnswer(reply?.result?.value) : "unknown_after_effect";
    } catch {
      // Also when the context is gone: a page can take its own frame away on the input it just received.
      if (started) return "unknown_after_effect";
      if (session.isDestroyed()) return null;
      return session.isDevToolsOpened() ? "devtools_open" : "target_gone";
    } finally {
      if (objectId) await session.send("Runtime.releaseObject", { objectId }).catch(() => undefined);
    }
  };

  /** The payment gateway frames of the page. An agent never sees them, so a card fill looks for them itself. */
  const cardGateways = async (tabId: string, top: LiveSession, origin: string, open: OpenFrame) => {
    const frames = await answerOf(iframesOf(top.send));
    // The browser says who is around the frame. A card belongs to the page, so that is the page's own origin throughout.
    const admits = (own: string) => (around: readonly unknown[]) => origin.startsWith("https://") && (around.length === 0 ? own === origin : around.every((each) => each === origin));
    const look = async ({ element, holder, shows }: Awaited<ReturnType<typeof iframesOf>>[number]): Promise<CardGateway | "left_out" | "unused" | "silent" | null> => {
      let { frameId, url } = shows ?? { frameId: "", url: "" };
      let send = top.send;
      if (!shows) {
        const { node } = (await top.send("DOM.describeNode", { backendNodeId: element })) as { readonly node: { readonly frameId: string } };
        frameId = node.frameId;
        send = await open(frameId);
        url = ((await send("Page.getFrameTree")) as { readonly frameTree: { readonly frame: { readonly url: string } } }).frameTree.frame.url;
      }
      if (!isCardGateway(url)) {
        // One that is still loading may show another form in a moment.
        if (!/^(?:$|about:)/u.test(url)) return null;
        const place = await placeOf(top.send, holder, element);
        return place?.shown && isCardGateway(place.src) ? "silent" : null;
      }
      const own = new URL(url).origin;
      const target = { session: { ...top, send }, frameId, admits: admits(own) };
      const answer = await runFill({ tabId, backendNodeId: undefined, frameId, args: { ...PROBE, kind: "card", origin: own } }, target);
      if (answer === "top_origin_mismatch") return "left_out";
      const place = await placeOf(top.send, holder, element);
      if (place === null) return "silent";
      if (!place.shown || place.gift) return "unused";
      if (!isCardGateway(place.src)) return "left_out";
      return answer === null || typeof answer === "string" ? "silent" : { target, origin: own, asked: answer.filledFields, x: place.x, y: place.y };
    };
    if (frames === null || frames.length > MAX_IFRAMES) return null;
    return Promise.all(frames.map(async (frame) => {
      const found = await answerOf(look(frame).then((seen) => ({ seen })));
      if (found) return found.seen;
      const place = await answerOf(placeOf(top.send, frame.holder, frame.element));
      return place?.shown && isCardGateway(place.src) ? "silent" : null;
    }));
  };

  /** Types a card into the page and into the frames of one payment gateway. Each frame is sent only the parts it asks for. */
  const runCardFill = async (input: FillInput, card: CardParts, claimOrigin?: (origin: string) => Promise<boolean>): Promise<DomFillOutcome | FillRefusal> => {
    const page = (args: Readonly<Record<string, string | boolean | undefined>>, backendNodeId = input.backendNodeId) => runFill({ ...input, backendNodeId, args: { ...input.args, ...args } });
    const top = await sessionFor(input.tabId);
    if (top === null || typeof top === "string") return top;
    const topFrameId = await readTopFrameId(top.send).catch(() => null);
    if (!top.withFrames || (input.frameId !== undefined && input.frameId !== topFrameId)) return page(card);
    return top.withFrames(async (open) => {
      const found = await cardGateways(input.tabId, top, input.args.origin, open);
      if (found === null || found.includes("silent")) return "card_form_unclear";
      if (found.every((each) => each === null)) return page(card);
      const gateways = found.filter((each) => each !== null && typeof each === "object").sort((a, b) => a.y - b.y || a.x - b.x);
      // The form this fill types into, and then any form of the page.
      const asks: boolean[] = [];
      for (const answer of [await answerOf(page(PROBE)), await answerOf(runFill({ ...input, backendNodeId: undefined, args: { ...input.args, ...PROBE, wide: true } }))]) {
        if (answer === null || (typeof answer === "string" && answer !== "field_mismatch")) return answer === null || answer === "unknown_after_effect" ? "card_form_unclear" : answer;
        asks.push(typeof answer === "object" && answer.filledFields.includes("number"));
      }
      const [near, anywhere] = asks;
      const [first, second] = gateways.filter(({ asked }) => asked.includes("number"));
      if (found.includes("left_out") && !near && !anywhere && gateways.every(({ asked }) => asked.length === 0)) return "top_origin_mismatch";
      if (near && !first) return page({ ...card, seen: true });
      // Another form than the one the person looks at could take the card.
      if (near || anywhere || !first || second) return "card_form_unclear";
      // A script of the agent may still run on the gateway's origin.
      if (claimOrigin && !(await claimOrigin(first.origin))) return "redaction_refused";
      const left: Partial<Record<keyof CardParts, string | undefined>> = { ...card };
      const slices = [first, ...gateways.filter((each) => each !== first && each.origin === first.origin)].map(({ target, origin, asked }) => {
        const slice: Partial<Record<keyof CardParts, string | undefined>> = {};
        for (const [key, name] of CARD_PARTS) {
          if (!asked.includes(name) || left[key] === undefined) continue;
          slice[key] = left[key];
          delete left[key];
        }
        return { target, args: { ...slice, kind: "card" as const, origin, seen: true } };
      });
      const typed = new Set<string>();
      if (Object.values(left).some((part) => part !== undefined)) {
        const answer = await page({ ...left, seen: true, rest: true });
        if (answer === null || typeof answer === "string") return answer;
        for (const name of answer.filledFields) typed.add(name);
      }
      for (const { target, args } of slices) {
        const answer = await runFill({ tabId: input.tabId, backendNodeId: undefined, frameId: target.frameId, args }, target);
        if (answer === "unknown_after_effect") return answer;
        // Any other refusal means that nothing was typed there.
        if (answer !== null && typeof answer === "object") for (const name of answer.filledFields) typed.add(name);
      }
      const wanted = CARD_PARTS.filter(([key]) => card[key] !== undefined);
      return { delivery: typed.size === 0 ? "none" : typed.size < wanted.length ? "partial" : "complete", filledFields: wanted.map(([, name]) => name).filter((name) => typed.has(name)) };
    });
  };

  return {
    async fillSecretField(
      tabId: string,
      backendNodeId: number | undefined,
      value: string,
      origin: string,
      kind: "secret" | "one_time_code" = "secret",
      frameId?: string,
    ): Promise<"ok" | FillRefusal> {
      const ran = await runFill({ tabId, backendNodeId, frameId, args: { kind, origin, value } });
      return ran === null || typeof ran === "string" ? ran : "ok";
    },

    fillLoginFields(
      tabId: string,
      backendNodeId: number | undefined,
      credentials: { readonly username?: string; readonly password?: string },
      origin: string,
      frameId?: string,
    ): Promise<DomFillOutcome | FillRefusal> {
      return runFill({ tabId, backendNodeId, frameId, args: { kind: "login", origin, username: credentials.username, password: credentials.password } });
    },

    fillCardFields(
      tabId: string,
      backendNodeId: number | undefined,
      card: { readonly number?: string; readonly expMonth?: string; readonly expYear?: string; readonly cvc?: string; readonly name?: string },
      origin: string,
      frameId?: string,
      claimOrigin?: (origin: string) => Promise<boolean>,
    ): Promise<DomFillOutcome | FillRefusal> {
      const { number, expMonth: expiryMonth, expYear: expiryYear, cvc, name } = card;
      return runCardFill({ tabId, backendNodeId, frameId, args: { kind: "card", origin } }, { number, expiryMonth, expiryYear, cvc, name }, claimOrigin);
    },
  };
}

/** The answer of fill_fields.js: a refusal, or which fields it typed into. An answer it never gives may hide a fill. */
function readAnswer(raw: unknown): DomFillOutcome | FillRefusal {
  if (raw === "origin_mismatch") return raw;
  const { error, delivery, filledFields } = (raw ?? {}) as { readonly error?: unknown; readonly delivery?: unknown; readonly filledFields?: unknown };
  if (error === "target_gone" || error === "field_mismatch" || error === "top_origin_mismatch") return error;
  if (delivery !== "complete" && delivery !== "partial" && delivery !== "none") return "unknown_after_effect";
  return { delivery, filledFields: Array.isArray(filledFields) ? filledFields.filter((name): name is string => typeof name === "string") : [] };
}
