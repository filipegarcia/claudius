"use client";

import { useEffect, useRef } from "react";

/**
 * CC 2.1.334 parity — "[Claude Code on the web] Fixed the browser's Back
 * button dropping unsaved changes in the scheduled task dialog without
 * asking."
 *
 * While `active`, the browser's Back button asks `message` before leaving.
 * `beforeunload` can't do this: Back inside the App Router is a client-side
 * route change, not an unload, and the beforeunload guard was removed on
 * purpose anyway (see components/chrome/WebDesktopBanner.tsx). Instead:
 *
 *  - On activate, push one same-URL "sentinel" history entry. It carries the
 *    CURRENT `history.state`, so Next's `__NA` + router tree come along — the
 *    patched `pushState` passes it straight through, and when Back pops off it
 *    Next just traverses to the route it is already showing (no remount).
 *  - Back pops the sentinel and fires `popstate`. Dismissing the confirm
 *    re-pushes the sentinel and stays. Confirming runs `onDiscard` and calls
 *    `history.back()` once more to finish the navigation the user asked for.
 *  - On deactivate (saved / cancelled), the listener goes first, then the
 *    sentinel is popped silently if it is still the current entry, so no extra
 *    Back press is needed afterwards.
 */

/** Key on `history.state` that marks our sentinel entry. */
const SENTINEL_KEY = "__claudiusBackGuard";

// Module counter rather than Math.random — the token only has to differ
// between activations in this document.
let nextToken = 0;

function currentToken(): unknown {
  const state = window.history.state as Record<string, unknown> | null;
  return state?.[SENTINEL_KEY];
}

export function useConfirmBackWhenDirty(
  active: boolean,
  onDiscard: () => void,
  message = "Discard unsaved changes?",
): void {
  const onDiscardRef = useRef(onDiscard);
  useEffect(() => {
    onDiscardRef.current = onDiscard;
  }, [onDiscard]);

  // Pops we started ourselves (silent sentinel removal) that a quick
  // re-activation must not mistake for the user pressing Back.
  const silentPopsRef = useRef(0);

  useEffect(() => {
    if (!active) return;
    const token = ++nextToken;
    const guardedHref = window.location.href;
    const pushSentinel = () => {
      window.history.pushState(
        { ...(window.history.state as Record<string, unknown> | null), [SENTINEL_KEY]: token },
        "",
        guardedHref,
      );
    };
    pushSentinel();

    let settled = false;
    const onPopState = () => {
      if (silentPopsRef.current > 0) {
        silentPopsRef.current -= 1;
        return;
      }
      // A multi-entry jump (history menu) to another URL can't be held back
      // without knowing its delta; let the router take it.
      if (window.location.href !== guardedHref) return;
      // Back into our own sentinel (e.g. Forward after a pop) — nothing to do.
      if (currentToken() === token) return;
      if (!window.confirm(message)) {
        pushSentinel();
        return;
      }
      settled = true;
      window.removeEventListener("popstate", onPopState);
      onDiscardRef.current();
      window.history.back();
    };
    window.addEventListener("popstate", onPopState);

    return () => {
      window.removeEventListener("popstate", onPopState);
      if (settled || currentToken() !== token) return;
      silentPopsRef.current += 1;
      // The listener above is already gone; a re-activated hook skips this pop
      // via silentPopsRef. Clear the counter once the pop has landed.
      const onSilentPop = () => {
        window.removeEventListener("popstate", onSilentPop);
        // Defer so a listener registered by a re-activation sees it first.
        setTimeout(() => {
          if (silentPopsRef.current > 0) silentPopsRef.current -= 1;
        }, 0);
      };
      window.addEventListener("popstate", onSilentPop);
      window.history.back();
    };
  }, [active, message]);
}
