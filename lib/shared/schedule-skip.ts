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
/**
 * CC 2.1.347 — "Fixed scheduled tasks showing a run as completed when it had
 * ended with a question from Claude". The run stopped on an AskUserQuestion
 * nobody could answer. The run is over, so the note says what happened and
 * promises no way to answer. Stored bare only when the question's text is
 * unknown; see `questionRunNote`.
 */
export const RUN_ENDED_WITH_QUESTION = "ended_with_question";

const NOTE_TEXT: Record<string, string> = {
  [SKIP_PREVIOUS_RUN]: "The previous run was still in progress",
  [SKIP_FOLDER_MISSING]: "The job's folder no longer exists",
  [RUN_ENDED_WITHOUT_RESULT]: "The session ended before the run finished",
  [RUN_INTERRUPTED]: "Claudius stopped while this run was in progress",
  [RUN_AUTO_MODE_UNCHECKED]: "Auto mode couldn't check an action, so it was refused",
  [RUN_ENDED_ON_ERROR]: "The run ended on an error",
  [RUN_ENDED_WITH_QUESTION]: "Claude stopped on a question nobody was there to answer",
};

/** Longest error text from a result kept as a run note. */
const RESULT_NOTE_MAX = 300;

type ResultFields = {
  subtype?: string;
  is_error?: boolean;
  result?: unknown;
  permission_denials?: ReadonlyArray<{
    tool_name: string;
    tool_use_id?: string;
    tool_input?: unknown;
    auto_mode_unchecked?: unknown;
  }>;
};

/** Cut a note down to RESULT_NOTE_MAX characters, ending in "…" when cut. */
function clipNote(text: string): string {
  return text.length > RESULT_NOTE_MAX ? `${text.slice(0, RESULT_NOTE_MAX - 1)}…` : text;
}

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
  return clipNote(text);
}

const ASK_USER_QUESTION = "AskUserQuestion";

type AssistantFields = {
  parent_tool_use_id?: string | null;
  message?: { id?: unknown; content?: unknown };
};

/**
 * The tool calls in a run's latest main-thread assistant message that made
 * any. `messageId` groups the SDK's per-block frames: one assistant message
 * streams as several frames sharing `message.id`, each carrying one block.
 */
export type LastToolCalls = { messageId?: string; ids: ReadonlySet<string> };

export const NO_TOOL_CALLS: LastToolCalls = { ids: new Set() };

/**
 * CC 2.1.347 — fold one SDK message into `prev`. Subagent frames
 * (`parent_tool_use_id` set) and text-only frames leave it as it is, so the
 * question Claude writes out after a denied AskUserQuestion doesn't hide it.
 */
export function trackLastToolCalls(prev: LastToolCalls, msg: AssistantFields): LastToolCalls {
  if (msg.parent_tool_use_id != null) return prev;
  const content = msg.message?.content;
  if (!Array.isArray(content)) return prev;
  const ids: string[] = [];
  for (const b of content) {
    if (!b || typeof b !== "object") continue;
    const block = b as { type?: unknown; id?: unknown };
    if (block.type === "tool_use" && typeof block.id === "string") ids.push(block.id);
  }
  if (ids.length === 0) return prev;
  const rawId = msg.message?.id;
  const messageId = typeof rawId === "string" && rawId ? rawId : undefined;
  // Another frame of the same message (parallel calls): add to its set.
  if (messageId && messageId === prev.messageId) {
    return { messageId, ids: new Set([...prev.ids, ...ids]) };
  }
  return { messageId, ids: new Set(ids) };
}

/**
 * CC 2.1.347 — "Fixed scheduled tasks showing a run as completed when it had
 * ended with a question from Claude". Scheduled runs use
 * `permissionPrompts: "none"`, so the SDK denies AskUserQuestion at once and
 * lists it in `permission_denials`. That list covers the whole run, though:
 * a run that asked mid-way, was denied, picked a default and finished did not
 * end on the question. So it counts only when the denied call is one of the
 * last top-level tool calls (`last`), i.e. nothing ran after it.
 *
 * Returns the run note: the past-tense line plus the question that was asked
 * (from the denial's `tool_input.questions[0].question`, else the final
 * result text), clipped like `resultRunNote`. Undefined when the run did not
 * end on a question. An error subtype (max turns, an execution error) means
 * the turn broke off, so that stays a failure. Plain-text questions are not
 * guessed at.
 */
export function questionRunNote(r: ResultFields, last: LastToolCalls): string | undefined {
  if (r.subtype && r.subtype !== "success") return undefined;
  const denial = r.permission_denials?.find(
    (d) => d.tool_name === ASK_USER_QUESTION && !!d.tool_use_id && last.ids.has(d.tool_use_id),
  );
  if (!denial) return undefined;
  const question = askedQuestion(denial.tool_input) ?? (typeof r.result === "string" ? r.result.trim() : "");
  if (!question) return RUN_ENDED_WITH_QUESTION;
  return `${NOTE_TEXT[RUN_ENDED_WITH_QUESTION]}: ${clipNote(question)}`;
}

/** `questions[0].question` from an AskUserQuestion input, trimmed. */
function askedQuestion(input: unknown): string | undefined {
  if (!input || typeof input !== "object") return undefined;
  const questions = (input as { questions?: unknown }).questions;
  if (!Array.isArray(questions)) return undefined;
  const first: unknown = questions[0];
  if (!first || typeof first !== "object") return undefined;
  const q = (first as { question?: unknown }).question;
  return typeof q === "string" && q.trim() ? q.trim() : undefined;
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
