"use client";

import { createContext, useContext } from "react";

/**
 * Lets a transcript card prefill this pane's composer (never sends). First
 * used by CC 2.1.345 "resume workflows that failed or that you stopped": the
 * Workflow card's Resume button drops a resumeFromRunId request in the box.
 *
 * Provided once per chat pane (ChatSurface), like `stream-status-context.ts`,
 * so in split view each card reaches its own pane's composer. Defaults to
 * `null` — a card rendered outside a chat (dev previews, TranscriptViewer)
 * has no composer and hides the affordance.
 */
export type InjectComposerDraft = (text: string) => void;

const ComposerDraftContext = createContext<InjectComposerDraft | null>(null);

export const ComposerDraftProvider = ComposerDraftContext.Provider;

export function useInjectComposerDraft(): InjectComposerDraft | null {
  return useContext(ComposerDraftContext);
}
