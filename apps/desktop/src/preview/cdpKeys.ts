// The keys that automation sends over CDP, told apart from those of the keyboard. A <webview> never reports them, but the page
// of a popup or of an app shows its before-input-event some of them too: raw key presses and every release. Electron calls the
// listener before sendCommand returns, so no key of the keyboard can come in between.
type Contents = Pick<Electron.WebContents, "id" | "debugger" | "getType">;

let sendingTo: number | undefined;

/** Whether the key that before-input-event tells of now is one of CDP. */
export const isKeyOverCdp = (contents: Pick<Electron.WebContents, "id">): boolean => sendingTo === contents.id;

export function debuggerThatMarksKeys(contents: Contents): Electron.Debugger {
  const real = contents.debugger;
  if (contents.getType?.() === "webview") return real;
  const sendCommand: Electron.Debugger["sendCommand"] = (method, ...rest) => {
    if (method !== "Input.dispatchKeyEvent") return real.sendCommand(method, ...rest);
    const outer = sendingTo;
    sendingTo = contents.id;
    try {
      return real.sendCommand(method, ...rest);
    } finally {
      sendingTo = outer;
    }
  };
  return new Proxy(real, {
    get(target, name) {
      if (name === "sendCommand") return sendCommand;
      const value: unknown = Reflect.get(target, name, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
}
