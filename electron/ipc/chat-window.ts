/**
 * Detached chat windows ("Open in new window" / double-click a session tab).
 *
 * The renderer opens them with a plain `window.open` of the chat-window route;
 * `setWindowOpenHandler` in `electron/main.ts` recognizes the path here and
 * gives the window the same frameless app chrome as the main window instead
 * of Chromium's default popup frame (which would double up with the
 * renderer's own <TitleBar />).
 *
 * The path test mirrors `isChatWindowPath` in `lib/shared/chat-window-path.ts`
 * — the Electron main process compiles on its own (`rootDir: "."`) and can't
 * import from there. Keep the two in sync.
 */

import type { BrowserWindowConstructorOptions } from "electron";

const WORKSPACE_CHAT_WINDOW = /^\/wks_[a-f0-9]+\/chat\/?$/;
const CUSTOMIZATION_CHAT_WINDOW = /^\/customize\/cust_[a-f0-9]+\/chat\/window\/?$/;

/** True when `url` is the detached-chat-window route (any origin). */
export function isChatWindowUrl(url: string): boolean {
  let pathname: string;
  try {
    pathname = new URL(url).pathname;
  } catch {
    return false;
  }
  return WORKSPACE_CHAT_WINDOW.test(pathname) || CUSTOMIZATION_CHAT_WINDOW.test(pathname);
}

/** Default size of a detached chat window — one chat column plus the rail. */
export const CHAT_WINDOW_SIZE = { width: 820, height: 900 } as const;

/**
 * BrowserWindow options for a detached chat window. `chrome` carries the
 * platform frame settings the main window uses, so both look the same.
 */
export function chatWindowOptions(
  chrome: Pick<
    BrowserWindowConstructorOptions,
    "frame" | "titleBarStyle" | "trafficLightPosition" | "titleBarOverlay" | "backgroundColor"
  >,
  webPreferences: BrowserWindowConstructorOptions["webPreferences"],
): BrowserWindowConstructorOptions {
  return {
    ...chrome,
    width: CHAT_WINDOW_SIZE.width,
    height: CHAT_WINDOW_SIZE.height,
    minWidth: 480,
    minHeight: 420,
    webPreferences,
  };
}
