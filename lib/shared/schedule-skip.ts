/**
 * CC 2.1.302 parity — Claude Code added "a banner on a routine's page that
 * says why its last run didn't start", and fixed routine runs that died being
 * reported as Completed instead of failed. Claudius's scheduled jobs are its
 * routines; these are the reason codes the scheduler records (as `Run.note` /
 * `Job.lastSkipReason`) and the human text the Schedule page shows for them.
 *
 * Browser-safe: no Node imports.
 */

/** A fire was skipped because the job's previous run was still going. */
export const SKIP_PREVIOUS_RUN = "previous_run_in_progress";
/** A fire was skipped because the job's working folder no longer exists. */
export const SKIP_FOLDER_MISSING = "workspace_folder_missing";
/** The agent stream ended without a final result message. */
export const RUN_ENDED_WITHOUT_RESULT = "session_ended_without_result";
/** Claudius stopped (quit, crashed, restarted) while the run was in flight. */
export const RUN_INTERRUPTED = "interrupted";
/**
 * CC 2.1.337 — "SDK runs end with `is_error: true` … when auto mode could not
 * check an action". Scheduled runs use auto mode with no one to ask, so the
 * refused action is why the run failed.
 */
export const RUN_AUTO_MODE_UNCHECKED = "auto_mode_unchecked";
/** The final result said `is_error: true` but carried no text of its own. */
export const RUN_ENDED_ON_ERROR = "result_is_error";

const NOTE_TEXT: Record<string, string> = {
  [SKIP_PREVIOUS_RUN]: "The previous run was still in progress",
  [SKIP_FOLDER_MISSING]: "The job's folder no longer exists",
  [RUN_ENDED_WITHOUT_RESULT]: "The session ended before the run finished",
  [RUN_INTERRUPTED]: "Claudius stopped while this run was in progress",
  [RUN_AUTO_MODE_UNCHECKED]: "Auto mode couldn't check an action, so it was refused",
  [RUN_ENDED_ON_ERROR]: "The run ended on an error",
};

/** Longest error text from a result kept as a run note. */
const RESULT_NOTE_MAX = 300;

type ResultFields = {
  subtype?: string;
  is_error?: boolean;
  result?: unknown;
  permission_denials?: ReadonlyArray<{ tool_name: string; auto_mode_unchecked?: unknown }>;
};

/**
 * Why a run's final `result` message means it failed, or undefined when it
 * succeeded. An error subtype says why the turn stopped early. A `success`
 * subtype with `is_error: true` is either an API error (its `result` is the
 * error text) or, from SDK 0.3.337 / CC 2.1.337, a turn whose
 * `permission_denials` list actions auto mode refused without a safety check.
 */
export function resultRunNote(r: ResultFields): string | undefined {
  if (r.subtype && r.subtype !== "success") return r.subtype;
  if (r.is_error !== true) return undefined;
  if (r.permission_denials?.some((d) => d.auto_mode_unchecked)) return RUN_AUTO_MODE_UNCHECKED;
  const text = typeof r.result === "string" ? r.result.trim() : "";
  if (!text) return RUN_ENDED_ON_ERROR;
  return text.length > RESULT_NOTE_MAX ? `${text.slice(0, RESULT_NOTE_MAX - 1)}…` : text;
}

/** Readable text for a known run note; unknown notes pass through unchanged. */
export function runNoteText(note: string): string {
  return NOTE_TEXT[note] ?? note;
}

type SkipFields = {
  lastRunAt?: number;
  lastStatus?: string;
  lastSkipReason?: string;
  lastSkipAt?: number;
};

/**
 * The skip the job page should explain, or null. A skip only counts while it
 * is newer than the latest run that actually started — once a run starts the
 * scheduler clears the fields, but a stale pair (e.g. written by an older
 * build) must not keep a banner up over a newer successful run. Texts carry no
 * trailing full stop: the UI follows them with "· 2m ago".
 */
export function activeSkip(job: SkipFields): { reason: string; at: number; text: string } | null {
  const reason = job.lastSkipReason;
  const at = job.lastSkipAt;
  if (!reason || typeof at !== "number" || !Number.isFinite(at)) return null;
  if (typeof job.lastRunAt === "number" && job.lastRunAt > at) return null;
  // "Previous run still in progress" stops being true once that run ends —
  // it finishes after the skip but keeps its earlier start as `lastRunAt`.
  if (reason === SKIP_PREVIOUS_RUN && job.lastStatus !== "running") return null;
  return { reason, at, text: runNoteText(reason) };
}
