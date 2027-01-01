// What the code of the browser's tabs has to know about the page of an app, which runs in a view and not in a <webview>.
import type { AddressMask } from "./appPageAddress.ts";

export interface AppPageGuests {
  /** GOAT's window that shows this page. Null: not the page of an app. */
  readonly ownerOf: (contents: Electron.WebContents) => Electron.WebContents | null;
  /** Replaces the real addresses of the page in whatever reads it. */
  readonly maskOf: (contents: Electron.WebContents) => AddressMask | null;
  /** What an agent sees as the address and the title, never where the host serves the page. */
  readonly shownAs: (tabId: string) => { readonly url: string; readonly title: string } | null;
}

/** The id that an agent names the page of an app by, in its own thread. */
export const APP_TAB_PREFIX = "app:";
export const isAppTab = (tabId: string): boolean => tabId.startsWith(APP_TAB_PREFIX);

/** Off until the agents' tools, the switches and the turns are proven on every system. Without it apps stay in iframes. */
export const appPageViewsEnabled = (env: NodeJS.ProcessEnv): boolean => env["GOAT2_APP_PAGE_VIEWS"] === "1";
