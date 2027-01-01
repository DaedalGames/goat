// What the tab code needs of Electron.
import { nativeImage, webContents } from "electron";
import type { PreviewPort } from "./previewPort.ts";

export const electronPreviewPort = (own: Required<Pick<PreviewPort, "log" | "windowInBackground">>): PreviewPort => ({
  ...own,
  fromId: (id) => webContents.fromId(id),
  platform: process.platform,
  now: () => Date.now(),
  setTimeout: (callback, delayMs) => setTimeout(callback, delayMs),
  clearTimeout: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
  imageFromBuffer: (buffer) => nativeImage.createFromBuffer(Buffer.from(buffer)),
});
