"use client";

import { useCallback, useSyncExternalStore } from "react";

/**
 * Split view — two chats side by side in one window.
 *
 * The main chat (left / "primary" pane) keeps everything it always owned: the
 * tab strip, `?session=` in the URL, the persisted open-tab list. The split
 * (right) pane is a second, fully independent chat bound to another session
 * from the same strip. Which session sits in the split pane and how wide the
 * panes are is a per-browser preference, kept in localStorage with the same
 * `useSyncExternalStore` pattern as `useTabPlacement` / `useFocusMode`:
 *
 *  - the split session is remembered per workspace/customization (a split
 *    session belongs to one workspace's strip);
 *  - the pane ratio is global (it's a layout taste, not a per-project one).
 */

export type SplitPaneId = "primary" | "split";

const SESSION_KEY_PREFIX = "claudius.splitView.session.";
const RATIO_KEY = "claudius.splitView.ratio";
const SAME_TAB_EVENT = "claudius.splitView.changed";

/** Neither pane may be squeezed below this share of the split area. */
export const SPLIT_RATIO_MIN = 0.2;
export const SPLIT_RATIO_MAX = 0.8;
export const SPLIT_RATIO_DEFAULT = 0.5;

/** Clamp a primary-pane width fraction into the allowed band; junk → 50/50. */
export function clampSplitRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return SPLIT_RATIO_DEFAULT;
  return Math.min(SPLIT_RATIO_MAX, Math.max(SPLIT_RATIO_MIN, ratio));
}

/**
 * Primary-pane fraction for a divider dragged to `clientX` inside a split area
 * spanning `[left, left + width)`. Degenerate widths keep the default.
 */
export function ratioFromPointer(clientX: number, left: number, width: number): number {
  if (!(width > 0)) return SPLIT_RATIO_DEFAULT;
  return clampSplitRatio((clientX - left) / width);
}

export type TabSelectAction =
  | { kind: "focus"; pane: SplitPaneId }
  | { kind: "switch"; pane: SplitPaneId };

/**
 * What a click on tab `id` does while the split view may be open.
 *
 * VS Code's editor-group rule, adapted to one shared strip: a tab that's
 * already on screen just moves focus to the pane showing it (a session can
 * only be live in one pane — the server grants its write lock to a single
 * subscriber), and any other tab opens in whichever pane has focus.
 */
export function resolveTabSelect(opts: {
  id: string;
  primaryId: string | null;
  splitId: string | null;
  focused: SplitPaneId;
}): TabSelectAction {
  const { id, primaryId, splitId, focused } = opts;
  if (!splitId) return { kind: "switch", pane: "primary" };
  if (id === splitId) return { kind: "focus", pane: "split" };
  if (id === primaryId) return { kind: "focus", pane: "primary" };
  return { kind: "switch", pane: focused };
}

/**
 * The tab a freshly opened split should show when the user didn't pick one
 * (toolbar button / shortcut): the tab right after the primary's, else the
 * one before it, else any other tab. Null means there's nothing else open —
 * the caller starts a new session in the split instead.
 */
export function pickSplitCandidate(tabs: readonly string[], primaryId: string | null): string | null {
  const others = tabs.filter((t) => t !== primaryId);
  if (others.length === 0) return null;
  const idx = primaryId ? tabs.indexOf(primaryId) : -1;
  if (idx === -1) return others[0] ?? null;
  return tabs[idx + 1] ?? tabs[idx - 1] ?? others[0] ?? null;
}

// ── Persistence ──────────────────────────────────────────────────────────

function sessionKey(contextId: string): string {
  return SESSION_KEY_PREFIX + contextId;
}

function readSplitSession(contextId: string): string | null {
  if (typeof window === "undefined" || !contextId) return null;
  try {
    const v = window.localStorage.getItem(sessionKey(contextId));
    return v && v.trim() ? v : null;
  } catch {
    return null;
  }
}

function readRatio(): number {
  if (typeof window === "undefined") return SPLIT_RATIO_DEFAULT;
  try {
    const raw = window.localStorage.getItem(RATIO_KEY);
    return raw == null ? SPLIT_RATIO_DEFAULT : clampSplitRatio(parseFloat(raw));
  } catch {
    return SPLIT_RATIO_DEFAULT;
  }
}

// Same-tab only — deliberately NOT the cross-tab `storage` event. Live-syncing
// the split session into another browser tab on the same workspace would make
// that tab open the same session in its own split pane, and a session's write
// lock can only be held by one subscriber: one of the two would go read-only.
// Each tab reads the remembered split once on load and owns it from there.
function subscribe(cb: () => void) {
  if (typeof window === "undefined") return () => {};
  window.addEventListener(SAME_TAB_EVENT, cb);
  return () => window.removeEventListener(SAME_TAB_EVENT, cb);
}

function write(key: string, value: string | null) {
  try {
    if (value == null) window.localStorage.removeItem(key);
    else window.localStorage.setItem(key, value);
  } catch {
    // quota / private mode — the split still works, it just won't survive a reload.
  }
  window.dispatchEvent(new Event(SAME_TAB_EVENT));
}

/**
 * The split view's persisted state for one workspace/customization strip.
 * `splitId` is the session shown in the right pane (null = split closed).
 */
export function useSplitView(contextId: string) {
  const splitId = useSyncExternalStore(
    subscribe,
    () => readSplitSession(contextId),
    () => null,
  );
  const ratio = useSyncExternalStore(subscribe, readRatio, () => SPLIT_RATIO_DEFAULT);

  const setSplitId = useCallback(
    (id: string | null) => {
      if (!contextId) return;
      write(sessionKey(contextId), id);
    },
    [contextId],
  );
  const setRatio = useCallback((next: number) => {
    write(RATIO_KEY, String(clampSplitRatio(next)));
  }, []);

  return { splitId, setSplitId, ratio, setRatio };
}
