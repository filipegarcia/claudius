"use client";

import { useCallback, useSyncExternalStore } from "react";

/**
 * CC 2.1.349 parity — the Memory page's `CLAUDE_CONFIG_DIR` notice is
 * one-time, like VS Code's: once dismissed it stays hidden for that config
 * dir. Pointing `CLAUDE_CONFIG_DIR` somewhere new brings it back, since the
 * stored value is the dir the user dismissed it for.
 *
 * `useSyncExternalStore` + localStorage, mirroring `useTipDismissals`, so the
 * state is shared across tabs without a setState-in-effect.
 */
const STORAGE_KEY = "claudius.memory.configDirNoticeDismissed";
const SAME_TAB_EVENT = "claudius.memory.configDirNotice.changed";

function readSnapshot(): string | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

function subscribe(cb: () => void) {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("storage", cb);
  window.addEventListener(SAME_TAB_EVENT, cb);
  return () => {
    window.removeEventListener("storage", cb);
    window.removeEventListener(SAME_TAB_EVENT, cb);
  };
}

/** `[dismissed, dismiss]` for the notice about config dir `dir`. */
export function useConfigDirNotice(dir: string | undefined): [boolean, () => void] {
  const dismissedFor = useSyncExternalStore(subscribe, readSnapshot, () => null);
  const dismiss = useCallback(() => {
    if (!dir) return;
    try {
      window.localStorage.setItem(STORAGE_KEY, dir);
    } catch {
      // ignore — the notice just comes back next load
    }
    window.dispatchEvent(new Event(SAME_TAB_EVENT));
  }, [dir]);
  return [!!dir && dismissedFor === dir, dismiss];
}
