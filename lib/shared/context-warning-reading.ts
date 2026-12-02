/**
 * CC 2.1.334 parity — "Changed auto-compact's per-model auto setting to near
 * 400K on most current 1M models, `-p` and SDK runs too".
 *
 * The context-warning banner's soft nudge ("compact before auto-compaction
 * kicks in") used to measure usage against the model's full context window
 * (the engine's `percentage`). Auto-compaction doesn't fire at the window,
 * though: it fires at `autoCompactThreshold` (the auto-compact window minus
 * its buffer). With auto now near 400K on a 1M model, auto-compact fires at
 * ~40% of the window, so a 90% nudge never showed before it. The gap was
 * smaller on 200K models but still there, because the buffer puts the
 * threshold below 90% of the window.
 *
 * The CLI measures its warning against the auto-compact threshold when
 * auto-compact is on ("Context left until auto-compact: N%") and against the
 * window when it's off. This helper does the same, from the
 * `isAutoCompactEnabled` / `autoCompactThreshold` (tokens) fields that
 * `getContextUsage()` returns. "Exceeded" stays on the window percentage: it
 * means "over the model's context limit". Being past the compaction point
 * just before auto-compact runs is something else.
 */

export type ContextWarningBasis = "auto-compact" | "window";

export type ContextWarningReading = {
  /** How far toward `basis`, as a 0–100+ percentage. The soft nudge gates on it. */
  nudgePct: number;
  /** The engine's percentage of the full context window. The "exceeded" state reads it. */
  windowPct: number;
  /** What `nudgePct` measures against. */
  basis: ContextWarningBasis;
  /**
   * The engine's `isAutoCompactEnabled`. `null` when the reading didn't carry
   * it (an older engine), so callers keep their auto-compact-agnostic copy.
   */
  autoCompactEnabled: boolean | null;
};

export type ContextUsageFields = {
  totalTokens?: number | null;
  percentage?: number | null;
  autoCompactThreshold?: number | null;
  isAutoCompactEnabled?: boolean | null;
};

const finite = (n: unknown): n is number => typeof n === "number" && Number.isFinite(n);

/**
 * The banner's reading of one context poll, or `null` when the poll has no
 * usable window percentage. Measures against the auto-compact threshold when
 * auto-compact is on and the engine reported a positive threshold. Otherwise
 * it measures against the window.
 */
export function contextWarningReading(
  u: ContextUsageFields | null | undefined,
): ContextWarningReading | null {
  if (!u || !finite(u.percentage)) return null;
  const windowPct = u.percentage;
  const autoCompactEnabled = typeof u.isAutoCompactEnabled === "boolean" ? u.isAutoCompactEnabled : null;
  if (
    autoCompactEnabled === true &&
    finite(u.autoCompactThreshold) &&
    u.autoCompactThreshold > 0 &&
    finite(u.totalTokens)
  ) {
    return {
      nudgePct: (u.totalTokens / u.autoCompactThreshold) * 100,
      windowPct,
      basis: "auto-compact",
      autoCompactEnabled,
    };
  }
  return { nudgePct: windowPct, windowPct, basis: "window", autoCompactEnabled };
}

/**
 * The share left before auto-compact, as the whole percent the CLI shows in
 * "Context left until auto-compact: N%". Clamped to 0–100.
 */
export function percentLeftUntilAutoCompact(nudgePct: number): number {
  if (!Number.isFinite(nudgePct)) return 0;
  return Math.max(0, Math.min(100, Math.round(100 - nudgePct)));
}
