// Puts the pages of apps together: the views that show them, and the tab code of the browser that lets an agent work in them.
import { join } from "node:path";
import { ipcMain, session, WebContentsView } from "electron";
import { createPreviewManager, type PreviewManager } from "../preview/Manager.ts";
import { APP_PAGES_PARTITION, createAppPageViews, type AppPageViewsDeps } from "./AppPageViews.ts";

export function installAppPages(deps: Pick<AppPageViewsDeps, "applicationUrl" | "windowOf" | "trustedInvoke" | "log"> & {
  /** The folder of the built main process. */
  readonly dist: string;
  readonly port: Parameters<typeof createPreviewManager>[0];
  readonly options: Pick<NonNullable<Parameters<typeof createPreviewManager>[1]>, "backgroundThrottling">;
}): PreviewManager {
  let manager: PreviewManager | undefined;
  createAppPageViews({
    ...deps,
    session: session.fromPartition(APP_PAGES_PARTITION),
    ipcMain,
    preload: join(deps.dist, "appPages", "appPagePreload.cjs"),
    makeView: (options) => new WebContentsView(options),
    manage: (appPages) => (manager = createPreviewManager(deps.port, { ...deps.options, appPages })),
  });
  if (manager === undefined) throw new Error("The pages of apps have no manager.");
  return manager;
}
