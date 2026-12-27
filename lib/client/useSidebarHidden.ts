"use client";

/**
 * Toggle Sidebar (`nav.toggleSidebar`, ⌘B by default; View → Toggle Sidebar
 * in the Electron menu): hides and shows the left navigation rail, SideNav's
 * `left-nav` aside, on every page. The workspace rail, the title bar and the
 * page stay where they are; the page takes the rail's width. The nav
 * shortcuts (⌘⌥<letter>), the command palette and ⌘B itself keep working
 * with the rail hidden: SideNav stays mounted, only its aside goes.
 *
 * The flag lives in `localStorage` under `claudius.sidebar.hidden` (`"1"`
 * when hidden; shown removes it) and is read with `useSyncExternalStore`,
 * as `useFocusMode` reads its level: the server snapshot is "shown", the
 * stored value takes over after hydration, and a same-tab event (plus the
 * native `storage` event for other tabs) resnapshots. So the rail doesn't
 * flash in on a reload before hydration, the root layout's bootstrap script
 * copies the flag onto `<html data-sidebar-hidden>`, which `globals.css`
 * uses to keep the aside out of the first paint; every write here keeps the
 * attribute in step.
 */
import { useEffect, useSyncExternalStore } from "react";

import { isImeComposing } from "./key-match";
import { isTypingTarget, matchBinding } from "./shortcuts";
import { useElectronAction } from "./useElectron";
import { useKeydownBinding } from "./useKeydownBinding";

export const SIDEBAR_HIDDEN_KEY = "claudius.sidebar.hidden";
/** The `<html>` attribute the root layout's bootstrap sets (keep the name in sync with `app/layout.tsx`). */
export const SIDEBAR_HIDDEN_ATTR = "data-sidebar-hidden";
const SAME_TAB_EVENT = "claudius.sidebar.changed";

/** Whether a stored value means hidden: only `"1"`; anything else (or none) is shown. */
export function isSidebarHidden(raw: string | null): boolean {
  return raw === "1";
}

function readSnapshot(): boolean {
  if (typeof window === "undefined") return false;
  try {
    return isSidebarHidden(window.localStorage.getItem(SIDEBAR_HIDDEN_KEY));
  } catch {
    return false;
  }
}

function syncAttribute(): void {
  const root = document.documentElement;
  if (readSnapshot()) root.setAttribute(SIDEBAR_HIDDEN_ATTR, "1");
  else root.removeAttribute(SIDEBAR_HIDDEN_ATTR);
}

function subscribe(cb: () => void) {
  if (typeof window === "undefined") return () => {};
  // Another tab toggled it: follow, the attribute too.
  const onStorage = (e: StorageEvent) => {
    if (e.key === SIDEBAR_HIDDEN_KEY || e.key === null) syncAttribute();
    cb();
  };
  window.addEventListener("storage", onStorage);
  window.addEventListener(SAME_TAB_EVENT, cb);
  return () => {
    window.removeEventListener("storage", onStorage);
    window.removeEventListener(SAME_TAB_EVENT, cb);
  };
}

/** Hide (`true`) or show the rail, remembered on this machine. */
export function setSidebarHidden(hidden: boolean): void {
  try {
    if (hidden) window.localStorage.setItem(SIDEBAR_HIDDEN_KEY, "1");
    else window.localStorage.removeItem(SIDEBAR_HIDDEN_KEY);
  } catch {
    // quota / private-mode — swallow (the rail follows what was stored)
  }
  syncAttribute();
  window.dispatchEvent(new Event(SAME_TAB_EVENT));
}

/** ⌘B: flip it. */
export function toggleSidebar(): void {
  setSidebarHidden(!readSnapshot());
}

/** Whether the left navigation rail is hidden. */
export function useSidebarHidden(): boolean {
  return useSyncExternalStore(subscribe, readSnapshot, () => false);
}

/**
 * The chord and the menu item. Mount once, app-wide (`ElectronGlobalActions`
 * in the root layout). In the browser the registry's binding toggles on a
 * window `keydown`, outside text fields (as the command palette's ⌘K does,
 * so a macOS Ctrl+B in the composer still moves the caret); in Electron the
 * menu item owns the chord (`useKeydownBinding` is null there, so it can't
 * fire twice) and arrives as the `nav.toggleSidebar` menu action.
 */
export function useSidebarShortcut(): void {
  const binding = useKeydownBinding("nav.toggleSidebar");
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (isImeComposing(e)) return;
      if (isTypingTarget(e.target)) return;
      if (!matchBinding(binding, e)) return;
      e.preventDefault();
      toggleSidebar();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [binding]);
  useElectronAction("nav.toggleSidebar", toggleSidebar);
}
