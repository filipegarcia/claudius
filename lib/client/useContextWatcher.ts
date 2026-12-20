"use client";

import { useEffect, useState } from "react";

export type ContextSummary = {
  totalTokens: number;
  maxTokens: number;
  percentage: number;
  /**
   * CC 2.1.334 — the token count at which auto-compact fires (the auto-compact
   * window minus its buffer), and whether auto-compact is on. The context
   * warning measures toward this threshold rather than the full window. On
   * 1M models auto now compacts near 400K. `null` when the engine didn't
   * report it (auto-compact off, or an older engine).
   */
  autoCompactThreshold: number | null;
  isAutoCompactEnabled: boolean | null;
  /**
   * Epoch ms the reading landed. Lets consumers judge "how long since the
   * last message" against a real clock without reading `Date.now()` during
   * render (the stale-resume offer does this).
   */
  readAt: number;
};

/**
 * Lightweight poll of the active session's context usage. Polls every 30s while
 * the session is idle (so we don't tax the SDK while it's working). Returns null
 * before the first read.
 *
 * `summary` is namespaced by `sessionId` internally so that a session switch
 * causes the returned value to read as `null` until the new session's first
 * payload lands — without that, consumers briefly render the previous
 * session's percentage under the new session's banner.
 *
 * `refreshSignal` is an optional trigger: change its value to force a fresh
 * poll without waiting out the idle interval. Used after a manual /compact so
 * the context-warning banner reflects the freed-up window promptly instead of
 * re-showing a stale, still-high percentage for up to 30s.
 */
export function useContextWatcher(
  sessionId: string | null,
  pending: boolean,
  refreshSignal?: unknown,
): ContextSummary | null {
  const [stored, setStored] = useState<{ sid: string; summary: ContextSummary } | null>(null);

  useEffect(() => {
    if (!sessionId) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;

    async function poll() {
      try {
        // SDK 0.3.257 — 'summary' skips the per-category token-count API
        // calls; this poll only reads the headline numbers (totals, percentage
        // and the auto-compact threshold), so the cheaper detail level is enough (the /context overlay requests
        // the default 'full' for its category breakdown separately).
        const res = await fetch(`/api/sessions/${sessionId}/context?detail=summary`);
        if (!res.ok) return;
        const d = (await res.json()) as ContextSummary & Record<string, unknown>;
        if (!cancelled && sessionId) {
          setStored({
            sid: sessionId,
            summary: {
              totalTokens: d.totalTokens ?? 0,
              maxTokens: d.maxTokens ?? 0,
              percentage: d.percentage ?? 0,
              autoCompactThreshold:
                typeof d.autoCompactThreshold === "number" ? d.autoCompactThreshold : null,
              isAutoCompactEnabled:
                typeof d.isAutoCompactEnabled === "boolean" ? d.isAutoCompactEnabled : null,
              readAt: Date.now(),
            },
          });
        }
      } catch {
        // ignore
      } finally {
        if (!cancelled) {
          // Slow when idle, faster when context might be growing.
          const delay = pending ? 8_000 : 30_000;
          timer = setTimeout(poll, delay);
        }
      }
    }

    // Wait a short moment after a session change before the first poll. A
    // `refreshSignal` bump (e.g. just after /compact) re-runs this effect and
    // schedules a fresh poll, so the freed-up context shows without waiting out
    // the full idle interval.
    timer = setTimeout(poll, 1_500);
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
    };
  }, [sessionId, pending, refreshSignal]);

  // Treat the stored payload as "for this session only" — switching sessions
  // surfaces null until the next poll lands, instead of flashing the prior
  // session's percentage under a new banner.
  return stored && stored.sid === sessionId ? stored.summary : null;
}
