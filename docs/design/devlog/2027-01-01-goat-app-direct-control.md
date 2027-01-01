# Agents work in the page of a GOAT App directly

## Scope

Base `bccea66027f`, branch `feat/perm-4b2-app-pages`. When the tools of an app fail, hang or do not exist, the agent of a thread can look at
the app's open page and use the mouse and the keyboard in it. It is the page the person sees in that thread. Off unless
`GOAT2_APP_PAGE_VIEWS=1` is set for the desktop, which passes it to its host.

## Decisions

- In the desktop app the page is a `WebContentsView` (`apps/desktop/src/appPages/AppPageViews.ts`). An agent's click in an iframe or a
  `<webview>` takes the keyboard from the person. Measured in the prototype, 312 of 312 characters of the person arrived with the
  view in each of five runs, against 306 before.
- The view covers what the window draws. It shows only while GOAT's window keeps saying that its place is free, and hides after a
  second without that. The window asks Chromium (`IntersectionObserver` with `trackVisibility`), so a new overlay counts without being listed.
- Steps go through the browser tab automation with a manager of its own. `appPageRelay.ts` and `app_pages.rs` hold the same list of
  allowed operations. Navigation, reload, closing and running code are refused.
- `app_page_control.rs` asks before every step whether the run may still use the app, by the rules of the app's tools. An app with a
  bound secret stays under the stricter rule.
- Apps with the network permission or a sidebar of their own stay in iframes. So do the web and phones, without direct control.
- Tab enters and leaves the app at two elements that GOAT puts beside its frame. Main moves the focus only when the page has the
  real one, which an agent's emulated focus is not. The place of the app in the order of Tab is the one it has as an iframe.
- A tool that fails names `screen.openTab({ app })`, and so does `goat_apps.discover` for an app without tools. Both only when direct
  control is on and open to the caller.

## Findings

- Electron shows `before-input-event` some CDP keys of a page that is no `<webview>`: raw key presses, which Ctrl+A and Ctrl+Z are, and every
  release. The keyboard shield took them for keys of the person and dropped them. Electron calls the listener before `sendCommand`
  returns (100 of 100), so `cdpInput.ts` marks exactly that call. Popups of the browser use the same code.
- Under Playwright `document.hasFocus()` is always true. Focus was measured with `webContents.isFocused()`.

## Verification

In the real GOAT window (Electron on Linux, Xvfb) with a real host and goat-canvas. The person's keys were X11 events from xdotool.

- The person typed 359 characters in the message box while one agent made 4 edits in the visible app beside it and another made 4 in
  its own page of the same document. All 359 arrived, no key of the person reached an app, and all three pages ended with both texts.
- An agent's Tab went to the edge of the app while the person typed. GOAT's window had the focus in all 111 samples, and 269 of 269
  characters arrived.
- The person's click into the app ended the agent's batch with `user_in_control`. The app's switch for agents ended a running batch.
- Tab and Shift+Tab went in, through and out. Ctrl+B worked from inside the app. Two attempts at a download left no file.

`apps/web/e2e/goat-apps-view.real.spec.ts` repeats all of this but the downloads, which the unit tests of the session cover.

NOT RUN: macOS. NOT RUN: Windows. NOT RUN: composition with a Korean or Japanese input method, a screen reader, zoom, full screen,
two displays, sleep. NOT RUN: two agents on one page.

## Independent review

The first round at `119815d7c1a` found no P0 and one P1. All eleven findings are fixed.

- P1. A person whose keyboard was already in the app when an agent took hold lost their keys, and the agent went on. The shield of
  browser tabs expects its window to move the focus away, which nothing did here. Main now reports each key and press of the person
  before the shared code sees it. This also covers a press between the clicks of an agent, which was ignored.
- Electron takes the focus from a view that it hides, and gives it to nobody. Main gives it back to the hidden page, and to GOAT
  once something there waits for the keyboard.
- Pages now end when GOAT's window loads again, crashes or closes. Apps with the network permission stay in iframes, as intended.
- An agent's Tab counted as the person's when the person had the focus in the app. Main asks for the person's own Tab.

## Still to do

Merge #8267 and the pointer fix for #8237 when they are on goat2, and repeat the runs above.
