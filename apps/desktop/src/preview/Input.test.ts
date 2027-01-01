// discipline-allow: test-bloat-ratio Who gets a key, the person, an agent, the page or the menu of GOAT, is a boundary, and each case is one way across it.
// Unit tests for preview guest keyboard/IME input handling and menu-shortcut routing.
import assert from "node:assert/strict";
import { describe, it, mock } from "node:test";
import { dispatchGuestDirectInput, type DirectKeyWebContents } from "./GuestDirectKeyInput.ts";
import {
  AGENT_INPUT_ECHO_TTL_MS,
  AGENT_INPUT_RELEASE_GRACE_MS,
  agentInputOptionsForCdp,
  createGuestInput,
  HUMAN_TYPING_IDLE_MS,
  isImeComposingInput,
} from "./Input.ts";
import {
  HUMAN_INPUT_CHANNEL,
} from "./GuestProtocol.ts";
import type { AgentKeyboardShield } from "./AgentKeyboardShield.ts";
import { appPageContents } from "../appPages/appPageContents.ts";
import { debuggerThatMarksInput } from "./cdpInput.ts";
import { createTabStore } from "./TabLife.ts";
import {
  makeListenedWebContents,
  makeTestPort,
} from "../test-fixtures/previewTestkit.ts";

const makeKeyInput = (over: Partial<Electron.Input> & { readonly keyCode?: number } = {}): Electron.Input =>
  ({
    type: "keyDown",
    key: "a",
    code: "KeyA",
    isAutoRepeat: false,
    isComposing: false,
    shift: false,
    control: false,
    alt: false,
    meta: false,
    location: 0,
    modifiers: [],
    ...over,
  }) as Electron.Input;

describe("isImeComposingInput", () => {
  it("detects composing flags, Process, Dead, and keyCode 229", () => {
    assert.equal(isImeComposingInput(makeKeyInput({ isComposing: true })), true);
    assert.equal(isImeComposingInput(makeKeyInput({ key: "Process" })), true);
    assert.equal(isImeComposingInput(makeKeyInput({ key: "Dead" })), true);
    assert.equal(isImeComposingInput(makeKeyInput({ keyCode: 229 })), true);
    assert.equal(isImeComposingInput(makeKeyInput({ key: "a", code: "KeyA" })), false);
    assert.equal(isImeComposingInput(makeKeyInput({ key: "v", code: "KeyV", meta: true })), false);
  });
});

describe("agent key typing echoes through direct widget input", () => {
  const TAB = "tab_agent_typing";
  // The main process can handle the guest's keydown IPC well after the injection settled
  // (for example while it is busy capturing the page right after the agent typed).
  const LATE_ECHO_MS = 400;

  const setup = () => {
    const kit = makeTestPort("darwin");
    const store = createTabStore(kit.port);
    store.set(TAB, {
      tabId: TAB,
      webContentsId: 42,
      navStatus: { kind: "Success", url: "https://example.com/", title: "Example" },
      canGoBack: false,
      canGoForward: false,
      zoomFactor: 1,
      pictureInPicture: false,
      colorScheme: "system",
      audioMuted: false,
      audible: false,
      controller: "none",
      capturing: false,
      updatedAt: store.nowIso(),
    });
    const input = createGuestInput({ port: kit.port, store });
    const guest = makeListenedWebContents(42);
    kit.setFromId(() => guest.webContents);
    const detach = input.attach(TAB, guest.webContents as unknown as Electron.WebContents);
    const humanInput = guest.ipcListeners.get(HUMAN_INPUT_CHANNEL);
    assert.ok(humanInput);
    const controllers: string[] = [];
    store.subscribe((_tabId, state) => controllers.push(state.controller));

    const sentEvents: Electron.InputEvent[] = [];
    const directGuest: DirectKeyWebContents = {
      getType: () => "webview",
      isDestroyed: () => false,
      isFocused: () => false,
      focusedFrame: null,
      sendInputEvent: (event: Electron.InputEvent) => {
        sentEvents.push(event);
      },
      insertText: async () => undefined,
      selectAll: mock.fn(),
      undo: mock.fn(),
      redo: mock.fn(),
      delete: mock.fn(),
    };
    const sendCdp = async () => ({ result: { value: true } });
    const agentCdp = async (method: string, params: Record<string, unknown>): Promise<void> => {
      const options = agentInputOptionsForCdp(method, params);
      assert.ok(options);
      const delivered = await input.withAgentInputInjection(
        TAB,
        () => dispatchGuestDirectInput(directGuest, sendCdp, method, params),
        options,
      );
      assert.equal(delivered, true);
    };
    const agentTypes = async (keys: ReadonlyArray<{ key: string; code: string; text: string }>): Promise<void> => {
      for (const { key, code, text } of keys) {
        await agentCdp("Input.dispatchKeyEvent", { type: "keyDown", key, code, text });
        await agentCdp("Input.dispatchKeyEvent", { type: "keyUp", key, code });
      }
    };
    const guestKeydown = (key: string, code: string): void => {
      humanInput({} as never, { kind: "key", key, code } as never);
    };
    return { kit, store, input, detach, controllers, sentEvents, agentTypes, guestKeydown };
  };

  const TYPED = [
    { key: "h", code: "KeyH", text: "h" },
    { key: "i", code: "KeyI", text: "i" },
    { key: "Enter", code: "Enter", text: "\r" },
  ];

  it("absorbs the agent's own keydown echoes that arrive after the release grace window", async () => {
    const { kit, input, detach, controllers, sentEvents, agentTypes, guestKeydown } = setup();

    // A burst longer than the old 16-entry echo queue, all of whose echoes are still pending.
    const burst = [
      ...Array.from("the quick brown fox", (ch) =>
        ch === " " ? { key: " ", code: "Space", text: " " } : { key: ch, code: `Key${ch.toUpperCase()}`, text: ch },
      ),
      ...TYPED,
    ];
    await agentTypes(burst);
    assert.equal(sentEvents.filter((event) => event.type === "rawKeyDown").length, burst.length);
    assert.equal(input.isAgentInjectingInput(TAB), false);

    assert.ok(LATE_ECHO_MS > AGENT_INPUT_RELEASE_GRACE_MS && LATE_ECHO_MS < AGENT_INPUT_ECHO_TTL_MS);
    kit.clock.advance(LATE_ECHO_MS);
    for (const { key, code } of burst) guestKeydown(key, code);

    assert.deepEqual(controllers, [], "agent keydown echoes must not hand the tab to the person");
    assert.equal(input.isIncidentalHumanInput(TAB), false);
    detach();
  });

  it("still hands the tab to the person for real keystrokes during and after agent typing", async () => {
    const { kit, store, input, detach, controllers, agentTypes, guestKeydown } = setup();

    await agentTypes(TYPED);
    kit.clock.advance(LATE_ECHO_MS);
    // A key the agent never injected counts as human even while agent echoes are still pending.
    guestKeydown("x", "KeyX");
    assert.deepEqual(controllers, ["human"]);
    assert.equal(input.isIncidentalHumanInput(TAB), true);
    kit.clock.advance(HUMAN_TYPING_IDLE_MS);
    assert.deepEqual(controllers, ["human", "none"]);

    // Each pending echo is consumed once: the agent's "h" echo is absorbed, the person's next "h" is not.
    controllers.length = 0;
    await agentTypes([TYPED[0]!]);
    kit.clock.advance(LATE_ECHO_MS);
    guestKeydown("h", "KeyH");
    assert.deepEqual(controllers, []);
    guestKeydown("h", "KeyH");
    assert.deepEqual(controllers, ["human"]);
    kit.clock.advance(HUMAN_TYPING_IDLE_MS);
    assert.equal(store.get().get(TAB)?.controller, "none");

    // An echo that never arrived stops swallowing the matching key once the echo TTL has passed.
    controllers.length = 0;
    await agentTypes([TYPED[1]!]);
    kit.clock.advance(AGENT_INPUT_ECHO_TTL_MS);
    guestKeydown("i", "KeyI");
    assert.deepEqual(controllers, ["human"]);
    detach();
  });
});

describe("keys sent over CDP to a page that is no webview", () => {
  it("reach the page while the keyboard shield holds back the keys of the person", () => {
    const kit = makeTestPort("linux");
    const holdsBack = { shields: () => true, agentActed: () => {}, pressLanded: () => {}, isHeldByAgent: () => true, forget: () => {}, sync: () => {} };
    const input = createGuestInput({ port: kit.port, store: createTabStore(kit.port), keyboardShield: holdsBack as unknown as AgentKeyboardShield });
    const page = makeListenedWebContents(43), contents = page.webContents as unknown as Electron.WebContents;
    input.attach("tab_popup", contents);
    const reaches = (type: string): boolean => {
      let stopped = false;
      page.listeners.get("before-input-event")!({ preventDefault: () => (stopped = true) } as never, makeKeyInput({ type: type as "keyDown", control: true }) as never);
      return !stopped;
    };
    // Electron calls the listener before sendCommand returns.
    const sendCommand = (_method: string, { type }: { readonly type: string }) => {
      if (type === "broken") throw new Error("gone");
      return Promise.resolve(reaches(type));
    };
    const debuggee = debuggerThatMarksInput({ id: 43, getType: () => "window", debugger: { sendCommand } as unknown as Electron.Debugger });
    const key = (type: string): Promise<unknown> => debuggee.sendCommand("Input.dispatchKeyEvent", { type });

    assert.equal(reaches("keyDown"), false, "a key of the person is held back");
    const [down, up] = [key("keyDown"), key("keyUp")];
    assert.equal(reaches("keyDown"), false, "also before the answer to the agent's key came");
    assert.throws(() => key("broken"));
    assert.equal(reaches("keyDown"), false);
    return Promise.all([down, up]).then((sent) => assert.deepEqual(sent, [true, true]));
  });
});

describe("the keys of a person in the page of an app", () => {
  const MOD = { metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, modKey: true };
  const setup = () => {
    const kit = makeTestPort("linux"), page = makeListenedWebContents(44), sent = mock.fn(), ignore = mock.fn();
    const owner = { isDestroyed: () => false, focus: mock.fn(), send: sent } as unknown as Electron.WebContents;
    const real = Object.assign(page.webContents, { isFocused: () => true, focusedFrame: {}, setIgnoreMenuShortcuts: ignore, debugger: { sendCommand: async () => ({}) }, getType: () => "window" }) as unknown as Electron.WebContents;
    const contents = appPageContents(real, { owner, url: "goat-app://notes/", title: "Notes", mask: { hide: (value: unknown) => value, show: (value: unknown) => value } as never });
    const input = createGuestInput({ port: kit.port, store: createTabStore(kit.port) });
    input.setForwardedShortcuts([{ command: "preview.focusUrl", shortcut: { ...MOD, key: "l" } }, { command: "preview.zoomIn", shortcut: { ...MOD, key: "=" } }, { command: "sidebar.toggle", shortcut: { ...MOD, key: "b" } }]);
    /** Whether the page gets the key, whether the menu does, and what GOAT's window hears. */
    const press = (key: string, control = true) => {
      let toPage = true;
      const before = sent.mock.callCount();
      input.passShortcut({ preventDefault: () => { toPage = false; } } as Electron.Event, makeKeyInput({ key, code: "", control }), contents);
      return { toPage, toMenu: ignore.mock.calls.at(-1)?.arguments[0] === false, heard: sent.mock.calls.slice(before).map((call) => call.arguments[1]) };
    };
    return { input, contents, press, sent, ignore };
  };

  it("go to GOAT's menu, except what GOAT forwards and a reload, and a shortcut for browser tabs is the app's", () => {
    const { press } = setup();
    assert.deepEqual(press("b"), { toPage: false, toMenu: false, heard: ["sidebar.toggle"] });
    assert.deepEqual(press("="), { toPage: false, toMenu: false, heard: ["in"] }, "zoom, which the menu of Linux does not hear from such a page");
    assert.deepEqual(press("q"), { toPage: true, toMenu: true, heard: [] });
    assert.deepEqual(press("l"), { toPage: true, toMenu: true, heard: [] }, "the address bar of a browser tab");
    assert.deepEqual(press("r"), { toPage: true, toMenu: false, heard: [] }, "a reload would cost the person what is open");
  });

  it("pass once, also while the code for agents has the page, whose keys never reach the menu", () => {
    const { input, contents, press, sent, ignore } = setup();
    press("a", false);
    const detach = input.attach("tab_app", contents);
    press("b");
    assert.equal(sent.mock.callCount(), 0, "the listener of that code passes it");
    detach();
    press("b");
    assert.equal(sent.mock.callCount(), 1);
    press("a", false);
    assert.equal(ignore.mock.calls.at(-1)?.arguments[0], false);
  });
});
