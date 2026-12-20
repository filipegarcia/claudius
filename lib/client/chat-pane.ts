"use client";

import { createContext, useContext, useEffect, useRef, type RefObject } from "react";

/**
 * Which chat surface a component is rendering inside of.
 *
 *  - `"main"`   — the window's primary chat (owns the tab strip, the URL's
 *                 `?session=`, the persisted open-tab list, the side rails).
 *  - `"split"`  — the secondary pane of the in-window split view. Same chat
 *                 UI, but bound to its own session and kept off every piece
 *                 of page-global state the main chat owns.
 *  - `"window"` — a detached chat window (`/<wks>/chat?session=…`): one chat,
 *                 no tab strip, no persisted strip writes.
 */
export type ChatPaneVariant = "main" | "split" | "window";

export type ChatPane = {
  variant: ChatPaneVariant;
  /**
   * True when this pane should react to window-level input: keyboard chords
   * registered on `window`, composer auto-focus, a modal prompt's global
   * Enter/Escape handling. With the split view open exactly one pane is
   * active (the last one the user clicked or focused into); otherwise the
   * only pane is always active.
   */
  active: boolean;
  /**
   * The session bound in this pane. Descendants that need "the session I'm
   * rendered for" (e.g. a code block's `!`-execute button) must read this
   * rather than the URL's `?session=`, which only ever names the main pane.
   * Null while the pane is still booting.
   */
  sessionId: string | null;
};

/**
 * Outside any provider (pages other than chat, the dev previews, unit
 * renders) behave exactly as the single-pane chat always did: active, main.
 */
const DEFAULT_PANE: ChatPane = { variant: "main", active: true, sessionId: null };

export const ChatPaneContext = createContext<ChatPane>(DEFAULT_PANE);

export function useChatPane(): ChatPane {
  return useContext(ChatPaneContext);
}

/**
 * The pane's `active` flag mirrored into a ref, for window-level event
 * handlers: they read the live value at event time without re-subscribing
 * the listener every time focus moves between panes.
 */
export function useChatPaneActiveRef(): RefObject<boolean> {
  const { active } = useChatPane();
  const ref = useRef(active);
  useEffect(() => {
    ref.current = active;
  }, [active]);
  return ref;
}
