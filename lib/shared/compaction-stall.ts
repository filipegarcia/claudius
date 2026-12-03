/**
 * CC 2.1.228 — "Compaction progress: retry countdown + stall hint during
 * compaction." The SDK exposes no compaction-progress fraction, so the banner
 * shows honest elapsed time (not a fabricated percentage). Once compaction has
 * run past this threshold with no `compact_boundary` yet, we add a one-line
 * reassurance so a long summarization doesn't read as a hang — the browser
 * analog of the CLI's stall hint. (The retry-countdown half rides the generic
 * `api_retry` → SpinnerTip path already.)
 */
export const COMPACTION_STALL_HINT_SEC = 20;

export function compactionStallHint(elapsedSec: number): string | null {
  if (elapsedSec < COMPACTION_STALL_HINT_SEC) return null;
  return "Still compacting — larger conversations take longer to summarize.";
}

/**
 * CC 2.1.336 — "Added a line that says when automatic compaction gives up".
 *
 * The CLI prints "Could not compact · try /compact" only in an interactive
 * terminal; an SDK host gets the outcome on the `status` system message
 * instead (`compact_result: "failed"`, `compact_error`). Claudius ignored both,
 * so an automatic compaction that failed left no trace in the chat. This is the
 * label of the warning line shown for it. `compact_error` is engine text: it is
 * collapsed to one line and capped so a long stack can't flood the pill.
 */
export const AUTO_COMPACT_FAILED_HINT = "try /compact";
const AUTO_COMPACT_ERROR_MAX = 160;

export function describeAutoCompactFailure(compactError: unknown): string {
  const raw = typeof compactError === "string" ? compactError.replace(/\s+/g, " ").trim() : "";
  const detail =
    raw.length > AUTO_COMPACT_ERROR_MAX ? `${raw.slice(0, AUTO_COMPACT_ERROR_MAX - 1).trimEnd()}…` : raw;
  return detail
    ? `Automatic compaction failed: ${detail} · ${AUTO_COMPACT_FAILED_HINT}`
    : `Automatic compaction failed · ${AUTO_COMPACT_FAILED_HINT}`;
}

/**
 * True when a `status` system message reports a failed compaction that the
 * chat should announce: the engine said `compact_result: "failed"` and no
 * user-run `/compact` is being tracked (that one reports through its result).
 */
export function isAutoCompactFailure(
  status: { compact_result?: unknown } | null | undefined,
  manualCompactPending: boolean,
): boolean {
  return !manualCompactPending && status?.compact_result === "failed";
}
