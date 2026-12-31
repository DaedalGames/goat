// Real Chromium browser test for GOAT Apps Shell Bridge v2 (Track A-Core HTTP wire + M0 Contracts 2 & 2.3):
// - /api/artifacts/storage/{get,getWithRev,set,delete,keys} with HTTP 409 expectedRev conflict
// - /api/artifacts/storage/events abortable long-poll delivering kv_changed -> onChange AND app_tool_call -> goat.tool.call -> POST /api/apps/rpc/tool_result
// - window.goat.composer.attachChip -> active composer chips store + formatted payload
// - app_not_open immediate fallback when no frame is mounted
import { afterEach, describe, expect, it } from "vitest";
import { attachGoatAppBridge } from "./appBridge.ts";

function buildTestAppBootstrap(): string {
  return [
    "<script>(function(){'use strict';",
    "var ch=new MessageChannel(),port=ch.port1,nextId=1,pending=new Map(),kvSubs=new Set(),toolHandlers=new Map();",
    "function invoke(type,op,args){return new Promise(function(resolve,reject){var id=nextId++;pending.set(id,{resolve:resolve,reject:reject});port.postMessage({type:type,id:id,op:op,args:args||{}});});}",
    "port.onmessage=function(ev){var m=ev.data;if(!m||typeof m!=='object')return;",
    "if(m.type==='goat.storage.event'&&m.event==='kv_changed'){kvSubs.forEach(function(fn){try{fn({key:m.key,rev:m.rev,op:m.op,source:m.source});}catch(_){}});return;}",
    "if(m.type==='goat.tool.call'){var callId=m.callId,name=m.name,handler=toolHandlers.get(name);",
    "if(!handler){port.postMessage({type:'goat.tool.result',callId:callId,ok:false,code:'tool_not_found',message:'No handler registered for tool: '+name});return;}",
    "Promise.resolve().then(function(){return handler(m.args||{});}).then(",
    "function(val){port.postMessage({type:'goat.tool.result',callId:callId,ok:true,value:val});},",
    "function(err){port.postMessage({type:'goat.tool.result',callId:callId,ok:false,code:(err&&err.code)||'tool_error',message:err&&err.message?String(err.message):String(err)});}",
    ");return;}",
    "if(typeof m.id==='number'&&pending.has(m.id)){var slot=pending.get(m.id);pending.delete(m.id);if(m.ok){slot.resolve(m.value);}else{var e=new Error(m.code||'bridge_error');e.code=m.code||'bridge_error';if(typeof m.currentRev==='number')e.currentRev=m.currentRev;slot.reject(e);}}};",
    "window.parent.postMessage({type:'goat.bridge.hello',bridges:['storage','composer','tools']},'*',[ch.port2]);",
    "var goat=window.goat||{};",
    "Object.defineProperty(goat,'storage',{enumerable:true,value:Object.freeze({get:function(k){return invoke('goat.storage','get',{key:String(k)});},getWithRev:function(k){return invoke('goat.storage','getWithRev',{key:String(k)});},set:function(k,v,o){var a={key:String(k),value:String(v)};if(o&&typeof o.expectedRev==='number')a.expectedRev=o.expectedRev;if(o&&typeof o.keepConflict==='boolean')a.keepConflict=o.keepConflict;return invoke('goat.storage','set',a);},delete:function(k,o){var a={key:String(k)};if(o&&typeof o.expectedRev==='number')a.expectedRev=o.expectedRev;return invoke('goat.storage','delete',a);},keys:function(p){var a={};if(typeof p==='string')a.prefix=p;return invoke('goat.storage','keys',a);},onChange:function(cb){if(typeof cb==='function')kvSubs.add(cb);return function(){kvSubs.delete(cb);};}})});",
    "Object.defineProperty(goat,'composer',{enumerable:true,value:Object.freeze({attachChip:function(chip){return invoke('goat.composer','attachChip',{chip:chip});}})});",
    "Object.defineProperty(goat,'tools',{enumerable:true,value:Object.freeze({handle:function(name,fn){if(typeof name==='string'&&typeof fn==='function'){toolHandlers.set(name,fn);}return function(){if(toolHandlers.get(name)===fn)toolHandlers.delete(name);};}})});",
    "window.goat=goat;})();</script>",
  ].join("");
}
import { setAppsHttpTransportForTest, type AppsHttpTransport } from "./appsApi.ts";
import {
  __resetAppComposerChipsForTests,
  formatAppComposerChipsForSend,
  getAppComposerChips,
  setActiveComposerDraftKey,
} from "./composerAppChips.ts";
import { GoatAppToolRelay } from "./toolRelay.ts";
import type { AppToolResultPayload } from "./types.ts";

const frames: HTMLIFrameElement[] = [];

afterEach(() => {
  for (const frame of frames.splice(0)) frame.remove();
  setAppsHttpTransportForTest(null);
  __resetAppComposerChipsForTests();
});

function sandboxed(html: string): HTMLIFrameElement {
  const iframe = document.createElement("iframe");
  iframe.setAttribute("sandbox", "allow-scripts");
  iframe.srcdoc = html;
  frames.push(iframe);
  return iframe;
}

function waitForMarker(marker: string): Promise<unknown> {
  return new Promise((resolve) => {
    const onMessage = (ev: MessageEvent) => {
      if (ev.data && ev.data.marker === marker) {
        window.removeEventListener("message", onMessage);
        resolve(ev.data.data);
      }
    };
    window.addEventListener("message", onMessage);
  });
}

describe("GOAT Apps Shell Bridge v2 + /api/artifacts/storage/events long-poll (Chromium sandbox)", () => {
  it("handles storage v2 + HTTP 409 conflict, composer.attachChip, and long-poll kv_changed + app_tool_call -> /api/apps/rpc/tool_result", async () => {
    setActiveComposerDraftKey("thread-canvas-1");

    const kv = new Map<string, { value: string; rev: number }>();
    const setRequests: Array<Record<string, unknown>> = [];
    const toolResultsPosted: Array<{ url: string; auth: string | null; body: AppToolResultPayload }> = [];
    const queuedPollEvents: Array<Record<string, unknown>> = [];
    let pollWaiter: (() => void) | null = null;
    let pollSeq = 0;

    const pushHostEvent = (ev: Record<string, unknown>) => {
      queuedPollEvents.push(ev);
      const wake = pollWaiter;
      pollWaiter = null;
      wake?.();
    };

    const fetcher = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const body = (init?.body ? JSON.parse(String(init.body)) : {}) as Record<string, unknown>;
      const auth = new Headers(init?.headers).get("authorization");

      if (url.endsWith("/api/apps/rpc/tool_result")) {
        toolResultsPosted.push({ url, auth, body: body as unknown as AppToolResultPayload });
        return new Response(JSON.stringify({ ok: true }), { status: 200 });
      }

      if (url.endsWith("/api/artifacts/storage/events")) {
        expect(auth).toBe("Bearer frame-handle-42");
        expect(body.frameGeneration).toBe(9);
        if (queuedPollEvents.length === 0) {
          await new Promise<void>((resolve) => {
            pollWaiter = resolve;
            init?.signal?.addEventListener("abort", () => resolve(), { once: true });
          });
        }
        if (init?.signal?.aborted) {
          throw new DOMException("Aborted", "AbortError");
        }
        const batch = queuedPollEvents.splice(0);
        pollSeq += batch.length;
        return new Response(JSON.stringify({ value: { seq: pollSeq, reset: false, events: batch } }), { status: 200 });
      }

      if (url.includes("/api/artifacts/storage/")) {
        expect(auth).toBe("Bearer frame-handle-42");
        const op = url.slice(url.lastIndexOf("/") + 1);
        const key = typeof body.key === "string" ? body.key : "";
        const expectedRev = typeof body.expectedRev === "number" ? body.expectedRev : undefined;

        if (op === "set") {
          setRequests.push(body);
          const cur = kv.get(key);
          const curRev = cur?.rev ?? 0;
          if (expectedRev !== undefined && expectedRev !== curRev) {
            let conflictKey: string | undefined;
            if (body.keepConflict === true) {
              conflictKey = `conflict/${key}/1735600001234`;
              kv.set(conflictKey, { value: String(body.value ?? ""), rev: 1 });
            }
            return new Response(
              JSON.stringify({
                code: "conflict",
                currentRev: curRev,
                ...(conflictKey ? { conflictKey } : {}),
              }),
              { status: 409 },
            );
          }
          const nextRev = curRev + 1;
          kv.set(key, { value: String(body.value ?? ""), rev: nextRev });
          return new Response(JSON.stringify({ value: { rev: nextRev }, rev: nextRev }), { status: 200 });
        }
        if (op === "getWithRev") {
          const cur = kv.get(key);
          return new Response(JSON.stringify({ value: cur ? { value: cur.value, rev: cur.rev } : null }), { status: 200 });
        }
        if (op === "keys") {
          const prefix = typeof body.prefix === "string" ? body.prefix : "";
          const keys = [...kv.keys()].filter((k) => (prefix ? k.startsWith(prefix) : true)).sort();
          return new Response(JSON.stringify({ value: keys }), { status: 200 });
        }
        if (op === "delete") {
          const cur = kv.get(key);
          const curRev = cur?.rev ?? 0;
          if (expectedRev !== undefined && expectedRev !== curRev) {
            return new Response(JSON.stringify({ code: "conflict", currentRev: curRev }), { status: 409 });
          }
          return new Response(JSON.stringify({ value: kv.delete(key) }), { status: 200 });
        }
      }

      return new Response(JSON.stringify({ code: "not_found", message: url }), { status: 404 });
    }) as unknown as typeof fetch;

    const rpcTransport: AppsHttpTransport = {
      base: "http://127.0.0.1:4242",
      token: "ui-secret-tok",
      fetcher,
    };

    const relay = new GoatAppToolRelay();

    // Before frame is mounted, app_tool_call immediately submits app_not_open.
    const closedReplies: AppToolResultPayload[] = [];
    await relay.dispatchToolCall(
      { type: "app_tool_call", callId: "call-closed", appId: "goat-canvas", tool: "list_frames", args: {} },
      (payload) => {
        closedReplies.push(payload);
      },
    );
    expect(closedReplies).toEqual([
      {
        callId: "call-closed",
        ok: false,
        code: "app_not_open",
        message: "App frame is not open",
      },
    ]);

    const bootstrap = buildTestAppBootstrap();
    const appScript = `<script>
      (async function(){
        var events = [];
        window.goat.storage.onChange(function(ev){
          events.push(ev);
          parent.postMessage({ marker: 'kv-event', data: ev }, '*');
        });
        window.goat.tools.handle('read_selection', function(args) {
          return { selectedIds: ['frame_1'], includeMeta: Boolean(args.includeMeta) };
        });
        var r1 = await window.goat.storage.set('doc/hero', 'v1', { expectedRev: 0 });
        var r2 = await window.goat.storage.getWithRev('doc/hero');
        await window.goat.storage.set('other/key', 'x');
        var docKeys = await window.goat.storage.keys('doc/');
        var conflictErr = null;
        try {
          await window.goat.storage.set('doc/hero', 'stale', { expectedRev: 0, keepConflict: true });
        } catch (err) {
          conflictErr = err.message;
        }
        await window.goat.composer.attachChip({
          appId: 'goat-canvas',
          kind: 'frame',
          id: 'hero-1',
          label: 'Hero Frame',
          summary: '1440x900 desktop layout',
          meta: { layerCount: 12 }
        });
        parent.postMessage({ marker: 'phase1-done', data: { r1: r1, r2: r2, docKeys: docKeys, conflictErr: conflictErr } }, '*');
      })();
    </script>`;

    const iframe = sandboxed(bootstrap + appScript);
    const detach = attachGoatAppBridge(iframe, {
      appId: "goat-canvas",
      storageAllowed: true,
      composerChipAllowed: true,
      toolsAllowed: true,
      base: "http://127.0.0.1:4242",
      bridgeHandle: "frame-handle-42",
      frameGeneration: 9,
      fetcher,
      rpcTransport,
      toolRelay: relay,
    });

    const phase1Promise = waitForMarker("phase1-done");
    const kvEventPromise = waitForMarker("kv-event");
    document.body.append(iframe);

    const phase1 = (await phase1Promise) as {
      r1: { rev: number };
      r2: { value: string; rev: number };
      docKeys: string[];
      conflictErr: string;
    };
    expect(phase1.r1).toEqual({ rev: 1 });
    expect(phase1.r2).toEqual({ value: "v1", rev: 1 });
    expect(phase1.docKeys).toEqual(["doc/hero"]);
    expect(phase1.conflictErr).toBe("conflict");
    // Verify expectedRev: 0 is forwarded (never dropped as falsy) and keepConflict: true creates conflict copy on 409.
    expect(setRequests[0]).toEqual({ frameGeneration: 9, key: "doc/hero", value: "v1", expectedRev: 0 });
    expect(setRequests[2]).toEqual({
      frameGeneration: 9,
      key: "doc/hero",
      value: "stale",
      expectedRev: 0,
      keepConflict: true,
    });
    expect(kv.get("conflict/doc/hero/1735600001234")?.value).toBe("stale");

    const chips = getAppComposerChips("thread-canvas-1");
    expect(chips).toHaveLength(1);
    expect(formatAppComposerChipsForSend(chips)).toContain("[App Context: goat-canvas/frame:hero-1 — Hero Frame]");

    // Host long-poll delivers BOTH a kv_changed event AND a live app_tool_call!
    pushHostEvent({
      type: "kv_changed",
      key: "doc/hero",
      rev: 2,
      op: "set",
      source: "agent",
    });
    pushHostEvent({
      type: "app_tool_call",
      callId: "call-live-99",
      appId: "goat-canvas",
      tool: "read_selection",
      args: { includeMeta: true },
    });

    expect(await kvEventPromise).toEqual({
      key: "doc/hero",
      rev: 2,
      op: "set",
      source: "agent",
    });

    // Wait for the iframe's goat.tool.result to be submitted to POST /api/apps/rpc/tool_result.
    const deadline = Date.now() + 3000;
    while (toolResultsPosted.length === 0 && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 20));
    }

    expect(toolResultsPosted).toHaveLength(1);
    expect(toolResultsPosted[0]).toEqual({
      url: "http://127.0.0.1:4242/api/apps/rpc/tool_result",
      auth: "Bearer ui-secret-tok",
      body: {
        callId: "call-live-99",
        ok: true,
        value: { selectedIds: ["frame_1"], includeMeta: true },
      },
    });

    detach();
    expect(relay.hasMountedFrame("goat-canvas")).toBe(false);
  });
});
