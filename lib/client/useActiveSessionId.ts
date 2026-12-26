"use client";

import { useEffect, useState } from "react";
import { usePathname, useSearchParams } from "next/navigation";

/**
 * Single source of truth for "which session is the URL currently bound to".
 *
 * Why this is its own hook: `useSession.bindToSession` (lib/client/use-session.ts)
 * updates the URL via `window.history.replaceState`, which Next.js's
 * `useSearchParams` doesn't observe. Consumers that read `useSearchParams`
 * directly stall on the previous session after an in-app tab switch — that
 * silently broke the OS-popup suppression gate in `useNotifications` and the
 * auto-read gate in `NotificationsProvider`.
 *
 * This hook combines three signals:
 *   1. `useSearchParams().get("session")` — fires on Next-driven nav (initial
 *      load, router.push from notification jumps).
 *   2. `popstate` event — fires on back/forward (also misses replaceState
 *      writes, but free to listen for).
 *   3. `claudius:session-bound` custom event — dispatched by `bindToSession`
 *      immediately after the `replaceState` call. This is the path that
 *      handles in-app tab switches.
 *
 * The returned value tracks the latest of the three. Any consumer that
 * needs to know the foregrounded session should use this hook instead of
 * raw `useSearchParams`.
 *
 * The override (2 and 3) holds for the page it was recorded on only: after a
 * `<Link>` or `router.push` to another page (Settings, Git, …) the hook
 * reads that page's own `?session=` (none), so `NotificationsProvider`, in
 * the root layout, stops treating the last chat as on screen
 * (rust/TODO.md U21p6i17).
 */
export function useActiveSessionId(): string | null {
  const params = useSearchParams();
  const pathname = usePathname();
  const fromParams = params?.get("session") ?? null;
  const [override, setOverride] = useState<SessionOverride | null>(null);

  useEffect(() => {
    function readUrl(): string | null {
      if (typeof window === "undefined") return null;
      try {
        return new URLSearchParams(window.location.search).get("session");
      } catch {
        return null;
      }
    }
    function onBound(e: Event) {
      const detail = (e as CustomEvent<{ sessionId?: string | null }>).detail;
      // Trust the explicit detail; fall back to reading the URL in case the
      // event was dispatched without a payload.
      setOverride({ id: detail?.sessionId ?? readUrl(), path: window.location.pathname });
    }
    function onPop() {
      setOverride({ id: readUrl(), path: window.location.pathname });
    }
    window.addEventListener("claudius:session-bound", onBound);
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("claudius:session-bound", onBound);
      window.removeEventListener("popstate", onPop);
    };
  }, []);

  return pickActiveSessionId(override, pathname, fromParams);
}

/** A `claudius:session-bound` / `popstate` reading and the page it was made on. */
export type SessionOverride = { id: string | null; path: string };

/**
 * The hook's answer: the override while the page it was recorded on is
 * still the one shown (it catches the `replaceState` writes Next misses),
 * else the page's own `?session=`.
 */
export function pickActiveSessionId(
  override: SessionOverride | null,
  pathname: string | null,
  fromParams: string | null,
): string | null {
  if (override && override.path === pathname) return override.id;
  return fromParams;
}
