// Required by the main process and by the two preloads.
export const APP_PAGE_OPEN = "goat2:app-page-open";
export const APP_PAGE_CLOSE = "goat2:app-page-close";
export const APP_PAGE_PLACE = "goat2:app-page-place";
/** From the page around an app to main: the one port that the app made for GOAT. */
export const APP_PAGE_HELLO = "goat2:app-page-hello";
/** From main to GOAT's window. */
export const APP_PAGE_PORT = "goat2:app-page-port";
export const APP_PAGE_EVENT = "goat2:app-page-event";
