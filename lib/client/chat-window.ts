"use client";

import { useEffect, useRef, useState } from "react";
import { newTabId } from "@/lib/client/tab-id";
import {
  chatWindowUrl,
  mainChatUrl,
  type ChatContextKind,
} from "@/lib/shared/chat-window-path";

/**
 * Detached chat windows — one chat per window, opened by double-clicking a
 * session tab (or its right-click "Open in new window").
 *
 * Opening uses plain `window.open`, which works in both runtimes: the browser
 * opens a popup, and Electron's `setWindowOpenHandler` (electron/main.ts)
 * recognizes the chat-window path and gives it a proper app window with the
 * same frameless chrome as the main one.
 */

const WINDOW_WIDTH = 820;
const WINDOW_HEIGHT = 900;

/**
 * Open `sessionId` in its own window. Returns false when the popup was
 * blocked (the caller then leaves the tab where it is). Must be called from a
 * user gesture (click / double-click / menu pick) or browsers block it.
 */
export function openChatWindow(
  kind: ChatContextKind,
  contextId: string,
  sessionId: string,
): boolean {
  if (typeof window === "undefined") return false;
  // Center over the opener so the new window lands where the user is looking.
  const left = Math.max(0, Math.round(window.screenX + (window.outerWidth - WINDOW_WIDTH) / 2));
  const top = Math.max(0, Math.round(window.screenY + (window.outerHeight - WINDOW_HEIGHT) / 2));
  const features = `popup=yes,width=${WINDOW_WIDTH},height=${WINDOW_HEIGHT},left=${left},top=${top}`;
  // A per-session window name: re-opening a session that's already detached
  // targets its existing window instead of stacking a duplicate.
  const name = `claudius-chat-${sessionId}`;
  let opened: Window | null = null;
  try {
    opened = window.open(chatWindowUrl(kind, contextId, sessionId), name, features);
  } catch {
    opened = null;
  }
  if (opened) return true;
  // Electron routes the open through the main process (never popup-blocked),
  // so treat it as opened there; in a browser a null return means blocked.
  return typeof navigator !== "undefined" && navigator.userAgent.includes("Electron");
}

// ── Dock back ────────────────────────────────────────────────────────────
//
// "Dock back" moves a detached chat into a main window's tab strip and closes
// the detached window. Main windows are found over a BroadcastChannel with a
// three-step handshake so exactly ONE main window adopts the session even
// when several are open (two would both bind it, and the session's write
// lock only goes to one of them):
//
//   detached → { dock-request }           (broadcast)
//   main(s)  → { dock-offer, mainId }      (every main chat of that context)
//   detached → { dock-commit, mainId }     (first offer wins)
//
// The detached window closes right after committing so its stream (and the
// write lock it holds) is released before the main window resubscribes. When
// no main window answers, the detached window turns itself into one by
// navigating to the main chat URL.

const CHANNEL = "claudius:chat-windows";
const OFFER_TIMEOUT_MS = 700;

type DockMessage =
  | { type: "dock-request"; nonce: string; kind: ChatContextKind; contextId: string; sessionId: string }
  | { type: "dock-offer"; nonce: string; mainId: string }
  | { type: "dock-commit"; nonce: string; mainId: string; sessionId: string };

function openChannel(): BroadcastChannel | null {
  if (typeof window === "undefined" || typeof BroadcastChannel === "undefined") return null;
  try {
    return new BroadcastChannel(CHANNEL);
  } catch {
    return null;
  }
}

/**
 * Hand `sessionId` back to a main window and close this one. Falls back to
 * becoming the main chat in place when no main window is listening.
 */
export function dockChatWindow(kind: ChatContextKind, contextId: string, sessionId: string): void {
  const fallback = () => window.location.assign(mainChatUrl(kind, contextId, sessionId));
  const ch = openChannel();
  if (!ch) {
    fallback();
    return;
  }
  const nonce = newTabId();
  let settled = false;
  const timer = window.setTimeout(() => {
    if (settled) return;
    settled = true;
    ch.close();
    fallback();
  }, OFFER_TIMEOUT_MS);
  ch.onmessage = (e: MessageEvent<DockMessage>) => {
    const msg = e.data;
    if (settled || msg?.type !== "dock-offer" || msg.nonce !== nonce) return;
    settled = true;
    window.clearTimeout(timer);
    ch.postMessage({ type: "dock-commit", nonce, mainId: msg.mainId, sessionId } satisfies DockMessage);
    ch.close();
    window.close();
  };
  ch.postMessage({ type: "dock-request", nonce, kind, contextId, sessionId } satisfies DockMessage);
}

/**
 * Main-window side of the dock handshake: offer to adopt detached chats of
 * this workspace/customization, and run `onDock(sessionId)` when one commits
 * to us. No-op while `enabled` is false (split panes / detached windows never
 * adopt).
 */
export function useDockTarget(
  kind: ChatContextKind,
  contextId: string,
  enabled: boolean,
  onDock: (sessionId: string) => void,
): void {
  const onDockRef = useRef(onDock);
  useEffect(() => {
    onDockRef.current = onDock;
  });
  const [mainId] = useState(newTabId);
  useEffect(() => {
    if (!enabled) return;
    const ch = openChannel();
    if (!ch) return;
    ch.onmessage = (e: MessageEvent<DockMessage>) => {
      const msg = e.data;
      if (msg?.type === "dock-request") {
        if (msg.kind !== kind || msg.contextId !== contextId) return;
        ch.postMessage({ type: "dock-offer", nonce: msg.nonce, mainId } satisfies DockMessage);
      } else if (msg?.type === "dock-commit" && msg.mainId === mainId) {
        onDockRef.current(msg.sessionId);
      }
    };
    return () => ch.close();
  }, [enabled, kind, contextId, mainId]);
}
