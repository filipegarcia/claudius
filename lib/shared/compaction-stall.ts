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
 * so a compaction that failed left no trace in the chat. These build the line
 * Claudius shows for it, worded like the CLI's:
 *
 *  - `compact_error` is the engine's reason code for most failures
 *    (`exhausted`, `too_few_groups`, `media_unstrippable`) and the error text
 *    for an `error` failure. Codes get the CLI's wording; text is collapsed to
 *    one line and capped, and shown without the /compact advice (as the CLI
 *    does for an error).
 *  - `aborted` is a compaction the user stopped. The CLI says nothing for it,
 *    and neither does Claudius.
 *
 * The CLI's line is neutral ("Could not compact") rather than "automatic":
 * the engine reports a user-run `/compact` the same way, and Claudius can't
 * always tell the two apart (a `/compact` queued mid-turn isn't tracked).
 */
export const AUTO_COMPACT_FAILED_HINT = "try /compact";
const AUTO_COMPACT_ERROR_MAX = 160;
const COULD_NOT_COMPACT = "Could not compact";

/** Engine reason codes (`compact_error`) and the advice the CLI pairs with them. */
const COMPACT_REASON_LINES: Record<string, string> = {
  exhausted: `${COULD_NOT_COMPACT} · ${AUTO_COMPACT_FAILED_HINT}`,
  too_few_groups: `${COULD_NOT_COMPACT} · ${AUTO_COMPACT_FAILED_HINT}`,
  media_unstrippable: `${COULD_NOT_COMPACT}: attached media too large · /clear to start fresh`,
};

export function describeAutoCompactFailure(compactError: unknown): string {
  const raw = typeof compactError === "string" ? compactError.replace(/\s+/g, " ").trim() : "";
  if (!raw) return `${COULD_NOT_COMPACT} · ${AUTO_COMPACT_FAILED_HINT}`;
  const coded = Object.hasOwn(COMPACT_REASON_LINES, raw) ? COMPACT_REASON_LINES[raw] : undefined;
  if (coded) return coded;
  const detail =
    raw.length > AUTO_COMPACT_ERROR_MAX ? `${raw.slice(0, AUTO_COMPACT_ERROR_MAX - 1).trimEnd()}…` : raw;
  return `${COULD_NOT_COMPACT}: ${detail}`;
}

/**
 * True when a `status` system message reports a failed compaction that the
 * chat should announce: the engine said `compact_result: "failed"`, it wasn't
 * a compaction the user stopped (`compact_error: "aborted"`), and no user-run
 * `/compact` is being tracked (that one reports through its result).
 */
export function isAutoCompactFailure(
  status: { compact_result?: unknown; compact_error?: unknown } | null | undefined,
  manualCompactPending: boolean,
): boolean {
  return !manualCompactPending && status?.compact_result === "failed" && status.compact_error !== "aborted";
}
