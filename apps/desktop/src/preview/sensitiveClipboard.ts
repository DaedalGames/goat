// Copies a password for 30 seconds. Clipboard histories are asked to skip it, and the clipboard is emptied only while it
// still holds that password.
import { createHash } from "node:crypto";
import { electronOsClipboardMime, MACOS_STEALTH_PASTEBOARD_MARKERS } from "../voice/stealthPasteboard.ts";

const CLEAR_AFTER_MS = 30_000;
/** What clipboard histories of each system look for: nspasteboard.org, Windows clipboard history and KDE Klipper. */
const HISTORY_MARKERS: Readonly<Record<string, readonly string[]>> = {
  darwin: MACOS_STEALTH_PASTEBOARD_MARKERS,
  win32: ["ExcludeClipboardContentFromMonitorProcessing"],
  linux: ["x-kde-passwordManagerHint"],
};

export interface SensitiveClipboardPorts {
  readonly platform: string;
  readonly clipboard: Pick<Electron.Clipboard, "write" | "readText" | "clear">;
  readonly createItem: (items: Record<string, string | Blob>) => Electron.ClipboardItem;
  readonly setTimeout: (callback: () => void, delayMs: number) => unknown;
  readonly clearTimeout: (handle: unknown) => void;
}

const digestOf = (value: string | Buffer): string => createHash("sha256").update(value).digest("hex");

export const createSensitiveClipboard = (ports: SensitiveClipboardPorts) => {
  let copied: { readonly digest: string; readonly timer: unknown } | null = null;
  const clear = async (): Promise<void> => {
    const due = copied;
    if (!due) return;
    copied = null;
    ports.clearTimeout(due.timer);
    const current = await ports.clipboard.readText().then(digestOf, () => due.digest);
    if (current === due.digest) ports.clipboard.clear();
  };
  return {
    clear,
    copy: async (password: Buffer): Promise<boolean> => {
      const marker = new Blob(["secret"], { type: "application/octet-stream" });
      const markers = (HISTORY_MARKERS[ports.platform] ?? []).map((name) => [electronOsClipboardMime(name), marker] as const);
      const digest = digestOf(password);
      try {
        await ports.clipboard.write([ports.createItem({ "text/plain": password.toString("utf8"), ...Object.fromEntries(markers) })]);
      } catch {
        return false;
      }
      if (copied) ports.clearTimeout(copied.timer);
      copied = { digest, timer: ports.setTimeout(() => void clear(), CLEAR_AFTER_MS) };
      return true;
    },
  };
};
