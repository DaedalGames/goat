// Runs beside the page that GOAT puts around an app, which has no script of its own. The app is in a sandboxed frame there
// and gets none of this. The first hello of that frame is the one of its first document, before any script of the app.
const { ipcRenderer } = require("electron") as typeof import("electron");
const { APP_PAGE_HELLO } = require("./channels.ts") as typeof import("./channels.ts");

let decided = false;
window.addEventListener("message", (event) => {
  const frame = document.querySelector("iframe");
  const data = event.data as { readonly type?: unknown; readonly bridges?: unknown } | null;
  if (decided || !frame || event.source !== frame.contentWindow || event.origin !== "null" || data?.type !== "goat.bridge.hello") return;
  decided = true;
  const bridges = Array.isArray(data.bridges) ? data.bridges.filter((name) => typeof name === "string") : [];
  ipcRenderer.postMessage(APP_PAGE_HELLO, { bridges }, event.ports.slice(0, 1));
});
