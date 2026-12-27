import { createHash, randomUUID } from "node:crypto";
import { stampUserRejectedToolResults } from "@/lib/shared/user-rejected-stamp";
import { isEngineResumeGapNotice } from "@/lib/shared/resume-gap-notice";
import { savedModelAfterPick } from "@/lib/shared/default-model-pick";
import { withGoalMcpServer, withoutGoalMcpServer } from "./mcp-in-process";
import { bridgedMcpServers } from "./mcp";
import { watch as watchFs, readFileSync, type FSWatcher, promises as fsp } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join as pathJoin, resolve as pathResolve, sep as pathSep } from "node:path";
import {
  createSdkMcpServer,
  getSessionInfo,
  getSessionMessages,
  query,
  renameSession,
  resolveSettings,
  tool,
  type CanUseTool,
  type CwdChangedHookInput,
  type EffortLevel,
  type McpSdkServerConfigWithInstance,
  type McpServerConfig,
  type ModelInfo,
  type ElicitationRequest,
  type ElicitationResult,
  type Options,
  type PermissionMode,
  type PermissionResult,
  type PermissionUpdate,
  type PostModelSwitchHookInput,
  type PostToolUseHookInput,
  type PreToolUseHookInput,
  type Query,
  type SDKControlGetUsageResponse,
  type SDKControlInterruptResponse,
  type SDKMessage,
  type SDKUserMessage,
} from "@anthropic-ai/claude-agent-sdk";
import { z } from "zod";
import { projectRoot } from "./db";
import { findTranscriptDirProblem, transcriptDirProblemNotice } from "./transcript-dir-check";
import { encodeProjectDir } from "./auto-memory";
import { AsyncQueue } from "./async-queue";
import { notificationBus } from "./notification-bus";
import {
  queueMidTurnReminder,
  queueReminder,
  takeMidTurnReminders,
  takePendingReminders,
} from "./system-reminders";
import {
  cleanBashOutput,
  formatBashIOBlock,
  queueBashBlock,
  takePendingBashBlocks,
} from "./pending-bash-output";
import { dropBashSession, getOrCreateBashSession } from "./bash-mode";
import { scrubHostEnv } from "./host-env";
import { validateWorkspaceCwd } from "./workspace-cwd-preflight";
import { projectConfigRootFor } from "./trusted-cwd";
import {
  isOpusModelId,
  isOverloadErrorText,
  isOverloadSignal,
} from "./opus-overload-detector";
import { isBillingErrorSignal } from "./long-context-credits-detector";
import {
  isAuthFailedErrorText,
  isAuthFailedSignal,
  isOAuthRevokedSignal,
  isOAuthRevokedText,
} from "./auth-failed-detector";
import { shouldWarnTokenExpiring, signInEndToWarn } from "./token-expiry";
import {
  clearSessionGoal,
  getSessionGoal,
  getSessionState,
  getSessionTitle,
  mergeSessionState,
  setGoalAchieved,
  setSessionGoal,
  setSessionTitle,
  touchSession,
  upsertSession,
  type GoalEndedBy,
  type SessionGoal,
} from "./sessions-db";
import {
  buildAskUpdatedInput,
  parseAskQuestions,
  type AskAnswer,
  type AskQuestion,
  type ElicitationDecision,
  type GoalChangedEvent,
  type McpElicitationRequestEvent,
  type PermissionDecision,
  type PermissionRequestEvent,
  type PlanDecision,
  type PlanUsageEvent,
  type PlanUsageUnavailableEvent,
  type PromptSettledEvent,
  type ServerEvent,
  type SessionSnapshotEvent,
  type SessionUsageTotals,
  type TaskResourceLink,
  type TaskSnapshotEntry,
} from "@/lib/shared/events";
import { hookAsk, safetyAskReason, worktreeRemovalAsk } from "@/lib/shared/hook-ask";
import { resolveManagedRulesOnly } from "@/lib/server/managed-permission-policy";
import { interpretFeedbackResponse } from "@/lib/shared/feedback-refusal";
import { isMissingTranscriptError, RENAME_MAY_NOT_LAST_WARNING } from "@/lib/shared/rename-warning";
import { hasLiveBackgroundAgent } from "./background-agent-keepalive";
import { bypassDangerousRmDenial } from "@/lib/shared/dangerous-rm-deny";
import { hostDecided } from "@/lib/shared/host-permission-decision";
import { getSessionUsage, saveSessionUsage } from "./session-usage-db";
import { lastRecordedCostState, type SdkCumulativeUsage } from "./sdk-cost-state";
import { estimateSessionUsageFromTranscripts } from "./cost-aggregate";
import { isFastModeCreditsRejectedNotice } from "@/lib/shared/fast-mode";
import { isAutoModeDisabled } from "@/lib/shared/auto-mode-disabled";
import { parseInitSystemMessage, type PluginLoadError } from "@/lib/shared/parse-init";
import { commandNamesFromChanged } from "@/lib/shared/slash-commands";
import { listSessionTasks, saveSessionTask } from "./session-tasks-db";
import { hasArmedLoop } from "./loop-keepalive";
import { readForkedFromByUuid, withForkedFrom, type ForkedFrom } from "./fork-lineage";
import { normalizeSpinnerVerbs, type SpinnerVerbs } from "@/lib/shared/spinner-verbs";
import { attachLoopTickTokens, recordLoopTick } from "./loop-ticks-db";
import { syncNeedsAuthNotifications } from "./mcp-needs-auth-db";
import { syncDisconnectedNotifications } from "./mcp-disconnected-db";
import {
  listQueue,
  enqueueTail,
  popHead as popQueueHead,
  popByUuid as popQueuedByUuid,
  removeByUuid as removeQueuedByUuid,
  updateByUuid as updateQueuedByUuid,
  moveByUuid as moveQueuedByUuid,
  holdAll as holdAllQueued,
  releaseHolds as releaseQueuedHolds,
  type QueuedMessageRow,
} from "./queued-messages-db";
import type { QueuedMessageMeta, SessionOwner, TaskEndReason } from "@/lib/shared/events";
import { extractUserPromptText, isAnchorableUserPrompt } from "@/lib/shared/user-prompt";
import { stripPastedContentTags } from "@/lib/shared/large-paste";
import {
  planThinkingReplayRecovery,
  thinkingReplayErrorFrom,
} from "./thinking-replay-recovery";
import { extractReadPaths } from "@/lib/shared/read-tool-paths";
import { permissionFilePath, resolvePermissionSymlink } from "./permission-symlink";
import { parseTaskListResult } from "@/lib/shared/parse-tasklist-result";
import {
  buildSystemPromptOption,
  joinSystemPromptAppends,
} from "@/lib/shared/system-prompt-append";
import { loadDbAgentsForOptions } from "@/lib/server/db-agents";
import { selectTips, type SpinnerTipOverrideEntry } from "@/lib/shared/tips";
import { extractWeeklyUsedSkills } from "@/lib/shared/skill-usage";
import { extractUsageBehaviors, type UsageBehaviors } from "@/lib/shared/usage-behaviors";
import { buildEffortFlagSettings, parseAppliedEffort, type EffortTier } from "@/lib/shared/effort-flags";
import { normalizeExtraUsage, preciseField, type ExtraUsage } from "@/lib/shared/plan-usage";
import {
  isForkedCopy,
  readCronMaxAgeMs,
  readCronNextFireAt,
  readCronRecurring,
  readEndedLoopWakeup,
  type SessionLoop,
} from "@/lib/shared/session-loops";
import {
  cancelLiveWakeups,
  isScheduleWakeupStop,
  readCancelledLoopWakeups,
} from "@/lib/shared/stop-self-paced-loop";
import { isSyntheticApiMessage, matchesUsageLimitPrefix } from "@/lib/shared/rate-limit-prefixes";
import {
  findModelInfo,
  shouldLeaveAutoForModel,
  type SetPermissionModeResult,
} from "@/lib/shared/permission-modes";
import { unknownModelWarning } from "@/lib/shared/model-recognition";
import {
  readSettings,
  withSettingsLock,
  writeSettings,
  type ClaudeSettings,
  isWorkflowSizeGuideline,
  isCrossSessionInbound,
} from "./settings";
import { readLimits, type Limits } from "./limits-store";
import { checkToolBudget, resolveCap, toolBudgetKindFor } from "@/lib/shared/tool-budget";
import { objectTodoItems } from "@/lib/shared/todo-snapshot";
import { hasUltrathinkKeyword, resolveUltrathinkDisabled } from "@/lib/shared/ultrathink-keyword";
import { permissionModeRecord } from "@/lib/shared/permission-mode-record";
import { buildUserImageContent } from "@/lib/shared/user-image-content";
import {
  extractTranscriptTail,
  generateRecap,
  RECAP_DEDUPE_WINDOW_MS,
} from "./session-recap";
import {
  coerceSurveyRate,
  getLastSurveyShownAt,
  isFeedbackRefused,
  noteFeedbackRefused,
  noteSurveyShown,
  shouldOfferSurvey,
  surveyAllowedForProvider,
  SURVEY_MIN_INTERVAL_MS,
} from "./feedback-survey";
import {
  buildEnvForProfile,
  getActiveProfile,
  getProfileById,
  readAccountsRaw,
  rotateToNextProfile,
  type AccountProfile,
} from "./accounts-store";

/**
 * If `filePath` lands inside a `.claude/worktrees/<name>/` tree, return the
 * absolute worktree root; otherwise null.
 *
 * This backs the PreToolUse fallback for the worktree badge. Harness-level
 * `EnterWorktree` moves the session into a git worktree WITHOUT firing the
 * SDK's `CwdChanged` (or, in some builds, `WorktreeCreate`) hook — so the
 * badge's normal signal never arrives. But any edit it makes carries an
 * absolute path under `<root>/.claude/worktrees/<name>/`, which we can sniff.
 */
export function worktreeRootFromPath(filePath: string): string | null {
  const m = /^(.*\/\.claude\/worktrees\/[^/]+)(?:\/|$)/.exec(filePath);
  return m ? m[1] : null;
}

/**
 * Decision logic for the `PostModelSwitch` hook (SDK 0.3.251). Returns the
 * action Claudius should take, or `null` if this switch shouldn't be
 * re-broadcast.
 *
 * Only `source: "auto"` / `"resume"` / `"sdk"` qualify — the three cases
 * where the model changed with no `setModel()` call and no
 * `local_command_output` line from Claudius's own code: the SDK's automatic
 * `fallbackModel` swap (previously silent — see the `opusOverloadStreak` doc
 * comment in this file), a resumed session landing on a different model
 * than requested, and an external SDK/IDE/Remote Control caller setting the
 * model out of band. `"command"` / `"picker"` correspond to switches
 * Claudius already broadcasts itself (`Session.setModel()`, or the
 * `/model` chat-command watcher), so re-broadcasting those here would
 * double-fire `model_changed` — gating on `source` rather than "did the
 * model change" means that stays true regardless of which path wins the
 * race. Also no-ops when `to_model` is missing, matches `from_model` (the
 * SDK reporting a no-op switch), or already matches `currentModel` (a
 * duplicate hook fire), so callers never emit a redundant broadcast.
 *
 * `persist` tells the caller whether to write the new model to the
 * `sessions` row: `"auto"` is transient (the rate limit that caused it may
 * already be gone by the next resume, so it shouldn't become the sticky
 * default) while `"resume"`/`"sdk"` reflect a durable state change worth
 * remembering.
 *
 * Exported (pure, no `this`) so it's unit-testable without a live
 * `Session`/`query()` — see the `PostModelSwitch` hook registration in
 * `start()` for the side-effecting caller (persist + broadcast).
 */
export function resolvePostModelSwitchHook(
  input: PostModelSwitchHookInput,
  currentModel: string | undefined,
): { model: string; source: "auto" | "resume" | "sdk"; persist: boolean } | null {
  if (input.source !== "auto" && input.source !== "resume" && input.source !== "sdk") {
    return null;
  }
  const toModel = input.to_model;
  if (!toModel || toModel === input.from_model || toModel === currentModel) {
    return null;
  }
  return { model: toModel, source: input.source, persist: input.source !== "auto" };
}

/**
 * Server-side use of `matchesUsageLimitPrefix` (`lib/shared/rate-limit-prefixes.ts`),
 * the same detector `isRateLimitHitText` in `lib/client/use-session.ts` uses.
 * The CLI emits the rate-limit wall as a plain assistant text message — the
 * shared prefix list (mirroring the SDK's `USAGE_LIMIT_ERROR_PREFIXES`) keeps
 * server-side auto-rotate (account switcher) firing on exactly the same
 * messages the client renders as a rate-limit hit. Previously this was a
 * narrow regex duplicated on both sides that only matched "You've hit your …
 * limit" and missed the CLI's other eleven usage-limit templates (credits
 * exhausted, org out of usage, seat-type restrictions, …); both sides now
 * share the one list instead of two hand-mirrored copies.
 */
// Exported for unit testing.
export function isRateLimitHitSdkMessage(message: unknown): boolean {
  if (!message || typeof message !== "object") return false;
  const m = message as {
    type?: string;
    message?: { content?: unknown };
    parent_tool_use_id?: unknown;
  };
  if (m.type !== "assistant") return false;
  // Subagent text shouldn't trigger account rotation — that's an
  // inner conversation, not the main thread the user is watching.
  if (m.parent_tool_use_id) return false;
  // CC 2.1.332 — only the engine's synthetic API-error message is a limit
  // stop; a model reply that opens "You've hit your…" must not rotate accounts.
  if (!isSyntheticApiMessage(message)) return false;
  const content = m.message?.content;
  if (!Array.isArray(content) || content.length === 0) return false;
  // Match the client rule: every block must be a text block AND the
  // first one must match the rate-limit phrasing. A mixed
  // text+tool_use block is a real working turn, not a wall.
  for (const block of content) {
    if (!block || typeof block !== "object") return false;
    if ((block as { type?: string }).type !== "text") return false;
  }
  const first = content[0] as { text?: unknown };
  if (typeof first.text !== "string") return false;
  return matchesUsageLimitPrefix(first.text);
}

/**
 * The Claude Code TUI scans each outgoing prose prompt for the keyword
 * `ultrathink` (case-insensitive; see the 2.1.311 note below for which
 * occurrences count) and, when present,
 * injects a transient `<system-reminder>` that lifts the reasoning budget for
 * just that turn — distinct from `/effort max`, which is a sticky config
 * change. Grounded in the `ultrathink-active` identifier embedded in the
 * CLI binary.
 *
 * Returns the reminder body (without the wrapper tag) for prompts that match,
 * or `null` otherwise. Caller queues it through `queueReminder` so the same
 * drain that prepends `takeGoalReminder` picks it up — which means the nudge
 * rides the SAME turn the user typed the word on (not the next one), because
 * `queueReminder` and `takePendingReminders` execute back-to-back in
 * `sendInput`. The "next user turn" wording in `system-reminders.ts` is the
 * general channel contract; this caller uses synchronous in-call ordering to
 * land on the current turn instead.
 *
 * Exported for unit testing — the boundary behavior (`ultrathinking` must
 * NOT match, `Ultrathink.` must) is the contract worth pinning.
 *
 * CC 2.1.311 — the keyword only counts where the engine's quote- and
 * path-aware finder sees it (`lib/shared/ultrathink-keyword.ts`): not inside
 * backticks, quotes or brackets, not as part of a file path or flag, and not
 * inside a large paste (`inlinePastes`, which Claude Code scans as a
 * `[Pasted text #N]` placeholder).
 */
export function ultrathinkReminderBody(text: string, inlinePastes?: readonly string[]): string | null {
  if (!hasUltrathinkKeyword(text, inlinePastes)) return null;
  return (
    'The user included the keyword "ultrathink", requesting deeper reasoning ' +
    "on this turn. Reason as thoroughly as the task warrants."
  );
}

/**
 * Local-calendar key (YYYY-MM-DD) built from `Date.getFullYear/Month/Date` —
 * NOT `toISOString().slice(0,10)`, which rolls at UTC midnight and would
 * fire the date-change reminder a fixed number of hours off the user's
 * actual wall clock. Used as the equality comparison for the date-change
 * detector below; exported so the unit test can pin a deterministic key
 * for any synthetic `Date`.
 */
export function localDateKey(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

/**
 * Claude Code TUI parity (28-date-change-silent-reminder): when the local
 * calendar date rolls over mid-session, the harness silently injects an
 * ambient `<system-reminder>` updating the model's notion of "today" — and
 * tells it NOT to surface the rollover, on the assumption the user already
 * knows. The literal-string contract (matched here verbatim) is:
 *
 *   The date has changed. Today's date is now <date>. DO NOT mention this
 *   to the user explicitly because they are already aware.
 *
 * Returns the reminder body (without the wrapper tag) when `prevKey` differs
 * from the local-date key of `now`, or `null` when same-day (no rollover).
 *
 * Why prose `<date>` instead of just the key: a human-readable date matches
 * the CLI rendering and is what the model treats as "today" downstream.
 *
 * Pure helper — no Session lifecycle involved — exported so the unit test
 * can exercise same-day, next-day, and year-boundary cases without
 * constructing a Session.
 */
export function dateChangeReminderBody(prevKey: string, now: Date): string | null {
  const todayKey = localDateKey(now);
  if (todayKey === prevKey) return null;
  // Match the CLI's date rendering shape — full weekday + month + day + year
  // in the user's local time zone. `toDateString()` gives the same fields
  // the SDK's system prompt builder uses, keeping the model's two date
  // sources (start-of-session prompt + this nudge) phrased consistently.
  const today = now.toDateString();
  return (
    `The date has changed. Today's date is now ${today}. ` +
    "DO NOT mention this to the user explicitly because they are already aware."
  );
}

/**
 * Claude Code TUI parity (29-linter-modified-file-reminder): when a formatter
 * or linter rewrites a file Claude just wrote, the next turn carries an
 * ambient `<system-reminder>` telling Claude the post-write change was
 * intentional and not to revert it. The literal CLI prose (matched here
 * verbatim apart from the file-name interpolation) is:
 *
 *   <path> was modified, either by the user or by a linter. This change
 *   was intentional, so make sure to take it into account as you proceed
 *   (ie. don't revert it unless the user asks you to). Don't tell the
 *   user this, since they are already aware.
 *
 * One reminder per modified path, joined into a single block — the agent
 * sees the full list in one go without N separate wrappers (each of which
 * would be re-introduced + re-suppressed by `cleanReminders`). When no
 * paths changed, returns null and the caller skips queueing.
 *
 * Pure helper — no Session lifecycle — so the unit test can pin the
 * literal text without constructing a Session.
 */
export function linterModifiedReminderBody(paths: readonly string[]): string | null {
  if (paths.length === 0) return null;
  return paths
    .map(
      (p) =>
        `${p} was modified, either by the user or by a linter. ` +
        "This change was intentional, so make sure to take it into account " +
        "as you proceed (ie. don't revert it unless the user asks you to). " +
        "Don't tell the user this, since they are already aware.",
    )
    .join("\n\n");
}

/**
 * Claude Code TUI parity (31-stale-todowrite-gentle-nudge): when several user
 * turns pass without Claude invoking TodoWrite, the harness drops an ambient
 * `<system-reminder>` suggesting the model either start tracking or prune a
 * stale list — and dumps the current todos inline so the model can see what's
 * there to clean up. Phrased as low-pressure, opt-out advice (the CLI's exact
 * wording, reproduced verbatim below).
 *
 *   The TodoWrite tool hasn't been used recently. If you're working on tasks
 *   that would benefit from tracking progress, consider using the TodoWrite
 *   tool to track progress. Also consider cleaning up the todo list if has
 *   become stale and no longer matches what you are working on. Only use it
 *   if it's relevant to the current work. This is just a gentle reminder -
 *   ignore if not applicable.
 *
 * When the latest snapshot has any todos, append a JSON dump so the model
 * can reason about pruning specific items. When it doesn't, the body still
 * fires unchanged — the prose's "if you're working on tasks…" clause covers
 * the no-todos case on its own.
 *
 * Pure helper — no Session lifecycle — so the unit test can pin the literal
 * prose contract without constructing a Session.
 */
export function staleTodoReminderBody(todos: readonly unknown[]): string {
  const base =
    "The TodoWrite tool hasn't been used recently. If you're working on " +
    "tasks that would benefit from tracking progress, consider using the " +
    "TodoWrite tool to track progress. Also consider cleaning up the todo " +
    "list if has become stale and no longer matches what you are working " +
    "on. Only use it if it's relevant to the current work. This is just a " +
    "gentle reminder - ignore if not applicable.";
  if (todos.length === 0) return base;
  // Dump the current list so the model can prune specific entries. JSON
  // keeps the shape stable for the agent and avoids guessing at a prose
  // rendering that would diverge from what TodoWrite's own input schema
  // expects on a follow-up call.
  return `${base}\n\nCurrent todos:\n${JSON.stringify(todos, null, 2)}`;
}

/**
 * Per-turn to-do awareness reminder — Claudius-specific (not a CLI parity
 * feature, but inspired by Claude Code's own behavior of keeping the
 * model's to-do list resident in context). Fires on the user's NEXT turn
 * whenever the session has an open snapshot at turn end. Replaces the
 * prior `todos-reconcile` cadence-based design: a 3-turn silent threshold
 * paired with "ignore if not applicable" softening empirically left the
 * "0/N — model never marks anything done" symptom intact, because the
 * model treated the reminder as discretionary. The new shape:
 *
 *   - Fires every user turn (no `silentTurnsSinceReconcileFire` cadence).
 *     Repeated mild pressure keeps the list resident in context the way
 *     Claude Code's CLI does it, so the model is reasoning over the live
 *     state instead of a snapshot it captured 4 turns ago.
 *   - Drops the "this is just a gentle reminder - ignore if not applicable"
 *     softener. Compliance with the to-do-tracking discipline is the goal;
 *     handing the model a permission slip to ignore was load-bearing in
 *     the prior failure mode.
 *   - Stays specifically about the to-do list (no overlap with the rail's
 *     manual per-item controls — those route through `updateTodoItem` and
 *     don't talk to the model). The model still owns "this work is done"
 *     vs "this work is paused"; the user controls the UI directly.
 *
 * Pure helper — no Session lifecycle — so the unit test pins the literal
 * prose contract without constructing a Session. The body is also reused
 * by `Session.maybeAutoSyncTodosOnTurnEnd`, which queues it via
 * `queueReminder(host, "todos-current", body)`.
 */
export function todosCurrentReminderBody(todos: readonly unknown[]): string {
  const base =
    "The current to-do list for this session is shown below. As you work, " +
    "keep it aligned with reality: mark items completed when finished " +
    '(TodoWrite with status "completed", or TaskUpdate with ' +
    'status="completed"), and prune items that are no longer relevant ' +
    '(TaskUpdate with status="deleted", or omit them from the next ' +
    "TodoWrite call). Add new items as they emerge via TaskCreate or by " +
    "extending the next TodoWrite call. The list is visible to the user " +
    "in real time — keeping it accurate is part of the turn's work.";
  if (todos.length === 0) return base;
  return `${base}\n\nCurrent todos:\n${JSON.stringify(todos, null, 2)}`;
}

/**
 * Mid-turn staleness reminder — Claudius-specific. Fires DURING a turn (via
 * the PreToolUse `additionalContext` channel) once the model has run
 * `TODOS_MIDTURN_TOOLUSE_THRESHOLD` actions without touching an open to-do
 * list. Distinct from `todosCurrentReminderBody` (which rides the NEXT user
 * turn): this one reaches the model before its next tool call, so a long
 * single-turn grind can't drift the list out of sync until the turn ends.
 *
 * Only ever queued when the list has open items (see the call site's
 * `openTodoCount` gate) — never on an empty or all-completed list — so it
 * can't reintroduce the "reminder with nothing to remind about" noise.
 *
 * Pure helper — no Session lifecycle — so the unit test pins the literal
 * prose without constructing a Session.
 */
export function todosMidTurnReminderBody(todos: readonly unknown[]): string {
  const base =
    "You've taken several actions without updating the to-do list below. " +
    "If any tracked item is now finished, mark it completed (TodoWrite with " +
    'status "completed", or TaskUpdate with status="completed"); if one is no ' +
    'longer relevant, prune it (TaskUpdate with status="deleted", or omit it ' +
    "from the next TodoWrite). The list is visible to the user in real time " +
    "and is currently showing items as open — keep it honest as you work.";
  if (todos.length === 0) return base;
  return `${base}\n\nCurrent todos:\n${JSON.stringify(todos, null, 2)}`;
}

/**
 * Claude Code TUI parity (33-plan-mode-reentry-reminder): when the user
 * flips back into plan mode after a prior planning round in this session,
 * inject a `## Re-entering Plan Mode` reminder pointing at the previously
 * resolved plan so the model treats this as a fresh planning session rather
 * than assuming the old plan still applies. The CLI's verbatim header is:
 *
 *   ## Re-entering Plan Mode
 *   You are returning to plan mode after having previously exited it. A plan
 *   file exists at ${H.planFilePath} from your previous planning session.
 *
 * Claudius has no on-disk plan file — `ExitPlanMode` is reviewed in
 * `PlanOverlay` and the resolved text is otherwise discarded. We close the
 * gap by persisting the resolved plan text in the per-session JSON state
 * bag (`mergeSessionState`, key `priorPlan`) at `resolvePlan` time and
 * inlining it in the body here. The opening sentence matches the CLI; the
 * second sentence drops the `planFilePath` reference and points at the
 * inlined plan instead.
 *
 * Pure helper — no Session lifecycle — so the unit test can pin the prose
 * without constructing a Session.
 */
export function planModeReentryReminderBody(priorPlan: string): string {
  const head =
    "## Re-entering Plan Mode\n" +
    "You are returning to plan mode after having previously exited it. " +
    "A plan from your previous planning session is reproduced below — " +
    "treat this as a fresh planning round rather than assuming the prior " +
    "plan still applies.";
  return `${head}\n\nPrevious plan:\n${priorPlan}`;
}

/**
 * Claude Code TUI parity (34-auto-mode-exit-reminder): when the user
 * Shift+Tabs out of auto-accept mode, the CLI injects a `## Exited Auto
 * Mode` reminder so the model loosens its assumption-making and starts
 * asking clarifying questions again. Prose is verbatim from the CLI's
 * handler — re-wording it would diverge from the parity surface.
 *
 * Stateless (no args, no per-session lookup), so unlike
 * `planModeReentryReminderBody` we can return a frozen constant — but we
 * keep the function shape for symmetry with the rest of the reminder
 * helpers and so the unit test can pin the literal prose without
 * importing a string export.
 */
export function autoModeExitReminderBody(): string {
  return (
    "## Exited Auto Mode\n" +
    "You have exited auto mode. The user may now want to interact more " +
    "directly. You should ask clarifying questions when the approach is " +
    "ambiguous rather than making assumptions."
  );
}

/**
 * Claude Code TUI parity (39-verify-plan-reminder): after the agent finishes
 * executing an accepted plan, fire a one-shot reminder that nudges it to
 * verify the plan items inline — in the same context that holds the plan's
 * state, tool history, and edited files — rather than handing verification
 * off to a sub-agent that would lose that grounding.
 *
 * Adaptation note: the CLI's binary string reads
 *   `You have completed implementing the plan. Please call the "" tool
 *    directly (NOT the \n tool or an agent) to verify…`
 * where `""` and `\n` are decompiler artifacts marking interpolation slots
 * for a verification-tool name and the literal word `Task`. Claudius has
 * no first-class "verify" tool, so we drop the slot and keep the two
 * load-bearing instructions verbatim ("You have completed implementing
 * the plan." / "verify that all plan items were completed correctly"),
 * plus the inline-not-delegated directive mapped to Claudius's real
 * surface ("NOT via the Task tool or a subagent"). Same shape as the
 * feature-33 adaptation that dropped the CLI's on-disk `planFilePath`.
 *
 * Stateless helper (no Session lifecycle) so the unit test can pin the
 * literal prose without constructing a Session.
 */
export function verifyPlanReminderBody(): string {
  return (
    "You have completed implementing the plan. Verify that all plan " +
    "items were completed correctly by checking the work directly in " +
    "this session, NOT via the Task tool or a subagent — the parent " +
    "context already holds the plan's state, tool history, and edited " +
    "files that a fresh sub-agent would lose."
  );
}

/**
 * Claude Code TUI parity (37-midturn-message-inject-reminders): when the user
 * sends a follow-up message while a turn is still in flight, the CLI wraps
 * the inject with a forceful "MUST address" directive plus an explicit
 * "this is an automated reminder, not user acknowledgement" marker. The
 * goal is to keep the model from treating the late message as a fresh
 * acknowledgement of completed work — it's a new task the user wants
 * addressed once the current one wraps.
 *
 * Deviation from the CLI prose: the CLI says "address the user's message
 * **above**" because its inject lands after the user's text. Claudius
 * prepends the `<system-reminder>` (see `takePendingReminders` drain in
 * `sendInput`), so the user's text falls BELOW the wrapper — we phrase
 * accordingly. We also omit the peer/coordinator-only "NOT a message
 * from the user" framing: the message genuinely IS from the user; only
 * the directive to address it is automated. Mislabeling would be a
 * correctness error, not a wording quibble. The peer/coordinator variants
 * have no analogue in Claudius today (no multi-session coordination
 * wiring) so they are intentionally not modelled here.
 *
 * Stateless (no args, frozen constant) so unlike `planModeReentryReminderBody`
 * we can return a literal — same shape as `autoModeExitReminderBody`.
 */
export function midturnInjectReminderBody(): string {
  return (
    "The user sent the message that follows while you were still working on " +
    "the previous turn. After completing your current task, you MUST " +
    "address that message. Do not ignore it. This is an automated " +
    "reminder — the user has NOT acknowledged that the prior task is done."
  );
}

/**
 * Structured delta of MCP server transitions feeding `mcpDeltaReminderBody`.
 *
 * Each list is a set of server names — `added` for newly available servers
 * (just connected, just enabled, or just reconnect-requested), `removed` for
 * servers that fully disappear from the session (e.g. dropped via
 * `setMcpServers`), `disabled` for servers the user toggled off (kept in
 * config but no longer offering tools), `reconnecting` for servers whose
 * connection was just kicked but may still be `pending` (status race — see
 * `Session.reconnectMcp`). Callers populate only the fields that apply to
 * the user-initiated mutation that drove the transition; everything else
 * stays undefined and the body skips that clause.
 */
export type McpDelta = {
  added?: readonly string[];
  removed?: readonly string[];
  disabled?: readonly string[];
  reconnecting?: readonly string[];
};

/**
 * Claude Code TUI parity (35-mcp-agent-deferred-delta-reminders): when MCP
 * servers come online, drop off, get toggled, or are kicked for reconnect
 * mid-session, the CLI prepends an ambient `<system-reminder>` to the next
 * turn so the agent self-heals — its mental model of which tools are
 * available updates without the user having to spell it out. The CLI's
 * canonical guidance, reproduced here in spirit (Claudius has no deferred-
 * tool / ToolSearch indirection so we name the servers directly rather
 * than copying `select:<name>`):
 *
 *   The following MCP servers are now available: ...
 *   The following MCP servers are no longer available: ...
 *   Wait for connecting servers and search their tools once available.
 *   Do not report a capability as unavailable without first searching.
 *
 * Returns the reminder body (without the wrapper tag) when at least one
 * delta clause has content, or `null` when the delta is entirely empty
 * (no-op mutation — caller must not queue).
 *
 * Pure helper — no Session lifecycle — so the unit test can pin the
 * literal prose contract without constructing a Session.
 *
 * Scope note: this covers user-initiated MCP changes routed through
 * `Session.reconnectMcp` / `toggleMcp` / `setMcpServers`. Spontaneous
 * disconnects (e.g. server crash) and agent-type availability shifts
 * have no event signal in the SDK we wrap today, so they are not
 * detected — calling them out explicitly so the gap is intentional and
 * not a regression to chase.
 */
export function mcpDeltaReminderBody(delta: McpDelta): string | null {
  const added = (delta.added ?? []).filter((s) => s.length > 0);
  const removed = (delta.removed ?? []).filter((s) => s.length > 0);
  const disabled = (delta.disabled ?? []).filter((s) => s.length > 0);
  const reconnecting = (delta.reconnecting ?? []).filter((s) => s.length > 0);
  if (
    added.length === 0 &&
    removed.length === 0 &&
    disabled.length === 0 &&
    reconnecting.length === 0
  ) {
    return null;
  }
  const lines: string[] = [];
  if (added.length > 0) {
    lines.push(`The following MCP servers are now available: ${added.join(", ")}.`);
  }
  if (reconnecting.length > 0) {
    lines.push(
      "The following MCP servers were just reconnected and may still be " +
        `connecting: ${reconnecting.join(", ")}.`,
    );
  }
  if (disabled.length > 0) {
    lines.push(
      "The following MCP servers are no longer available (disabled by the " +
        `user): ${disabled.join(", ")}.`,
    );
  }
  if (removed.length > 0) {
    lines.push(
      "The following MCP servers are no longer available (removed from " +
        `this session): ${removed.join(", ")}.`,
    );
  }
  // CLI's wait-and-search guidance — load-bearing because it turns the
  // pending-status race in `reconnectMcp` into correct behavior: the
  // agent waits rather than declaring tools unavailable on a stale view.
  lines.push(
    "Wait for connecting servers and search their tools once available. " +
      "Do not report a capability as unavailable without first searching.",
  );
  return lines.join("\n");
}

/**
 * Per-file memory-directory write that drove the reminder. `op` mirrors the
 * three CRUD verbs the auto-memory route exposes; `path` is the absolute
 * on-disk path of the affected file (matched against the session's
 * `recentReadPaths` to compute `inContextPaths`).
 */
export type MemoryUpdate = { op: "created" | "updated" | "deleted"; path: string };

/**
 * Claude Code TUI parity (36-memory-update-staleness-reminder): when the
 * auto-memory directory is mutated mid-session, the CLI injects a
 * `memory_update` reminder so the agent knows its in-context copy of any
 * affected file is now stale and should be re-Read. The CLI's handler
 * surfaces three things — the source of the change, the list of paths
 * touched, and a conditional "your loaded copy of X is stale" clause that
 * only fires when at least one of the changed paths intersects what the
 * model has already Read this session.
 *
 * Claudius has a single write path (the `/api/memory/auto` route, driven by
 * the browser UI), so `source` is always "The user" rather than the CLI's
 * background-writer enum — fabricating extra source labels would diverge
 * from what actually happens. `inContextPaths` is best-effort: if the
 * intersection misses because of path normalization (symlinked homedir,
 * etc.) we still fire the reminder with the changed-files list, mirroring
 * the CLI's `if(H.inContextPaths.length>0)` gate on the staleness clause.
 *
 * Returns the body (without the `<system-reminder>` wrapper) when at least
 * one update is supplied, or `null` for an empty-updates call so callers
 * don't queue a no-op reminder.
 */
export function memoryUpdateReminderBody(
  updates: readonly MemoryUpdate[],
  inContextPaths: readonly string[],
): string | null {
  const valid = updates.filter((u) => u.path.length > 0);
  if (valid.length === 0) return null;
  const summary = valid
    .map((u) => `${u.op} ${u.path.split("/").pop() ?? u.path}`)
    .join(", ");
  const lines: string[] = [];
  lines.push(`The user updated your memory directory: ${summary}.`);
  lines.push(`Files changed: ${valid.map((u) => u.path).join(", ")}.`);
  const stale = inContextPaths.filter((p) => p.length > 0);
  if (stale.length > 0) {
    lines.push(
      `Your loaded copy of ${stale.join(", ")} is now stale relative to ` +
        "disk — Read it again if you need current contents.",
    );
  }
  return lines.join("\n");
}

type Subscriber = (event: ServerEvent) => void;

/**
 * Consecutive 529 "Overloaded" signals from Opus that trip the manual
 * `opus_overload_nudge` banner. Two in a row is enough — one-off retries are
 * normal during transient Anthropic capacity events, but two back-to-back
 * indicates the SDK's fallback retries aren't clearing the queue and the
 * user is going to keep waiting unless they switch models themselves. The
 * counter resets on any successful turn, so a single isolated overload
 * never burns a session against the cap.
 */
const OPUS_OVERLOAD_NUDGE_THRESHOLD = 2;

/**
 * Real user turns without a TodoWrite tool_use before `sendInput` queues a
 * `stale-todowrite` reminder. The CLI's exact threshold isn't documented, so
 * this number is a defensible approximation — high enough that a short
 * conversation never trips the nudge, low enough that a multi-turn refactor
 * gets a periodic poke. After firing, the counter rearms at 0 (the spec calls
 * this an "every N todo-silent turns" rhythm, not a once-per-session shot).
 */
const STALE_TODO_TURN_THRESHOLD = 15;

/**
 * SDK 0.3.233: these five tools dropped out of the *default* tool surface on
 * Opus 4.8, Sonnet 5, Fable 5, Mythos 5, and newer models — Claudius's
 * entire todos rail (TodosBanner, BackgroundTasksPanel, the
 * captureSnapshotState machinery in this file) assumes they exist.
 *
 * CORRECTION (CC 2.1.268 parity audit): an earlier revision of this comment
 * claimed referencing these in `Options.allowedTools` keeps them registered
 * regardless of model tier. That's wrong — verified against the compiled
 * SDK binary's tool-gate (`isEnabled()` on each Task* tool def): the gate
 * checks model tier and `CLAUDE_CODE_ENABLE_TODO_TOOLS` directly, and never
 * consults `allowedTools`/`tools` at all. `allowedTools` only auto-approves
 * a tool that's already in the surface — it can't re-add one the engine
 * excluded from registration. The actual fix is setting
 * `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` in the `env` passed to `query()` (see
 * the options builder below). `allowedTools: TODO_TASK_TOOL_NAMES` is kept
 * too — harmless (no special-cased `canUseTool` handling on these tools, so
 * it doesn't change permission-prompt behavior) but it was never what made
 * the tools exist. Exported as a named constant, rather than inlined,
 * purely so it's directly unit-testable without exercising
 * `Session.start()`'s much heavier setup (disk I/O, DB reads, notification
 * sweep) — see tests/unit/session-options.test.ts.
 */
export const TODO_TASK_TOOL_NAMES = ["TodoWrite", "TaskCreate", "TaskGet", "TaskUpdate", "TaskList"];

/**
 * Claudius's in-process goal tool. `canUseTool` auto-allows it, but with
 * `permissions.denyInsteadOfPrompting` (CC 2.1.319) the engine denies a call
 * that would prompt before `canUseTool` is ever asked — which would silently
 * break the goal banner. Pre-approving it in `allowedTools` lets the engine
 * allow it on its own.
 */
export const GOAL_TOOL_NAME = "mcp__claudius_goal__report_goal_achieved";

/** `Options.allowedTools`: the todo/task tools plus the goal tool. */
export const SESSION_ALLOWED_TOOLS = [...TODO_TASK_TOOL_NAMES, GOAL_TOOL_NAME];

/**
 * Builds the `env` object actually passed to `query()`'s `Options.env` —
 * always sets `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` (see the `TODO_TASK_TOOL_NAMES`
 * doc comment above) on top of either the account-switcher's scrubbed
 * per-profile env or a full copy of `process.env`. Extracted as a small
 * pure function, rather than inlined in the `query()` options builder in
 * `start()`, purely so it's directly unit-testable — same rationale as
 * `TODO_TASK_TOOL_NAMES` itself (see tests/unit/session-options.test.ts).
 *
 * SDK 0.3.274 also sets `CLAUDE_CODE_STARTUP_FAILURE_RESULTS=1` here: some
 * known startup failures used to end with stderr alone, and only write the
 * structured `result` message carrying `startup_failure_reason` (see
 * `STARTUP_FAILURE_REASON_LABELS` in lib/client/use-session.ts) when the
 * host opts in with this env var. Claudius's session process is a
 * stream-json `query()` run, so this is reachable and worth the friendlier
 * error surface.
 */
/**
 * CC 2.1.273/2.1.288 — whether a mid-session MCP status re-check is due: at
 * most once per `intervalMs` (default 30s) so a busy session doesn't issue an
 * `mcpServerStatus()` control call on every turn. Pure, for unit tests.
 */
export function mcpRecheckDue(now: number, lastAt: number, intervalMs = 30_000): boolean {
  return now - lastAt >= intervalMs;
}

export function buildQueryEnv(
  envOverride: Record<string, string | undefined> | null,
  restrictedMode?: boolean,
): Record<string, string | undefined> {
  return {
    // CC 2.1.331: drop the desktop host's ELECTRON_RUN_AS_NODE (see host-env.ts).
    ...scrubHostEnv(envOverride ?? process.env),
    CLAUDE_CODE_ENABLE_TODO_TOOLS: "1",
    CLAUDE_CODE_STARTUP_FAILURE_RESULTS: "1",
    // CC 2.1.248 — tell the engine itself this is a restricted session, so
    // enforcement (refusing cmd/code tools, confining file tools to cwd,
    // ignoring user/project/local settings files) happens inside the CLI and
    // not only via our `disallowedTools` list. The bundled binary keys off
    // this env var ("a restricted session: CLAUDE_CODE_RESTRICTED").
    ...(restrictedMode ? { CLAUDE_CODE_RESTRICTED: "1" } : {}),
  };
}

/**
 * Tools blocked in restricted mode (Claude Code 2.1.248 `--restricted`):
 * every tool that runs a shell command or fetches the network. `Bash` and
 * its background-output companion `BashOutput`; `Monitor`, which also runs a
 * shell command (`MonitorInput.command`); `TaskStop`, which stops a running
 * command/agent; and `WebFetch`. Passed as `Options.disallowedTools` so the
 * SDK blocks them entirely — not just at the `canUseTool` prompt. File tools
 * (Read/Write/Edit/Glob/Grep) stay available, confined to cwd as usual.
 *
 * CC 2.1.248 fix-up: dropped the stale `KillBash` (gone from the 0.3.288 tool
 * union — its lifecycle role is now `TaskStop`) and added `Monitor`/`TaskStop`,
 * which the original list missed. Exported for unit tests.
 */
export const RESTRICTED_MODE_DISALLOWED_TOOLS = [
  "Bash",
  "BashOutput",
  "Monitor",
  "TaskStop",
  "WebFetch",
];

/**
 * Normalize a `spinnerTipsOverride` setting into the `{ excludeDefault, tips }`
 * shape the spinner rotation consumes, coercing every tip entry to a plain
 * non-empty string. Accepts BOTH entry shapes (Claude Code 2.1.247): a bare
 * string, or the canonical `{ id, text, … }` object (contributing its `text`).
 *
 * The prior inline logic string-`filter`ed the list, which silently dropped
 * the object-form entries the 2.1.247 changelog made canonical. Extracted +
 * exported so that coercion is unit-tested (see tests/unit/spinner-tips.test.ts)
 * without exercising `Session.start()`'s disk/DB setup.
 */
export function normalizeSpinnerTipsOverride(
  override: ClaudeSettings["spinnerTipsOverride"],
): {
  excludeDefault?: boolean;
  tips?: SpinnerTipOverrideEntry[];
  label?: string;
  tipsFile?: string;
} | undefined {
  if (!override || typeof override !== "object" || Array.isArray(override)) {
    return undefined;
  }
  // CC 2.1.247 (G6) — preserve each entry's shape (bare string, or the rich
  // `{id,text,priority,cooldownSessions}` object) rather than flattening to
  // text-only, so `selectTips` can honor `id`/`priority`/`cooldownSessions`.
  // Malformed entries (no text / wrong type) are dropped without throwing.
  const tips = Array.isArray(override.tips)
    ? override.tips
        .map((t): SpinnerTipOverrideEntry | null => {
          if (typeof t === "string") return t.trim().length > 0 ? t.trim() : null;
          if (t && typeof t === "object" && typeof t.text === "string" && t.text.trim().length > 0) {
            const e = t as { id?: unknown; text: string; priority?: unknown; cooldownSessions?: unknown };
            return {
              text: e.text.trim(),
              ...(typeof e.id === "string" ? { id: e.id } : {}),
              ...(typeof e.priority === "number" ? { priority: e.priority } : {}),
              ...(typeof e.cooldownSessions === "number" ? { cooldownSessions: e.cooldownSessions } : {}),
            };
          }
          return null;
        })
        .filter((t): t is SpinnerTipOverrideEntry => t !== null)
    : undefined;
  return {
    excludeDefault: override.excludeDefault === true,
    tips,
    label:
      typeof override.label === "string" && override.label.trim() ? override.label.trim() : undefined,
    tipsFile:
      typeof override.tipsFile === "string" && override.tipsFile.trim()
        ? override.tipsFile.trim()
        : undefined,
  };
}

/** Max `tipsFile` size read into memory — a spinner-tips list is tiny. */
const SPINNER_TIPS_FILE_MAX_BYTES = 256 * 1024;

/**
 * CC 2.1.332 — `spinnerVerbs` as the engine reads it: from the merged settings
 * (user, project, local and managed; `resolveSettings`, alpha). Falls back to
 * the user-scope value when resolution fails. `resolve` is injectable for tests.
 */
export async function resolveSpinnerVerbsSetting(
  cwd: string,
  userValue: unknown,
  resolve: typeof resolveSettings = resolveSettings,
): Promise<unknown> {
  try {
    const resolved = await resolve({ cwd });
    return resolved.effective?.spinnerVerbs ?? userValue;
  } catch {
    return userValue;
  }
}

/**
 * CC 2.1.247 (G6) — load a `spinnerTipsOverride.tipsFile` (an absolute or `~/`
 * path to a JSON array of tip shapes), appending its entries to the inline
 * `tips` and dropping the `tipsFile` field from the returned shape. Best-effort
 * and defensive: a missing/oversized/malformed file, or a non-array JSON, is
 * ignored (the inline tips still apply). Read once per session start.
 */
async function mergeSpinnerTipsFile(
  override:
    | { excludeDefault?: boolean; tips?: SpinnerTipOverrideEntry[]; label?: string; tipsFile?: string }
    | undefined,
): Promise<{ excludeDefault?: boolean; tips?: SpinnerTipOverrideEntry[]; label?: string } | undefined> {
  if (!override) return undefined;
  const { tipsFile, ...rest } = override;
  if (!tipsFile) return rest;
  const expanded = tipsFile.startsWith("~/") ? pathJoin(homedir(), tipsFile.slice(2)) : tipsFile;
  // Only absolute paths are honored (matches the SDK: "absolute or ~/").
  if (!isAbsolute(expanded)) return rest;
  try {
    const stat = await fsp.stat(expanded);
    if (!stat.isFile() || stat.size > SPINNER_TIPS_FILE_MAX_BYTES) return rest;
    const parsed = JSON.parse(await fsp.readFile(expanded, "utf8")) as unknown;
    if (!Array.isArray(parsed)) return rest;
    const fileTips = parsed
      .map((t): SpinnerTipOverrideEntry | null => {
        if (typeof t === "string") return t.trim().length > 0 ? t.trim() : null;
        if (t && typeof t === "object" && typeof (t as { text?: unknown }).text === "string") {
          const e = t as { id?: unknown; text: string; priority?: unknown; cooldownSessions?: unknown };
          if (!e.text.trim()) return null;
          return {
            text: e.text.trim(),
            ...(typeof e.id === "string" ? { id: e.id } : {}),
            ...(typeof e.priority === "number" ? { priority: e.priority } : {}),
            ...(typeof e.cooldownSessions === "number" ? { cooldownSessions: e.cooldownSessions } : {}),
          };
        }
        return null;
      })
      .filter((t): t is SpinnerTipOverrideEntry => t !== null);
    if (fileTips.length === 0) return rest;
    return { ...rest, tips: [...(rest.tips ?? []), ...fileTips] };
  } catch {
    // Missing / unreadable / invalid JSON — ignore, keep inline tips.
    return rest;
  }
}

/**
 * Wall-clock age at which a TodoWrite snapshot is considered abandoned and
 * dropped automatically — evaluated at session start (after disk replay).
 * The "stale-todowrite" reminder above is the *soft* nudge that hopes the
 * model prunes itself; this is the *hard* fallback for the case the user
 * flagged: session goes idle, model never closes items, the stale list
 * haunts the UI forever. 24h keeps a long lunch break safe but still catches
 * truly abandoned sessions before the next day starts.
 *
 * The auto-clear also persists a `todosClearedAt` marker — see
 * `Session.clearTodos` — so a server restart that rebuilds from disk JSONL
 * doesn't resurrect the dropped list.
 */
const TODOS_AUTO_CLEAR_MS = 24 * 60 * 60 * 1000;

/**
 * Turn-counted staleness — the in-session counterpart to the 24h wall-clock
 * `TODOS_AUTO_CLEAR_MS` clear (which only runs at resume). Within a single
 * live session, a list the model emits once and never updates would sit at
 * "0/N" forever: the wall-clock clear never fires (minutes, not a day) and
 * the awareness reminder is advisory. We count consecutive turns that END
 * with open (non-completed) items but NO model touch (TodoWrite / Task*):
 *
 *   - At `TODOS_STALE_FLAG_TURNS` untouched turns → mark the list stale.
 *     Non-destructive: broadcasts `todosStale: true` so the UI dims the
 *     banner / shows a badge. The list content is untouched.
 *   - At `TODOS_STALE_CLEAR_TURNS` untouched turns → `clearTodos("stale")`.
 *     The graduated upgrade the user asked for ("flag, then auto-clear"):
 *     a stale badge warns first, a longer silence wipes.
 *
 * Reset to 0 the moment the model touches the list (any of the Task* tools
 * or TodoWrite), so re-engagement immediately un-stales it.
 */
const TODOS_STALE_FLAG_TURNS = 3;
const TODOS_STALE_CLEAR_TURNS = 6;

/**
 * Mid-turn staleness — closes the "no check while the model is working" gap.
 * Turn-end and resume are the only reconciliation points today; a single long
 * turn (dozens of Edit/Bash/Read calls building a feature) never revisits the
 * to-do list until it ends. We count tool_use blocks observed within the
 * current turn that AREN'T a todo tool; once the model has done this many
 * actions with an open list untouched, queue a one-shot mid-turn reminder
 * (via the PreToolUse `additionalContext` channel) so the nudge reaches the
 * model BEFORE its next action instead of waiting for the turn to end. Fires
 * at most once per turn (see `firedMidTurnTodoReminderThisTurn`) to avoid the
 * every-N-calls spam the user flagged.
 */
const TODOS_MIDTURN_TOOLUSE_THRESHOLD = 12;

type PendingPermission = {
  requestId: string;
  resolve: (result: PermissionResult) => void;
  meta: PermissionRequestEvent;
  /**
   * CC 2.1.235 — the SDK's narrow rule suggestions for this exact call
   * (e.g. `Bash(git status:*)` rather than the whole `Bash` tool). Captured
   * from `ctx.suggestions` so an "Always allow" click writes the narrow rule
   * instead of a blanket tool grant. Server-only (raw SDK shape); the display
   * form rides on `meta.suggestedRules`.
   */
  suggestions?: PermissionUpdate[];
};

/** The `addRules`/`allow` entries of a canUseTool `suggestions` set. */
function allowRuleSuggestions(
  suggestions: PermissionUpdate[] | undefined,
): Extract<PermissionUpdate, { type: "addRules" }>[] {
  return (suggestions ?? []).filter(
    (u): u is Extract<PermissionUpdate, { type: "addRules" }> =>
      u.type === "addRules" &&
      u.behavior === "allow" &&
      Array.isArray(u.rules) &&
      u.rules.length > 0,
  );
}

type PendingAskQuestion = {
  requestId: string;
  toolUseId: string;
  questions: AskQuestion[];
  resolve: (result: PermissionResult) => void;
};

type PendingElicitation = {
  requestId: string;
  resolve: (result: ElicitationResult) => void;
  meta: McpElicitationRequestEvent;
};

type PendingPlan = {
  requestId: string;
  toolUseId: string;
  plan: string;
  raw?: Record<string, unknown>;
  resolve: (result: PermissionResult) => void;
};

/**
 * Decide which slice of an event buffer to replay on attach.
 *
 * The naive "keep the last N top-level turns" sliding window has a known
 * failure mode in Claude Code sessions: a single user prompt can be
 * followed by 30+ assistant turns (one per tool round-trip), so `tail=20`
 * ends up showing only the bottom of an assistant chain with no visible
 * context for what was asked. After picking the naive start by turn count
 * we extend the window upward (smaller index) to always include the most
 * recent top-level USER turn. The 1000-event buffer cap upstream bounds
 * the worst-case replay size; in practice this adds at most a few dozen
 * events for the long-tool-chain case.
 *
 * Exported for unit testing — the slicing is pure and worth pinning down
 * separately from the Session lifecycle.
 *
 * @param buffer  Session events in chronological order.
 * @param tail    Conversation-turn budget (counts only top-level,
 *                non-subagent user/assistant SDK messages). `undefined`
 *                or `<= 0` means "replay everything".
 * @returns       `{ startIdx, hasMoreAbove }` — caller slices
 *                `buffer.slice(startIdx)` and forwards `hasMoreAbove` on
 *                the trailing `replay_done` so the client knows whether
 *                to show the "load older" affordance.
 */
/**
 * Whether a broadcast `ServerEvent` belongs in the 1000-event replay buffer
 * (vs. live-subscriber-only). Two kinds of event are excluded because
 * replaying them is actively wrong, not just wasteful:
 *
 * - `queue:updated` is a SNAPSHOT of the current queue, not a log entry —
 *   replaying a stale one on reload would show a wrong queue.
 * - `holder_changed` is always re-echoed fresh in `subscribe()`; replaying a
 *   stale ownership change would confuse a late-connecting tab. In practice
 *   this never reaches `broadcast()` (it uses `announceHolder()` directly);
 *   the guard is a safety net.
 *
 * A third kind is excluded purely to preserve buffer capacity: SDK 0.3.206
 * added `command_lifecycle` frames — uuid-stamped queued/started/completed/
 * cancelled/discarded bookkeeping for the SDK's own internal async-message
 * queue. They're not in the SDK's public `.d.ts` yet, and Claudius has no
 * consumer for them (our queue UI — `QueueIndicator` — is driven by the
 * server-side `queued_messages` table, not the SDK's internal queue), so
 * replaying them on reload buys nothing. Left in the buffer they'd crowd out
 * real transcript history under the FIFO cap on sessions that queue heavily.
 * Still forwarded to live subscribers by the caller — exclusion here only
 * affects what a reload/reattach replays.
 *
 * Exported for unit testing — pure over one event, worth pinning down
 * separately from the Session lifecycle.
 */
/**
 * The SDK's own "can't reach the engine" rejections, as opposed to the
 * engine answering a control request with an error (a refusal). CC 2.1.314:
 * `setPermissionMode` only rolls back on a real refusal.
 */
export function isTransportClosedError(message: string): boolean {
  return /query closed before response|transport is not ready|transport closed|process exited|aborted/i.test(message);
}

export function shouldBufferEvent(event: ServerEvent): boolean {
  if (event.type === "queue:updated" || event.type === "holder_changed") return false;
  // `usage_snapshot` is also a SNAPSHOT (cumulative totals, not a log entry) —
  // replaying a stale one on reload would regress the /cost tiles before the
  // fresh per-subscriber emit in `subscribe()` repaints them, and buffering
  // one per turn would crowd real history out of the FIFO cap.
  if (event.type === "usage_snapshot") return false;
  // `prompt_settled` only matters to a tab that is live while the prompt
  // leaves the pending set. A reconnecting tab gets the authoritative pending
  // set from `subscribe()`'s re-emit, so replaying settles would only burn
  // buffer capacity.
  if (event.type === "prompt_settled") return false;
  // `effort_applied` is a snapshot of the current applied effort. `subscribe()`
  // re-emits the latest value per subscriber, so buffered stale copies would
  // only take up buffer space.
  if (event.type === "effort_applied") return false;
  if (event.type === "sdk" && (event.message as { type?: string })?.type === "command_lifecycle") {
    return false;
  }
  return true;
}

/**
 * Assemble the post-replay `session_snapshot`, or `null` when there's nothing
 * worth rehydrating.
 *
 * Every field here is state that lives UPSTREAM of the tail-replay window and
 * therefore can't be recovered from the buffer: the todo list may have been
 * set hundreds of turns ago, the last user prompt is routinely buried under a
 * long tool chain, and `system:init` is broadcast once at session start.
 * Whenever a new field joins that category it belongs here — and the gate
 * below has to grow with it, which is the part that's easy to forget: adding
 * a field but not its clause means the snapshot silently doesn't fire for a
 * session that has ONLY that field.
 *
 * Exported for unit testing — the assembly is pure and worth pinning down
 * separately from the Session lifecycle, in the same spirit as
 * {@link computeReplayWindow} and {@link shouldBufferEvent}.
 */
export function buildSessionSnapshot(parts: {
  todos?: unknown[];
  todosStale?: boolean;
  lastUserPrompt?: SessionSnapshotEvent["lastUserPrompt"];
  init?: SessionSnapshotEvent["init"];
}): SessionSnapshotEvent | null {
  // `todos` is checked for PRESENCE, not truthiness: an empty array is a
  // meaningful payload (the list was explicitly cleared) and painting it is
  // what overrides the list the client rebuilt from replayed TodoWrites.
  const hasTodos = parts.todos !== undefined;
  if (!hasTodos && !parts.lastUserPrompt && !parts.init) return null;
  return {
    type: "session_snapshot",
    ...(hasTodos ? { todos: parts.todos ?? [], todosStale: parts.todosStale ?? false } : {}),
    ...(parts.lastUserPrompt ? { lastUserPrompt: parts.lastUserPrompt } : {}),
    ...(parts.init ? { init: parts.init } : {}),
  };
}

export function computeReplayWindow(
  buffer: ReadonlyArray<ServerEvent>,
  tail: number | undefined,
): { startIdx: number; hasMoreAbove: boolean } {
  if (typeof tail !== "number" || tail <= 0) {
    return { startIdx: 0, hasMoreAbove: false };
  }
  const turnIdx: number[] = [];
  let latestUserTurnIdx = -1;
  let latestUserTurnSortKey: { at: number; idx: number } | null = null;
  for (let i = 0; i < buffer.length; i++) {
    const ev = buffer[i];
    if (ev.type !== "sdk") continue;
    const m = ev.message as {
      type?: string;
      parent_tool_use_id?: string | null;
      message?: { content?: unknown };
    };
    if (m.type !== "assistant" && m.type !== "user") continue;
    if (m.parent_tool_use_id) continue;
    // The `tail` budget counts CONVERSATIONAL turns, not raw SDK messages.
    // Tool round-trips in Claude Code emit a `user`-role SDK message whose
    // content is a `tool_result` block (plus `<task-notification>`, the
    // post-compact summary, CLI plumbing — all user-shaped bookkeeping the
    // user never typed). A single agentic turn produces dozens of these, so
    // counting them as turns exhausted `tail=20` almost immediately and the
    // window opened deep inside a tool chain — on an assistant/tool turn
    // rather than the prompt ("started on an agent" on reattach). Skip any
    // user record that isn't an anchorable prompt so the budget reflects
    // real back-and-forth. Assistant turns always count.
    const isUserPrompt = m.type === "user" && isAnchorableUserPrompt(m.message?.content);
    if (m.type === "user" && !isUserPrompt) continue;
    turnIdx.push(i);
    // Anchor the window on a real user prompt — `isAnchorableUserPrompt`
    // accepts text prompts AND image-only pastes (genuine input that
    // `isRealUserPrompt` rejects because it carries no prose), while still
    // rejecting the bookkeeping records filtered out above.
    if (isUserPrompt) {
      const at =
        typeof ev.at === "number" && Number.isFinite(ev.at)
          ? ev.at
          : -Infinity;
      if (
        !latestUserTurnSortKey ||
        at > latestUserTurnSortKey.at ||
        (at === latestUserTurnSortKey.at && i > latestUserTurnSortKey.idx)
      ) {
        latestUserTurnIdx = i;
        latestUserTurnSortKey = { at, idx: i };
      }
    }
  }
  const skip = Math.max(0, turnIdx.length - tail);
  if (skip === 0) {
    return { startIdx: 0, hasMoreAbove: false };
  }
  let startIdx = turnIdx[skip];
  // Anchor on the most recent user turn even when it sits before the
  // naive tail window — refresh/reattach on long sessions should land
  // with what was asked still in view, not at the bottom of a tool spew.
  if (latestUserTurnIdx >= 0 && latestUserTurnIdx < startIdx) {
    startIdx = latestUserTurnIdx;
  }
  return { startIdx, hasMoreAbove: startIdx > 0 };
}

/**
 * CC 2.1.301 — locate the on-disk JSONL a resumed session `id` replays from,
 * for the compaction row's "earlier messages are saved in …" line. Checks the
 * cwd's own project dir first (the ordinary resume), then every other project
 * dir under `projectsBase` — a `/fork` resumed in its git worktree keeps its
 * JSONL under the SOURCE project's dir, so `projectRoot(cwd)` alone names a
 * file that doesn't exist. Returns the absolute path, or undefined when no
 * candidate exists (the row then shows nothing rather than a wrong path).
 *
 * Exported for unit testing; `projectsBase` is injectable for the same reason.
 */
export async function findResumedTranscriptPath(
  id: string,
  cwd: string,
  projectsBase: string = pathJoin(homedir(), ".claude", "projects"),
): Promise<string | undefined> {
  if (!/^[\w-]+$/.test(id)) return undefined;
  const base = pathResolve(projectsBase);
  const own = encodeProjectDir(cwd);
  const ownFile = pathResolve(base, own, `${id}.jsonl`);
  if (ownFile.startsWith(base + pathSep)) {
    try {
      if ((await fsp.stat(ownFile)).isFile()) return ownFile;
    } catch {
      // not here — scan the other project dirs below
    }
  }
  let dirs: string[];
  try {
    dirs = (await fsp.readdir(base, { withFileTypes: true }))
      .filter((d) => d.isDirectory() && d.name !== own)
      .map((d) => d.name);
  } catch {
    return undefined;
  }
  for (const dir of dirs) {
    const file = pathResolve(base, dir, `${id}.jsonl`);
    if (!file.startsWith(base + pathSep)) continue;
    try {
      if ((await fsp.stat(file)).isFile()) return file;
    } catch {
      // keep looking
    }
  }
  return undefined;
}

const ZERO_SESSION_USAGE: SessionUsageTotals = {
  totalCostUsd: 0,
  numTurns: 0,
  durationMs: 0,
  durationApiMs: 0,
  inputTokens: 0,
  outputTokens: 0,
  cacheReadInputTokens: 0,
  cacheCreationInputTokens: 0,
};

export function zeroSessionUsage(): SessionUsageTotals {
  return { ...ZERO_SESSION_USAGE };
}

/**
 * Per-model `ModelUsage` fields that accumulate across SDK processes. The
 * rest (contextWindow, maxOutputTokens, canonicalModel, provider, …) are
 * descriptive — the latest observation wins.
 */
const ADDITIVE_MODEL_USAGE_FIELDS = new Set([
  "inputTokens",
  "outputTokens",
  // SDK 0.3.257 — `thinkingTokens` is a subset already counted inside
  // `outputTokens`; accumulate it the same way so a resumed session's
  // per-model breakdown doesn't regress to last-write-wins for it.
  "thinkingTokens",
  "cacheReadInputTokens",
  "cacheCreationInputTokens",
  // SDK 0.3.311 — the 5m / 1h split of `cacheCreationInputTokens` (both
  // already counted inside it). Optional; accumulate like the parent so a
  // resumed session's per-model breakdown doesn't go last-write-wins.
  "cacheCreationEphemeral5mInputTokens",
  "cacheCreationEphemeral1hInputTokens",
  "webSearchRequests",
  "costUSD",
]);

/** Merge two per-model breakdowns, adding token/cost counters per model. */
export function mergeModelUsage(
  base: Record<string, unknown> | undefined,
  next: Record<string, unknown> | undefined,
): Record<string, unknown> | undefined {
  if (!base) return next;
  if (!next) return base;
  const out: Record<string, unknown> = { ...base };
  for (const [model, rawNext] of Object.entries(next)) {
    const prev = out[model];
    if (!prev || typeof prev !== "object" || !rawNext || typeof rawNext !== "object") {
      out[model] = rawNext;
      continue;
    }
    const merged: Record<string, unknown> = { ...(prev as Record<string, unknown>) };
    for (const [field, value] of Object.entries(rawNext as Record<string, unknown>)) {
      const before = merged[field];
      merged[field] =
        ADDITIVE_MODEL_USAGE_FIELDS.has(field) &&
        typeof value === "number" &&
        typeof before === "number"
          ? before + value
          : value;
    }
    out[model] = merged;
  }
  return out;
}

const ZERO_SDK_CUMULATIVE: SdkCumulativeUsage = { totalCostUsd: 0, durationApiMs: 0 };

export function zeroSdkCumulativeUsage(): SdkCumulativeUsage {
  return { ...ZERO_SDK_CUMULATIVE };
}

/**
 * Per-model counter growth from `prev` to `cur` (both SDK `ModelUsage`
 * maps). A counter that shrank restarted, so its whole current value is new;
 * descriptive fields (contextWindow, provider, …) are carried from `cur`.
 */
function modelUsageDelta(
  cur: Record<string, unknown>,
  prev: Record<string, unknown> | undefined,
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [model, rawCur] of Object.entries(cur)) {
    if (!rawCur || typeof rawCur !== "object" || Array.isArray(rawCur)) continue;
    const before = prev?.[model];
    const prevEntry =
      before && typeof before === "object" && !Array.isArray(before)
        ? (before as Record<string, unknown>)
        : undefined;
    const entry: Record<string, unknown> = {};
    for (const [field, value] of Object.entries(rawCur as Record<string, unknown>)) {
      const was = prevEntry?.[field];
      entry[field] =
        ADDITIVE_MODEL_USAGE_FIELDS.has(field) &&
        typeof value === "number" &&
        typeof was === "number" &&
        value >= was
          ? value - was
          : value;
    }
    out[model] = entry;
  }
  return out;
}

/**
 * Fold one SDK `result` message into the session's durable usage totals.
 *
 * SEMANTICS (read off the CLI's result builder, SDK 0.3.310, and confirmed
 * against a real 1.5-day session whose old fold over-reported cost ~17×):
 * the fields on a `result` are NOT all the same kind.
 *
 * - PER-TURN (summed across results): `num_turns` — "counts model
 *   round-trips within one turn" — and `duration_ms` (turn wall time).
 * - PROCESS-CUMULATIVE (we add only the growth since the last result):
 *   `total_cost_usd`, `modelUsage` (covers Task subagents, Workflow agents,
 *   compaction — "the correct field for token/cost accounting") and
 *   `duration_api_ms`. A resumed/forked CLI restores these from the
 *   transcript's LAST `cost-state` checkpoint — which is only written on a
 *   graceful exit, so it is often stale (a reaped/killed CLI never writes
 *   one, and a short-lived side process can write a $0 one). The caller
 *   seeds `last` with that same checkpoint so the first result's restored
 *   history isn't counted twice.
 *
 * Wrinkles:
 * - A mid-session `/clear` resets the cumulative counters. Detected as a
 *   DECREASE in `total_cost_usd` only — never `num_turns`, which drops on
 *   every turn that's shorter than the previous one (the old fold read that
 *   as a reset and re-banked the whole running total each time). On a reset
 *   the result's entire cumulative value is new spend. This also covers a
 *   first result that reports LESS than the checkpoint the caller seeded
 *   (the CLI didn't restore it), where counting from zero is right.
 * - Crash / startup-error results "may carry zeroed values", and (SDK
 *   0.3.274) queued background-task completions that shared one model call
 *   carry `num_turns: 0` with no cost/modelUsage. Both are IGNORED — reading
 *   a zeroed frame as a reset would double-count the next real result.
 * - Without `modelUsage`, the per-turn main-loop `usage` is added as-is
 *   (best-effort: misses subagent tokens).
 *
 * Pure over (totals, last, message) — returns the next pair, or `null` when
 * the message contributes nothing. Exported for unit testing.
 */
export function foldResultIntoSessionUsage(
  totals: SessionUsageTotals,
  last: SdkCumulativeUsage,
  message: unknown,
): { totals: SessionUsageTotals; last: SdkCumulativeUsage } | null {
  const r = message as {
    total_cost_usd?: unknown;
    num_turns?: unknown;
    duration_ms?: unknown;
    duration_api_ms?: unknown;
    usage?: {
      input_tokens?: unknown;
      output_tokens?: unknown;
      cache_read_input_tokens?: unknown;
      cache_creation_input_tokens?: unknown;
    };
    modelUsage?: unknown;
  };
  const num = (v: unknown): number =>
    typeof v === "number" && Number.isFinite(v) && v > 0 ? v : 0;
  const cost = num(r.total_cost_usd);
  const turns = num(r.num_turns);
  const durationMs = num(r.duration_ms);
  const durationApiMs = num(r.duration_api_ms);
  const modelUsage =
    r.modelUsage &&
    typeof r.modelUsage === "object" &&
    !Array.isArray(r.modelUsage) &&
    Object.keys(r.modelUsage).length > 0
      ? (r.modelUsage as Record<string, unknown>)
      : undefined;

  // Zeroed crash/startup frame or an empty queued-completion frame (nonzero
  // duration_ms allowed — see above). No authoritative usage either way.
  if (cost === 0 && turns === 0 && !modelUsage) return null;

  const prev = cost < last.totalCostUsd - 1e-9 ? ZERO_SDK_CUMULATIVE : last;
  const costDelta = Math.max(0, cost - prev.totalCostUsd);
  const apiDelta =
    durationApiMs >= prev.durationApiMs ? durationApiMs - prev.durationApiMs : durationApiMs;

  let inputTokens = 0;
  let outputTokens = 0;
  let cacheReadInputTokens = 0;
  let cacheCreationInputTokens = 0;
  let deltaModelUsage: Record<string, unknown> | undefined;
  if (modelUsage) {
    deltaModelUsage = modelUsageDelta(modelUsage, prev.modelUsage);
    for (const entry of Object.values(deltaModelUsage)) {
      const m = entry as Record<string, unknown>;
      inputTokens += num(m.inputTokens);
      outputTokens += num(m.outputTokens);
      cacheReadInputTokens += num(m.cacheReadInputTokens);
      cacheCreationInputTokens += num(m.cacheCreationInputTokens);
    }
  } else if (r.usage && typeof r.usage === "object") {
    inputTokens = num(r.usage.input_tokens);
    outputTokens = num(r.usage.output_tokens);
    cacheReadInputTokens = num(r.usage.cache_read_input_tokens);
    cacheCreationInputTokens = num(r.usage.cache_creation_input_tokens);
  }

  const mergedModelUsage = mergeModelUsage(totals.modelUsage, deltaModelUsage);
  return {
    totals: {
      totalCostUsd: totals.totalCostUsd + costDelta,
      numTurns: totals.numTurns + turns,
      durationMs: totals.durationMs + durationMs,
      durationApiMs: totals.durationApiMs + apiDelta,
      inputTokens: totals.inputTokens + inputTokens,
      outputTokens: totals.outputTokens + outputTokens,
      cacheReadInputTokens: totals.cacheReadInputTokens + cacheReadInputTokens,
      cacheCreationInputTokens: totals.cacheCreationInputTokens + cacheCreationInputTokens,
      ...(mergedModelUsage ? { modelUsage: mergedModelUsage } : {}),
    },
    last: {
      totalCostUsd: cost,
      durationApiMs,
      ...((modelUsage ?? prev.modelUsage) ? { modelUsage: modelUsage ?? prev.modelUsage } : {}),
    },
  };
}

/**
 * Reorder `sdk` events in a replay slice into chronological order by their
 * `at` epoch ms. Non-sdk events (ready, session_title, mode_changed, etc.)
 * stay anchored at their original buffer index so control-plane ordering
 * isn't perturbed. Stable on tied `at` values — original index breaks ties
 * so multiple splits of one assistant message keep their emission order.
 * Events with no `at` are treated as 0 (so they fall to the start), which
 * is fine because every disk-replay and live broadcast path stamps `at`.
 *
 * Returns the same reference when no reordering would happen so subscribers
 * that read from the buffer don't pay needlessly.
 *
 * Exported for unit testing.
 */
export function orderSdkEventsChronologically(
  events: ReadonlyArray<ServerEvent>,
): ServerEvent[] {
  if (events.length <= 1) return events.slice();
  const sdkPositions: number[] = [];
  for (let i = 0; i < events.length; i++) {
    if (events[i].type === "sdk") sdkPositions.push(i);
  }
  if (sdkPositions.length <= 1) return events.slice();
  const sdkSorted = sdkPositions.slice().sort((a, b) => {
    const at_a = (events[a] as { at?: number }).at ?? 0;
    const at_b = (events[b] as { at?: number }).at ?? 0;
    if (at_a !== at_b) return at_a - at_b;
    return a - b;
  });
  let changed = false;
  for (let i = 0; i < sdkPositions.length; i++) {
    if (sdkSorted[i] !== sdkPositions[i]) {
      changed = true;
      break;
    }
  }
  if (!changed) return events.slice();
  const out = events.slice();
  for (let i = 0; i < sdkPositions.length; i++) {
    out[sdkPositions[i]] = events[sdkSorted[i]];
  }
  return out;
}

/**
 * Pick the events a newly-attached subscriber should replay: order the
 * buffer chronologically FIRST, then cut the tail window from that order.
 *
 * The buffer is appended in broadcast order, which is normally chronological
 * — but `resyncFromDisk` appends disk records the buffer is missing (their
 * live copies were trimmed by the FIFO cap, or never had a matching uuid —
 * e.g. a peer message delivered mid-turn exists only as the JSONL's
 * `queued_command` record) at the END, carrying their original, older `at`.
 * Cutting the window by buffer index and sorting afterwards (what
 * `subscribe()` used to do) then left a hole: the anchor user prompt could be
 * one of those late-appended old records, so every newer event that had been
 * appended BEFORE it fell outside the slice even though it was newer than
 * everything around it. On a real session that silently dropped a 124-event
 * block — including a cross-session peer message — from every tab switch,
 * and "load older" can't recover it because it pages from before the
 * replayed head, which is already older than the hole.
 *
 * Windowing the chronological order guarantees the replay is contiguous in
 * time: every sdk event at or after the window's first event is included.
 * Non-sdk events keep their buffer slots (see
 * `orderSdkEventsChronologically`), exactly as before.
 *
 * Exported for unit testing.
 */
export function selectReplayWindow(
  buffer: ReadonlyArray<ServerEvent>,
  tail: number | undefined,
): { events: ServerEvent[]; startIdx: number; hasMoreAbove: boolean } {
  const ordered = orderSdkEventsChronologically(buffer);
  const { startIdx, hasMoreAbove } = computeReplayWindow(ordered, tail);
  return { events: startIdx === 0 ? ordered : ordered.slice(startIdx), startIdx, hasMoreAbove };
}

/**
 * Gate for the noisy `[sess-load]` logs around session start / subscribe /
 * resync. Enabled via `CLAUDIUS_DEBUG_SESSIONS=1` so we can ask a user
 * who's hitting the "old session is empty until I refresh" bug to set
 * the env var, repro, and send the server stdout. Hot-path-safe — a
 * single env-var read on the boolean coercion.
 */
function sessLoadDebug(): boolean {
  return !!process.env.CLAUDIUS_DEBUG_SESSIONS;
}

/**
 * Resolve the freshest session title from the *trusted* sources only.
 *
 * Precedence:
 *   1. `local`      — our DB row, set explicitly via `setSessionTitle`.
 *                     The user typed it in Claudius and we own this storage.
 *   2. `info.customTitle` — the SDK's persisted title (TUI `/rename`, or
 *                     the SDK's auto-derived `aiTitle` — it folds aiTitle
 *                     into the returned `customTitle` field).
 *   3. `null`       — caller leaves `this.title` empty and the UI falls
 *                     back to the id-prefix label (`tabLabelFor`).
 *
 * We deliberately do NOT fall back to `info.summary`. The SDK computes
 * that field as `customTitle || aiTitle || lastPrompt || summaryHint ||
 * firstPrompt`, so whenever neither customTitle nor aiTitle is set, the
 * "title" we'd surface is the user's latest (or first) prompt text. The
 * user reported this multiple times — they don't want a prompt sentence
 * masquerading as a session name. If the user wants a label they use
 * /rename, otherwise the id-prefix is the correct affordance.
 *
 * Exported for unit testing.
 *
 * @param local  Title from the per-project SQLite index, or null.
 * @param info   SDK session info (`customTitle`), or null. The `summary`
 *               field is accepted on the input type for forward-compat
 *               but intentionally not read.
 * @returns      The title to surface, or null when there's no trusted
 *               source. Caller treats null as "leave `this.title` alone
 *               and let the UI render the id prefix".
 */
export function resolveSessionTitle(opts: {
  local: string | null | undefined;
  info: { customTitle?: string | null; summary?: string | null } | null | undefined;
}): string | null {
  const localTrim = opts.local?.trim();
  if (localTrim) return localTrim;
  const customTrim = opts.info?.customTitle?.trim();
  if (customTrim) return customTrim;
  return null;
}

export class Session {
  readonly id: string;
  readonly cwd: string;
  /**
   * Epoch ms when this Session object was constructed. Used to generate
   * a readable fallback label ("Jun 30 at 2:15 PM") in the tab strip for
   * sessions that have no user-set or SDK-derived title yet. Kept in
   * memory only — NOT persisted as a DB title, so it never clobbers the
   * SDK's aiTitle once one is available.
   */
  readonly createdAt: number;
  /**
   * Account profile this session is spawned under (account-switcher,
   * see `lib/server/accounts-store.ts`). Resolved in `start()` by
   * `resolveAccountProfile()` — the session's *pinned* profile when it
   * has one, else the currently-active profile — then frozen, because
   * switching the global active pointer mid-session must NOT change the
   * auth a running query is using (the SDK reads env once, at `query()`
   * construction). Null = no profile configured; the SDK inherits the
   * ambient environment (pre-account-switcher behavior).
   */
  accountProfileId: string | null = null;
  /**
   * Display label of `accountProfileId` ("Personal Max", …), captured at
   * start alongside the id so the StatusLine can name the account without
   * the client having to join against `/api/accounts`. Null when no
   * profile is configured.
   */
  accountProfileLabel: string | null = null;
  /**
   * The globally-active profile at the moment this session (re)started,
   * when it differs from `accountProfileId`. Non-null means "this session
   * is pinned to an account that is no longer the default" — the state the
   * StatusLine badge warns about, and the target of the one-click
   * `moveToActiveAccount()` escape hatch.
   *
   * Null in the common case (session is on the active account), so the
   * badge stays quiet unless there's genuinely something to say.
   */
  accountDriftFromActive: { id: string; label: string } | null = null;
  /**
   * Per-session fire-once flag for account-switcher auto-rotation.
   * When the SDK emits the rate-limit-hit assistant message we want
   * to rotate the active profile ONCE — re-firing every time the
   * client re-asks (which produces the same assistant message via
   * replay) would clobber the rotation back through every configured
   * account. Reset only on session end / start, never mid-life.
   */
  private accountAutoRotated = false;
  /**
   * Active model id. Mutable — `setModel` flips it mid-session and the
   * picker UI relies on this being the source-of-truth so the next
   * `start()` (e.g. on resume) uses the latest pick.
   */
  model?: string;
  /**
   * Model id the SDK *actually* resolved for this session, as reported by
   * its `system:init` message. Distinct from `model` above: `model` is the
   * user's explicit pick (undefined = "inherit the machine default"), and
   * we deliberately never seed it from init so a resume doesn't silently
   * pin the inherited default. But the StatusLine still needs to show
   * *something* for a default-model session, and the init message that
   * carries it sits at buffer index ~1 — sliced off the replay window on
   * any tail-truncated reattach. `subscribe()` echoes `model ?? sdkModel`
   * so the pill survives reload/tab-switch on long sessions.
   */
  private sdkModel?: string;
  /**
   * The effort the session will actually send on its next request, as last
   * reported by the SDK's `get_settings` (`applied.effort`). `undefined` = not
   * read yet (or the CLI doesn't answer `get_settings`); `null` = no effort
   * parameter. Cached so `subscribe()` can re-emit it as `effort_applied`.
   * See `refreshAppliedEffort()`.
   */
  private appliedEffort: EffortTier | null | undefined = undefined;
  /**
   * Bumped by every `refreshAppliedEffort()` call so an older, slower
   * `get_settings` response can't overwrite a newer one (e.g. two quick
   * picker clicks).
   */
  private appliedEffortSeq = 0;
  /**
   * Init-derived chrome (slash commands, subagents, skills, cwd) cached for
   * `subscribe()` to re-emit on the `session_snapshot`.
   *
   * Exact same shape of problem as `sdkModel` above, and fixed the same way:
   * `system:init` is broadcast once at session start, lands at buffer index
   * ~1, and is sliced off the replay window for any session with more turns
   * than `tail`. `ready` / `mode_changed` / `model_changed` already get an
   * explicit echo in `subscribe()`; without this one, reconnecting or
   * tab-switching into a long session leaves the client with an empty
   * slash-command picker, no subagent list and no cwd — state the session
   * itself still holds perfectly well.
   *
   * Re-emitted as inert data rather than by replaying the raw init event:
   * the client's init branch also appends a "Session ready" transcript pill
   * and resets the background-task gate, neither of which should fire again
   * on a reconnect.
   */
  private latestInitSnapshot?: {
    slashCommands: string[];
    agents: string[];
    skills: string[];
    cwd?: string;
  };
  /**
   * SDK 0.3.283 — the `plugin_errors` the SDK reported on the most recent
   * `system:init`: plugins that failed to load (or lost a component) this
   * session. Captured here rather than in `latestInitSnapshot` because the
   * only consumer is the Plugins page over REST (`GET /api/plugins`), not the
   * chat init-chrome replay. A re-emitted init (resume / reconnect) overwrites
   * it — the newest frame wins, matching the SDK's documented semantics.
   */
  private pluginLoadErrors: PluginLoadError[] = [];
  /**
   * SDK 0.3.312 — whether the latest `system:init` listed the
   * `ask_user_question_unanswered_v1` capability, i.e. the CLI accepts
   * `annotations[q].unanswered` on AskUserQuestion answers. Newest init wins.
   */
  private askUnansweredSupported = false;
  /**
   * Main-thread agent name (SDK Options.agent). When set, the SDK applies the
   * agent's system prompt, tool restrictions, and model to the main
   * conversation. Set at construction from the session-create request /
   * workspace default; the agent must exist (file under .claude/agents).
   *
   * Mutable — `setAgent` flips it mid-session via `applyFlagSettings` and the
   * updated value persists to the recovery snapshot so a reap→resume carries
   * the switch forward (same semantics as `model`).
   */
  agent?: string;
  /**
   * Effective advisor model — what the SDK will escalate to mid-turn for
   * stronger judgment. Tracked here so the client can be honestly informed
   * of the current value at any point in the session lifetime (the SDK's
   * `system:init` message does NOT carry advisorModel, so we can't rely on
   * the existing init plumbing the way `model` / `permissionMode` do).
   *
   * Initialized in `start()` from `userSettings.advisorModel` (the value
   * we also forward into the inline `settings` option at session start),
   * and updated in `setAdvisorModel` so picker-driven mid-session changes
   * are reflected here. The /api/sessions/[id]/advisor GET handler reads
   * this field so the client can prime its optimistic mirror on bind.
   *
   * Undefined = no advisor in effect (neither per-session nor settings.json).
   */
  advisorModel?: string;
  /**
   * Hard spend cap (USD) for this session — SDK Options.maxBudgetUsd. The SDK
   * stops the turn with an `error_max_budget_usd` result once exceeded. Set at
   * construction from the create request / workspace default; undefined = no cap.
   */
  readonly maxBudgetUsd?: number;
  /**
   * CC 2.1.212 parity: session-wide WebSearch-call / subagent-spawn caps
   * (`Limits.maxWebSearches` / `Limits.maxSubagents`), reimplemented as a
   * per-cwd Limits setting instead of upstream's env vars — see
   * `lib/server/limits-store.ts`. Loaded once in `start()`; a session
   * started before a settings change keeps the value it started with,
   * mirroring `maxBudgetUsd`'s creation-time-only semantics.
   */
  private toolBudgetLimits: Limits = {};
  /** CC 2.1.331 — managed `allowManagedPermissionRulesOnly`, read at start(). */
  private managedRulesOnly = false;
  /** Running per-session counts checked against `toolBudgetLimits`. Reset is
   * implicit: `/clear` starts a brand-new Session instance. */
  private toolBudgetUsed = { webSearches: 0, subagents: 0 };
  /**
   * Soft token budget the model paces against (Options.taskBudget.total).
   * Advisory — the model is told its remaining budget but isn't force-stopped.
   * Undefined/0 ⇒ no hint.
   */
  readonly taskBudgetTokens?: number;
  /**
   * Hard cap on agentic turns (Options.maxTurns). The query stops at the cap.
   * Undefined/0 ⇒ no turn cap.
   */
  readonly maxTurns?: number;
  /**
   * Fallback model id — SDK Options.fallbackModel. The SDK switches to this
   * when the primary model is unavailable / errors. Undefined = no fallback.
   */
  readonly fallbackModel?: string;
  /**
   * Run shell commands in a sandbox — when true, the Options.sandbox config
   * forwarded to the SDK enables sandboxing with autoAllowBashIfSandboxed and
   * failIfUnavailable: false (graceful macOS degradation).
   */
  readonly sandboxEnabled?: boolean;
  /**
   * Skip filesystem isolation while keeping network egress control — when
   * true (and sandboxEnabled is also true), forwarded as
   * Options.sandbox.filesystem.disabled alongside sandbox.enabled: true.
   */
  readonly sandboxFilesystemDisabled?: boolean;
  /**
   * CC 2.1.219 — sandbox network egress allow-list, forwarded as
   * `Options.sandbox.network.{allowedDomains,strictAllowlist}`. Only meaningful
   * when `sandboxEnabled` is true. `strictAllowlist` makes `allowedDomains`
   * exhaustive (deny everything else) instead of additive.
   */
  readonly sandboxNetworkAllowedDomains?: string[];
  readonly sandboxNetworkStrictAllowlist?: boolean;
  /** CC 2.1.341 — forwarded as `Options.sandbox.credentials.preset: "none"` under an enabled sandbox. */
  readonly sandboxAllowSavedLogins?: boolean;
  /** SDK 0.3.346 — forwarded as `Options.sandbox.allowNewRepositories` (macOS: git clone/init under the cwd). */
  readonly sandboxAllowNewRepositories?: boolean;
  /**
   * Enable the 1M-token context window beta — when true the Options.betas
   * array carries `context-1m-2025-08-07`. Only meaningful for Sonnet 4/4.5;
   * newer models (Fable, Opus 4.6+, Sonnet 4.6+/5) include a 1M window by
   * default, so the beta is a no-op for them. Off by default.
   */
  readonly enable1mContext?: boolean;
  /**
   * Persist this session to disk (Options.persistSession). Undefined/true ⇒
   * persisted (SDK default). Only `false` is forwarded, making the session
   * ephemeral (not saved, not resumable).
   */
  readonly persistSession?: boolean;
  /**
   * Additional absolute directories the agent may access beyond cwd
   * (Options.additionalDirectories). Empty/undefined ⇒ cwd only.
   */
  readonly additionalDirectories?: string[];
  /**
   * Extra instructions appended to the default Claude Code system prompt
   * (Options.systemPrompt preset + append). Undefined/empty ⇒ unmodified preset.
   */
  readonly systemPromptAppend?: string;
  /**
   * Custom plan-mode workflow body (Options.planModeInstructions). Applies when
   * the session is in plan mode. Undefined/empty ⇒ the default plan workflow.
   */
  readonly planModeInstructions?: string;
  /**
   * Restricted mode (Claude Code 2.1.248 `--restricted`). When true the query
   * is built with `disallowedTools` covering the command/code-execution tools
   * (`Bash`, `BashOutput`, `KillBash`) and `WebFetch`, and `bypassPermissions`
   * is refused — both an initial bypass request and any later
   * `setPermissionMode("bypassPermissions")` are coerced to `default`. File
   * tools stay confined to cwd (unchanged). Undefined/false ⇒ unrestricted.
   */
  readonly restrictedMode?: boolean;
  readonly resumeFrom?: string;
  readonly resumeAt?: string;
  /**
   * Human-readable display title. Resolved by `resolveSessionTitle`:
   *   1. Our DB row (set via `setSessionTitle` on user rename)
   *   2. The SDK's `customTitle` (TUI rename / auto-derived `aiTitle`)
   *   3. As a *first-time-only* fallback when the title is still empty,
   *      the SDK's `summary` field — never used to overwrite an existing
   *      title, because `summary` falls back to the last user prompt.
   */
  title?: string;
  private permissionMode: PermissionMode;
  /**
   * Bumped on every `permissionMode` write after construction, so a refused
   * `setPermissionMode` only rolls back if nothing wrote the mode during its
   * await (CC 2.1.314).
   */
  private permissionModeSeq = 0;
  /** Serializes `setPermissionMode` calls (CC 2.1.314, see there). */
  private permissionModeChain: Promise<unknown> = Promise.resolve();
  /**
   * CC 2.1.309 — a title set via `rename()` whose SDK `renameSession` failed
   * (no JSONL yet). Re-sent at the next turn boundary so the CLI and other
   * sessions see the user's name instead of a generated one.
   */
  private pendingTitleMirror: string | null = null;
  /**
   * CC 2.1.348 parity — "Fixed a session rename … sometimes reverting to the
   * old name". Bumped when a rename starts and again when it lands, so an
   * async title lookup (`sendFreshTitle` on every subscribe, the start-up
   * load) that began before the rename finished can tell its result is stale
   * and doesn't overwrite — and re-broadcast — the old name.
   */
  private titleSeq = 0;

  private inputQueue = new AsyncQueue<SDKUserMessage>();
  private query: Query | null = null;
  private abortController = new AbortController();

  private buffer: ServerEvent[] = [];
  private bufferTrimmed = false;
  /**
   * CC 2.1.301 — the resumed transcript's JSONL, as found on disk by
   * {@link findResumedTranscriptPath} during `start()`. Undefined for fresh
   * sessions and when no candidate file exists. See `resumedTranscriptPath`.
   */
  private resumedTranscriptFile: string | undefined;
  /**
   * CC 2.1.327 — the "earlier messages couldn't be loaded" line `start()`
   * placed above the replayed history, when the resumed JSONL is cut. See
   * `resumeGapNotice`.
   */
  private resumeGap: { uuid: string; content: string } | undefined;
  private subscribers = new Set<Subscriber>();
  /** Set by `end()` when the SDK process had already died on its own — see `isDead`. */
  private diedOnItsOwn = false;
  /** Set on the first live (not replayed) `system:init` — see `cameUpLive`. */
  private sawLiveInit = false;
  /** `controller.close()` hooks for the attached SSE streams — see `closeStreams`. */
  private streamClosers = new Set<() => void>();
  private subscriberCountListeners = new Set<(count: number) => void>();
  /**
   * tabId of the SSE client that currently holds write access.
   * The first client to subscribe with a tabId claims the holder slot;
   * subsequent clients are notified via `holder_changed` and render read-only.
   * Cleared when the holder's SSE stream disconnects.
   * `null` = no holder (session has no live subscriber with a tabId).
   */
  private holderId: string | null = null;
  private pendingPermissions = new Map<string, PendingPermission>();
  /**
   * CC 2.1.323 — tool-use ids the user denied from the permission card,
   * waiting for their error tool_result so it can be re-stamped
   * `user-rejected` ("Not run · rejected"). See `stampUserRejectedToolResults`.
   */
  private userRejectedToolUseIds = new Set<string>();
  private pendingAskQuestions = new Map<string, PendingAskQuestion>();
  /**
   * MCP elicitations (SDK `Options.onElicitation`) waiting on the user — form
   * input or a URL to open (sign-in). Without an `onElicitation` handler the
   * SDK declines every elicitation automatically, which since Claude Code
   * 2.1.287 includes URL sign-in prompts from 2025-11-25 servers.
   */
  private pendingElicitations = new Map<string, PendingElicitation>();
  private pendingPlans = new Map<string, PendingPlan>();
  private done = false;
  // True once a real user prompt has been pushed in THIS process. Gates the
  // feedback-survey nudge so we never survey scheduled-loop / resumed /
  // automated sessions where the human never typed (mirrors the bus's
  // `lastUserInputAt` gate for idle notifications).
  private sawUserInput = false;
  /**
   * `accountInfo().apiProvider`, read once for the feedback nudge's
   * third-party gate (CC 2.1.319). `null` = asked and unknown.
   */
  private surveyApiProvider: string | null | undefined = undefined;
  // True between the user pushing input and the SDK emitting the matching
  // `result` event. Surfaced via `getStatus()` so the SessionTabs strip can
  // paint a "running" dot on non-active tabs whose live SSE isn't bound to
  // this client — without it the inactive tabs are forever "background".
  private turnInFlight = false;
  // Last `turn_status` value broadcast over SSE. `broadcastTurnStatusIfChanged`
  // compares `getStatus()` against this and emits only on transitions so we
  // don't flood the wire with redundant events (every pending-map mutation
  // calls into the helper).
  private lastBroadcastStatus: "running" | "idle" | "needs_input" | null = null;
  // Last backgrounded-task count broadcast alongside `turn_status`. Tracked
  // separately from `lastBroadcastStatus` so a change in background work (which
  // does NOT flip `getStatus()`) still re-emits `turn_status` and the header
  // can update its "Idle · N running" cue. `-1` = never broadcast yet.
  private lastBroadcastBackgroundCount = -1;
  /**
   * Frozen account-switcher env injected at session start (mirrors the
   * `env: envOverride` spread on the main `query()` Options). Cached so any
   * off-band query — today just `generateRecap` — runs under the SAME
   * credentials the conversation started with. Without this the recap would
   * inherit `process.env`, which authenticates with whatever the global
   * active-profile pointer happens to be when the recap fires (could be a
   * different account than the one the session is using).
   */
  private envOverride: { [envVar: string]: string | undefined } | null = null;

  /**
   * CC 2.1.316 parity — "Added CLAUDE_CODE_DISABLE_ULTRATHINK, which turns
   * the ultrathink keyword off". Resolved once per `start()` (so a restart or
   * resume re-reads it) from the env the engine is handed plus the settings
   * `env` blocks (`resolveUltrathinkDisabled`); when set, `sendInput` skips
   * the ultrathink reminder.
   *
   * Known limitation: the user layer is always Claudius's own user-scope
   * settings (`readSettings("user")`). Under an account profile the engine
   * runs with `CLAUDE_CONFIG_DIR` pointed at the profile's config dir, so it
   * reads ITS user settings instead — a variable set only in one of the two
   * user files can disagree with the engine until this follows that dir.
   */
  private ultrathinkDisabled = false;

  /**
   * Epoch ms of the last completed (or in-flight) recap firing. Backs the
   * multi-tab dedupe guard in `requestRecap`: when N tabs each regain focus
   * after a long blur they all POST to `/recap` within milliseconds, and
   * without this gate every one would spawn its own off-band query. The gate
   * is intentionally one-sided — we record the start, not the end, so a
   * slow generation still suppresses follow-up requests.
   */
  private lastRecapAt: number | null = null;
  /**
   * AbortController for an in-flight recap. Lets a fresh turn (`sendInput`)
   * cancel a stale recap mid-flight — a banner against a now-moving
   * conversation would be misleading.
   */
  private recapAbort: AbortController | null = null;

  // Watches `~/.claude/projects/<encoded-cwd>/` for changes to this
  // session's JSONL so external writers (`claude --resume <id>` in the
  // terminal) trigger a live resync instead of waiting for a refresh.
  private jsonlWatcher: FSWatcher | null = null;
  private jsonlResyncTimer: ReturnType<typeof setTimeout> | null = null;
  /**
   * Paths the model has Read this session. After every `compact_boundary`
   * message we replay them through `query.seedReadState(path, mtime)` so the
   * CLI's readFileState cache (which compaction strips) is repopulated and a
   * subsequent Edit doesn't fail "file not read yet" (B2.3).
   *
   * Accumulated across the session lifetime; seedReadState is idempotent for
   * the same path+mtime so reposting earlier reads after later compactions is
   * safe. We never remove entries — a file the model already touched stays in
   * the set even if it's later deleted on disk, because the re-seed pass
   * skips paths whose stat fails.
   */
  private recentReadPaths: Set<string> = new Set();
  // Set to true while resyncFromDisk is in flight, so a watch event that
  // arrives during the sync doesn't stack up redundant work.
  private jsonlResyncBusy = false;
  /**
   * Loops / wake-ups the agent has armed via the harness-provided
   * `CronCreate` and `ScheduleWakeup` tools. Mirrored from the SDK message
   * stream in `consume()` and exposed via `getScheduledLoops()` so the
   * `/schedule` page can show them across every open session (not just the
   * one the user is looking at).
   *
   * Map keyed by **stable loop id** — the cron id from CronCreate's result
   * (or, for wake-ups, the tool_use_id of the call). A separate pending
   * map keyed by tool_use_id lets us promote a CronCreate to the real id
   * once the result lands.
   *
   * Lives only as long as this Session object — when SessionManager
   * evicts us, the whole instance is GC'd and the loops vanish (which is
   * correct: the agent runtime dies with the session, so the crons it
   * armed die with it). No persistence layer.
   */
  private scheduledLoops = new Map<string, SessionLoop>();
  private pendingScheduledLoops = new Map<string, SessionLoop>();
  /** `ScheduleWakeup { stop: true }` tool_use ids already applied (replay dedup). */
  private appliedWakeupStops = new Set<string>();
  /** `CronDelete` tool_use ids awaiting their result (SDK 0.3.321 `endedLoopWakeup`). */
  private pendingCronDeletes = new Set<string>();
  /**
   * CC 2.1.330 — per transcript id, the `forkedFrom` of each line copied from
   * a fork's source session (`getSessionMessages` drops it). Read once: the
   * SDK's `forkSession` writes those lines only when it creates the file.
   */
  private forkLineage = new Map<string, Promise<Map<string, ForkedFrom>>>();
  /**
   * `tool_use_id`s of `ScheduleWakeup` ticks recorded into the `loop_ticks`
   * table this turn, awaiting the turn's `result` message so their token
   * usage can be attached (Claude Code 2.1.243 "Loops breakdown" parity —
   * see `trackScheduledLoops`'s `result` branch and `loop-ticks-db.ts`).
   * Cleared once consumed; normally holds at most one entry (a turn arms at
   * most one wake-up), kept as an array defensively.
   */
  private pendingLoopTickAttribution: string[] = [];

  /**
   * Set once `consume()` has seen the thinking-block replay 400 for this
   * query lifetime and scheduled an auto-recovery, so a single poisoned turn
   * (which the SDK may surface more than once) triggers at most one rebuild.
   * See `runThinkingReplayRecovery` and `thinking-replay-recovery.ts`.
   */
  private thinkingReplayRecoveryScheduled = false;

  /**
   * Count of consecutive 529 "Overloaded" signals observed from Opus during
   * `consume()` (synthetic assistant API-error messages, error_during_execution
   * result rows, or thrown errors in the catch block). Reset to 0 on any
   * `result` of `subtype: "success"`. When the counter trips the threshold
   * below we fire a one-shot `opus_overload_nudge` SSE event prompting the
   * user to switch to Sonnet via the model picker — distinct from the SDK's
   * automatic `fallbackModel` path which swaps silently. See
   * `opus-overload-detector.ts` for the signal definition.
   */
  private opusOverloadStreak = 0;
  /**
   * CC 2.1.299 parity — memo for the full (`skipBehaviors: false`) usage call,
   * which scans a week of local transcripts. Both the `/context` overlay's
   * skill doctor and the Cost overlay's "What's contributing" section read
   * its `behaviors` slice, so opening them back to back shares one scan.
   * Keyed on the query object so a restarted/resumed query never serves the
   * previous one's answer; a rejection clears it so failures aren't cached.
   */
  private fullUsageMemo: { query: object; at: number | null; promise: Promise<unknown> } | null = null;
  /** True once the threshold has fired this session — fire-once per session. */
  private opusOverloadNudgeFired = false;
  /**
   * Per-turn dedupe for the overload counter. A single failed overload turn
   * can emit BOTH a synthetic assistant "API Error: 529" message AND an
   * `error_during_execution` result row — counting both would trip the
   * threshold on the first hard overload instead of after repeated ones.
   * Flipped true on the first matching signal of a turn; cleared on the
   * next `result` message (which marks the turn boundary regardless of subtype).
   */
  private opusOverloadCountedThisTurn = false;

  /**
   * Fire-once gate for the long-context credits-required nudge (Claude Code
   * TUI parity). Trips when this session is running with the 1M-context beta
   * enabled and the SDK emits an assistant message tagged `billing_error` —
   * the dual-remediation banner ("/usage-credits" + "/model") then renders
   * client-side. Resets on session lifetime only: re-emission inside one
   * session would just re-pop a dismissed banner.
   */
  private longContextCreditsNudgeFired = false;

  /**
   * Fire-once gate for the authentication-failed nudge — mirrors the Claude
   * Code TUI "Please run /login" hint, scoped to Claudius's accounts UI
   * (`/usage#accounts`). Trips when the SDK emits an `authentication_failed`
   * structured tag OR a synthetic "API Error: 401 / Failed to authenticate"
   * assistant body. Banner is dismissible client-side; re-firing inside the
   * same session lifetime would just re-pop a dismissed banner, so we gate
   * once-per-session like the other one-shot nudges.
   */
  private authFailedNudgeFired = false;

  /**
   * Once-per-session-instance gate for the MCP needs-auth status check (CC
   * 2.1.193 parity). Trips on the first live (non-replayed) `system:init`
   * so a re-entrant `system:init` never re-checks within the same session.
   * This alone does NOT dedupe the notice across sessions — as of CC
   * 2.1.268 parity, cross-session "already announced this server" state is
   * persisted via `syncNeedsAuthNotifications()` (see
   * `mcp-needs-auth-db.ts`), so the notice announces each server once per
   * needs-auth episode instead of at every session launch.
   */
  private mcpNeedsAuthNoticeFired = false;

  /**
   * Fire-once-per-session guard for `noteMcpDisconnectedAtStartup()` (CC
   * 2.1.273 parity — see that method's doc comment). Mirrors
   * `mcpNeedsAuthNoticeFired` exactly; cross-session "already announced this
   * server" state is persisted via `syncDisconnectedNotifications()` (see
   * `mcp-disconnected-db.ts`).
   */
  private mcpDisconnectedNoticeFired = false;

  /**
   * Fire-once gate for the token-expiring-soon startup nudge (CC 2.1.203
   * parity — "warning when your login is about to expire"). Trips on the
   * first live (non-replayed) `system:init` when `activeProfileExpiresAt` is
   * set and falls inside `TOKEN_EXPIRY_WARNING_WINDOW_MS`. The check runs in
   * `noteTokenExpiringAtStartup()`; a `token_expiring_required` SSE event is
   * broadcast which the client renders as a dismissible banner.
   */
  private tokenExpiringNudgeFired = false;
  /**
   * Fire-once gate for the CC 2.1.318 "sign-in ends soon" nudge, read from
   * each live `result`'s `credential_expires_at`. Separate from
   * `tokenExpiringNudgeFired`, which is spent at every `system:init`.
   */
  private signInEndNudgeFired = false;

  /**
   * The active account profile's reported token expiry (Unix ms), captured
   * at session construction alongside `accountProfileId`. Null when no
   * profile is active or the profile never reported one (the common case —
   * see `AccountProfile.expiresAt` doc). Read by `noteTokenExpiringAtStartup()`.
   */
  private activeProfileExpiresAt: number | null = null;

  /**
   * In-memory ring buffer of the most-recent permission denials for this
   * session (CC 2.1.193 parity — "recent denials" section on /permissions).
   * Capped at 20 entries; populated by `broadcast()` when a `permission_denied`
   * SDK system message is observed. Not persisted: matches CC's own
   * current-session scope; survives as long as this `Session` object lives.
   */
  private recentDenials: Array<{ toolName: string; reasonType: string; at: number }> = [];

  /**
   * Per-session goal (see `/goal`, GoalBanner). Loaded from the per-project
   * DB on `start()` so it survives reload + resume. `null` goal means none is
   * set. Achievement is sticky until the user clears or replaces the goal.
   */
  private goal: SessionGoal = {
    goal: null,
    achieved: false,
    summary: null,
    setAt: null,
    achievedAt: null,
    endedBy: null,
  };
  /**
   * Whether the agent has been told about the *current* goal. The SDK query
   * is created once with a fixed system prompt (line ~`start()`), so a goal
   * set mid-session can't ride the system-prompt append — instead the next
   * real user turn carries a one-shot `<session-goal>` reminder. A goal that
   * existed at `start()` (resumed session) rides the system prompt, so it's
   * marked announced and skips the turn injection.
   */
  private goalAnnounced = false;

  /**
   * Local-calendar date the agent last saw, in `YYYY-MM-DD` LOCAL form
   * (see `localDateKey`). Initialized lazily on the first real user turn
   * — so the very first prompt of a session never fires the rollover
   * reminder (the SDK system prompt already carries today's date) — and
   * compared on every subsequent turn. When it differs from today's local
   * key, `sendInput` queues a `date-change` reminder mirroring the CLI's
   * ambient nudge and updates the field to today's key.
   *
   * Intentionally NOT persisted via `mergeSessionState`: every `start()`
   * (including resume) rebuilds the system prompt with today's date, so a
   * persisted yesterday key would fire a spurious rollover on every
   * next-day resume. In-memory only means the worst case is a missed
   * fire when a session is restarted across midnight — which is harmless
   * because the fresh system prompt already covered the change.
   */
  private lastSeenLocalDate: string | null = null;

  /**
   * Post-Edit/Write file-content hashes, keyed by absolute path. Populated by
   * the programmatic `PostToolUse` hook (last write wins per path) and
   * consumed at the next user turn's `takePendingReminders` drain site:
   * any path whose current on-disk SHA-256 differs from the stored hash
   * has been rewritten between turns — almost always a formatter or linter
   * that ran in a user's `PostToolUse` command-hook, or a manual user edit.
   * Either way the CLI parity behavior is the same: queue a
   * `linter-modified-file` reminder telling the model the post-write
   * change was intentional.
   *
   * In-memory (not persisted via `mergeSessionState`): the lifetime is
   * "between this Edit and the next user turn", and persisting hashes
   * across a server restart would either fire stale reminders against
   * files the user has since touched on their own or DB-write on every
   * Edit. WeakMap-style scope to `this` matches the system-reminders
   * queue and the `latestTodosSnapshot` field.
   */
  private postWriteSnapshots = new Map<string, string>();

  /**
   * Real-user-turn counter since the model last invoked TodoWrite. Incremented
   * in `sendInput` (after the slash-command early-return so e.g. `/compact`
   * doesn't burn a turn) and reset to 0 in `captureSnapshotState` whenever a
   * TodoWrite tool_use lands. When it crosses `STALE_TODO_TURN_THRESHOLD`,
   * `sendInput` queues a `stale-todowrite` reminder and resets the counter
   * back to 0 so a long todo-silent stretch produces a periodic nudge rather
   * than every-turn spam.
   *
   * Intentionally NOT persisted via `mergeSessionState`: the lifecycle is
   * "current run only" (same reasoning as `lastSeenLocalDate` above —
   * persisting risks spurious fires on resume, and would cost a DB write
   * per turn). The TaskCreate / TaskUpdate flow is a *separate* parity
   * feature ("stale-task-tools", already in the `ReminderKind` union), so
   * those tools deliberately do NOT reset this counter.
   */
  private turnsSinceTodoWrite = 0;

  /**
   * Did the model call TodoWrite / TaskCreate / TaskUpdate during the
   * currently-running turn? Reset to false at every real `sendInput`
   * (after the slash-command early-return, same site as the
   * `turnsSinceTodoWrite` bump); flipped to true in `captureSnapshotState`
   * whenever any of those three tool_use blocks land. Read in the
   * `consume()` `result` handler to decide whether to queue the
   * `todos-current` next-turn reminder when the turn ends with pending
   * items the model didn't acknowledge.
   *
   * Distinct from `turnsSinceTodoWrite`: that one tracks `TodoWrite`
   * specifically (the legacy snapshot-replacement tool, paired with
   * `stale-todowrite`), and the in-process `TaskCreate`/`TaskUpdate` flow
   * is its own parity feature (`stale-task-tools`). For the turn-end
   * reconcile nudge we want a wider "did the agent touch the list at
   * all this turn" signal — pruning via TaskUpdate is exactly the
   * affordance the nudge is trying to surface, so a turn that fired
   * `TaskUpdate(status="deleted")` shouldn't also trip the reminder.
   *
   * In-memory only (not persisted via `mergeSessionState`): the lifetime
   * is "current turn", same reasoning as the surrounding flags.
   */
  private todosTouchedThisTurn = false;

  /**
   * Consecutive turns that ENDED with open items and NO completion progress —
   * the model neither completed an item nor pruned the list since the prior
   * turn. This is the honest "dysfunction" signal: it catches BOTH failure
   * modes the user hit —
   *
   *   - Abandonment: model emits a list once, never touches it again. No
   *     progress every turn → counter climbs.
   *   - Runaway / churn: model keeps ADDING items (the 0/26-and-growing
   *     screenshot) but never marks anything completed. A naive "did the model
   *     touch the list" signal resets here — adding counts as a touch — so the
   *     list grows unbounded forever. Progress (done-count up, or list pruned)
   *     is the only thing that resets this counter, so churn correctly climbs.
   *
   * Reset to 0 on real progress (`maybeAutoSyncTodosOnTurnEnd`) or when the
   * list goes empty / is cleared. Drives the graduated
   * `TODOS_STALE_FLAG_TURNS` → `TODOS_STALE_CLEAR_TURNS` staleness. In-memory
   * only, same lifetime reasoning as the flags above.
   */
  private turnsTodosNoProgress = 0;

  /**
   * Completed-count and total-count of the snapshot as of the last turn end —
   * the baseline `maybeAutoSyncTodosOnTurnEnd` compares against to decide
   * whether THIS turn made progress (more items done, or the list shrank).
   * Reset to 0 when the list is cleared / goes empty.
   */
  private lastTodosDoneCount = 0;
  private lastTodosTotalCount = 0;

  /**
   * Is the to-do list currently flagged stale (open items, model gone quiet
   * past `TODOS_STALE_FLAG_TURNS`)? Mirrored to the client via the
   * `todosStale` field on `session_snapshot` so the banner dims / badges.
   * Cleared on model re-engagement or `clearTodos`. Set via `setTodosStale`
   * which only broadcasts on an actual change (no repaint spam).
   */
  private todosStale = false;

  /**
   * Count of non-todo tool_use blocks observed in the current turn since the
   * model last touched the list. Drives the mid-turn staleness reminder.
   * Reset on any todo touch and at turn boundaries (`sendInput`,
   * `maybeAutoSyncTodosOnTurnEnd`). Live-only — replayed transcript tool_uses
   * don't count (see the `isReplayingTranscript` gate at the increment site).
   */
  private toolUsesSinceTodoTouch = 0;

  /**
   * Did the mid-turn staleness reminder already fire this turn? Caps the
   * mid-turn nudge at once per turn so a 50-tool-call turn doesn't inject a
   * reminder every `TODOS_MIDTURN_TOOLUSE_THRESHOLD` calls. Reset at turn
   * boundaries and on any todo touch.
   */
  private firedMidTurnTodoReminderThisTurn = false;

  /**
   * User-authored per-item overrides that beat what the agent's transcript
   * said about that item. Keyed by todo id, value is the new authoritative
   * status the user clicked into being via the banner / rail UI:
   *
   *   - `"completed"` → user marked the item done (the model never got
   *     around to it).
   *   - `"pending"` → user reopened a previously-completed item.
   *   - `"in_progress"` → user marked an item active (rare; offered for
   *     symmetry with the model's own status set).
   *   - `"deleted"` → user removed the item from the list entirely.
   *     Deleted items don't appear in `latestTodosSnapshot` after the
   *     override is applied — they're filtered, not just hidden.
   *
   * Persisted via `mergeSessionState({manualTodoOverrides})` so a server
   * restart that rebuilds the snapshot from JSONL still honors the user's
   * intent — without persistence, the user's clicks would silently
   * un-stick on every dev-mode HMR rebuild. Applied to `latestTodosSnapshot`
   * at the end of `start()` after disk replay finishes building the
   * pre-override list (so the model's transcript paints first, the user's
   * overrides paint on top).
   *
   * Clear-on-touch: whenever the model touches an id via TodoWrite /
   * TaskCreate / TaskUpdate (live or replayed), the matching override is
   * dropped. The model is asserting a fresh fact about that id, so the
   * user's prior override is stale — let the model win for the next
   * iteration. This keeps the override semantics intuitive ("user nudges
   * the model, model takes over once it engages") and avoids stale
   * overrides quietly diverging from what the model believes long after
   * the conflict was resolved.
   */
  private manualTodoOverrides: Record<string, "completed" | "pending" | "in_progress" | "deleted"> = {};

  /**
   * Set to `true` while `start()` is broadcasting disk-replayed historical
   * events through `captureSnapshotState`, and back to `false` once the
   * replay window is closed. Guards `clearManualTodoOverrideFor` against
   * the load-bearing failure mode where replayed historical TodoWrite /
   * TaskCreate / TaskUpdate events would wipe the just-loaded
   * `manualTodoOverrides` map *before* `applyManualTodoOverrides` had a
   * chance to use it. By invariant, anything in the persisted override
   * map represents user clicks that the live model never engaged with
   * (live `clearManualTodoOverrideFor` already wiped overrides for ids
   * the model touched), so a replay-time clear has no honest signal to
   * act on and only removes information.
   *
   * Not persisted: scope is "this start() invocation" only.
   */
  private isReplayingTranscript = false;

  /**
   * In-memory mirror of `queued_messages` for this session, ordered by `position`
   * ascending. Loaded lazily on first read/mutation and kept in sync by every
   * queue method below. The cache exists so `getStatus()` and `flushQueueIfIdle()`
   * can answer "is the queue empty?" without an awaited DB round-trip — the DB
   * is still the source of truth, every mutation re-syncs from it.
   */
  private queueCache: QueuedMessageRow[] = [];
  private queueLoaded = false;
  /**
   * Mutex for `flushQueueIfIdle()`. Two concurrent drains (e.g. a `result`
   * handler firing at the same instant as `submitPermissionAnswer` resolving)
   * would both pass the `getStatus()==="idle"` guard, both await `popQueueHead`,
   * and pop two items in a single turn boundary — breaking the one-message-
   * per-turn invariant. The flag is checked-and-set before any await so the
   * second caller short-circuits before the race window opens.
   */
  private isDraining = false;

  /**
   * One-shot flag for the post-plan-execution verify reminder (Claude Code TUI
   * parity, feature 39). Set true in `resolvePlan`'s accept branch and cleared
   * when the next `result` event lands in `consume()`, where we queue the
   * `verify-plan` reminder to ride the *following* user turn. Gating on the
   * turn boundary (not at accept time) means a mid-execution mid-turn inject
   * can't carry the reminder prematurely — the soonest it can fire is the
   * turn after execution actually completed.
   *
   * In-memory only (not persisted via `mergeSessionState`): "you just executed
   * the plan you accepted in this run" is a current-run concept, distinct from
   * the persistent `priorPlan` we keep for plan-mode re-entry. Worst case on a
   * server restart between accept and result is a missed nudge — strictly
   * better than a spurious one against a freshly resumed session.
   *
   * Accepted limitation: if plan execution genuinely spans multiple
   * assistant/user turns (rare — usually the agent runs the whole plan inline
   * and the user just watches), this fires after the *first* turn boundary
   * rather than at true plan-end. There is no decidable "plan fully done"
   * signal on the SDK side, so first-boundary is the honest approximation.
   */
  private planAwaitingVerify = false;

  /**
   * User-scope `settings.json` config for the spinner-tip rotation (CLI parity:
   * `spinnerTipsEnabled` / `spinnerTipsOverride`). Cached at `start()` because
   * the per-subscriber `subscribe()` path emits the `tips` SSE event on every
   * reconnect — re-reading settings there would mean a disk read per attach.
   * Settings changes take effect on the next session start, matching how the
   * other settings-backed Options (promptSuggestionEnabled, includeCoAuthoredBy)
   * already behave.
   */
  private spinnerTipsConfig: {
    enabled?: boolean;
    override?: {
      excludeDefault?: boolean;
      tips?: readonly SpinnerTipOverrideEntry[];
      label?: string;
    };
  } = {};

  /**
   * CC 2.1.332 — the `spinnerVerbs` setting, cached at `start()` beside
   * `spinnerTipsConfig` and sent on the same per-subscriber `tips` frame.
   */
  private spinnerVerbs: SpinnerVerbs | undefined;

  /**
   * Default dispatch mode for new user messages — mirrors the user-scope
   * `queueDispatchMode` setting. Cached at `start()` so the per-send hot
   * path (`/api/sessions/[id]/input`) reads it from memory instead of
   * stat-ing the settings file on every keystroke.
   *
   *   - `"wait"` (default): the existing queue/idle drain behaviour.
   *   - `"asap"`: skip the DB queue, push straight to the SDK's input
   *     pipe on every send, even when a turn is in flight.
   *
   * The per-message "Send now" override on the QueueIndicator strip
   * bypasses this for one item at a time via `sendQueuedNow()` — that
   * path is the same as asap for the popped item.
   */
  private queueDispatchMode: "wait" | "asap" = "wait";

  /**
   * Last `queued_turn_count` the SDK reported on a result message (SDK
   * 0.3.243) — how many user sends are still waiting in the SDK's OWN
   * command queue, which is a different queue from our `queued_messages`
   * table.
   *
   * Only ever non-zero under `queueDispatchMode: "asap"` or after a
   * "Send now", because those are the paths that push into the SDK's input
   * pipe while a turn is in flight (see `queueDispatchMode` above). In the
   * default "wait" mode sends park in our table instead and this stays 0.
   * Mirrored to the client on `queue:updated` so the QueueIndicator can show
   * pending turns it has no row for.
   */
  private sdkQueuedTurns = 0;

  /** Public accessor used by the /input route to resolve queue-vs-send. */
  get effectiveQueueDispatchMode(): "wait" | "asap" {
    return this.queueDispatchMode;
  }

  constructor(opts: {
    id?: string;
    cwd?: string;
    model?: string;
    agent?: string;
    maxBudgetUsd?: number;
    taskBudgetTokens?: number;
    maxTurns?: number;
    fallbackModel?: string;
    sandboxEnabled?: boolean;
    sandboxFilesystemDisabled?: boolean;
    sandboxNetworkAllowedDomains?: string[];
    sandboxNetworkStrictAllowlist?: boolean;
    sandboxAllowSavedLogins?: boolean;
    sandboxAllowNewRepositories?: boolean;
    enable1mContext?: boolean;
    persistSession?: boolean;
    additionalDirectories?: string[];
    systemPromptAppend?: string;
    planModeInstructions?: string;
    permissionMode?: PermissionMode;
    restrictedMode?: boolean;
    resume?: string;
    resumeSessionAt?: string;
  }) {
    // When resuming, the server-side Session.id MUST equal the SDK's session
    // id (the resumed conversation's id) — otherwise user messages we push
    // through the input queue carry a `session_id` that the SDK doesn't
    // recognize, and it errors with "No conversation found with session ID".
    const requestedId = opts.id ?? opts.resume ?? randomUUID();
    // Session ids flow into the JSONL filename (`<id>.jsonl`) and into the
    // per-session DB rows, so reject anything that could escape the
    // projects dir or contain path separators. Real SDK ids are UUIDs;
    // accept the broader `[\w-]+` to keep tests/fixtures working.
    if (!/^[\w-]+$/.test(requestedId)) {
      throw new Error("invalid session id");
    }
    this.id = requestedId;
    this.cwd = opts.cwd ?? process.cwd();
    this.model = opts.model;
    this.agent = opts.agent;
    this.maxBudgetUsd = opts.maxBudgetUsd;
    this.taskBudgetTokens = opts.taskBudgetTokens;
    this.maxTurns = opts.maxTurns;
    this.fallbackModel = opts.fallbackModel;
    this.sandboxEnabled = opts.sandboxEnabled;
    this.sandboxFilesystemDisabled = opts.sandboxFilesystemDisabled;
    this.sandboxNetworkAllowedDomains = opts.sandboxNetworkAllowedDomains;
    this.sandboxNetworkStrictAllowlist = opts.sandboxNetworkStrictAllowlist;
    this.sandboxAllowSavedLogins = opts.sandboxAllowSavedLogins;
    this.sandboxAllowNewRepositories = opts.sandboxAllowNewRepositories;
    this.enable1mContext = opts.enable1mContext;
    this.persistSession = opts.persistSession;
    this.additionalDirectories = opts.additionalDirectories;
    this.systemPromptAppend = opts.systemPromptAppend;
    this.planModeInstructions = opts.planModeInstructions;
    this.restrictedMode = opts.restrictedMode;
    // Restricted mode refuses bypassPermissions — coerce an initial bypass
    // request to `default` (see `coerceRestrictedMode` / `setPermissionMode`).
    this.permissionMode = this.coerceRestrictedMode(opts.permissionMode ?? "default");
    this.resumeFrom = opts.resume;
    this.resumeAt = opts.resumeSessionAt;
    this.createdAt = Date.now();
  }


  /**
   * CC 2.1.301 — "the compaction row in a resumed session … now says where
   * the earlier messages are saved". A resumed session replays history from
   * the last compaction on (`getSessionMessages` follows the chain from the
   * boundary), so the turns before it live only in the engine's JSONL. This
   * is that file, for display (home shortened to `~`); never read or written
   * through this value. It's the file `start()` actually found on disk —
   * not simply `projectRoot(cwd)/<id>.jsonl`, which is wrong for a `/fork`
   * resumed in its worktree (the fork's JSONL sits under the SOURCE
   * project's dir). Undefined for fresh sessions, before `start()` resolved
   * it, and when no candidate file exists (better no path than a wrong one).
   */
  resumedTranscriptPath(): string | undefined {
    const file = this.resumedTranscriptFile;
    if (!file) return undefined;
    const home = homedir();
    return file.startsWith(home + pathSep) ? `~${file.slice(home.length)}` : file;
  }
  /**
   * CC 2.1.327 — the cut-history notice for this resume, if any. The replay
   * buffer carries it at the top, but a reattach only replays the last turns,
   * so the paged transcript route hands it out again with the page that
   * reaches the top of the history.
   */
  resumeGapNotice(): { uuid: string; content: string } | undefined {
    return this.resumeGap;
  }
  async start(): Promise<void> {
    if (this.query) return;

    // Pre-flight: verify the workspace cwd actually exists on disk.
    //
    // Refuses to spawn the SDK when the workspace folder is missing or
    // isn't a directory. Without this, the SDK's `spawn(claudeBin, args,
    // { cwd })` call fails with ENOENT on the cwd, Node attributes the
    // errno to the binary arg, and the user sees the misleading "Claude
    // Code native binary … exists but failed to launch" banner with no
    // path forward. See `workspace-cwd-preflight.ts` for the full
    // story + the regression that motivated extracting the check into
    // its own unit-tested module.
    const preflight = await validateWorkspaceCwd(this.cwd);
    if (!preflight.ok) {
      this.broadcast({ type: "error", message: preflight.message });
      return;
    }

    // CC 2.1.212 parity: load the WebSearch/subagent-spawn caps once at
    // start — see the `toolBudgetLimits` field doc comment. Best-effort:
    // a read failure just leaves the caps disabled for this session rather
    // than blocking startup.
    try {
      this.toolBudgetLimits = (await readLimits(this.cwd)).limits;
    } catch {
      // leave toolBudgetLimits at {} (all caps disabled)
    }
    // CC 2.1.331 — hide the card's "Always" buttons under managed-only rules.
    void resolveManagedRulesOnly(this.cwd).then((v) => (this.managedRulesOnly = v));

    // Sweep orphaned actionable notification rows for this session. The
    // in-memory `pendingAskQuestions` / `pendingPermissions` / `pendingPlans`
    // maps start empty on a fresh Session instance — by definition, any
    // unread `permission_request` / `ask_user_question` / `plan_approval_request`
    // row in the DB tied to this sessionId is an orphan from a prior
    // lifecycle (typical: dev-mode HMR rebuild between question creation
    // and the user's answer; also: hard server crash, or any path that
    // dropped the pending entry without firing markReadByRequestId).
    // Without this sweep the badge ticks up on the tab strip and never
    // clears, because actionable rows are excluded from the normal
    // "I selected the tab" auto-read sweep (markReadBySession) by design.
    // Fire-and-forget: failure to sweep is strictly cosmetic, must not
    // block the SDK query from spinning up.
    void notificationBus.sweepOrphanedActionableForSession(this.cwd, this.id);

    // Seed the TodoWrite cutoff from the durable clear marker (if any)
    // BEFORE the resume block below replays disk events. Without this seed
    // every replayed `TodoWrite` / `TaskCreate` tool_use lands through
    // `captureSnapshotState` and re-populates `latestTodosSnapshot` — the
    // user's manual or auto-fired Clear would silently resurrect on every
    // server start. With the seed, `at < latestTodosSnapshotAt` guards in
    // both branches bounce pre-clear entries while admitting anything the
    // model writes afterwards. Missing/malformed state stays at the
    // `-Infinity` sentinel, which is `< any-finite-at`, so a fresh session
    // admits every replay.
    try {
      const state = await getSessionState(this.cwd, this.id);
      const clearedAt =
        typeof state.todosClearedAt === "number" && Number.isFinite(state.todosClearedAt)
          ? state.todosClearedAt
          : null;
      if (clearedAt != null) this.latestTodosSnapshotAt = clearedAt;
      // Load persisted per-item overrides — applied to the snapshot AFTER
      // disk replay finishes (see the `applyManualTodoOverrides` call
      // below). Replay runs `captureSnapshotState` for every TodoWrite /
      // TaskCreate / TaskUpdate event, and each of those branches clears
      // the override for any id the model touched in the transcript. So
      // by the time we apply, the override map only contains entries the
      // model never engaged with — exactly the "user said done, model
      // never acknowledged" case the per-item UI exists for.
      const rawOverrides = state.manualTodoOverrides;
      if (rawOverrides && typeof rawOverrides === "object" && !Array.isArray(rawOverrides)) {
        const next: Record<string, "completed" | "pending" | "in_progress" | "deleted"> = {};
        for (const [id, status] of Object.entries(rawOverrides as Record<string, unknown>)) {
          if (typeof id !== "string" || !id) continue;
          if (
            status === "completed" ||
            status === "pending" ||
            status === "in_progress" ||
            status === "deleted"
          ) {
            next[id] = status;
          }
        }
        this.manualTodoOverrides = next;
      }
    } catch {
      // best-effort: a missed read just falls back to the default sentinel
    }

    // The SDK's `resume` option loads the conversation into the model's
    // context but does NOT re-emit historical events to our consumer
    // iterable. Read them from disk via `getSessionMessages` and broadcast
    // each into our buffer so SSE subscribers replay the full transcript.
    //
    // The `isReplayingTranscript` flag below tells `captureSnapshotState`
    // it's processing HISTORICAL events, not live ones. The only path
    // that respects it today is `clearManualTodoOverrideFor`: replayed
    // events predate the user's persisted override (otherwise the
    // override would have been cleared LIVE before persisting), so a
    // replay-time clear would defeat the override durability we built.
    // Live events after `start()` returns clear normally — that's the
    // "model engaged with this id post-click, take over" semantic.
    this.isReplayingTranscript = true;
    if (this.resumeFrom) {
      // CC 2.1.327 — read the JSONL's parent links alongside the SDK load, to
      // tell whether the history it returns starts at a cut (see the notice
      // below). Never fails the resume: any error just means no notice.
      const resumeFrom = this.resumeFrom;
      // CC 2.1.330 — which replayed lines a fork copied from its source.
      const forkLineage = this.readForkLineage(resumeFrom);
      const gapLinks = (async () => {
        const file = await findResumedTranscriptPath(resumeFrom, this.cwd);
        if (!file) return null;
        const { readTranscriptLinks } = await import("./session-resume");
        return readTranscriptLinks(file);
      })().catch(() => null);
      try {
        const loaded = await getSessionMessages(this.resumeFrom, {
          dir: this.cwd,
          includeSystemMessages: true,
        });
        // When resuming at a specific message (auto-recovery rewind — see
        // `thinking-replay-recovery.ts`), the SDK query is truncated to
        // `resumeAt` via Options.resumeSessionAt, but getSessionMessages has
        // no by-uuid cutoff, so the raw load still carries the dropped tail
        // (including the poisoned turn). Slice the replay to match so the chat
        // buffer reflects what the model actually sees. `resumeAt` is unset for
        // ordinary resumes, so this is a no-op there. If the uuid isn't found,
        // fall back to the full load rather than blank the history.
        let historical = loaded;
        if (this.resumeAt) {
          const cut = loaded.findIndex(
            (m) => (m as { uuid?: string }).uuid === this.resumeAt,
          );
          if (cut >= 0) historical = loaded.slice(0, cut + 1);
        }
        if (sessLoadDebug()) {
           
          console.log("[sess-load] start.resume loaded historical", {
            id: this.id,
            resumeFrom: this.resumeFrom,
            cwd: this.cwd,
            count: historical.length,
          });
        }
        // Carry-forward timestamp for assistants. JSONL only stamps user
        // records, so without this every historical assistant would fall
        // through to broadcast()'s `Date.now()` default — clustering every
        // resumed assistant at the time of resume and breaking any
        // downstream chronological sort. Inherit the most-recent preceding
        // user timestamp + 1ms-per-step so successive assistants in a turn
        // stay in their original order.
        let carriedAt: number | undefined;
        // Per-message failure isolation. `broadcast()` fans out into
        // `captureSnapshotState`, `captureTaskState` and assorted DB writes,
        // and `trackScheduledLoops` parses arbitrary tool inputs off disk —
        // a wide surface over records written by *any* CC version. This loop
        // used to sit bare inside the enclosing try/catch, so a single
        // throwing record aborted the replay and silently dropped EVERY
        // later message: the buffer kept only the prefix, and the user came
        // back to a transcript that just stopped mid-turn with its tool rows
        // frozen on the running spinner (their `tool_result` was in the
        // dropped tail). Losing one malformed record is survivable; losing
        // the rest of the conversation is not.
        // CC 2.1.327 — "Added a line when a resumed session's earlier
        // messages can't be loaded". The SDK's chain walk stops silently at
        // a parent missing from the file, so a damaged middle replayed as a
        // shorter history. When the first loaded message's chain root is such
        // an orphan (the CLI's rule — see `hasMissingParentAbove`), put the
        // CLI's warning above it, stamped with the earliest replayed time so
        // the chronological replay order keeps it on top. Not persisted.
        try {
          const links = await gapLinks;
          const firstUuid = historical.find(
            (m) => typeof (m as { uuid?: unknown }).uuid === "string",
          )?.uuid;
          if (links && firstUuid) {
            const { hasMissingParentAbove, RESUME_GAP_NOTICE } = await import("./session-resume");
            if (hasMissingParentAbove(links, firstUuid)) {
              let earliest: number | undefined;
              let leadingUndated = 0;
              for (const m of historical) {
                const ts = (m as { timestamp?: string }).timestamp;
                const t = typeof ts === "string" ? Date.parse(ts) : NaN;
                if (Number.isFinite(t)) {
                  if (earliest === undefined || t < earliest) earliest = t;
                } else if (earliest === undefined) {
                  leadingUndated++;
                }
              }
              // Undated leading rows (older emitters) would otherwise fall to
              // `Date.now()`, below everything; carry them forward from just
              // under the notice instead.
              if (earliest !== undefined && leadingUndated > 0) {
                earliest -= leadingUndated + 1;
                carriedAt = earliest;
              }
              this.resumeGap = { uuid: `resume-gap-${resumeFrom}`, content: RESUME_GAP_NOTICE };
              this.broadcast({
                type: "sdk",
                message: {
                  type: "system",
                  subtype: "informational",
                  level: "warning",
                  content: RESUME_GAP_NOTICE,
                  uuid: this.resumeGap.uuid,
                  session_id: this.id,
                } as unknown as SDKMessage,
                at: earliest,
              });
            }
          }
        } catch {
          // best-effort: no notice rather than a broken resume
        }
        let replayFailures = 0;
        let firstReplayError: string | undefined;
        const forked = await forkLineage;
        for (const m of historical) {
          // CC 2.1.332 — an engine copy of the line saved by an earlier
          // resume; this one already put its own above the history.
          if (this.resumeGap && isEngineResumeGapNotice(m)) continue;
          const ts = (m as { timestamp?: string }).timestamp;
          const parsed = typeof ts === "string" ? Date.parse(ts) : NaN;
          let at: number | undefined;
          if (Number.isFinite(parsed)) {
            at = parsed;
            carriedAt = parsed;
          } else if (typeof carriedAt === "number") {
            carriedAt = carriedAt + 1;
            at = carriedAt;
          }
          // CC 2.1.330 — put back the `forkedFrom` getSessionMessages drops, so
          // both loop trackers see a fork's copied history as inherited.
          const sdk = withForkedFrom(m, forked) as unknown as SDKMessage;
          try {
            this.broadcast({ type: "sdk", message: sdk, at });
            // Replay disk-resident tool_use / tool_result blocks through the
            // loop tracker too — without this, a session resumed from JSONL
            // would have a populated client rail (which observes the rebroadcast
            // SSE events) but an empty server-side store, breaking
            // `/api/schedule/session-loops` for any pre-existing loops.
            // Pass `at` so the entry's `startedAt` is the original arming
            // time from the JSONL timestamp, not the moment of replay.
            this.trackScheduledLoops(sdk, at);
          } catch (err) {
            replayFailures++;
            if (firstReplayError === undefined) {
              firstReplayError = err instanceof Error ? err.message : String(err);
            }
          }
        }
        if (replayFailures > 0) {
          // Unconditional (not gated on `sessLoadDebug()`): this is silent
          // transcript corruption and it needs to be visible in the server log
          // without the user first knowing to set CLAUDIUS_DEBUG_SESSIONS.
          console.warn(
            `[session] ${this.id}: skipped ${replayFailures}/${historical.length} unreadable message(s) during transcript replay — first error: ${firstReplayError}`,
          );
        }
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        // Unconditional: reaching here means the chat renders with NO history
        // at all while the JSONL on disk is intact. That's the loudest failure
        // in this file and it shouldn't require CLAUDIUS_DEBUG_SESSIONS to see.
        console.warn(
          `[session] ${this.id}: failed to load transcript history from ${this.cwd} (resumeFrom=${this.resumeFrom}) — ${message}`,
        );
        this.broadcast({ type: "error", message: `Failed to load session history: ${message}` });
      }
      // Pull the persisted title. Our index is authoritative because it
      // works even for sessions that haven't completed a turn yet (the
      // SDK's customTitle requires a JSONL on disk). Fall back to the SDK's
      // metadata if we have nothing locally — this picks up titles authored
      // in another client (e.g. the TUI's `/rename`). See
      // `resolveSessionTitle` for the precedence — we never derive a title
      // from prompt text.
      try {
        const seq = this.titleSeq;
        const local = await getSessionTitle(this.cwd, this.resumeFrom);
        const info = local ? null : await getSessionInfo(this.resumeFrom, { dir: this.cwd });
        const next = resolveSessionTitle({ local, info });
        // CC 2.1.348 — a rename made while this was loading wins.
        if (next && seq === this.titleSeq) this.title = next;
      } catch {
        // non-fatal — header just shows the prefix fallback
      }
    } else {
      // Even for fresh (non-resume) sessions, check our index in case
      // the user renamed this session id in a previous boot of Claudius.
      try {
        const seq = this.titleSeq;
        const local = await getSessionTitle(this.cwd, this.id);
        // CC 2.1.348 — a rename made while this was loading wins.
        if (local && seq === this.titleSeq) {
          this.title = local;
          // CC 2.1.309 — a rename made before the first turn of an earlier
          // boot may never have reached the JSONL (the in-memory pending
          // mirror died with that process). Re-send it at the next turn
          // boundary. Fresh branch only: on resume the JSONL may hold a
          // newer TUI rename this must not overwrite.
          this.pendingTitleMirror = local;
        }
      } catch {
        // ignore
      }
    }
    // Seed the durable cost/usage baseline (persisted `session_usage` row,
    // or a one-time JSONL estimate for legacy resumed sessions). Awaited
    // here — before `start()` returns and the first subscriber can attach —
    // so the per-subscriber `usage_snapshot` echo in `subscribe()` never
    // paints zeros for a session that has real history.
    await this.seedUsageBaseline();
    // Replay window is closed — from this point on, every
    // `captureSnapshotState` call is processing a LIVE event, and
    // `clearManualTodoOverrideFor` is allowed to drop overrides for ids
    // the model touches going forward.
    this.isReplayingTranscript = false;

    // Stale-snapshot auto-clear. After the resume loop rebuilt
    // `latestTodosSnapshot` from any TodoWrite/TaskCreate tool_uses in the
    // JSONL, drop the list if its newest entry is older than
    // `TODOS_AUTO_CLEAR_MS`. Catches the abandoned-session case (model
    // finished a turn without closing items, user wandered off for a day)
    // without poking the model. Recently-touched lists are left alone —
    // the user might still be mid-plan. `clearTodos` writes the
    // `todosClearedAt` marker, broadcasts the empty snapshot for any tab
    // already attached, and bumps the cutoff so the synthetic post-replay
    // snapshot in `subscribe()` paints `[]` for late subscribers too.
    if (
      this.latestTodosSnapshot &&
      this.latestTodosSnapshot.length > 0 &&
      Number.isFinite(this.latestTodosSnapshotAt) &&
      Date.now() - this.latestTodosSnapshotAt > TODOS_AUTO_CLEAR_MS
    ) {
      await this.clearTodos("stale").catch(() => {});
    }

    // Apply manual per-item overrides on top of the replayed snapshot.
    // Runs AFTER the staleness auto-clear (no point overriding items
    // about to be wholesale dropped) and AFTER captureSnapshotState has
    // already cleared overrides for ids the model touched in the
    // transcript. Whatever survives is the "user said done, model never
    // engaged" set — apply it directly to the snapshot. No broadcast
    // here: this runs before `subscribe()` accepts its first subscriber,
    // so the post-replay `session_snapshot` synthesized in `subscribe()`
    // already paints the override-applied list.
    this.applyManualTodoOverrides();

    // All-completed auto-clear on resume. The live turn-end version of
    // this check fires from `maybeAutoSyncTodosOnTurnEnd`, but a session
    // that finished its work and then went idle (no further turn) would
    // resurface the "6/6 All done" list to the user on every restart
    // until they reached for the Clear button. Mirror the live check
    // here so a JSONL-rebuild that lands in the all-completed state
    // drops the list automatically — same honest signal (only the model
    // produces the `"completed"` status), same `clearTodos("completed")`
    // call path. Guarded on length>0 because `[].every(...)` is true on
    // the empty array and we don't want to bump the cutoff for a list
    // that wasn't there.
    if (
      this.latestTodosSnapshot &&
      this.latestTodosSnapshot.length > 0 &&
      this.latestTodosSnapshot.every(
        (t) => (t as { status?: unknown }).status === "completed",
      )
    ) {
      await this.clearTodos("completed").catch(() => {});
    }

    // Upsert into the per-project sessions index so the row exists from
    // the moment the session is bound, regardless of whether the SDK has
    // written a JSONL yet.
    try {
      await upsertSession({
        id: this.id,
        cwd: this.cwd,
        model: this.model,
        title: this.title,
      });
    } catch {
      // non-fatal — index is for listing; the session still works without it
    }

    // Pull the persisted goal so it survives reload + resume. A goal present
    // at start rides the system-prompt append built below, so mark it
    // announced — the one-shot turn reminder is only for goals set mid-session.
    try {
      this.goal = await getSessionGoal(this.cwd, this.id);
      this.goalAnnounced = this.goal.goal !== null;
    } catch {
      // non-fatal — session works without a goal
    }

    // Resolve user-scope settings that map onto SDK Options. Best-effort:
    // a missing/invalid file yields `{}` so we fall back to defaults. Mirrors
    // the `feedbackSurveyRate` read in `maybeOfferFeedbackSurvey`.
    const userSettings = await readSettings("user", this.cwd).catch(
      () => ({}) as ClaudeSettings,
    );
    // Cache the spinner-tips knobs so the per-subscriber `subscribe()` path
    // can compose them into `selectTips()` without a disk read on every
    // attach. See the `spinnerTipsConfig` field for the rationale.
    this.spinnerTipsConfig = {
      enabled:
        typeof userSettings.spinnerTipsEnabled === "boolean"
          ? userSettings.spinnerTipsEnabled
          : undefined,
      // CC 2.1.247 (G6) — merge `tipsFile` entries (read once here, not on each
      // attach) into the inline tips, then drop the path from the cached shape.
      override: await mergeSpinnerTipsFile(
        normalizeSpinnerTipsOverride(userSettings.spinnerTipsOverride),
      ),
    };
    // CC 2.1.332 — "[VSCode] Fixed `spinnerVerbs` from Claude Code user and
    // managed settings being ignored".
    this.spinnerVerbs = normalizeSpinnerVerbs(
      await resolveSpinnerVerbsSetting(this.cwd, userSettings.spinnerVerbs),
    );
    // Resolve the queue-dispatch mode from user settings (default "wait").
    // Cached for the lifetime of this Session; a settings change after
    // start() won't retroactively apply — the user already accepted that
    // tradeoff for the other settings-derived caches above.
    this.queueDispatchMode =
      userSettings.queueDispatchMode === "asap" ? "asap" : "wait";

    // Unify everything that appends to the Claude Code system-prompt preset
    // into ONE `systemPrompt.append`. Two sources can contribute: the session
    // goal (authoritative objective) and the workspace `systemPromptAppend`
    // (house-style steering). They must merge — emitting `systemPrompt` twice
    // in the Options literal would make the later key silently clobber the
    // earlier (object-literal duplicate-key semantics), dropping one of them.
    const combinedSystemPromptAppend = joinSystemPromptAppends([
      // An ended goal (achieved, or stopped by its own limit) is not put back
      // in front of the model on restart/resume — only an active one.
      this.goal.goal && !this.goal.achieved ? this.goalSystemPromptAppend() : "",
      this.systemPromptAppend,
    ]);
    const systemPromptOption = buildSystemPromptOption(combinedSystemPromptAppend);

    // DB-backed programmatic subagents for this workspace (A-P3.8). Fed to the
    // SDK via Options.agents; undefined when none, so the file-based agents
    // path is untouched. Best-effort — a DB read failure just yields no
    // programmatic agents rather than blocking session start.
    const dbAgents = await loadDbAgentsForOptions(this.cwd).catch(() => undefined);

    // SDK 0.3.275 `Options.projectConfigRoot`: when `this.cwd` is itself a
    // git worktree of a registered root (e.g. a session opened via the
    // "worktrees" overlay), point project-settings/hooks/.mcp.json loading
    // back at the trusted root rather than the worktree's own checkout — see
    // `projectConfigRootFor`'s doc for why. `null` (the common case: cwd IS
    // the root) omits the option so the SDK default (load from cwd) applies.
    const projectConfigRoot = await projectConfigRootFor(this.cwd).catch(() => null);

    // Account-switcher (see `accounts-store.ts`). When the user has
    // configured one or more accounts and picked an active one, build a
    // scrubbed env that injects exactly that profile's credential — and
    // freeze the profile id on `this` so the live session keeps the auth
    // it spawned under, even if the user flips the global "active"
    // pointer mid-conversation. When no profile is configured the SDK
    // inherits process.env (pre-account-switcher behavior preserved
    // byte-for-byte).
    let activeProfile: AccountProfile | null = null;
    try {
      activeProfile = await this.resolveAccountProfile();
    } catch {
      // Disk read failed (corrupt JSON, perms). Fall through to ambient
      // env — refusing to start a session over an accounts.json glitch
      // would block the user from the obvious recovery (open /usage
      // and re-add).
      activeProfile = null;
    }
    this.accountProfileId = activeProfile?.id ?? null;
    this.activeProfileExpiresAt = activeProfile?.expiresAt ?? null;
    // `buildEnvForProfile` is async: it provisions a per-profile
    // config dir (with the profile's `.credentials.json`) and sets
    // `CLAUDE_CONFIG_DIR` to it — the only mechanism we've found that
    // actually routes billing to the chosen account. Env-only
    // injection of `CLAUDE_CODE_OAUTH_TOKEN` is silently overridden by
    // the SDK's macOS Keychain credential lookup. See
    // `provisionProfileConfigDir` in `accounts-store.ts`.
    const envOverride = activeProfile ? await buildEnvForProfile(activeProfile) : null;
    // Freeze for off-band queries (recap) — see `envOverride` field doc.
    this.envOverride = envOverride;
    // CC 2.1.316 parity — "Added CLAUDE_CODE_DISABLE_ULTRATHINK, which turns
    // the ultrathink keyword off". Same env the engine ends up with: the
    // query env plus each settings scope's `env` block (user < project <
    // local); restricted sessions count the query env only. See
    // `resolveUltrathinkDisabled`.
    this.ultrathinkDisabled = await resolveUltrathinkDisabled({
      queryEnv: buildQueryEnv(envOverride, this.restrictedMode),
      restricted: Boolean(this.restrictedMode),
      userSettings,
      readScope: (scope) => readSettings(scope, this.cwd),
    });

    // Cache the effective advisor on `this` so the client can prime its
    // optimistic mirror via GET /api/sessions/[id]/advisor — the SDK's
    // `system:init` message doesn't carry advisorModel, so without this
    // the SessionCard would always render "No advisor" even when the user's
    // settings.json sets one (i.e. the recommended Sonnet-main / Opus-
    // advisor setup). Updates flow through `setAdvisorModel` to keep this
    // in lock-step with the flag-layer override during the session.
    if (typeof userSettings.advisorModel === "string") {
      this.advisorModel = userSettings.advisorModel;
    }

    // Proactively clear the advisor when the persisted model is incompatible
    // with it. This handles the case where the user switched to an
    // incompatible model in a *previous* session (setModel() cleared it for
    // that session's turns, but the user may have the advisor re-enabled
    // between sessions, or the model was set at DB level without going
    // through setModel). Fable-class models reject any advisor tool in the
    // API request (400: "cannot be used as an advisor when the request model
    // is 'claude-fable-*'"). Clearing here — before options/settings are
    // built — prevents the first user message from failing.
    //
    // We also delete the key from the in-memory `userSettings` object so
    // that the `options.settings` spread below (which forwards advisorModel
    // to the SDK flag layer) doesn't seed the incompatible value.
    if (this.advisorModel && this.model?.includes("fable")) {
      const previousAdvisor = this.advisorModel;
      this.advisorModel = undefined;
      delete (userSettings as ClaudeSettings).advisorModel;
      // Best-effort disk clear so subsequent sessions also start clean.
      // CC 2.1.323 — re-read right before writing instead of writing the
      // copy read at the top of start(): that copy is several awaits old, so
      // writing it back could undo a hand edit to settings.json made
      // meanwhile, or recreate a file deleted meanwhile. Only the
      // `advisorModel` key is removed, and only if the file still has it.
      // CC 2.1.330 — under the file's lock, like every settings writer.
      void withSettingsLock("user", this.cwd, async () => {
        const fresh = await readSettings("user", this.cwd);
        if (!Object.hasOwn(fresh, "advisorModel")) return;
        delete fresh.advisorModel;
        await writeSettings("user", this.cwd, fresh);
      }).catch((err) => {
        console.error("[session.start] advisor-fable-incompatible clear failed", err);
      });
      // We don't broadcast here synchronously; the SSE client subscribes
      // after start() returns. Instead, schedule it after the session_ready
      // broadcast so the client's event handler is live.
      setImmediate(() => {
        this.broadcast({
          type: "advisor_disabled_on_model_change",
          previousAdvisor,
          newModel: this.model,
        });
      });
    }

    // MCP servers the engine would not load by itself: Claudius's user/local
    // scopes (settings files, which the engine never reads `mcpServers` from)
    // and, under an account profile, the terminal CLI's `~/.claude.json`
    // (the profile's CLAUDE_CONFIG_DIR has its own). See `bridgedMcpServers`.
    // A restricted session ignores settings files, so it gets none.
    let bridgedMcp: Record<string, McpServerConfig> = {};
    if (!this.restrictedMode) {
      try {
        bridgedMcp = (await bridgedMcpServers(
          this.cwd,
          buildQueryEnv(envOverride, this.restrictedMode).CLAUDE_CONFIG_DIR,
        )) as Record<string, McpServerConfig>;
      } catch (err) {
        console.error("[session.start] reading MCP server config failed", err);
      }
    }

    const options: Options = {
      cwd: this.cwd,
      model: this.model,
      // Account-switcher env injection, plus `CLAUDE_CODE_ENABLE_TODO_TOOLS`
      // (CC 2.1.268 parity fix — see the `TODO_TASK_TOOL_NAMES` doc comment:
      // `allowedTools` alone does NOT keep TodoWrite/TaskCreate/TaskGet/
      // TaskUpdate/TaskList registered on Opus 4.8+/Sonnet 5+/Fable 5+/
      // Mythos 5+; the engine's tool-gate checks the env var directly, not
      // `allowedTools`). When a profile is active, the SDK sees a scrubbed
      // env (no stray auth vars) plus the single one this profile dictates;
      // otherwise it's a full copy of `process.env`. Either way we always
      // pass `env` now (rather than omitting it when no profile is active)
      // because `Options.env` REPLACES the subprocess env wholesale when
      // set (SDK contract) — there's no way to inject a single var without
      // supplying the rest.
      env: buildQueryEnv(envOverride, this.restrictedMode),
      // In-process MCP server exposing a single tool the agent calls to
      // report that the session goal is done (see `/goal`, GoalBanner). The
      // tool runs in this process, so its handler can broadcast straight to
      // SSE subscribers. Registered unconditionally — harmless when no goal is
      // set (the agent is only told to use it when a goal exists).
      mcpServers: { ...bridgedMcp, claudius_goal: this.buildGoalMcpServer() },
      // Bridged servers carry `headers` / `env` secrets: send them over stdin
      // rather than on the `--mcp-config` command line, which any user of the
      // machine can read. Claudius runs the bundled Claude Code, which
      // supports this. Omitted with nothing to bridge, so that path is as
      // before.
      ...(Object.keys(bridgedMcp).length > 0 ? { mcpServersDelivery: "initialize" as const } : {}),
      // Single system-prompt spread combining the session goal + workspace
      // systemPromptAppend (see `combinedSystemPromptAppend` above and
      // `buildSystemPromptOption`'s doc comment for the SDK 0.3.265
      // `snapshot: false` trade-off). Omitted entirely when neither is set, so
      // the no-extras path stays byte-identical to the SDK default.
      ...(systemPromptOption ? { systemPrompt: systemPromptOption } : {}),
      // DB-backed programmatic subagents (A-P3.8). Merged into the agent set
      // the model can invoke via the Agent tool; programmatic agents take
      // precedence over same-named file-based ones. Omitted when there are
      // none so the file-only path is byte-identical to before.
      ...(dbAgents ? { agents: dbAgents } : {}),
      // Main-thread agent (SDK `--agent`). When set, the agent's system
      // prompt, tools, and model apply to the main conversation — note the
      // agent's own model takes precedence over `model` above. Omitted when
      // unset so the default agent is used.
      ...(this.agent ? { agent: this.agent } : {}),
      // Hard spend cap. When set, the SDK stops the turn and returns an
      // `error_max_budget_usd` result once cumulative cost exceeds it. Only
      // forwarded when a positive number so 0/undefined means "no cap".
      ...(typeof this.maxBudgetUsd === "number" && this.maxBudgetUsd > 0
        ? { maxBudgetUsd: this.maxBudgetUsd }
        : {}),
      // Soft token budget the model paces against (advisory; doesn't force-stop
      // the turn the way maxBudgetUsd does). Only forwarded when positive.
      ...(typeof this.taskBudgetTokens === "number" && this.taskBudgetTokens > 0
        ? { taskBudget: { total: this.taskBudgetTokens } }
        : {}),
      // Hard cap on agentic turns — the query stops at the limit. Only
      // forwarded when positive so 0/undefined means "no turn cap".
      ...(typeof this.maxTurns === "number" && this.maxTurns > 0
        ? { maxTurns: this.maxTurns }
        : {}),
      // Fallback model — the SDK switches to this if the primary model is
      // unavailable or errors (overload, model_not_found). Omitted when unset.
      ...(this.fallbackModel ? { fallbackModel: this.fallbackModel } : {}),
      // Sandbox shell commands. autoAllowBashIfSandboxed avoids permission
      // hammering once the sandbox is on; failIfUnavailable:false lets it
      // degrade gracefully where the sandbox is unavailable (e.g. Linux without
      // bubblewrap) rather than failing the
      // whole query. The SDK leaves the actual access policy to the existing
      // Bash/WebFetch permission rules.
      // sandboxFilesystemDisabled (CC 2.1.216) only has an effect nested under
      // an enabled sandbox — skips the filesystem isolation layer while
      // leaving network egress control (and autoAllowBashIfSandboxed /
      // failIfUnavailable degradation) in place.
      ...(this.sandboxEnabled
        ? {
            sandbox: {
              enabled: true,
              autoAllowBashIfSandboxed: true,
              failIfUnavailable: false,
              ...(this.sandboxFilesystemDisabled
                ? { filesystem: { disabled: true } }
                : {}),
              // CC 2.1.341 — sandboxed commands no longer read saved logins
              // (~/.ssh keys, ~/.aws, gcloud, …) by default. The workspace's
              // "Let sandboxed commands read saved logins" turns that off.
              ...(this.sandboxAllowSavedLogins
                ? { credentials: { preset: "none" as const } }
                : {}),
              // SDK 0.3.346 — macOS: let sandboxed commands `git clone` /
              // `git init` in the working directory (the sandbox otherwise
              // keeps git hooks/config read-only there). Linux/WSL ignore it.
              ...(this.sandboxAllowNewRepositories
                ? { allowNewRepositories: true }
                : {}),
              // CC 2.1.219 — network egress allow-list. `allowedDomains`
              // names the hosts the sandboxed process may reach;
              // `strictAllowlist` makes that list exhaustive (deny everything
              // else) rather than additive. Only nested when at least one is
              // set, and only under an enabled sandbox.
              ...((this.sandboxNetworkAllowedDomains?.length ?? 0) > 0 ||
              this.sandboxNetworkStrictAllowlist
                ? {
                    network: {
                      ...(this.sandboxNetworkAllowedDomains?.length
                        ? { allowedDomains: this.sandboxNetworkAllowedDomains }
                        : {}),
                      ...(this.sandboxNetworkStrictAllowlist
                        ? { strictAllowlist: true }
                        : {}),
                    },
                  }
                : {}),
            },
          }
        : {}),
      // 1M-token context window beta (Sonnet 4/4.5). Omitted unless explicitly
      // enabled — it raises cost substantially. The SDK ignores the beta on
      // models that don't support it, so gating is advisory (the WorkspaceForm
      // notes the Sonnet requirement).
      ...(this.enable1mContext ? { betas: ["context-1m-2025-08-07" as const] } : {}),
      // Ephemeral sessions: only forward persistSession when explicitly false
      // so the SDK's default (persist) is untouched otherwise.
      ...(this.persistSession === false ? { persistSession: false } : {}),
      // Extra directories the agent may read/write beyond cwd. Only forwarded
      // when non-empty so the default (cwd-only) is preserved otherwise.
      ...(this.additionalDirectories && this.additionalDirectories.length > 0
        ? { additionalDirectories: this.additionalDirectories }
        : {}),
      // SDK 0.3.275: redirect project-settings/hooks/.mcp.json loading back
      // to the trusted root when cwd is a worktree of one — see
      // `projectConfigRoot` above and `projectConfigRootFor`'s doc. Omitted
      // (SDK default: load from cwd) when cwd IS the root.
      ...(projectConfigRoot ? { projectConfigRoot } : {}),
      // (workspace systemPromptAppend is merged into the unified `systemPrompt`
      // spread above, alongside any session goal — see combinedSystemPromptAppend.)
      // Custom plan-mode workflow body. The SDK only consults this in plan
      // mode; harmless to pass otherwise. Omitted when empty so the default
      // plan workflow applies. Trimmed to treat whitespace-only as unset.
      ...(this.planModeInstructions && this.planModeInstructions.trim()
        ? { planModeInstructions: this.planModeInstructions }
        : {}),
      permissionMode: this.permissionMode,
      // Restricted mode (2.1.248 `--restricted`): block the command/code
      // tools + WebFetch outright via disallowedTools (not just at the
      // canUseTool prompt). Omitted otherwise so the SDK default (no
      // disallow list) is preserved. permissionMode is already coerced off
      // bypassPermissions in the constructor / setPermissionMode.
      ...(this.restrictedMode
        ? { disallowedTools: RESTRICTED_MODE_DISALLOWED_TOOLS }
        : {}),
      abortController: this.abortController,
      canUseTool: this.canUseTool,
      // SDK 0.3.339 — where auto mode's safety check can't run (e.g. behind a
      // gateway that drops it), route the call to `canUseTool` (marked
      // `autoModeUnchecked`) instead of refusing it. Safe here: every call
      // that reaches `canUseTool` parks a card for a person (no host-side
      // auto-allow besides the internal goal tool, which isn't an auto-mode
      // call), and drains resolve as deny.
      askWhenAutoModeCannotCheck: true,
      // MCP elicitation (form input / URL sign-in). Without a handler the SDK
      // declines every elicitation, so a server that asks the user to sign in
      // just fails. See `onElicitation`.
      onElicitation: this.onElicitation,
      includePartialMessages: true,
      // CC 2.1.271 — emit hook_started/hook_progress/hook_response for ALL
      // hook events (PreToolUse, UserPromptSubmit, SessionEnd, …), not just
      // SessionStart/Setup, so the status line can show "Running <event> hook".
      includeHookEvents: true,
      // SDK 0.3.246: declare that this consumer renders its own per-task
      // stop control. Claudius already ships exactly that affordance —
      // `stopTask()` below (wired to `POST /api/sessions/[id]/stop-task`)
      // targets a single Bash/subagent task via `query.stopTask(taskId)`,
      // and BackgroundTasksPanel renders a stop button per task plus a
      // "stop all" that fans out over every stoppable task id
      // (collectStoppableTaskIds). Without this flag, the SDK fails closed
      // on the open-input (interactive) session this class always runs —
      // `interrupt()` (the composer's Stop button) kills every running
      // background agent/workflow along with the current turn, on the
      // theory that a spared runaway task would otherwise be unstoppable.
      // That's no longer true here, so declaring it lets Stop abort only
      // the current turn and leaves backgrounded work running until the
      // user explicitly stops it via the panel — matching the existing UI's
      // implied contract. (The SDK still fails closed on a *closed-input*
      // one-shot run, which Claudius's interactive sessions never are.)
      perTaskStopAffordance: true,
      // Forward subagent text and thinking blocks as assistant/user
      // messages with `parent_tool_use_id` set. Without this, SDK 0.3.152+
      // only emits subagent `tool_use` / `tool_result` blocks (enough for a
      // heartbeat counter) — the TaskBlock would then never have any
      // inner-message content to expand into, leaving the user staring at
      // the "Subagent working…" placeholder for the full run. With this
      // flag the SDK forwards the full subagent conversation so the
      // expanded TaskBlock renders the nested transcript the same way the
      // top-level chat renders the parent.
      forwardSubagentText: true,
      // Ask the SDK to emit periodic AI-generated progress summaries for
      // running subagents (foreground + background). Every ~30s the SDK
      // forks the subagent to produce a short present-tense status (e.g.
      // "Analyzing authentication module"), delivered on `task_progress`
      // via the `summary` field — which the client threads onto TaskInfo
      // and the BackgroundTasksPanel renders. The fork reuses the
      // subagent's model + prompt cache, so cost is typically minimal.
      agentProgressSummaries: true,
      // Ask the SDK to emit a predicted next-user-prompt (`prompt_suggestion`
      // message) after each turn's result. The client already threads these
      // into `promptSuggestions` state and renders them as clickable chips
      // (PromptSuggestions). Suggestions ride the parent's prompt cache so
      // they're nearly free, and the SDK self-suppresses on the first turn,
      // after API errors, and in plan mode. On by default; users turn them off
      // via the SDK's `promptSuggestionEnabled` user setting (Settings → Chat,
      // or the env gate CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=false). The
      // `promptSuggestions` fallback honors files written before the rename.
      promptSuggestions:
        (userSettings.promptSuggestionEnabled ?? userSettings.promptSuggestions) !== false,
      // Forward Settings-level flags through the inline `settings` option —
      // anything that lives in the `Settings` type (not `Options`) needs an
      // explicit hand-off when we want the value at the SDK's *flag* layer
      // rather than the *user/project/local* layer. The SDK does load
      // filesystem settings by default (settingSources unset ⇒ all sources;
      // sdk.d.ts ~1834), but the account-switcher above can re-point
      // `CLAUDE_CONFIG_DIR` at a per-profile directory — and the SDK's
      // auto-load follows that env, so a value in `~/.claude/settings.json`
      // (what `readSettings("user")` here resolves) may NOT be the file the
      // SDK actually reads under an active profile. Forwarding here puts
      // the value at the flag layer, which sits above all filesystem layers
      // in precedence — so the choice surfaced in the global Settings page
      // takes effect even when the SDK's disk path has diverged from ours.
      //
      // Adding or removing a key here? Update USER_SCOPE_WINS_SETTING_KEYS
      // in lib/shared/setting-override.ts too: /settings uses it to avoid
      // saying a project/local value overrides one these keys pin (CC 2.1.327).
      //
      // Both forwarded values share the same `settings` key, so we build
      // ONE object: an earlier `settings: {...}` spread would be clobbered
      // by a later one (object-literal duplicate-key semantics).
      //
      //   • includeCoAuthoredBy — Git trailer toggle (Settings → Git).
      //   • advisorModel — advisor escalation model (Settings → Model &
      //     behavior). Picker lives both on the SessionCard and on the
      //     global Settings page; values are constrained to those three
      //     via lib/shared/advisor.ts but we forward whatever string the
      //     user has (advanced users can hand-edit settings.json).
      //   • workflowSizeGuideline (SDK 0.3.219) — advisory "ultracode"
      //     (Dynamic Workflows) fan-out size (Settings → Model & behavior).
      //     Validated against the SDK's four literals here — unlike
      //     advisorModel, a hand-edited garbage value has no sensible
      //     fallback for the SDK to trust, so we drop it rather than
      //     forward it verbatim.
      //   • crossSessionInbound (Claude Code 2.1.224) — receive policy for
      //     inbound cross-session `SendMessage` peer turns (Settings →
      //     Collaboration). Validated against the SDK's three literals, same
      //     reasoning as workflowSizeGuideline: a garbage value has no
      //     sensible SDK fallback, so we drop it rather than forward it.
      ...(typeof userSettings.includeCoAuthoredBy === "boolean" ||
      typeof userSettings.advisorModel === "string" ||
      isWorkflowSizeGuideline(userSettings.workflowSizeGuideline) ||
      isCrossSessionInbound(userSettings.crossSessionInbound)
        ? {
            settings: {
              ...(typeof userSettings.includeCoAuthoredBy === "boolean"
                ? { includeCoAuthoredBy: userSettings.includeCoAuthoredBy }
                : {}),
              ...(typeof userSettings.advisorModel === "string"
                ? { advisorModel: userSettings.advisorModel }
                : {}),
              ...(isWorkflowSizeGuideline(userSettings.workflowSizeGuideline)
                ? { workflowSizeGuideline: userSettings.workflowSizeGuideline }
                : {}),
              ...(isCrossSessionInbound(userSettings.crossSessionInbound)
                ? { crossSessionInbound: userSettings.crossSessionInbound }
                : {}),
            },
          }
        : {}),
      // Track file edits so the user can rewind the working tree to its
      // state at any prior user message via Query.rewindFiles() (see the
      // `rewindFiles` method + POST /api/sessions/[id]/rewind). The SDK
      // snapshots files before each modification; cleanup follows the
      // `cleanupPeriodDays` setting (default 30d).
      enableFileCheckpointing: true,
      // TodoWrite/TaskCreate/TaskGet/TaskUpdate/TaskList: additive
      // auto-approve only, NOT what keeps these tools registered — see the
      // `TODO_TASK_TOOL_NAMES` doc comment above for the CC 2.1.268 parity
      // correction. The actual fix (CLAUDE_CODE_ENABLE_TODO_TOOLS=1) is in
      // the `env` field above. Kept here because it's harmless and still
      // auto-approves these tools once they exist (no special-cased
      // `canUseTool` handling on them, so this doesn't change any existing
      // permission-prompt behavior).
      allowedTools: SESSION_ALLOWED_TOOLS,
      // Opt into adaptive extended thinking explicitly so the agent
      // emits the full reasoning text in `thinking` blocks. Without
      // this, recent SDK builds default to a `display: 'omitted'`
      // shape on short turns and the chat surface renders empty
      // Thinking blocks. Leaving `display` unset means "full text"
      // (the alternatives — 'summarized' / 'omitted' — both hide it).
      //
      // The chat verbosity selector (see `lib/shared/verbose.ts`) gates
      // whether `thinking` blocks render in the middle pane — but the SDK
      // setting stays at adaptive/full because the blocks still need to
      // arrive over the wire to be available for the "verbose" level and
      // the right-rail's Tools/thinking row. Hiding thinking is purely a
      // client-side filter.
      thinking: { type: "adaptive" },
      // Tell the model to emit HTML (not markdown) in option `preview` fields,
      // so the AskUserQuestion modal can render rich previews (mockups, code
      // snippets, configuration examples) directly in the browser. Default
      // is markdown, which the CLI shows in a monospace box.
      toolConfig: {
        askUserQuestion: { previewFormat: "html" },
      },
      // Observe the agent's working-directory transitions and surface a
      // "worktree" badge when it leaves the session root — otherwise the
      // user's "current changed files" won't reflect what the agent touched.
      //
      // Two signals feed `broadcastCwd` (deduped):
      //   1. `CwdChanged` — the SDK's own cwd move (fires when Claude Code
      //      spins up a worktree as part of normal operation).
      //   2. PreToolUse path heuristic — a mutating file tool whose target
      //      path lives under `<root>/.claude/worktrees/<name>/` means edits
      //      aren't landing in the user's checkout, so we flag the worktree.
      //      This is what catches harness-level `EnterWorktree`, which does
      //      NOT emit `CwdChanged`.
      //
      // DO NOT register a `WorktreeCreate`/`WorktreeRemove` hook to drive this.
      // Those are creation *extension points*, not observers: the SDK delegates
      // worktree creation to the hook and REQUIRES it to return
      // `hookSpecificOutput.worktreePath`. A passive `{ continue: true }`
      // handler makes `EnterWorktree` fail outright ("hook succeeded but
      // returned no worktree path"). Verified the hard way.
      //
      // Hooks return `{ continue: true }` so we never block the agent, and
      // programmatic hooks merge with any user settings.json hooks.
      hooks: {
        PreToolUse: [
          {
            hooks: [
              async (input) => {
                const pre = input as PreToolUseHookInput;
                // Worktree detection (signal #2 above).
                const ti = (pre.tool_input ?? {}) as {
                  file_path?: string;
                  notebook_path?: string;
                };
                const target = ti.file_path ?? ti.notebook_path;
                if (
                  typeof target === "string" &&
                  ["Edit", "Write", "MultiEdit", "NotebookEdit"].includes(
                    pre.tool_name ?? "",
                  )
                ) {
                  const wt = worktreeRootFromPath(target);
                  if (wt) this.broadcastCwd(wt, "worktree");
                }
                // Mid-turn reminder drain (parity features 29, 35, 40). Any
                // queueMidTurnReminder() since the previous tool call gets
                // threaded into the agent's context here, before it sees
                // the next tool result. Wrapped in hookSpecificOutput per
                // the SDK's PreToolUseHookSpecificOutput shape.
                const additionalContext = takeMidTurnReminders(this);
                if (additionalContext) {
                  return {
                    continue: true,
                    hookSpecificOutput: {
                      hookEventName: "PreToolUse",
                      additionalContext,
                    },
                  };
                }
                return { continue: true };
              },
            ],
          },
        ],
        // Snapshot the on-disk content right after Claude finishes an
        // Edit/Write/MultiEdit/NotebookEdit so the next-turn drain in
        // `sendInput` can detect post-write rewrites by a formatter, linter,
        // or a manual user edit (CLI parity, feature 29-linter-modified-file).
        // We hash whatever is on disk now — for Edit/MultiEdit the SDK's
        // `tool_input` only carries `old_string→new_string` pairs, so a
        // disk read is the only way to capture "what Claude actually left".
        // Best-effort IO: missing/unreadable/binary files are silently
        // skipped (no entry stored ⇒ no reminder fires next turn).
        PostToolUse: [
          {
            hooks: [
              async (input) => {
                const post = input as PostToolUseHookInput;
                if (
                  !["Edit", "Write", "MultiEdit", "NotebookEdit"].includes(
                    post.tool_name ?? "",
                  )
                ) {
                  return { continue: true };
                }
                const ti = (post.tool_input ?? {}) as {
                  file_path?: string;
                  notebook_path?: string;
                };
                const target =
                  typeof ti.file_path === "string"
                    ? ti.file_path
                    : typeof ti.notebook_path === "string"
                    ? ti.notebook_path
                    : null;
                if (!target) return { continue: true };
                try {
                  const buf = await fsp.readFile(target);
                  const hex = createHash("sha256").update(buf).digest("hex");
                  // Last write wins per path: a subsequent edit in the same
                  // turn replaces the prior hash so the diff at next-turn
                  // drain reflects "post-last-write vs now".
                  this.postWriteSnapshots.set(target, hex);
                } catch {
                  // File gone, unreadable, or binary-special — leaving the
                  // map untouched means no false reminder fires next turn.
                }
                return { continue: true };
              },
            ],
          },
        ],
        CwdChanged: [
          {
            hooks: [
              async (input) => {
                const hook = input as CwdChangedHookInput;
                const cwd = hook.new_cwd;
                if (typeof cwd === "string" && cwd.length > 0) {
                  this.broadcastCwd(cwd, hook.agent_id ? "subagent" : "cd");
                }
                return { continue: true };
              },
            ],
          },
        ],
        // Observe model switches this session's own code can't otherwise see
        // (SDK 0.3.251) — see `resolvePostModelSwitchHook`'s doc comment
        // above for the full decision rationale (`this` closure only does
        // the side effects: persist + broadcast).
        //
        // NOT registering `PreModelSwitch`: per the `WorktreeCreate`/
        // `WorktreeRemove` precedent above, an event whose contract is more
        // than a passive observer (here: `permissionDecision` — allow/deny/
        // ask) risks breaking the extension point if handled incompletely.
        // `PostModelSwitch`'s only output is informational
        // (`additionalContext`), so it's safe as a pure observer.
        PostModelSwitch: [
          {
            hooks: [
              async (input) => {
                const action = resolvePostModelSwitchHook(
                  input as PostModelSwitchHookInput,
                  this.model,
                );
                if (!action) return { continue: true };
                this.model = action.model;
                // CC 2.1.299 parity — a fallback / resume / out-of-band
                // switch can land on a model without auto-mode support just
                // as a picker switch can; same check as `setModel`.
                const autoModeOffFor = await this.leaveAutoIfModelUnsupported(action.model);
                this.broadcast({
                  type: "model_changed",
                  model: action.model,
                  source: action.source,
                  ...(autoModeOffFor ? { autoModeOffFor } : {}),
                });
                // The model just moved underneath us without going through
                // `setModel()` — most importantly on `source: "resume"`,
                // where the SDK resolves the model from the transcript and
                // it can disagree with the advisor re-armed from
                // settings.json. Drop an incompatible advisor now rather
                // than letting the next turn 400. See
                // `enforceAdvisorModelCompatibility`.
                await this.enforceAdvisorModelCompatibility(action.model);
                if (action.persist) {
                  try {
                    await upsertSession({
                      id: this.id,
                      cwd: this.cwd,
                      model: action.model,
                      title: this.title,
                    });
                  } catch {
                    // Non-fatal: the broadcast already updated the client.
                  }
                }
                return { continue: true };
              },
            ],
          },
        ],
      },
      // Pin the session id so the SDK names its on-disk JSONL with our id.
      // This makes Claudius web ids match the TUI: `claude --resume <id>`
      // resolves the same conversation. The SDK forbids `sessionId` together
      // with `resume` (it'd be ambiguous), so only set it for new sessions.
      ...(this.resumeFrom ? { resume: this.resumeFrom } : { sessionId: this.id }),
      ...(this.resumeAt ? { resumeSessionAt: this.resumeAt } : {}),
    };
    // Resolve the resumed JSONL before anything can read it: `subscribe()`
    // and the stream route echo it on every `ready`.
    if (this.resumeFrom) {
      this.resumedTranscriptFile = await findResumedTranscriptPath(this.resumeFrom, this.cwd).catch(
        () => undefined,
      );
    }
    this.query = query({ prompt: this.inputQueue, options });
    const transcriptPath = this.resumedTranscriptPath();
    this.broadcast({
      type: "ready",
      sessionId: this.id,
      ...(this.agent ? { agent: this.agent } : {}),
      ...(this.fallbackModel ? { fallbackModel: this.fallbackModel } : {}),
      ...(transcriptPath ? { transcriptPath } : {}),
      ...(this.accountProfileId && this.accountProfileLabel
        ? {
            account: {
              id: this.accountProfileId,
              label: this.accountProfileLabel,
              ...(this.accountDriftFromActive
                ? { driftFromActive: this.accountDriftFromActive }
                : {}),
            },
          }
        : {}),
    });
    if (this.title) this.broadcast({ type: "session_title", title: this.title });
    if (this.goal.goal) this.broadcastGoal();
    if (sessLoadDebug()) {
       
      console.log("[sess-load] start.complete", {
        id: this.id,
        resumeFrom: this.resumeFrom ?? null,
        bufferLen: this.buffer.length,
        title: this.title ?? null,
      });
    }
    void this.consume();
    // CC 2.1.299 parity — a session can also START in auto on a model that
    // doesn't support it: a reap → resume (or a fresh create) takes the
    // workspace default mode, which may be `auto`, not the `default` that
    // `leaveAutoIfModelUnsupported` left the previous instance in. The
    // engine drops to `default` on its side; without this our mode pill and
    // `getRebuildOpts()` would keep claiming auto. Fire-and-forget — the
    // catalog resolves with the CLI's initialization handshake, which
    // `start()` doesn't wait for — and re-read the model at resolution so
    // a switch in the meantime is checked against the model actually set.
    // With no explicit pick, check the model the SDK resolved (`sdkModel`).
    // No notice: nothing changed under the user, `subscribe()`'s
    // `mode_changed` re-emit just paints the right pill.
    if (this.permissionMode === "auto") {
      const q = this.query;
      void q
        .supportedModels()
        .then((models) =>
          this.query === q ? this.leaveAutoIfModelUnsupported(this.model ?? this.sdkModel, models) : undefined,
        )
        .catch(() => {});
    }
    // Start watching the on-disk JSONL so external writers (CLI `claude
    // --resume <id>`) trigger a resync that broadcasts new turns to all
    // open browser tabs without a manual refresh.
    this.startJsonlWatcher();
    this.warnIfTranscriptDirBroken();
    // Auto-drain any items that were sitting in the queue when the server
    // came back up (or when this session was reaped while idle and is now
    // being revived). The whole point of moving the queue server-side: even
    // if the user never reopens the tab, queued messages will eventually
    // run. `flushQueueIfIdle` guards on `getStatus() === "idle"`, so if a
    // resumed turn is somehow already running we'll skip and the result-
    // handler drain picks it up later.
    //
    // CC 2.1.316 parity — "Self-hosted runner: Fixed a message sent while
    // Claude was working being answered after a Stop, once the session's
    // process had been replaced": rows the user stopped behind stay queued
    // (`unlessHeld`), just as the replaced Session would have left them.
    void this.drainQueueOnStart().catch(() => {});
  }

  /**
   * The drain at the end of `start()` (see the comment there). CC 2.1.316
   * parity — `unlessHeld`: a head the user stopped behind (`interrupt`)
   * stays queued, so a replacement Session never answers it on its own.
   */
  private drainQueueOnStart(): Promise<void> {
    return this.flushQueueIfIdle({ unlessHeld: true });
  }

  /**
   * CC 2.1.354 parity — a broken link or a file where this project's
   * transcript folder should be (under ~/.claude/projects) stops every save
   * silently; the SDK only reports full-disk failures, at exit, without a
   * path. Check once per Session and warn, naming the entry.
   */
  private transcriptDirChecked = false;
  private warnIfTranscriptDirBroken(): void {
    if (this.transcriptDirChecked) return;
    this.transcriptDirChecked = true;
    void findTranscriptDirProblem(projectRoot(this.cwd), pathJoin(homedir(), ".claude"))
      .then((problem) => {
        if (!problem) return;
        this.broadcast({
          type: "sdk",
          message: {
            type: "system",
            subtype: "informational",
            level: "warning",
            content: transcriptDirProblemNotice(problem),
            uuid: `transcript-dir-${this.id}`,
            session_id: this.id,
          } as unknown as SDKMessage,
        });
      })
      .catch(() => {});
  }

  private startJsonlWatcher(): void {
    if (this.jsonlWatcher) return;
    const dir = projectRoot(this.cwd);
    const target = `${this.id}.jsonl`;
    try {
      // Watch the parent directory rather than the file directly: the file
      // may not exist yet for a brand-new session, and atomic-rename writes
      // (some editors do this) replace the inode, breaking a file-level
      // watch. Filtering by filename in the listener gives us a reliable
      // signal regardless.
      this.jsonlWatcher = watchFs(dir, { persistent: false }, (_event, filename) => {
        if (filename !== target) return;
        this.scheduleJsonlResync();
      });
      this.jsonlWatcher.on("error", () => {
        // Best-effort — losing the watcher just means we're back to
        // refresh-driven resync. Don't crash the session.
        this.stopJsonlWatcher();
      });
    } catch {
      // Directory might not exist on first-ever boot; the SDK creates it
      // when it writes the session JSONL. The next subscribe() call still
      // does a best-effort resyncFromDisk, so we're not stuck.
    }
  }

  private stopJsonlWatcher(): void {
    if (this.jsonlResyncTimer) {
      clearTimeout(this.jsonlResyncTimer);
      this.jsonlResyncTimer = null;
    }
    if (this.jsonlWatcher) {
      try {
        this.jsonlWatcher.close();
      } catch {
        // ignore
      }
      this.jsonlWatcher = null;
    }
  }

  private scheduleJsonlResync(): void {
    // Coalesce bursty filesystem events. The SDK writes one JSONL line per
    // SDK message; a single user prompt produces several events back to
    // back. 200ms is comfortably below human-noticeable latency and well
    // above the OS event burst window.
    if (this.jsonlResyncTimer) clearTimeout(this.jsonlResyncTimer);
    this.jsonlResyncTimer = setTimeout(() => {
      this.jsonlResyncTimer = null;
      if (this.jsonlResyncBusy) {
        // Another sync is already running — re-arm so we pick up anything
        // that lands after it finishes.
        this.scheduleJsonlResync();
        return;
      }
      void this.resyncFromDisk();
    }, 200);
  }

  async rename(title: string): Promise<{ ok: true; warning?: string } | { ok: false; error: string }> {
    const trimmed = title.trim();
    if (!trimmed) return { ok: false, error: "title required" };
    // The sessions index is authoritative — it works regardless of whether
    // the SDK's JSONL exists yet. If this throws we fail the whole
    // operation; the user sees the error and the title doesn't change.
    // Best-effort mirror to the SDK so external clients (the CLI's
    // `/rename`, other tooling) see it too.
    try {
      await setSessionTitle(this.cwd, this.id, trimmed);
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
    // CC 2.1.348 — the stored name changed: any title lookup already in
    // flight read the old one and must not apply it (see `titleSeq`).
    this.titleSeq += 1;
    // CC 2.1.309 parity — tell the running engine too, the way an IDE host
    // does (`rename_session` with source "host", which the CLI counts as a
    // user rename). Without it the live process keeps its generated name,
    // and that's what other sessions see. Feature-detected: the method is on
    // the SDK's Query at runtime but not in its public typings.
    const toldEngine = await this.renameInEngine(trimmed);
    let warning: string | undefined;
    try {
      await renameSession(this.id, trimmed, { dir: this.cwd });
      this.pendingTitleMirror = null;
    } catch (err) {
      // CC 2.1.319 parity — a transcript that exists but couldn't be written
      // (EACCES, ENOSPC, …) is not the "no JSONL yet" case below: unless the
      // engine took the name (and persists it itself), the CLI and
      // `--resume` keep the old one. Say so instead of a plain "Renamed".
      if (!toldEngine && !isMissingTranscriptError(err)) warning = RENAME_MAY_NOT_LAST_WARNING;
      // Non-fatal. The most common reason this fails is "no JSONL yet" for a
      // fresh session that hasn't completed a turn. CC 2.1.309 parity: the
      // JSONL `customTitle` is what the CLI, `--resume` and other sessions
      // read, so a name that only reached our index made the session show
      // up elsewhere under a generated name. Unless the engine took it (it
      // then persists the title itself), remember it and re-mirror at the
      // next turn boundary, once the JSONL exists (`flushPendingTitleMirror`).
      this.pendingTitleMirror = toldEngine ? null : trimmed;
    }
    this.title = trimmed;
    this.titleSeq += 1;
    this.broadcast({ type: "session_title", title: trimmed });
    return warning ? { ok: true, warning } : { ok: true };
  }

  /**
   * CC 2.1.309 — a rename whose JSONL write failed (made before the first
   * turn flushed) is re-sent to the SDK once a turn has completed. Retried on
   * each turn boundary until it lands or the user renames again; a later
   * successful `rename()` clears it. Fire-and-forget from the result handler.
   */
  private async flushPendingTitleMirror(): Promise<void> {
    const title = this.pendingTitleMirror;
    if (!title) return;
    try {
      await renameSession(this.id, title, { dir: this.cwd });
      if (this.pendingTitleMirror === title) {
        this.pendingTitleMirror = null;
      } else if (this.title && this.title !== title) {
        // A newer rename landed while this append was in flight; its own
        // append may have been written first, leaving ours as the last
        // custom-title line. Re-assert the current name.
        await renameSession(this.id, this.title, { dir: this.cwd }).catch(() => {});
      }
    } catch {
      // Still no JSONL (or a transient write error) — try again next turn.
    }
  }

  /**
   * Best-effort in-process rename through the SDK's `rename_session` control
   * request (source "host"). Returns whether the engine accepted it. Bounded
   * so a wedged control channel can't hang the rename route.
   */
  private async renameInEngine(title: string): Promise<boolean> {
    const q = this.query as
      | (Query & { renameSession?: (title: string, sessionId?: string) => Promise<unknown> })
      | null;
    if (!q || typeof q.renameSession !== "function") return false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        q.renameSession(title, this.id),
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error("rename_session timed out")), 5_000);
        }),
      ]);
      return true;
    } catch {
      return false;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  private canUseTool: CanUseTool = (toolName, input, ctx) => {
    return new Promise<PermissionResult>((resolve) => {
      const requestId = randomUUID();

      // ── Internal goal tool — auto-allow, never prompt ─────────────────
      // `mcp__claudius_goal__report_goal_achieved` is our own in-process
      // plumbing, not a user-facing action. Surfacing an Allow/Deny card for
      // it would gate the celebratory "goal achieved" banner behind a click
      // (and confuse the user with a tool they never installed). Resolve
      // straight to allow with the input untouched.
      if (toolName.startsWith("mcp__claudius_goal__")) {
        resolve(hostDecided({ behavior: "allow", updatedInput: input as Record<string, unknown> }));
        return;
      }

      // ── CC 2.1.212 parity: session-wide WebSearch / subagent-spawn caps ──
      // Runaway-loop safety net, reimplemented from upstream's
      // CLAUDE_CODE_MAX_WEB_SEARCHES_PER_SESSION / _SUBAGENTS_ env vars as a
      // per-cwd Limits setting (see `toolBudgetLimits` field doc comment).
      // Only fires when the SDK actually routes this call through
      // canUseTool — a permission mode that skips the check entirely (e.g.
      // Bypass permissions) skips this cap too, same as it skips every other
      // permission decision.
      const budgetKind = toolBudgetKindFor(toolName);
      if (budgetKind) {
        // CC 2.1.212 — the per-cwd Limits setting wins, but fall back to
        // upstream's own `CLAUDE_CODE_MAX_*_PER_SESSION` env when it's unset.
        const cap =
          budgetKind === "webSearches"
            ? resolveCap(this.toolBudgetLimits.maxWebSearches, process.env.CLAUDE_CODE_MAX_WEB_SEARCHES_PER_SESSION)
            : resolveCap(this.toolBudgetLimits.maxSubagents, process.env.CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION);
        const decision = checkToolBudget(budgetKind, cap, this.toolBudgetUsed[budgetKind]);
        if (!decision.allowed) {
          resolve(hostDecided({ behavior: "deny", message: decision.message }));
          return;
        }
        this.toolBudgetUsed[budgetKind] += 1;
        // Falls through to the normal permission flow below — the cap is a
        // pre-check, not a replacement for the usual allow/ask/deny decision.
      }

      // ── CC 2.1.309: dangerous rm in Bypass permissions → deny at once ──
      // The engine still asks for a dangerous rm/rmdir in bypass mode (a
      // safety check no mode can auto-allow). Like Desktop and VS Code,
      // answer with an immediate deny plus a rewrite hint instead of parking
      // a card, so an unattended bypass session keeps going. The engine shows
      // the deny as the tool's error in the transcript. Skipped when a user
      // ask rule forced the prompt, and in every other mode. Decided on the
      // session's mode: ctx doesn't carry a subagent's own permissionMode,
      // so a bypass subagent under a non-bypass parent still gets the card.
      const rmDenial = bypassDangerousRmDenial({
        permissionMode: this.permissionMode,
        decisionReason: ctx.decisionReason,
        decisionReasonType: (ctx as { decisionReasonType?: unknown }).decisionReasonType,
        matchedAskRule: ctx.matchedAskRule,
      });
      if (rmDenial) {
        resolve(hostDecided({ behavior: "deny", message: rmDenial }));
        return;
      }

      // ── ExitPlanMode is the model's "ready to execute" signal ─────────
      // Don't show the generic Allow/Deny card — surface the plan in our own
      // overlay so the user can read it and decide. Accepting flips the
      // session out of plan mode (handled in resolvePlan); rejecting sends
      // a deny message back so the model can iterate.
      if (toolName === "ExitPlanMode") {
        const planText =
          typeof (input as { plan?: unknown }).plan === "string"
            ? ((input as { plan: string }).plan)
            : JSON.stringify(input, null, 2);
        const pending: PendingPlan = {
          requestId,
          toolUseId: ctx.toolUseID,
          plan: planText,
          raw: input as Record<string, unknown>,
          resolve,
        };
        this.pendingPlans.set(requestId, pending);
        this.broadcast({
          type: "plan_approval_request",
          requestId,
          toolUseId: ctx.toolUseID,
          plan: planText,
          raw: input as Record<string, unknown>,
        });
        this.broadcastTurnStatusIfChanged();
        ctx.signal.addEventListener("abort", () => {
          const p = this.pendingPlans.get(requestId);
          if (!p) return;
          this.pendingPlans.delete(requestId);
          // Clear the matching inbox row so the per-tab badge for an
          // aborted plan-approval doesn't linger as an orphan. Mirror of
          // resolvePlan() — see drainPendingDecisions for the full rationale.
          void notificationBus.markReadByRequestId(this.cwd, requestId);
          p.resolve({ behavior: "deny", message: "Aborted" });
          this.broadcastTurnStatusIfChanged();
        });
        return;
      }

      // ── AskUserQuestion is the model's interactive form ────────────────
      // Don't render the standard "Allow / Deny" permission card for it —
      // unpack the `questions` array and emit our own SSE event so the
      // browser shows the form. The user's selections come back via
      // submitAskAnswer(), which resolves this same promise with
      // updatedInput.answers — that's the shape the SDK feeds the model as
      // the tool's effective output.
      if (toolName === "AskUserQuestion") {
        const questions = parseAskQuestions(input);
        if (questions.length > 0) {
          const pending: PendingAskQuestion = {
            requestId,
            toolUseId: ctx.toolUseID,
            questions,
            resolve,
          };
          this.pendingAskQuestions.set(requestId, pending);
          this.broadcast({
            type: "ask_user_question",
            requestId,
            toolUseId: ctx.toolUseID,
            questions,
          });
          this.broadcastTurnStatusIfChanged();

          ctx.signal.addEventListener("abort", () => {
            const p = this.pendingAskQuestions.get(requestId);
            if (!p) return;
            this.pendingAskQuestions.delete(requestId);
            // Clear the matching inbox row so an aborted question doesn't
            // sit unread on the badge. Mirror of submitAskAnswer; see
            // drainPendingDecisions for the full rationale.
            void notificationBus.markReadByRequestId(this.cwd, requestId);
            p.resolve({ behavior: "deny", message: "Aborted" });
            this.broadcastPromptSettled("ask", requestId);
            this.broadcastTurnStatusIfChanged();
          });
          return;
        }
        // Malformed input — fall through to the standard permission flow so
        // the user at least sees something, instead of silently hanging.
      }

      const meta: PermissionRequestEvent = {
        type: "permission_request",
        requestId,
        toolName,
        toolUseId: ctx.toolUseID,
        input,
        title: ctx.title,
        description: ctx.description,
        displayName: ctx.displayName,
        // SDK 0.3.186: background subagents now forward permission prompts
        // to canUseTool (instead of auto-denying) and include the agent id
        // so the host knows which subagent is asking.
        agentId: ctx.agentID,
        // SDK 0.3.268: rendering hints for prompts that must not be
        // approvable by reflex (defaultToNo) or offer a standing grant
        // wider than this one action (suppressAlwaysAllowRule).
        defaultToNo: ctx.defaultToNo,
        suppressAlwaysAllowRule: ctx.suppressAlwaysAllowRule,
        // SDK 0.3.339 — auto mode's check didn't run; the card says so and
        // offers a one-shot allow only.
        autoModeUnchecked: ctx.autoModeUnchecked,
        // CC 2.1.347 — an action auto mode blocked, offered after the turn
        // that tried it ended: Claude isn't waiting on the answer. The SDK
        // sends `nonBlocking` at runtime but leaves it out of the `.d.ts`,
        // hence the cast. Kept in `meta`, so the reconnect re-emit and
        // /pending-prompts carry it too (a reload shows the docked card).
        nonBlocking: (ctx as { nonBlocking?: unknown }).nonBlocking === true ? true : undefined,
        // SDK 0.3.274 — which MCP server is serving this tool and where its
        // definition came from (source: "sdk" | "plugin" | a config scope).
        // Forwarded as-is so the UI can show it; never used here to bypass
        // the prompt below since only the well-known internal tool prefix
        // (above) is auto-allowed today.
        mcpServer: ctx.mcpServer,
        // CC 2.1.301 — a hook's `ask` used to arrive with nothing on the card
        // saying a hook raised it. `decisionReasonType` is sent at runtime but
        // not declared in the SDK's `.d.ts`, hence the cast. Kept in `meta`,
        // so the reconnect re-emit and /pending-prompts carry it too.
        hookAsk: hookAsk(
          ctx.decisionReason,
          (ctx as { decisionReasonType?: unknown }).decisionReasonType,
        ),
        // CC 2.1.329 — "… not showing why a safety check asks".
        safetyReason: safetyAskReason(
          ctx.decisionReason,
          (ctx as { decisionReasonType?: unknown }).decisionReasonType,
        ),
        // CC 2.1.336 — "warn before a worktree removal discards work".
        worktreeRemoval: worktreeRemovalAsk(
          toolName,
          input,
          ctx.decisionReason,
          (ctx as { decisionReasonType?: unknown }).decisionReasonType,
        ),
        managedRulesOnly: this.managedRulesOnly || undefined,
        // CC 2.1.235 — show the narrow rule(s) an "Always allow" will write.
        suggestedRules: allowRuleSuggestions(ctx.suggestions).flatMap((u) =>
          u.rules.map((r) => ({
            toolName: r.toolName,
            ...(r.ruleContent ? { ruleContent: r.ruleContent } : {}),
          })),
        ),
      };
      const park = () => {
        this.pendingPermissions.set(requestId, {
          requestId,
          resolve,
          meta,
          // CC 2.1.235 — keep the raw suggestions so resolvePermission can echo
          // them back as the standing grant instead of a whole-tool rule.
          suggestions: ctx.suggestions,
        });
        this.broadcast(meta);
        this.broadcastTurnStatusIfChanged();

        ctx.signal.addEventListener("abort", () => {
          const pending = this.pendingPermissions.get(requestId);
          if (!pending) return;
          this.pendingPermissions.delete(requestId);
          // Clear the matching inbox row so an aborted permission request
          // doesn't sit unread on the badge. Mirror of resolvePermission; see
          // drainPendingDecisions for the full rationale.
          void notificationBus.markReadByRequestId(this.cwd, requestId);
          pending.resolve({ behavior: "deny", message: "Aborted" });
          this.broadcastPromptSettled("permission", requestId);
          this.broadcastTurnStatusIfChanged();
        });
      };

      // CC 2.1.310 — show where a symlinked file leads. The engine resolves it
      // for its own terminal card but doesn't forward it through canUseTool,
      // so resolve it here before the card goes out. Only file tools pay the
      // async hop; everything else parks synchronously as before. Set on
      // `meta`, so the reconnect re-emit and /pending-prompts carry it too.
      if (!permissionFilePath(toolName, input)) {
        park();
        return;
      }
      void resolvePermissionSymlink(toolName, input, this.cwd, this.additionalDirectories ?? [])
        .catch(() => null)
        .then((symlink) => {
          // Aborted during the lookup: no listener is registered yet, so
          // settle here rather than parking a card nobody can answer.
          if (ctx.signal.aborted) {
            resolve({ behavior: "deny", message: "Aborted" });
            return;
          }
          if (symlink) meta.symlink = symlink;
          park();
        });
    });
  };

  /**
   * Tell live tabs a pending prompt is gone so they drop it from their queue.
   * See {@link PromptSettledEvent}. Called on every exit from the pending
   * maps — answered, aborted, or drained — so a tab that didn't answer it
   * itself (a second tab, or an interrupted tool call) stops showing it.
   */
  private broadcastPromptSettled(kind: PromptSettledEvent["kind"], requestId: string): void {
    this.broadcast({ type: "prompt_settled", kind, requestId });
  }

  /**
   * SDK `Options.onElicitation` — an MCP server wants user input: a form
   * (`requestedSchema`) or a URL to open (typically sign-in, which Claude
   * Code 2.1.287 enabled for servers on the 2025-11-25 protocol).
   *
   * Same lifecycle as `canUseTool`: park the resolver in a pending map,
   * broadcast the request, and settle it from `resolveElicitation()` (the
   * `/elicitation` route), the abort signal, or `drainPendingDecisions()`.
   * Abort and drain answer `cancel` — the user never saw a choice through,
   * which is different from an explicit decline.
   */
  private onElicitation = (
    request: ElicitationRequest,
    options: { signal: AbortSignal },
  ): Promise<ElicitationResult> => {
    const requestId = randomUUID();
    return new Promise<ElicitationResult>((resolve) => {
      const meta: McpElicitationRequestEvent = {
        type: "mcp_elicitation_request",
        requestId,
        serverName: request.serverName,
        message: request.message,
        mode: request.mode === "url" ? "url" : "form",
        ...(request.url ? { url: request.url } : {}),
        ...(request.elicitationId ? { elicitationId: request.elicitationId } : {}),
        ...(request.requestedSchema ? { requestedSchema: request.requestedSchema } : {}),
        ...(request.title ? { title: request.title } : {}),
        ...(request.displayName ? { displayName: request.displayName } : {}),
        ...(request.description ? { description: request.description } : {}),
      };
      this.pendingElicitations.set(requestId, { requestId, resolve, meta });
      this.broadcast(meta);
      this.broadcastTurnStatusIfChanged();

      options.signal.addEventListener(
        "abort",
        () => {
          const pending = this.pendingElicitations.get(requestId);
          if (!pending) return;
          this.pendingElicitations.delete(requestId);
          void notificationBus.markReadByRequestId(this.cwd, requestId);
          pending.resolve({ action: "cancel" });
          this.broadcastPromptSettled("elicitation", requestId);
          this.broadcastTurnStatusIfChanged();
        },
        { once: true },
      );
    });
  };

  resolveElicitation(requestId: string, decision: ElicitationDecision): boolean {
    const pending = this.pendingElicitations.get(requestId);
    if (!pending) return false;
    this.pendingElicitations.delete(requestId);
    void notificationBus.markReadByRequestId(this.cwd, requestId);
    pending.resolve(
      decision.action === "accept"
        ? { action: "accept", ...(decision.content ? { content: decision.content } : {}) }
        : { action: decision.action },
    );
    this.broadcastPromptSettled("elicitation", requestId);
    this.broadcastTurnStatusIfChanged();
    void this.flushQueueIfIdle().catch(() => {});
    return true;
  }

  resolvePermission(requestId: string, decision: PermissionDecision): boolean {
    const pending = this.pendingPermissions.get(requestId);
    if (!pending) return false;
    this.pendingPermissions.delete(requestId);
    // The request is now resolved — clear the matching inbox row so the user
    // doesn't keep seeing "Claude needs permission" after they've answered.
    void notificationBus.markReadByRequestId(this.cwd, requestId);
    this.broadcastPromptSettled("permission", requestId);

    if (decision.kind === "deny") {
      if (pending.meta.nonBlocking) {
        // CC 2.1.347 — Dismiss on the docked "auto mode blocked this" card.
        // The call already ended as blocked by auto mode, in a turn that's
        // over; don't arm the "Not run · rejected" re-stamp for its id (the
        // user didn't reject it mid-turn). The deny still answers the engine.
        // Nothing is running, so the status can drop to idle: say so, and
        // drain a queued message.
        pending.resolve({ behavior: "deny", message: decision.message ?? "User denied" });
        this.broadcastTurnStatusIfChanged();
        void this.flushQueueIfIdle().catch(() => {});
        return true;
      }
      this.markUserRejected(pending.meta.toolUseId);
      pending.resolve({ behavior: "deny", message: decision.message ?? "User denied" });
      return true;
    }

    // The SDK's PermissionResult schema requires `updatedInput` to be a record
    // on every "allow" — it represents the (possibly-mutated) tool args that
    // will run. We don't mutate args here, so just echo the original input
    // captured when the prompt was raised. Without this the SDK rejects the
    // response with a Zod error ("expected record, received undefined") and
    // the tool call loops until the session aborts.
    const inputRecord =
      pending.meta.input && typeof pending.meta.input === "object" && !Array.isArray(pending.meta.input)
        ? (pending.meta.input as Record<string, unknown>)
        : {};
    const result: PermissionResult = { behavior: "allow", updatedInput: inputRecord };
    // SDK 0.3.339 — an allow on an auto-mode-unchecked call covers that call
    // only (the SDK drops `updatedPermissions` anyway); never send a standing
    // grant, even if a stale client posts one.
    if (
      !pending.meta.autoModeUnchecked &&
      (decision.kind === "allow_always_session" || decision.kind === "allow_always_save")
    ) {
      const destination =
        decision.kind === "allow_always_session" ? "session" : decision.destination;
      // CC 2.1.235 — prefer the SDK's narrow rule suggestions (e.g.
      // `Bash(git status:*)`) over a blanket whole-tool grant. Only fall back
      // to `{ toolName }` when the SDK offered no allow-rule suggestion for
      // this call. The user's chosen scope (session vs a settings file) wins
      // over the suggestion's own destination.
      const narrow = allowRuleSuggestions(pending.suggestions);
      result.updatedPermissions =
        narrow.length > 0
          ? narrow.map((u) => ({
              type: "addRules" as const,
              behavior: "allow" as const,
              rules: u.rules,
              destination,
            }))
          : [
              {
                type: "addRules",
                behavior: "allow",
                rules: [{ toolName: pending.meta.toolName }],
                destination,
              },
            ];
    }
    pending.resolve(result);
    this.broadcastTurnStatusIfChanged();
    // If this answer cleared the last gating prompt and no turn is in flight,
    // drain a queued message. Idle-guard inside `flushQueueIfIdle` makes this
    // a no-op when the turn continues, so we can call unconditionally.
    void this.flushQueueIfIdle().catch(() => {});
    return true;
  }

  /**
   * Resolve a pending AskUserQuestion form. The SDK's `AskUserQuestionOutput`
   * (sdk-tools.d.ts) is shaped as `{ questions, answers, annotations?, response? }`
   * where `answers` is a MAP keyed by question text → string (multi-select
   * values are comma-separated). The original `questions` array must be
   * preserved on `updatedInput`, otherwise the SDK's post-processing
   * (it `.map`s over `input.questions` to format the result) crashes with
   * "undefined is not an object (evaluating 'H.map')".
   *
   * `response` (new in SDK 0.3.158) carries freeform text for the single-
   * question "Other" path — the user typed instead of selecting a structured
   * option. Multi-question forms leave it unset (the field is a single string
   * and it's ambiguous which question it would represent).
   *
   * If the user submits no answers (the cancel path), we deny instead of
   * allow — that's a cleaner signal to the model than empty strings.
   */
  /**
   * CC 2.1.323 — remember a tool call the user turned down so its error
   * result is re-stamped `user-rejected` ("Not run · rejected") when it
   * streams back. Bounded: ids are removed once their result is stamped; a
   * result that never arrives (turn aborted) only leaves a few stale strings.
   */
  private markUserRejected(toolUseId: string | undefined): void {
    if (!toolUseId) return;
    if (this.userRejectedToolUseIds.size > 200) this.userRejectedToolUseIds.clear();
    this.userRejectedToolUseIds.add(toolUseId);
  }

  submitAskAnswer(requestId: string, answers: AskAnswer[]): boolean {
    const pending = this.pendingAskQuestions.get(requestId);
    if (!pending) return false;
    this.pendingAskQuestions.delete(requestId);
    // Mirror resolvePermission: clear the matching inbox row so an answered
    // question stops showing as unread.
    void notificationBus.markReadByRequestId(this.cwd, requestId);
    this.broadcastPromptSettled("ask", requestId);

    const hasAnyContent = answers.some((a) => {
      if (!a) return false;
      if (typeof a.label === "string" && a.label) return true;
      if (Array.isArray(a.selected) && a.selected.length > 0) return true;
      if (typeof a.custom === "string" && a.custom.trim()) return true;
      return false;
    });
    if (answers.length === 0 || !hasAnyContent) {
      pending.resolve({ behavior: "deny", message: "User cancelled the question" });
      this.broadcastTurnStatusIfChanged();
      void this.flushQueueIfIdle().catch(() => {});
      return true;
    }

    pending.resolve({
      behavior: "allow",
      updatedInput: buildAskUpdatedInput(pending.questions, answers, {
        reportUnanswered: this.askUnansweredSupported,
      }),
    });
    this.broadcastTurnStatusIfChanged();
    void this.flushQueueIfIdle().catch(() => {});
    return true;
  }

  /**
   * Resolve a pending ExitPlanMode prompt. Accepting also flips the session
   * out of plan mode into `acceptEdits` so the agent can actually execute the
   * plan it just laid out — that's the whole point of the exit. Rejecting
   * keeps plan mode and forwards the user's feedback as the deny message,
   * letting the model iterate.
   */
  async resolvePlan(requestId: string, decision: PlanDecision): Promise<boolean> {
    const pending = this.pendingPlans.get(requestId);
    if (!pending) return false;
    this.pendingPlans.delete(requestId);
    // Mirror resolvePermission: clear the matching inbox row so a resolved
    // plan-approval request stops showing as unread.
    void notificationBus.markReadByRequestId(this.cwd, requestId);

    if (decision.kind === "reject") {
      // CC 2.1.323: a rejected plan is a rejection, not a failure.
      this.markUserRejected(pending.toolUseId);
      pending.resolve({
        behavior: "deny",
        message: decision.message ?? "User rejected the plan — keep iterating.",
      });
      // Feature 33 parity: persist the model's plan draft even on reject so
      // a later plan-mode re-entry can reference what was deliberated last
      // round. The CLI's on-disk plan file behaves the same way — it lingers
      // regardless of whether the user accepted the plan that produced it.
      void mergeSessionState(this.cwd, this.id, { priorPlan: pending.plan });
      this.broadcastTurnStatusIfChanged();
      void this.flushQueueIfIdle().catch(() => {});
      return true;
    }

    // Hand the mode transition to the SDK via `updatedPermissions` instead
    // of pre-flipping with `query.setPermissionMode()`. The SDK's
    // ExitPlanMode tool checks its own pre-plan-mode state when it runs,
    // and a race-y external flip makes the tool emit `is_error: true`
    // ("ExitPlanMode never reached" / "gate is off"), which surfaced as a
    // red ⚠ icon on the activity rail even though the user had accepted
    // the plan. Returning the setMode as part of the allow lets the SDK
    // perform the transition atomically and the tool returns success.
    //
    // CC 2.1.328 — "Changed plan mode … to use and offer auto mode …;
    // `disableAutoMode` turns both off". "Accept & use auto mode" executes in
    // `auto`, behind the same two gates `applyPermissionMode` applies.
    let mode: "acceptEdits" | "auto" = "acceptEdits";
    if (decision.mode === "auto") {
      const gate = await readSettings("user", this.cwd).catch(() => ({}) as ClaudeSettings);
      const info = isAutoModeDisabled(gate) ? undefined : await this.modelCatalogInfo(this.model ?? this.sdkModel);
      if (!isAutoModeDisabled(gate) && !shouldLeaveAutoForModel("auto", info)) mode = "auto";
    }
    this.permissionMode = mode;
    this.permissionModeSeq++;
    // `updatedInput` is REQUIRED on the allow branch even though sdk.d.ts
    // marks it optional — the SDK's runtime Zod validator rejects
    // `undefined` with "Invalid input: expected record, received undefined"
    // and surfaces it to the model as a tool_result error. The model then
    // retries ExitPlanMode (re-opening our plan overlay) and the user is
    // stuck in a loop. We mirror the original tool input here; the edited-
    // plan branch below replaces it with the user's draft when applicable.
    // Same defense as `resolvePermission` at line 708.
    const rawInput =
      pending.raw && typeof pending.raw === "object" && !Array.isArray(pending.raw)
        ? pending.raw
        : {};
    const result: PermissionResult = {
      behavior: "allow",
      updatedInput: rawInput,
      updatedPermissions: [
        { type: "setMode", mode, destination: "session" },
      ],
    };
    // If the user hand-edited the plan in the overlay, ship their version
    // as the tool's effective input. The SDK feeds this to ExitPlanMode
    // which writes the file + records it in the tool_result, so the next
    // model turn references the edited plan rather than the original draft.
    // Preserve any other fields the model passed (e.g. `allowedPrompts`).
    const editedPlan = decision.editedPlan?.trim();
    if (editedPlan && editedPlan !== pending.plan.trim()) {
      result.updatedInput = { ...rawInput, plan: editedPlan };
    }
    // Feature 33 parity: persist whichever plan the model actually saw as
    // the round's outcome — the user's edit if they hand-tweaked it in the
    // overlay, otherwise the model's draft. A later re-entry into plan mode
    // (handled in `setPermissionMode`) reads this back and queues a
    // `plan-mode-reentry` reminder so the agent treats the new round as a
    // fresh planning session rather than assuming the prior plan still holds.
    // CC 2.1.317 — the plan's `acceptEdits` is recorded in the same merge
    // (two concurrent merges would race), so a reap before the next prompt
    // doesn't revive the session in plan from the transcript's last stamp.
    void mergeSessionState(this.cwd, this.id, {
      priorPlan: editedPlan && editedPlan.length > 0 ? editedPlan : pending.plan,
      ...permissionModeRecord(mode),
    });
    // Feature 39 parity: arm the post-execution verify nudge. The flag is
    // drained at the next `result` boundary in `consume()` (NOT here, NOT
    // at the reject branch) so the reminder rides the turn that follows
    // plan execution rather than landing while the agent is still working.
    this.planAwaitingVerify = true;
    pending.resolve(result);
    // The SDK doesn't echo `setMode` permission updates back through its
    // message iterator — broadcast manually so the client UI's mode badge
    // (plan → acceptEdits) follows along immediately.
    this.broadcast({ type: "mode_changed", mode });
    this.broadcastTurnStatusIfChanged();
    void this.flushQueueIfIdle().catch(() => {});
    return true;
  }

  /**
   * `opts.priority: "now"` is the Ctrl+Enter send-now key (Claude Code
   * parity, 2.1.281 / SDK 0.3.286): the message joins the running turn and
   * the CLI moves any in-flight shell command, subagent or MCP call to the
   * background instead of cancelling it. Ignored for slash commands — those
   * always run as their own turn.
   */
  sendInput(
    text: string,
    images?: Array<{ data: string; mediaType: string; ordinal?: number }>,
    opts?: { uuid?: string; slash?: boolean; priority?: "now"; inlinePastes?: string[] },
  ): void {
    if (this.done) return;
    // U23a — another process took the session over: its CLI owns the
    // transcript now, so nothing more goes to ours (it's being closed).
    if (this.claimLostTo()) return;
    type ContentBlock =
      | { type: "text"; text: string }
      | { type: "image"; source: { type: "base64"; media_type: string; data: string } };

    // The CLI only honours `priority: "now"` from a person: verified live
    // against SDK 0.3.286, a `now` message WITHOUT `origin: { kind: "human" }`
    // still waits for the running tool to finish and then runs as its own
    // turn, exactly like an unprioritised send. Both fields are required.
    const sendNowFields =
      opts?.priority === "now"
        ? ({ priority: "now", origin: { kind: "human" } } as const)
        : {};

    // CC 2.1.280 — mark large pasted spans so the SDK can wrap them in
    // `<pasted_content>` and the model treats them as not user-authored. The
    // paste text itself stays inline in `text`; this is just the provenance
    // marker. Non-slash user turns only (slash commands carry no paste).
    const inlinePastesField =
      opts?.inlinePastes && opts.inlinePastes.length > 0
        ? { inline_pastes: opts.inlinePastes }
        : {};

    // Pin a uuid for this user turn. The SDK's iterator never echoes user
    // input back to consume(), so without surfacing it ourselves the in-memory
    // buffer would carry only assistant/result events — and any new SSE
    // subscriber (a reloaded tab, a second tab on the same session) would see
    // assistant replies floating with no preceding human message. We mint
    // here, broadcast into the buffer, and forward the same id into the
    // inputQueue so the SDK writes it to the JSONL — keeping the disk uuid
    // and the buffer uuid aligned for `loadOlder`'s `?before=<uuid>` cursor.
    // The SDK types `uuid` as a template-literal UUID. `randomUUID()` already
    // returns that branded type; a caller-supplied string needs to be widened
    // to it via cast (we trust the client to send a real uuid — worst case
    // is an inert dedup key, not a security issue).
    const uuid = (opts?.uuid ?? randomUUID()) as ReturnType<typeof randomUUID>;

    // Mid-turn capture (Claude Code TUI parity, feature 37). True when a
    // previous turn was still running when this `sendInput` was called —
    // i.e. the user (or any future coordinator/peer hook) typed during an
    // in-flight turn. Must be read BEFORE `turnInFlight` is set to true
    // below, otherwise every send looks mid-turn against itself.
    const wasMidTurn = this.turnInFlight;

    // Stamp the bus so the next `result` after this turn counts as "idle"
    // (i.e. crossed the IDLE_NOTIFY_MIN_MS threshold). Without this the
    // bus suppresses idle notifications because it never saw a user-input
    // signal for the session.
    notificationBus.markUserInput(this.id);
    this.sawUserInput = true;
    // A slash command marks the turn running only after its `slash_invoked`
    // breadcrumb has gone out (below): the client arms the failed-`/compact`
    // notice when that breadcrumb finds no turn in flight, and `turn_status`
    // is buffered and replayed, so running-first meant the notice was never
    // armed, live or on reload (U01t).
    if (!opts?.slash) {
      this.turnInFlight = true;
      this.broadcastTurnStatusIfChanged();
    }

    // Cancel any in-flight recap — a "where were we?" banner against a
    // conversation that's about to advance would mislead. The aborted-result
    // branch in `requestRecap` swallows silently so no error event lands.
    if (this.recapAbort) {
      this.recapAbort.abort();
      this.recapAbort = null;
    }

    // Slash-command shortcut: send `/compact`, `/init`, etc. to the SDK
    // verbatim so the CLI subprocess can interpret them, but DON'T broadcast
    // the synthetic user-message echo — otherwise the chat shows `/compact`
    // as if the user had typed it. We drop in a small `slash_invoked` system
    // event so the chat doesn't go silent while the SDK works. Image
    // attachments are not supported alongside slash commands (the dispatcher
    // in app/page.tsx already gates this), so we ignore `images` here.
    //
    // We re-use the *same* `uuid` for both the inputQueue user message and
    // the broadcast `slash_invoked` system event. This matters on reload:
    // `resyncFromDisk` (and `loadHistorical` on session start) build their
    // "already seen" set from buffer uuids and skip any JSONL message whose
    // uuid is already in the buffer. Without this, the disk-side `/compact`
    // user message would re-broadcast on every refresh and the echo bug
    // would come back via the resync path.
    if (opts?.slash) {
      const message = { role: "user" as const, content: text };
      const command = text.trim().split(/\s+/, 1)[0] ?? "/";
      const args = text.trim().slice(command.length).trim();
      this.broadcast({
        type: "sdk",
        message: {
          type: "system",
          subtype: "slash_invoked",
          command,
          args,
          session_id: this.id,
          uuid,
        } as unknown as SDKMessage,
      });
      this.turnInFlight = true;
      this.broadcastTurnStatusIfChanged();
      this.inputQueue.push({
        type: "user",
        message,
        parent_tool_use_id: null,
        session_id: this.id,
        uuid,
      });
      return;
    }

    // Date-change ambient reminder (Claude Code TUI parity, feature 28).
    // First real user turn baselines `lastSeenLocalDate` and does NOT fire
    // — the SDK system prompt already announced today's date at start().
    // Every subsequent turn compares today's local-calendar key against
    // the baseline and, when they differ (session lived through midnight),
    // queues an ambient `<system-reminder>` whose literal body matches the
    // CLI's "DO NOT mention this to the user" wording so the rollover stays
    // model-only. Same channel/ordering as the ultrathink scan below — the
    // drain in both branches rides this turn.
    const todayKey = localDateKey(new Date());
    if (this.lastSeenLocalDate === null) {
      this.lastSeenLocalDate = todayKey;
    } else if (this.lastSeenLocalDate !== todayKey) {
      const body = dateChangeReminderBody(this.lastSeenLocalDate, new Date());
      if (body) queueReminder(this, "date-change", body);
      this.lastSeenLocalDate = todayKey;
    }

    // Prose-keyword scan for `ultrathink` (Claude Code TUI parity, feature 27).
    // Done HERE — after the slash-command early-return, before the image
    // branch — so:
    //   1. slash commands like `/compact` never queue a reminder that would
    //      then leak onto the next real prompt;
    //   2. one queue call covers both the text-only and image-bearing
    //      branches below.
    // The block is appended by the existing `takePendingReminders` drain in
    // both branches, so it rides THIS turn (same call ordering as the goal
    // reminder).
    //
    // CC 2.1.316 parity — "Added CLAUDE_CODE_DISABLE_ULTRATHINK, which turns
    // the ultrathink keyword off": with the variable set (see
    // `ultrathinkDisabled`), the keyword is plain text and no reminder rides.
    const ultrathinkBody = this.ultrathinkDisabled
      ? null
      : ultrathinkReminderBody(text, opts?.inlinePastes);
    if (ultrathinkBody) queueReminder(this, "ultrathink-prose", ultrathinkBody);

    // Mid-turn user inject nudge (Claude Code TUI parity, feature 37). When
    // the user submits a follow-up while a previous turn is still running,
    // wrap the queued content in a forceful "MUST address" reminder so the
    // model doesn't read the late message as a fresh acknowledgement. Same
    // drain channel as the scans above — rides THIS message (the mid-turn
    // one), matching the back-to-back queue/drain ordering. Placed after
    // the slash-command early-return so a mid-turn `/compact` doesn't burn
    // a reminder onto a synthetic slash invocation.
    if (wasMidTurn) queueReminder(this, "midturn-inject", midturnInjectReminderBody());

    // Linter-modified-file scan (Claude Code TUI parity, feature 29). Walks
    // the post-Edit/Write hash snapshots captured by the PostToolUse hook
    // and queues a reminder for any path the user's PostToolUse formatter
    // (or the user themselves) rewrote between turns. Same drain channel
    // as the nudges above — rides this turn.
    this.flushLinterModifiedReminder();

    // Stale-TodoWrite nudge (Claude Code TUI parity, feature 31). The
    // counter is bumped here (after the slash-command early-return so a
    // `/compact` or `/init` doesn't burn a real turn) and reset to 0 in
    // `captureSnapshotState` when the model invokes TodoWrite. Crossing
    // the threshold queues a `stale-todowrite` reminder for THIS turn and
    // rearms at 0 — so long todo-silent stretches yield a periodic poke
    // rather than every-turn spam after the first fire.
    this.turnsSinceTodoWrite += 1;
    if (this.turnsSinceTodoWrite >= STALE_TODO_TURN_THRESHOLD) {
      // Only fire when there's actually a list to be stale ABOUT. The
      // legacy behavior queued the reminder unconditionally — including
      // for sessions that had never touched a to-do (pure research /
      // single-shot Q&A), nudging the model to "consider TodoWrite" for
      // work that genuinely doesn't need tracking. That's noise: the
      // upstream SDK already fires its own `task_reminder` for that
      // case via the TaskCreate / TaskUpdate tool gate, which we can't
      // suppress without disabling the tools, so duplicating the nudge
      // from Claudius's side is pure tax. Gate on snapshot presence so
      // this reminder is exclusively about cleaning up a list that's
      // already started and gone idle — its honest signal.
      //
      // The counter still resets either way so a single "burned" silent
      // stretch doesn't keep tripping every turn after threshold.
      const snapshot = this.latestTodosSnapshot;
      if (snapshot && snapshot.length > 0) {
        const body = staleTodoReminderBody(snapshot);
        queueReminder(this, "stale-todowrite", body);
      }
      this.turnsSinceTodoWrite = 0;
    }

    // Rearm the per-turn "did the agent touch the to-do list" detector for
    // the upcoming assistant turn. Set BEFORE the inputQueue push so a
    // racing `captureSnapshotState` (it runs synchronously off `broadcast`)
    // observed before this line can't be silently overwritten — in practice
    // `sendInput` runs before the SDK has consumed the queued message, so
    // the assistant tool_uses can only land after this reset.
    this.todosTouchedThisTurn = false;
    // Rearm the mid-turn staleness counters for the upcoming turn. Same
    // ordering rationale as `todosTouchedThisTurn` above.
    this.toolUsesSinceTodoTouch = 0;
    this.firedMidTurnTodoReminderThisTurn = false;

    if (!images || images.length === 0) {
      const message = { role: "user" as const, content: text };
      this.broadcast({
        type: "sdk",
        message: {
          type: "user",
          message,
          parent_tool_use_id: null,
          session_id: this.id,
          uuid,
        } as unknown as SDKMessage,
      });
      // One-shot goal reminder rides the *queued* content only — never the
      // broadcast echo above — so the chat shows the user's plain text while
      // the agent receives the objective. Same uuid on both means a reload's
      // resync skips the disk copy (already in the buffer), so the prefix
      // never leaks into the visible transcript. The same reasoning applies
      // to any `<system-reminder>` blocks queued via `system-reminders.ts`
      // by upcoming parity features — they ride the queued content only.
      const reminder = this.takeGoalReminder();
      const pending = takePendingReminders(this) ?? "";
      // `!` bash-mode output (Claude Code parity). Drained at the same site
      // as reminders so a series of `!` commands followed by a real prompt
      // hands the model `<bash-input>/…/<bash-stderr>` blocks as committed
      // history. Order: bash blocks BEFORE goal/reminder text so the model
      // reads them as past turns the user already saw, with the goal/nudge
      // sitting closest to "now" in the assembled prefix.
      const bashBlocks = takePendingBashBlocks(this) ?? "";
      const prefix = bashBlocks + reminder + pending;
      const queued = prefix ? { role: "user" as const, content: prefix + text } : message;
      this.inputQueue.push({
        type: "user",
        message: queued,
        parent_tool_use_id: null,
        session_id: this.id,
        uuid,
        ...sendNowFields,
        ...inlinePastesField,
      });
      return;
    }

    // Inline each `[Image #N]` token's image; images whose token is gone are
    // appended, never dropped (CC 2.1.341 parity, `user-image-content.ts`).
    const content: ContentBlock[] = buildUserImageContent(text, images);

    const message = { role: "user" as const, content: content as unknown as string };
    this.broadcast({
      type: "sdk",
      message: {
        type: "user",
        message,
        parent_tool_use_id: null,
        session_id: this.id,
        uuid,
      } as unknown as SDKMessage,
    });
    // One-shot goal reminder — prepend a text block to the *queued* content
    // only (see the text-only branch above for the reload-safety rationale).
    // System-reminder queue rides the same channel and is appended after the
    // goal reminder so the goal stays the first thing the agent sees.
    const reminder = this.takeGoalReminder();
    const pending = takePendingReminders(this) ?? "";
    // `!` bash-mode output rides the same prefix slot here too — same
    // ordering rationale as the text-only branch above. Falls into a
    // single text block alongside reminders/goal so the prepend stays
    // a single ContentBlock prepended ahead of the user's images.
    const bashBlocks = takePendingBashBlocks(this) ?? "";
    const prefix = bashBlocks + reminder + pending;
    const queuedContent = prefix
      ? [{ type: "text" as const, text: prefix }, ...content]
      : content;
    this.inputQueue.push({
      type: "user",
      message: { role: "user" as const, content: queuedContent as unknown as string },
      parent_tool_use_id: null,
      session_id: this.id,
      uuid,
      ...sendNowFields,
      ...inlinePastesField,
    });
  }

  /**
   * Run a command on the session's persistent `!` bash and surface the result
   * to both the chat UI and the model (Claude Code `!`-mode parity).
   *
   *   - Live UI: a synthetic SDK user-turn event is broadcast carrying
   *     `<bash-input>cmd</bash-input>` AND the formatted stdout/stderr block,
   *     so the chat renders a BashIO row immediately. This event lives in
   *     the SSE replay buffer only — it does NOT push into the SDK
   *     inputQueue, so the model is NOT invoked (matching `shouldQuery:false`
   *     in the leaked Claude Code `processBashCommand`).
   *   - Next prompt: the same block is queued onto `pending-bash-output` so
   *     when the user types a real prompt next, `sendInput`'s prefix drain
   *     prepends the bash IO to the inputQueue content. The model reads it
   *     as committed prior conversation context. This is the only path that
   *     reaches JSONL (the SDK writes what it sees on the inputQueue).
   *
   * Sudo: if `sudoPassword` is set, the command is rewritten to `sudo -S
   * -p '' …` and the password (with a trailing newline) is fed to the
   * shell's stdin BEFORE the command runs, so the first `sudo` read picks
   * it up. The password is NEVER logged, broadcast, queued, or persisted
   * in any form — only the rewritten command string (which does NOT
   * contain the password) appears in the user-visible echo.
   */
  async runBashCommand(opts: {
    command: string;
    sudoPassword?: string;
    uuid?: string;
  }): Promise<{
    uuid: string;
    stdout: string;
    stderr: string;
    exitCode: number;
    truncated: boolean;
    timedOut: boolean;
  }> {
    const { command, sudoPassword } = opts;
    const uuid = (opts.uuid ?? randomUUID()) as ReturnType<typeof randomUUID>;

    const bash = getOrCreateBashSession(this.id, this.cwd);
    // Sudo wrapping: bash itself consumes stdin between commands in a
    // persistent shell, so we can't safely feed the password via a stdin
    // write. Instead we wrap the `sudo` invocation in a per-call heredoc
    // — bash routes the heredoc body to sudo's stdin only, leaving the
    // shell's own input stream untouched. The delimiter carries the same
    // UUID-y entropy as the bash-mode sentinel so the password's content
    // cannot collide with it.
    let wrappedCommand = command;
    if (sudoPassword) {
      // Compound-command guard. The heredoc `<<'DELIM'` binds to the
      // LAST simple command on its line, so `sudo a && sudo b` routes
      // the password to `sudo b` and leaves `sudo a` waiting on stdin
      // (which it gets from the persistent bash's input stream — a
      // silent footgun). Detect and surface a clean error rather than
      // produce a confusing half-broken run; users can run a single
      // sudo (`sudo bash -c "a && b"`) instead. Word-anchored so a
      // literal `sudo` inside e.g. `echo "use sudo"` is ignored.
      const sudoOccurrences = (command.match(/\bsudo\b/g) ?? []).length;
      if (sudoOccurrences > 1) {
        const errBlock = formatBashIOBlock(command, {
          stdout: "",
          stderr:
            "claudius: compound sudo commands aren't supported in `!`-mode. " +
            "Wrap them in a single `sudo bash -c \"…\"` so one password unlocks the whole run.",
        });
        queueBashBlock(this, errBlock);
        this.broadcast({
          type: "sdk",
          message: {
            type: "user",
            message: { role: "user", content: errBlock },
            parent_tool_use_id: null,
            session_id: this.id,
            uuid,
          } as unknown as SDKMessage,
        });
        return {
          uuid,
          stdout: "",
          stderr:
            "claudius: compound sudo commands aren't supported in `!`-mode. " +
            "Wrap them in a single `sudo bash -c \"…\"` so one password unlocks the whole run.",
          exitCode: -1,
          truncated: false,
          timedOut: false,
        };
      }
      const delim = `__CLAUDIUS_PWD_${uuid.replace(/-/g, "")}__`;
      // Inject `-S -p ''` so sudo reads from stdin and stays silent on
      // its prompt. Anchor on the first `sudo` token so a literal `sudo`
      // anywhere later (e.g. inside `echo`) is untouched.
      const sudoified = command.replace(/^(\s*sudo\b)/, "$1 -S -p ''");
      wrappedCommand = `${sudoified} <<'${delim}'\n${sudoPassword}\n${delim}`;
    }

    const result = await bash.exec(wrappedCommand);

    // Build the IO block once — same string lives in the broadcast echo
    // AND in the model-facing pending queue, so the UI and the model see
    // byte-identical context.
    const ioBlock = formatBashIOBlock(command, result);
    queueBashBlock(this, ioBlock);

    // Broadcast a synthetic user-turn message for the chat. The content
    // is the full IO block (input + stdout + stderr); the chat renderer
    // (`UserMessage`) recognises the `<bash-input>` opener and switches to
    // the BashIO component. Lives only in the SSE replay buffer; reloads
    // before the next real prompt won't see it (the model-facing copy
    // arrives in JSONL via the next user-turn prefix drain). NB: we DO
    // NOT set `isMeta` here — the client filter (`sdk-message-filters.ts`)
    // drops `isMeta` messages, which would silently hide the bash echo.
    // Derived-string cleanliness is handled by `cleanBashBlocks` in
    // `customization-description.ts`, so isMeta carries downside only.
    this.broadcast({
      type: "sdk",
      message: {
        type: "user",
        message: { role: "user", content: ioBlock },
        parent_tool_use_id: null,
        session_id: this.id,
        uuid,
      } as unknown as SDKMessage,
    });

    return {
      uuid,
      // Same text as the chat echo and the model's copy (CC 2.1.337): the
      // code block's Run button shows this response inline.
      stdout: cleanBashOutput(result.stdout),
      stderr: cleanBashOutput(result.stderr),
      exitCode: result.exitCode,
      truncated: result.truncated,
      timedOut: result.timedOut,
    };
  }

  /** Build the in-process MCP server that exposes the goal-reporting tool. */
  private buildGoalMcpServer(): McpSdkServerConfigWithInstance {
    return createSdkMcpServer({
      name: "claudius_goal",
      version: "1.0.0",
      // SDK 0.3.248 — per-server tool-call timeout, overriding the
      // (unset, effectively-unbounded) MCP_TOOL_TIMEOUT default. The tool
      // below only awaits a synchronous SQLite write (`setGoalAchieved`),
      // so 10s is a generous defensive bound rather than a tuned value —
      // it exists so a stuck write can't hang a turn forever.
      timeout: 10_000,
      tools: [
        tool(
          "report_goal_achieved",
          "Report that the user's stated session goal has ended. Call it with " +
            "outcome \"achieved\" when the goal is genuinely complete — never for partial " +
            "progress or intermediate steps. If the user wrote a limit into the goal " +
            "itself (e.g. \"… or stop after 20 turns\") and only that limit ended it " +
            "without the objective being met — and you can tell from the conversation " +
            "that it has passed — call it with outcome " +
            "\"limit_reached\" instead. Don't use limit_reached for being blocked or " +
            "giving up — only for a limit the user wrote. Calling it closes the goal in the UI.",
          {
            summary: z
              .string()
              .describe(
                "One sentence: what was accomplished, or (limit_reached) where things stand when the limit hit.",
              ),
            outcome: z
              .enum(["achieved", "limit_reached"])
              .optional()
              .describe(
                "How the goal ended. \"achieved\" (default): the objective was met. " +
                  "\"limit_reached\": only a limit the user wrote into the goal ended it.",
              ),
          },
          async ({ summary, outcome }) => {
            const endedBy = outcome === "limit_reached" ? "limit" : "achieved";
            const changed = await this.markGoalAchieved(typeof summary === "string" ? summary : "", endedBy);
            return {
              content: [
                {
                  type: "text" as const,
                  text: !changed
                    ? "Nothing changed: there is no active session goal, or it has already ended."
                    : endedBy === "limit"
                      ? "Recorded: the session goal ended because its limit was reached."
                      : "Recorded: the session goal is marked achieved.",
                },
              ],
            };
          },
        ),
      ],
    });
  }

  /** System-prompt append describing the goal that exists at session start. */
  private goalSystemPromptAppend(): string {
    if (!this.goal.goal || this.goal.achieved) return "";
    return [
      "## Session goal",
      "",
      "The user has set an explicit goal for this session:",
      "",
      `> ${this.goal.goal}`,
      "",
      "Keep this objective in mind across turns. When you are confident it has been " +
        "fully accomplished, call the `mcp__claudius_goal__report_goal_achieved` tool " +
        "with a one-sentence summary. If the goal itself sets a limit (for example " +
        "\"or stop after 20 turns\") and only that limit ends it before the objective " +
        "is met, call the tool with `outcome: \"limit_reached\"` instead. Otherwise, do " +
        "not call it for partial progress, and don't bring the goal up unprompted.",
    ].join("\n");
  }

  /**
   * The one-shot reminder text for a goal set mid-session, consumed exactly
   * once: returns the reminder (and flips `goalAnnounced`) the first time it's
   * called after a goal is set, then "" thereafter until the goal changes.
   */
  private takeGoalReminder(): string {
    if (!this.goal.goal || this.goalAnnounced) return "";
    this.goalAnnounced = true;
    return (
      "<session-goal>\n" +
      `The user has set this goal for the session: ${this.goal.goal}\n\n` +
      "Work toward it. When you are confident it is fully accomplished, call the " +
      "mcp__claudius_goal__report_goal_achieved tool with a one-sentence summary. " +
      "If the goal sets its own limit (for example \"or stop after 20 turns\") and " +
      "only that limit ends it before the objective is met, call the tool with " +
      "outcome \"limit_reached\" instead. Otherwise, do not call it for partial progress.\n" +
      "</session-goal>\n\n"
    );
  }

  /**
   * Claude Code TUI parity (29-linter-modified-file-reminder). Drains the
   * post-Edit/Write hash snapshot map, re-hashes each path on disk, and
   * queues a single `linter-modified-file` reminder naming every path
   * whose hash differs from the value captured at PostToolUse. Always
   * clears the map afterwards so the next turn starts clean.
   *
   * Called once per real user turn, just before the existing
   * `takePendingReminders` drain at the inputQueue prepend site, so the
   * reminder rides the same drain and lands in the same wrapper sequence
   * as the date-change / ultrathink / goal nudges.
   *
   * Synchronous on purpose — keeps `sendInput`'s signature unchanged.
   * The map is bounded by the number of files Claude edited in the
   * previous turn (typically 1-3) and `readFileSync` is satisfied from
   * the OS page cache for files Claude just wrote to.
   */
  private flushLinterModifiedReminder(): void {
    if (this.postWriteSnapshots.size === 0) return;
    const changed: string[] = [];
    for (const [path, prevHash] of this.postWriteSnapshots) {
      try {
        const buf = readFileSync(path);
        const nowHash = createHash("sha256").update(buf).digest("hex");
        if (nowHash !== prevHash) changed.push(path);
      } catch {
        // File deleted, unreadable, or moved between turns — skip silently.
        // A subsequent re-write will re-snapshot it; we'd rather miss one
        // edge-case reminder than fire a wrong "don't revert" nudge.
      }
    }
    this.postWriteSnapshots.clear();
    const body = linterModifiedReminderBody(changed);
    if (body) queueReminder(this, "linter-modified-file", body);
  }

  /** Snapshot the current goal state as a broadcastable event. */
  private goalEvent(): GoalChangedEvent {
    return {
      type: "goal_changed",
      goal: this.goal.goal,
      achieved: this.goal.achieved,
      summary: this.goal.summary,
      setAt: this.goal.setAt,
      achievedAt: this.goal.achievedAt,
      endedBy: this.goal.endedBy,
    };
  }

  private broadcastGoal(): void {
    this.broadcast(this.goalEvent());
  }

  /** Current goal state (for API reads). */
  getGoal(): SessionGoal {
    return this.goal;
  }

  /**
   * Set or replace the session goal. Replacing resets achievement. The agent
   * learns the new goal via a one-shot reminder on the next user turn (the
   * query's system prompt is fixed at creation), so `goalAnnounced` is reset.
   */
  async setGoal(text: string): Promise<SessionGoal> {
    const trimmed = text.trim();
    if (!trimmed) return this.clearGoal();
    this.goal = await setSessionGoal(this.cwd, this.id, trimmed);
    this.goalAnnounced = false;
    this.broadcastGoal();
    return this.goal;
  }

  /** Clear the session goal (and any achievement). */
  async clearGoal(): Promise<SessionGoal> {
    this.goal = await clearSessionGoal(this.cwd, this.id);
    this.goalAnnounced = true; // nothing left to announce
    this.broadcastGoal();
    return this.goal;
  }

  /**
   * Count snapshot items the model has NOT marked completed. "Open" drives
   * every staleness gate: an all-completed list is handled by the turn-end
   * auto-clear, and a list with zero open items must never trip a stale flag
   * or a reminder (that was the "noise with nothing to remind about" bug).
   */
  private static openTodoCount(snapshot: readonly unknown[] | null): number {
    if (!snapshot) return 0;
    return snapshot.filter(
      (t) => (t as { status?: unknown }).status !== "completed",
    ).length;
  }

  /**
   * Flip the staleness flag and, only on an actual change, broadcast the
   * current snapshot with the new `todosStale` value so the UI dims / badges
   * (or un-dims). Includes the live `todos` payload so the flag-only repaint
   * doesn't wipe the client's list. No-op when the value is unchanged — keeps
   * the wire quiet (no per-turn repaint spam).
   */
  private setTodosStale(stale: boolean): void {
    if (this.todosStale === stale) return;
    this.todosStale = stale;
    this.broadcast({
      type: "session_snapshot",
      todos: this.latestTodosSnapshot ?? [],
      todosStale: stale,
    });
  }

  /**
   * The model engaged the to-do list this turn (TodoWrite / TaskCreate /
   * TaskUpdate / TaskList). Resets the WITHIN-TURN silence counters that drive
   * the mid-turn reminder — the model just acted, so it isn't going quiet.
   *
   * Deliberately does NOT reset the turn-to-turn progress counter or un-stale
   * the list: a "touch" is not the same as PROGRESS. Adding 14 more items to a
   * 0/12 list, or re-emitting the same all-pending list, is a touch but moves
   * nothing forward — that's the "0/26 and growing" runaway the user hit.
   * Only real completion progress (more items done, or the list pruned),
   * evaluated at turn end in `maybeAutoSyncTodosOnTurnEnd`, resets staleness.
   */
  private markTodosTouchedThisTurn(): void {
    this.todosTouchedThisTurn = true;
    this.toolUsesSinceTodoTouch = 0;
    this.firedMidTurnTodoReminderThisTurn = false;
  }

  /**
   * Drop the agent's TodoWrite snapshot — the user-facing "this list is
   * dead, stop showing it" lever. Wired from the chat-level `TodosBanner`
   * Clear button and the rail's To-dos eraser; also re-invoked internally
   * from `start()` for the staleness auto-clear.
   *
   * Always advances the cutoff, always persists the marker, always
   * broadcasts the empty snapshot — even when the server-side
   * `latestTodosSnapshot` is already null. That asymmetry-tolerant rule is
   * load-bearing: the client's `latestTodos` and the server's snapshot are
   * two independent accumulators. The client rebuilds its list from
   * replayed `TodoWrite` / `TaskCreate` tool_use events on every reconnect,
   * while the server snapshot can already be null from a prior auto-clear
   * (whose cutoff bounced those replays). Skipping the broadcast in that
   * state would no-op the click for every user whose UI is showing a
   * rebuilt list — the exact "Clear button does nothing" symptom we
   * saw. Idempotent for honestly-empty cases, load-bearing for the
   * asymmetric one.
   *
   * Durability rides on `mergeSessionState({ todosClearedAt })`: a later
   * server restart that rebuilds from disk JSONL replays every `TodoWrite`
   * / `TaskCreate` through `captureSnapshotState`, and the seeded
   * `latestTodosSnapshotAt` cutoff bounces every pre-clear entry. The
   * `subscribe()` synthetic snapshot then paints `[]` for late
   * subscribers, overriding any list the client may have rebuilt from the
   * SSE-replayed tool_use events that the cutoff bounced server-side but
   * couldn't pull off the wire.
   */
  async clearTodos(reason: "manual" | "stale" | "completed" = "manual"): Promise<void> {
    const prevCount = this.latestTodosSnapshot?.length ?? 0;
    const at = Date.now();
    // Set in-memory state first so a racing `TodoWrite` tool_use (already
    // observed but not yet captured by `broadcast()`) lands AFTER the
    // cutoff and survives the clear.
    this.latestTodosSnapshot = null;
    this.latestTodosSnapshotAt = at;
    this.pendingTaskCreates.clear();
    // Rearm the stale-TodoWrite turn counter — we don't want the next
    // turn to immediately fire the gentle nudge (the list is gone; there's
    // nothing left to "prune").
    this.turnsSinceTodoWrite = 0;
    // The list is gone — reset all staleness bookkeeping so a fresh list
    // (e.g. a later TaskCreate) starts from a clean slate, and the flag
    // doesn't linger as `true` over an empty list.
    this.turnsTodosNoProgress = 0;
    this.lastTodosDoneCount = 0;
    this.lastTodosTotalCount = 0;
    this.todosStale = false;
    this.toolUsesSinceTodoTouch = 0;
    try {
      await mergeSessionState(this.cwd, this.id, { todosClearedAt: at });
    } catch {
      // best-effort: a missed marker would let a future server restart
      // re-replay the JSONL TodoWrites; the live broadcast below still
      // gives every connected tab an empty state immediately.
    }
    // `todosStale: false` rides the empty snapshot so a client that had the
    // banner dimmed repaints clean (the empty list already hides it, but
    // being explicit keeps the wire honest).
    this.broadcast({ type: "session_snapshot", todos: [], todosStale: false });
    // Transient toast for system-initiated closes only. Manual clears
    // (the user clicked Clear) don't need a toast — the user already
    // knows what they just did, and an "I cleared the list" notification
    // for an action the user just took reads as either dismissive or
    // chatty. Stale + all-completed clears DO benefit: the snapshot
    // simply vanishing on its own otherwise looks indistinguishable
    // from a bug, especially on a long session.
    //
    // Fire AFTER the empty `session_snapshot` so a client renderer that
    // pivots off the toast (e.g. "Cleared 6 completed todos") has the
    // empty state already in hand — no jank where the snapshot is still
    // populated when the toast claims to have cleared it.
    if (reason !== "manual" && prevCount > 0) {
      this.broadcast({
        type: "todos_auto_cleared",
        reason,
        count: prevCount,
      });
    }
    if (sessLoadDebug()) {

      console.log("[sess-load] clearTodos", { id: this.id, reason, prevCount });
    }
  }

  /**
   * Apply persisted `manualTodoOverrides` to `latestTodosSnapshot` in
   * place. Pure transform — no broadcast, no persist (the overrides are
   * already in `this.manualTodoOverrides` and on disk via the prior
   * `updateTodoItem` calls that wrote them). Called from `start()` AFTER
   * disk replay finishes and the staleness auto-clear has had its say.
   *
   * Semantics:
   *   - `"deleted"` → drop the item from the snapshot entirely.
   *   - `"completed"` / `"pending"` / `"in_progress"` → replace the
   *     status field, leave the rest of the entry alone.
   *   - Override for an id that doesn't appear in the snapshot → no-op
   *     (the model already pruned it; the override is moot but harmless
   *     to keep around in case the model re-emits the same id later).
   *
   * Idempotent on an empty / null snapshot: nothing to apply to, returns
   * without touching state. Returns the number of overrides actually
   * applied so callers/tests can assert observable effect without
   * re-reading the snapshot.
   */
  private applyManualTodoOverrides(): number {
    if (!this.latestTodosSnapshot || this.latestTodosSnapshot.length === 0) return 0;
    if (Object.keys(this.manualTodoOverrides).length === 0) return 0;
    let applied = 0;
    let next = this.latestTodosSnapshot;
    for (const [id, action] of Object.entries(this.manualTodoOverrides)) {
      if (action === "deleted") {
        const before = next.length;
        next = next.filter((t) => (t as Record<string, unknown>).id !== id);
        if (next.length !== before) applied += 1;
        continue;
      }
      let didApply = false;
      next = next.map((t) => {
        const entry = t as Record<string, unknown>;
        if (entry.id !== id) return t;
        didApply = true;
        return { ...entry, status: action };
      });
      if (didApply) applied += 1;
    }
    this.latestTodosSnapshot = next;
    return applied;
  }

  /**
   * User-driven per-item mutation — the "I'll mark this myself, I don't
   * need the model to acknowledge it" lever. Invoked from the chat-level
   * `TodosBanner` (clickable icon / × button) and the rail's To-dos
   * widget. Distinct from `clearTodos` (full wipe) and from anything the
   * model itself emits (TodoWrite / TaskUpdate).
   *
   * Mutation semantics:
   *   - `"complete"` → flip `status` to `"completed"` on the matching item.
   *   - `"reopen"` → flip `status` to `"pending"` (un-complete or re-open
   *     a model-completed item the user disagrees with).
   *   - `"in_progress"` → flip `status` to `"in_progress"` (rare; offered
   *     for symmetry with the model's own status set).
   *   - `"delete"` → filter the matching item out of the snapshot.
   *
   * Override persistence rides on `mergeSessionState({manualTodoOverrides})`:
   * a server restart that rebuilds from disk JSONL replays the model's
   * pre-override transcript through `captureSnapshotState`, and the
   * persisted overrides are then re-applied on top via
   * `applyManualTodoOverrides` from `start()`. Clear-on-touch is wired in
   * `captureSnapshotState`'s TodoWrite / TaskCreate / TaskUpdate branches:
   * once the model engages with the id, the override is dropped so the
   * model's fresh assertion wins.
   *
   * Cutoff: bumps `latestTodosSnapshotAt = at` so a concurrent late
   * `TodoWrite` / `TaskCreate` tool_use observed but not yet processed by
   * `broadcast()` lands AFTER the cutoff — protects the user's click from
   * being overwritten by a stale snapshot replacement in the same turn.
   * Same shape as `clearTodos`.
   *
   * Returns `{ok: false, error}` for diagnosable failure modes:
   *   - No snapshot (after a wholesale Clear): nothing to mutate.
   *   - Item id not present in snapshot: stale UI, no-op.
   *
   * On success, mutates in-memory state, persists the override, and
   * broadcasts the updated snapshot so every connected tab repaints.
   */
  async updateTodoItem(
    itemId: string,
    action: "complete" | "reopen" | "in_progress" | "delete",
  ): Promise<{ ok: true } | { ok: false; error: string }> {
    if (!itemId || typeof itemId !== "string") {
      return { ok: false, error: "invalid item id" };
    }
    if (!this.latestTodosSnapshot || this.latestTodosSnapshot.length === 0) {
      return { ok: false, error: "no active todo list" };
    }
    const exists = this.latestTodosSnapshot.some(
      (t) => (t as Record<string, unknown>).id === itemId,
    );
    if (!exists) {
      return { ok: false, error: "item not found" };
    }
    const at = Date.now();
    const overrideStatus: "completed" | "pending" | "in_progress" | "deleted" =
      action === "complete"
        ? "completed"
        : action === "reopen"
        ? "pending"
        : action === "in_progress"
        ? "in_progress"
        : "deleted";
    // Mutate in-memory snapshot synchronously so a racing `captureSnapshotState`
    // sees the new state on its next read. Set the cutoff to `at` so any
    // pre-update TodoWrite/TaskCreate replays that arrive after this point
    // can't undo the change. We DON'T null the snapshot the way
    // `clearTodos` does — this is a targeted item edit, not a wipe.
    if (overrideStatus === "deleted") {
      this.latestTodosSnapshot = this.latestTodosSnapshot.filter(
        (t) => (t as Record<string, unknown>).id !== itemId,
      );
    } else {
      this.latestTodosSnapshot = this.latestTodosSnapshot.map((t) => {
        const entry = t as Record<string, unknown>;
        if (entry.id !== itemId) return t;
        return { ...entry, status: overrideStatus };
      });
    }
    this.latestTodosSnapshotAt = at;
    this.manualTodoOverrides = { ...this.manualTodoOverrides, [itemId]: overrideStatus };
    try {
      await mergeSessionState(this.cwd, this.id, {
        manualTodoOverrides: this.manualTodoOverrides,
      });
    } catch {
      // best-effort: a missed persist would let a future server restart
      // re-show the un-overridden state; the live broadcast below still
      // updates every connected tab immediately.
    }
    this.broadcast({
      type: "session_snapshot",
      todos: this.latestTodosSnapshot ?? [],
      todosStale: this.todosStale,
    });
    return { ok: true };
  }

  /**
   * Drop a single manual override from the LIVE in-memory set, and persist
   * the change. Called from `captureSnapshotState` whenever the model
   * touches an id that has an active override — the model is asserting a
   * fresh fact about that id, so the user's stale override should not
   * survive into the next replay.
   *
   * Skipped entirely while `isReplayingTranscript` is true. By invariant,
   * anything in the persisted override map represents user clicks that
   * the live model NEVER ENGAGED WITH (live `clearManualTodoOverrideFor`
   * already wiped the override on the first model touch, and the wipe
   * was persisted). Replayed historical events therefore predate every
   * surviving override, and a replay-time clear would defeat exactly the
   * cross-restart durability the override map exists to provide.
   *
   * Fire-and-forget on the persist side: a missed write just means the
   * override re-appears on next restart and we'll clear it again on the
   * next live model touch. No correctness gap, just an extra cycle.
   */
  private clearManualTodoOverrideFor(itemId: string): void {
    if (this.isReplayingTranscript) return;
    if (!(itemId in this.manualTodoOverrides)) return;
    const next = { ...this.manualTodoOverrides };
    delete next[itemId];
    this.manualTodoOverrides = next;
    void mergeSessionState(this.cwd, this.id, {
      manualTodoOverrides: this.manualTodoOverrides,
    }).catch(() => {});
  }

  /**
   * Turn-end to-do sync — invoked from the `consume()` `result` handler
   * on `subtype: "success"`. Two honest paths (see the call site for the
   * destructiveness rationale):
   *
   *   - ALL-COMPLETED: every snapshot item has `status === "completed"`.
   *     The model itself produced the "completed" status; the list has
   *     no live work left to surface. Clear via `clearTodos("completed")`
   *     so the banner and rail repaint empty without the user reaching
   *     for the Clear button. Note: `[].every(...)` is true on the empty
   *     array, so the explicit length>0 gate matters.
   *
   *   - PER-TURN AWARENESS: any open snapshot (at least one item with a
   *     non-completed status) → queue a one-shot `todos-current` reminder
   *     for the user's NEXT turn that dumps the live list as context.
   *     Fires every turn (no cadence), drops the prior "ignore if not
   *     applicable" softener, and the `todosTouchedThisTurn` flag is
   *     deliberately NOT consulted — keeping the list resident every turn
   *     matches Claude Code's CLI behavior and avoids the "model touched
   *     once 4 turns ago, list now stale" failure mode the old cadence
   *     left open. A turn that DID touch the list still gets the next-turn
   *     reminder; the body shows the new state and is no-op for the model.
   *
   * Best-effort: a `clearTodos` reject is swallowed so a transient DB
   * write failure doesn't crash the iterator's result handler.
   */
  private async maybeAutoSyncTodosOnTurnEnd(): Promise<void> {
    const snapshot = this.latestTodosSnapshot;
    const rebuiltFromTaskList = this.todosRebuiltFromTaskListThisTurn;
    // Rearm at the END of every turn so a disk-replay path that left the
    // flag set to `true` (from historical TodoWrites) can't bleed into the
    // FIRST live turn's decisions downstream. The `sendInput` reset stays
    // as belt-and-suspenders for the sane path.
    this.todosTouchedThisTurn = false;
    this.todosRebuiltFromTaskListThisTurn = false;
    // Per-turn mid-turn bookkeeping resets here too (belt-and-suspenders for
    // the `sendInput` reset) so an errored/interrupted prior turn that
    // skipped `sendInput`'s reset can't leak a "fired" flag forward.
    this.toolUsesSinceTodoTouch = 0;
    this.firedMidTurnTodoReminderThisTurn = false;
    // No snapshot or empty list → nothing to keep the model aware of, and no
    // list to be stale about. Reset the progress baseline so a fresh list
    // later starts clean.
    if (!snapshot || snapshot.length === 0) {
      this.turnsTodosNoProgress = 0;
      this.lastTodosDoneCount = 0;
      this.lastTodosTotalCount = 0;
      return;
    }
    const allCompleted = snapshot.every(
      (t) => (t as { status?: unknown }).status === "completed",
    );
    if (allCompleted) {
      // Suppress the all-completed auto-clear for one turn if the
      // snapshot was just rebuilt by a TaskList read. Pattern: the user
      // asked "what tasks do I have?" or "mark them done" on a previously-
      // cleared rail — the TaskList result repopulates the snapshot mid-
      // turn (see captureSnapshotState), but without this guard the
      // turn-end auto-clear immediately wipes it again, so the user sees
      // the same (0) rail they were complaining about. Skipping for one
      // turn lets the user actually SEE the rebuilt list; on a subsequent
      // turn that finishes all-done WITHOUT another TaskList read, this
      // path re-arms and clears normally — the user's stated preference
      // ("keep clearTodos auto-firing on stop-reason completed + all-done")
      // is preserved everywhere except the explicit "show me" moment.
      // All items done — nothing open to be stale about. Reset the baseline
      // (the list is about to be cleared anyway, but the rebuilt-from-TaskList
      // early-return path leaves it intact, so keep the bookkeeping honest).
      this.turnsTodosNoProgress = 0;
      this.lastTodosDoneCount = 0;
      this.lastTodosTotalCount = 0;
      if (rebuiltFromTaskList) return;
      await this.clearTodos("completed").catch(() => {});
      return;
    }
    // Open items remain. Track turn-counted staleness on a PROGRESS signal,
    // not a "did the model touch the list" one. The screenshot failure — a
    // 0/26 list that grows every run — is the model TOUCHING the list every
    // turn (adding items) while completing nothing. A touch-based reset would
    // keep that list alive forever; a progress-based one correctly lets it go
    // stale. "Progress" = at least one more item completed than last turn, OR
    // the list shrank (the model pruned). Either is a sign the list is being
    // used as a real tracker; neither happening across several turns is the
    // dysfunction (abandonment OR runaway) we clean up.
    const doneCount = snapshot.filter(
      (t) => (t as { status?: unknown }).status === "completed",
    ).length;
    const totalCount = snapshot.length;
    const progressed =
      doneCount > this.lastTodosDoneCount ||
      totalCount < this.lastTodosTotalCount;
    this.lastTodosDoneCount = doneCount;
    this.lastTodosTotalCount = totalCount;
    if (progressed) {
      this.turnsTodosNoProgress = 0;
      this.setTodosStale(false);
    } else {
      this.turnsTodosNoProgress += 1;
      if (this.turnsTodosNoProgress >= TODOS_STALE_CLEAR_TURNS) {
        // Graduated upgrade: a list the model has made no progress on for this
        // many turns is auto-cleared. `clearTodos("stale")` fires the transient
        // toast so the list vanishing doesn't read as a bug, and resets all
        // staleness state. This is the "then auto-clear" half the user chose.
        await this.clearTodos("stale").catch(() => {});
        return;
      }
      if (this.turnsTodosNoProgress >= TODOS_STALE_FLAG_TURNS) {
        // The "flag" half: dim the banner / show a badge so a frozen "0/N"
        // stops reading as live truth, without destroying the content yet.
        this.setTodosStale(true);
      }
    }
    // Queue the awareness reminder for next turn. We pass the full snapshot
    // (including any completed items) so the model sees the actual state —
    // strikethroughs and all — not a filtered view that would let it forget
    // items it already finished.
    const body = todosCurrentReminderBody(snapshot);
    queueReminder(this, "todos-current", body);
  }

  /**
   * Mark the current goal ended — invoked by the in-process
   * `report_goal_achieved` tool. `endedBy: "limit"` (CC 2.1.354) when only
   * the user-written limit in the goal ended it, so the banner doesn't
   * celebrate. A goal that ended at its limit can still be upgraded to
   * "achieved" if the user asks to keep going and the objective is then met.
   * Otherwise a no-op when there's no goal or it already ended (the model
   * occasionally double-calls). Returns whether the goal changed, so the
   * tool's reply to the model is truthful.
   */
  async markGoalAchieved(summary: string, endedBy: GoalEndedBy = "achieved"): Promise<boolean> {
    if (!this.goal.goal) return false;
    if (this.goal.achieved && !(this.goal.endedBy === "limit" && endedBy === "achieved")) return false;
    this.goal = await setGoalAchieved(this.cwd, this.id, summary, endedBy);
    this.broadcastGoal();
    return this.goal.achieved;
  }

  /**
   * Interrupt the current turn. SDK 0.3.205 — on a CLI advertising the
   * `interrupt_receipt_v1` capability, `query.interrupt()` resolves to a
   * typed receipt (`{ still_queued: string[] }`) listing uuids of async
   * user messages that will still run despite the interrupt (queued
   * commands, or a batch already dequeued for the imminent turn). Older
   * CLIs resolve to `undefined`. We forward that list to the route so the
   * client can warn the user instead of assuming Stop fully drained the
   * queue — most relevant to the `sendInput` "mid-turn user inject" path
   * (`wasMidTurn`), which pushes a second message onto the SDK's own
   * input queue while a turn is in flight.
   *
   * CC 2.1.346 — "Fixed Stop not ending a /loop that sets its own pace".
   * `opts.userStop` is set ONLY by the Stop button's route: that interrupt
   * also cancels pending self-paced `/loop` wake-ups (`ScheduleWakeup`), so
   * the loop doesn't re-arm itself after the user stopped it. Any internal
   * interrupt must leave it unset — it would otherwise end the user's loop.
   * Cron loops are untouched either way. `cancelledLoopWakeups` is the
   * count the CLI reports (0 on older CLIs and internal interrupts).
   */
  async interrupt(
    opts: { userStop?: boolean } = {},
  ): Promise<{ stillQueued: string[]; cancelledLoopWakeups: number }> {
    if (!this.query) return { stillQueued: [], cancelledLoopWakeups: 0 };
    // Taken before any await: only wake-ups armed up to the Stop are ended.
    const stopAt = Date.now();
    // CC 2.1.316 parity — "Self-hosted runner: Fixed a message sent while
    // Claude was working being answered after a Stop, once the session's
    // process had been replaced". Stop leaves queued messages in place and
    // this Session won't drain them (only a successful turn does), but a
    // replacement Session — dead-process restart, account switch, idle-reaper
    // revival, server restart — drains the persisted queue at the end of
    // `start()`. Mark what's queued behind the stopped turn as held so that
    // drain leaves it alone. The hold lasts until a turn here ends in success
    // (a message sent after the Stop queues behind the held rows, it doesn't
    // release them) or the user sends a held row explicitly (Send now /
    // send-all). Status is read before any await; a DB failure must never
    // stop the interrupt itself from going out.
    if (this.getStatus() !== "idle") {
      try {
        await holdAllQueued(this.cwd, this.id);
        this.queueCache = this.queueCache.map((r) => ({ ...r, heldByStop: true }));
        // CC 2.1.352 — let the queue strip say the rows are held.
        if (this.queueCache.length > 0) this.broadcastQueue();
      } catch {
        // best-effort — worst case is the pre-2.1.316 behaviour
      }
    }
    // `cancelLoopWakeups` is an `@internal` field of the SDK's interrupt
    // options (sent as `cancel_loop_wakeups`; the receipt then carries a
    // numeric `cancelled_loop_wakeups`) — the public d.ts declares
    // `interrupt()` with no params. Cast the object, not a detached method:
    // `interrupt` needs its `this`.
    const query = this.query as unknown as {
      interrupt(o?: { cancelLoopWakeups?: boolean }): Promise<
        (SDKControlInterruptResponse & { cancelled_loop_wakeups?: number }) | undefined
      >;
    };
    const receipt = await (opts.userStop ? query.interrupt({ cancelLoopWakeups: true }) : query.interrupt()).catch(
      () => undefined,
    );
    const cancelledLoopWakeups = opts.userStop ? readCancelledLoopWakeups(receipt) : 0;
    if (cancelledLoopWakeups > 0) {
      // Same marking as a `ScheduleWakeup { stop: true }`; the event lets every
      // tab's rail (which only reduces SDK frames) flip its chip too.
      cancelLiveWakeups(this.scheduledLoops.values(), stopAt);
      this.broadcast({ type: "loop_wakeups_cancelled", at: stopAt, count: cancelledLoopWakeups });
    }
    return { stillQueued: receipt?.still_queued ?? [], cancelledLoopWakeups };
  }

  /**
   * Restricted mode (2.1.248 `--restricted`) refuses `bypassPermissions`.
   * Returns `"default"` in place of a bypass request when restricted; passes
   * every other mode through unchanged. Applied both at construction and on
   * every `setPermissionMode` so a runtime switch can't escape the lockdown.
   */
  private coerceRestrictedMode(mode: PermissionMode): PermissionMode {
    return this.restrictedMode && mode === "bypassPermissions" ? "default" : mode;
  }

  /**
   * `opts.skipAutoExitReminder` — set by `leaveAutoIfModelUnsupported` when
   * the HOST (not the user) takes the session out of auto because the model
   * can't run there. The `## Exited Auto Mode` reminder is the CLI's response
   * to a user Shift+Tab ("the user may now want to interact more directly"),
   * which would misdescribe a capability kick-out; the engine already tells
   * the model on its side ("<model> doesn't support auto mode").
   */
  setPermissionMode(
    mode: PermissionMode,
    opts: { skipAutoExitReminder?: boolean; userPicked?: boolean } = {},
  ): Promise<SetPermissionModeResult> {
    // CC 2.1.314: run switches one at a time, so each one's rollback target
    // (`prev`) is a mode the engine already answered for. Two quick refused
    // switches could otherwise roll back onto the first, also-refused pick.
    const run = this.permissionModeChain.then(() => this.applyPermissionMode(mode, opts));
    this.permissionModeChain = run.catch(() => undefined);
    return run;
  }

  private async applyPermissionMode(
    mode: PermissionMode,
    opts: { skipAutoExitReminder?: boolean; userPicked?: boolean },
  ): Promise<SetPermissionModeResult> {
    // Restricted mode refuses bypassPermissions — coerce before anything else
    // so the lockdown holds regardless of what the client requested.
    mode = this.coerceRestrictedMode(mode);
    // Auto mode can be disabled via settings (Claude Code TUI parity,
    // 2.1.207: `disableAutoMode` in `~/.claude/settings.json`). Coerce a
    // requested "auto" back to "default" server-side so the gate holds
    // regardless of what the client sent — the ModeSelector UI also hides
    // "Auto" via `useDisableAutoMode`, but this is the authoritative check.
    // User scope ONLY, matching upstream's 2.1.207 change to stop reading
    // auto-mode config from the repo-local `.claude/settings.local.json`.
    if (mode === "auto") {
      const gate = await readSettings("user", this.cwd).catch(() => ({}) as ClaudeSettings);
      if (isAutoModeDisabled(gate)) mode = "default";
    }
    // CC 2.1.299 parity — "Fixed SDK and headless sessions staying in auto
    // mode after the host switched to a model that doesn't support auto
    // mode". `setModel` leaves auto on the switch itself; this gate keeps a
    // later request from putting the session straight back in — most
    // importantly the tab-switch wake POST, whose reconciler re-applies the
    // workspace default (which may be `auto`) to a live session. Unknown
    // capability (no query yet, model not in the catalog, fetch stalled)
    // leaves the request alone — see `shouldLeaveAutoForModel`.
    let autoCheckedModel: string | undefined;
    if (mode === "auto") {
      autoCheckedModel = this.model ?? this.sdkModel;
      const info = await this.modelCatalogInfo(autoCheckedModel);
      if (shouldLeaveAutoForModel(mode, info)) mode = "default";
    }
    // Plan-mode re-entry reminder (Claude Code TUI parity, feature 33). When
    // the user flips back into plan mode after a prior planning round in
    // this session, queue a `plan-mode-reentry` reminder citing the
    // previously resolved plan — the CLI does the same against an on-disk
    // plan file, which Claudius doesn't have, so we lean on the JSON state
    // bag (`priorPlan`) populated in `resolvePlan`. Persist-backed (vs the
    // in-memory counters used by stale-todowrite / date-change) because
    // "previous planning session" should survive resume, matching the
    // CLI's on-disk semantics. Gate on the *transition*: a redundant
    // `setPermissionMode("plan")` while already in plan mode (or the
    // direct field write in `resolvePlan` flipping to `acceptEdits`) must
    // not re-fire the reminder.
    const wasPlan = this.permissionMode === "plan";
    // Auto-mode exit reminder (Claude Code TUI parity, feature 34). When
    // the user Shift+Tabs out of `auto`, the CLI injects a `## Exited Auto
    // Mode` reminder so the agent shifts back to an interactive posture.
    // Capture `wasAuto` BEFORE the mode write — same shape as `wasPlan`
    // above — and gate on the *transition* so a redundant
    // `setPermissionMode("auto")` while already in auto can't re-fire.
    const wasAuto = this.permissionMode === "auto";
    const prev = this.permissionMode;
    const seq = ++this.permissionModeSeq;
    this.permissionMode = mode;
    // CC 2.1.314 parity — "[Cloud sessions] Fixed the permission mode picker
    // staying on Auto after a running … session refused the switch; it now
    // shows the mode in use and tells you". The engine answers a refused
    // `set_permission_mode` with an error control response, and
    // `Query.setPermissionMode` rejects. That rejection used to be dropped,
    // so `mode_changed` broadcast the requested mode to every tab while the
    // engine kept the old one. Now roll back and report the refusal.
    let substitutedFrom: PermissionMode | undefined;
    if (this.query) {
      try {
        // SDK 0.3.332: resolves with the mode now in effect, "which is not
        // always the mode asked for: record `mode`, not the argument"
        // (undefined on an older engine or an answer that names none, where
        // the argument stays the best guess). Everything below (reminders,
        // the `mode_changed` broadcast, the revive record, the return value)
        // then uses what the engine is really in. Skipped when plan acceptance
        // wrote the mode during the await, as with the rollback below.
        const answer = await this.query.setPermissionMode(mode);
        const effective = answer?.mode;
        if (effective && effective !== mode && seq === this.permissionModeSeq) {
          substitutedFrom = mode;
          mode = effective;
          this.permissionMode = effective;
        }
      } catch (err) {
        const reason = err instanceof Error ? err.message : String(err);
        // A dead or closing session can't answer at all ("Query closed
        // before response received"). That isn't a refusal: keep the pick,
        // as before, so the restart (`getRebuildOpts`) carries it.
        if (!this.isDead() && !this.done && !isTransportClosedError(reason)) {
          // Only undo our own write: plan acceptance may have written the
          // mode during the await.
          if (seq === this.permissionModeSeq) {
            this.permissionMode = prev;
            this.broadcast({ type: "mode_changed", mode: prev });
          }
          return { mode: this.permissionMode, refused: { requested: mode, reason } };
        }
      }
    }
    // Reminders only once the engine took the switch — a refused switch
    // didn't leave plan or auto.
    if (!wasPlan && mode === "plan") {
      const state: Record<string, unknown> = await getSessionState(this.cwd, this.id).catch(
        () => ({}),
      );
      const priorPlan = typeof state.priorPlan === "string" ? state.priorPlan.trim() : "";
      if (priorPlan) {
        queueReminder(this, "plan-mode-reentry", planModeReentryReminderBody(priorPlan));
      }
    }
    if (wasAuto && mode !== "auto" && !opts.skipAutoExitReminder) {
      queueReminder(this, "auto-mode-exit", autoModeExitReminderBody());
    }
    this.broadcast({
      type: "mode_changed",
      mode,
    });
    // CC 2.1.317 — record the switch so a reap or restart before the next
    // prompt still knows it (see `pickRecordedPermissionMode`). Only here,
    // after the engine took it: a refused switch returned above. Skipped when
    // plan acceptance wrote the mode during the await — `resolvePlan`
    // recorded its own `acceptEdits`, which is the mode in use.
    if (seq === this.permissionModeSeq) {
      // CC 2.1.352 — note whether the user picked it (`resumePermissionMode`
      // carries a user-picked Manual over a resume).
      void mergeSessionState(this.cwd, this.id, permissionModeRecord(mode, Date.now(), !!opts.userPicked)).catch(
        () => {},
      );
    }
    // A `setModel` that landed during the awaits above ran its auto check
    // while the mode wasn't `auto` yet, so nothing re-checked the new model
    // against the `auto` just written — do it now (after our own
    // `mode_changed`, so the `default` one broadcasts last).
    if (mode === "auto" && (this.model ?? this.sdkModel) !== autoCheckedModel) {
      await this.leaveAutoIfModelUnsupported(this.model ?? this.sdkModel, undefined, { insideModeSwitch: true });
    }
    return substitutedFrom
      ? { mode: this.permissionMode, substituted: { requested: substitutedFrom } }
      : { mode: this.permissionMode };
  }

  getPermissionMode(): PermissionMode {
    return this.permissionMode;
  }

  /**
   * The SDK catalog row (`supportedModels()`) for `model`, or `undefined`
   * when it can't be determined: no live query, no model id, an id the
   * catalog doesn't list, or a failed fetch. `supportedModels()` resolves
   * from the query's initialization handshake, so on a just-started session
   * it waits for the CLI to come up — bounded here so a slow or wedged
   * spawn can't hang `setPermissionMode` (and the session-create reconciler
   * awaiting it). A timeout is "unknown", same as a failure.
   */
  private async modelCatalogInfo(
    model: string | undefined,
    timeoutMs = 3_000,
  ): Promise<ModelInfo | undefined> {
    if (!this.query || !model) return undefined;
    let timer: NodeJS.Timeout | undefined;
    try {
      const models = await Promise.race([
        this.query.supportedModels(),
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => resolve(undefined), timeoutMs);
          timer.unref?.();
        }),
      ]);
      return models ? findModelInfo(models, model) : undefined;
    } catch {
      return undefined;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  /**
   * CC 2.1.299 parity — "Fixed SDK and headless sessions staying in auto
   * mode after the host switched to a model that doesn't support auto mode".
   * Claudius is the host: `this.permissionMode` is what the mode pill shows,
   * what `getRebuildOpts()` carries into a restart/recovery, and what the
   * next `setPermissionMode` transition is measured against. When the model
   * moves to one whose catalog row says `supportsAutoMode: false`, drop to
   * `default` through the normal `setPermissionMode` path (so `mode_changed`
   * broadcasts and the SDK is told — harmless if the engine already kicked
   * itself out), minus the user-Shift+Tab exit reminder.
   *
   * Returns the model's display name when it left auto (the caller surfaces
   * the notice), `undefined` otherwise. `models` lets a caller that already
   * fetched the catalog reuse it.
   */
  private async leaveAutoIfModelUnsupported(
    model: string | undefined,
    models?: readonly ModelInfo[],
    opts: { insideModeSwitch?: boolean } = {},
  ): Promise<string | undefined> {
    if (this.permissionMode !== "auto" || !model) return undefined;
    const info = models ? findModelInfo(models, model) : await this.modelCatalogInfo(model);
    if (!shouldLeaveAutoForModel(this.permissionMode, info)) return undefined;
    // From inside a running mode switch, apply directly: queueing behind the
    // switch that's waiting on us would deadlock the serialized chain.
    const switched = opts.insideModeSwitch
      ? await this.applyPermissionMode("default", { skipAutoExitReminder: true })
      : await this.setPermissionMode("default", { skipAutoExitReminder: true });
    // The engine refused to leave auto: the session is still in auto, so
    // there is no "auto mode is off" to announce.
    if (switched.refused) return undefined;
    return info?.displayName || model;
  }

  /**
   * Snapshot of the session-only loops/wake-ups armed via the SDK's
   * `CronCreate` / `ScheduleWakeup` tools. Returned as a fresh array so
   * callers can't mutate the internal Map.
   *
   * Used by `GET /api/schedule/session-loops` to surface in-flight loops
   * on the `/schedule` page across every open session.
   */
  getScheduledLoops(): SessionLoop[] {
    return [...this.scheduledLoops.values()];
  }

  /** See `forkLineage`. Empty for a session that isn't a fork, or on any error. */
  private readForkLineage(id: string): Promise<Map<string, ForkedFrom>> {
    let lineage = this.forkLineage.get(id);
    if (!lineage) {
      lineage = (async () => {
        const file = await findResumedTranscriptPath(id, this.cwd);
        return file ? readForkedFromByUuid(file) : new Map<string, ForkedFrom>();
      })().catch(() => new Map<string, ForkedFrom>());
      this.forkLineage.set(id, lineage);
    }
    return lineage;
  }

  /**
   * True while a `/loop` wake-up or session cron armed in this session is
   * still going to fire — the idle reaper must keep the SDK process (which
   * holds the timer) alive. See `loop-keepalive.ts`.
   */
  hasArmedLoops(now: number = Date.now()): boolean {
    // CC 2.1.311 — a dead SDK process took the loop timers with it, so an
    // ended session has nothing to keep alive. Without this the reaper
    // re-armed forever and pinned the dead Session in memory.
    if (this.done) return false;
    return hasArmedLoop(this.scheduledLoops.values(), now);
  }

  /**
   * CC 2.1.319 parity — true while a backgrounded agent / workflow / teammate
   * this session started is still running, so the idle reaper doesn't end
   * the SDK process under it (Claudius's `/clear` leaves the old session
   * subscriber-less, and the reap used to kill its background agents).
   * Shells, monitors and MCP tasks don't count; bounded by
   * `BACKGROUND_AGENT_KEEPALIVE_MS` of task silence. See
   * `background-agent-keepalive.ts`.
   */
  hasLiveBackgroundAgents(now: number = Date.now()): boolean {
    if (this.done) return false;
    return hasLiveBackgroundAgent(this.taskMetaById.values(), this.lastTaskEventAt, now);
  }

  /**
   * CC 2.1.311 parity — "Fixed a background session that crashed between
   * turns not being restarted while it was attached, pinned, or had a
   * scheduled task or wake-up set". True when the SDK process ended on its
   * own (crash, non-zero exit, iterator error) rather than through `end()` —
   * the reaper, a restart, or a delete all abort the controller first.
   * `sendInput` bails on `done`, so a dead session silently drops every
   * message until `SessionManager.restartIfDead` rebuilds it.
   */
  isDead(): boolean {
    return this.done && (this.diedOnItsOwn || !this.abortController.signal.aborted);
  }

  /**
   * True once this instance's SDK process sent a live `system:init` (not one
   * replayed from the transcript), i.e. it actually came up. Passive callers
   * of `SessionManager.restartIfDead` (stream connect, pollers) only restart
   * such a session — one that "crashed between turns". A process that dies on
   * boot never gets here; restarting it from a poll just spawns another
   * doomed child and swaps the instance out from under its open tabs.
   */
  cameUpLive(): boolean {
    return this.sawLiveInit;
  }

  /**
   * Close every attached SSE stream (the stream route registers its
   * `controller.close()` via `subscribe(…, { onClose })`). Used after the
   * session was rebuilt under the same id: the tabs' EventSources reconnect,
   * the stream route resolves the NEW Session, and its replay brings them
   * up to date. Without this an open tab stays subscribed to the dead
   * instance and never sees the restarted session's reply.
   */
  closeStreams(): void {
    const closers = [...this.streamClosers];
    this.streamClosers.clear();
    for (const close of closers) {
      try {
        close();
      } catch {
        // a stream that's already gone is fine
      }
    }
  }

  /**
   * Observe an SDK message and update `scheduledLoops` if it carries any
   * `CronCreate` / `CronDelete` / `ScheduleWakeup` tool_use blocks (or
   * the matching tool_result).
   *
   * Why duplicate the client-side reducer here:
   *   - The client only sees its own session via SSE; the `/schedule` page
   *     wants a global view across every live session. The server is the
   *     only place that can aggregate.
   *   - We need state that survives a closed browser tab — as long as the
   *     Session object lives (i.e. the agent runtime is still up and the
   *     cron can actually fire), the loop entry has to stay visible.
   *
   * The text-result regex must match `lib/client/use-session.ts`'s reducer
   * so the cron id / humanSchedule resolve to the same values on both
   * sides. Update them together.
   *
   * `at` is the observed-at timestamp for this message — the JSONL
   * `timestamp` field on disk-replay, or `Date.now()` for live SDK
   * events. We use it as `startedAt` so the countdown is anchored to
   * when the loop was *originally* armed, not when the page happened to
   * replay it. Without this, every refresh resets the timer to the
   * original delay (the user-visible "timer goes to 9m every reload"
   * bug). Defaults to `Date.now()` when callers don't pass one — that
   * preserves the original behavior for the live consume() path where
   * "now" is genuinely the arming time.
   */
  private trackScheduledLoops(message: SDKMessage, at?: number): void {
    const observedAt = typeof at === "number" ? at : Date.now();
    type ToolUseBlock = {
      type: "tool_use";
      id: string;
      name: string;
      input: Record<string, unknown>;
    };
    type ToolResultBlock = {
      type: "tool_result";
      tool_use_id: string;
      content: unknown;
      is_error?: boolean;
    };

    const m = message as {
      type?: string;
      message?: { content?: unknown };
    };

    // `result` messages carry no `.message.content` (their fields — usage,
    // duration_ms, etc. — sit directly on the message), so this branch must
    // run before the content-array guard below, which would otherwise
    // early-return before it's ever reached.
    if (m.type === "result") {
      // Attach this turn's main-loop token usage to any loop tick armed
      // during it. `usage` on a `result` message is per-turn (main agent
      // loop only) in streaming-input sessions — see the SDK's own doc
      // comment on `SDKResultSuccess.usage` — which is exactly the "tokens
      // this tick cost" figure the Loops breakdown wants; `modelUsage` is
      // cumulative and would need diffing across ticks instead.
      if (this.pendingLoopTickAttribution.length > 0) {
        const usage = (
          message as {
            usage?: {
              input_tokens?: number;
              output_tokens?: number;
              cache_creation_input_tokens?: number;
              cache_read_input_tokens?: number;
            };
          }
        ).usage;
        const total =
          (usage?.input_tokens ?? 0) +
          (usage?.output_tokens ?? 0) +
          (usage?.cache_creation_input_tokens ?? 0) +
          (usage?.cache_read_input_tokens ?? 0);
        for (const toolUseId of this.pendingLoopTickAttribution) {
          void attachLoopTickTokens(this.cwd, toolUseId, total);
        }
        this.pendingLoopTickAttribution = [];
      }
      return;
    }

    const content = m.message?.content;
    if (!Array.isArray(content)) return;

    if (m.type === "assistant") {
      // CC 2.1.330 — "[VSCode] Fixed a forked conversation running the
      // original conversation's `/loop` schedules a second time". A call
      // copied from a fork's source session armed a loop THERE; track it as
      // inherited (muted, never armed) rather than as this session's own.
      const inherited = isForkedCopy(message);
      for (const raw of content) {
        const b = raw as { type?: string };
        if (b.type !== "tool_use") continue;
        const tu = raw as ToolUseBlock;

        if (tu.name === "CronCreate") {
          const inp = tu.input as {
            cron?: unknown;
            prompt?: unknown;
            recurring?: unknown;
          };
          const cron = typeof inp.cron === "string" ? inp.cron : "";
          const prompt = typeof inp.prompt === "string" ? inp.prompt : "";
          if (!cron) continue;
          // Dedup: if we've already promoted this tool_use into the
          // active map (via its later tool_result), don't re-stamp it as
          // pending — that would orphan the entry. The active-map
          // dedup below handles the unpromoted-pending case the same
          // way (idempotent on replay).
          if (this.pendingScheduledLoops.has(tu.id)) continue;
          this.pendingScheduledLoops.set(tu.id, {
            kind: "cron",
            id: tu.id, // placeholder; re-keyed once tool_result lands
            toolUseId: tu.id,
            cron,
            humanSchedule: null,
            delaySeconds: null,
            prompt,
            // CronCreateInput.recurring: "true (default)" — omitted means recurring.
            recurring: inp.recurring !== false,
            durable: false,
            startedAt: observedAt,
            cancelled: false,
            ...(inherited ? { inherited: true } : {}),
          });
          continue;
        }

        if (tu.name === "CronDelete") {
          const idRaw = (tu.input as { id?: unknown }).id;
          const id = typeof idRaw === "string" ? idRaw : null;
          if (!id) continue;
          const entry = this.scheduledLoops.get(id);
          if (entry) entry.cancelled = true;
          // The id may be the self-paced wake-up (keyed by tool_use id here);
          // the result's `endedLoopWakeup` says so — see the user branch.
          this.pendingCronDeletes.add(tu.id);
          continue;
        }

        if (tu.name === "ScheduleWakeup") {
          // CC 2.1.295 parity — `stop: true` ends the self-paced loop rather
          // than arming another tick. Mark the pending wake-up cancelled
          // (mirrors the client reducer and the CronDelete branch above) and
          // skip the arm path entirely — in particular `recordLoopTick`, or
          // every stop would land as a phantom tick in the loops breakdown.
          // Idempotent on replay: applied once per tool_use id, and only to
          // wake-ups armed at or before the stop, so a re-observed stop
          // (JSONL replay / resync) can't cancel a newer live wake-up.
          if (isScheduleWakeupStop(tu.input)) {
            if (this.appliedWakeupStops.has(tu.id)) continue;
            this.appliedWakeupStops.add(tu.id);
            cancelLiveWakeups(this.scheduledLoops.values(), observedAt);
            continue;
          }
          const inp = tu.input as {
            delaySeconds?: unknown;
            reason?: unknown;
            prompt?: unknown;
            noop?: unknown;
          };
          // Dedup: replaying the same tool_use shouldn't reset its own
          // startedAt. Without this guard, the "delete prior wake-ups"
          // step below would drop the entry and we'd re-insert it with
          // a fresh `observedAt` — fine on the very first replay, but
          // would lose the entry on subsequent re-broadcasts when no
          // new wake-up has actually been armed.
          if (this.scheduledLoops.has(tu.id)) continue;
          const noop = inp.noop === true;
          // One-shot: a fresh wake-up supersedes any prior pending wake-up
          // for this session (matches the client's reducer). Carry the quiet
          // streak across that replacement BEFORE deleting the predecessor —
          // `noop` (SDK 0.3.245) is per-tick, and a dynamic loop chains one
          // wake-up per turn, so the run length only exists if we accumulate
          // it here. A tick that did something resets the count to 0.
          let noopStreak = 0;
          for (const [k, v] of this.scheduledLoops) {
            if (v.kind !== "wakeup" || v.cancelled) continue;
            if (noop) noopStreak = Math.max(noopStreak, (v.noopStreak ?? 0) + 1);
            this.scheduledLoops.delete(k);
          }
          // A first quiet tick with no predecessor to inherit from is still a
          // streak of one.
          if (noop && noopStreak === 0) noopStreak = 1;
          const wakeupPrompt = typeof inp.prompt === "string" ? inp.prompt : "";
          this.scheduledLoops.set(tu.id, {
            kind: "wakeup",
            id: tu.id,
            toolUseId: tu.id,
            cron: null,
            humanSchedule: null,
            delaySeconds: typeof inp.delaySeconds === "number" ? inp.delaySeconds : null,
            prompt: wakeupPrompt,
            reason: typeof inp.reason === "string" ? inp.reason : undefined,
            recurring: false,
            durable: false,
            startedAt: observedAt,
            cancelled: false,
            ...(noop ? { noop: true, noopStreak } : {}),
            ...(inherited ? { inherited: true } : {}),
          });
          // Loops breakdown persistence (CC 2.1.243 parity) — record this
          // tick and remember its tool_use_id so the turn's `result`
          // message (handled below) can attach token usage once it lands.
          void recordLoopTick(this.cwd, {
            sessionId: this.id,
            sessionTitle: this.title ?? null,
            toolUseId: tu.id,
            prompt: wakeupPrompt,
            firedAt: observedAt,
            noop,
          });
          this.pendingLoopTickAttribution.push(tu.id);
          continue;
        }
      }
      return;
    }

    if (m.type === "user") {
      for (const raw of content) {
        const b = raw as { type?: string };
        if (b.type !== "tool_result") continue;
        const tr = raw as ToolResultBlock;
        if (this.pendingCronDeletes.delete(tr.tool_use_id)) {
          // SDK 0.3.321 — `CronDelete` ended the self-paced wake-up. Mirrors
          // the client reducer: only wake-ups armed at or before this
          // message, applied once per tool_use id.
          if (
            !tr.is_error &&
            readEndedLoopWakeup((message as { tool_use_result?: unknown }).tool_use_result) &&
            !this.appliedWakeupStops.has(tr.tool_use_id)
          ) {
            this.appliedWakeupStops.add(tr.tool_use_id);
            cancelLiveWakeups(this.scheduledLoops.values(), observedAt);
          }
          continue;
        }
        const pending = this.pendingScheduledLoops.get(tr.tool_use_id);
        if (!pending) continue;
        this.pendingScheduledLoops.delete(tr.tool_use_id);

        // Extract the text payload — `content` is either a string or an
        // array of `{type:"text", text:string}` blocks per the Anthropic
        // wire format. Mirror what extractToolResult does on the client.
        let text = "";
        if (typeof tr.content === "string") {
          text = tr.content;
        } else if (Array.isArray(tr.content)) {
          for (const c of tr.content as Array<{ type?: string; text?: string }>) {
            if (c?.type === "text" && c.text) text += c.text;
          }
        }

        if (tr.is_error) continue; // drop pending: the tool failed

        // Same regex as the client reducer — keep in sync.
        const idMatch = text.match(/job\s+([a-z0-9]+)\s*\(([^)]+)\)/i);
        const cronId = idMatch?.[1] ?? pending.toolUseId;
        const humanSchedule = idMatch?.[2] ?? null;
        const durable = !/session[- ]only/i.test(text);
        // SDK 0.3.299 — structured CronCreate output carries `nextFireAt`.
        const toolUseResult = (message as { tool_use_result?: unknown }).tool_use_result;
        const nextFireAt = readCronNextFireAt(toolUseResult);
        // CC 2.1.330 / SDK 0.3.332 — the result says whether the job repeats
        // and when a recurring one ends (`maxAgeMs`, else "Auto-expires after
        // N days"). Same reads as the client reducer — keep in sync.
        const recurring = readCronRecurring(toolUseResult, text) ?? pending.recurring;
        const maxAgeMs = recurring ? readCronMaxAgeMs(toolUseResult, text) : undefined;

        this.scheduledLoops.set(cronId, {
          ...pending,
          id: cronId,
          humanSchedule,
          durable,
          recurring,
          ...(nextFireAt !== undefined ? { nextFireAt } : {}),
          ...(maxAgeMs !== undefined ? { maxAgeMs } : {}),
        });
      }
    }
  }

  /**
   * Persist the picked model to `~/.claude/settings.json` so it becomes the
   * default for any new session the user spawns afterwards — matching the
   * Claude Code TUI's `/model` behavior, where the pick sticks across
   * restarts.
   *
   * Precedence at session-create time stays:
   *   request.body.model > workspace.defaults.model > ~/.claude/settings.json
   * so workspace overrides still win. Empty / undefined removes the user
   * override (clicking "Inherit machine default" in the picker → fall back
   * to whatever the SDK CLI picks).
   *
   * Best-effort — never blocks the in-session model change on a settings
   * write failure (broken JSON, EPERM, etc). Matches the advisor write at
   * the end of `setModel` below.
   */
  private async persistModelToUserSettings(model: string | undefined): Promise<void> {
    try {
      // CC 2.1.329 — the Default row keeps the saved model when it showed it,
      // else deletes the key; never writes the literal "default". The catalog
      // is fetched before taking the settings lock (CC 2.1.330) so a slow
      // engine never holds up other saves to settings.json.
      const catalog = model === "default" ? await this.query?.supportedModels().catch(() => undefined) : undefined;
      await withSettingsLock("user", this.cwd, async () => {
        const current = await readSettings("user", this.cwd);
        const after = savedModelAfterPick(model, current.model, catalog);
        // No-op if the file already matches — avoids touching mtime and
        // triggering external watchers (Claude Code TUI, MDM tooling).
        if (!after) return;
        const desired = after.model;
        const next: ClaudeSettings = { ...current };
        if (desired) {
          next.model = desired;
        } else {
          delete next.model;
        }
        await writeSettings("user", this.cwd, next);
      });
    } catch (err) {
      console.error("[session.persistModelToUserSettings] write failed", err);
    }
  }

  async setModel(
    model?: string,
    source: "picker" | "chat_command" = "picker",
  ): Promise<
    | { ok: true; model?: string; unrecognizedModelWarning?: string; unrecognizedModelWarningId?: string }
    | { ok: false; error: string; model?: string }
  > {
    // Forward the pick to the active SDK query and surface its rejection
    // instead of swallowing. Previously a `.catch(() => {})` discarded
    // failures, so the picker would close and the optimistic UI would claim
    // the new model while the SDK kept running the old one. We now short-
    // circuit on rejection so the in-memory `this.model`, the persisted DB
    // row, and the `model_changed` broadcast all stay consistent — and the
    // route returns the failure so the client can revert and toast.
    //
    // No remote/teleport concept exists in Claudius; this is the local
    // analogue of the TUI's host-rejected model switch.
    const previousModel = this.model;
    let transportGone = false;
    if (this.query) {
      try {
        await this.query.setModel(model);
      } catch (err) {
        const error = err instanceof Error ? err.message : String(err);
        // CC 2.1.331 — "Fixed a model pick being ignored for the next message
        // when Claude's process had ended". A dead or closing process can't
        // answer, which isn't a refusal: keep the pick (as `setPermissionMode`
        // does) so the restart the next send triggers (`getRebuildOpts`)
        // starts on it, and skip the catalog fetch below that it can't answer.
        if (!this.isDead() && !this.done && !isTransportClosedError(error)) {
          return { ok: false, error, model: this.model };
        }
        transportGone = true;
      }
    }
    this.model = model;
    // Persist so the pick survives reap → resume. Without this the in-memory
    // mutation is lost when the SessionManager evicts the Session object, and
    // the next `start()` pulls the (stale) original model from the constructor
    // path. The `sessions.model` column already exists (migration 002) and
    // `upsertSession` upserts on conflict — no schema change needed.
    try {
      await upsertSession({
        id: this.id,
        cwd: this.cwd,
        model: this.model,
        title: this.title,
      });
    } catch {
      // Non-fatal: SSE listeners still get the change, and the SDK side
      // still applied it. DB write failure just means the next resume
      // falls back to the prior default.
    }
    // Sticky model — write to ~/.claude/settings.json so the next NEW
    // session in any workspace inherits this pick. Mirrors Claude Code's
    // `/model` persistence (see `persistModelToUserSettings` doc).
    await this.persistModelToUserSettings(model);

    // CC 2.1.218 parity: "Added an announcement when fast mode changes as a
    // result of switching models". The SDK has no field correlating a
    // `fast_mode_state` change back to a model switch (it's just a bare
    // 'off'|'cooldown'|'on' on result messages — see FastModeNoticePanel's
    // scope note), so watching for a state edge right after this switch
    // could just as easily be a coincidental cooldown/recovery. Instead we
    // derive the signal ourselves from the same `supportsFastMode` capability
    // catalog the picker already reads (`ModelPicker.tsx`'s `ModelInfo`):
    // if the old and new model disagree on fast-mode support, that's a real,
    // attributable capability change. Best-effort — a catalog-fetch failure
    // or an unresolvable model id just means no notice, not a broken switch.
    //
    // One catalog fetch serves both this diff and the auto-mode check below,
    // which (unlike the diff) runs on any switch — the session may have
    // entered auto after an earlier switch to this model, and a reset to the
    // default (`model` undefined) is checked against the SDK-resolved model.
    let models: ModelInfo[] | undefined;
    if (this.query && !transportGone) {
      try {
        models = await this.query.supportedModels();
      } catch {
        // Non-fatal — the model switch itself already succeeded above.
      }
    }
    let fastModeNowSupported: boolean | undefined;
    if (models && model && previousModel && model !== previousModel) {
      const prevInfo = findModelInfo(models, previousModel);
      const nextInfo = findModelInfo(models, model);
      if (prevInfo && nextInfo && Boolean(prevInfo.supportsFastMode) !== Boolean(nextInfo.supportsFastMode)) {
        fastModeNowSupported = Boolean(nextInfo.supportsFastMode);
      }
    }
    // CC 2.1.299 parity — "Fixed SDK and headless sessions staying in auto
    // mode after the host switched to a model that doesn't support auto
    // mode". Leave auto BEFORE the `model_changed` broadcast so the mode pill
    // already reads "default" when the notice lands. Needs the catalog, so a
    // failed fetch (no `models`) leaves the mode as is.
    const autoModeOffFor = models
      ? await this.leaveAutoIfModelUnsupported(model ?? this.sdkModel, models)
      : undefined;
    // CC 2.1.316 parity — "Fixed /model <id> not warning when the model isn't
    // recognized by this version and auto-compact will assume a 200K context
    // window". The engine only warns from its own terminal `/model`; Claudius
    // runs `/model <id>` itself, so it warns here (same catalog fetch as
    // above) for a chat-command switch to an id it can't recognize.
    const unrecognizedModelWarning =
      source === "chat_command" ? await this.unrecognizedModelWarningFor(model, models) : null;
    // One id per warning, on both the broadcast and the POST result, so the
    // client shows each warning at most once — an SSE blip replaying this
    // event, or the response landing after it, can't resurrect a dismissed
    // one.
    const warning = unrecognizedModelWarning
      ? { unrecognizedModelWarning, unrecognizedModelWarningId: randomUUID() }
      : {};
    this.broadcast({
      type: "model_changed",
      model,
      source,
      ...(fastModeNowSupported !== undefined ? { fastModeNowSupported } : {}),
      ...(autoModeOffFor ? { autoModeOffFor } : {}),
      ...warning,
    });

    // Auto-disable the advisor when the model changes. The advisor tool
    // carries a `model` field in the API request; not all model combinations
    // are compatible (e.g. claude-fable-* rejects Opus as an advisor and
    // returns a 400). Rather than letting the next turn fail with an opaque
    // API error, we proactively clear the advisor here — both the flag-settings
    // layer (so the current request is clean) and settings.json (because
    // `applyFlagSettings({ advisorModel: null })` falls back to the file when
    // null, so the file must also be cleared for the disable to be effective).
    //
    // We broadcast `advisor_disabled_on_model_change` with the previous value
    // so the client can show a dismissible toast with a one-click "Re-enable"
    // button — the user can restore it immediately if the new model is
    // actually compatible.
    if (this.advisorModel) {
      const previousAdvisor = this.advisorModel;
      try {
        // CC 2.1.330 — under the file's lock, like every settings writer.
        await withSettingsLock("user", this.cwd, async () => {
          const current = await readSettings("user", this.cwd);
          if (current.advisorModel) {
            const next: ClaudeSettings = { ...current };
            delete next.advisorModel;
            await writeSettings("user", this.cwd, next);
          }
        });
      } catch (err) {
        // Non-fatal: the flag-settings clear below still applies for this
        // session's remaining turns. The file write is best-effort.
        console.error("[session.setModel] advisor settings write failed", err);
      }
      await this.setAdvisorModel(null);
      this.broadcast({
        type: "advisor_disabled_on_model_change",
        previousAdvisor,
        newModel: model,
      });
    }

    return { ok: true, model, ...warning };
  }

  /**
   * CC 2.1.316 — the engine's unknown-model warning for a `/model <id>`
   * switch, or `null`. Gates read the env the engine sees (`process.env`
   * under the settings files' `env` blocks) and the layered settings
   * (user < project < local) for `autoCompactEnabled` / `autoCompactWindow` /
   * `modelSettings`, and `modelOverrides` (whose keys / values count as
   * recognized ids; shallow merge — the highest layer's whole map wins, as
   * in the engine). Best-effort: a settings read failure just means fewer
   * gates, never a failed switch.
   */
  private async unrecognizedModelWarningFor(
    model: string | undefined,
    models: ModelInfo[] | undefined,
  ): Promise<string | null> {
    if (!model) return null;
    const layers = await Promise.all(
      (["user", "project", "local"] as const).map((scope) =>
        readSettings(scope, this.cwd).catch(() => ({}) as ClaudeSettings),
      ),
    );
    const merged: Record<string, unknown> = {};
    const env: Record<string, string | undefined> = { ...process.env };
    for (const layer of layers) {
      const { env: layerEnv, ...rest } = layer as Record<string, unknown>;
      Object.assign(merged, rest);
      if (layerEnv && typeof layerEnv === "object") Object.assign(env, layerEnv);
    }
    return unknownModelWarning({ model, models, env, settings: merged });
  }

  /**
   * Set the response output style (`default` / `explanatory` / `concise` /
   * `developer`, or a custom plugin-provided name) for subsequent turns.
   *
   * Claude Code 2.1.269 parity: "Added `/output-style [name]` to list and
   * switch output styles, including over Remote Control and in cloud and
   * other headless sessions." Claudius already modeled `outputStyle` as a
   * `ClaudeSettings` field (the Settings page's dropdown, `readSettings`/
   * `writeSettings`) — but a change there only took effect on the *next*
   * session start, because nothing forwarded it to the already-running SDK
   * subprocess. This adds the missing live-apply half via the SDK's
   * `updateSettings('localSettings', …)` control request — "the same path
   * /config uses" per its doc comment in `sdk.d.ts` — alongside the
   * `/output-style` slash command that discovers this method.
   *
   * Persists to the `local` settings scope (`.claude/settings.local.json`),
   * NOT `user` — `sdk.d.ts`'s `SettingSource` doc comment confirms
   * `'local'` *is* `.claude/settings.local.json`, the exact file
   * `updateSettings('localSettings', …)` writes through. Persisting to a
   * different scope (e.g. `user`) would leave two settings files
   * disagreeing: the live-applied `local` value would silently outrank a
   * later change made through the Settings page's `user`-scope dropdown on
   * the next session start.
   *
   * Best-effort on the live-apply call: no active query (session not
   * started, remote transport, `--setting-sources` excludes the target)
   * doesn't block the settings-file write below — the pick still survives
   * to the next session, same as the pre-existing Settings-page-only path.
   */
  async setOutputStyle(
    name: string,
  ): Promise<{ ok: true; outputStyle: string } | { ok: false; error: string }> {
    if (this.query) {
      try {
        await this.query.updateSettings("localSettings", { outputStyle: name });
      } catch {
        // Non-fatal — see doc comment above.
      }
    }
    try {
      // CC 2.1.330 — under the file's lock, like every settings writer.
      await withSettingsLock("local", this.cwd, async () => {
        const current = await readSettings("local", this.cwd);
        await writeSettings("local", this.cwd, { ...current, outputStyle: name });
      });
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
    return { ok: true, outputStyle: name };
  }

  /**
   * Set the reasoning-effort level for subsequent turns.
   *
   * The SDK exposes effort via `applyFlagSettings({ effortLevel })`, not as
   * a slash command — an earlier cut of the client routed `/effort <level>`
   * through the input pipeline, but the SDK answers that with
   * `/effort isn't available in this environment.` because no such command
   * is registered. The flag-settings layer sits above project/user settings
   * and below managed-policy settings, so the override survives until we
   * clear it (or the SDK session ends).
   *
   * `null` / `"auto"` clears the override and returns the model to its
   * default adaptive behavior. Other values pass through verbatim — we let
   * the SDK validate against the active model's `supportedEffortLevels`
   * rather than re-implementing that check here. The `Settings.effortLevel`
   * type currently excludes `"max"` but the SDK's `EffortLevel` includes
   * it; we cast and forward so the picker's max chip works on models that
   * support it.
   *
   * SDK 0.3.277 partially closes the "falls back to default" gap above:
   * `updateSettings('userSettings', { effortLevel })` persists the pick to
   * the user's `settings.json` "the same way /effort saves it" — but per
   * its own doc comment it does NOT itself live-apply to the running
   * session, so the `applyFlagSettings` call below still owns the live
   * half. We call both, mirroring what `/effort` does in the CLI: a
   * reap → resume now picks up the persisted level instead of whatever
   * Settings → Thinking & effort last saved (assuming that page hasn't
   * separately pinned `effortLevel` at project/local scope, which takes
   * precedence over the user-scope write here — an accepted edge case,
   * not a Claudius-specific quirk). The writer doesn't support deletion,
   * so `"auto"`/clear skips the persist call entirely; the live clear via
   * `applyFlagSettings` below still takes effect for this session.
   */
  async setEffort(level: EffortLevel | "auto", keepUltracode = false, sessionOnly = false): Promise<void> {
    if (!this.query) return;
    // SDK 0.3.214: `applyFlagSettings`'s `effortLevel` param is typed as
    // `EffortLevel | null` (which includes `'max'`) independent of the
    // narrower `Settings['effortLevel']` shape, so `level` — already an
    // `EffortLevel` — passes straight through without a cast. Trust the SDK
    // to reject unsupported levels rather than narrowing here.
    //
    // CC 2.1.284: an `effortLevel` sent alone turns ultracode off; send both
    // keys when it's on so a level change keeps ultracode on (buildEffort-
    // FlagSettings).
    const settings = buildEffortFlagSettings(level, keepUltracode);
    await this.query.applyFlagSettings(settings).catch(() => {});
    // CC 2.1.257 — `/effort <level> s` applies to this session only: the live
    // applyFlagSettings above takes effect, but we skip persisting it to
    // userSettings (which would make it the saved default for the model).
    if (settings.effortLevel !== null && !sessionOnly) {
      await this.query
        .updateSettings("userSettings", { effortLevel: settings.effortLevel })
        .catch(() => {});
    }
    // Report what the SDK actually settled on: "auto" resolves to the model
    // default or the saved level, and an explicit pick can be capped.
    void this.refreshAppliedEffort();
  }

  /**
   * Read the session's applied effort from the SDK (`get_settings` →
   * `applied.effort`) and broadcast it as `effort_applied`.
   *
   * `getSettings()` is implemented on the runtime Query but missing from the
   * SDK's typed `Query` interface (SDK 0.3.293), so it's feature-detected:
   * an older CLI, or a Query without it, leaves `appliedEffort` undefined and
   * the client keeps showing its own mirror. Best-effort and non-blocking:
   * callers `void` it, and a rejection is swallowed.
   */
  private async refreshAppliedEffort(): Promise<void> {
    const q = this.query as unknown as { getSettings?: () => Promise<unknown> } | null;
    if (!q || typeof q.getSettings !== "function") return;
    const seq = ++this.appliedEffortSeq;
    let response: unknown;
    try {
      response = await q.getSettings();
    } catch {
      return;
    }
    // A newer refresh was started while this one was in flight. Drop this
    // result so it can't overwrite the newer value.
    if (seq !== this.appliedEffortSeq) return;
    const effort = parseAppliedEffort(response);
    if (effort === undefined) return;
    this.appliedEffort = effort;
    // Broadcast even when the value didn't change: the client's `setEffort`
    // clears its applied mirror optimistically and waits for this event to
    // fill it back in (re-picking "auto" while "high" is already applied must
    // still land on "high"). The event is unbuffered, so repeats cost nothing.
    this.broadcast({ type: "effort_applied", effort });
  }

  /**
   * Toggle "ultracode" (Dynamic Workflows) for subsequent turns.
   *
   * Ultracode is the SDK flag behind Opus 4.8's Dynamic Workflows: it runs
   * the session at `xhigh` effort plus standing dynamic-workflow
   * orchestration (the model plans, then fans out parallel subagents). Set
   * through the same `applyFlagSettings` control channel as `setEffort` —
   * there's no slash command for it.
   *
   * The SDK requires the Workflows feature to be enabled (plan-gated) and
   * an `xhigh`-capable model. We don't re-implement those checks: the
   * picker only offers the toggle on `xhigh`-capable models, and we trust
   * the SDK to no-op if Workflows aren't enabled for the user. Session-
   * scoped with no DB persistence (same as effort) — resets to off after a
   * reap → resume.
   */
  async setUltracode(enabled: boolean): Promise<void> {
    if (!this.query) return;
    await this.query.applyFlagSettings({ ultracode: enabled }).catch(() => {});
    void this.refreshAppliedEffort();
  }

  /**
   * Set the advisor model for subsequent turns.
   *
   * The "advisor" is the SDK's server-side escalation model: when the main
   * model needs stronger judgment (a complex decision, an ambiguous failure,
   * a problem it's circling without progress) it pings the advisor for a
   * second opinion and resumes. The SDK persists the choice as
   * `Settings.advisorModel` (a free-form model id string); we set it via
   * `applyFlagSettings`, matching `setEffort` / `setUltracode` / `setFast`.
   *
   * Passing `null` clears the override at the flag-settings layer (the SDK
   * documents `null` as "clear" for `applyFlagSettings` keys; `undefined`
   * would be dropped by JSON serialization and have no effect). When
   * cleared, the SDK falls back to any persisted `advisorModel` in the
   * user's settings.json (the same value forwarded once at session start
   * via the inline `settings` option above).
   *
   * Session-scoped with no DB persistence (same as effort/ultracode/fast).
   * After a reap → resume, the advisor falls back to whatever
   * settings.json says — that's the desired behavior: the
   * SessionCard picker is the "just for this conversation" override, and
   * the global Settings page is the durable default.
   */
  async setAdvisorModel(model: string | null): Promise<void> {
    if (!this.query) return;
    await this.query.applyFlagSettings({ advisorModel: model }).catch(() => {});
    // Mirror the new value so the GET endpoint and any future broadcast
    // reflect it. `null` clears the flag-layer override — the effective
    // advisor then falls back to whatever's in settings.json. We DON'T
    // re-read settings.json here, so `undefined` is honest for "no
    // per-session override" rather than implying we know the fallback.
    this.advisorModel = model ?? undefined;
  }

  /**
   * Toggle "fast mode" for subsequent turns.
   *
   * Fast mode is the SDK's accelerated-decoding flag (Opus 4.8 — cheat-sheet
   * binding `Option+O` / `/fast`). Set through the same `applyFlagSettings`
   * control channel as `setEffort`/`setUltracode`. Unlike ultracode it is
   * *orthogonal to effort*: it does NOT force `xhigh` — it just runs the model
   * at accelerated rates, so the effort mirror is left untouched.
   *
   * The SDK requires a fast-capable model; we don't re-implement that check —
   * the picker only offers the toggle on `supportsFastMode` models, and we
   * trust the SDK to no-op otherwise. Session-scoped with no DB persistence
   * (same as effort/ultracode): resets to off after a reap → resume. Gated
   * client-side on `supportsFastMode`.
   */
  async setFast(enabled: boolean): Promise<void> {
    if (!this.query) return;
    await this.query.applyFlagSettings({ fastMode: enabled }).catch(() => {});
  }

  /**
   * Switch the main-thread agent for subsequent turns (SDK 0.3.161+).
   *
   * `applyFlagSettings({ agent })` now live-applies agent changes: the new
   * agent's system prompt, tool restrictions, and model take effect on the
   * next turn without restarting the session. Passing `null` resets to the
   * default general-purpose agent.
   *
   * Unlike `effort`/`ultracode`/`fastMode`, the agent name IS persisted
   * to `this.agent` so the recovery snapshot carries the switch forward on
   * reap → resume — matching the behaviour of `model`. The change is
   * broadcast as an `agent_changed` event so all connected tabs update the
   * StatusLine badge optimistically (no dedicated SDK change event exists).
   *
   * The named agent must be available in the session (a `.claude/agents`
   * file or plugin-injected agent); the SDK silently no-ops on unknown
   * names, so we trust it to validate rather than re-implementing that check.
   */
  async setAgent(name: string | null): Promise<void> {
    if (!this.query) return;
    // The Settings type accepts `null` to clear a field at the flag layer.
    await this.query.applyFlagSettings({ agent: name as string | null }).catch(() => {});
    this.agent = name ?? undefined;
    this.broadcast({ type: "agent_changed", agent: name });
    // CC 2.1.334 parity — keep the agent record current so a resume (or a
    // `/fork` of this session) gets the agent the user switched to or
    // cleared, not the one it started with. Dynamic import: session-resume
    // depends on the session manager, which depends on this module.
    void import("./session-resume")
      .then((m) => m.recordSessionAgent(this.id, name))
      .catch(() => {});
  }

  /**
   * Forward user feedback to Anthropic via the SDK's *undocumented* control
   * method `query.submitFeedback`. It isn't in the SDK's public typings (no
   * `.d.ts` entry), but it lives on the same control-protocol object that
   * backs the typed methods like `setEffort`/`seedReadState` and routes
   * through the same channel the CLI's session-quality survey uses to reach
   * Anthropic. We feature-detect and swallow failures: if a future SDK drops
   * the method, forwarding degrades to a no-op and the caller still persists
   * the feedback locally. Returns whether the SDK accepted the forward and,
   * when it refused, the server's reason (CC 2.1.309 — e.g. an organization
   * that doesn't accept feedback), so the banner can say why instead of
   * blaming connectivity.
   *
   * When `attachTranscript` is set the SDK's `attach_transcript` option is
   * passed through, so the bundled `claude` binary packages the session
   * transcript — which now carries the model settings that were in effect
   * (Claude Code 2.1.224: "feedback survey can share transcript model
   * settings") — and forwards it alongside the free-text description.
   */
  async submitFeedback(
    description: string,
    surface = "claudius",
    attachTranscript = false,
  ): Promise<{ forwarded: boolean; reason?: string }> {
    const q = this.query as
      | (Query & {
          submitFeedback?: (
            description: string,
            opts?: { surface?: string; attach_transcript?: boolean },
          ) => Promise<unknown>;
        })
      | null;
    if (!q || typeof q.submitFeedback !== "function") return { forwarded: false };
    try {
      // CC 2.1.309 — a refusal comes back as a resolved `{ feedback_id: null,
      // unavailable_reason }`, not a rejection; read it.
      const res = await q.submitFeedback(description, { surface, attach_transcript: attachTranscript });
      const out = interpretFeedbackResponse(res);
      // CC 2.1.319 — a refusal (with the server's reason) stops the nudge for
      // the rest of the process; a reasonless failure is connectivity, not
      // a refusal, and leaves it alone.
      if (!out.forwarded && out.reason) noteFeedbackRefused();
      return out;
    } catch {
      // Transport / handler failure (e.g. the query closed): not a refusal,
      // so no reason — the banner keeps its "couldn't reach Anthropic" copy.
      return { forwarded: false };
    }
  }

  /**
   * Generate and broadcast a session recap — the one-line "where were we?"
   * summary triggered when the user returns to a tab after stepping away (or
   * clicks a manual recap action). Mirrors the Claude Code TUI's
   * away-summary feature.
   *
   * Always resolves; failures broadcast a `session_recap_error` with a reason
   * rather than throwing, so the API route is fire-and-forget. The recap
   * lands as a `session_recap` event for every SSE subscriber.
   *
   * Skip paths mirror the TUI's `[awaySummary] skipped: …` debug log:
   *   - `disabled`     — settings.json's `sessionRecapEnabled === false`
   *   - `running`      — a turn / permission / subagent is in flight
   *   - `no_history`   — buffer has no text turns yet (fresh session)
   *   - `rate_limited` — another tab fired within `RECAP_DEDUPE_WINDOW_MS`
   *   - `failed`       — the off-band query errored or returned empty text
   *
   * The `draft` skip (composer has unsent text) is handled CLIENT-side: the
   * server has no good way to know which tab is the "active" composer and we
   * don't want to gate manual `/recap` invocations on draft state.
   */
  async requestRecap(origin: "away" | "manual" = "away"): Promise<void> {
    // Cheap gates first — avoid a settings read on a no-op.
    if (this.getStatus() === "running") {
      this.broadcast({ type: "session_recap_error", reason: "running" });
      return;
    }
    const now = Date.now();
    if (
      this.lastRecapAt !== null &&
      now - this.lastRecapAt < RECAP_DEDUPE_WINDOW_MS
    ) {
      this.broadcast({ type: "session_recap_error", reason: "rate_limited" });
      return;
    }
    // Settings gate. `sessionRecapEnabled === false` disables; absent/true
    // keeps it on. Best-effort: a missing/corrupt file falls through to
    // "enabled" rather than blocking a manual user request.
    const settings = await readSettings("user", this.cwd).catch(
      () => ({}) as ClaudeSettings,
    );
    if (settings.sessionRecapEnabled === false) {
      this.broadcast({ type: "session_recap_error", reason: "disabled" });
      return;
    }
    // Build the transcript tail from our in-memory buffer rather than
    // resuming the SDK session (which would re-feed the full conversation as
    // input and cost real tokens). See `session-recap.ts` for the rationale.
    const { text: tail, turnCount } = extractTranscriptTail(this.buffer);
    if (turnCount === 0 || !tail.trim()) {
      this.broadcast({ type: "session_recap_error", reason: "no_history" });
      return;
    }
    // Claim the dedupe slot BEFORE awaiting — so concurrent POSTs from other
    // tabs that race past the early gate see a populated `lastRecapAt` and
    // bail out with `rate_limited` rather than each spawning their own
    // query. The dedupe is a START-time guard, not an END-time guard.
    this.lastRecapAt = now;
    // New AbortController per request. A subsequent sendInput cancels this
    // one — a recap against a moving conversation would lie.
    if (this.recapAbort) this.recapAbort.abort();
    this.recapAbort = new AbortController();
    const signal = this.recapAbort.signal;
    const result = await generateRecap({
      cwd: this.cwd,
      transcriptTail: tail,
      // Inherit the session's model so the recap voice matches the
      // surrounding chat. If the session has no explicit model, omit it and
      // let the SDK pick the default — cheaper than hardcoding a fallback id
      // here that could drift out of sync with the SDK's model catalog.
      ...(this.model ? { model: this.model } : {}),
      // Forward the frozen account-switcher env so the recap runs under the
      // same credential as the parent session — never the global ambient
      // pointer (which may have rotated mid-conversation).
      ...(this.envOverride ? { env: this.envOverride } : {}),
      signal,
    });
    // If the abort fired between the await and the dispatch, swallow — a
    // newer turn or recap is already in flight and broadcasting now would
    // race the new state.
    if (signal.aborted) return;
    if (result.ok) {
      this.broadcast({
        type: "session_recap",
        text: result.text,
        at: Date.now(),
        origin,
      });
    } else if (result.reason === "aborted") {
      // Cancelled by a newer turn — silent (no event). The next user-visible
      // moment is the assistant turn itself.
    } else {
      this.broadcast({
        type: "session_recap_error",
        reason: "failed",
        ...(result.reason === "empty_response"
          ? { message: "empty response" }
          : { message: result.message }),
      });
    }
  }

  /**
   * After a successful turn, occasionally nudge the user for feedback —
   * Claudius's replica of the CLI's session-quality survey. Eligibility +
   * probability live in `feedback-survey.ts` (pure, tested); the rate comes
   * from the user-scope `feedbackSurveyRate` setting. Best-effort: any error
   * is swallowed so the consume() loop is never disrupted by a nudge.
   */
  private async maybeOfferFeedbackSurvey(message: SDKMessage): Promise<void> {
    try {
      const isError = (message as { is_error?: boolean }).is_error === true;
      // Cheap synchronous gates first — avoid a settings file read on every
      // turn while throttled or ineligible.
      // CC 2.1.319 — not after the org refused feedback.
      if (isError || !this.sawUserInput || isFeedbackRefused()) return;
      const now = Date.now();
      if (now - getLastSurveyShownAt() < SURVEY_MIN_INTERVAL_MS) return;
      const settings = await readSettings("user", this.cwd).catch(
        () => ({}) as ClaudeSettings,
      );
      const rate = coerceSurveyRate(settings.feedbackSurveyRate);
      if (rate <= 0) return;
      // CC 2.1.319 — not on a provider the survey can't be sent from
      // (Bedrock, Vertex, Foundry, gateways). Asked once per session.
      if (this.surveyApiProvider === undefined) {
        const info = await this.accountInfo();
        const provider = info.ok ? (info.data as { apiProvider?: unknown } | null)?.apiProvider : undefined;
        this.surveyApiProvider = typeof provider === "string" ? provider : null;
      }
      if (!surveyAllowedForProvider(this.surveyApiProvider)) return;
      if (
        !shouldOfferSurvey({
          rate,
          isError,
          sawUserInput: this.sawUserInput,
          now,
          lastShownAt: getLastSurveyShownAt(),
          refused: isFeedbackRefused(),
          apiProvider: this.surveyApiProvider ?? undefined,
        })
      ) {
        return;
      }
      noteSurveyShown(now);
      this.broadcast({ type: "feedback_survey", sessionId: this.id, surface: "claudius" });
    } catch {
      // A feedback nudge is never worth disrupting the turn loop.
    }
  }

  /**
   * Forward the model list the SDK advertises for this session. The SDK
   * returns per-model metadata (display name, description, supported effort
   * levels) so the picker can render the same options the CLI's `/model`
   * surface offers.
   *
   * Throws when there's no active query (session not started yet, or
   * reaped); the API route maps that to a 503 so the client can retry.
   */
  async supportedModels(): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "session not active" };
    try {
      const data = await this.query.supportedModels();
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Forward the subagent list the SDK has loaded for this session — the same
   * `AgentInfo[]` the CLI's `claude agents` surface and the `--agent` picker
   * read. This is the source of truth for "which agents are actually live"
   * (file-based `.claude/agents/*.md`, plugin-injected, and the built-in
   * general-purpose / Explore agents), as opposed to the filesystem listing
   * in `lib/server/agents.ts` which only sees the markdown files on disk.
   *
   * Same `{ ok, data | error }` envelope as `supportedModels`; the API route
   * maps `ok: false` to a 503 so a not-yet-started session can be retried.
   */
  async supportedAgents(): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "session not active" };
    try {
      const data = await this.query.supportedAgents();
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Forward the slash-command list the SDK advertises for this session as
   * rich `SlashCommand` objects (name + description + argumentHint + aliases)
   * — richer than the bare name list in the system:init message. Used to
   * enrich the slash-command picker's descriptions for SDK/plugin-provided
   * commands and to refresh after a plugin reload. Same `{ ok, data | error }`
   * envelope as `supportedAgents` / `supportedModels`.
   */
  async supportedCommands(): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "session not active" };
    try {
      const data = await this.query.supportedCommands();
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * `detail` (SDK 0.3.257): 'full' (default) counts each category with the
   * token-count API; 'summary' answers from the last response's usage and
   * local estimates, skipping those per-category calls. Same response shape
   * either way (`totalTokens`/`maxTokens`/`percentage` plus `categories` /
   * `gridRows` / `memoryFiles`) — callers that only need the headline numbers
   * (e.g. the idle-polling context watcher) should pass 'summary'; the
   * `/context` overlay's full breakdown still needs 'full'.
   */
  async getContextUsage(
    opts?: { detail?: "summary" | "full" },
  ): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const data = await this.query.getContextUsage(opts);
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * CC 2.1.261 (H4) — the names of skills invoked in the last 7 days, from the
   * experimental usage API's `behaviors.week.skills`. Used by the `/context`
   * overlay's skill-doctor section to flag "unused (7d)" skills. Fetched WITHOUT
   * `skipBehaviors` (that scan reads a week of local transcripts, so it's run
   * only on the user-initiated `/context` fetch, never the idle poll). Returns
   * `null` when the signal is unavailable (experimental API absent/failed) so
   * the UI can distinguish "unknown" from "unused" and show no badge.
   */
  async getWeeklyUsedSkills(): Promise<string[] | null> {
    if (!this.query) return null;
    try {
      const data = await this.fetchFullUsage();
      return extractWeeklyUsedSkills(data);
    } catch {
      return null;
    }
  }

  /**
   * CC 2.1.299 parity — "Added /usage warnings for max effort, workflows,
   * always-on context and large tool results". The day/week behavioural
   * characteristics behind the CLI's `/usage` "What's contributing to your
   * limits usage?" section (`behaviors.{day,week}.behaviors`). `null` when
   * the SDK has none — non-claude.ai-subscriber sessions, a failed scan, or
   * the experimental API being absent — so the Cost overlay hides the section.
   * Like `getWeeklyUsedSkills`, only ever called on a user-initiated fetch.
   */
  async getUsageBehaviors(): Promise<UsageBehaviors | null> {
    if (!this.query) return null;
    try {
      return extractUsageBehaviors(await this.fetchFullUsage());
    } catch {
      return null;
    }
  }

  /** Memo window for {@link fetchFullUsage} — long enough to share one scan across overlays. */
  private static readonly FULL_USAGE_TTL_MS = 30_000;

  /**
   * The experimental usage call WITH the local-transcript behaviours scan,
   * memoized for {@link FULL_USAGE_TTL_MS} per query (concurrent callers share
   * the in-flight promise). The idle plan-usage poll deliberately bypasses
   * this and keeps `skipBehaviors: true`.
   */
  private fetchFullUsage(): Promise<unknown> {
    const query = this.query;
    if (!query) return Promise.reject(new Error("no active query"));
    const memo = this.fullUsageMemo;
    // The TTL runs from when the scan SETTLED (`at` stays null until then):
    // a scan slower than the window is still the one to share, not a reason
    // to start a duplicate concurrent one.
    if (
      memo &&
      memo.query === query &&
      (memo.at === null || Date.now() - memo.at < Session.FULL_USAGE_TTL_MS)
    ) {
      return memo.promise;
    }
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const promise: Promise<unknown> = (query as any).usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({
      skipBehaviors: false,
    });
    const entry: { query: object; at: number | null; promise: Promise<unknown> } = { query, at: null, promise };
    this.fullUsageMemo = entry;
    promise.then(
      () => {
        entry.at = Date.now();
      },
      () => {
        if (this.fullUsageMemo === entry) this.fullUsageMemo = null;
      },
    );
    return promise;
  }

  async mcpServerStatus(): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const data = await this.query.mcpServerStatus();
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  async reconnectMcp(name: string): Promise<{ ok: true } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      await this.query.reconnectMcpServer(name);
      // MCP delta reminder (Claude Code TUI parity, feature 35). A reconnect
      // request is a "tools may be coming back" transition — but the SDK's
      // status may still report `pending` immediately after this await, so
      // we don't re-query and assert "connected"; we surface the reconnect
      // intent and lean on the CLI's wait-and-search guidance baked into
      // `mcpDeltaReminderBody`. Next user turn drains it.
      const body = mcpDeltaReminderBody({ reconnecting: [name] });
      if (body) queueReminder(this, "mcp-delta", body);
      return { ok: true };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  async toggleMcp(name: string, enabled: boolean): Promise<{ ok: true } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      await this.query.toggleMcpServer(name, enabled);
      // MCP delta reminder (Claude Code TUI parity, feature 35). Intent is
      // deterministic from `enabled` — disabled removes tools, enabled brings
      // them back (subject to a reconnect race we cover via the "wait and
      // search" clause in `mcpDeltaReminderBody`). No re-query needed.
      const body = mcpDeltaReminderBody(
        enabled ? { added: [name] } : { disabled: [name] },
      );
      if (body) queueReminder(this, "mcp-delta", body);
      return { ok: true };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Dynamically replace this session's set of SDK-added MCP servers (B4.8).
   * Wraps Query.setMcpServers — connects new servers, disconnects removed
   * ones, and returns which were added/removed plus any connection errors.
   * Only affects servers added via this method; file-configured servers are
   * untouched. Pass an empty object to remove all dynamic servers. Lets a user
   * try a server config in one session without writing it to settings.
   */
  async setMcpServers(
    servers: Record<string, McpServerConfig>,
  ): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      // SDK 0.3.323: setMcpServers replaces every in-process SDK server,
      // including `claudius_goal` from the spawn-time `mcpServers` option —
      // re-send it so a dynamic-servers edit doesn't drop the goal tool.
      const data = await this.query.setMcpServers(
        withGoalMcpServer<McpServerConfig>(servers, this.buildGoalMcpServer()),
      );
      // MCP delta reminder (Claude Code TUI parity, feature 35). The SDK
      // hands back the canonical add/remove lists in McpSetServersResult,
      // so we use those directly rather than re-querying status (which
      // would race the same way reconnect does). Empty add+remove (a no-op
      // call) returns null from `mcpDeltaReminderBody` and we skip queueing.
      const result = data as
        | { added?: unknown; removed?: unknown; errors?: unknown }
        | null
        | undefined;
      // McpSetServersResult.errors lists servers that failed to connect; the
      // SDK still surfaces those in `added` (the server was added to the
      // dynamic set even though the handshake failed). Filter them out so
      // we don't tell the model "now available" for a server that never
      // connected — the wait-and-search clause would self-correct, but
      // claiming availability up front is misleading.
      const errored =
        result?.errors && typeof result.errors === "object"
          ? new Set(Object.keys(result.errors as Record<string, unknown>))
          : new Set<string>();
      const added = Array.isArray(result?.added)
        ? withoutGoalMcpServer(
            (result?.added as unknown[]).filter(
              (s): s is string => typeof s === "string" && !errored.has(s),
            ),
          )
        : [];
      const removed = Array.isArray(result?.removed)
        ? withoutGoalMcpServer(
            (result?.removed as unknown[]).filter((s): s is string => typeof s === "string"),
          )
        : [];
      const body = mcpDeltaReminderBody({ added, removed });
      if (body) queueReminder(this, "mcp-delta", body);
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * `holdOnCacheImpact` (SDK 0.3.268, default true here): the same check the
   * interactive CLI's `/reload-plugins` makes before it asks for `--force`.
   * When applying would change the session's tool list while the
   * conversation's prompt cache depends on it, the reload is NOT applied —
   * the response carries `held: true` plus a `cache_impact` summary instead.
   * Defaulting to held protects the plugins-list GET (`app/api/plugins`,
   * which calls this just to read `installed`) from silently invalidating
   * the cache as a side effect of a page load; the explicit reload route
   * (`app/api/plugins/reload`) passes `holdOnCacheImpact: false` when the
   * user re-sends via `/reload-plugins force`.
   */
  /**
   * The plugin load-time errors captured from this session's most recent
   * `system:init` (SDK 0.3.283 `plugin_errors`). Empty when the load was
   * clean or on a CLI that predates the field. Read by `GET /api/plugins`.
   */
  getPluginLoadErrors(): PluginLoadError[] {
    return this.pluginLoadErrors;
  }

  async reloadPlugins(
    opts?: { holdOnCacheImpact?: boolean },
  ): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const data = await this.query.reloadPlugins({
        holdOnCacheImpact: opts?.holdOnCacheImpact ?? true,
      });
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Memory-update reminder (Claude Code TUI parity, feature 36). The
   * `/api/memory/auto` route calls this on every CRUD against the
   * auto-memory directory so the next user turn carries a
   * `<system-reminder>` naming the files that changed — plus a
   * staleness clause for any file the model has already Read this
   * session. Computing `inContextPaths` here (rather than at the route)
   * keeps `recentReadPaths` private and lets each live session decide
   * independently which of its reads are stale. No-op when `updates`
   * is empty.
   */
  notifyMemoryUpdate(updates: readonly MemoryUpdate[]): void {
    if (updates.length === 0) return;
    const changed = new Set(updates.map((u) => u.path));
    const inContext: string[] = [];
    for (const p of this.recentReadPaths) {
      if (changed.has(p)) inContext.push(p);
    }
    const body = memoryUpdateReminderBody(updates, inContext);
    if (body) queueReminder(this, "memory-update", body);
  }

  async accountInfo(): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const data = await this.query.accountInfo();
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Rewind tracked files to their state at a given user message. Requires
   * `enableFileCheckpointing` (set in start()). With `dryRun: true` the SDK
   * reports what *would* change (filesChanged / insertions / deletions)
   * without touching the working tree — the client uses that for a preview
   * before the user confirms a destructive rewind.
   *
   * Returns the SDK's RewindFilesResult on success. `canRewind: false` (with
   * an `error` string) is a normal, non-throwing outcome — e.g. the message
   * id is unknown or no checkpoint exists — and is surfaced to the caller
   * inside `data`, not as `{ ok: false }`.
   */
  async rewindFiles(
    userMessageId: string,
    opts?: { dryRun?: boolean },
  ): Promise<{ ok: true; data: unknown } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const data = await this.query.rewindFiles(userMessageId, opts);
      return { ok: true, data };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Stop a single running task (Bash command or subagent) by its task id —
   * the SDK emits a `task_notification` with status 'stopped' in response.
   * Targets just that task, unlike `interrupt()` which aborts the whole turn
   * (B2.4). Task ids come from the `task_started` / `task_notification`
   * events the client already tracks in TaskInfo.
   */
  async stopTask(taskId: string): Promise<{ ok: true } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      await this.query.stopTask(taskId);
      return { ok: true };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * Push in-flight foreground work to the background — the control-request
   * equivalent of Ctrl+B in the terminal (B2.4). With `toolUseId` it targets
   * the single blocking task started by that tool_use block; without it,
   * backgrounds all foreground tasks. The blocking tool call returns
   * immediately with a "running in the background" tool_result and the turn
   * continues; the task keeps running and emits a `task_notification` when it
   * settles. Returns the SDK's boolean (false only when a given `toolUseId`
   * matched no foreground task).
   */
  async backgroundTasks(
    toolUseId?: string,
  ): Promise<{ ok: true; backgrounded: boolean } | { ok: false; error: string }> {
    if (!this.query) return { ok: false, error: "no active query" };
    try {
      const backgrounded = await this.query.backgroundTasks(toolUseId);
      return { ok: true, backgrounded };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  /**
   * B2.3: replay every path the model has Read this session through the
   * SDK's `seedReadState(path, mtime)` so the CLI's readFileState cache is
   * repopulated after a `compact_boundary`. Without this, an Edit after
   * compaction fails "file not read yet" even though the model believes
   * (correctly) that it has read the file.
   *
   * Best-effort throughout: stat failures (file deleted, permission denied)
   * skip that single path; an SDK throw on `seedReadState` skips this path
   * too. Nothing here surfaces an error to the user — the worst case is the
   * "file not read yet" error this method was added to prevent, which the
   * user will see and recover from manually. We don't await this from the
   * consume loop; the iterator must keep draining the SDK stream.
   *
   * mtimeMs is floored per the SDK contract ("File mtime (floored ms) at
   * the time of the observed Read") so the SDK accepts the seed.
   */
  private async reseedReadPathsAfterCompact(): Promise<void> {
    if (!this.query) return;
    for (const path of this.recentReadPaths) {
      try {
        const st = await fsp.stat(path);
        await this.query.seedReadState(path, Math.floor(st.mtimeMs));
      } catch {
        // Single-path failure (stat threw / seedReadState threw / query
        // closed mid-pass) is non-fatal — move on to the next path.
      }
    }
  }

  /**
   * The subset of create options needed to rebuild this session under the
   * same id during auto-recovery (see `SessionManager.recoverInPlace`).
   * `resume` / `resumeSessionAt` are supplied by the caller.
   */
  getRebuildOpts(): {
    cwd: string;
    model?: string;
    agent?: string;
    maxBudgetUsd?: number;
    taskBudgetTokens?: number;
    maxTurns?: number;
    fallbackModel?: string;
    sandboxEnabled?: boolean;
    sandboxFilesystemDisabled?: boolean;
    sandboxNetworkAllowedDomains?: string[];
    sandboxNetworkStrictAllowlist?: boolean;
    sandboxAllowSavedLogins?: boolean;
    sandboxAllowNewRepositories?: boolean;
    enable1mContext?: boolean;
    persistSession?: boolean;
    additionalDirectories?: string[];
    systemPromptAppend?: string;
    planModeInstructions?: string;
    permissionMode: PermissionMode;
    restrictedMode?: boolean;
  } {
    // Must carry EVERY session-create option so an auto-recovered session
    // (recoverInPlace) is rebuilt identically — omitting a field silently
    // drops that setting on recovery. Keep this in sync with the constructor.
    return {
      cwd: this.cwd,
      model: this.model,
      agent: this.agent,
      maxBudgetUsd: this.maxBudgetUsd,
      taskBudgetTokens: this.taskBudgetTokens,
      maxTurns: this.maxTurns,
      fallbackModel: this.fallbackModel,
      sandboxEnabled: this.sandboxEnabled,
      sandboxFilesystemDisabled: this.sandboxFilesystemDisabled,
      sandboxNetworkAllowedDomains: this.sandboxNetworkAllowedDomains,
      sandboxNetworkStrictAllowlist: this.sandboxNetworkStrictAllowlist,
      sandboxAllowSavedLogins: this.sandboxAllowSavedLogins,
      sandboxAllowNewRepositories: this.sandboxAllowNewRepositories,
      enable1mContext: this.enable1mContext,
      persistSession: this.persistSession,
      additionalDirectories: this.additionalDirectories,
      systemPromptAppend: this.systemPromptAppend,
      planModeInstructions: this.planModeInstructions,
      permissionMode: this.permissionMode,
      restrictedMode: this.restrictedMode,
    };
  }

  /**
   * One-shot trigger for thinking-block-replay auto-recovery. Called from the
   * `consume()` loop when it observes the 400. Deferred so the current
   * iterator unwinds before we tear the Session down and rebuild it.
   */
  private scheduleThinkingReplayRecovery(): void {
    if (this.thinkingReplayRecoveryScheduled) return;
    this.thinkingReplayRecoveryScheduled = true;
    this.broadcast({
      type: "error",
      message:
        "Thinking-block replay error (HTTP 400) — auto-recovering: rewinding past the failed turn and retrying.",
    });
    setTimeout(() => {
      void this.runThinkingReplayRecovery();
    }, 0);
  }

  /**
   * Feed one observation into the consecutive-overload counter and emit the
   * one-shot manual-switch nudge once the streak crosses
   * `OPUS_OVERLOAD_NUDGE_THRESHOLD`. Gated on:
   *
   *   - The active model is Opus (`isOpusModelId`) — the nudge text only
   *     makes sense for Opus users; firing on Sonnet would be confusing.
   *   - The nudge hasn't already fired this session — fire-once, since the
   *     banner stays dismissible client-side and a streak that keeps growing
   *     after the user has decided is just noise.
   *
   * The streak is reset to 0 by the `result: success` branch in `consume()`.
   * A non-overload observation here doesn't reset (the caller passes false
   * for "no signal seen this iteration" — many message types aren't an
   * overload, but they aren't a *success* either; only a clean turn clears).
   */
  private noteOverloadObservation(isOverload: boolean): void {
    if (!isOverload) return;
    // Count at most once per turn — see `opusOverloadCountedThisTurn` for why.
    if (this.opusOverloadCountedThisTurn) return;
    this.opusOverloadCountedThisTurn = true;
    this.opusOverloadStreak += 1;
    if (this.opusOverloadNudgeFired) return;
    if (!isOpusModelId(this.model)) return;
    if (this.opusOverloadStreak < OPUS_OVERLOAD_NUDGE_THRESHOLD) return;
    this.opusOverloadNudgeFired = true;
    this.broadcast({
      type: "opus_overload_nudge",
      model: this.model ?? "",
      count: this.opusOverloadStreak,
    });
  }

  /**
   * Fire the one-shot long-context credits-required nudge when an SDK
   * `billing_error` is observed on a session that has the 1M-context beta
   * enabled. Mirrors the Claude Code TUI line "Extra usage is required for
   * long context · run /usage-credits to turn them on, or /model to switch
   * to standard context" — the dual-remediation banner is rendered
   * client-side. Gated on:
   *
   *   - `enable1mContext` true on this session — out-of-credits on standard
   *     context is already covered by the rate-limit `overageDisabledReason`
   *     copy in SystemPill, so this stays the 1M-specific surface.
   *   - The nudge hasn't already fired this session — fire-once, since the
   *     banner is dismissible client-side and a repeat error in the same
   *     session just re-pops a dismissed nudge.
   */
  private noteLongContextCreditsObservation(isBillingError: boolean): void {
    if (!isBillingError) return;
    if (this.longContextCreditsNudgeFired) return;
    if (!this.enable1mContext) return;
    this.longContextCreditsNudgeFired = true;
    this.broadcast({
      type: "long_context_credits_required",
      model: this.model ?? "",
    });
  }

  /**
   * Fire the one-shot authentication-failed nudge when an SDK
   * `authentication_failed` signal (structured or synthetic-text) is
   * observed. Unlike the long-context-credits nudge this is NOT gated on
   * any session-specific config — a 401 is universal regardless of which
   * model / beta the user picked, and the only fix is swapping the
   * credential. Gated only on fire-once-per-session so a repeat 401 in the
   * same session doesn't re-pop a dismissed banner.
   */
  private noteAuthFailedObservation(isAuthFailed: boolean, oauthRevoked = false): void {
    if (!isAuthFailed) return;
    if (this.authFailedNudgeFired) return;
    this.authFailedNudgeFired = true;
    this.broadcast({
      type: "auth_failed_required",
      model: this.model ?? "",
      ...(oauthRevoked ? { reason: "oauth_revoked" as const } : {}),
    });
  }

  /**
   * Check MCP server status asynchronously on the first live `system:init`
   * of a session. If any configured server is in `needs-auth` state,
   * broadcast a `mcp_needs_auth_notice` SSE event so the client can surface
   * a transcript info pill pointing the user at `/mcp`. Guarded by
   * `mcpNeedsAuthNoticeFired` so a re-entrant `system:init` (unlikely but
   * possible during edge-case replays) never double-checks within the same
   * session instance.
   *
   * CC 2.1.268 parity: the servers to actually announce are filtered
   * through `syncNeedsAuthNotifications()`, which persists "already
   * announced" per server name across sessions (see
   * `mcp-needs-auth-db.ts`) and clears the flag once a server leaves
   * `needs-auth`. So a server only re-announces on a genuinely new
   * needs-auth episode, not on every session launch. The `/mcp` page's
   * per-server status badge is unaffected — it's the standing "still needs
   * auth" signal; this only dedupes the one-shot pill.
   */
  private async noteMcpNeedsAuthAtStartup(): Promise<void> {
    if (this.mcpNeedsAuthNoticeFired) return;
    this.mcpNeedsAuthNoticeFired = true;
    await this.runMcpNeedsAuthCheck();
  }

  /**
   * Core of the needs-auth check (no fire-once guard). Run at startup via
   * `noteMcpNeedsAuthAtStartup`, and again mid-session via
   * `recheckMcpStatusMidSession` (CC 2.1.288 — a server can ask for more
   * OAuth scope mid tool-call). `syncNeedsAuthNotifications` dedups per server,
   * so a re-run only announces a server newly in `needs-auth`.
   */
  private async runMcpNeedsAuthCheck(): Promise<void> {
    try {
      const result = await this.mcpServerStatus();
      if (!result.ok) return;
      const statuses = result.data as Array<{ name?: string; status?: string }>;
      if (!Array.isArray(statuses)) return;
      const needsAuth = statuses.filter((s) => s?.status === "needs-auth");
      const names = needsAuth.map((s) => (typeof s?.name === "string" ? s.name : "unknown"));
      const toAnnounce = await syncNeedsAuthNotifications(this.cwd, names);
      if (toAnnounce.length === 0) return;
      this.broadcast({
        type: "mcp_needs_auth_notice",
        servers: toAnnounce,
      });
    } catch {
      // best-effort — a status-check failure must never disrupt the session
    }
  }

  /**
   * Check MCP server status asynchronously on the first live `system:init`
   * of a session for servers observed as `failed`, and broadcast a
   * `mcp_disconnected_notice` SSE event so the client can surface a
   * transcript info pill pointing the user at `/mcp` (CC 2.1.273 parity:
   * "Added a notification when an MCP server disconnects mid-session and
   * automatic reconnection gives up, pointing at `/mcp`").
   *
   * Conservative interpretation: the SDK's own MCP-transport auto-reconnect
   * loop is CLI/engine-internal and Claudius has no push signal for "just
   * gave up retrying" (`mcpServerStatus()` is a pull-based control call —
   * see the 0.3.273 SDK run-notes, which added no such event). Rather than
   * add a new mid-session polling timer (session.ts has none today) purely
   * for this notice, this reuses the SAME `system:init` check points
   * `noteMcpNeedsAuthAtStartup()` already has (fresh session start, and any
   * resume, which re-emits `system:init`) and treats a server observed as
   * `failed` there as the proxy for "disconnected and not self-healing".
   * The maximal shape — a live mid-session poll that fires the instant a
   * server flips from `connected` to `failed` — is deferred; see the
   * cc-parity run-notes "Risks / follow-ups" for 2.1.273.
   *
   * Because this reads `failed` at a single point in time rather than
   * watching a `connected` → `failed` transition, it can't tell "dropped
   * mid-session and gave up reconnecting" apart from "never connected in
   * the first place" (bad command, dead URL, etc.) — the far more common
   * case at a fresh `system:init`. The broadcast event and pill copy are
   * deliberately worded "unavailable"/"check", not "disconnected"/
   * "reconnect", so the notice stays accurate for both cases.
   *
   * Guarded by `mcpDisconnectedNoticeFired` so a re-entrant `system:init`
   * never double-checks within the same session instance. The servers to
   * actually announce are filtered through `syncDisconnectedNotifications()`
   * (`mcp-disconnected-db.ts`), which persists "already announced" per
   * server name across sessions and clears the flag once a server leaves
   * `failed` — so a server only re-announces on a genuinely new disconnect
   * episode, not on every session launch. The `/mcp` page's per-server
   * status badge is unaffected — it's the standing "still failed" signal;
   * this only dedupes the one-shot pill.
   */
  private async noteMcpDisconnectedAtStartup(): Promise<void> {
    if (this.mcpDisconnectedNoticeFired) return;
    this.mcpDisconnectedNoticeFired = true;
    await this.runMcpDisconnectedCheck();
  }

  /** Core of the disconnected check (no fire-once guard); see `runMcpNeedsAuthCheck`. */
  private async runMcpDisconnectedCheck(): Promise<void> {
    try {
      const result = await this.mcpServerStatus();
      if (!result.ok) return;
      const statuses = result.data as Array<{ name?: string; status?: string }>;
      if (!Array.isArray(statuses)) return;
      const failed = statuses.filter((s) => s?.status === "failed");
      const names = failed.map((s) => (typeof s?.name === "string" ? s.name : "unknown"));
      const toAnnounce = await syncDisconnectedNotifications(this.cwd, names);
      if (toAnnounce.length === 0) return;
      this.broadcast({
        type: "mcp_disconnected_notice",
        servers: toAnnounce,
      });
    } catch {
      // best-effort — a status-check failure must never disrupt the session
    }
  }

  /**
   * CC 2.1.273/2.1.288 — mid-session MCP re-check. The startup notices only
   * fire on the first `system:init`; a server that drops (gives up
   * reconnecting) or asks for more OAuth scope DURING the session is otherwise
   * never surfaced (the CLI's own notice is Ink-only, off the SDK channel).
   * Re-run both checks at turn boundaries, throttled so a busy session doesn't
   * issue an `mcpServerStatus()` control call every turn; the per-server DB
   * dedup keeps it from re-announcing a server already flagged.
   */
  private lastMcpRecheckAt = 0;
  private async recheckMcpStatusMidSession(): Promise<void> {
    if (this.isReplayingTranscript) return;
    const now = Date.now();
    if (!mcpRecheckDue(now, this.lastMcpRecheckAt)) return;
    this.lastMcpRecheckAt = now;
    await this.runMcpNeedsAuthCheck();
    await this.runMcpDisconnectedCheck();
  }

  /**
   * Clear the advisor when it is incompatible with `model`, for the paths
   * where the model changed WITHOUT going through `setModel()`.
   *
   * The bug this closes: `start()` runs the same Fable-incompatibility check
   * against `this.model` — but on a resume, `this.model` is whatever the
   * wake `POST /api/sessions {resume}` merged from the workspace defaults,
   * NOT the model the resumed conversation actually runs on. The SDK only
   * reports that later, via `system:init` (and `PostModelSwitch` with
   * `source: "resume"`). Meanwhile the advisor is re-armed on every start
   * from `~/.claude/settings.json` and forwarded to the SDK's flag layer.
   *
   * So a session whose transcript is on `claude-fable-5-1`, resumed with an
   * advisor of `claude-fable-5` still in settings.json, would sail past the
   * start-time guard and 400 on its first turn with:
   *
   *   tools.N.model: 'claude-fable-5' cannot be used as an advisor when the
   *   request model is 'claude-fable-5-1'
   *
   * Re-running the check once the *real* model is known turns that into a
   * silent, self-healing clear plus the same `advisor_disabled_on_model_change`
   * toast the picker-driven path already shows.
   *
   * Narrower than `setModel()`'s blanket "any model change clears the
   * advisor": these callers include transient auto-fallback swaps, where
   * dropping the user's advisor would be surprising. Only a genuine
   * incompatibility clears here.
   *
   * Idempotent and best-effort — no-ops when no advisor is set.
   */
  private async enforceAdvisorModelCompatibility(
    model: string | null | undefined,
  ): Promise<void> {
    if (!this.advisorModel) return;
    // Fable-class request models reject any advisor tool in the API request.
    // Mirrors the start-time guard's condition so the two can't drift.
    if (!model || !model.includes("fable")) return;
    const previousAdvisor = this.advisorModel;
    // Clear settings.json first: `applyFlagSettings({ advisorModel: null })`
    // falls back to the file when null, so clearing only the flag layer
    // would leave the incompatible value still in effect.
    try {
      // CC 2.1.330 — under the file's lock, like every settings writer.
      await withSettingsLock("user", this.cwd, async () => {
        const current = await readSettings("user", this.cwd);
        if (current.advisorModel) {
          const next: ClaudeSettings = { ...current };
          delete next.advisorModel;
          await writeSettings("user", this.cwd, next);
        }
      });
    } catch (err) {
      console.error("[session.advisor-compat] settings write failed", err);
    }
    await this.setAdvisorModel(null);
    this.broadcast({
      type: "advisor_disabled_on_model_change",
      previousAdvisor,
      newModel: model,
    });
  }

  /**
   * Decide which account profile this session runs under, and remember it.
   *
   * WHY THIS EXISTS — session account *pinning*. `start()` used to call
   * `getActiveProfile()` unconditionally, which is correct for a brand-new
   * session and wrong for a resumed one. Sessions are reaped after an idle
   * window (`SessionManager` `DEFAULT_IDLE_REAP_MS`, 60min), and clicking
   * back into a reaped tab fires a wake `POST /api/sessions {resume}` that
   * runs `start()` again. If the user switched accounts in between, the
   * resumed conversation silently continued under the NEW credential —
   * different identity, different billing, same transcript. It's invisible
   * because the per-profile `CLAUDE_CONFIG_DIR` mirror symlinks `projects/`
   * back to the real `~/.claude/projects`, so resume finds the JSONL either
   * way; the only outward tell is that the agent's own injected context
   * (user email, per-profile memory dir) flips mid-thread.
   *
   * So: the first time a session resolves a profile we persist that id into
   * the session's state bag, and every later `start()` for the same id
   * prefers it. Precedence:
   *
   *   1. Pinned profile (persisted `accountProfileId`), if it still exists.
   *   2. Currently-active profile — for fresh sessions, and as the fallback
   *      when the pinned account has since been deleted. Re-pins to the
   *      fallback so the session doesn't keep chasing a dead id.
   *
   * The pin is deliberately escapable: `moveToActiveAccount()` rewrites it.
   * That matters because the account switcher's motivating use case is "I
   * hit my Max-plan limit on A, flip to B" — a user in that situation wants
   * their existing session moved, and a pin they can't break would resume
   * them straight back into the rate-limited account.
   *
   * Also records `accountProfileLabel` / `accountDriftFromActive` for the
   * StatusLine badge. Best-effort throughout: any DB failure degrades to
   * "behave like before" (use the active profile) rather than blocking
   * session start.
   */
  private async resolveAccountProfile(): Promise<AccountProfile | null> {
    // What the global pointer says right now — needed both as the fallback
    // and to compute drift for the badge.
    const active = await getActiveProfile();

    let pinnedId: string | null = null;
    try {
      const state = await getSessionState(this.cwd, this.id);
      if (typeof state.accountProfileId === "string" && state.accountProfileId) {
        pinnedId = state.accountProfileId;
      }
    } catch {
      // No state row / unreadable DB — treat as "never pinned".
    }

    // (1) Honor the pin when the profile is still configured.
    if (pinnedId) {
      const pinned = await getProfileById(pinnedId).catch(() => null);
      if (pinned) {
        this.accountProfileLabel = pinned.label;
        this.accountDriftFromActive =
          active && active.id !== pinned.id
            ? { id: active.id, label: active.label }
            : null;
        return pinned;
      }
      // Pinned account was deleted. Fall through to the active profile and
      // re-pin below, so we stop resolving against a dead id every start.
    }

    // (2) Fresh session (or dead pin): adopt the active profile and record
    // it, so the NEXT start of this same session is pinned to it.
    this.accountProfileLabel = active?.label ?? null;
    this.accountDriftFromActive = null;
    if (active) {
      try {
        await mergeSessionState(this.cwd, this.id, { accountProfileId: active.id });
      } catch {
        // Non-fatal: the session still runs under `active`, it just won't
        // be pinned. Worst case is today's (pre-pinning) behavior.
      }
    }
    return active;
  }

  /**
   * Recompute whether this session is still on the globally-active account,
   * and tell subscribers if that answer changed.
   *
   * Called by `SessionManager.notifyActiveAccountChanged()` when the user
   * switches accounts on the /usage page. The running query is deliberately
   * untouched — the SDK reads credentials once at `query()` construction, and
   * yanking the identity out from under an in-flight conversation is exactly
   * the behavior this whole change exists to prevent. What updates is the
   * session's *standing*: it is now pinned to a non-default account, which is
   * what the StatusLine badge surfaces.
   *
   * Without this, the warning would only appear after the session was reaped
   * and resumed — i.e. an hour after the switch that caused it, which is
   * precisely when the user has forgotten they switched.
   *
   * Broadcasts only on an actual change, so repeated switches back and forth
   * don't spam idle tabs.
   */
  async refreshAccountDrift(): Promise<void> {
    if (!this.accountProfileId || !this.accountProfileLabel) return;
    const active = await getActiveProfile().catch(() => null);
    const next =
      active && active.id !== this.accountProfileId
        ? { id: active.id, label: active.label }
        : null;
    const before = this.accountDriftFromActive;
    const unchanged =
      (before === null && next === null) ||
      (before !== null && next !== null && before.id === next.id && before.label === next.label);
    if (unchanged) return;
    this.accountDriftFromActive = next;
    this.broadcast({
      type: "account_changed",
      account: {
        id: this.accountProfileId,
        label: this.accountProfileLabel,
        ...(next ? { driftFromActive: next } : {}),
      },
    });
  }

  /**
   * Escape hatch for the pin established by `resolveAccountProfile()`:
   * re-point this session at whatever profile is currently active.
   *
   * Only rewrites the persisted pin — it deliberately does NOT mutate the
   * live query's credential, because the SDK reads env once at `query()`
   * construction and there's no control-channel to swap it afterwards. The
   * caller (`POST /api/sessions/[id]/account`) follows this with a
   * restart-in-place so the new credential actually takes effect.
   *
   * Returns the profile now pinned, or null when no account is configured
   * at all (nothing to move to).
   */
  async moveToActiveAccount(): Promise<AccountProfile | null> {
    const active = await getActiveProfile();
    if (!active) return null;
    await mergeSessionState(this.cwd, this.id, { accountProfileId: active.id });
    return active;
  }

  /**
   * Fire-once check for the token-expiring-soon nudge (CC 2.1.203 parity).
   * Runs synchronously (no I/O — `activeProfileExpiresAt` was already read
   * from disk at construction) on the first live `system:init`, mirroring
   * `noteMcpNeedsAuthAtStartup()`'s timing and fire-once shape.
   */
  private noteTokenExpiringAtStartup(): void {
    if (this.tokenExpiringNudgeFired) return;
    this.tokenExpiringNudgeFired = true;
    if (!shouldWarnTokenExpiring(this.activeProfileExpiresAt, Date.now())) return;
    this.broadcast({
      type: "token_expiring_required",
      expiresAt: this.activeProfileExpiresAt as number,
    });
  }

  /**
   * CC 2.1.318 parity — warn once per session when the stored claude.ai
   * sign-in ends within 10 days (`credential_expires_at` on the result; see
   * `signInEndToWarn`). Rides the existing token-expiring banner with
   * `kind: "sign_in"`. Never on transcript replay; replay-on-reload is
   * already excluded for this event type (see the subscribe filter).
   */
  private noteSignInEnding(message: SDKMessage): void {
    if (this.signInEndNudgeFired || this.isReplayingTranscript) return;
    const at = signInEndToWarn((message as { credential_expires_at?: unknown }).credential_expires_at, Date.now());
    if (at === null) return;
    this.signInEndNudgeFired = true;
    this.broadcast({ type: "token_expiring_required", expiresAt: at, kind: "sign_in" });
  }

  /**
   * Returns a snapshot of the in-memory denial ring buffer for this session.
   * Used by `GET /api/sessions/[id]/denials` to populate the "Recent Denials"
   * section on the /permissions page. Array is newest-last (insertion order).
   */
  getRecentDenials(): Array<{ toolName: string; reasonType: string; at: number }> {
    return [...this.recentDenials];
  }

  /**
   * Dev-only injection seam — lets Playwright tests seed the denial ring
   * buffer deterministically without needing a live SDK permission_denied
   * event. Guarded at the API layer (`NODE_ENV !== "production"`).
   */
  injectDenialForTesting(toolName: string, reasonType: string): void {
    this.recentDenials.push({ toolName, reasonType, at: Date.now() });
    if (this.recentDenials.length > 20) {
      this.recentDenials.splice(0, this.recentDenials.length - 20);
    }
  }

  /**
   * Account-switcher: on the first rate-limit-hit message of this
   * session, rotate the global active profile to the next configured
   * one (round-robin) when the user enabled auto-rotate. Fire-once per
   * session — replayed-from-disk messages would otherwise rotate
   * through every account every time the user reloads the tab.
   *
   * Detection shares `matchesUsageLimitPrefix` with `isRateLimitHitText` in
   * `lib/client/use-session.ts` so the server fires on exactly the same
   * messages the client renders as a rate-limit wall — now all twelve of the
   * SDK's `USAGE_LIMIT_ERROR_PREFIXES` templates (credits exhausted, org out
   * of usage, seat-type restrictions, …), not just "You've hit your … limit".
   * Widening the trigger set is intentional and low-risk here: rotation is a
   * best-effort, opt-in convenience (never blocking, never surfaced as an
   * error on failure — see the catch below), so firing on an org-wide
   * billing message is harmless even though rotating to another *account*
   * can't fix an org-wide issue — the next configured profile might belong
   * to a different org/plan entirely, and if not, this is a no-op modulo one
   * wasted round-robin step. We don't try to swap the auth on the LIVE
   * session — env is read at `query()` construction, and a rate-limited
   * session can't usefully continue anyway. The rotation just teaches the
   * NEXT session to spawn under a different credential.
   */
  private async noteAccountAutoRotateObservation(message: unknown): Promise<void> {
    if (this.accountAutoRotated) return;
    if (!isRateLimitHitSdkMessage(message)) return;
    // Best-effort: a corrupt accounts.json shouldn't crash the
    // consume loop. Failing here just means no rotation this session.
    try {
      const cur = await readAccountsRaw();
      if (!cur.autoRotateOnRateLimit) return;
      if (cur.profiles.length < 2) return;
      const rotated = await rotateToNextProfile();
      if (!rotated) return;
      this.accountAutoRotated = true;
      this.broadcast({
        type: "account_auto_rotated",
        fromLabel: rotated.from.label,
        toLabel: rotated.to.label,
      });
    } catch {
      // Silently swallow — auto-rotate is a convenience layer, not a
      // correctness requirement; surfacing a generic "rotate failed"
      // would only confuse the user on top of the rate-limit wall.
    }
  }

  /**
   * Rebuild the session truncated to before the poisoned turn, then re-send
   * the prompt that started it. Reuses the proven resume path
   * (`SessionManager.recoverInPlace` → `create({ resume, resumeSessionAt })`)
   * so the session id — and therefore the open browser tab's URL — is
   * preserved; the client just reconnects to the rebuilt session. Failures
   * are surfaced to the user rather than silently looping.
   */
  private async runThinkingReplayRecovery(): Promise<void> {
    try {
      const messages = await getSessionMessages(this.id, {
        dir: this.cwd,
        includeSystemMessages: false,
      });
      const plan = planThinkingReplayRecovery(messages);
      if (!plan) {
        this.broadcast({
          type: "error",
          message:
            "Could not auto-recover from the thinking-block error (no safe rewind point). Start a new session, or fork before the failing turn.",
        });
        return;
      }
      // Dynamic import avoids a static session ⇄ session-manager import cycle
      // (the manager statically imports Session).
      const { sessionManager } = await import("./session-manager");
      const res = await sessionManager.recoverInPlace(this.id, {
        resumeAt: plan.resumeAt,
        replayPrompt: plan.replayPrompt,
        droppedToolUses: plan.droppedToolUses,
      });
      if (!res.ok) {
        this.broadcast({
          type: "error",
          message:
            res.reason === "max_attempts"
              ? "Auto-recovery gave up after repeated thinking-block failures on the same turn — please start a new session."
              : `Auto-recovery could not rebuild the session (${res.reason}).`,
        });
      }
    } catch (err) {
      this.broadcast({
        type: "error",
        message: `Auto-recovery failed: ${err instanceof Error ? err.message : String(err)}`,
      });
    }
  }

  async end(): Promise<void> {
    // Remember a death that predates this call: `end()` aborts the controller,
    // which would otherwise make `isDead()` read false for a session that
    // `SessionManager.restartIfDead` removed and then had to put back because
    // the rebuild failed.
    if (this.done && !this.abortController.signal.aborted) this.diedOnItsOwn = true;
    this.inputQueue.close();
    this.abortController.abort();
    this.done = true;
    this.stopJsonlWatcher();
    // Backstop: drain any pending agent-decision maps before the Session
    // is dropped. The per-tool `ctx.signal` abort listeners (set when each
    // request was raised) are SUPPOSED to fire from this `abortController.abort()`
    // and clean up the maps themselves, but the cascade depends on how the
    // SDK wires `ctx.signal` to `options.abortController` — if any tool-use
    // signal failed to propagate, the entry would sit forever and any caller
    // touching the stale Session would see `getStatus() === "running"`. The
    // map mutations here are no-ops when the abort listeners already ran
    // (they `.delete` and resolve, the map is empty by the time we get here),
    // so this is purely defensive. See docs/notifications.md §10.2.A.
    this.drainPendingDecisions("Aborted");
    // Drop ephemeral loop state. The Session instance itself is about to
    // be dropped by SessionManager.remove, but if anyone holds a stale
    // reference (test helper, etc.) we don't want them to read ghost
    // loops or pending entries that will never resolve.
    this.scheduledLoops.clear();
    this.pendingScheduledLoops.clear();
    this.pendingCronDeletes.clear();
    this.appliedWakeupStops.clear();
    this.pendingLoopTickAttribution = [];
    // `!` bash-mode: kill the persistent shell + group so a long-running
    // background command can't outlive the session. The map entry is
    // keyed by sessionId in `bash-mode.ts`; drop is a no-op when the
    // session never used bash mode.
    dropBashSession(this.id);
  }

  /**
   * Resolve + clear every entry in the three `pending*` decision maps. Used
   * as a backstop from `consume()` finally and `end()` — anywhere the
   * Session is about to stop processing input and we can't leave entries
   * waiting forever (their pending promises would never settle, AND
   * `getStatus()` would return `"running"` indefinitely, which silently
   * breaks both the tab-strip status dot and the `session_idle`
   * notification, since both are gated on `getStatus()` flipping to
   * `"idle"`). Existing abort handlers (lines ~613, ~648, ~675) clean
   * these up via the per-tool `ctx.signal` cascade in the normal case;
   * this is the safety net for when that cascade misses an entry.
   *
   * Caller is responsible for calling `broadcastTurnStatusIfChanged()`
   * afterwards — keeps the broadcast-on-status-flip invariant in one
   * place per call site rather than emitting from inside the drain.
   */
  private drainPendingDecisions(reason: string): void {
    if (
      this.pendingPermissions.size === 0 &&
      this.pendingAskQuestions.size === 0 &&
      this.pendingPlans.size === 0 &&
      this.pendingElicitations.size === 0
    ) {
      return;
    }
    const denyResult: PermissionResult = { behavior: "deny", message: reason };
    // Also clear the matching inbox rows for every drained entry. Without
    // this, draining (session end / reaper / abort cascade safety-net) leaves
    // the actionable notification rows unread forever — the user sees a
    // stale per-tab badge for a request the agent can no longer answer.
    // Mirror the resolve* paths (submitAskAnswer, resolvePermission,
    // resolvePlan), which all fire markReadByRequestId on the normal path.
    for (const [id, p] of this.pendingPermissions) {
      this.pendingPermissions.delete(id);
      void notificationBus.markReadByRequestId(this.cwd, id);
      try {
        p.resolve(denyResult);
      } catch {
        // resolver already settled — fine, we just needed the map slot freed
      }
      this.broadcastPromptSettled("permission", id);
    }
    for (const [id, p] of this.pendingAskQuestions) {
      this.pendingAskQuestions.delete(id);
      void notificationBus.markReadByRequestId(this.cwd, id);
      try {
        p.resolve(denyResult);
      } catch {
        // ignore
      }
      this.broadcastPromptSettled("ask", id);
    }
    for (const [id, p] of this.pendingElicitations) {
      this.pendingElicitations.delete(id);
      void notificationBus.markReadByRequestId(this.cwd, id);
      try {
        p.resolve({ action: "cancel" });
      } catch {
        // ignore
      }
      this.broadcastPromptSettled("elicitation", id);
    }
    for (const [id, p] of this.pendingPlans) {
      this.pendingPlans.delete(id);
      void notificationBus.markReadByRequestId(this.cwd, id);
      try {
        p.resolve(denyResult);
      } catch {
        // ignore
      }
    }
  }

  /**
   * Re-read the on-disk JSONL for this session and broadcast any messages
   * whose uuid isn't already in the buffer. Used so a browser refresh picks
   * up turns the user added via `claude --resume` in the terminal (or any
   * other writer to the same session file).
   *
   * Idempotent and best-effort — the SDK reader can fail (file moved,
   * permissions, malformed line) and we don't want to block the normal
   * subscribe flow when it does.
   */
  async resyncFromDisk(): Promise<{ added: number }> {
    let added = 0;
    this.jsonlResyncBusy = true;
    try {
      const disk = await getSessionMessages(this.id, {
        dir: this.cwd,
        includeSystemMessages: true,
      });
      if (disk.length === 0) {
        if (sessLoadDebug()) {
           
          console.log("[sess-load] resyncFromDisk empty", {
            id: this.id,
            cwd: this.cwd,
            bufferLen: this.buffer.length,
          });
        }
        return { added: 0 };
      }
      // CC 2.1.330 — lines a fork copied from its source (see resume). Read
      // before the seen-set and the loop, so the broadcasts below run without
      // yielding and live events can't interleave with replayed history.
      const forked = await this.readForkLineage(this.id);
      const seen = new Set<string>();
      for (const ev of this.buffer) {
        if (ev.type !== "sdk") continue;
        const m = ev.message as { uuid?: string };
        if (m.uuid) seen.add(m.uuid);
      }
      // Carry-forward timestamp anchor — walk the full disk list (not just
      // the new tail) so assistants we're about to broadcast inherit their
      // turn's user timestamp even when the user record was already in the
      // buffer and we're only adding the assistants that follow it.
      let carriedAt: number | undefined;
      for (const m of disk) {
        const ts = (m as { timestamp?: string }).timestamp;
        const parsed = typeof ts === "string" ? Date.parse(ts) : NaN;
        if (Number.isFinite(parsed)) {
          carriedAt = parsed;
        } else if (typeof carriedAt === "number") {
          carriedAt = carriedAt + 1;
        }
        const uuid = (m as { uuid?: string }).uuid;
        if (!uuid || seen.has(uuid)) continue;
        // Preserve the original JSONL `timestamp` as `at` so the UI shows
        // the time the message was actually written, not "now". Without
        // this, `broadcast()` defaults `at` to Date.now() and a watcher-
        // driven resync (terminal `claude --resume`, external SDK writer)
        // makes historically-old messages appear as if they just arrived
        // — exactly the "old messages coming as new" symptom users hit
        // when they switched contexts. For assistants (no JSONL stamp),
        // ride on the carry-forward so they inherit their turn time
        // instead of falling through to Date.now() in `broadcast()`.
        const at = Number.isFinite(parsed) ? parsed : carriedAt;
        const sdk = withForkedFrom(m, forked) as unknown as SDKMessage;
        this.broadcast({ type: "sdk", message: sdk, at });
        // External writers (terminal `claude --resume`, another SDK client)
        // can arm or cancel loops on disk; replay them through the tracker
        // here too so the server-side store mirrors the client rail after
        // a resync. Pass `at` so `startedAt` reflects the JSONL timestamp
        // (original arming time) and not the resync moment.
        this.trackScheduledLoops(sdk, at ?? undefined);
        added++;
      }
      if (sessLoadDebug()) {
         
        console.log("[sess-load] resyncFromDisk done", {
          id: this.id,
          diskLen: disk.length,
          added,
          bufferLen: this.buffer.length,
        });
      }
    } catch (err) {
      if (sessLoadDebug()) {
         
        console.warn("[sess-load] resyncFromDisk FAILED", {
          id: this.id,
          err: err instanceof Error ? err.message : String(err),
        });
      }
      // non-fatal — the caller proceeds with whatever's already in the buffer
    } finally {
      this.jsonlResyncBusy = false;
    }
    return { added };
  }

  subscribe(
    fn: Subscriber,
    opts?: { tail?: number; tabId?: string; onClose?: () => void },
  ): () => void {
    const replayWindow = selectReplayWindow(this.buffer, opts?.tail);
    const startIdx = replayWindow.startIdx;
    const hasMoreAbove = replayWindow.hasMoreAbove || this.bufferTrimmed;
    // Already in chronological order — see `selectReplayWindow`.
    const toReplay = replayWindow.events;
    if (sessLoadDebug()) {
       
      console.log("[sess-load] subscribe", {
        id: this.id,
        tail: opts?.tail,
        bufferLen: this.buffer.length,
        startIdx,
        replayLen: toReplay.length,
        hasMoreAbove,
        priorSubscribers: this.subscribers.size,
      });
    }
    // Drop ephemeral interactive events from the replay. `permission_request`
    // and `ask_user_question` represent live, in-flight UI prompts — once
    // resolved, replaying them on a new subscriber (reload, second tab,
    // late connect) would re-pop a stale modal whose answer is already on
    // the wire. Live subscribers still see them when the original
    // broadcast happens; only the buffer replay filters them out.
    for (const ev of toReplay) {
      if (
        ev.type === "permission_request" ||
        ev.type === "ask_user_question" ||
        ev.type === "mcp_elicitation_request" ||
        ev.type === "plan_approval_request" ||
        // A one-shot feedback nudge tied to a turn that already finished —
        // replaying it on reload would re-pop a stale survey.
        ev.type === "feedback_survey" ||
        // One-shot Opus overload nudge — once the user has seen it (or the
        // overload event has passed) replaying on reload would re-pop a
        // stale banner. Live subscribers see the original broadcast.
        ev.type === "opus_overload_nudge" ||
        // One-shot long-context credits-required nudge — same shape: once
        // the billing-error has passed (or the user has acted on the dual
        // remediation) replaying on reload would re-pop a stale banner.
        ev.type === "long_context_credits_required" ||
        // One-shot authentication-failed nudge — same shape: once the user
        // has fixed (or dismissed) the bad credential, replaying on reload
        // would re-pop a stale banner. Live subscribers see the original
        // broadcast at the moment the 401 lands.
        ev.type === "auth_failed_required" ||
        // One-shot MCP needs-auth startup notice (CC 2.1.193) — once the user
        // has seen it (or connected the server) replaying on reload would
        // surface a potentially stale notice. Fire-once per session lifetime.
        ev.type === "mcp_needs_auth_notice" ||
        // One-shot MCP disconnected/reconnect-gave-up notice (CC 2.1.273) —
        // same shape as the needs-auth notice above: once the user has seen
        // it (or the server reconnected) replaying on reload would surface
        // a potentially stale notice. Fire-once per session lifetime.
        ev.type === "mcp_disconnected_notice" ||
        // One-shot token-expiring-soon nudge (CC 2.1.203 parity) — same
        // shape: once the user has re-authenticated (or the warning window
        // has simply moved on), replaying on reload would surface a
        // potentially stale warning. Fire-once per session lifetime.
        ev.type === "token_expiring_required" ||
        // Session recap is by definition "where were we" — replaying a stale
        // one on tab switch or reload would contradict the live state. Live
        // subscribers see the one true broadcast; reloaders just wait until
        // the next blur/return cycle fires fresh.
        ev.type === "session_recap" ||
        ev.type === "session_recap_error"
      )
        continue;
      fn(ev);
    }
    // Tell the client the replay window is over so it can anchor and arm
    // the "load older" sentinel.
    fn({ type: "replay_done", hasMoreAbove });
    // Rehydrate derived state that lives upstream of the tail window. A
    // session might have set its todos hundreds of turns ago, or — far
    // more commonly — its last user prompt is buried under a long tool
    // chain. Either way `replay_done` alone leaves the client without
    // the "what was I asking?" anchor. Both pieces of state ride on the
    // same snapshot event so reconnect paints them atomically.
    //
    // The `todos` field is the AUTHORITATIVE post-replay state — emit it
    // whenever any todos activity has been observed in this session
    // (`latestTodosSnapshotAt` is finite), not only when the snapshot is
    // truthy. After a clear the snapshot is null, but the client has been
    // rebuilding its own `latestTodos` from each replayed `TodoWrite` /
    // `TaskCreate` tool_use that arrived in the SSE stream — the cutoff
    // guards bounce those server-side but can't pull them off the wire.
    // Painting an explicit `[]` here overrides the client's rebuilt list,
    // closing the cross-restart durability gap the cutoff alone leaves
    // open. For a session that's never seen a TodoWrite, this stays a
    // no-op (the field isn't emitted at all).
    const hasTodosActivity = Number.isFinite(this.latestTodosSnapshotAt);
    const snapshot = buildSessionSnapshot({
      ...(hasTodosActivity
        ? { todos: this.latestTodosSnapshot ?? [], todosStale: this.todosStale }
        : {}),
      ...(this.latestUserPromptSnapshot
        ? { lastUserPrompt: this.latestUserPromptSnapshot }
        : {}),
      ...(this.latestInitSnapshot ? { init: this.latestInitSnapshot } : {}),
    });
    if (snapshot) fn(snapshot);
    // Re-emit `ready` for tail-truncated sessions. `ready` is broadcast
    // exactly once at start() (sits at buffer index 0), so any session
    // with more turns than `tail` slices it off the replay window —
    // leaving the client stuck on the "starting" status indicator even
    // though the SDK Query is healthy. Same shape of bug the
    // `sendFreshTitle` path below works around for session_title.
    if (this.query) {
      const transcriptPath = this.resumedTranscriptPath();
      fn({
        type: "ready",
        sessionId: this.id,
        ...(this.agent ? { agent: this.agent } : {}),
        ...(this.fallbackModel ? { fallbackModel: this.fallbackModel } : {}),
        ...(transcriptPath ? { transcriptPath } : {}),
      });
    }
    // Re-emit the current permission mode for the same reason. A
    // `mode_changed` event broadcast mid-conversation (e.g. by the
    // session-create reconciler when a workspace's default flips, or by
    // the user clicking the mode pill) lives in the buffer at whatever
    // turn it landed on — `tail`-truncated replays slice it off and the
    // client falls back to its initial "default" state, even though the
    // SDK is running with a different mode. Echoing the authoritative
    // current mode here keeps the pill correct on every reconnect.
    fn({ type: "mode_changed", mode: this.permissionMode });
    // Re-emit the active model for the same reason. The client seeds its
    // model pill from the SDK's `system:init` message, which sits at buffer
    // index ~1 — any session with more turns than `tail` slices it off and
    // the StatusLine silently drops the model label. `model` is the user's
    // explicit pick; `sdkModel` is what the SDK resolved when none was
    // given (the common "default model" case). `source: "sdk"` updates the
    // pill without raising the chat-command / auto-fallback toast.
    const effectiveModel = this.model ?? this.sdkModel;
    if (effectiveModel) {
      fn({ type: "model_changed", model: effectiveModel, source: "sdk" });
    }
    // Re-emit the applied effort (unbuffered, see shouldBufferEvent) so a
    // reload / tab switch shows the real level, not the client's "auto" default.
    if (this.appliedEffort !== undefined) {
      fn({ type: "effort_applied", effort: this.appliedEffort });
    }
    // Echo the current turn status. The buffer replay only carries
    // streaming assistant chunks; on `replay_done` the client unconditionally
    // clears `pending`, which would leave the StatusLine / tab dot stuck on
    // "Idle" for a session that's still mid-turn (e.g. inside a long Bash).
    // This event resyncs `pending` to the server's authoritative state.
    fn({
      type: "turn_status",
      status: this.getStatus(),
      backgroundTasks: this.countActiveBackgroundTasks(),
    });
    // Authoritative cumulative cost/usage. Emitted per-subscriber (not via
    // the buffer — see shouldBufferEvent) so every reload/tab starts from
    // the durable totals instead of re-estimating from the tail-sliced
    // replay, which is how the /cost dialog used to visibly reset whenever
    // a session was rebuilt from disk (result frames never reach the JSONL).
    // Ordered AFTER the sdk replay loop above: replayed assistant messages
    // bump the client's estimate tiles first, then this snapshot repaints
    // them with the real totals.
    fn(this.usageSnapshotEvent());
    // Server-driven spinner tips. The client rotates through these under the
    // "Claude is working…" row, but the *catalog* lives server-side so the
    // backend (and, later, the SDK) is the single source of truth — new-feature
    // tips can ship without a client deploy. Emitted per-subscriber (like
    // turn_status / mode_changed above) rather than via the buffer, so every
    // reload/tab gets the current list and it never needs replay handling.
    // `selectTips()` is the seam where contextual gating / a backend feed go.
    // The `spinnerTipsConfig` cache feeds the CLI-parity user-settings knobs
    // (`spinnerTipsEnabled` / `spinnerTipsOverride`) without a per-attach
    // disk read.
    fn({
      type: "tips",
      tips: selectTips({
        spinnerTipsEnabled: this.spinnerTipsConfig.enabled,
        spinnerTipsOverride: this.spinnerTipsConfig.override,
      }),
      ...(this.spinnerVerbs ? { spinnerVerbs: this.spinnerVerbs } : {}),
    });
    // Re-emit the agent's effective working directory for the same
    // tail-truncation reason as `mode_changed`/`turn_status` above. The
    // `cwd_changed` event that moved the agent into a git worktree is
    // broadcast exactly once (deduped in `broadcastCwd`), so any session that
    // entered the worktree more than `tail` turns ago — or more than ~1000
    // events ago, past the buffer cap — slices it off the replay window and
    // the client never paints the "worktree" badge even though the agent is
    // still working outside the session root. `lastCwdBroadcast` is the
    // in-memory source of truth, so echo it here directly (no need to round
    // trip through `broadcastCwd`). Self-clearing still works: if the agent
    // has since returned to the root, `lastCwdBroadcast` equals the root and
    // the client's `worktreeBadge` renders nothing.
    if (this.lastCwdBroadcast) {
      fn({ type: "cwd_changed", cwd: this.lastCwdBroadcast, source: "resync" });
    }
    // Re-emit the current goal state for the same tail-truncation reason as
    // `mode_changed`/`cwd_changed` above: the `goal_changed` event broadcast
    // when the goal was set/achieved sits at whatever buffer position it
    // landed on, so a `tail`-truncated replay slices it off and a reconnecting
    // tab paints no GoalBanner even though a goal is active. `this.goal` is the
    // in-memory source of truth; echo it directly. Skip when no goal is set so
    // a fresh subscriber on a goalless session gets nothing to render.
    if (this.goal.goal) {
      fn(this.goalEvent());
    }
    // Now re-emit any interactive prompts that are STILL pending. The
    // historical replay above is filtered to "resolved" prompts; questions
    // and permission requests that the agent is still waiting on need to
    // be redelivered to the new subscriber, otherwise reloading the page
    // (or switching session tabs and coming back) leaves the user with no
    // way to answer them.
    for (const pending of this.pendingAskQuestions.values()) {
      fn({
        type: "ask_user_question",
        requestId: pending.requestId,
        toolUseId: pending.toolUseId,
        questions: pending.questions,
      });
    }
    for (const pending of this.pendingPermissions.values()) {
      fn(pending.meta);
    }
    for (const pending of this.pendingElicitations.values()) {
      fn(pending.meta);
    }
    for (const pending of this.pendingPlans.values()) {
      fn({
        type: "plan_approval_request",
        requestId: pending.requestId,
        toolUseId: pending.toolUseId,
        plan: pending.plan,
        ...(pending.raw ? { raw: pending.raw } : {}),
      });
    }
    this.subscribers.add(fn);
    const onClose = opts?.onClose;
    if (onClose) this.streamClosers.add(onClose);
    this.notifySubscriberCount();
    // Holder tracking: first tab to subscribe with a tabId claims the write
    // lock. All current subscribers (including this one) are notified; later
    // tabs that join while a holder is active just receive the current holderId
    // so they can render read-only without a full broadcast.
    const tabId = opts?.tabId ?? null;
    if (tabId) {
      if (this.holderId === null) {
        this.holderId = tabId;
        // Notify everyone (including this new subscriber already in the Set).
        this.announceHolder();
      } else {
        // Tell only the new subscriber who currently holds the lock.
        try {
          fn({ type: "holder_changed", holderId: this.holderId });
        } catch {
          // ignore
        }
      }
    }
    // Pull the freshest SDK-derived title into this subscriber. Two reasons:
    //   1. start() captures the title once; if the SDK auto-generates an
    //      aiTitle/summary AFTER a turn lands (which is the common case for
    //      a fresh session), the original session_title broadcast is stale
    //      or absent and a reload would otherwise see no banner.
    //   2. tail-mode replay slices the buffer to the last N turns; the
    //      session_title event broadcast at start() lives at index 0 and
    //      gets pruned out for any session with more than `tail` turns,
    //      so reconnecting tabs miss it.
    void this.sendFreshTitle(fn);
    // Rehydrate persisted subagent (Task) metadata + inner conversations.
    // These ride on transient SSE-only events absent from the JSONL, so a
    // session rebuilt from disk loses them; this repaints them from SQLite.
    void this.sendTaskSnapshot(fn);
    // Re-emit the current queue snapshot fresh on every subscribe.
    // `queue:updated` is excluded from the replay buffer (it's a snapshot,
    // not an event log — broadcasting full snapshots on every reorder/edit
    // into a 1000-event buffer that trims FIFO would silently evict real
    // history) so a late-joining tab needs this echo to paint the
    // QueueIndicator strip with the right contents.
    void this.sendQueueSnapshot(fn);
    return () => {
      this.subscribers.delete(fn);
      if (onClose) this.streamClosers.delete(onClose);
      // Release the holder slot when the holder's SSE stream disconnects so
      // the next tab to subscribe can claim it.
      if (tabId && tabId === this.holderId) {
        this.holderId = null;
        this.announceHolder();
      }
      this.notifySubscriberCount();
    };
  }

  /**
   * Iterate all live subscribers and push the current `holder_changed` state.
   * Called directly (not via `broadcast`) so the event is never buffered —
   * holder state is always re-echoed fresh in `subscribe()`.
   */
  private announceHolder(): void {
    const ev: { type: "holder_changed"; holderId: string | null } = {
      type: "holder_changed",
      holderId: this.holderId,
    };
    for (const sub of this.subscribers) {
      try {
        sub(ev);
      } catch {
        // ignore subscriber errors
      }
    }
  }

  /**
   * Force-reassign the write-lock holder. Called by the
   * `PATCH /api/sessions/[id]/holder` take-over endpoint. Any connected client
   * whose tabId no longer matches will receive the event and render read-only;
   * the caller's tab becomes the new holder.
   */
  public claimHolder(tabId: string): void {
    this.holderId = tabId;
    this.announceHolder();
  }

  /**
   * U23a — the session manager's lock re-check (`SessionManager.checkClaim`),
   * installed when the session is registered.
   */
  private claimCheck: (() => SessionOwner | null) | null = null;
  /** U23a — the process that took this session over, once it has. */
  private lostClaimTo: SessionOwner | null = null;

  setClaimCheck(check: () => SessionOwner | null): void {
    this.claimCheck = check;
  }

  /** U23a — the owner that took this session over, if one has (no re-read). */
  lostClaim(): SessionOwner | null {
    return this.lostClaimTo;
  }

  /**
   * U23a — re-read the session lock: null while this process still owns the
   * session; otherwise the new owner, and the session is being closed.
   */
  claimLostTo(): SessionOwner | null {
    return this.lostClaimTo ?? this.claimCheck?.() ?? null;
  }

  /**
   * U23a — tell every tab another process took this session over, once. The
   * session manager closes the session right after.
   */
  announceClaimLost(owner: SessionOwner): void {
    if (this.lostClaimTo) return;
    this.lostClaimTo = owner;
    this.broadcast({ type: "claim_lost", owner });
  }

  private async sendQueueSnapshot(fn: Subscriber): Promise<void> {
    try {
      await this.loadQueueIfNeeded();
      // A late-joining tab needs the snapshot when EITHER queue has
      // something in it. Keying only off `queueCache` would hide the
      // asap-mode case, which is the one the SDK counter exists for.
      if (this.queueCache.length === 0 && this.sdkQueuedTurns === 0) return;
      fn({
        type: "queue:updated",
        sessionId: this.id,
        queue: this.queueSnapshot(),
        sdkQueuedTurns: this.sdkQueuedTurns,
      });
    } catch {
      // best-effort: an empty snapshot just means the strip stays hidden
      // until the next mutation broadcast.
    }
  }

  /**
   * Register a callback fired on every subscriber-count change. Used by
   * SessionManager to drive idle reaping: if the count drops to zero and
   * stays there past a grace window, the manager calls `end()` to release
   * the SDK child process. Returns an unregister function.
   */
  onSubscriberCountChange(cb: (count: number) => void): () => void {
    this.subscriberCountListeners.add(cb);
    return () => {
      this.subscriberCountListeners.delete(cb);
    };
  }

  /** Current SSE subscriber count. */
  subscriberCount(): number {
    return this.subscribers.size;
  }

  /**
   * True when the agent is blocked on an interactive prompt that only the
   * user can resolve — an AskUserQuestion form, a permission decision, or
   * a plan-mode approval. The idle reaper consults this so a session with
   * a pending prompt is never killed mid-question; reaping would resolve
   * the SDK's `canUseTool` promise as `{ behavior: "deny", message:
   * "Aborted" }`, writing an errored tool_result that — once on disk —
   * permanently hides the modal and the "Answer" pill from the user.
   *
   * Distinct from `getStatus()` because `turnInFlight` alone (a long-
   * running Bash, a slow tool) doesn't need a human in the loop; we
   * still want the reaper to clean those up so a runaway turn without a
   * watcher doesn't leak the SDK process forever.
   */
  hasPendingUserPrompts(): boolean {
    return (
      this.pendingPermissions.size > 0 ||
      this.pendingAskQuestions.size > 0 ||
      this.pendingPlans.size > 0 ||
      this.pendingElicitations.size > 0
    );
  }

  /**
   * CC 2.1.347 — like `hasPendingUserPrompts()`, but leaves out permission
   * asks Claude isn't waiting on (`meta.nonBlocking`: an action auto mode
   * blocked, offered after the turn ended). Such an ask still counts for the
   * idle reaper, and makes an otherwise idle session read "needs_input" (see
   * `getStatus()`), but it mustn't hold up the user's next message, and a
   * turn that message starts reads "running".
   */
  private hasBlockingUserPrompts(): boolean {
    for (const p of this.pendingPermissions.values()) {
      if (!p.meta.nonBlocking) return true;
    }
    return (
      this.pendingAskQuestions.size > 0 ||
      this.pendingPlans.size > 0 ||
      this.pendingElicitations.size > 0
    );
  }

  /**
   * CC 2.1.347 — true when a new message can go straight to the SDK: no turn
   * or subagent running and no prompt Claude is waiting on. Same as
   * `getStatus() === "idle"` except that a non-blocking permission ask (the
   * docked "auto mode blocked this" card) doesn't count. Used by the input
   * route's send-vs-queue decision and by `flushQueueIfIdle`.
   */
  isIdleForDispatch(): boolean {
    return !this.hasBlockingUserPrompts() && !this.turnInFlight && !this.hasActiveSubagents();
  }

  // ────────────────────────── server-side message queue ──────────────────────
  //
  // Lifecycle: messages typed while the agent is mid-turn (or while an
  // interactive prompt is open) are appended to this queue. The Session drains
  // exactly one item per "idle transition" — the `result` handler on
  // `subtype === "success"`, every successful permission/ask/plan answer, and
  // once on session boot after `start()` completes. That makes delivery
  // independent of any browser being open or focused: even a tab that was
  // closed mid-session has its queued messages run eventually.
  //
  // The previous client-side queue (sessionStorage + `flushQueue()` in
  // `use-session.ts`) was gated on a live, focused tab — backgrounded tabs
  // are throttled by the browser, so the React effect that fired the drain
  // never ran and messages sat indefinitely until refocus.
  //
  // The cache (queueCache) is an in-memory mirror of `queued_messages` for
  // fast "is the queue empty?" reads. Every mutation re-syncs the cache from
  // the DB so the broadcast snapshot is authoritative.

  private toQueueMeta(row: QueuedMessageRow): QueuedMessageMeta {
    return {
      uuid: row.uuid,
      text: row.text,
      ...(row.slash ? { slash: true } : {}),
      ...(row.fromSuggestion ? { fromSuggestion: true } : {}),
      ...(row.fromGoal ? { fromGoal: true } : {}),
      ...(row.images && row.images.length > 0 ? { hasImages: true } : {}),
      ...(row.heldByStop ? { heldByStop: true as const } : {}),
      createdAtMs: row.createdAtMs,
    };
  }

  private queueSnapshot(): QueuedMessageMeta[] {
    return this.queueCache.map((r) => this.toQueueMeta(r));
  }

  private broadcastQueue(): void {
    this.broadcast({
      type: "queue:updated",
      sessionId: this.id,
      queue: this.queueSnapshot(),
      sdkQueuedTurns: this.sdkQueuedTurns,
    });
  }

  private async loadQueueIfNeeded(): Promise<void> {
    if (this.queueLoaded) return;
    this.queueCache = await listQueue(this.cwd, this.id).catch(() => []);
    this.queueLoaded = true;
  }

  private async refreshQueueCache(): Promise<void> {
    this.queueCache = await listQueue(this.cwd, this.id).catch(
      () => this.queueCache,
    );
    this.queueLoaded = true;
  }

  /**
   * Append a message to the tail of this session's queue. Used by `/api/sessions/[id]/input`
   * when the session is busy (or when the client explicitly opted into
   * `forceQueue`). Returns the uuid the message will carry through the
   * eventual `sendInput()` — either the caller-supplied uuid or a server-minted
   * one. Provenance bookkeeping (suggested/goal) is the route's job, keyed by
   * this same uuid, so it stays consistent whether the message ran immediately
   * or got drained later.
   */
  async enqueueMessage(input: {
    text: string;
    images?: Array<{ data: string; mediaType: string; ordinal?: number }>;
    uuid?: string;
    slash?: boolean;
    fromSuggestion?: boolean;
    fromGoal?: boolean;
  }): Promise<string> {
    await this.loadQueueIfNeeded();
    // CC 2.1.316 parity — a fresh message does NOT end a Stop's hold on the
    // rows ahead of it (see `interrupt`). Releasing here would start no drain,
    // so the held row would just be answered at the next process replacement
    // — the original bug one hop later. The fresh row waits behind the held
    // ones exactly as it does in a never-replaced Session; holds clear only on
    // a successful turn (`drainQueueAfterSuccess`) or an explicit Send now /
    // send-all.
    const uuid = input.uuid ?? randomUUID();
    const row = await enqueueTail(this.cwd, {
      sessionId: this.id,
      uuid,
      text: input.text ?? "",
      images: input.images,
      slash: input.slash,
      fromSuggestion: input.fromSuggestion,
      fromGoal: input.fromGoal,
    });
    this.queueCache.push(row);
    this.broadcastQueue();
    return uuid;
  }

  async removeQueued(uuid: string): Promise<boolean> {
    await this.loadQueueIfNeeded();
    const ok = await removeQueuedByUuid(this.cwd, this.id, uuid);
    if (ok) {
      this.queueCache = this.queueCache.filter((r) => r.uuid !== uuid);
      this.broadcastQueue();
    }
    return ok;
  }

  async editQueuedMessage(
    uuid: string,
    patch: {
      text?: string;
      images?: Array<{ data: string; mediaType: string; ordinal?: number }> | null;
    },
  ): Promise<boolean> {
    await this.loadQueueIfNeeded();
    const ok = await updateQueuedByUuid(this.cwd, this.id, uuid, patch);
    if (ok) {
      await this.refreshQueueCache();
      this.broadcastQueue();
    }
    return ok;
  }

  /**
   * Per-message "Send now" override: atomically pop a specific queued
   * message and push it into the SDK input pipe via `sendInput()`. The
   * SDK runs it as the very next turn (or right now, if the agent is
   * already idle). Idempotent — a second call with the same uuid is a
   * no-op because `popQueuedByUuid` returned null.
   *
   * Same semantics as the global "asap" mode for one specific item,
   * which is why the QueueIndicator button labels it "Send now" rather
   * than "Dispatch ahead of queue" — the user mental model is
   * "skip the queue for this message".
   *
   * NB: this jumps the FIFO order. If the user has three queued
   * messages [A, B, C] and clicks "Send now" on B, then B runs next
   * (after the current turn), then A drains via `flushQueueIfIdle`,
   * then C. That ordering is intentional — the explicit override is
   * the user saying "this one is more urgent than the staged ones".
   *
   * `opts.priority: "now"` is passed by the Ctrl+Enter send-all route so
   * the message joins the running turn instead of waiting for it (see
   * `sendInput`). The per-item button leaves it off.
   */
  async sendQueuedNow(uuid: string, opts?: { priority?: "now" }): Promise<boolean> {
    // CC 2.1.311 — `sendInput` drops input once the process has ended, so a
    // dead session must leave the row queued for its restart to drain.
    if (this.done) return false;
    await this.loadQueueIfNeeded();
    const row = await popQueuedByUuid(this.cwd, this.id, uuid);
    if (!row) return false;
    this.queueCache = this.queueCache.filter((r) => r.uuid !== row.uuid);
    this.broadcastQueue();
    // Provenance was persisted at enqueue time by the /input route — keyed
    // by this same uuid, which we reuse — so the badge re-renders on the
    // bubble when sendInput's broadcast echo lands.
    this.sendInput(
      row.text,
      row.images ?? undefined,
      {
        uuid: row.uuid,
        ...(row.slash ? { slash: true } : {}),
        ...(opts?.priority === "now" ? { priority: "now" as const } : {}),
      },
    );
    return true;
  }

  async moveQueuedMessage(uuid: string, direction: "up" | "down"): Promise<boolean> {
    await this.loadQueueIfNeeded();
    const ok = await moveQueuedByUuid(this.cwd, this.id, uuid, direction);
    if (ok) {
      await this.refreshQueueCache();
      this.broadcastQueue();
    }
    return ok;
  }

  /** Sync queue-length check used by the input route to decide queue-vs-send. */
  async queueLength(): Promise<number> {
    await this.loadQueueIfNeeded();
    return this.queueCache.length;
  }

  /**
   * CC 2.1.352 parity — queued rows a drain may send (not held by a Stop).
   * The input route's send-vs-queue decision uses this: a message typed
   * after Stop must start the user's next turn rather than wait behind the
   * held rows, which no drain sends until a turn succeeds — otherwise, in
   * "wait" dispatch mode, nothing would ever start that turn.
   */
  async unheldQueueLength(): Promise<number> {
    await this.loadQueueIfNeeded();
    return this.queueCache.filter((r) => !r.heldByStop).length;
  }

  /** Public read for the SSE attach echo (and any future debug surface). */
  async getQueueSnapshot(): Promise<QueuedMessageMeta[]> {
    await this.loadQueueIfNeeded();
    return this.queueSnapshot();
  }

  /**
   * Pop the head of the queue and dispatch it via `sendInput()`, but only when
   * the session is currently idle (no in-flight turn, no pending decisions, no
   * live subagents). Single source of truth for "drain a queued message" —
   * called from:
   *
   *   - the `result` handler in `consume()` on `subtype === "success"` only.
   *     Interrupts (subtype !== "success") deliberately do NOT auto-drain, so
   *     hitting Stop mid-turn doesn't immediately fire the next queued item.
   *   - every successful `resolvePermission` / `submitAskAnswer` / `resolvePlan`.
   *     The idle guard short-circuits when the turn continues; only the case
   *     where the answer was the last thing actually drains.
   *   - once at the end of `start()`, after the JSONL watcher is armed. That's
   *     what gives a queue items survive a server restart: when the session
   *     loads from disk, any leftover queued message in SQLite is pushed into
   *     a fresh turn automatically.
   *
   * Guarded by `isDraining` to prevent two concurrent callers from popping
   * twice in one boundary (see the field comment).
   *
   * CC 2.1.316 parity — "Self-hosted runner: Fixed a message sent while
   * Claude was working being answered after a Stop, once the session's
   * process had been replaced". `opts.unlessHeld` (the `start()` call only)
   * leaves the queue intact when its head is held by a Stop (`interrupt`).
   * Holds clear only on the next successful turn (`drainQueueAfterSuccess`);
   * Send now / send-all send a held row regardless. A fresh enqueue leaves
   * them in place. (Since CC 2.1.352 every drain honours the hold — below.)
   *
   * CC 2.1.352 parity — "Fixed cloud sessions starting a turn by themselves
   * right after you press Stop because a notification was waiting; it is now
   * read after your next turn". The prompt-resolve drains (permission,
   * question, elicitation, plan) didn't pass `unlessHeld`, so answering or
   * dismissing a prompt after Stop — e.g. Dismiss on the docked "auto mode
   * blocked this" card — sent the message the user had stopped behind and
   * started a turn nobody asked for. Every drain now honours the hold by
   * default; `drainQueueAfterSuccess` releases the holds first, so the queue
   * still drains after the next successful turn. Pass `unlessHeld: false`
   * only for a drain that should send a held head.
   */
  private async flushQueueIfIdle(opts?: { unlessHeld?: boolean }): Promise<void> {
    if (this.done) return;
    // CC 2.1.318 parity — "Fixed a restarted session re-sending a message that
    // failed with an API error, ahead of the newer message waiting behind it".
    // A session scheduled for thinking-replay recovery is about to be torn
    // down and rebuilt with the failed prompt re-sent; draining the next
    // queued message into it now sent that message into the poisoned process
    // and lost it, and put the re-sent prompt ahead of it. Leave the queue
    // for the rebuilt session.
    if (this.thinkingReplayRecoveryScheduled) return;
    if (this.isDraining) return;
    // CC 2.1.347 — not `getStatus() === "idle"`: a docked non-blocking
    // permission ask (Claude isn't waiting on it) mustn't stall the queue.
    if (!this.isIdleForDispatch()) return;
    this.isDraining = true;
    try {
      await this.loadQueueIfNeeded();
      if (this.queueCache.length === 0) return;
      // Re-check status after any await — a fresh sendInput from the route
      // could have flipped us back to running between the guard above and
      // the popHead below.
      if (!this.isIdleForDispatch()) return;
      const head = await popQueueHead(this.cwd, this.id, opts?.unlessHeld === false ? undefined : { unlessHeld: true });
      if (!head) return;
      this.queueCache = this.queueCache.filter((r) => r.uuid !== head.uuid);
      this.broadcastQueue();
      // Provenance (suggested/goal/asset) was already persisted by the input
      // route when this message was originally enqueued — keyed by the same
      // uuid we now reuse — so the badge re-renders correctly when sendInput's
      // broadcast echo lands. No bookkeeping needed here.
      this.sendInput(
        head.text,
        head.images ?? undefined,
        {
          uuid: head.uuid,
          ...(head.slash ? { slash: true } : {}),
        },
      );
    } finally {
      this.isDraining = false;
    }
  }

  /**
   * CC 2.1.316 parity — clear any Stop hold on this session's queue (see
   * `interrupt`). Called only from `drainQueueAfterSuccess`, right before
   * the drain that the successful turn starts — never on its own, since a
   * release with no drain behind it just leaves the held row to be answered
   * by the next replacement Session. The cache mirrors the DB's flag (loaded
   * from it, and updated by `interrupt`), so nothing is written when nothing
   * is held.
   */
  private async releaseQueueHolds(): Promise<void> {
    await this.loadQueueIfNeeded();
    if (!this.queueCache.some((r) => r.heldByStop)) return;
    try {
      await releaseQueuedHolds(this.cwd, this.id);
    } catch {
      return; // keep the cache in step with the DB, which still holds them
    }
    this.queueCache = this.queueCache.map((r) => (r.heldByStop ? { ...r, heldByStop: false } : r));
  }

  /**
   * The drain after a turn that ended in success. CC 2.1.316 parity — a
   * successful turn ends any Stop hold first (`releaseQueueHolds`), so the
   * queue then drains exactly as it does in a Session that was never
   * replaced.
   */
  private async drainQueueAfterSuccess(): Promise<void> {
    await this.releaseQueueHolds();
    await this.flushQueueIfIdle();
  }

  /**
   * Coarse session state for the tabs strip and SessionPicker. Inactive
   * tabs need to know "is the agent currently producing output / awaiting my
   * input?" — this collapses the underlying signals (`turnInFlight`, the
   * three pending-decision maps) into a two-state answer so the StatusDot
   * stays readable.
   *
   *   - `"needs_input"` → a permission / ask-user / plan-mode / elicitation
   *                    prompt Claude is waiting on is open; or nothing is
   *                    running and only a non-blocking ask (CC 2.1.347) is.
   *   - `"running"`  → a turn (or a foreground subagent) is in flight.
   *   - `"idle"`     → in memory, last result has been received, no pending
   *                    decisions. The session is ready to accept new input.
   */
  getStatus(): "running" | "idle" | "needs_input" {
    // CC 2.1.212 — a turn blocked on a user prompt (permission / ask / plan /
    // elicitation) is "needs_input", not "running": the agent can't progress
    // until the user answers. Checked first so it wins over `turnInFlight`,
    // which stays true while the turn is parked on the prompt.
    if (this.hasBlockingUserPrompts()) return "needs_input";
    if (this.turnInFlight) return "running";
    if (this.hasActiveSubagents()) return "running";
    // CC 2.1.347 — a non-blocking ask (the docked "auto mode blocked this"
    // card) only reads "needs_input" when nothing is running: Claude isn't
    // waiting on it, so a message sent while it's up must read "running"
    // (and broadcast a turn_status) like any other turn.
    if (this.hasPendingUserPrompts()) return "needs_input";
    return "idle";
  }

  /**
   * True if any tracked subagent (Task) is still doing work that the
   * session should be considered "busy" for. The SDK closes the parent
   * turn (`result` fires, `turnInFlight` flips to false) independently
   * of subagent activity — see the comment on the `result` handler in
   * `consume()` — so without this check a session with a live Explore /
   * subagent would read "Idle" in the StatusLine the instant the parent
   * agent's outer response completed, even though there's real work in
   * flight. Backgrounded Tasks (`run_in_background: true`) are excluded:
   * they're fire-and-forget by contract, and the parent has already
   * moved past them.
   *
   * Also excludes `ambient` tasks (SDK 0.3.247; scope of what counts as
   * ambient broadened in 0.3.261 to every live-update watcher, not just
   * auto-started ones) — tasks the SDK says hosts should keep out of
   * activity indicators, and `getStatus()` (which this feeds) is exactly
   * that: the StatusDot / tab-strip "busy" signal.
   */
  private hasActiveSubagents(): boolean {
    for (const meta of this.taskMetaById.values()) {
      if (meta.isBackgrounded) continue;
      if (meta.ambient) continue;
      if (meta.status === "running" || meta.status === "pending") return true;
    }
    return false;
  }

  /**
   * Count of live *backgrounded* subagents/Tasks/Workflows
   * (`run_in_background: true`). These are the exact tasks `hasActiveSubagents`
   * excludes, so `getStatus()` reads "idle" while they run. Broadcast on
   * `turn_status` so the StatusLine header can show an honest "Idle · N
   * running" instead of hiding in-flight work behind a bare "Idle".
   *
   * Also excludes `ambient` tasks (SDK 0.3.247; 0.3.261 broadened this to
   * every live-update watcher, requested or auto-started) — otherwise a
   * backgrounded ambient task would inflate the "N running" count with
   * work the SDK explicitly says shouldn't count as an activity indicator.
   */
  private countActiveBackgroundTasks(): number {
    let n = 0;
    for (const meta of this.taskMetaById.values()) {
      if (!meta.isBackgrounded) continue;
      if (meta.ambient) continue;
      if (meta.status === "running" || meta.status === "pending") n++;
    }
    return n;
  }

  /**
   * Broadcast a `turn_status` event when (and only when) `getStatus()` has
   * flipped since the last broadcast. Call this from every site that mutates
   * `turnInFlight` or the three pending-decision maps — the dedupe keeps the
   * wire clean while guaranteeing late-attaching tabs hear about a running
   * turn even when no further assistant chunks arrive.
   */
  private broadcastTurnStatusIfChanged(): void {
    const next = this.getStatus();
    const bg = this.countActiveBackgroundTasks();
    // Re-emit when EITHER the coarse status or the background-task count moves.
    // A backgrounded task starting/finishing doesn't flip `getStatus()`, but the
    // header still needs the new count — so the count is part of the dedupe key.
    if (next === this.lastBroadcastStatus && bg === this.lastBroadcastBackgroundCount) return;
    this.lastBroadcastStatus = next;
    this.lastBroadcastBackgroundCount = bg;
    this.broadcast({ type: "turn_status", status: next, backgroundTasks: bg });
  }

  private notifySubscriberCount(): void {
    const n = this.subscribers.size;
    for (const cb of this.subscriberCountListeners) {
      try {
        cb(n);
      } catch {
        // listener throws shouldn't break the subscribe path
      }
    }
  }

  private async sendFreshTitle(fn: Subscriber): Promise<void> {
    try {
      // CC 2.1.348 — snapshot before the awaits: a rename that starts or
      // lands while we look the title up makes our answer stale.
      const seq = this.titleSeq;
      // Local rename store wins — that's the authoritative override for
      // titles set inside Claudius (and survives across SDK weirdness).
      const local = await getSessionTitle(this.cwd, this.id).catch(() => null);
      const info = local
        ? null
        : await getSessionInfo(this.id, { dir: this.cwd }).catch(() => null);
      // `resolveSessionTitle` returns ONLY trusted titles (DB local or
      // SDK customTitle). It never derives one from prompt text, so a
      // reload / late subscribe can no longer morph the title into the
      // last user message.
      const next = resolveSessionTitle({ local, info });
      if (seq !== this.titleSeq) {
        // A rename moved the title while we were reading the old one — don't
        // revert it. Just echo the current name to this subscriber.
        if (this.title) fn({ type: "session_title", title: this.title });
      } else if (next && next !== this.title) {
        // Title moved (e.g. TUI rename arrived after start()). Broadcast
        // to every subscriber and persist into the index. Bump the sequence
        // so a slower concurrent lookup (another tab subscribing) that read
        // an older title can't land after this one.
        this.title = next;
        this.titleSeq += 1;
        this.broadcast({ type: "session_title", title: next });
        upsertSession({
          id: this.id,
          cwd: this.cwd,
          model: this.model,
          title: next,
        }).catch(() => {});
      } else if (this.title) {
        // No movement, but the new subscriber may have missed the
        // original `session_title` broadcast (tail-pruned by the replay
        // window, or buffered before they connected). Echo the current
        // title just to them — `fn` is the subscriber callback the
        // caller handed us for this one connection, not the full
        // broadcast list.
        fn({ type: "session_title", title: this.title });
      }
      // else: no trusted title and no in-memory title — leave it alone,
      // the UI falls back to the id-prefix label.
    } catch {
      // non-fatal — banner stays empty, header still works
    }
  }

  /**
   * Last effective working directory broadcast to clients via `cwd_changed`.
   * Several independent signals can move it — the SDK's `CwdChanged` hook,
   * `WorktreeCreate`/`WorktreeRemove`, and the PreToolUse path heuristic — so
   * we dedupe against this single source of truth to avoid spamming the SSE
   * stream (and the replay buffer) with redundant events.
   */
  private lastCwdBroadcast: string | null = null;

  /**
   * Broadcast a `cwd_changed` only when the effective cwd actually moved.
   * Centralises the dedupe so every detector can call it freely; the client
   * paints the "worktree" badge whenever this differs from the session root
   * and self-clears when it returns to the root.
   */
  private broadcastCwd(cwd: string, source: "cd" | "subagent" | "worktree"): void {
    // A real `cd` always goes out, even when the edit heuristic already
    // reported the same folder: the client places file-link bases from `cd`
    // events only (CC 2.1.337), so swallowing it would lose that move.
    if (!cwd || (cwd === this.lastCwdBroadcast && source !== "cd")) return;
    this.lastCwdBroadcast = cwd;
    this.broadcast({ type: "cwd_changed", cwd, source });
  }

  private broadcast(event: ServerEvent): void {
    // Stamp SDK messages with an "observed at" time at this single funnel so
    // the value travels through the replay buffer — every late subscriber
    // (reload, tab-switch, second tab) sees the same time as the first one.
    // Disk-replay callers pre-set `at` from the JSONL `timestamp` field; live
    // sites leave it unset and we default to "now" here.
    if (event.type === "sdk" && event.at == null) {
      event = { ...event, at: Date.now() };
    }
    // `queue:updated` is a SNAPSHOT, not an event log entry — its payload is
    // the full current queue, so pushing every change into the 1000-event
    // FIFO buffer would (a) waste capacity, evicting real history, and
    // (b) replay stale snapshots on reload. Live subscribers see it directly
    // via the for-loop below; new subscribers re-render the queue from
    // `sendQueueSnapshot()` in `subscribe()`.
    // `holder_changed` is also excluded — holder state is always re-echoed
    // fresh in `subscribe()` so replaying stale ownership changes would
    // confuse late-connecting tabs. In practice `holder_changed` never goes
    // through `broadcast()` (it uses `announceHolder()` directly), but this
    // guard is here as a safety net.
    if (shouldBufferEvent(event)) {
      this.buffer.push(event);
      if (this.buffer.length > 1000) {
        this.bufferTrimmed = true;
        this.buffer.splice(0, this.buffer.length - 1000);
      }
    }
    // Sniff for derived state we want to rehydrate on tab-switch / reload.
    // The tail-replay window can slice off the original tool_use that set
    // these, so we cache the latest payload server-side and replay it via
    // session_snapshot in subscribe().
    this.captureSnapshotState(event);
    // Sniff transient subagent (Task) state — token/tool/duration counters and
    // the inner conversation — and persist it on completion so it survives a
    // disk-rebuild of this session. See captureTaskState() + session-tasks-db.
    this.captureTaskState(event);
    // A model switch (picker, `/model`, auto-fallback, resume) can change the
    // applied effort: each model has its own default and supported levels.
    if (event.type === "model_changed") void this.refreshAppliedEffort();
    // CC 2.1.193 — MCP needs-auth startup notice and permission-denial ring buffer.
    if (event.type === "sdk") {
      const sdkMsg = event.message as { type?: string; subtype?: string; model?: string; tool_name?: string; decision_reason_type?: string; decision_reason?: string };
      if (sdkMsg?.type === "system") {
        // Remember the model the SDK resolved (see the `sdkModel` doc comment)
        // so `subscribe()` can repaint the StatusLine pill for default-model
        // sessions whose init has fallen out of the replay window.
        if (sdkMsg.subtype === "init" && typeof sdkMsg.model === "string" && sdkMsg.model) {
          this.sdkModel = sdkMsg.model;
        }
        // Cache the init-derived chrome for `subscribe()` to re-emit. See
        // `latestInitSnapshot` for why this can't just be a buffer replay.
        if (sdkMsg.subtype === "init") {
          const init = parseInitSystemMessage(sdkMsg);
          this.latestInitSnapshot = {
            slashCommands: init.slashCommands,
            agents: init.agents,
            skills: init.skills,
            ...(init.cwd ? { cwd: init.cwd } : {}),
          };
          // Capture plugin load-time errors for the Plugins page. The SDK
          // omits the key when the load was clean, which parses to `[]`;
          // overwrite unconditionally so a re-emitted init can clear a
          // stale error set (newest frame wins).
          this.pluginLoadErrors = init.pluginErrors;
          const caps = (sdkMsg as { capabilities?: unknown }).capabilities;
          this.askUnansweredSupported =
            Array.isArray(caps) && caps.includes("ask_user_question_unanswered_v1");
        }
        // CC 2.1.300 — fast mode refused because usage credits ran out: the
        // engine retries that request without fast but leaves the flag on, so
        // every later request would be refused and re-sent. Turn it off until
        // the user turns it back on (the client flips its toggle mirror from
        // the same notice). Live frames only — a replayed notice from an
        // earlier turn mustn't undo a later re-enable.
        if (isFastModeCreditsRejectedNotice(sdkMsg) && !this.isReplayingTranscript) {
          void this.setFast(false);
        }
        // CC 2.1.216 — keep the cached init chrome's slash-command list fresh
        // when the SDK pushes a `commands_changed` mid-session (skills/commands
        // discovered as the agent works, a plugin reload). Without this, the
        // `session_snapshot` re-emitted on a reload / tab switch reverts the
        // palette to the stale init list even though the live path already
        // applied the change (see use-session.ts `commands_changed`).
        if (sdkMsg.subtype === "commands_changed" && this.latestInitSnapshot) {
          const cc = sdkMsg as { commands?: Array<{ name?: unknown }> };
          const names = commandNamesFromChanged(cc.commands);
          if (names.length > 0) {
            this.latestInitSnapshot = { ...this.latestInitSnapshot, slashCommands: names };
          }
        }
        // Fire the one-shot MCP needs-auth notice on the first live system:init.
        if (sdkMsg.subtype === "init" && !this.isReplayingTranscript) {
          this.sawLiveInit = true;
          void this.noteMcpNeedsAuthAtStartup();
          void this.noteMcpDisconnectedAtStartup();
          this.noteTokenExpiringAtStartup();
          // `init` is the first point where the SDK tells us the model it
          // actually resolved — which on a resume comes from the transcript,
          // not from the model we asked for. Re-run the advisor
          // compatibility guard against that real value; the start-time
          // check could only see the requested model. Backstops the
          // `PostModelSwitch` hook, which doesn't fire when the resumed
          // model equals the one we passed in.
          void this.enforceAdvisorModelCompatibility(sdkMsg.model);
          // Seed the SessionCard effort pill with the level actually in force
          // (model default / saved level) rather than leaving it on "auto".
          void this.refreshAppliedEffort();
        }
        // Capture permission_denied events into the in-memory ring buffer.
        if (sdkMsg.subtype === "permission_denied") {
          this.recentDenials.push({
            toolName: sdkMsg.tool_name ?? "(unknown)",
            reasonType: sdkMsg.decision_reason_type ?? sdkMsg.decision_reason ?? "unknown",
            at: typeof event.at === "number" ? event.at : Date.now(),
          });
          if (this.recentDenials.length > 20) {
            this.recentDenials.splice(0, this.recentDenials.length - 20);
          }
        }
      }
    }
    for (const sub of this.subscribers) {
      try {
        sub(event);
      } catch {
        // ignore subscriber errors
      }
    }
    // Feed the workspace notification inbox. The bus filters/dedups internally
    // (subagent skip, kind whitelist, per-session mute, background-session
    // suppression) and swallows errors — failures here must never disrupt
    // the session flow.
    //
    // `hasSubscribers` tells the bus whether this session currently has any
    // live SSE client. When it doesn't (the user switched to another tab),
    // the bus drops session_idle / session_error notifications — they're
    // noise for a session the user isn't looking at. Actionable kinds still
    // ring regardless because the agent is blocked on them.
    void notificationBus.recordSessionEvent(this.cwd, this.id, event, {
      hasSubscribers: this.subscribers.size > 0,
      // Mirror `tabLabelFor`'s fallback so an untitled session still shows a
      // recognisable id-prefix instead of the raw cwd in the inbox.
      sessionTitle: this.title?.trim() || this.id.slice(0, 8),
      // CC 2.1.288 — suppress the "Claude finished" idle ding while a subagent
      // or backgrounded Task is still running (the parent `result` fired early).
      hasActiveBackgroundWork:
        this.hasActiveSubagents() || this.countActiveBackgroundTasks() > 0,
    });
  }

  /**
   * Latest `todos` payload from a TodoWrite tool_use. Stored as raw
   * `unknown[]` because the client already knows how to coerce that shape;
   * keeping it untouched here means the snapshot is byte-identical with
   * what would be re-synthesised from the buffer.
   */
  private latestTodosSnapshot: unknown[] | null = null;
  private latestTodosSnapshotAt = -Infinity;
  /** Pending TaskCreate tool_use blocks awaiting their tool_result. */
  private pendingTaskCreates = new Map<string, { content: string; activeForm?: string }>();
  /**
   * Pending TaskList tool_use ids awaiting their tool_result. When the
   * result lands, `captureSnapshotState` parses the SDK's authoritative
   * task list out of the result text and rebuilds `latestTodosSnapshot`.
   * Self-healing path for the desync that happens after `clearTodos()`
   * (manual, "completed" auto-clear, or "stale" auto-clear) nulls the
   * snapshot while the SDK task store still has live items.
   */
  private pendingTaskLists = new Set<string>();
  /**
   * Did `captureSnapshotState` rebuild `latestTodosSnapshot` from a
   * TaskList tool_result during the current turn? Consulted by
   * `maybeAutoSyncTodosOnTurnEnd` to suppress the all-completed auto-
   * clear for one turn — without this, the user's "what tasks are left?"
   * (which is exactly the all-completed case) would trigger an immediate
   * `clearTodos("completed")` at turn end, defeating the whole point of
   * the rebuild. Rearmed false at turn end alongside `todosTouchedThisTurn`.
   */
  private todosRebuiltFromTaskListThisTurn = false;

  /**
   * Latest top-level user prompt (the real one the user typed, not a
   * tool_result wrapper). Tracked separately from the buffer so we can
   * replay it on attach even when a long trailing assistant/tool chain
   * has pushed the original event outside the requested tail window —
   * `subscribe()` emits it inside the `session_snapshot` event after
   * `replay_done`. Same shape of rehydration as the todos snapshot.
   */
  private latestUserPromptSnapshot: { uuid: string; text: string; at?: number } | null = null;

  /**
   * Durable cost/usage accounting (see `foldResultIntoSessionUsage` for the
   * per-turn vs process-cumulative semantics of SDK `result` fields).
   *
   * `usageTotals` is the session's all-time total: seeded once in `start()`
   * from the persisted `session_usage` row (or, when there is none, a
   * transcript estimate — `estimateSessionUsageFromTranscripts`), then grown
   * by each result's per-turn values plus the growth of the SDK's cumulative
   * counters. `sdkLastCumulative` is the SDK's cumulative counters as last
   * seen for THIS CLI process, seeded with the transcript checkpoint the CLI
   * restores on resume so the restored history isn't counted twice. The
   * totals are persisted on every result and emitted as `usage_snapshot`
   * (live broadcast + per-subscriber echo in `subscribe()`), so the /cost
   * dialog survives reloads, evictions and server restarts.
   */
  private usageTotals: SessionUsageTotals = zeroSessionUsage();
  private sdkLastCumulative: SdkCumulativeUsage = zeroSdkCumulativeUsage();

  private currentUsageTotals(): SessionUsageTotals {
    return this.usageTotals;
  }

  private usageSnapshotEvent(): ServerEvent {
    return { type: "usage_snapshot", usage: this.currentUsageTotals() };
  }

  /**
   * Fold a live SDK `result` message into the durable totals, persist them,
   * and broadcast the fresh snapshot. No-op for zeroed crash frames.
   */
  private foldUsageFromResult(message: unknown): void {
    const folded = foldResultIntoSessionUsage(this.usageTotals, this.sdkLastCumulative, message);
    if (!folded) return;
    this.usageTotals = folded.totals;
    this.sdkLastCumulative = folded.last;
    const totals = this.currentUsageTotals();
    // Fire-and-forget persistence: a failed write only costs durability of
    // the latest turn, and the next result retries with the full totals.
    void saveSessionUsage(this.cwd, this.id, totals).catch(() => {});
    this.broadcast({ type: "usage_snapshot", usage: totals });
  }

  /**
   * Seed the usage accounting at session start.
   *
   * Totals: the persisted `session_usage` row when there is one; otherwise an
   * estimate priced from every API call in the transcript — the main
   * `<id>.jsonl` AND its Task-subagent / Workflow-agent transcripts. (Not
   * `getSessionMessages`: that returns only the post-compaction chain, so a
   * long session estimated from it showed a near-$0, "reset" cost.)
   * Durations aren't recoverable from the JSONL (result frames never reach
   * it) and start at 0 in the estimated path.
   *
   * SDK baseline: the resumed transcript's last `cost-state` checkpoint —
   * exactly what the CLI restores and re-reports in its first result.
   */
  private async seedUsageBaseline(): Promise<void> {
    if (this.resumeFrom) {
      this.sdkLastCumulative =
        (await lastRecordedCostState(this.resumeFrom, this.cwd).catch(() => null)) ??
        zeroSdkCumulativeUsage();
    }
    try {
      const persisted = await getSessionUsage(this.cwd, this.id);
      if (persisted) {
        this.usageTotals = persisted;
        return;
      }
    } catch {
      // Unreadable DB — fall through to the transcript estimate.
    }
    if (!this.resumeFrom) return;
    const est = await estimateSessionUsageFromTranscripts(this.cwd, this.resumeFrom).catch(
      () => null,
    );
    if (!est) return;
    this.usageTotals = est;
    // Persist the estimate so it's computed once, not on every resume.
    void saveSessionUsage(this.cwd, this.id, this.currentUsageTotals()).catch(() => {});
  }

  private captureSnapshotState(event: ServerEvent): void {
    if (event.type !== "sdk") return;
    const m = event.message as {
      type?: string;
      uuid?: string;
      message?: { content?: unknown };
    };
    const parent = (event.message as { parent_tool_use_id?: string | null }).parent_tool_use_id;
    if (parent) return;
    // Real user prompt → cache for the rehydration snapshot. Uses the
    // text-only `extractUserPromptText` (not the image-aware
    // `isAnchorableUserPrompt` that computeReplayWindow anchors on): this
    // snapshot caches prose for rehydration and can't carry image pixels, so
    // an image-only paste correctly doesn't update it.
    //
    // Prefer the envelope's `at` over wall-clock now: disk-replay callers
    // (`Session.start` resume path, `resyncFromDisk`) pre-set `at` from the
    // JSONL `timestamp`, so the snapshot reflects when the user actually
    // sent the prompt rather than when we happened to re-broadcast it.
    // For live broadcasts the funnel in `broadcast()` already stamps `at`
    // to Date.now(), so the fallback is just belt-and-suspenders.
    if (m.type === "user") {
      const text = extractUserPromptText(m.message?.content);
      if (text && m.uuid) {
        const at =
          typeof event.at === "number" && Number.isFinite(event.at)
            ? event.at
            : Date.now();
        const prevAt = this.latestUserPromptSnapshot?.at ?? -Infinity;
        if (at >= prevAt) {
          this.latestUserPromptSnapshot = {
            uuid: m.uuid,
            // CC 2.1.334 parity — "Fixed raw <pasted_content> tags showing in
            // prompts after forking or rewinding a session". This text is
            // re-injected as a user bubble, so unwrap the CLI's paste tags a
            // disk-replayed record carries. Display only: extractUserPromptText
            // keeps them, so a re-sent prompt still marks the paste.
            text: stripPastedContentTags(text),
            at,
          };
        }
      }
      // TaskCreate tool_result — promote pending entry to snapshot with real id.
      // TaskList  tool_result — rebuild the snapshot from the SDK's
      // authoritative list (self-heal after a `clearTodos` desync).
      const userContent = m.message?.content;
      if (Array.isArray(userContent)) {
        for (const raw of userContent as Array<{ type?: string; tool_use_id?: string; content?: unknown; is_error?: boolean }>) {
          if (raw?.type !== "tool_result") continue;
          const toolUseId = raw.tool_use_id;
          if (!toolUseId) continue;

          // TaskList result first — it's an independent self-heal path
          // and the existing TaskCreate early-exit (`if (!pending) continue;`)
          // below would otherwise skip every non-TaskCreate result before
          // we ever look at it. The two are mutually exclusive: a single
          // tool_use_id is either a TaskCreate or a TaskList, never both.
          if (this.pendingTaskLists.has(toolUseId)) {
            this.pendingTaskLists.delete(toolUseId);
            if (raw.is_error) continue;
            let listText = "";
            if (typeof raw.content === "string") {
              listText = raw.content;
            } else if (Array.isArray(raw.content)) {
              for (const c of raw.content as Array<{ type?: string; text?: string }>) {
                if (c?.type === "text" && c.text) listText += c.text;
              }
            }
            const parsed = parseTaskListResult(listText);
            if (parsed === null) continue; // unknown shape → leave snapshot
            // `at` is computed locally because the outer user-branch's
            // `at` lives inside the `if (text && m.uuid)` block above and
            // isn't in scope here.
            const tlAt =
              typeof event.at === "number" && Number.isFinite(event.at)
                ? event.at
                : Date.now();
            // Cutoff guard — same shape as the TaskCreate branch
            // (line ~5512 below). On a server restart that replays from
            // disk JSONL, `latestTodosSnapshotAt` is seeded from
            // `todosClearedAt` (line ~1426). A pre-clear TaskList replayed
            // out of the transcript would otherwise resurrect the cleared
            // list — exactly the durability bug the cutoff exists to
            // prevent. The LIVE case (post-clear TaskList: `tlAt` is
            // `Date.now()` and beats any disk cutoff) still passes, which
            // is the self-healing path we want.
            if (tlAt < this.latestTodosSnapshotAt) continue;
            // Replace the snapshot with the SDK's authoritative view.
            this.latestTodosSnapshot = parsed;
            this.latestTodosSnapshotAt = tlAt;
            // TaskList is a READ — the model isn't asserting fresh state
            // per id, just reading the SDK's. Re-apply any active manual
            // overrides on top so user-side edits still win over the
            // rebuilt view (mirrors the start-of-session apply path).
            this.applyManualTodoOverrides();
            // Mark the turn as having touched the to-do list — see the
            // TodoWrite branch below for the rationale. Resets staleness
            // bookkeeping and un-stales: a TaskList read is the model paying
            // attention to its list.
            this.markTodosTouchedThisTurn();
            // Suppress the all-completed auto-clear for this turn (see
            // `maybeAutoSyncTodosOnTurnEnd` and the field declaration). The
            // user just explicitly asked "what tasks do I have?" — wiping
            // the list at turn end would defeat the whole rebuild.
            //
            // Gated on the live path only. On disk replay this branch is
            // re-running historical TaskList tool_results — `start()`'s
            // resume loop processes the whole transcript and then runs
            // the all-completed clear at line ~1622 deliberately. Setting
            // the flag here would survive into the first LIVE turn (no
            // `maybeAutoSyncTodosOnTurnEnd` runs during replay to clear
            // it), suppressing the legitimate auto-clear of a freshly
            // all-completed list — the exact bleed-across-replay hazard
            // the codebase already guards for `todosTouchedThisTurn`
            // (where it happens to be harmless because that flag isn't
            // consulted).
            if (!this.isReplayingTranscript) {
              this.todosRebuiltFromTaskListThisTurn = true;
            }
            continue;
          }

          const pending = this.pendingTaskCreates.get(toolUseId);
          if (!pending) continue;
          this.pendingTaskCreates.delete(toolUseId);
          if (raw.is_error) {
            // Remove the temp entry from the snapshot on error.
            if (this.latestTodosSnapshot) {
              this.latestTodosSnapshot = this.latestTodosSnapshot.filter(
                (t) => (t as Record<string, unknown>).id !== toolUseId,
              );
            }
            continue;
          }
          // Extract result text (string or [{type:"text",text:...}] array).
          let resultText = "";
          if (typeof raw.content === "string") {
            resultText = raw.content;
          } else if (Array.isArray(raw.content)) {
            for (const c of raw.content as Array<{ type?: string; text?: string }>) {
              if (c?.type === "text" && c.text) resultText += c.text;
            }
          }
          // The in-process TaskCreate tool returns a PLAIN STRING — the
          // shape is `"Task #N created successfully: <subject>"` — NOT
          // JSON. The prior implementation only handled `JSON.parse` →
          // `{task: {id: "N"}}` and silently fell through to the catch,
          // leaving the temp `tool_use_id` (e.g. `toolu_01H4...`) in the
          // snapshot. Every subsequent `TaskUpdate {taskId: "N"}` then
          // mismatched (snapshot had a temp id, model used the real
          // numeric id) and got dropped — producing the user-visible
          // "6 items, none ever marked completed" bug.
          //
          // We try the plain-string regex FIRST because that's the live
          // shape; the JSON fallback handles any future SDK / tool
          // variant that decides to return structured output instead.
          let realId: string | null = null;
          const match = /Task #(\S+)\s+created/i.exec(resultText);
          if (match && match[1]) {
            realId = match[1];
          } else {
            try {
              const payload = JSON.parse(resultText) as { task?: { id?: string } };
              if (typeof payload?.task?.id === "string" && payload.task.id) {
                realId = payload.task.id;
              }
            } catch {
              // Neither regex nor JSON matched — leave temp-id entry in
              // place. The user-facing failure is the same as before
              // (TaskUpdate won't find the item), but at least the
              // snapshot still shows the item exists.
            }
          }
          if (realId && this.latestTodosSnapshot) {
            const promotedId = realId;
            this.latestTodosSnapshot = this.latestTodosSnapshot.map((t) =>
              (t as Record<string, unknown>).id === toolUseId
                ? { ...(t as Record<string, unknown>), id: promotedId }
                : t,
            );
            // If the user had an override keyed by the temp tool_use_id
            // (rare — they'd have had to click before the tool_result
            // landed), migrate it to the real id so the override survives
            // the promotion.
            if (toolUseId in this.manualTodoOverrides) {
              const status = this.manualTodoOverrides[toolUseId];
              const next = { ...this.manualTodoOverrides };
              delete next[toolUseId];
              next[promotedId] = status;
              this.manualTodoOverrides = next;
              if (!this.isReplayingTranscript) {
                void mergeSessionState(this.cwd, this.id, {
                  manualTodoOverrides: this.manualTodoOverrides,
                }).catch(() => {});
              }
            }
          }
        }
      }
      return;
    }
    if (m.type !== "assistant") return;
    const content = m.message?.content;
    if (!Array.isArray(content)) return;
    const at =
      typeof event.at === "number" && Number.isFinite(event.at)
        ? event.at
        : Date.now();
    for (const block of content as Array<{ type?: string; id?: string; name?: string; input?: unknown }>) {
      if (block?.type !== "tool_use") continue;

      // Mid-turn staleness counting (closes the "no check while the model is
      // working" gap). Every non-todo tool_use is an action the model took
      // without touching the list; once it has taken
      // `TODOS_MIDTURN_TOOLUSE_THRESHOLD` of them with an OPEN list, queue a
      // one-shot mid-turn reminder so the nudge reaches the model BEFORE its
      // next tool call (the PreToolUse `additionalContext` channel drains it)
      // instead of waiting for the turn to end. Gates, all load-bearing:
      //   - Live only: replayed-transcript tool_uses must never fire reminders.
      //   - Open items only: an empty / all-completed list has nothing to
      //     remind about — exactly the "noise" the user flagged.
      //   - Once per turn: `firedMidTurnTodoReminderThisTurn` caps it so a
      //     50-tool-call turn doesn't inject every N calls.
      // Todo tools are excluded from the count — they reset it via
      // `markTodosTouchedThisTurn` in their own branches below.
      const isTodoTool =
        block.name === "TodoWrite" ||
        block.name === "TaskCreate" ||
        block.name === "TaskUpdate" ||
        block.name === "TaskList";
      if (
        !this.isReplayingTranscript &&
        !isTodoTool &&
        !this.firedMidTurnTodoReminderThisTurn
      ) {
        this.toolUsesSinceTodoTouch += 1;
        if (
          this.toolUsesSinceTodoTouch >= TODOS_MIDTURN_TOOLUSE_THRESHOLD &&
          Session.openTodoCount(this.latestTodosSnapshot) > 0
        ) {
          queueMidTurnReminder(
            this,
            "todos-stale-midturn",
            todosMidTurnReminderBody(this.latestTodosSnapshot ?? []),
          );
          this.firedMidTurnTodoReminderThisTurn = true;
        }
      }

      // Worktree detection that survives a disk rebuild. The live PreToolUse
      // hook (signal #2 in start()) flags the worktree as edits execute, but
      // that hook does NOT re-fire when a session is rebuilt from its JSONL on
      // a server restart — so a session still working inside a worktree would
      // silently lose its badge after a restart. The mutating-file tool_use
      // blocks ARE in the replayed transcript, and `captureSnapshotState` runs
      // from `broadcast()` on both the live and disk-replay paths, so re-run
      // the same `worktreeRootFromPath` heuristic here. Set-only by design,
      // mirroring the live hook: "agent returned to root" is detected by the
      // SDK's `CwdChanged` hook, which isn't replayed from disk. The value is
      // carried to late subscribers by the `lastCwdBroadcast` re-emit in
      // `subscribe()` (the buffered `cwd_changed` itself gets trimmed).
      if (
        block.name === "Edit" ||
        block.name === "Write" ||
        block.name === "MultiEdit" ||
        block.name === "NotebookEdit"
      ) {
        const inp =
          (block.input as { file_path?: unknown; notebook_path?: unknown } | null) ?? {};
        const target =
          typeof inp.file_path === "string"
            ? inp.file_path
            : typeof inp.notebook_path === "string"
            ? inp.notebook_path
            : null;
        if (target) {
          const wt = worktreeRootFromPath(target);
          if (wt) this.broadcastCwd(wt, "worktree");
        }
        continue;
      }

      // TodoWrite — full snapshot replacement (legacy; kept for backward compat).
      if (block.name === "TodoWrite") {
        const rawTodos = (block.input as { todos?: unknown } | null)?.todos;
        if (Array.isArray(rawTodos)) {
          // CC 2.1.336 — drop non-object items (`todos: [null, …]`) so a
          // malformed write can't crash `start()` on the next resume.
          const raw = objectTodoItems(rawTodos);
          if (at >= this.latestTodosSnapshotAt) {
            this.latestTodosSnapshot = raw;
            this.latestTodosSnapshotAt = at;
            // Clear manual overrides for any id the model just touched —
            // the model is asserting fresh state for these items, so the
            // user's prior overrides are stale. Ids absent from `raw` are
            // implicitly deleted by the model and survive as overrides
            // harmlessly (the snapshot doesn't contain them, so the
            // override is moot until the model re-emits the same id).
            for (const entry of raw) {
              const id = typeof entry.id === "string" ? entry.id : null;
              if (id) this.clearManualTodoOverrideFor(id);
            }
          }
        }
        // Feature 31 parity: rearm the stale-TodoWrite counter on any
        // TodoWrite tool_use, including disk-replayed ones — a replayed
        // historical write resetting 0 → 0 is harmless, and it keeps the
        // counter aligned with what the agent has actually done.
        this.turnsSinceTodoWrite = 0;
        // Turn-end + staleness bookkeeping: record that the agent touched the
        // list this turn, reset the untouched-turn and mid-turn counters, and
        // un-stale (model re-engaged). See `markTodosTouchedThisTurn`.
        this.markTodosTouchedThisTurn();
        continue;
      }

      // TaskCreate — add pending entry to snapshot (keyed by tool_use_id);
      // real id arrives via the matching tool_result.
      if (block.name === "TaskCreate" && typeof block.id === "string") {
        // Same cutoff the TodoWrite branch uses (~line 4226 below) — bounce
        // any pre-clear replay so a manual / staleness clear survives a
        // server restart for `TaskCreate`-built lists too (the preferred
        // task-tool path; `TodoWrite` is the legacy fallback). Without this
        // a fresh process would silently resurrect cleared items: the dedup
        // guards alone don't catch a pre-clear entry that hasn't been
        // observed yet.
        if (at < this.latestTodosSnapshotAt) continue;
        if (this.pendingTaskCreates.has(block.id)) continue; // dedup on replay
        // Also skip if already promoted (replayed tool_use after tool_result).
        if (this.latestTodosSnapshot?.some((t) => (t as Record<string, unknown>).id === block.id)) continue;
        const inp = (block.input as { subject?: unknown; activeForm?: unknown }) ?? {};
        const content2 = typeof inp.subject === "string" ? inp.subject : "";
        this.pendingTaskCreates.set(block.id, {
          content: content2,
          activeForm: typeof inp.activeForm === "string" ? inp.activeForm : undefined,
        });
        if (!this.latestTodosSnapshot) this.latestTodosSnapshot = [];
        this.latestTodosSnapshot = [
          ...this.latestTodosSnapshot,
          {
            id: block.id,
            content: content2,
            status: "pending",
            activeForm: typeof inp.activeForm === "string" ? inp.activeForm : undefined,
          },
        ];
        if (at >= this.latestTodosSnapshotAt) this.latestTodosSnapshotAt = at;
        // Mark the turn as having touched the to-do list (resets staleness
        // bookkeeping) — see TodoWrite branch above for the rationale.
        this.markTodosTouchedThisTurn();
        // Model created this item, so any pre-existing override keyed by
        // the same id is now stale (rare — the temp tool_use_id is fresh
        // per turn, but a user-typed id collision is possible).
        this.clearManualTodoOverrideFor(block.id);
        continue;
      }

      // TaskList — register the tool_use_id so the matching tool_result
      // (handled in the user-message branch above) can rebuild the
      // snapshot from the SDK's authoritative list. Self-healing path
      // after `clearTodos()` nulls the snapshot — without this, every
      // subsequent `TaskUpdate` is silently dropped by the gated branch
      // below and the rail stays at (0) forever even though the SDK store
      // still has live tasks. NOT bounced by `latestTodosSnapshotAt`:
      // a TaskList result that lands after a clear is exactly the
      // signal we want to honour (it's the SDK's source of truth, not
      // a pre-clear replay).
      if (block.name === "TaskList" && typeof block.id === "string") {
        this.pendingTaskLists.add(block.id);
        continue;
      }

      // TaskUpdate — apply status/subject changes in-place by taskId.
      if (block.name === "TaskUpdate" && this.latestTodosSnapshot) {
        const inp = (block.input as { taskId?: unknown; subject?: unknown; status?: unknown }) ?? {};
        const taskId = typeof inp.taskId === "string" ? inp.taskId : null;
        if (!taskId) continue;
        const status = typeof inp.status === "string" ? inp.status : null;
        if (status === "deleted") {
          this.latestTodosSnapshot = this.latestTodosSnapshot.filter(
            (t) => (t as Record<string, unknown>).id !== taskId,
          );
        } else {
          this.latestTodosSnapshot = this.latestTodosSnapshot.map((t) => {
            const entry = t as Record<string, unknown>;
            if (entry.id !== taskId) return t;
            const updated = { ...entry };
            if (status) updated.status = status;
            if (typeof inp.subject === "string" && inp.subject) updated.content = inp.subject;
            return updated;
          });
        }
        // Mark the turn as having touched the to-do list (resets staleness
        // bookkeeping) — see TodoWrite branch above for the rationale.
        this.markTodosTouchedThisTurn();
        // The model engaged with this specific id; drop any active user
        // override so the model's fresh assertion wins on the next replay.
        this.clearManualTodoOverrideFor(taskId);
        continue;
      }
    }
  }

  /**
   * In-memory accumulators for subagent (Task) state observed on the wire.
   * Task metadata is keyed by the SDK `task_id`; the inner conversation is
   * keyed by the parent Task `tool_use_id` (== the subagent messages'
   * `parent_tool_use_id`). Both are flushed to SQLite atomically on
   * `task_notification` (completion) by `persistTask`, then replayed via
   * `task_snapshot` in `subscribe()`. Purely live state — rebuilt from the
   * DB on the next session, never read back here.
   */
  private taskMetaById = new Map<string, TaskSnapshotEntry>();
  /** Last task event or subagent message (see `hasLiveBackgroundAgents`). */
  private lastTaskEventAt = 0;
  private subagentMsgsByToolUseId = new Map<string, Array<{ at?: number; message: unknown }>>();
  /** Cap inner-message retention per task so a marathon subagent can't bloat one row. */
  private static readonly MAX_INNER_MESSAGES = 500;
  /**
   * Throttle the live-persist path so a chatty subagent doesn't hammer SQLite.
   * Keyed by `taskId` → last persist timestamp; we only flush again when this
   * cadence has elapsed. Terminal events (`task_notification`) bypass the
   * throttle — they always persist the final state.
   */
  private taskPersistThrottleAt = new Map<string, number>();
  private static readonly TASK_PERSIST_THROTTLE_MS = 2_000;

  /**
   * Sniff subagent (Task) state out of the broadcast stream. Mirrors the
   * client reducer in `lib/client/use-session.ts` (task_started / task_progress
   * / task_updated / task_notification + `parent_tool_use_id` messages), but
   * its sole job is to persist that state on completion. Best-effort and
   * side-effect-free beyond the in-memory maps + the DB write it kicks off.
   */
  private captureTaskState(event: ServerEvent): void {
    if (event.type !== "sdk") return;
    const msg = event.message as {
      type?: string;
      subtype?: string;
      parent_tool_use_id?: string | null;
      task_id?: string;
      tool_use_id?: string;
      description?: string;
      task_type?: string;
      workflow_name?: string;
      summary?: string;
      status?: string;
      // `task_started`-level fields (SDK 0.3.238): a task can be registered
      // in the background from birth (e.g. a resumed subagent), in which
      // case there is no follow-up `task_updated` patch to catch it — see
      // the `task_started` case below. `spawn_depth` is likewise only ever
      // set once, at start.
      is_backgrounded?: boolean;
      spawn_depth?: number;
      // SDK 0.3.247 — housekeeping tasks the CLI doesn't surface as user
      // work (every skip_transcript task, plus auto-started live-update
      // watchers). Carried on task_started (seed) and task_notification
      // (late/authoritative update); NOT on task_updated.patch — the SDK
      // doesn't revise it there, only via a later background_tasks_changed
      // snapshot (handled client-side; the server has no equivalent
      // listener for that message today).
      ambient?: boolean;
      patch?: {
        status?: string;
        description?: string;
        error?: string;
        is_backgrounded?: boolean;
      };
      usage?: { total_tokens?: number; tool_uses?: number; duration_ms?: number };
      // SDK 0.3.257 — files an auto-backgrounded MCP tool call returned by
      // reference, on the terminal task_notification only.
      resource_links?: TaskResourceLink[];
      // SDK 0.3.273 / 0.3.337 — set only when a resumed process closed the
      // task (worker-restart orphan, or unfinished at resume); absent on an
      // ordinary completion, failure, or user-initiated stop.
      reason?: TaskEndReason;

      // CC 2.1.284 — the file the task's full output was written to (a
      // Monitor event's print, a background task's stdout).
      output_file?: string;
    };

    // Subagent inner message — accumulate the raw envelope under its parent
    // tool_use id so we can replay the conversation faithfully.
    const parent = msg.parent_tool_use_id ?? null;
    if (parent) {
      // A subagent's own messages are activity for the reaper's
      // background-agent keepalive (CC 2.1.319, `background-agent-keepalive.ts`).
      this.lastTaskEventAt = Date.now();
      const list = this.subagentMsgsByToolUseId.get(parent) ?? [];
      list.push({ at: event.at, message: event.message });
      if (list.length > Session.MAX_INNER_MESSAGES) {
        list.splice(0, list.length - Session.MAX_INNER_MESSAGES);
      }
      this.subagentMsgsByToolUseId.set(parent, list);
      // Flush partial inner-message state to SQLite (throttled). This is
      // what makes mid-run reloads survive a server restart / idle-reap:
      // the row gets the latest inner conversation snapshot every couple
      // of seconds while the subagent is alive, instead of only at
      // task_notification (completion).
      this.persistTaskForToolUse(parent, { throttle: true });
      return;
    }

    if (msg.type !== "system" || !msg.task_id) return;
    const taskId = msg.task_id;
    this.lastTaskEventAt = Date.now();
    switch (msg.subtype) {
      case "task_started": {
        const meta: TaskSnapshotEntry = {
          taskId,
          toolUseId: msg.tool_use_id,
          description: msg.description,
          taskType: msg.task_type,
          workflowName: msg.workflow_name,
          status: "running",
          // Seed from the start-of-life fields (SDK 0.3.238) rather than
          // waiting on a `task_updated` patch — a task backgrounded from
          // birth (e.g. a resumed subagent) never gets one, which used to
          // leave `isBackgrounded` unset and wrongly pin `hasActiveSubagents()`
          // / `countActiveBackgroundTasks()` on it forever.
          isBackgrounded: msg.is_backgrounded,
          spawnDepth: msg.spawn_depth,
          ambient: msg.ambient,
          innerMessages: [],
        };
        this.taskMetaById.set(taskId, meta);
        // Persist the row immediately so a reload during the very first
        // few seconds of a subagent run still finds metadata in the DB
        // (description, tool_use_id, status="running") — without this the
        // task_snapshot would be empty until the first throttle window
        // elapsed for inner messages, or until the terminal
        // task_notification. Unthrottled so the row exists from t=0.
        this.persistTask(meta);
        // A fresh running subagent is part of `getStatus()` now — the
        // outer parent turn can close (`result` fires) while this Task
        // is still alive, so we have to re-evaluate. See
        // `hasActiveSubagents()`. Re-entry through `broadcast()` is safe
        // because `captureTaskState()` ignores non-`sdk` events (the
        // `turn_status` short-circuits on its `event.type !== "sdk"`
        // guard at the top of this method).
        this.broadcastTurnStatusIfChanged();
        break;
      }
      case "task_progress": {
        const meta = this.taskMetaById.get(taskId);
        if (!meta) break;
        if (msg.description) meta.description = msg.description;
        if (msg.summary) meta.summary = msg.summary;
        if (msg.usage?.total_tokens != null) meta.totalTokens = msg.usage.total_tokens;
        if (msg.usage?.tool_uses != null) meta.toolUses = msg.usage.tool_uses;
        if (msg.usage?.duration_ms != null) meta.durationMs = msg.usage.duration_ms;
        // Periodic AI summary / counter update — flush the updated meta
        // and the latest inner-message accumulator to SQLite. Throttled
        // so a chatty subagent doesn't generate a write per progress
        // tick; the terminal task_notification path is unthrottled and
        // always writes the final state.
        this.persistTask(meta, { throttle: true });
        break;
      }
      case "task_updated": {
        const meta = this.taskMetaById.get(taskId);
        if (!meta) break;
        if (msg.patch?.status) meta.status = msg.patch.status;
        if (msg.patch?.description) meta.description = msg.patch.description;
        if (msg.patch?.error) meta.error = msg.patch.error;
        // Backgrounded tasks must be excluded from `hasActiveSubagents()` —
        // their fire-and-forget contract means a Task can be alive while
        // the session is genuinely idle (the parent already moved on).
        // Same re-entry note as `task_started`.
        if (msg.patch?.is_backgrounded != null) meta.isBackgrounded = msg.patch.is_backgrounded;
        // Persist immediately on state changes — a backgrounded / failed
        // task may not get another touch before the user reloads.
        this.persistTask(meta);
        this.broadcastTurnStatusIfChanged();
        break;
      }
      case "task_notification": {
        const meta = this.taskMetaById.get(taskId) ?? {
          taskId,
          status: msg.status ?? "completed",
          innerMessages: [],
        };
        if (msg.status) meta.status = msg.status;
        if (msg.summary) meta.summary = msg.summary;
        if (msg.usage?.total_tokens != null) meta.totalTokens = msg.usage.total_tokens;
        if (msg.usage?.tool_uses != null) meta.toolUses = msg.usage.tool_uses;
        if (msg.usage?.duration_ms != null) meta.durationMs = msg.usage.duration_ms;
        if (msg.ambient != null) meta.ambient = msg.ambient;
        // SDK 0.3.257 — files an auto-backgrounded MCP tool call returned by
        // reference, joined to this notification via tool_use_id.
        if (msg.resource_links != null) meta.resourceLinks = msg.resource_links;
        // SDK 0.3.273 — worker-restart orphan cause, surfaced verbatim.
        if (msg.reason != null) meta.reason = msg.reason;
        // SDK 0.3.337 — an `unfinished_at_resume` close has no preceding
        // task_started, so the notification is the only source of the type.
        if (msg.task_type != null && meta.taskType == null) meta.taskType = msg.task_type;
        // CC 2.1.284 — path to what this task/Monitor printed.
        if (msg.output_file != null) meta.outputFile = msg.output_file;
        this.taskMetaById.set(taskId, meta);
        this.persistTask(meta);
        // Terminal subagent event — if this was the last non-backgrounded
        // task running after the parent already closed, `getStatus()`
        // flips back to "idle" here. Without this broadcast the status
        // dot and StatusLine would stay stuck on "running".
        this.broadcastTurnStatusIfChanged();
        break;
      }
      default:
        break;
    }
  }

  /**
   * Snapshot the task (meta + captured inner conversation) into SQLite.
   *
   * `throttle: true` skips the write if `TASK_PERSIST_THROTTLE_MS` hasn't
   * elapsed since the last persist for this taskId — used on the hot path
   * (each inner subagent message, each `task_progress`) so we don't
   * generate one DB write per token. Unthrottled callers (`task_started`,
   * `task_updated`, `task_notification`) always write — those are state
   * transitions whose ordering matters more than write volume.
   */
  private persistTask(meta: TaskSnapshotEntry, opts?: { throttle?: boolean }): void {
    if (opts?.throttle) {
      const last = this.taskPersistThrottleAt.get(meta.taskId) ?? 0;
      const now = Date.now();
      if (now - last < Session.TASK_PERSIST_THROTTLE_MS) return;
      this.taskPersistThrottleAt.set(meta.taskId, now);
    } else {
      // Reset the throttle window on unthrottled writes too, so a flurry
      // of throttled calls right after a state transition doesn't
      // immediately fire a redundant second write.
      this.taskPersistThrottleAt.set(meta.taskId, Date.now());
    }
    const inner = meta.toolUseId
      ? this.subagentMsgsByToolUseId.get(meta.toolUseId) ?? []
      : [];
    const entry: TaskSnapshotEntry = { ...meta, innerMessages: inner };
    void saveSessionTask(this.cwd, this.id, entry).catch(() => {
      // best-effort — a failed persist just means this task won't survive a
      // disk-rebuild; never disrupt the session over it.
    });
  }

  /**
   * Sibling to `persistTask` keyed on the parent `tool_use_id` instead of
   * the SDK task id. Used from the subagent-inner-message hot path, where
   * we only have the `parent_tool_use_id` from the envelope. Resolves to
   * the matching `taskMetaById` entry and delegates; no-ops if we haven't
   * seen `task_started` yet for that tool_use (which would mean the
   * envelope ordering put inner messages before the task header — rare,
   * but the next inner message or `task_started` will catch up).
   */
  private persistTaskForToolUse(toolUseId: string, opts?: { throttle?: boolean }): void {
    for (const meta of this.taskMetaById.values()) {
      if (meta.toolUseId !== toolUseId) continue;
      this.persistTask(meta, opts);
      return;
    }
  }

  /**
   * Best-effort replay of persisted subagent (Task) state to a freshly
   * attached subscriber. Mirrors `sendFreshTitle` — fired async from
   * `subscribe()` so the synchronous buffer replay isn't blocked on a DB
   * read. The client merges idempotently and prefers anything already
   * restored from the buffer, so this only repaints sessions rebuilt from
   * disk (idle-reaped / server-restarted) where the live data was lost.
   */
  private async sendTaskSnapshot(fn: Subscriber): Promise<void> {
    try {
      const tasks = await listSessionTasks(this.cwd, this.id);
      if (tasks.length === 0) return;
      if (!this.subscribers.has(fn)) return; // unsubscribed during the await
      fn({ type: "task_snapshot", tasks });
    } catch {
      // non-fatal — task counters/transcripts simply stay blank on this load
    }
  }

  private async consume(): Promise<void> {
    if (!this.query) return;
    // Track whether the SDK ever emitted a `result` message during this
    // iterator's lifetime, and whether we already broadcast an `error`
    // from the catch. Both feed the synthetic-idle decision in `finally`:
    // we only want to invent a `session_idle` notification when the
    // iterator ended WITHOUT a real terminal event AND without us already
    // having surfaced an error (which would double-notify). See
    // docs/notifications.md §10.2.B.
    let sawResult = false;
    let sawError = false;
    try {
      for await (const raw of this.query as AsyncIterable<SDKMessage>) {
        // CC 2.1.332 — "Added a notice in VS Code and Desktop's Code tab when
        // a resumed session's earlier messages weren't loaded". This session
        // already shows that line above the history (`resumeGap`), so drop
        // the engine's copy instead of showing it twice.
        if (this.resumeGap && isEngineResumeGapNotice(raw)) continue;
        // CC 2.1.323 — mark results of calls the user denied as
        // `user-rejected` (the engine stamps a host deny `permission-rule`).
        const message = stampUserRejectedToolResults(raw, this.userRejectedToolUseIds);
        this.broadcast({ type: "sdk", message });
        // Auto-recover from the thinking-block replay 400. The SDK surfaces it
        // as a synthetic assistant "API Error: …" message (not a thrown
        // error), then ends the turn — leaving the poisoned turn as the
        // conversation tail so every future prompt re-fails. Detect it here
        // and schedule an in-place rewind+retry; the guard inside makes it
        // fire at most once per query lifetime.
        if (thinkingReplayErrorFrom(message)) {
          this.scheduleThinkingReplayRecovery();
        }
        // Count consecutive Opus overloads. After a small streak we surface a
        // one-shot banner asking the user to manually `/model` to Sonnet —
        // complementing the SDK's automatic fallback (Options.fallbackModel),
        // which swaps silently and only on configured sessions.
        this.noteOverloadObservation(isOverloadSignal(message));
        // Long-context credits-required nudge (Claude Code TUI parity). Only
        // fires when this session has the 1M-context beta enabled AND the SDK
        // tagged the assistant message `billing_error`. Out-of-credits on a
        // standard-context session is already covered by the existing
        // rate-limit `overageDisabledReason` copy in SystemPill, so the
        // 1M-only gate keeps the two paths from doubling up.
        this.noteLongContextCreditsObservation(isBillingErrorSignal(message));
        // Authentication-failed nudge. Fires once per session when the SDK
        // surfaces an `authentication_failed` structured tag or a synthetic
        // "API Error: 401 / Failed to authenticate" assistant body — the
        // banner links to the accounts section so the user can swap their
        // credential without leaving the chat.
        this.noteAuthFailedObservation(isAuthFailedSignal(message), isOAuthRevokedSignal(message));
        // Account-switcher auto-rotate. Fire-and-forget — the rotation
        // is a global-state side-effect, not blocking on the consumer
        // iterator. See `noteAccountAutoRotateObservation` for the
        // detection rules + once-per-session guard.
        void this.noteAccountAutoRotateObservation(message);
        // Side-effect: keep the per-session ScheduledLoops map in sync with
        // any cron/wake-up tool_use + tool_result blocks observed on the
        // wire. Mirror of the client-side reducer in `lib/client/use-session.ts` —
        // duplicated rather than shared because the client and server
        // observe different events (SSE vs raw SDK).
        this.trackScheduledLoops(message);
        // B2.3: track every file the model has Read this session, and re-seed
        // the SDK's readFileState cache after each `compact_boundary` so a
        // subsequent Edit doesn't fail "file not read yet" just because
        // compaction stripped the prior Read tool_use from the conversation.
        // Path extraction lives in `lib/shared/read-tool-paths.ts` (unit-tested);
        // the re-seed is fire-and-forget so it never blocks the iterator.
        for (const p of extractReadPaths(message)) this.recentReadPaths.add(p);
        const sysMsg = message as { type?: string; subtype?: string; content?: string };
        if (sysMsg.type === "system" && sysMsg.subtype === "compact_boundary") {
          void this.reseedReadPathsAfterCompact();
        }
        // Detect `/model <id>` slash-command outputs so `this.model` stays in
        // sync when the user switches via the chat command rather than the
        // picker. The SDK emits a `system/local_command_output` with content
        // "Set model to <id>" (the same text echoed to the TUI's stdout); we
        // parse the model id from it and mirror the change into our state.
        // The broadcast carries `source: "chat_command"` so the client can
        // show the "Your pick becomes the default for new sessions" notice.
        if (sysMsg.type === "system" && sysMsg.subtype === "local_command_output") {
          const localCmdContent = (message as { content?: string }).content ?? "";
          const modelMatch = /^set\s+model\s+to\s+(\S+)/i.exec(localCmdContent);
          if (modelMatch) {
            const newModel = modelMatch[1];
            if (newModel !== this.model) {
              this.model = newModel;
              // CC 2.1.299 parity — this switch bypasses setModel(), so run
              // the same auto-mode capability check here (see
              // `leaveAutoIfModelUnsupported`).
              const autoModeOffFor = await this.leaveAutoIfModelUnsupported(newModel);
              this.broadcast({
                type: "model_changed",
                model: newModel,
                source: "chat_command",
                ...(autoModeOffFor ? { autoModeOffFor } : {}),
              });
              try {
                await upsertSession({ id: this.id, cwd: this.cwd, model: newModel, title: this.title });
              } catch {
                // Non-fatal: the broadcast already updated the client.
              }
              // Sticky model — same write the picker's setModel() does, so
              // `/model X` in chat also makes X the default for future new
              // sessions. The chat-command path bypasses setModel() entirely,
              // so we mirror the persistence here.
              await this.persistModelToUserSettings(newModel);
            }
          }
        }
        // Bump the sessions index on each completed turn so list views can
        // sort newest-active first. `result` is the SDK's per-turn done
        // marker — independent of subagent activity.
        if ((message as { type?: string }).type === "result") {
          sawResult = true;
          this.turnInFlight = false;
          this.broadcastTurnStatusIfChanged();
          // CC 2.1.309 — the turn's JSONL now exists; land a rename that
          // couldn't reach it earlier.
          void this.flushPendingTitleMirror();
          // CC 2.1.273/2.1.288 — turn boundary is our mid-session poll point:
          // re-check MCP status so a server that dropped or now needs more
          // OAuth scope during the turn surfaces a notice (throttled inside).
          void this.recheckMcpStatusMidSession();
          // Fold the result's running cost/usage totals into the durable
          // per-session accumulator, persist, and broadcast the fresh
          // `usage_snapshot` (see foldResultIntoSessionUsage for semantics).
          this.foldUsageFromResult(message);
          // `queued_turn_count` (SDK 0.3.243) — sends still pending in the
          // SDK's own command queue. Absent on fatal startup results and on
          // surfaces without a queue; treat absent as 0 so a stale count
          // can't outlive the turn that reported it. Only re-broadcast on a
          // change: a result lands on every turn and the strip doesn't need
          // an identical snapshot each time.
          const reported = (message as { queued_turn_count?: unknown })
            .queued_turn_count;
          const nextQueuedTurns =
            typeof reported === "number" && Number.isFinite(reported) && reported > 0
              ? Math.floor(reported)
              : 0;
          if (nextQueuedTurns !== this.sdkQueuedTurns) {
            this.sdkQueuedTurns = nextQueuedTurns;
            this.broadcastQueue();
          }
          // Feature 39 parity: if a plan was accepted earlier this run, this
          // is the first turn boundary AFTER its execution finished. Queue
          // the verify-plan nudge so it rides the next real user turn's
          // `takePendingReminders` drain; clearing the flag here keeps it
          // fire-once per accepted plan (a follow-up plan re-arms it via
          // the same `resolvePlan` accept branch).
          if (this.planAwaitingVerify) {
            this.planAwaitingVerify = false;
            queueReminder(this, "verify-plan", verifyPlanReminderBody());
          }
          // A successful turn clears the consecutive thinking-replay recovery
          // budget, so a later, unrelated 400 can still auto-recover even after
          // earlier recoveries this session. Only `subtype: "success"` resets —
          // a poisoned turn never produces one — so a tight recover→re-poison
          // loop (no success between) still trips the cap. Dynamic import keeps
          // the session ⇄ session-manager cycle out of the static graph.
          if ((message as { subtype?: string }).subtype === "success") {
            // CC 2.1.318 parity — an API-error turn ALSO ends with
            // `subtype: "success"` (with `is_error: true`), including the
            // thinking-replay 400 itself; counting that as a clean turn reset
            // the 3-attempt recovery cap on every poisoned turn.
            if ((message as { is_error?: boolean }).is_error !== true) {
              void import("./session-manager").then(({ sessionManager }) =>
                sessionManager.noteThinkingRecoverySuccess(this.id),
              );
            }
            // A clean turn clears the consecutive-overload streak so a later,
            // unrelated 529 doesn't ride a stale count into the nudge. The
            // nudge itself is fire-once per session lifetime regardless.
            this.opusOverloadStreak = 0;
            // Fetch structured plan-level usage (subscription type + rate-limit
            // window utilization) and broadcast as a `plan_usage` event so the
            // CostOverlay can show utilization alongside cost. Fire-and-forget,
            // error-swallowed: the API is experimental and may change shape in
            // any SDK release — a failure here is always non-fatal.
            void (async () => {
              if (!this.query) return;
              let usageData: SDKControlGetUsageResponse;
              try {
                // SDK 0.3.261: `skipBehaviors` skips the local-transcript
                // scan that fills the response's `behaviors` section (it
                // comes back null) — Claudius only ever reads `rate_limits`
                // below, never `behaviors`, so this is a pure latency win
                // with no shape change on our side.
                // eslint-disable-next-line @typescript-eslint/no-explicit-any
                usageData = await (this.query as any).usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({
                  skipBehaviors: true,
                });
              } catch {
                // Experimental API unavailable, changed shape, or rate-limited.
                // CC parity 2.1.208: tell the client explicitly so CostOverlay
                // can flag its last-known plan-usage data as stale, instead of
                // inferring staleness from elapsed time (which would falsely
                // trip on any turn that simply runs long — see
                // PlanUsageUnavailableEvent's doc comment).
                const unavailableEvent: PlanUsageUnavailableEvent = { type: "plan_usage_unavailable" };
                this.broadcast(unavailableEvent);
                return;
              }
              const rl = usageData.rate_limits;
              // CC parity 2.1.251: `rate_limits.spend_limit` isn't in the
              // SDK's published response type yet (verified against the
              // latest `@anthropic-ai/claude-agent-sdk` `.d.ts` at review
              // time) — read it defensively via a cast so this activates
              // the day the field ships without a Claudius code change, and
              // is a no-op (spendLimit stays undefined) until then. The
              // field names are our best-effort guess at the eventual
              // shape, mirroring the sibling `extra_usage` object's
              // `{limit,used,utilization}` pattern — see the doc comment on
              // `PlanUsageEvent.rateLimits.spendLimit` in lib/shared/events.ts.
              const spendLimitRaw = (
                rl as unknown as {
                  spend_limit?: {
                    limit_usd?: number | null;
                    used_usd?: number | null;
                    utilization?: number | null;
                    currency?: string | null;
                  } | null;
                } | null
              )?.spend_limit;
              const planUsageEvent: PlanUsageEvent = {
                type: "plan_usage",
                subscriptionType: usageData.subscription_type,
                rateLimitsAvailable: usageData.rate_limits_available,
                rateLimits: rl
                  ? {
                      fiveHour: rl.five_hour
                        ? { utilization: rl.five_hour.utilization, ...preciseField(rl.five_hour), resetsAt: rl.five_hour.resets_at }
                        : rl.five_hour,
                      sevenDay: rl.seven_day
                        ? { utilization: rl.seven_day.utilization, ...preciseField(rl.seven_day), resetsAt: rl.seven_day.resets_at }
                        : rl.seven_day,
                      sevenDayOauthApps: rl.seven_day_oauth_apps
                        ? { utilization: rl.seven_day_oauth_apps.utilization, ...preciseField(rl.seven_day_oauth_apps), resetsAt: rl.seven_day_oauth_apps.resets_at }
                        : rl.seven_day_oauth_apps,
                      sevenDayOpus: rl.seven_day_opus
                        ? { utilization: rl.seven_day_opus.utilization, ...preciseField(rl.seven_day_opus), resetsAt: rl.seven_day_opus.resets_at }
                        : rl.seven_day_opus,
                      sevenDaySonnet: rl.seven_day_sonnet
                        ? { utilization: rl.seven_day_sonnet.utilization, ...preciseField(rl.seven_day_sonnet), resetsAt: rl.seven_day_sonnet.resets_at }
                        : rl.seven_day_sonnet,
                    }
                  : null,
                // SDK 0.3.190 — per-model weekly windows; additive, only present
                // when the server emits them for the overage-included-models allowlist.
                ...(rl?.model_scoped
                  ? {
                      modelScoped: rl.model_scoped.map((ms) => ({
                        displayName: ms.display_name,
                        utilization: ms.utilization,
                        ...preciseField(ms),
                        resetsAt: ms.resets_at,
                      })),
                    }
                  : {}),
                // CC parity 2.1.251 — gateway spend limit; a sibling of
                // `rateLimits`/`modelScoped`, not nested inside `rateLimits`
                // (see the doc comment on PlanUsageEvent.spendLimit).
                ...(spendLimitRaw
                  ? {
                      spendLimit: {
                        limitUsd: spendLimitRaw.limit_usd ?? null,
                        usedUsd: spendLimitRaw.used_usd ?? null,
                        utilization: spendLimitRaw.utilization ?? null,
                        currency: spendLimitRaw.currency ?? null,
                      },
                    }
                  : {}),
                // CC parity 2.1.236 — usage-credits ("extra usage") spend. A
                // typed field on `rate_limits` (unlike the speculative
                // spend_limit above), normalized by the shared helper.
                ...((): { extraUsage?: ExtraUsage } => {
                  const eu = normalizeExtraUsage(rl?.extra_usage);
                  return eu ? { extraUsage: eu } : {};
                })(),
                // CC parity 2.1.208: a fresh successful fetch always implies
                // "not stale" — the client clears any earlier staleness flag
                // when it receives this event (see use-session.ts).
                fetchedAt: Date.now(),
              };
              this.broadcast(planUsageEvent);
            })();
            // Turn-end to-do synchronization (Claudius-specific, not CLI
            // parity). Two tiers, both gated on `subtype: "success"` so an
            // errored / aborted turn — where we have no reason to believe
            // the model finished anything cleanly — never trips either:
            //
            //   1. ALL-COMPLETED auto-clear: if the snapshot has items and
            //      every one is `status === "completed"`, drop the list
            //      via `clearTodos("completed")`. Honest — only the model
            //      can produce a "completed" status, so we're not
            //      fabricating completion, just expiring a list the agent
            //      itself declared done.
            //
            //   2. PER-TURN AWARENESS: if the snapshot has open items,
            //      queue a one-shot `todos-current` reminder for the next
            //      user turn dumping the live list as context. Fires every
            //      turn (no cadence) so the model is reasoning over the
            //      live state instead of a snapshot it captured several
            //      turns ago. We deliberately don't auto-delete stale
            //      items: only the model can decide whether an unfinished
            //      todo is abandoned or paused, and a silent drop on every
            //      turn would shred long-running plans the user still
            //      expects to see (the user has manual per-item controls
            //      for that case — see `updateTodoItem`).
            //
            // The call moved to the queue-drain block below — we need its
            // promise to chain `flushQueueIfIdle` after the `todos-current`
            // reminder lands so a drained queued turn picks it up.
          }
          // Turn boundary — release the per-turn overload dedupe so the next
          // turn's first 529 signal can bump the streak again. Cleared on
          // every result (success or error) since both end the turn.
          this.opusOverloadCountedThisTurn = false;
          void touchSession(this.cwd, this.id).catch(() => {
            // index update is non-critical; never crash consume() over it
          });
          // Occasionally nudge for feedback (CLI-style survey). Fire-and-
          // forget so the settings read never blocks the turn loop.
          void this.maybeOfferFeedbackSurvey(message);
          this.noteSignInEnding(message);
          // Drain one queued message into a fresh turn — but ONLY on
          // `subtype === "success"`. Interrupts and errored turns drop into
          // the parent `if (type === "result")` block above so `turnInFlight`
          // clears, but we deliberately don't auto-fire the next item in
          // those cases: the user (or the SDK error path) just signaled
          // stop, queueing the next message would feel like the agent
          // ignored them.
          //
          // Ordering matters: `maybeAutoSyncTodosOnTurnEnd()` above is async
          // and may queue a `todos-current` reminder for the next turn. If
          // we fire the drain before it lands, that reminder misses the
          // drained turn's `takePendingReminders()` and waits another turn.
          // The reminder-staging blocks earlier (date-change, plan-verify)
          // were already sync, so they're safe; the todos one needs the
          // chained-then below.
          if ((message as { subtype?: string }).subtype === "success") {
            const todosSettled = this.maybeAutoSyncTodosOnTurnEnd().catch(
              () => {},
            );
            void todosSettled.then(() =>
              this.drainQueueAfterSuccess().catch(() => {
                // drain failures are non-fatal; the next idle transition
                // will retry.
              }),
            );
          }
        }
      }
    } catch (err) {
      // Distinguish a reaper-initiated abort from any other failure. When
      // the SessionManager's idle reaper fires `session.end()`, it calls
      // `abortController.abort()`, which makes the SDK's iterator throw
      // "Claude Code process aborted by user" — but the user wasn't doing
      // anything; they were AWAY, that's why the reaper fired. Surfacing
      // that as a `session_error` notification gives the user a phantom
      // "something broke" alert when they come back. Skip the broadcast
      // entirely in that case so the bus never sees an error event.
      //
      // The user-initiated stop path goes through `query.interrupt()`
      // (not abortController), so `signal.aborted` stays false and the
      // broadcast still fires — picked up by the bus, then auto-read on
      // arrival by the NotificationsProvider gate (same-session-visible
      // mirrors `useNotifications.notify`'s OS-popup suppression).
      if (!this.abortController.signal.aborted) {
        const message = err instanceof Error ? err.message : String(err);
        // CC 2.1.311 — the iterator threw, so the SDK process is gone
        // (`done` is set in `finally`). Flag it so the client says how to
        // resume (send a message → `restartIfDead`) instead of leaving a raw
        // "process exited" line with no way forward.
        this.broadcast({ type: "error", message, sessionEnded: true });
        sawError = true;
        // A thrown 529 lands here when the SDK iterator gives up (not as a
        // synthetic API-error assistant message). Feed it through the same
        // overload counter so a catch-block path still trips the nudge.
        this.noteOverloadObservation(isOverloadErrorText(message));
        // A thrown 401 can also land in this catch when the SDK aborts the
        // iterator on a hard auth failure (no synthetic assistant message
        // emitted). Feed the thrown message through the same auth detector
        // so the nudge still fires on this path. Mirrors the overload
        // catch-block hook one line above.
        this.noteAuthFailedObservation(isAuthFailedErrorText(message), isOAuthRevokedText(message));
      }
    } finally {
      this.done = true;
      // Defensive: if the SDK iterator returned without ever emitting a
      // `result` (crash / abort), the turn would otherwise look forever
      // "running" to the tabs strip. Drain pending agent-decision maps
      // BEFORE flipping `turnInFlight` so `getStatus()`'s pending-map
      // checks don't keep the session stuck in "running" even after the
      // iterator has clearly ended. Without this drain, a permission /
      // ask-user / plan-mode request whose abort listener didn't fire
      // (the per-tool `ctx.signal` cascade is owned by the SDK and isn't
      // guaranteed to propagate to every listener on every exit path)
      // would leave a phantom entry, getStatus() would still return
      // "running", broadcastTurnStatusIfChanged would dedupe-and-skip,
      // and the session would be silently stuck — exactly the failure
      // mode documented in docs/notifications.md §10.2.A.
      this.drainPendingDecisions("Aborted");
      this.turnInFlight = false;
      this.broadcastTurnStatusIfChanged();

      // Synthetic session_idle for the §10.2.B case: the SDK iterator ended
      // cleanly without ever emitting a terminal `result` message, the user
      // didn't stop or reap the session (signal not aborted), and we didn't
      // already broadcast an error (which would map to session_error). In
      // that gap, neither path fires a notification — the status flips, but
      // the user gets nothing. Route a synthetic `sdk` result event through
      // the bus's public API so it picks up every downstream gate (master
      // switch, kind enablement, per-session mute, background suppression,
      // and crucially the `lastUserInputAt` gate — which still suppresses
      // for resumed / replayed sessions where the user never typed in this
      // process). The event never reaches subscribers or the replay buffer:
      // calling the bus directly keeps disk/buffer parity intact.
      if (
        !sawResult &&
        !sawError &&
        !this.abortController.signal.aborted
      ) {
        void notificationBus.recordSessionEvent(
          this.cwd,
          this.id,
          {
            type: "sdk",
            message: { type: "result" } as unknown as SDKMessage,
          },
          {
            hasSubscribers: this.subscribers.size > 0,
            sessionTitle: this.title?.trim() || this.id.slice(0, 8),
          },
        );
      }
    }
  }
}
