"use client";

import { useCallback, useEffect, useRef, type RefObject } from "react";

/**
 * Where the focus goes back to when the control that had it goes away.
 *
 * Chromium focuses a pressed `<button>` and drops the focus to `body` when
 * that button unmounts or goes `disabled` (rust/scripts/press-focus.test.mjs
 * measures both), so a press that closes what it sits in leaves the focus
 * nowhere. Two places take it back, both only from nowhere: a focus that went
 * to another control or field stays where it is.
 */

/** `document.activeElement` is `body` or nothing: no control holds the focus. */
export function focusIsNowhere(): boolean {
  const active = document.activeElement;
  return active === null || active === document.body;
}

/**
 * U22l3 — the composer takes the focus back when the last prompt card in
 * front of it closes.
 *
 * `cardOpen` is whether any gating prompt is pending for the composer's chat
 * (ChatSurface's permission — blocking or docked —, live ask, resurrected
 * ask, plan, elicitation). When it falls from true to false, a frame later
 * (the card has unmounted and the browser has moved the focus) the box is
 * focused if the focus is nowhere and the pane is the one the user works in.
 * A queued next card keeps `cardOpen` true, so nothing moves between two
 * cards. `focus()` on a disabled textarea does nothing, as the browser's
 * rule.
 */
export function useRefocusAfterPromptCards(
  cardOpen: boolean,
  target: RefObject<HTMLTextAreaElement | null>,
  paneActiveRef: RefObject<boolean>,
): void {
  const wasOpenRef = useRef(cardOpen);
  useEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = cardOpen;
    if (!wasOpen || cardOpen) return;
    if (!paneActiveRef.current) return;
    const handle = requestAnimationFrame(() => {
      if (!paneActiveRef.current) return;
      if (!focusIsNowhere()) return;
      target.current?.focus();
    });
    return () => cancelAnimationFrame(handle);
  }, [cardOpen, target, paneActiveRef]);
}

/**
 * U22j1a — a dialog gives the focus back to the control that opened it when
 * it closes (the standard dialog pattern).
 *
 * Call the returned function with the opener from its press handler
 * (`e.currentTarget`). Reading `document.activeElement` when the dialog
 * mounts would not do: an opener that goes `disabled` while its request runs
 * (the import's "Choose file…") has already dropped the focus to `body` by
 * then. Once `open` falls back to false and `idle` is true (the opener is
 * enabled again), the opener is focused if it is still in the document and
 * the focus is nowhere; an opener that went away with the dialog's opening
 * (the paste box's "Import pasted JSON") leaves it there.
 */
export function useReturnFocusToOpener(
  open: boolean,
  idle: boolean,
): (opener: HTMLElement | null) => void {
  const openerRef = useRef<HTMLElement | null>(null);
  const shownRef = useRef(false);
  useEffect(() => {
    if (open) {
      shownRef.current = true;
      return;
    }
    if (!shownRef.current || !idle) return;
    shownRef.current = false;
    const opener = openerRef.current;
    openerRef.current = null;
    if (opener?.isConnected && focusIsNowhere()) opener.focus();
  }, [open, idle]);
  return useCallback((opener: HTMLElement | null) => {
    openerRef.current = opener;
  }, []);
}
