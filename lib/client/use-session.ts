"use client";

import { nonExecutionKindOf, USER_REJECTED_KIND } from "@/lib/shared/user-rejected-stamp";
import type { WebFetchStatus } from "@/lib/shared/web-fetch-outcome";
import { evictSupersededFromRecord, evictSupersededMessages, supersededUuidsOf } from "@/lib/client/evict-superseded";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { sessionStartConnectionLost, sessionStartHttpError } from "@/lib/shared/session-start-error";
import { parseOpenElsewhere, type OpenElsewhereInfo } from "@/lib/shared/open-elsewhere";
import {
  BOOT_FORCE_KEY,
  clearBootAttemptFor,
  consumeForcedResume,
  markBootAttempt,
  scopeSkippedBoot,
  shouldSkipResume,
  type SkippedBoot,
} from "@/lib/client/boot-guard";
import { usePathname } from "next/navigation";
import { navIntentSeq } from "./nav-intent";
import { openTabsUrl, type ChatContextRef } from "./open-tabs-scope";
import type { PermissionMode, SDKStartupFailureReason } from "@anthropic-ai/claude-agent-sdk";
import type {
  AuthFailedNudgeEvent,
  CreateSessionRequest,
  PermissionDecision,
  PermissionRequestEvent,
  AskUserQuestionEvent,
  McpElicitationRequestEvent,
  ElicitationDecision,
  AskAnswer,
  FeedbackSurveyEvent,
  LongContextCreditsNudgeEvent,
  OpusOverloadNudgeEvent,
  PlanDecision,
  ServerEvent,
  SessionOwner,
  SessionReadyEvent,
  TaskEndReason,
  TaskResourceLink,
  TaskSnapshotEntry,
  TokenExpiringNudgeEvent,
} from "@/lib/shared/events";
import type { Tip } from "@/lib/shared/tips";
import type { ApiRetryState } from "@/lib/client/api-retry";
import { costFromTokens } from "@/lib/shared/cost-pricing";
import { promptCacheTouchAt, promptCacheTtlFromUsage, type PromptCacheTtl } from "@/lib/shared/prompt-cache";
import {
  isForkedCopy,
  readCronMaxAgeMs,
  readCronNextFireAt,
  readCronRecurring,
  readEndedLoopWakeup,
} from "@/lib/shared/session-loops";
import {
  OPUS48_FAST_DEPRECATION_KEY,
  effectiveFastMode,
  isFastModeCreditsRejectedNotice,
  notificationColor,
  opus48FastDeprecationText,
} from "@/lib/shared/fast-mode";
import { classifyInformationalLevel } from "@/lib/shared/system-informational";
import { describeInvalidConfigFile } from "@/lib/shared/invalid-config-file";
import { describeSessionWritesLost } from "@/lib/shared/session-writes-lost";
import { parseInitSystemMessage } from "@/lib/shared/parse-init";
import { hookEventGetsDurablePill } from "@/lib/shared/hook-events";
import { commandNamesFromChanged } from "@/lib/shared/slash-commands";
import { clearPendingMessages } from "./clear-pending";
import { ADVISOR_ACTIVE_SENTINEL, prettyModelName } from "@/lib/shared/advisor";
import {
  isCreditsExhaustedText,
  isSyntheticApiMessage,
  matchesUsageLimitPrefix,
  modelRequiringCreditsFromText,
} from "@/lib/shared/rate-limit-prefixes";
import {
  isCompactSummaryContent,
  isImageResizeNoteContent,
  isLocalCommandCaveatContent,
  isSdkInternalEnvelope,
  isSdkSlashUserMessage,
  isSuppressedSystemEvent,
  isSyntheticTaskNotification,
  parseSyntheticCliWrapper,
} from "./sdk-message-filters";
import { taskNotificationNotice } from "./task-notification-notice";
import type { SpinnerVerbs } from "@/lib/shared/spinner-verbs";
import { splitLeadingSystemReminders, stripGoalReminder } from "@/lib/shared/user-prompt";
import { stripPastedContentTags } from "@/lib/shared/large-paste";
import { parseWorkflowMeta } from "@/lib/shared/workflow-meta";
import { dropPrompt, enqueuePrompt, mergeServerPrompts } from "./prompt-queue";
import { parseTaskListResult } from "@/lib/shared/parse-tasklist-result";
import { newTabId } from "@/lib/client/tab-id";
import { addCwdMarker, type CwdMarker } from "@/lib/client/link-cwd";
import {
  dropProvisionalForToolUse,
  findToolUseBlock,
  isBackgroundedToolUse,
  reconcileTasksOnToolResult,
  seedTaskStatus,
  setTaskModelForToolUse,
  shouldRecoverOrphanTask,
  upsertProvisionalTask,
} from "./task-status";
import { applyThinkingTokensEstimate, clearStreaming, sweepToolHistoryDone } from "./idle-reconcile";
import type {
  AgentTodo,
  AttachedImage,
  BackgroundBash,
  ChatActions,
  SendResult,
  ChatState,
  DisplayBlock,
  DisplayMessage,
  GoalState,
  PendingPlan,
  PlanRateLimits,
  QueuedMessage,
  RecentEdit,
  ScheduledLoop,
  SessionInfo,
  SessionUsage,
  StreamStatus,
  SystemEntry,
  TaskInfo,
  TaskStatus,
  ToolHistoryEntry,
  ToolProgressInfo,
} from "./types";
import { appendCoalescedSystemEntry } from "./system-entries";
import { describeAutoCompactFailure, isAutoCompactFailure } from "@/lib/shared/compaction-stall";
import { readSearchFound, type SearchFound } from "@/lib/shared/search-found";
import { objectTodoItems } from "@/lib/shared/todo-snapshot";
import { trailingBubbleUuid } from "@/lib/shared/forkable-uuid";
import {
  NO_EFFORT_WAIT,
  effortApplied,
  effortPicked,
  effortRequestStarted,
  type EffortWaitState,
} from "@/lib/shared/effort-wait-note";
import { isScheduleWakeupStop, markWakeupsStopped } from "@/lib/shared/stop-self-paced-loop";
import {
  STREAM_BADGE_AFTER_MS,
  shouldRebuildTranscript,
  streamRecoveryDelayMs,
} from "./stream-recovery";
import { stripSubagentHandBackFrame } from "@/lib/shared/subagent-handback";
import { isSessionUrlPath } from "@/lib/shared/chat-window-path";
import { coerceToolInput } from "@/lib/shared/tool-input";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";

type SDKContentBlock =
  | { type: "text"; text: string }
  | { type: "thinking"; thinking: string }
  | { type: "redacted_thinking"; data?: string }
  | { type: "tool_use"; id: string; name: string; input: Record<string, unknown> }
  | {
      type: "tool_result";
      tool_use_id: string;
      content: string | Array<{ type: string; text?: string }>;
      is_error?: boolean;
    }
  | { type: string; [k: string]: unknown };

// Legacy sessionStorage key prefix from the pre-server-queue era. On mount,
// `bindToSession` drains any leftover entries by POSTing them through the
// normal /input endpoint (which routes them into the new server-side queue),
// then deletes the key. Kept exposed so that one-shot migration can find it.
const LEGACY_QUEUE_STORAGE_PREFIX = "claudius.queue.";

// SDK 0.3.281 `SDKConversationResetMessage.trigger`. Human copy for the
// `conversation_reset` divider's `detail` line — see the `msg.type ===
// "conversation_reset"` branch below. An absent or unrecognized value falls
// back to "reason unspecified" at the call site, per the SDK's own guidance
// to treat those the same as a known-but-unspecified reset.
const CONVERSATION_RESET_TRIGGER_LABEL: Record<string, string> = {
  clear: "via /clear",
  plan_mode_exit: "left plan mode with context cleared",
  fresh_session: "fresh session started to implement the approved plan",
  onboarding: "onboarding re-run",
};

/**
 * One-shot upgrade path: drain any queued messages that the previous
 * (sessionStorage-backed) client wrote for this session into the new
 * server-side queue, then delete the key so we never re-drain it. Runs at
 * most once per session per tab. Best-effort — a malformed JSON or a network
 * failure silently drops the stash (it's salvage, not user-typed-just-now
 * content). New users with no leftover data hit a cheap negative-cache lookup
 * and return immediately.
 */
type LegacyQueuedShape = {
  text?: string;
  images?: Array<{ data: string; mediaType: string; ordinal?: number }>;
  slash?: boolean;
  fromSuggestion?: boolean;
  fromGoal?: boolean;
};

async function migrateLegacySessionStorageQueue(sessionId: string): Promise<void> {
  if (typeof window === "undefined") return;
  const key = `${LEGACY_QUEUE_STORAGE_PREFIX}${sessionId}`;
  let raw: string | null;
  try {
    raw = window.sessionStorage.getItem(key);
  } catch {
    return;
  }
  if (!raw) return;
  // Remove immediately so a concurrent bindToSession (notification jump
  // during a session switch, for example) doesn't re-drain the same items.
  try {
    window.sessionStorage.removeItem(key);
  } catch {
    // ignore — non-fatal
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return;
  }
  if (!Array.isArray(parsed)) return;
  for (const item of parsed as LegacyQueuedShape[]) {
    if (!item || (typeof item.text !== "string" && !Array.isArray(item.images))) {
      continue;
    }
    try {
      await fetch(`/api/sessions/${sessionId}/input`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          text: item.text ?? "",
          ...(item.images && item.images.length ? { images: item.images } : {}),
          ...(item.slash ? { slash: true } : {}),
          ...(item.fromSuggestion ? { fromSuggestion: true } : {}),
          ...(item.fromGoal ? { fromGoal: true } : {}),
          forceQueue: true,
        }),
      });
    } catch {
      // ignore — best-effort migration
    }
  }
}

/**
 * Detect the "hard rate-limit hit" assistant message.
 *
 * The SDK signals a hard limit two different ways depending on path:
 *   • Live  — an `SDKAssistantMessage` with `error: "rate_limit"`.
 *   • Replay — `getSessionMessages` (used to rehydrate a resumed session)
 *     strips both `error` and the preceding `rate_limit_event`s, leaving only
 *     the assistant *text* the CLI rendered — one of the CLI's usage-limit
 *     templates ("You've hit your <label> · resets <time>", "You're out of
 *     usage credits", "Your seat type doesn't include usage", …).
 *
 * So we match the prose as a fallback, via `matchesUsageLimitPrefix`
 * (`lib/shared/rate-limit-prefixes.ts`), which checks against the SDK's
 * canonical `USAGE_LIMIT_ERROR_PREFIXES` list instead of a hand-rolled
 * regex that only covered one of the twelve known templates. Guarded to a
 * pure-text message whose leading clause matches — a normal turn that merely
 * mentions limits in passing won't be a standalone rate-limit-wall bubble.
 */
// Exported for unit testing — false positives on normal prose would wrongly
// badge a message as a rate-limit wall.
export function isRateLimitHitText(blocks: DisplayBlock[]): boolean {
  if (blocks.length === 0) return false;
  if (!blocks.every((b) => b.kind === "text")) return false;
  const first = blocks.find((b) => b.kind === "text");
  return !!first && matchesUsageLimitPrefix(first.text);
}

/**
 * CC 2.1.332 — "Fixed replies that start with phrases like "You've used" or
 * "You've hit your" showing as a red usage limit error". The rate-limit panel
 * is for the engine's synthetic API-error message only: `error: "rate_limit"`
 * live, else the limit prose on a message `isSyntheticApiMessage` accepts
 * (`message.model: "<synthetic>"` survives replay and pagination). Used by the
 * live/replay `applyEvent` branch and `synthesizeOlder`. Exported for testing.
 */
export function isRateLimitHitMessage(msg: unknown, blocks: DisplayBlock[]): boolean {
  if ((msg as { error?: unknown } | null)?.error === "rate_limit") return true;
  return isSyntheticApiMessage(msg) && isRateLimitHitText(blocks);
}

/**
 * Best-effort map the CLI's prose limit label onto the SDK's `rateLimitType`
 * so the inline hit panel can show a meaningful tier headline on the replay
 * path (where the structured payload is gone). Returns undefined when the
 * label doesn't match a known tier — the panel falls back to a generic
 * "usage limit".
 */
export function rateLimitTypeFromText(
  text: string,
): NonNullable<SystemEntry["rateLimit"]>["rateLimitType"] | undefined {
  const t = text.toLowerCase();
  if (/\bopus\b/.test(t)) return "seven_day_opus";
  if (/\bsonnet\b/.test(t)) return "seven_day_sonnet";
  if (/\b(weekly|week|7[\s-]?day|seven[\s-]?day)\b/.test(t)) return "seven_day";
  if (/\b(session|5[\s-]?hour|five[\s-]?hour)\b/.test(t)) return "five_hour";
  return undefined;
}

/**
 * SDK 0.3.269 — `resume_reason` values, mirroring the host's
 * `CLAUDE_CODE_RESUME_REASON` env var when it set one, else the SDK's own
 * `interrupted_turn` fallback. Exported for the unit test; unrecognized
 * values (a future reason the SDK adds) fall back to the raw string so the
 * pill still shows *something* meaningful rather than going blank.
 */
export const RESUME_REASON_LABELS: Record<string, string> = {
  interrupted_turn: "the session process restarted mid-turn",
  host_draining: "the host was draining for maintenance",
  checkpoint_restore: "the session was restored from a checkpoint",
  container_recreated: "the session container was recreated",
};

/**
 * SDK 0.3.274 — `startup_failure_reason` values on the zeroed error result a
 * stream-json run (Claudius's session process, launched via `query()`)
 * writes before exiting on a known startup failure. Lets us show a specific
 * fix instead of a generic "session failed to start" message. Unrecognized
 * values (a future reason the SDK adds) fall back to the raw string.
 */
export const STARTUP_FAILURE_REASON_LABELS: Record<string, string> = {
  org_pin_api_key_conflict:
    "your organization requires signing in, but an API key or auth token is configured instead",
  provider_not_allowed:
    "your organization's managed settings don't allow the API provider this session is set up for",
  org_verify_failed: "your sign-in's organization could not be verified — check network connectivity or sign in again",
  org_pin_mismatch: "your sign-in belongs to an organization this workspace doesn't allow",
  managed_settings_invalid: "managed policy settings could not be read, or the pin names no organization",
  remote_settings_required_unavailable: "settings your organization requires could not be loaded",
  gateway_signin_required: "the Cloud gateway ended this sign-in — sign in again",
  gateway_access_denied: "the Cloud gateway refused managed settings for this account",
  proxy_invalid: "a configured proxy setting is not a complete URL",
  temp_dir_unusable: "the per-user temp directory is unsafe or could not be created",
  cwd_unavailable: "the working directory was deleted, moved, or cannot be read",
  shell_tool_missing: "no usable shell tool was found (Git Bash or PowerShell)",
  session_held_by_background: "this session is already running as a background task",
  worktree_resume_refused: "the resume was refused because the session's worktree failed its safety checks",
  worktree_unverified: "the session's worktree could not be verified right now — retrying may succeed",
  cli_version_too_old: "this Claude Code version is below the minimum Anthropic requires",
  bypass_root: "bypass-permissions mode was requested while running as root",
  org_config_required_unavailable:
    "your organization requires its policy limits and managed settings, and they could not be loaded — retrying may succeed",
  org_config_refused:
    "your organization requires its policy limits and managed settings, and Anthropic refused them for this sign-in — sign in again",
  // SDK 0.3.314 — a required sandbox (sandbox settings mark it mandatory) cannot run here.
  sandbox_required_unavailable:
    "a sandbox is required for this session but cannot run on this machine — install or enable the sandbox, or ask your administrator",
  // SDK 0.3.317 — an `--await-initialize` launch whose first stdin line was not the initialize request.
  initialize_not_first:
    "the session process was launched in await-initialize mode but its first input was not the initialize request — restart the session",
  // SDK 0.3.318 — a configuration file read at startup is not valid JSON.
  config_file_invalid:
    "a configuration file read at startup is not valid JSON — fix or remove the file and restart the session",
  // SDK 0.3.323 — `--managed-settings-in-initialize` could not use the managed settings the initialize request carried.
  managed_settings_not_delivered:
    "your organization's managed settings could not be delivered to the session process — restart the session",
  // SDK 0.3.327 — as managed_settings_not_delivered, for `--initialize-fields` and the settings / disallowedTools it names.
  initialize_fields_not_delivered:
    "the settings or disallowed-tools fields the session process was told to read from its initialize request could not be delivered — restart the session",
  // SDK 0.3.331 — managed `disableSideloadFlags` refused a launch that names its own plugins, agents or MCP servers.
  sideload_flags_disabled:
    "your organization's managed settings (disableSideloadFlags) don't allow this session to load its own plugins, agents or MCP servers — remove them or ask your administrator",
  // SDK 0.3.334 — the updated Consumer Terms wait for an answer; the start ends instead of prompting.
  consumer_terms_review_in_terminal:
    "the updated Consumer Terms need to be reviewed in a terminal — run Claude Code there once to review them, then restart the session",
  consumer_terms_accept_on_web:
    "the updated Consumer Terms need to be accepted on the web — accept them at claude.ai, then restart the session",
  // SDK 0.3.334 — `--resume` found no conversation to load.
  resume_target_not_found: "the conversation to resume could not be found — it may have been deleted or belong to another project",
  // SDK 0.3.336 — the organization sign-in ended and Claude Code removed it; this start must load that organization's managed settings.
  org_signin_ended:
    "your organization sign-in has ended — sign in again, then restart the session",
  // `satisfies` makes a reason the SDK adds (or renames) a type error here, so an
  // SDK bump can't leave the banner showing a raw reason code.
} satisfies Record<SDKStartupFailureReason, string>;

/**
 * Detect the Opus-4 high-demand banner the Anthropic backend emits as
 * assistant prose. The CLI strings are
 *   "We are experiencing high demand for Opus 4."
 *   "To continue immediately, use /model to switch to ... and continue coding."
 * — distinct from the generic 529 overload nudge (see feature 10's server-side
 * detector) and from `RATE_LIMIT_HIT_TEXT_RE`. Anchored on the literal
 * "high demand for Opus 4" substring so passing mentions of the same words in
 * normal prose don't trip it. Exported for unit testing.
 */
const OPUS_HIGH_DEMAND_RE = /\bhigh demand for opus 4\b/i;

export function isOpusHighDemandText(blocks: DisplayBlock[]): boolean {
  if (blocks.length === 0) return false;
  if (!blocks.every((b) => b.kind === "text")) return false;
  const first = blocks.find((b) => b.kind === "text");
  return !!first && OPUS_HIGH_DEMAND_RE.test(first.text);
}

/**
 * Copy shown in place of the SDK's `model_not_found` prose when the selected
 * model can't be used (doesn't exist, or isn't enabled for this account /
 * region — e.g. Claude Fable 5.2 outside its rollout). The bare URL is
 * auto-linked by `remark-gfm` when the bubble renders through `<Markdown>`.
 */
export const MODEL_UNAVAILABLE_MESSAGE =
  "Claude Fable 5.2 is currently unavailable. Please use Opus 5.5 or another available model. Learn more: https://www.anthropic.com/news/fable-mythos-access";

/**
 * CC 2.1.321 — the model-unavailable copy names the Fable the prose names
 * (`(claude-fable-5-1)` → "Claude Fable 5.1"), so a pinned older Fable isn't
 * reported as the new default. A bare `fable` alias (or no id) falls back to
 * `MODEL_UNAVAILABLE_MESSAGE`, which names the current default, Fable 5.2.
 */
export function modelUnavailableMessage(prose: string): string {
  const id = /claude-fable-\d+(?:-\d)?(?!\d)/i.exec(prose)?.[0];
  if (!id) return MODEL_UNAVAILABLE_MESSAGE;
  return MODEL_UNAVAILABLE_MESSAGE.replace("Claude Fable 5.2", `Claude ${prettyModelName(id.toLowerCase())}`);
}

/**
 * Detect the Claude Code CLI's "selected model can't be used" prose. The
 * bundle emits one of two templates with `error: "model_not_found"`:
 *   "There's an issue with the selected model (<id>). It may not exist or you
 *    may not have access to it."
 *   "The model <id> is not available on your <deployment> deployment."
 * We match the prose so the replacement also fires on the replay/pagination
 * paths, where the structured `error` field is stripped by `/transcript`.
 * Exported for unit testing (the regex is the brittle bit).
 */
const MODEL_NOT_FOUND_RE =
  /there['’]s an issue with the selected model|may not exist or you may not have access|is not available on your .*deployment/i;

export function isModelNotFoundText(blocks: DisplayBlock[]): boolean {
  if (blocks.length === 0) return false;
  if (!blocks.every((b) => b.kind === "text")) return false;
  const first = blocks.find((b) => b.kind === "text");
  return !!first && MODEL_NOT_FOUND_RE.test(first.text);
}

/**
 * When an assistant message IS the SDK's model-unavailable notice *for the
 * Fable model*, swap its prose for `MODEL_UNAVAILABLE_MESSAGE` (with the
 * use-another-model + learn-more pointer). `assistantError === "model_not_found"`
 * is the live signal; the prose match covers replay where the `error` field is
 * gone. Scoped to Fable on purpose — the learn-more link is Fable-specific, so
 * any *other* model that 404s keeps the SDK's own (model-named) prose. Returns
 * the blocks unchanged otherwise so normal turns are untouched.
 */
export function rewriteModelUnavailableBlocks(
  blocks: DisplayBlock[],
  assistantError?: string,
): DisplayBlock[] {
  const isModelNotFound = assistantError === "model_not_found" || isModelNotFoundText(blocks);
  if (!isModelNotFound) return blocks;
  // The SDK prose embeds the offending model id (e.g. "(claude-fable-5)"), so
  // we can tell Fable apart from any other unavailable model right here.
  const first = blocks.find((b) => b.kind === "text");
  if (!first || !/\bfable\b/i.test(first.text)) return blocks;
  return [{ kind: "text", text: modelUnavailableMessage(first.text) }];
}

/**
 * Build the `DisplayMessage.rateLimitHit` payload for a hit message. Tier comes
 * from the preceding warning event when we have it (live), else the prose
 * label. The countdown `resetsAt` is only known live — the prose carries a
 * wall-clock but no date, and the reset time is already printed in the message
 * text, so we don't parse it back out on the replay path.
 */
export function rateLimitHitFromBlocks(
  blocks: DisplayBlock[],
  last: SystemEntry["rateLimit"] | null,
  fallbackModel: string | null,
  subscriptionType?: string | null,
): NonNullable<DisplayMessage["rateLimitHit"]> {
  const text = blocks.find((b) => b.kind === "text")?.text ?? "";
  // CC 2.1.323 — "<Model> requires usage credits." is not a plan window: no
  // tier, no reset, no fallback swap. Inferring them (the model name reads as
  // "weekly Opus limit"; an earlier rate_limit_event's reset clock) mislabelled
  // the panel. Keep only the purchase/plan signals the CTA needs.
  // `canUserPurchaseCredits` is read as a property of the seat (stable across
  // events), unlike the event's reset clock and tier. `last` is null on replay
  // and pagination, so the admin line shows only live, like the other CTAs.
  const creditsModel = modelRequiringCreditsFromText(text);
  if (creditsModel) {
    const hit: NonNullable<DisplayMessage["rateLimitHit"]> = { modelNeedsCredits: creditsModel };
    if (typeof last?.canUserPurchaseCredits === "boolean") hit.canUserPurchaseCredits = last.canUserPurchaseCredits;
    if (subscriptionType) hit.subscriptionType = subscriptionType;
    return hit;
  }
  // CC 2.1.328 — "Fixed the error shown when usage credits run out
  // mid-response, which named a rate limit". "You're out of usage credits…"
  // is not a plan window either: no tier or countdown from an earlier
  // rate_limit_event (the prose already prints any reset), just the
  // buy-credits / ask-your-admin next step.
  if (isCreditsExhaustedText(text)) {
    const hit: NonNullable<DisplayMessage["rateLimitHit"]> = { creditsExhausted: true };
    if (typeof last?.canUserPurchaseCredits === "boolean") hit.canUserPurchaseCredits = last.canUserPurchaseCredits;
    if (subscriptionType) hit.subscriptionType = subscriptionType;
    return hit;
  }
  const rateLimitType = last?.rateLimitType ?? rateLimitTypeFromText(text);
  const hit: NonNullable<DisplayMessage["rateLimitHit"]> = {};
  if (rateLimitType) hit.rateLimitType = rateLimitType;
  if (typeof last?.resetsAt === "number") hit.resetsAt = last.resetsAt;
  // Only attach the fallback when the rejection is per-model — the SDK's
  // automatic fallback only engages for `seven_day_opus` / `seven_day_sonnet`.
  // Account-wide tiers (`seven_day`, `five_hour`, `overage`) don't swap models,
  // so emitting "Now using <fallback>" there would be a lie.
  if (
    fallbackModel &&
    (rateLimitType === "seven_day_opus" || rateLimitType === "seven_day_sonnet")
  ) {
    hit.fallbackModel = fallbackModel;
  }
  // SDK 0.3.181 — forward credits-required signal so RateLimitHitPanel can
  // show the "buy credits" CTA instead of the standard upgrade links.
  if (last?.errorCode) hit.errorCode = last.errorCode;
  if (typeof last?.canUserPurchaseCredits === "boolean")
    hit.canUserPurchaseCredits = last.canUserPurchaseCredits;
  if (typeof last?.hasChargeableSavedPaymentMethod === "boolean")
    hit.hasChargeableSavedPaymentMethod = last.hasChargeableSavedPaymentMethod;
  // SDK 0.3.268 — forward a shared-pool denial so the panel can swap the
  // personal upgrade links for a contact-your-admin line.
  if (last?.limitScope) hit.limitScope = last.limitScope;
  // CC 2.1.284 — carry the plan tier so the panel can tailor its CTA.
  if (subscriptionType) hit.subscriptionType = subscriptionType;
  return hit;
}

/**
 * Coerce a raw `todos` payload (as emitted by the TodoWrite tool or replayed
 * via `session_snapshot`) into the shape the activity rail renders. Tolerant
 * of missing fields — the model occasionally omits `id` or `activeForm` and
 * we want to keep the row instead of dropping it.
 */
function coerceTodos(raw: unknown[]): AgentTodo[] {
  // CC 2.1.336 — non-object items (`todos: [null, …]`) are dropped, as the
  // server's snapshot drops them, so the live list and a reload agree on the
  // rows and their index-based ids.
  return objectTodoItems(raw).map((o, i) => {
    const content =
      typeof o.content === "string"
        ? o.content
        : typeof o.subject === "string"
          ? (o.subject as string)
          : "";
    return {
      id: typeof o.id === "string" ? o.id : `t${i}`,
      content,
      status: typeof o.status === "string" ? (o.status as string) : "pending",
      activeForm: typeof o.activeForm === "string" ? (o.activeForm as string) : undefined,
    };
  });
}

function blocksFromSDKContent(content: unknown): DisplayBlock[] {
  if (typeof content === "string") return [{ kind: "text", text: content }];
  if (!Array.isArray(content)) return [];
  const out: DisplayBlock[] = [];
  for (const raw of content as SDKContentBlock[]) {
    if (raw.type === "text" && typeof raw.text === "string") out.push({ kind: "text", text: raw.text });
    else if (raw.type === "thinking" && typeof raw.thinking === "string")
      out.push({ kind: "thinking", text: raw.thinking });
    else if (raw.type === "redacted_thinking")
      out.push({ kind: "thinking", text: "", redacted: true });
    else if (raw.type === "tool_use") {
      const tu = raw as Extract<SDKContentBlock, { type: "tool_use" }>;
      // Client-stamped — the SDK carries no start time on tool_use blocks
      // (same known limitation as `TaskInfo.startedAt`). Harmless for a
      // replayed/completed block: its `result` is attached immediately
      // after by the caller, so `startedAt` never drives a visible elapsed
      // reading once `!result` is false.
      // CC 2.1.334 — a non-object input (string, array, null) is coerced
      // for rendering; see coerceToolInput.
      out.push({ kind: "tool_use", id: tu.id, name: tu.name, input: coerceToolInput(tu.input), startedAt: Date.now() });
    }
  }
  return out;
}

/**
 * Rebuild a subagent's `DisplayMessage[]` from the raw SDK envelopes captured
 * server-side and replayed via the `task_snapshot` event. Mirrors the live
 * subagent branches of `applyEvent`: assistant messages fold through
 * `upsertAssistantSplit` (so multi-block splits coalesce into one bubble),
 * user messages become a single text bubble, both keyed off the parent Task
 * tool_use id. Streaming is forced off — these are completed, replayed
 * conversations with no further deltas coming.
 *
 * Exported for unit testing.
 */
export function buildSubagentMessages(
  raw: Array<{ at?: number; message: unknown }>,
  parentToolUseId: string,
): DisplayMessage[] {
  let out: DisplayMessage[] = [];
  const seenUserUuids = new Set<string>();
  for (const { at, message } of raw) {
    const m = message as {
      type?: string;
      uuid?: string;
      message?: { id?: string; content?: unknown };
    };
    if (m.type === "assistant") {
      const sdkUuid = m.uuid ?? crypto.randomUUID();
      const messageId =
        typeof m.message?.id === "string" && m.message.id ? m.message.id : sdkUuid;
      const blocks = blocksFromSDKContent(m.message?.content);
      out = upsertAssistantSplit(out, messageId, sdkUuid, blocks, false, parentToolUseId, at);
    } else if (m.type === "user") {
      const uuid = m.uuid ?? crypto.randomUUID();
      if (seenUserUuids.has(uuid)) continue;
      const content = m.message?.content;
      // Same filter as the live subagent branch: a background task's
      // <task-notification> wake-up isn't a prompt to show in the trail.
      if (isSyntheticTaskNotification(content)) continue;
      let text = "";
      if (typeof content === "string") text = content;
      else if (Array.isArray(content)) {
        for (const c of content as Array<{ type?: string; text?: string }>) {
          if (c?.type === "text" && c.text) text += c.text;
        }
      }
      if (!text) continue;
      seenUserUuids.add(uuid);
      out = [
        ...out,
        {
          uuid,
          role: "user",
          blocks: [{ kind: "text", text }],
          parentToolUseId,
          ...(typeof at === "number" ? { createdAt: at } : {}),
        },
      ];
    }
  }
  // `upsertAssistantSplit` marks fresh bubbles `streaming: true`, expecting a
  // later `result` event to flip it off. Replayed tasks are already finished,
  // so settle the flag here to avoid a perpetual streaming indicator.
  return out.map((msg) =>
    msg.role === "assistant" && msg.streaming ? { ...msg, streaming: false } : msg,
  );
}

/**
 * Walk a user message's SDK content and rebuild the `(text, images)` pair the
 * UI needs to render thumbnails inline.
 *
 * On the wire we ship images as base64 content blocks interleaved between text
 * blocks (see `Session.sendInput` — the server strips the original `[Image #N]`
 * tokens from text before splitting). So the only thing that survives a page
 * refresh / disk replay is the document order of the blocks. We rehydrate by:
 *
 *   1. Assigning fresh ordinals (1, 2, 3…) to image blocks in document order,
 *   2. Inserting `[Image #N]` tokens back into the concatenated text at each
 *      image's position so `InlineUserText` can inline thumbnails where the
 *      sender originally placed them.
 *
 * Reassigned ordinals can diverge from the sender's original (which were
 * monotonic-without-reuse per composer state) but the link only needs to be
 * internally consistent within this one bubble — `InlineUserText` maps token
 * ordinal → `images[].ordinal`, nothing else.
 *
 * Only base64-sourced image blocks are reconstructed. URL-sourced images
 * (none today) and non-text/non-image blocks are dropped.
 *
 * Exported for unit testing.
 */
export function extractUserContent(content: unknown): {
  text: string;
  images: AttachedImage[];
  /**
   * Bodies of any leading `<system-reminder>` blocks the server prepended
   * to this user record (every-turn `todos-current` nudge, stale-todowrite,
   * plan-mode-reentry, etc. — see `lib/server/system-reminders.ts`). Empty
   * for live broadcasts (the server omits the wrapper from the broadcast
   * echo) and for normal user prompts; populated on disk-replay so the
   * caller can surface each as its own `system_reminder` pill instead of
   * leaving the wrapper inside the user bubble. See
   * `splitLeadingSystemReminders` for the parse contract.
   */
  reminderBodies: string[];
} {
  if (typeof content === "string") {
    const goalStripped = stripGoalReminder(content);
    const { reminders, rest } = splitLeadingSystemReminders(goalStripped);
    return { text: stripPastedContentTags(rest), images: [], reminderBodies: reminders };
  }
  if (!Array.isArray(content)) return { text: "", images: [], reminderBodies: [] };
  let text = "";
  const images: AttachedImage[] = [];
  let ord = 0;
  for (const raw of content as Array<Record<string, unknown>>) {
    if (!raw || typeof raw !== "object") continue;
    const type = (raw as { type?: unknown }).type;
    if (type === "text") {
      const t = (raw as { text?: unknown }).text;
      // CC 2.1.334 parity — "Fixed raw <pasted_content> tags showing in
      // prompts after forking or rewinding a session". The JSONL keeps the
      // CLI's wrapper around each large paste; strip it per text block (as
      // the CLI does) so the wrapper's newlines never eat into a neighbour.
      if (typeof t === "string") text += stripPastedContentTags(t);
    } else if (type === "image") {
      const src = (raw as { source?: unknown }).source as
        | { type?: unknown; media_type?: unknown; data?: unknown }
        | undefined;
      if (
        src &&
        src.type === "base64" &&
        typeof src.data === "string" &&
        typeof src.media_type === "string"
      ) {
        ord += 1;
        text += `[Image #${ord}]`;
        images.push({
          id: `replay-${ord}`,
          ordinal: ord,
          data: src.data,
          mediaType: src.media_type,
        });
      }
    }
  }
  // Strip the Claude-only goal reminder + any cross-turn `<system-reminder>`
  // blocks the server prepends (both survive in the JSONL, so a
  // resumed-from-disk session would otherwise show them inside the user
  // bubble). The reminder bodies are returned separately so the caller can
  // render each as its own `system_reminder` pill above the user bubble —
  // visible-but-tidy instead of mistakenly shown as user-authored text.
  const goalStripped = stripGoalReminder(text);
  const { reminders, rest } = splitLeadingSystemReminders(goalStripped);
  return { text: rest, images, reminderBodies: reminders };
}

/**
 * SDK 0.3.205 — reads the `SDKMessageOrigin` off a raw user-role SDK
 * message and, when it's `kind: "peer"` (sent by another Claude Code
 * session, e.g. via the `SendMessage` tool), returns the sender's
 * addressable identity + display name + decoded body. Returns `undefined`
 * for `human` / `channel` / any other origin kind, and for a malformed
 * `peer` origin missing `from` (the one required field).
 *
 * `name` and `body` are both optional on the wire (absent on older
 * emitters, or when the turn wasn't exactly one harness-formed envelope) —
 * empty-string / non-string values are treated the same as absent rather
 * than surfaced as a blank badge or bubble.
 *
 * `pid` (`verifiedPeerPid`) and `msgId` (`msg_id`, an untyped wire field the
 * CLI stamps on every peer delivery) let the UI locate the sending session —
 * see `/api/sessions/peer-source`. Both are dropped when malformed.
 *
 * Exported for unit testing.
 */
export function extractPeerOrigin(
  msg: unknown,
): { from: string; name?: string; body?: string; pid?: number; msgId?: string } | undefined {
  const origin = (
    msg as {
      origin?: {
        kind?: unknown;
        from?: unknown;
        name?: unknown;
        body?: unknown;
        handback?: unknown;
        verifiedPeerPid?: unknown;
        msg_id?: unknown;
      };
    } | null
  )?.origin;
  if (!origin || origin.kind !== "peer") return undefined;
  if (typeof origin.from !== "string" || !origin.from) return undefined;
  const name = typeof origin.name === "string" && origin.name ? origin.name : undefined;
  const rawBody = typeof origin.body === "string" && origin.body ? origin.body : undefined;
  // CC 2.1.319 — a background agent's hand-back arrives as a peer message
  // whose body is the framed report (frame line, provenance notes); show the
  // report the way the TaskBlock does.
  const body = rawBody && origin.handback === true ? stripSubagentHandBackFrame(rawBody) || rawBody : rawBody;
  const pid =
    typeof origin.verifiedPeerPid === "number" && Number.isSafeInteger(origin.verifiedPeerPid) && origin.verifiedPeerPid > 0
      ? origin.verifiedPeerPid
      : undefined;
  const msgId = typeof origin.msg_id === "string" && origin.msg_id ? origin.msg_id : undefined;
  return {
    from: origin.from,
    ...(name ? { name } : {}),
    ...(body ? { body } : {}),
    ...(pid ? { pid } : {}),
    ...(msgId ? { msgId } : {}),
  };
}

/** `extractPeerOrigin` result → the `DisplayMessage.peer` shape (no body). */
function toDisplayPeer(p: NonNullable<ReturnType<typeof extractPeerOrigin>>): NonNullable<DisplayMessage["peer"]> {
  return {
    from: p.from,
    ...(p.name ? { name: p.name } : {}),
    ...(p.pid ? { pid: p.pid } : {}),
    ...(p.msgId ? { msgId: p.msgId } : {}),
  };
}

/**
 * TEMP replay-debug instrumentation. Enable in the browser console with
 *   localStorage.setItem("claudius:replay-debug", "1")
 * then reload (or trigger a reconnect by backgrounding the tab / toggling
 * network). Logs every SSE event the client receives — its type, the inner
 * Anthropic message.id, the SDK wrapper uuid, and a content-block summary —
 * so a reconnect-time drop is visible as "this uuid/tool_use never arrived"
 * (server never sent it) vs "arrived but the bubble is empty/red" (reducer
 * dropped it). Remove once the replay/reconnect bug is fixed.
 */
/**
 * U23a — the owner a 409 from `POST /api/sessions` names (`{ error, owner:
 * { pid, host, takenAt } }`), or null when it isn't that answer. Reads a
 * clone, so the caller can still read the body itself.
 */
async function ownerOf409(res: Response): Promise<SessionOwner | null> {
  const body = (await res
    .clone()
    .json()
    .catch(() => null)) as { owner?: unknown } | null;
  const o = body && typeof body === "object" ? (body.owner as Partial<SessionOwner> | null | undefined) : null;
  if (!o || typeof o !== "object") return null;
  return typeof o.pid === "number" && typeof o.host === "string" && typeof o.takenAt === "number"
    ? { pid: o.pid, host: o.host, takenAt: o.takenAt }
    : null;
}

function replayDebugEnabled(): boolean {
  try {
    return (
      typeof window !== "undefined" &&
      window.localStorage?.getItem("claudius:replay-debug") === "1"
    );
  } catch {
    return false;
  }
}

function summarizeEventForDebug(ev: unknown): string {
  const e = ev as { type?: string; at?: number; message?: unknown; hasMoreAbove?: boolean };
  if (e.type !== "sdk") {
    const extra = e.type === "replay_done" ? ` hasMoreAbove=${e.hasMoreAbove}` : "";
    return `[${e.type}]${extra}`;
  }
  const m = e.message as {
    type?: string;
    uuid?: string;
    parent_tool_use_id?: string | null;
    message?: { id?: string; content?: unknown };
    event?: { type?: string; index?: number; message?: { id?: string } };
  };
  const wrap = (m.uuid ?? "").slice(-6);
  const mid = (m.message?.id ?? "").slice(-6);
  const parent = m.parent_tool_use_id ? ` parent=${String(m.parent_tool_use_id).slice(-6)}` : "";
  if (m.type === "stream_event") {
    const et = m.event?.type ?? "?";
    const sid = (m.event?.message?.id ?? "").slice(-6);
    return `[sdk:stream_event ${et} idx=${m.event?.index ?? "-"} msg.id=…${sid || mid} wrap=…${wrap}]${parent}`;
  }
  const blocks: string[] = [];
  const content = m.message?.content;
  if (Array.isArray(content)) {
    for (const b of content as Array<Record<string, unknown>>) {
      if (b.type === "tool_use") blocks.push(`TU:${b.name}:…${String(b.id ?? "").slice(-4)}`);
      else if (b.type === "tool_result") blocks.push(`TR:…${String(b.tool_use_id ?? "").slice(-4)}`);
      else if (b.type === "text") blocks.push(`text(${String((b.text as string) ?? "").length})`);
      else if (b.type === "thinking" || b.type === "redacted_thinking") blocks.push("thinking");
      else blocks.push(String(b.type));
    }
  } else if (typeof content === "string") {
    blocks.push(`str(${content.length})`);
  }
  return `[sdk:${m.type} msg.id=…${mid} wrap=…${wrap} at=${e.at ?? "-"}]${parent} ${blocks.join(" ")}`;
}

/**
 * CC 2.1.296 — "a tool call that wasn't run because auto mode's check had no
 * usable answer now shows as a dim 'Not run' row instead of a red error".
 * The engine tags such results on the wrapper `SDKUserMessage` with
 * `tool_result_meta: [{ id, non_execution_kind: "automode-unavailable", … }]`
 * (an @internal field — absent from the public `sdk.d.ts`, present in the
 * bundled CLI's output schema), so it is read defensively here.
 *
 * CC 2.1.323 — "a collapsed tool call [no longer looks] as if it ran after
 * you rejected it with a reason: it now shows 'Not run · rejected'".
 * `user-rejected` is dimmed too (and flagged `rejected`). Claudius's server
 * re-stamps the calls the user denied from the permission card with that
 * kind (`stampUserRejectedToolResults`), because the engine stamps a host
 * deny `permission-rule`. A blocked call (`automode-blocked`), a deny rule
 * (`permission-rule`) and an interrupt still read as errors, like the CLI.
 */
function notRunKind(toolResultMeta: unknown, toolUseId: string): "automode-unavailable" | "user-rejected" | null {
  const kind = nonExecutionKindOf(toolResultMeta, toolUseId);
  return kind === "automode-unavailable" || kind === USER_REJECTED_KIND ? kind : null;
}

/**
 * @param toolUseResult The wrapper `SDKUserMessage`'s `tool_use_result` —
 *   "Structured tool output — the tool's full Output object, not the string
 *   content sent to the model" (sdk.d.ts). SDK 0.3.272 added `staged` to
 *   `FileEditOutput`/`FileWriteOutput`: true when the edit/write was held for
 *   review instead of applied (file unchanged on disk). Earlier code tried to
 *   recover this by `JSON.parse`-ing `tr.content` — wrong: real Edit/Write
 *   `tool_result.content` is plain prose ("The file ... has been updated
 *   successfully."), never JSON. The structured object lives here instead,
 *   as a sibling of `content` on the message, not inside it.
 *
 *   SDK 0.3.287: a WebFetch/WebSearch that steps aside for a priority "now"
 *   message (our send-all-now path) reports `{ detachedToolCall: true }`
 *   here; the real result arrives in a later turn. Surfaced as `detached`
 *   so the card doesn't read as finished with a placeholder result.
 */
export function extractToolResult(
  content: unknown,
  toolUseResult?: unknown,
  toolResultMeta?: unknown,
): {
  tool_use_id: string;
  text: string;
  isError?: boolean;
  staged?: boolean;
  detached?: boolean;
  notRun?: boolean;
  rejected?: boolean;
  fetchStatus?: WebFetchStatus;
  found?: SearchFound;
} | null {
  if (!Array.isArray(content)) return null;
  for (const raw of content as SDKContentBlock[]) {
    if (raw.type === "tool_result") {
      const tr = raw as Extract<SDKContentBlock, { type: "tool_result" }>;
      let text = "";
      if (typeof tr.content === "string") text = tr.content;
      else if (Array.isArray(tr.content))
        text = tr.content
          .map((c) => (typeof c === "object" && c && "text" in c ? c.text ?? "" : ""))
          .join("");
      const tur = toolUseResult && typeof toolUseResult === "object" ? (toolUseResult as Record<string, unknown>) : null;
      const staged = tur?.staged === true;
      const detached = tur?.detachedToolCall === true;
      // CC 2.1.332 — WebFetch's HTTP status (`WebFetchOutput.code`/`codeText`).
      const fetchStatus =
        typeof tur?.code === "number" && typeof tur.codeText === "string"
          ? { code: tur.code, codeText: tur.codeText }
          : undefined;
      // CC 2.1.336 — Grep/Glob's found files and counts (`GlobOutput` /
      // `GrepOutput`), for the links and count on their row.
      const found = tr.is_error === true ? undefined : readSearchFound(tur);
      const kind = tr.is_error === true ? notRunKind(toolResultMeta, tr.tool_use_id) : null;
      return {
        tool_use_id: tr.tool_use_id,
        text,
        isError: tr.is_error,
        ...(staged ? { staged } : {}),
        ...(detached ? { detached } : {}),
        ...(fetchStatus ? { fetchStatus } : {}),
        ...(found ? { found } : {}),
        ...(kind ? { notRun: true } : {}),
        ...(kind === USER_REJECTED_KIND ? { rejected: true } : {}),
      };
    }
  }
  return null;
}

/**
 * The subset of `BashOutput` (the SDK's structured per-tool result shape,
 * delivered on `SDKUserMessage.tool_use_result` — a sibling of
 * `message.content`, not inside it) that background-bash tracking cares
 * about. `timedOutAfterMs` was added in SDK 0.3.210.
 */
export type BashToolUseResult = {
  backgroundTaskId?: string;
  timedOutAfterMs?: number;
  /**
   * SDK 0.3.227+: true when this backgrounded command is owned by a
   * synchronous subagent and is therefore terminated when that agent gives
   * its final response. Absent when the shell survives (main loop, async
   * subagents). Surfaced as a hint in the background-shell list so the user
   * knows the shell will be reaped with its owning agent.
   */
  backgroundEndsWithFinalResponse?: true;
};

/**
 * Fold a Bash tool_result's structured output into the background-bashes
 * map. Handles two cases:
 *  - Already tracked (launched with `run_in_background: true`) — merge in
 *    the SDK-side `bashId` / `timedOutAfterMs`.
 *  - NOT already tracked — the command ran in the foreground but hit its
 *    timeout and the SDK auto-backgrounded it (`timedOutAfterMs` set).
 *    Without this branch such a shell would keep running with zero
 *    visibility in the UI, since nothing at launch time indicated it would
 *    ever go to background.
 * No-ops when the result doesn't indicate a (now-)backgrounded command, so
 * a normal foreground Bash completion never creates a bogus entry.
 */
export function applyBashAutoBackground(
  prev: Record<string, BackgroundBash>,
  args: {
    toolUseId: string;
    command: string;
    toolUseResult: BashToolUseResult | undefined;
    startedAt: number;
  },
): Record<string, BackgroundBash> {
  const { toolUseId, command, toolUseResult, startedAt } = args;
  if (!toolUseResult) return prev;
  const { backgroundTaskId, timedOutAfterMs, backgroundEndsWithFinalResponse } =
    toolUseResult;
  if (!backgroundTaskId && typeof timedOutAfterMs !== "number") return prev;
  const existing = prev[toolUseId];
  const entry: BackgroundBash = {
    toolUseId,
    bashId: backgroundTaskId ?? existing?.bashId,
    command: existing?.command || command,
    startedAt: existing?.startedAt ?? startedAt,
    killed: existing?.killed,
    timedOutAfterMs: timedOutAfterMs ?? existing?.timedOutAfterMs,
    endsWithAgentFinalResponse:
      backgroundEndsWithFinalResponse ?? existing?.endsWithAgentFinalResponse,
  };
  return { ...prev, [toolUseId]: entry };
}

/**
 * Pick a single representative argument from a tool's input, keyed off the
 * tool name. Best-effort — falls back to common keys, then gives up. Used by
 * the activity rail's tool history to put a recognizable subtitle under each
 * tool call without showing the full JSON.
 */
function pickPrimaryArg(name: string, input: Record<string, unknown>): string | undefined {
  if (!input || typeof input !== "object") return undefined;
  const perTool: Record<string, string[]> = {
    Bash: ["command"],
    BashOutput: ["bash_id", "shell_id"],
    KillBash: ["shell_id", "bash_id"],
    Edit: ["file_path"],
    MultiEdit: ["file_path"],
    Write: ["file_path"],
    Read: ["file_path"],
    NotebookEdit: ["notebook_path"],
    Glob: ["pattern"],
    Grep: ["pattern"],
    WebFetch: ["url"],
    WebSearch: ["query"],
    Task: ["description"],
    TodoWrite: [],
    TaskCreate: ["subject"],
    TaskUpdate: ["taskId"],
    TaskGet: ["taskId"],
    TaskList: [],
    ExitPlanMode: [],
    // Surface the cron expression / wake-up delay as the primary arg so the
    // Tools row in the Activity rail shows what was scheduled, not nothing.
    CronCreate: ["cron"],
    CronDelete: ["id"],
    ScheduleWakeup: ["reason"],
    // Cloud-routine tool (schema RemoteTriggerInput, surfaced as "Schedule"):
    // the `action` (list/get/create/run/list_runs/get_run_log, …) is the
    // meaningful summary. Handle both plausible tool names.
    Schedule: ["action"],
    RemoteTrigger: ["action"],
  };
  const keys = perTool[name] ?? ["file_path", "command", "pattern", "url", "query", "description", "path"];
  for (const k of keys) {
    const v = (input as Record<string, unknown>)[k];
    if (typeof v === "string" && v) return v;
  }
  return undefined;
}

type DeltaScratch = {
  blocks: Map<
    number,
    {
      kind: "text" | "thinking" | "tool_use";
      text?: string;
      redacted?: boolean;
      toolUseId?: string;
      toolName?: string;
      partialJson?: string;
    }
  >;
};

/**
 * Stable chronological sort with carry-forward for missing `createdAt`. The
 * various `setMessages` call sites all aim to keep the array chronological,
 * but cross-path races (a session_snapshot fallback firing before its
 * paginated turn arrives, a tail-window replay landing alongside a `loadOlder`
 * prepend) have produced non-chronological arrays. Sorting here at the hook
 * boundary makes downstream code (groupTurns, sticky-pin, scroll anchor)
 * independent of how setMessages assembled the array.
 *
 * Carry-forward rule: when a message has no `createdAt`, inherit the most
 * recent prior message's effective createdAt — but operate over *original*
 * array order, since carry-forward over a re-shuffled array would propagate
 * wrong times. In the steady state every assistant has a server-stamped or
 * synthesizeOlder-inherited `createdAt`, so the carry-forward is just a
 * safety net for live transient placeholders.
 *
 * Returns the original array reference when no reordering would happen so
 * React's referential equality checks downstream stay cheap.
 *
 * Exported for unit testing.
 */
export function sortMessagesByChronology(messages: DisplayMessage[]): DisplayMessage[] {
  if (messages.length <= 1) return messages;
  const n = messages.length;
  const effective = new Array<number>(n);
  let lastKnown = -Infinity;
  for (let i = 0; i < n; i++) {
    const at = messages[i]?.createdAt;
    if (typeof at === "number" && Number.isFinite(at)) {
      lastKnown = at;
      effective[i] = at;
    } else {
      effective[i] = lastKnown === -Infinity ? 0 : lastKnown;
    }
  }
  const indices = Array.from({ length: n }, (_, i) => i);
  indices.sort((a, b) => {
    if (effective[a] !== effective[b]) return effective[a] - effective[b];
    return a - b;
  });
  for (let i = 0; i < n; i++) {
    if (indices[i] !== i) return indices.map((j) => messages[j]);
  }
  return messages;
}

/**
 * The committed list plus older pages merged since (`loaded`, oldest first),
 * sorted: what a paging loop (`jumpToUuid`, the task-orphan hunt) sees
 * before React commits those pages into `messagesRef` (U01o / U01r).
 */
function withPagesLoaded(committed: DisplayMessage[], loaded: DisplayMessage[]): DisplayMessage[] {
  if (loaded.length === 0) return committed;
  const seen = new Set(committed.map((m) => m.uuid));
  return sortMessagesByChronology([...loaded.filter((m) => !seen.has(m.uuid)), ...committed]);
}

export function useSession(opts?: {
  defaultCwd?: string | null;
  /**
   * Split-view pane mode. The instance boots straight into `sessionId` (a
   * fresh session when null) instead of reading `?session=` / the persisted
   * active tab, never writes the URL, and never broadcasts
   * `claudius:session-bound` — the URL and the notification "foreground
   * session" stay owned by the window's main chat. Read once at mount: a
   * hook instance is either a pane or not for its whole life.
   */
  pane?: { sessionId: string | null } | null;
  /**
   * With no `?session=` in the URL, resume the strip's last-active tab
   * (default) rather than starting fresh. The detached chat window turns this
   * off: resuming the main window's active tab there would put one session in
   * two windows.
   */
  restoreLastActive?: boolean;
  /**
   * The workspace / customization this chat belongs to (from its URL). Scopes
   * the boot's last-active-tab lookup, and gives a fresh workspace session its
   * cwd, instead of trusting the shared active-context cookie — which another
   * window, a workspace switch or a prefetched link can point elsewhere.
   */
  context?: ChatContextRef | null;
}): ChatState & ChatActions {
  // The cwd to use when creating a *fresh* session (no resume). Workspaces
  // leave this null and send their `context` workspace id instead (the server
  // resolves the cwd from it, not from the shared cookie); customizations
  // pass their mirror src dir so a brand-new chat lands
  // in the right place even on a direct deeplink (no cookie dependency). Held
  // in a ref so the create callbacks always read the latest without being
  // re-created on every prop change.
  const defaultCwdRef = useRef<string | null>(opts?.defaultCwd ?? null);
  defaultCwdRef.current = opts?.defaultCwd ?? null;
  // The chat's own context (see `context`), read by the boot effect and
  // `createSession`. Seeded at mount; kept current by the effect below (the
  // option is a fresh object each render, so sync on its fields).
  const contextRef = useRef<ChatContextRef | null>(opts?.context ?? null);
  const contextKind = opts?.context?.kind ?? null;
  const contextId = opts?.context?.id ?? null;
  useEffect(() => {
    contextRef.current = contextKind && contextId ? { kind: contextKind, id: contextId } : null;
  }, [contextKind, contextId]);
  // Frozen at mount (lazy useState) — see the `pane` option doc above.
  const [paneBoot] = useState(() => (opts?.pane ? { sessionId: opts.pane.sessionId } : null));
  const isPane = paneBoot !== null;
  const [restoreLastActive] = useState(() => opts?.restoreLastActive ?? true);
  const [sessionId, setSessionId] = useState<string | null>(null);
  // Stable per-mount tab identifier. Uses the same lazy-useState trick as
  // `useTabClaim` so it's generated once and never changes across re-renders.
  // Appended to the SSE URL (`?tabId=<id>`) so the server can assign and
  // track the write-lock holder across all browsers/contexts.
  const [myTabId] = useState(newTabId);
  // Track the committed pathname so the URL writer below can suppress
  // its replaceState when the user has navigated away from the chat
  // page. usePathname re-renders this hook on every Next.js commit, so
  // the effect that watches [sessionId, pathname] sees the new value
  // BEFORE we ever consider writing — which is the whole point of
  // moving the URL write out of bindToSession into an effect.
  const pathname = usePathname();
  const [ready, setReady] = useState(false);
  // CC 2.1.301 — resumed session's transcript path (from `ready`), shown on a
  // compaction row whose earlier messages weren't replayed.
  const [transcriptPath, setTranscriptPath] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  // Count of live backgrounded subagent/Task/Workflow runs, from the server's
  // authoritative `turn_status` signal. Distinct from `pending`: these run while
  // the session reads "idle", so the header shows an "Idle · N running" cue
  // rather than a bare "Idle" that hides in-flight work. Survives reconnect via
  // the server's `turn_status` re-emit on subscribe.
  const [backgroundTasks, setBackgroundTasks] = useState(0);
  // CC 2.1.246 parity — "added the turn's completion time to the end-of-turn
  // duration line". `turnStartedAt` (epoch ms) is stamped on the false→true
  // edge of `pending` so `StatusLine` can drive a live elapsed ticker via
  // `useElapsedSeconds`; `lastTurnCompletedAt` is stamped on the true→false
  // edge so it can show "done H:MM AM/PM" once the turn settles. Both are
  // edge-triggered inside `setPendingTracked` below (not on every render)
  // so a same-value re-call (e.g. a repeated `turn_status: "running"`) is a
  // no-op instead of resetting the clock mid-turn.
  const [turnStartedAt, setTurnStartedAt] = useState<number | null>(null);
  const [lastTurnCompletedAt, setLastTurnCompletedAt] = useState<number | null>(null);
  // CC 2.1.347 — the 5m/1h bucket the last main-thread cache write landed in
  // (from `usage.cache_creation`), for the status line's "cache Nm" chip. Only
  // moved by a call that actually wrote to cache, so a pure cache hit keeps the
  // last known value; subagent calls are ignored (they run on
  // `subagentPromptCacheTtl`, not the main conversation's TTL).
  const [observedPromptCacheTtl, setObservedPromptCacheTtl] = useState<PromptCacheTtl | null>(null);
  // CC 2.1.347 — epoch ms the last real (non-`<synthetic>`) main-thread API
  // call read from or wrote to the prompt cache, taken from its stream start.
  // The chip counts down from here rather than from the newest message: a
  // turn that fails before reaching the model still adds bubbles but leaves
  // the cache untouched. Cleared on compaction / conversation reset, since the
  // next request runs on a new prefix and won't hit the old one.
  const [promptCacheTouchedAt, setPromptCacheTouchedAt] = useState<number | null>(null);
  // Main-thread `message_start` time per Anthropic message id, consumed by the
  // terminal assistant event to stamp `promptCacheTouchedAt`.
  const promptCacheStreamStartRef = useRef<Map<string, number>>(new Map());
  // tabId of whichever client currently holds the write lock for this session.
  // Null means no holder is registered (no live subscriber sent a tabId yet).
  // readOnly is derived: holderId !== null && holderId !== myTabId.
  const [holderTabId, setHolderTabId] = useState<string | null>(null);
  // U23b — the restored tab this chat rests on: its transcript read off disk
  // (`/api/sessions/transcript/<id>`), no stream and no CLI, until the user
  // acts in it (a send, a mode or model change), which resumes it. While
  // resting, `sessionId` names it (the strip shows it active) but
  // `sessionIdRef` stays null, so nothing posts to it.
  const [restingId, setRestingId] = useState<string | null>(null);
  const restingIdRef = useRef<string | null>(null);
  // U23a — the Claudius process that owns this tab's session, when another
  // one does: the create's 409, or `claim_lost` once it took the session
  // over. The tab rests read-only on the transcript; "Take over" resumes it
  // with `takeover: true`.
  const [ownedElsewhere, setOwnedElsewhere] = useState<SessionOwner | null>(null);
  const ownedElsewhereRef = useRef<SessionOwner | null>(null);
  const [messages, setMessages] = useState<DisplayMessage[]>([]);
  const [systemEntries, setSystemEntries] = useState<SystemEntry[]>([]);
  // CC 2.1.271 — the hook currently running (for the "Running <event> hook · Ns"
  // status line). Set on hook_started, cleared on the matching hook_response.
  const [runningHook, setRunningHook] = useState<{ event: string; startedAt: number } | null>(null);
  const runningHookIdRef = useRef<string | null>(null);
  // CC 2.1.212 — true while the turn is blocked on a user prompt (the server's
  // getStatus() returns "needs_input"); drives the tab strip's "Needs input".
  const [needsInput, setNeedsInput] = useState(false);
  const [toolProgress, setToolProgress] = useState<Record<string, ToolProgressInfo>>({});
  const [queue, setQueue] = useState<QueuedMessage[]>([]);
  // FIFO queues (oldest first) — several prompts can be pending at once when
  // parallel subagents each ask. Only the head is shown; see prompt-queue.ts.
  const [pendingPermissions, setPendingPermissions] = useState<PermissionRequestEvent[]>([]);
  const [pendingAsks, setPendingAsks] = useState<AskUserQuestionEvent[]>([]);
  const [pendingElicitations, setPendingElicitations] = useState<McpElicitationRequestEvent[]>([]);
  const pendingPermission = pendingPermissions[0] ?? null;
  // CC 2.1.347 — a non-blocking ask (an action auto mode blocked, offered
  // after the turn ended) docks above the composer while Claude carries on,
  // so it can't be the modal's head: a blocking ask raised behind it would
  // otherwise sit unseen and stall the turn. Split the queue by kind; each
  // half keeps its FIFO order.
  const blockingPermissions = useMemo(() => pendingPermissions.filter((p) => !p.nonBlocking), [pendingPermissions]);
  const pendingBlockingPermission = blockingPermissions[0] ?? null;
  const pendingNonBlockingPermission = pendingPermissions.find((p) => p.nonBlocking) ?? null;
  const pendingAsk = pendingAsks[0] ?? null;
  const pendingElicitation = pendingElicitations[0] ?? null;
  // Ids of prompts this tab has seen leave (answered here, or
  // `prompt_settled`), so a late subscribe() re-emit or an older
  // `/pending-prompts` response can't resurrect them. Request ids are
  // per-prompt UUIDs, so "gone" is permanent. Reset on session switch.
  const promptGoneRef = useRef(new Set<string>());
  const [feedbackSurvey, setFeedbackSurvey] = useState<FeedbackSurveyEvent | null>(null);
  // One-shot "Opus is overloaded — switch to Sonnet" banner, broadcast by the
  // server after a streak of 529s on Opus. Live-only: skipped in the SSE
  // replay buffer, so a stale nudge never re-pops on reload.
  const [opusOverloadNudge, setOpusOverloadNudge] =
    useState<OpusOverloadNudgeEvent | null>(null);
  // Live retry state derived directly from the SDK's `api_retry` system
  // message — no server broadcast needed since `Session.broadcast` already
  // forwards raw SDK messages verbatim. Cleared whenever a real assistant
  // message or a turn's `result` arrives (see below), so it can never
  // outlive the retry it describes.
  const [apiRetry, setApiRetry] = useState<ApiRetryState | null>(null);
  // One-shot "Extra usage is required for long context" banner, broadcast by
  // the server when a 1M-context session hits the SDK's `billing_error`.
  // Live-only: skipped in the SSE replay buffer so a stale event never
  // re-pops on reload.
  const [longContextCreditsNudge, setLongContextCreditsNudge] =
    useState<LongContextCreditsNudgeEvent | null>(null);
  // One-shot "Failed to authenticate" banner, broadcast by the server when
  // an SDK 401 (structured `authentication_failed` tag or synthetic "API
  // Error: 401" body) lands. Live-only: skipped in the SSE replay buffer
  // so a stale event never re-pops on reload.
  const [authFailedNudge, setAuthFailedNudge] =
    useState<AuthFailedNudgeEvent | null>(null);
  // One-shot "your login is about to expire" banner (CC 2.1.203 parity),
  // broadcast by the server when the active account profile's token falls
  // within the warning window. Live-only: skipped in the SSE replay buffer
  // so a stale warning never re-pops on reload.
  const [tokenExpiringNudge, setTokenExpiringNudge] =
    useState<TokenExpiringNudgeEvent | null>(null);
  // Server-driven spinner tips (see `tips` SSE event). Empty until the server
  // emits the catalog on subscribe; the renderer falls back to its built-in
  // defaults in the meantime.
  const [tips, setTips] = useState<Tip[]>([]);
  // CC 2.1.332 — the `spinnerVerbs` setting, carried on the same `tips` frame.
  const [spinnerVerbs, setSpinnerVerbs] = useState<SpinnerVerbs | null>(null);
  // "Where were we?" recap banner state. Driven by `session_recap` /
  // `session_recap_error` SSE events; cleared on the next user send.
  // Live-only on the wire: the server skips replay so a stale recap never
  // re-pops on reload — fresh away/return cycles refire if appropriate.
  const [sessionRecap, setSessionRecap] = useState<ChatState["sessionRecap"]>({
    status: "idle",
    text: null,
    at: null,
    origin: null,
    errorReason: null,
  });
  const [errors, setErrors] = useState<string[]>([]);
  const [processExited, setProcessExited] = useState(false);
  // CC 2.1.302 — the last failed `createSession`, kept apart from `errors` so
  // the no-tabs empty state can show why "+ New session" failed without also
  // surfacing stale errors from a session the user already closed.
  const [createError, setCreateError] = useState<string | null>(null);
  const [slashCommands, setSlashCommands] = useState<string[]>([]);
  const [agents, setAgents] = useState<string[]>([]);
  // The main-thread agent this session runs as (SDK Options.agent), or null
  // for the default agent. Carried on the `ready` event (the SDK init message
  // doesn't include it). Drives the StatusLine "running as <agent>" badge.
  const [mainAgent, setMainAgent] = useState<string | null>(null);
  // Account-switcher profile this session is actually running under, carried
  // on the `ready` event (no SDK message reports it, and `/api/accounts` only
  // knows which profile is *active* — the very value that can disagree with a
  // resumed session's own credential). `driftFromActive` is set when this
  // session is pinned to a non-default account; the StatusLine badge warns on
  // it and offers `moveToActiveAccount`.
  const [account, setAccount] = useState<SessionReadyEvent["account"] | null>(null);
  const [skills, setSkills] = useState<string[]>([]);
  const [cwd, setCwd] = useState<string | null>(null);
  // The agent's *effective* working directory, updated live from the SDK's
  // CwdChanged hook. Distinct from `cwd` (the session root): Claude Code now
  // spins up a git worktree for some work, which moves the effective cwd away
  // from the root so the user's "current changed files" don't reflect the
  // agent's edits. The StatusLine paints a "worktree" badge whenever this
  // differs from the root. Stored as the absolute path the SDK reports; when
  // the agent moves back to the root this becomes === cwd and the badge
  // self-clears (so there's no separate "exit" reset to forget).
  const [agentCwd, setAgentCwd] = useState<string | null>(null);
  // CC 2.1.337 — where in the transcript Claude changed folder, so each reply's
  // relative file links resolve against the folder it was written in.
  const [cwdMarkers, setCwdMarkers] = useState<CwdMarker[]>([]);
  const [usage, setUsage] = useState<SessionUsage | null>(null);
  const [planUsage, setPlanUsage] = useState<PlanRateLimits | null>(null);
  // CC 2.1.284 — last-known subscription tier, mirrored in a ref so the
  // rate-limit-hit builder (which runs in the message reducer) can tailor the
  // panel's CTA for Team/Enterprise without re-subscribing to planUsage.
  const subscriptionTypeRef = useRef<string | null>(null);
  const [tasks, setTasks] = useState<Record<string, TaskInfo>>({});
  // Authoritative set of live background-task ids from the SDK's
  // `background_tasks_changed` message (0.3.203). REPLACE semantics, ids-only —
  // kept as an INDEPENDENT liveness gate, never merged into `tasks`/`TaskInfo`
  // (the payload has no status/description to merge). Its sole use is letting
  // the Activity rail drop a phantom "running" row that the unreliable terminal
  // `task_notification` never settled. `null` = no snapshot received yet → gate
  // inactive (we never hide a task we have no authoritative word on). The set is
  // per-process and resets to empty on CLI (re)start, so we clear it on
  // `system:init` and session switch. Ordering vs the task_* edge stream is
  // unspecified, so the gate only ever excludes at derivation time and
  // self-corrects on the next snapshot — it must not permanently hide a task.
  const [liveBackgroundTaskIds, setLiveBackgroundTaskIds] = useState<Set<string> | null>(null);
  const [subagentMessages, setSubagentMessages] = useState<Record<string, DisplayMessage[]>>({});
  const [pendingPlan, setPendingPlan] = useState<PendingPlan | null>(null);
  const [fastModeState, setFastModeState] = useState<"off" | "cooldown" | "on" | null>(null);
  // SDK 0.3.219 — `fast_mode_disabled_reason` on the `result` / init
  // messages. `null` covers both "never told a reason" and "nothing is
  // blocking fast mode right now"; display code (FastModeNoticePanel,
  // StatusLine) treats those the same. See lib/shared/fast-mode.ts for the
  // reason → copy mapping.
  const [fastModeDisabledReason, setFastModeDisabledReason] = useState<string | null>(null);
  // Transient transition toast (entered cooldown / recovered to on). The
  // persistent `⚡ cooldown` chip on the StatusLine already carries the
  // ongoing state. `reason` (SDK 0.3.219) carries the disabled reason at
  // the moment of the cooldown edge, so the toast can say *why* — see
  // FastModeNoticePanel.
  const [fastModeNotice, setFastModeNotice] = useState<
    | { uuid: string; kind: "cooldown" | "recovered"; reason?: string }
    // CC 2.1.218 parity: fired from the `model_changed` handler below when
    // the server attributes a fast-mode capability change to this specific
    // switch (see `Session.setModel`'s `fastModeNowSupported`), not from the
    // SDK's bare `fast_mode_state` edge — that field carries no "why".
    | { uuid: string; kind: "model-switch"; model: string; nowSupported: boolean }
    // CC 2.1.316 parity: raised by `setFast(true, model)` on Opus 4.8 — the
    // engine's deprecation notice, which it never emits for the
    // `applyFlagSettings` path the picker uses.
    | { uuid: string; kind: "deprecation"; text: string }
    | null
  >(null);
  // CC 2.1.316 — whether the panel is showing Claudius's own Opus 4.8
  // deprecation notice right now. Read by the `system/notification` branch to
  // skip the engine's keyed copy of the same text while ours is up.
  const fastDeprecationShownRef = useRef(false);
  useEffect(() => {
    fastDeprecationShownRef.current = fastModeNotice?.kind === "deprecation";
  }, [fastModeNotice]);
  // Transient toast for a rejected `/model` switch — the local analogue of the
  // TUI's "Remote session couldn't switch to <model>" notice. Fires when the
  // POST /api/sessions/<id>/model round-trip returns a non-ok result (SDK
  // rejection); the picker's optimistic state has already flipped, so the
  // toast carries the *attempted* model and the `setModel` callback also
  // reverts to the authoritative value the server returns.
  const [modelSwitchNotice, setModelSwitchNotice] = useState<
    { uuid: string; attempted: string | null; error: string } | null
  >(null);
  /**
   * Transient toast shown when the user switches model via the `/model` slash
   * command in the chat (`reason: "chat_command"`) — "Switched to X · Your
   * pick becomes the default for new sessions", mirroring the Claude Code
   * TUI's `/model` help text — OR when the server observes an automatic
   * `fallbackModel` swap mid-turn (`reason: "auto"`, SDK 0.3.251
   * `PostModelSwitch` hook, `source: "auto"`) — "Switched to X · automatic
   * fallback", replacing what was previously a silent swap the user only
   * noticed once responses started coming back from a different model.
   */
  const [chatCommandModelNotice, setChatCommandModelNotice] = useState<{
    uuid: string;
    model: string;
    reason: "chat_command" | "auto";
    /**
     * CC 2.1.316 parity — "Fixed /model <id> not warning when the model isn't
     * recognized by this version and auto-compact will assume a 200K context
     * window". Filled from `model_changed.unrecognizedModelWarning` (live
     * only, never on replay) or the `/model` POST response — each
     * server-minted warning id at most once (see
     * `handledUnknownModelWarningIdsRef`).
     */
    unrecognizedModelWarning?: string;
  } | null>(null);
  /**
   * Transient toast shown when the server auto-disabled the advisor because
   * the user switched to an incompatible model. Carries the previous advisor
   * model id so the "Re-enable" button can restore it in one click.
   */
  const [advisorDisabledNotice, setAdvisorDisabledNotice] = useState<{
    uuid: string;
    previousAdvisor: string;
    newModel: string | undefined;
  } | null>(null);
  /**
   * CC 2.1.299 parity — transient notice for a model switch that took the
   * session out of auto mode ("Auto mode is off: <model> doesn't support
   * auto mode."). Set from the `model_changed` handler on `autoModeOffFor`.
   */
  const [autoModeOffNotice, setAutoModeOffNotice] = useState<{
    uuid: string;
    model: string;
  } | null>(null);
  /**
   * CC 2.1.314 parity — the session refused a permission-mode switch. The
   * pill shows the mode in use; this transient notice says the switch didn't
   * happen. Set from `setPermissionMode`'s 409 response (only the tab that
   * asked is told; every tab's pill reverts via `mode_changed`).
   */
  const [modeChangeRefusedNotice, setModeChangeRefusedNotice] = useState<{
    uuid: string;
    requested: PermissionMode;
    mode: PermissionMode;
    reason: string;
  } | null>(null);
  const permissionModeReqRef = useRef(0);
  // Prior fast_mode_state observed on a result event. Used to detect edges
  // without depending on the (stale-in-closure) `fastModeState` state value.
  const prevFastModeStateRef = useRef<"off" | "cooldown" | "on" | null>(null);
  // Mirror of `replaying` for SSE callbacks — `applyEvent` is memoized and
  // doesn't capture `replaying`, but the fast-mode transition detector wants
  // to suppress notices while the replay buffer is folding history.
  const replayingRef = useRef<boolean>(true);
  const [promptSuggestions, setPromptSuggestions] = useState<string[]>([]);
  const [suggestedUuids, setSuggestedUuids] = useState<Set<string>>(() => new Set());
  const [goalUuids, setGoalUuids] = useState<Set<string>>(() => new Set());
  const [replaying, setReplaying] = useState(true);
  // CC 2.1.301 — the session the boot declined to resume because the last
  // boot that resumed it never finished (crash / freeze loop), and the fresh
  // session it opened instead. Drives the "didn't open last time" notice,
  // scoped to that fresh session — see `scopeSkippedBoot`.
  const [skippedBoot, setSkippedBoot] = useState<SkippedBoot | null>(null);
  // CC 2.1.354 — see `openElsewhereNotice` below.
  const [openElsewhere, setOpenElsewhere] = useState<{ sessionId: string; info: OpenElsewhereInfo } | null>(null);
  /**
   * Health of THIS tab's SSE socket to the session stream.
   *
   * The transcript is the only surface in the app fed exclusively by SSE —
   * everything else (status dots, cost, suggested follow-ups, session list)
   * is HTTP-polled. So when the socket dies permanently the chat silently
   * freezes at whatever it had while every other panel keeps updating, and
   * the session reads as "finished with nothing to show" rather than
   * "disconnected". That was a real user-visible data-loss-looking bug: a
   * turn ran for five more minutes and ~250 more records after the socket
   * went away, all of it on disk and in the server buffer, none of it in
   * the tab.
   *
   * `"reconnecting"` is surfaced in the StatusLine so a frozen transcript is
   * never again indistinguishable from a quiet one. There's no terminal
   * `"offline"` state on purpose — recovery retries forever (capped backoff),
   * because the server can always rebuild the window from the JSONL.
   */
  const [streamStatus, setStreamStatus] = useState<StreamStatus>("live");
  const [hasMoreAbove, setHasMoreAbove] = useState(false);
  /**
   * CC 2.1.316 parity — "[Cloud sessions] Added a 'Catching up…' line that
   * shows while a cloud or Remote Control session you switch back to is
   * still bringing its messages up to date". True from the moment an
   * existing session is switched to (or resumed at boot) until its history
   * replay finishes (`replay_done`), so `MessageList` shows "Catching up…"
   * instead of the brand-new-session splash over the cleared transcript.
   * Brand-new sessions never set it — they keep the splash.
   */
  const [catchingUp, setCatchingUp] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [latestTodos, setLatestTodos] = useState<AgentTodo[]>([]);
  /**
   * Server-driven staleness flag for the to-do list. True when the model has
   * gone several turns / many mid-turn tool calls with open items but no
   * TodoWrite/Task* touch — the UI dims the banner + shows a "stale" badge so
   * a frozen "0/N" stops reading as live truth. Mirrors the `todosStale`
   * field on `session_snapshot`; reset to false whenever the model re-engages
   * the list (a live TodoWrite/Task* tool_use) or the list is cleared.
   */
  const [todosStale, setTodosStale] = useState(false);
  /**
   * Transient toast state: set when the SERVER auto-closes the to-do
   * snapshot (stale 24h sweep or all-completed turn-end). Re-stamped on
   * every fire (the `id` discriminator is what the UI watches to retrigger
   * the auto-dismiss timer) so back-to-back auto-clears don't get
   * swallowed by an in-flight fade. Cleared by the toast component itself
   * once it finishes its fade.
   *
   * Manual user-driven clears DO NOT set this — the user already knows
   * what they just did, and an "I cleared the list" notification for
   * an action the user just took reads as either dismissive or chatty.
   */
  const [todosAutoCleared, setTodosAutoCleared] = useState<
    | { id: number; reason: "stale" | "completed"; count: number }
    | null
  >(null);
  const [recentEdits, setRecentEdits] = useState<RecentEdit[]>([]);
  const [backgroundBashes, setBackgroundBashes] = useState<Record<string, BackgroundBash>>({});
  /**
   * Active loops/wake-ups armed via the SDK's harness-provided
   * `CronCreate` / `ScheduleWakeup` tools. We populate this from the
   * client-side tool_use + tool_result stream because there's no other
   * Claudius-visible signal that a loop is running — the tools are not
   * Claudius code, the harness owns them.
   *
   * Keyed by stable id (cron id for crons, tool_use_id for wake-ups).
   * For crons, the entry is first written as `pending` on tool_use (keyed
   * by tool_use_id) and re-keyed under the real cron id once the matching
   * tool_result lands with `{ id, humanSchedule, durable, recurring }`.
   */
  const [scheduledLoops, setScheduledLoops] = useState<Record<string, ScheduledLoop>>({});
  /**
   * Mirror of the server's `sdkQueuedTurns` (SDK 0.3.243
   * `queued_turn_count`) — user sends waiting inside the SDK's own command
   * queue rather than our DB-backed one. Non-zero only under
   * `queueDispatchMode: "asap"` or after a "Send now"; see the field doc on
   * `QueueUpdatedEvent`.
   */
  const [sdkQueuedTurns, setSdkQueuedTurns] = useState(0);
  const [toolHistory, setToolHistory] = useState<ToolHistoryEntry[]>([]);
  const [sessionTitle, setSessionTitle] = useState<string | null>(null);
  const [goal, setGoalState] = useState<GoalState | null>(null);

  // Reflect the bound session id in the URL so a refresh resumes the
  // same session. Used to be a raw `window.history.replaceState` call
  // inside bindToSession itself; moved here because that synchronous
  // write races with in-flight Next.js Link navigations.
  //
  // Why an effect:
  //   - usePathname() returns the COMMITTED pathname. Next.js commits
  //     a router.push BEFORE re-rendering the consumer tree, so by the
  //     time this effect re-runs after a navigation, pathname is the
  //     destination route — not the original `/`.
  //   - That means a click on a Link to /customize during boot will
  //     have flipped pathname to /customize by the time this effect
  //     considers writing — we skip the write and Next.js's pushState
  //     wins cleanly.
  //   - When the user is on / and bindToSession runs (boot or tab
  //     switch), pathname is "/" and we write `?session=<id>` exactly
  //     as before. The refresh-resume contract is preserved.
  //
  // Seed the auto-suggested badge set from the DB whenever the bound session
  // changes. The SDK JSONL doesn't carry suggestion provenance, so on reload we
  // re-fetch which user-message uuids came from a clicked suggestion chip.
  // `send()`/`flushQueue` add to this set optimistically for the live case, so
  // we merge (not replace) on resolve to avoid clobbering an in-flight click.
  useEffect(() => {
    setSuggestedUuids(new Set());
    if (!sessionId) return;
    let cancelled = false;
    void fetch(`/api/sessions/${sessionId}/suggested-messages`)
      .then((r) => (r.ok ? r.json() : { uuids: [] }))
      .then((data: { uuids?: string[] }) => {
        if (cancelled) return;
        const incoming = Array.isArray(data.uuids) ? data.uuids : [];
        if (incoming.length === 0) return;
        setSuggestedUuids((prev) => {
          const next = new Set(prev);
          for (const u of incoming) next.add(u);
          return next;
        });
      })
      .catch(() => {
        /* badge is best-effort — ignore fetch errors */
      });
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  // Seed the "Goal" badge set from the DB on session bind — same rationale as
  // the suggested-badge effect above: the SDK JSONL doesn't carry goal
  // provenance, so on reload we re-fetch which user-message uuids were sent as
  // the session goal. `send()`/`flushQueue` add optimistically for the live
  // case, so we merge (not replace) on resolve.
  useEffect(() => {
    setGoalUuids(new Set());
    if (!sessionId) return;
    let cancelled = false;
    void fetch(`/api/sessions/${sessionId}/goal-messages`)
      .then((r) => (r.ok ? r.json() : { uuids: [] }))
      .then((data: { uuids?: string[] }) => {
        if (cancelled) return;
        const incoming = Array.isArray(data.uuids) ? data.uuids : [];
        if (incoming.length === 0) return;
        setGoalUuids((prev) => {
          const next = new Set(prev);
          for (const u of incoming) next.add(u);
          return next;
        });
      })
      .catch(() => {
        /* badge is best-effort — ignore fetch errors */
      });
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  // The empty-string check on the existing `session` param avoids a
  // pointless replaceState (and the corresponding history-state churn)
  // when bindToSession is invoked with the id that's already in the URL.
  useEffect(() => {
    if (typeof window === "undefined") return;
    // Chat lives at `/` (bare root, which `app/page.tsx` redirects to the
    // active workspace) AND at `/<wks_…>` (the workspace-scoped chat root
    // under `app/[workspaceId]/page.tsx`). Any deeper path (`/<wks>/git`,
    // `/settings`, …) is a different surface and must not get a session
    // query string appended — both because the session id is meaningless
    // there AND because writing it would clobber the route on refresh.
    //
    // The previous guard only allowed `/`, so after the workspace-scoped
    // chat shipped the writer was a no-op on every page load — refreshing
    // chat lost the bound session id, and the boot path then created a
    // brand-new session because `?session=` was absent. Regression
    // reported by the user ("the current chat now doesn't have the
    // session id in the url, I wanted this").
    // A split-view pane never touches the URL — `?session=` names the
    // window's main chat. (The detached chat window is NOT a pane: its path
    // is in `isSessionUrlPath` and it reflects its session like the main chat.)
    if (isPane) return;
    if (!isSessionUrlPath(pathname)) return;
    if (!sessionId) return;
    // U23b — a resting tab isn't bound: `?session=` would make a reload
    // resume it at once instead of resting on it again.
    if (restingId === sessionId) return;
    // Defer the write so it lands AFTER any in-flight Next.js navigation
    // has had a chance to commit. usePathname returns the *committed*
    // pathname, and Next.js's commit only happens once the RSC payload
    // arrives — typically 200–400ms after the click on a Link. Without
    // this delay, the boot's createSession can resolve and fire this
    // effect during the racy window where the user has clicked
    // /customize but Next.js hasn't pushState'd yet; we'd write
    // `/?session=X` over Next.js's pending commit and the user would
    // end up stuck on `/`. 500ms is comfortably above the RSC-fetch
    // ceiling we see in dev and well below any waitForURL timeout in
    // the session-resume e2e specs (which use 30s).
    //
    // The late `window.location.pathname !== "/"` check below was the
    // original guard, but on CI under load it isn't enough: Next.js's
    // RSC fetch can outlast 500ms, so the timer fires while pathname
    // is still "/" — we write `?session=X`, and Next.js then bails its
    // pending navigation because the URL shifted underneath. (The CI
    // failure log polls the URL after the click and sees `/?session=X`
    // indefinitely, never `/customize`.)
    //
    // The actual fix is a document-level click listener in *capture*
    // phase: it fires synchronously the instant the user clicks an
    // anchor, *before* React's synthetic handler runs router.push and
    // *before* the RSC fetch begins. Setting `navigated` here gives
    // us a deterministic signal hundreds of ms before the timer fires.
    // The Navigation API's `navigate` event is kept as a secondary
    // signal for programmatic nav (router.push from a button, etc.)
    // that won't trip the click handler. Both are scoped to the wait
    // window and torn down in cleanup.
    //
    // Hash-only anchors (href="#" or "#section") don't navigate away
    // from `/`, so we keep the writer enabled for those.
    //
    // Neither signal sees a programmatic `router.push` until its RSC payload
    // commits, and our replaceState inside that gap makes Next drop the
    // pending push. Native slash commands (`/usage`, `/rate-limit-options`,
    // …) push right after a bind on a fast backend. So pushes made through
    // `useNavIntentRouter` (lib/client/nav-intent.ts) bump a counter
    // up front, and any bump during the wait also cancels the write.
    let navigated = false;
    const intentSeqAtStart = navIntentSeq();

    const onAnchorClick = (e: MouseEvent) => {
      const t = e.target as HTMLElement | null;
      const a = t?.closest?.("a[href]") as HTMLAnchorElement | null;
      if (!a) return;
      const href = a.getAttribute("href");
      if (!href || href.startsWith("#")) return;
      navigated = true;
    };
    document.addEventListener("click", onAnchorClick, true);

    type NavTarget = {
      addEventListener?: (t: string, h: () => void) => void;
      removeEventListener?: (t: string, h: () => void) => void;
    };
    const nav = (window as unknown as { navigation?: NavTarget }).navigation;
    const onNav = () => {
      navigated = true;
    };
    nav?.addEventListener?.("navigate", onNav);

    const handle = setTimeout(() => {
      if (navigated || navIntentSeq() !== intentSeqAtStart) return;
      // Re-check committed pathname against the same "is this a chat root?"
      // predicate the effect-level guard used. The 500ms gap can let a
      // pending router navigation finish (committed pathname flips to
      // `/<wks>/git` etc.), in which case appending `?session=` to the new
      // path would clobber it.
      const livePath = window.location.pathname;
      if (!isSessionUrlPath(livePath)) return;
      try {
        const url = new URL(window.location.href);
        if (
          url.searchParams.get("session") === sessionId &&
          !url.searchParams.has("at")
        ) {
          return;
        }
        url.searchParams.set("session", sessionId);
        url.searchParams.delete("at");
        window.history.replaceState(null, "", url.toString());
      } catch {
        // ignore — non-fatal
      }
    }, 500);
    return () => {
      clearTimeout(handle);
      document.removeEventListener("click", onAnchorClick, true);
      nav?.removeEventListener?.("navigate", onNav);
    };
  }, [sessionId, pathname, isPane, restingId]);

  const [permissionMode, setPermissionModeState] = useState<PermissionMode>("default");
  const [model, setModelState] = useState<string | null>(null);
  // Reasoning effort. The SDK still has no `effort_changed` analogue to
  // `model_changed` for a live turn, so mid-turn changes (a user who types
  // `/effort high` directly into the composer) still bypass this mirror
  // until the picker is touched again. But SDK 0.3.234 added an `effort`
  // field to the `system:init` message (the session's authoritative
  // post-downgrade applied effort) — session start/reconnect now corrects
  // the mirror from that instead of relying purely on optimism (see the
  // `init.effort` handling below). We seed "auto" until the user picks an
  // explicit level via the picker or init reports one.
  const [effort, setEffortState] =
    useState<"low" | "medium" | "high" | "xhigh" | "max" | "auto">("auto");
  // The effort the SDK will actually send (server `effort_applied`, read from
  // `get_settings` → `applied.effort`). Kept separate from `effort` above,
  // which stays the user's pick: the picker needs "auto" to show as selected,
  // while the SessionCard pill needs the real level ("auto" → model default).
  // `undefined` = not known yet; `null` = no effort parameter is sent.
  const [appliedEffort, setAppliedEffort] = useState<
    "low" | "medium" | "high" | "xhigh" | "max" | null | undefined
  >(undefined);
  // CC 2.1.312 — an effort change made mid-turn "may wait for your next
  // message": the running request keeps the level it was sent with. Tracked
  // in a ref (read from `setEffort`, deps []) and mirrored to state for the
  // pill. See `lib/shared/effort-wait-note.ts`.
  const effortWaitRef = useRef<EffortWaitState>(NO_EFFORT_WAIT);
  const [effortChangeWaits, setEffortChangeWaits] = useState(false);
  const updateEffortWait = useCallback((next: EffortWaitState) => {
    effortWaitRef.current = next;
    setEffortChangeWaits(next.waits);
  }, []);
  // Live mirror so `setEffort` can read the level the pill shows right now
  // (together with `effortRef` below).
  const appliedEffortRef = useRef(appliedEffort);
  useEffect(() => {
    appliedEffortRef.current = appliedEffort;
  }, [appliedEffort]);
  // "Ultracode" (Dynamic Workflows). Same optimistic-mirror story as
  // `effort` — no SDK event to replay, so we track the last toggle and
  // reset to off on a fresh session.
  const [ultracode, setUltracodeState] = useState<boolean>(false);
  // CC 2.1.284 — mirror ultracode in a ref so `setEffort` (deps []) can send
  // the current value and keep it on across a level change.
  const ultracodeRef = useRef(ultracode);
  ultracodeRef.current = ultracode;
  // Latest effort for callbacks that must compare against it without
  // re-creating themselves (see `setEffort`).
  const effortRef = useRef(effort);
  effortRef.current = effort;
  // "Fast mode" user-toggle intent. Same optimistic-mirror story as
  // `ultracode` (no SDK event to replay, resets to off on a fresh session).
  // Distinct from `fastModeState` above (line ~472), which is the SDK-reported
  // runtime status (off/cooldown/on); this is just the last toggle the user
  // made through the picker.
  const [fastMode, setFastEnabled] = useState<boolean>(false);
  // CC 2.1.341 — true from a toggle until the engine next reports
  // `fast_mode_state`; until then the badge shows the click, after that the
  // engine's state (`effectiveFastMode`).
  const [fastAwaitingEngine, setFastAwaitingEngine] = useState<boolean>(false);
  // Advisor model the SDK escalates to mid-turn. Same optimistic-mirror
  // pattern as `effort` / `ultracode` / `fastMode`: the SDK doesn't emit a
  // dedicated change event for this either, so the picker's pick is the
  // source of truth until the user reloads (after which it resets to null
  // here — the SDK still honors whatever settings.json holds via the
  // server-side forward at session start). `null` means "no per-session
  // override"; the actual value the SDK sees is whatever the user's
  // settings.json carries, or "no advisor" if absent there too.
  const [advisorModel, setAdvisorModelState] = useState<string | null>(null);
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  // Number of configured account profiles, learned from /api/sessions/all.
  // Drives whether account badges render at all — see the fetch below.
  const [accountsConfigured, setAccountsConfigured] = useState(0);

  // Mirror `model` into the ref so SSE handlers can compute pricing without
  // re-binding on every model change.
  useEffect(() => {
    modelRef.current = model;
  }, [model]);

  const sessionIdRef = useRef<string | null>(null);
  const eventSourceRef = useRef<EventSource | null>(null);
  /** Pending `scheduleStreamRecovery` timer, or null when no retry is armed. */
  const reconnectTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  /** Consecutive failed reconnects; drives the backoff, reset on `onopen`. */
  const reconnectAttemptsRef = useRef(0);
  /**
   * Epoch ms the stream went down, or null while it's healthy.
   *
   * Drives the merge-vs-rebuild call on reconnect (see
   * `shouldRebuildTranscript`). Covers the `EventSource`-driven retry too —
   * that one never passes through `bindToSession`, so a flag set in `onerror`
   * and read in `onopen` is the only place to catch it. A tab hidden for
   * twenty minutes across a dropped socket is the common way to end up with
   * a silently holed transcript.
   */
  const streamDownSinceRef = useRef<number | null>(null);
  /** Debounce timer for the "Reconnecting" badge. See `STREAM_BADGE_AFTER_MS`. */
  const badgeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  /**
   * Stable handle on `bindToSession` for the recovery paths below.
   *
   * `bindToSession` is declared ~3000 lines down and its `useCallback`
   * identity churns with `applyEvent`. Routing the recovery calls through a
   * ref keeps the visibility-change listener and the retry timer off that
   * dependency treadmill (re-registering a document-level listener on every
   * `applyEvent` identity change is pure waste) and sidesteps the
   * declaration-order cycle — `scheduleStreamRecovery` is referenced from
   * inside `bindToSession`'s own `onerror`.
   */
  const rebindRef = useRef<
    ((id: string, opts?: { rebuildOnOpen?: boolean }) => void) | null
  >(null);
  const messagesRef = useRef<DisplayMessage[]>([]);
  const scratchRef = useRef<Map<string, DeltaScratch>>(new Map());
  const lastAssistantUuidRef = useRef<string>("");
  const pendingRef = useRef(false);
  // Mirror of the polled sessions list. Used by the safety-net reconcile
  // interval below: a long-lived `useEffect` closes over its dependencies at
  // creation time, so reading `sessions` directly inside the interval would
  // see a frozen snapshot from when the effect was first wired up. The ref
  // is updated by a sibling effect every time `sessions` changes, so the
  // interval body always reads the latest list without retearing.
  const sessionsRef = useRef<SessionInfo[]>([]);
  useEffect(() => {
    sessionsRef.current = sessions;
  }, [sessions]);

  // Defensive chronological sort. The various `setMessages` call sites (live
  // SSE append, snapshot inject, optimistic send, `loadOlder` prepend,
  // `synthesizeOlder` pagination) each maintain order locally but cross-path
  // races have produced non-chronological arrays in the past — a tail-window
  // replay landing alongside a paginated older page, or a `session_snapshot`
  // fallback firing before its turn's user record reached the array. Rather
  // than chase every site, sort here at the hook boundary; see the helper
  // for the carry-forward rule.
  const sortedMessages = useMemo(() => sortMessagesByChronology(messages), [messages]);

  // Mirror SORTED messages into a ref so callbacks (loadOlder cursor, jump
  // resolvers) read the chronologically-oldest head rather than whatever
  // index 0 happened to be in the unsorted backing state.
  useEffect(() => {
    messagesRef.current = sortedMessages;
  }, [sortedMessages]);

  const hasMoreAboveRef = useRef(false);
  useEffect(() => {
    hasMoreAboveRef.current = hasMoreAbove;
  }, [hasMoreAbove]);

  const queueRef = useRef<QueuedMessage[]>([]);
  const pendingPlanRef = useRef<PendingPlan | null>(null);
  // UUIDs of assistant messages whose `usage` has already been folded into
  // the running session totals. Streaming can re-emit the same uuid as
  // partials accumulate, and historical replays re-broadcast every
  // assistant message — we want each one counted exactly once.
  const countedUsageRef = useRef<Set<string>>(new Set());
  // Most-recent structured rate-limit payload (from `rate_limit_event`). The
  // *hard* limit hit doesn't arrive as a `rate_limit_event` — it comes as an
  // assistant message with `error: "rate_limit"` whose only content is the
  // prose "You've hit your session limit · resets …" (no structured
  // resetsAt / tier fields). We stash the last warning event's payload here so
  // the inline `RateLimitHitPanel` on that message can still show a live
  // countdown to the reset instead of bare prose. See `rateLimitHitFromBlocks`
  // and the assistant branch in `applyEvent`.
  const lastRateLimitInfoRef = useRef<SystemEntry["rateLimit"] | null>(null);
  // Session-configured fallback model id (SDK Options.fallbackModel), forwarded
  // from `SessionReadyEvent`. Stashed here so a later per-model weekly-limit
  // rejection can fold it into the `rateLimitHit` panel as the "Now using
  // <fallback>" takeover line — see `rateLimitHitFromBlocks`.
  const fallbackModelRef = useRef<string | null>(null);
  // Mirror of `model` for SSE callbacks. The pricing math needs the active
  // model name but the SSE event handler in `applyEvent` is stable (memoized
  // against state); a ref keeps it current without re-binding the EventSource.
  const modelRef = useRef<string | null>(null);
  // UUIDs of result events already processed. EventSource reconnects
  // (network blip, dev HMR, tail-replay window) replay recent events,
  // including the most recent `result` — without dedupe, the one-shot
  // side effects below (budget banner, compaction-failure banner) would
  // re-fire on every reconnect. Cost/usage itself no longer needs this
  // guard: the authoritative `usage_snapshot` the server emits alongside
  // each result carries absolute totals and is idempotent by construction.
  const seenResultUuidsRef = useRef<Set<string>>(new Set());
  // CC 2.1.300 — uuids of `fast-mode-overage-rejected` notices already acted
  // on. A short SSE blip reconnects on the merge path (no `resetState`, so
  // `replayingRef` stays false) and replays the buffer tail; without this an
  // old notice would flip the toggle Off again after the user re-enabled
  // fast. Not cleared on reset — uuids are unique per notice.
  const handledFastCreditsNoticeUuidsRef = useRef<Set<string>>(new Set());
  // CC 2.1.316 — server-minted ids (`unrecognizedModelWarningId`) of
  // unknown-model warnings already shown. The warning sticks until
  // dismissed, and both the `model_changed` broadcast and the `/model` POST
  // response carry it; a merge-path SSE blip (no `resetState`, so
  // `replayingRef` stays false) replays the buffer tail. Without this a
  // dismissed warning would come back. Not cleared on reset — ids are unique.
  const handledUnknownModelWarningIdsRef = useRef<Set<string>>(new Set());
  // True while a server-dispatched `/compact` slash command — sent while
  // idle — is awaiting its outcome. Set on the `slash_invoked` breadcrumb,
  // cleared either by a successful `compact_boundary` (compaction worked) or,
  // as a fallback, by the very next `result` event. If it's still true when
  // a `result` lands, compaction never produced a boundary — an error
  // subtype means it failed; surfaced below instead of silently reverting
  // the "Compacting…" indicator (CC 2.1.216: "a failed /compact displays as
  // an error").
  //
  // Deliberately narrow: only armed when `!pendingRef.current` at the moment
  // `slash_invoked` arrives, i.e. no other turn was already in flight. A
  // `/compact` queued behind a running turn (`sendQueuedNow` / the `asap`
  // queue-dispatch mode) breaks the "next result belongs to this compact"
  // assumption — the prior turn's result would land first — so tracking is
  // skipped for that path rather than risking a misattributed banner. This
  // matches how Claudius's own Compact affordances already work: both
  // `ChatSurface.tsx`'s `startCompaction` (banner + StatusLine buttons) bail
  // out when `session.pending`, so the tracked path covers every UI-driven
  // compact; only a manually-typed `/compact` sent while mid-turn falls
  // outside it, and silently reverts as before (no regression, just no new
  // signal for that rarer case).
  const pendingCompactRef = useRef(false);
  // Dedupes the `slash_invoked` breadcrumb by uuid so an SSE reconnect's tail
  // replay (which resends recently-seen events, including one whose matching
  // `result` was already processed and dropped by `seenResultUuidsRef`'s
  // dedup) can't re-arm `pendingCompactRef` a second time with no live result
  // ever coming to clear it again.
  const seenCompactSlashUuidsRef = useRef<Set<string>>(new Set());
  // CC 2.1.295 parity — `ScheduleWakeup { stop: true }` tool_use ids already
  // applied to the loop rail. A replayed stop (SSE reconnect tail, no
  // resetState) is skipped so it can't cancel a wake-up armed after it.
  // Cleared in resetState alongside `scheduledLoops`.
  const appliedWakeupStopsRef = useRef<Set<string>>(new Set());
  // Per-scope (parent_tool_use_id, "" for top-level) → Anthropic message.id
  // currently being streamed. Captured from the inner `message_start` event
  // so subsequent content_block_* partials in the same scope can be anchored
  // on the same identity as the eventual terminal `SDKAssistantMessage`
  // events (which carry `message.id` directly). Cleared on `message_stop`.
  const scopeMessageIdRef = useRef<Map<string, string>>(new Map());
  // Monotonic counter for in-flight session transitions (switch / create).
  // Each call increments and captures it; after the wake POST resolves the
  // call rechecks the counter and bails if a newer transition has started.
  // Without this, two rapid switches (tab-click, then notification-jump,
  // for example) interleave their resetState/bindToSession pairs and the
  // chat ends up with messages from both sessions stacked together. The
  // SSE-close-at-top fix earlier in this file stops the OUT-of-band leak
  // through the EventSource; this counter stops the IN-band leak through
  // setMessages on a stale bindToSession callsite.
  const switchGenRef = useRef(0);

  // ── Local mirror of the server's authoritative queue ─────────────────
  //
  // The queue lives on the server now (lib/server/session.ts +
  // queued_messages SQLite table). The drain is driven by the Session's
  // `flushQueueIfIdle()` on every turn-end / answer / boot, independent of
  // whether this tab — or any tab — is connected.
  //
  // This hook just MIRRORS server state: every `queue:updated` SSE event
  // overwrites the local array. Mutations (enqueue, cancel, reorder) are
  // round-trips to the server; we don't optimistically update the queue
  // because the echo arrives within a few ms anyway and conflict-free
  // server state is more important than snappy local rearrangements.
  const writeQueueLocal = useCallback((next: QueuedMessage[]) => {
    queueRef.current = next;
    setQueue(next);
  }, []);

  const setPendingTracked = useCallback((p: boolean) => {
    // CC 2.1.246 parity — stamp the turn-timing edges before flipping
    // `pendingRef`, so the comparison sees the *previous* value.
    if (p !== pendingRef.current) {
      if (p) {
        setTurnStartedAt(Date.now());
      } else {
        setTurnStartedAt(null);
        setLastTurnCompletedAt(Date.now());
      }
    }
    // CC 2.1.312 — once the turn is over, the next message runs at the new
    // effort level, so a "may wait" note no longer applies.
    if (!p && effortWaitRef.current.inForce !== null) updateEffortWait(NO_EFFORT_WAIT);
    pendingRef.current = p;
    setPending(p);
    // No queue drain here — the server's `flushQueueIfIdle` (in
    // `lib/server/session.ts`) fires on every turn-end / answer / boot, so
    // delivery is independent of any tab seeing the pending-edge transition.
  }, [updateEffortWait]);

  const resetState = useCallback(() => {
    setReady(false);
    setTranscriptPath(null);
    setPending(false);
    setBackgroundTasks(0);
    setHolderTabId(null);
    pendingRef.current = false;
    setTurnStartedAt(null);
    setLastTurnCompletedAt(null);
    setObservedPromptCacheTtl(null);
    setPromptCacheTouchedAt(null);
    promptCacheStreamStartRef.current.clear();
    setMessages([]);
    setSystemEntries([]);
    setToolProgress({});
    // Local queue is just a mirror of server state — clearing it here only
    // wipes the *view* for the outgoing session. The authoritative queue
    // sits in `queued_messages` on the server and stays intact; the
    // incoming session's `queue:updated` SSE echo on subscribe will repaint
    // the QueueIndicator strip with the right contents.
    setQueue([]);
    queueRef.current = [];
    setPendingPermissions([]);
    setPendingAsks([]);
    setPendingElicitations([]);
    promptGoneRef.current.clear();
    setFeedbackSurvey(null);
    setOpusOverloadNudge(null);
    setApiRetry(null);
    setTips([]);
    setSpinnerVerbs(null);
    // Reset recap state to idle on session switch — a recap belongs to the
    // session it was generated against, not the next one.
    setSessionRecap({
      status: "idle",
      text: null,
      at: null,
      origin: null,
      errorReason: null,
    });
    setErrors([]);
    setProcessExited(false);
    setSlashCommands([]);
    setAgents([]);
    setMainAgent(null);
    setAccount(null);
    setSkills([]);
    setCwd(null);
    setAgentCwd(null);
    setCwdMarkers([]);
    setUsage(null);
    setPlanUsage(null);
    countedUsageRef.current = new Set();
    lastRateLimitInfoRef.current = null;
    seenResultUuidsRef.current = new Set();
    setTasks({});
    setLiveBackgroundTaskIds(null);
    setSubagentMessages({});
    setPendingPlan(null);
    pendingPlanRef.current = null;
    setFastModeState(null);
    setFastModeDisabledReason(null);
    setFastModeNotice(null);
    // CC 2.1.316 — the unknown-model warning sticks until dismissed; it (and
    // the switch notice it rides on) belongs to the session being left.
    setChatCommandModelNotice(null);
    setAutoModeOffNotice(null);
    setModeChangeRefusedNotice(null);
    prevFastModeStateRef.current = null;
    setPromptSuggestions([]);
    setReplaying(true);
    replayingRef.current = true;
    setHasMoreAbove(false);
    setLoadingOlder(false);
    setLatestTodos([]);
    // Cancel any in-flight auto-clear toast on session switch — it
    // belongs to the session we're leaving, not the one we're entering.
    setTodosAutoCleared(null);
    setRecentEdits([]);
    setBackgroundBashes({});
    setScheduledLoops({});
    appliedWakeupStopsRef.current = new Set();
    setToolHistory([]);
    setSessionTitle(null);
    setGoalState(null);
    setPermissionModeState("default");
    setModelState(null);
    setEffortState("auto");
    setAppliedEffort(undefined);
    updateEffortWait(NO_EFFORT_WAIT);
    setUltracodeState(false);
    setFastEnabled(false);
    setFastAwaitingEngine(false);
    setAdvisorModelState(null);
    scratchRef.current.clear();
    scopeMessageIdRef.current = new Map();
    lastAssistantUuidRef.current = "";
  }, [updateEffortWait]);

  /**
   * Disarm any pending reconnect. Called whenever something else takes over
   * the binding (switch / create / recovery itself) and on unmount — a timer
   * that survives unmount would open an EventSource nobody closes, the exact
   * socket leak the boot-effect cleanup guards against.
   */
  const cancelStreamRecovery = useCallback(() => {
    if (reconnectTimerRef.current !== null) {
      clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
  }, []);

  /**
   * Arm the "Reconnecting" badge, debounced — see `STREAM_BADGE_AFTER_MS` for
   * why it isn't immediate. Idempotent: `onerror` fires repeatedly during one
   * outage and the badge should measure the outage, not the latest retry.
   */
  const armReconnectingBadge = useCallback(() => {
    if (badgeTimerRef.current !== null) return;
    badgeTimerRef.current = setTimeout(() => {
      badgeTimerRef.current = null;
      setStreamStatus("reconnecting");
    }, STREAM_BADGE_AFTER_MS);
  }, []);

  /** Disarm the debounce — the outage ended before it was worth mentioning. */
  const clearReconnectingBadge = useCallback(() => {
    if (badgeTimerRef.current !== null) {
      clearTimeout(badgeTimerRef.current);
      badgeTimerRef.current = null;
    }
  }, []);

  /**
   * Re-open a permanently-dead stream after a backoff.
   *
   * `EventSource` retries transient drops on its own; it gives up (readyState
   * CLOSED) when the server answers a retry with a non-2xx — a dev-server
   * rebuild, a 404 from `getOrResumeSession` during the idle-reap window, a
   * proxy hiccup. Before this, that was terminal for the tab: `onerror` only
   * cleared `pending`, and `bindToSession` is reachable only from boot and
   * `switchSession` (which early-returns on the current id), so nothing could
   * resurrect the feed short of a reload.
   *
   * Recovery rebuilds the transcript (`rebuildOnOpen`) rather than merging
   * the replay into what's on screen. The replay window is only the last
   * `tail=20` turns, so a tab that missed the middle of a long turn (the
   * reported case missed ~250 records) would otherwise end up with the stale
   * head, a fresh tail, and a silent hole between them — with the "load
   * older" sentinel stranded above the head where it can't reach the gap. A
   * clean rebuild is cheap: the stream route calls `resyncFromDisk()` on
   * every subscribe, so the server hands back whatever the in-memory buffer
   * missed, and `hasMoreAbove` re-arms pagination for anything above it.
   *
   * The wipe deliberately waits for `onopen` instead of running here. Reset
   * first and a retry against a server that's still down leaves the user
   * staring at an EMPTY chat until it comes back — strictly worse than the
   * stale-but-complete-looking one they had, and indistinguishable from a
   * session that lost its history. Stale + a "Reconnecting" badge is the
   * honest intermediate state.
   */
  const scheduleStreamRecovery = useCallback(
    (id: string) => {
      // One retry in flight at a time. `onerror` can fire more than once for
      // a single death (and the visibility handler may race it); without this
      // they'd stack into a reconnect storm against a server that's likely
      // still down.
      if (reconnectTimerRef.current !== null) return;
      const delay = streamRecoveryDelayMs(reconnectAttemptsRef.current++);
      reconnectTimerRef.current = setTimeout(() => {
        reconnectTimerRef.current = null;
        // The user moved on (switch / create / unmount) — that transition
        // owns the binding now and has opened its own socket.
        if (sessionIdRef.current !== id) return;
        rebindRef.current?.(id, { rebuildOnOpen: true });
      }, delay);
    },
    [],
  );

  const refreshSessions = useCallback(async () => {
    // Merge two sources so the dropdown shows historical sessions too — not
    // just whatever survives the in-memory reaper:
    //   - /api/sessions       → live sessions held by sessionManager
    //                           (freshest title from SSE, accurate `model`)
    //   - /api/sessions/all   → durable JSONL list with `lastModified` for
    //                           sorting and `customTitle` for renamed sessions
    //
    // Live wins on overlap. We sort by recency and keep the top 20 — the
    // dropdown links to /sessions for the long tail.
    //
    // IMPORTANT (2026-05-12): we deliberately do NOT use `summary` or
    // `firstPrompt` from the disk row as a title fallback. The SDK
    // computes `summary` as `customTitle || aiTitle || lastPrompt ||
    // summaryHint || firstPrompt`, so when the user hasn't renamed the
    // session, both fields collapse to prompt text — and tabs end up
    // labelled with a sentence the user typed instead of a name. Mirrors
    // the server-side `resolveSessionTitle` invariant. When no trusted
    // title exists, leave it null and `tabLabelFor` renders the id prefix.
    try {
      const [liveRes, diskRes] = await Promise.allSettled([
        fetch("/api/sessions"),
        fetch("/api/sessions/all?limit=25"),
      ]);

      let live: SessionInfo[] = [];
      if (liveRes.status === "fulfilled" && liveRes.value.ok) {
        const data = (await liveRes.value.json()) as unknown;
        if (Array.isArray(data)) live = data as SessionInfo[];
      }

      type DiskItem = {
        sessionId: string;
        /** Title persisted in our SQLite index (per-project `.claudius.db`).
         *  Set by `setSessionTitle` on every Claudius-side rename, even
         *  when the SDK's `renameSession` couldn't write the JSONL header
         *  yet. This is the authoritative signal that the user named the
         *  session — see the API route comment for the full rationale. */
        claudiusTitle?: string;
        /** Title persisted by the SDK in the JSONL header. Set by the
         *  TUI's `/rename`, by `renameSession` when it succeeds, and by
         *  the SDK's auto-derived `aiTitle`. Empty for sessions renamed
         *  before their first turn flushed to disk. */
        customTitle?: string;
        summary?: string;
        firstPrompt?: string;
        lastModified?: number;
        cwd?: string;
        /** Account profile the session is pinned to (`sessions.state`). */
        accountId?: string;
        accountLabel?: string;
      };
      let disk: DiskItem[] = [];
      if (diskRes.status === "fulfilled" && diskRes.value.ok) {
        const data = (await diskRes.value.json()) as {
          sessions?: unknown;
          accountsConfigured?: unknown;
        };
        if (Array.isArray(data.sessions)) disk = data.sessions as DiskItem[];
        // Piggybacks on a request we already make. Every surface that shows
        // an account badge hides it below 2 profiles, and this saves each of
        // them an independent /api/accounts round-trip.
        if (typeof data.accountsConfigured === "number") {
          setAccountsConfigured(data.accountsConfigured);
        }
      }

      const byId = new Map<string, SessionInfo>();
      // Seed with disk first so live entries can override cwd/model/title.
      for (const d of disk) {
        if (!d.sessionId) continue;
        // Trusted sources only — see the IMPORTANT note at the top of
        // this callback. Prefer our DB title (claudiusTitle) over the
        // SDK's customTitle since the DB write survives the JSONL-not-
        // yet-flushed window; never use summary/firstPrompt as a title
        // because those collapse to prompt text.
        const title =
          (d.claudiusTitle && d.claudiusTitle.trim()) ||
          (d.customTitle && d.customTitle.trim()) ||
          null;
        byId.set(d.sessionId, {
          id: d.sessionId,
          cwd: d.cwd,
          title,
          lastModified: d.lastModified,
          accountId: d.accountId,
          accountLabel: d.accountLabel,
        });
      }
      for (const l of live) {
        if (!l?.id) continue;
        const prev = byId.get(l.id);
        byId.set(l.id, {
          ...prev,
          ...l,
          // Live `title` is null until the user renames — fall back to
          // the trusted disk title (customTitle only, no prompt text).
          // When everything is null, `tabLabelFor` renders the id prefix.
          title: l.title ?? prev?.title ?? null,
          // Live-only entries (just spawned, no JSONL flush yet) get
          // "right now" so they bubble to the top of the recency sort.
          lastModified: prev?.lastModified ?? Date.now(),
        });
      }

      const sorted = [...byId.values()].sort(
        (a, b) => (b.lastModified ?? 0) - (a.lastModified ?? 0),
      );
      const top = sorted.slice(0, 20);
      // Always keep every live session present so the SessionTabs status
      // dot has a status field to read for tabs whose JSONL `lastModified`
      // is old enough that recency sort pushed them past the cutoff. A live
      // tab paints "running"/"idle"; without this fallback it would silently
      // revert to "background" and confuse the user.
      const liveIds = new Set(live.map((l) => l.id));
      const inTop = new Set(top.map((s) => s.id));
      const extras = sorted.filter((s) => liveIds.has(s.id) && !inTop.has(s.id));
      const merged = extras.length === 0 ? top : [...top, ...extras];

      setSessions(merged);
      // Return the merged list so visibility-change callers can reconcile
      // the active session's `pending` flag without racing on the next
      // render. Sessions state-setter above is the source of truth for
      // every other consumer; the return value is purely for in-flight
      // reads in the same callback.
      return merged;
    } catch {
      // ignore
      return [] as SessionInfo[];
    }
  }, []);

  // Re-pull the sessions list when the tab regains focus. Background tabs
  // may have started or finished turns while this client was asleep — without
  // this poke the SessionTabs status dots would freeze at whatever the
  // server returned on last refresh.
  //
  // Using `visibilitychange` (not `focus`) so a window getting moved between
  // monitors doesn't fire a spurious refresh, and so it actually catches the
  // common case of switching desktops / coming back from a long sleep.
  useEffect(() => {
    function onVis() {
      if (document.hidden) return;
      // Revive a dead stream FIRST, and synchronously — this is the common
      // shape of the bug: the socket dies while the tab is hidden (sleep,
      // network change, a dev-server rebuild), the user comes back minutes
      // or hours later, and the transcript is frozen at the moment of death
      // with no indication. Waiting out the backoff here would mean staring
      // at a stale chat for up to 30s after returning, so jump the queue:
      // cancel the armed retry, reset the backoff (this is a fresh user-
      // initiated attempt, not a continuation of the failed series) and
      // rebuild now.
      const liveId = sessionIdRef.current;
      const es = eventSourceRef.current;
      if (liveId && (!es || es.readyState === EventSource.CLOSED)) {
        cancelStreamRecovery();
        reconnectAttemptsRef.current = 0;
        rebindRef.current?.(liveId, { rebuildOnOpen: true });
      }
      void (async () => {
        const merged = await refreshSessions();
        // Reconcile the active session's `pending` flag against the
        // server's authoritative status. Symptom this addresses: the user
        // reported "sessions appear running while no work is happening,
        // refresh shows the agent was actually stopped." That's a
        // one-way drift — client believes running, server says idle —
        // typically caused by the EventSource silently dropping a
        // `turn_status: idle` event during a tab-hidden window (laptop
        // sleep, OS throttling, NAT idle timeout on the SSE socket). The
        // refresh above already pulls authoritative status; cheap to
        // also reconcile pending while we're here.
        //
        // We deliberately only flip TRUE → FALSE here. The opposite
        // direction (client idle, server running) would also need to
        // rehydrate any open ask-user / permission prompts and any
        // streaming state — refreshSessions doesn't fetch those, so
        // unilaterally flipping pending to true would leave the
        // StatusLine pulsing with no matching UI elsewhere. A future
        // fix for that direction needs a fuller resubscribe; out of
        // scope here per the reported bug.
        const id = sessionIdRef.current;
        if (!id) return;
        const active = merged.find((s) => s.id === id);
        if (!active) return;
        if (pendingRef.current && active.status !== "running") {
          setPendingTracked(false);
        }
      })();
    }
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
  }, [refreshSessions, setPendingTracked, cancelStreamRecovery]);

  // Safety-net poll for the same `turn_status: idle` drift the
  // visibility-change handler above addresses. That handler only fires
  // when the OS-level tab regains visibility — a user who stays focused on
  // Claudius for tens of minutes while the SSE silently drops an `idle`
  // event (NAT timeout, proxy buffering, an in-flight OS sleep that didn't
  // hide the tab) would otherwise watch the StatusLine and the tab dots
  // stay pinned at "Working" until they happened to switch desktops or
  // reload — the exact symptom the user reported ("sessions that are done
  // with work but keep the state running … if I leave the tab and get back
  // it updates the state or if I refresh also gets the right state").
  //
  // Covers two distinct surfaces, each with its own bias toward drift:
  //
  //   1. ACTIVE session — only source of `pending` is the EventSource at
  //      use-session.ts:~3226. A dropped `turn_status: idle` event leaves
  //      `pendingRef.current === true` and the StatusLine pulsing.
  //
  //   2. BACKGROUND tabs — no SSE of their own. Their dot in SessionTabs
  //      is driven by the polled list (`session.sessions`, written by
  //      `refreshSessions`), which only re-runs on the active session's
  //      `result` event, on visibilitychange, or on switchSession /
  //      createSession / rename. A background session that goes idle in
  //      between those triggers stays "Working" in the strip until one of
  //      them fires — and the active session being already-idle can starve
  //      every one of them indefinitely.
  //
  // The gate fires the poll if EITHER the active session believes it's
  // pending OR any session in the polled list still reads `running`. This
  // is deliberately a low-frequency safety net — a healthy SSE connection
  // delivers `turn_status: idle` within milliseconds and always wins; we
  // only need to catch the drift cases.
  //
  // `sessionsRef.current` is the live mirror of `sessions` (kept in sync
  // by the sibling effect at the ref's declaration site) so the closed-
  // over snapshot in this interval doesn't go stale across re-renders.
  // Gated on `!document.hidden` so the visibility-change handler owns the
  // tab-foregrounded case without us doubling up on setState.
  //
  // Same one-way contract as the visibility handler: TRUE → FALSE only.
  // The FALSE → TRUE direction (server says running, client says idle)
  // would also need to rehydrate any open ask-user / permission prompts
  // and any streaming state — `refreshSessions` doesn't fetch those, so
  // unilaterally flipping the active session to pending would leave the
  // StatusLine pulsing with no matching UI elsewhere. A missed turn
  // *start* signal therefore remains uncovered; the reported bug was a
  // false-positive "Working" badge, and that's what we fix here.
  //
  // 30 s cadence: long enough to be invisible in steady state; short
  // enough that a drift episode self-heals within one tip-rotation window
  // so the user never has to think about it.
  useEffect(() => {
    const timer = setInterval(() => {
      if (document.hidden) return;
      const anyBackgroundRunning = sessionsRef.current.some(
        (s) => s.status === "running",
      );
      if (!pendingRef.current && !anyBackgroundRunning) return;
      void (async () => {
        const merged = await refreshSessions();
        const id = sessionIdRef.current;
        if (!id) return;
        const active = merged.find((s) => s.id === id);
        if (!active) return;
        if (pendingRef.current && active.status !== "running") {
          setPendingTracked(false);
        }
      })();
    }, 30_000);
    return () => clearInterval(timer);
  }, [refreshSessions, setPendingTracked]);

  // Tear down in-flight UI markers when the turn ends. The activity rail and
  // the "Claude streaming…" indicator are driven by per-block "running" flags
  // cleared by their own terminal events (tool_result, message_stop). When a
  // turn ends abnormally — interrupt, aborted stream, or an SDK that skipped
  // the terminal event for a parallel subagent's tool — those never arrive and
  // the rail stays stuck "running" even though the session is idle. Sweep them
  // to idle on the authoritative turn-end signals (`result` / `turn_status:
  // idle`). Background work tracks its own liveness elsewhere (see idle-reconcile).
  const reconcileToIdle = useCallback(() => {
    setMessages((prev) => clearStreaming(prev));
    setToolHistory((prev) => sweepToolHistoryDone(prev, Date.now()));
    setToolProgress((prev) => (Object.keys(prev).length === 0 ? prev : {}));
  }, []);

  // Ref to the "load older pages until all task pills are visible" helper.
  // Populated after `loadOlder` is defined (see the useEffect below); the
  // task_snapshot handler in applyEvent calls it via this ref so it doesn't
  // need to close over `loadOlder` (which would widen the memo dependency
  // array and make applyEvent recreate on every loading-state change).
  // The second argument is the raw snapshot entries used as fallback data
  // when the original parent message was compacted away from the JSONL.
  const loadUntilTasksFoundRef = useRef<
    ((tasks: Array<{ toolUseId: string; entry: TaskSnapshotEntry }>) => Promise<void>) | null
  >(null);

  const applyEvent = useCallback(
    (ev: ServerEvent) => {
      if (replayDebugEnabled()) {

        console.log("[replay-debug] recv", summarizeEventForDebug(ev));
      }
      if (ev.type === "ready") {
        setReady(true);
        setTranscriptPath((prev) => nextTranscriptPath(prev, ev));
        setMainAgent(ev.agent ?? null);
        setAccount(ev.account ?? null);
        fallbackModelRef.current = ev.fallbackModel ?? null;
        return;
      }
      if (ev.type === "holder_changed") {
        setHolderTabId(ev.holderId);
        return;
      }
      if (ev.type === "claim_lost") {
        // U23a — another Claudius process took this session over and the
        // server closed its CLI here. Keep the transcript on screen, read-
        // only: no stream (it has nothing more to say), no recovery, nothing
        // bound, until "Take over".
        const lost = sessionIdRef.current;
        if (!lost) return;
        cancelStreamRecovery();
        eventSourceRef.current?.close();
        eventSourceRef.current = null;
        sessionIdRef.current = null;
        restingIdRef.current = lost;
        setRestingId(lost);
        ownedElsewhereRef.current = ev.owner;
        setOwnedElsewhere(ev.owner);
        // The CLI that asked is gone, and so is the stream that would settle
        // its prompts: a card left up covers the chat and answers to nobody.
        setPendingPermissions([]);
        setPendingAsks([]);
        setPendingElicitations([]);
        setPendingPlan(null);
        pendingPlanRef.current = null;
        setPendingTracked(false);
        return;
      }
      if (ev.type === "error") {
        setErrors((e) => [...e, ev.message]);
        if (ev.sessionEnded) setProcessExited(true);
        setPendingTracked(false);
        return;
      }
      if (ev.type === "todos_auto_cleared") {
        // Transient toast: server announces a system-initiated clear
        // (stale 24h sweep or all-completed turn-end). The toast
        // component watches `todosAutoCleared.id` to retrigger its
        // auto-dismiss timer on each fire, so a back-to-back clear is
        // not swallowed by an in-flight fade. `Date.now()` + a tiny
        // tie-breaker so the same-millisecond case still strictly
        // increments.
        setTodosAutoCleared((prev) => ({
          id: (prev?.id ?? Date.now()) + 1 > Date.now() ? (prev?.id ?? Date.now()) + 1 : Date.now(),
          reason: ev.reason,
          count: ev.count,
        }));
        return;
      }
      if (
        ev.type === "permission_request" ||
        ev.type === "ask_user_question" ||
        ev.type === "mcp_elicitation_request"
      ) {
        // Already answered here / settled: a re-emit on resubscribe can
        // race the answer's POST — don't bring the prompt back.
        if (promptGoneRef.current.has(ev.requestId)) return;
        if (ev.type === "permission_request") setPendingPermissions((prev) => enqueuePrompt(prev, ev));
        else if (ev.type === "ask_user_question") setPendingAsks((prev) => enqueuePrompt(prev, ev));
        else setPendingElicitations((prev) => enqueuePrompt(prev, ev));
        return;
      }
      if (ev.type === "prompt_settled") {
        // Answered in another tab, aborted with its tool call, or drained at
        // session end — drop it so this tab doesn't keep a dead prompt up.
        promptGoneRef.current.add(ev.requestId);
        if (ev.kind === "permission") setPendingPermissions((prev) => dropPrompt(prev, ev.requestId));
        else if (ev.kind === "ask") setPendingAsks((prev) => dropPrompt(prev, ev.requestId));
        else setPendingElicitations((prev) => dropPrompt(prev, ev.requestId));
        return;
      }
      if (ev.type === "loop_wakeups_cancelled") {
        // CC 2.1.346 — a user Stop ended the self-paced `/loop`'s pending
        // wake-up. Same marking as a `ScheduleWakeup { stop: true }`; the
        // `at` bound keeps a replay from ending a newer wake-up.
        setScheduledLoops((prev) => markWakeupsStopped(prev, ev.at));
        return;
      }
      if (ev.type === "feedback_survey") {
        setFeedbackSurvey(ev);
        return;
      }
      if (ev.type === "opus_overload_nudge") {
        setOpusOverloadNudge(ev);
        return;
      }
      if (ev.type === "long_context_credits_required") {
        setLongContextCreditsNudge(ev);
        return;
      }
      if (ev.type === "auth_failed_required") {
        setAuthFailedNudge(ev);
        return;
      }
      if (ev.type === "token_expiring_required") {
        setTokenExpiringNudge(ev);
        return;
      }
      if (ev.type === "mcp_needs_auth_notice") {
        // CC 2.1.193 — inject a transcript info pill pointing the user at /mcp.
        const count = ev.servers.length;
        const names = ev.servers.join(", ");
        const word = count === 1 ? "server needs" : "servers need";
        setSystemEntries((prev) => [
          ...prev,
          {
            uuid: crypto.randomUUID(),
            afterMessageUuid: lastAssistantUuidRef.current,
            kind: "info" as const,
            label: `MCP ${word} auth: ${names} · open /mcp to connect`,
          },
        ]);
        return;
      }
      if (ev.type === "mcp_disconnected_notice") {
        // CC 2.1.273 — inject a transcript info pill pointing the user at
        // /mcp when a server is observed `failed`. Deliberately worded as
        // "unavailable" rather than "disconnected": the pull-based status
        // check this proxies (see Session.noteMcpDisconnectedAtStartup())
        // can't distinguish a server that dropped mid-session and gave up
        // reconnecting from one that never connected in the first place
        // (bad command, dead URL, etc.) — "disconnected … reconnect" would
        // be factually wrong for the latter, much more common case.
        const count = ev.servers.length;
        const names = ev.servers.join(", ");
        const word = count === 1 ? "server is" : "servers are";
        setSystemEntries((prev) => [
          ...prev,
          {
            uuid: crypto.randomUUID(),
            afterMessageUuid: lastAssistantUuidRef.current,
            kind: "info" as const,
            label: `MCP ${word} unavailable: ${names} · open /mcp to check`,
          },
        ]);
        return;
      }
      if (ev.type === "tips") {
        setTips(ev.tips);
        setSpinnerVerbs(ev.spinnerVerbs ?? null);
        return;
      }
      if (ev.type === "queue:updated") {
        // Authoritative snapshot of the server-side queue. Replace local
        // state wholesale — we don't try to merge optimistic in-flight
        // edits because the server broadcasts back within milliseconds of
        // every mutation and conflict-free reconciliation matters more
        // than micro-snappy rearrangements.
        const next: QueuedMessage[] = ev.queue.map((q) => ({
          id: q.uuid,
          text: q.text,
          ...(q.hasImages ? { hasImages: true } : {}),
          ...(q.slash ? { slash: true } : {}),
          ...(q.fromSuggestion ? { fromSuggestion: true } : {}),
          ...(q.fromGoal ? { fromGoal: true } : {}),
          ...(q.heldByStop ? { heldByStop: true } : {}),
        }));
        writeQueueLocal(next);
        // Sends parked in the SDK's own command queue (asap mode /
        // "Send now"), which `ev.queue` never lists. Absent means the SDK
        // didn't report a count on the last result — fall back to 0 rather
        // than keeping a stale number on screen.
        setSdkQueuedTurns(ev.sdkQueuedTurns ?? 0);
        return;
      }
      if (ev.type === "session_recap") {
        setSessionRecap({
          status: "ready",
          text: ev.text,
          at: ev.at,
          origin: ev.origin,
          errorReason: null,
        });
        return;
      }
      if (ev.type === "session_recap_error") {
        // Only transition out of `loading` — never clobber a successful
        // `ready` from the very same session. Two-tab race example: tab B
        // fast-fails `rate_limited` (instant) while tab A's recap completes
        // and broadcasts a `session_recap` (~seconds). Both events fan out
        // to both tabs; if the error were applied unconditionally it'd
        // overwrite the freshly-rendered recap in whichever tab the events
        // happened to arrive in that order. Failed events are only useful
        // for the tab that issued the request.
        setSessionRecap((cur) => {
          if (cur.status !== "loading") return cur;
          if (ev.reason === "failed") {
            return {
              status: "error",
              text: null,
              at: null,
              origin: cur.origin,
              errorReason: ev.message ?? "failed",
            };
          }
          // For silent expected skips (disabled / no_history / rate_limited)
          // we drop back to idle — no banner, no error noise.
          return {
            status: "idle",
            text: null,
            at: null,
            origin: null,
            errorReason: null,
          };
        });
        return;
      }
      if (ev.type === "usage_snapshot") {
        // Authoritative cumulative totals from the server-side accumulator
        // (persisted per session — survives reloads, evictions and server
        // restarts). Replaces the local state WHOLESALE: it supersedes both
        // the mid-turn per-message estimates layered on below (assistant
        // branch) and anything rebuilt from the tail-sliced replay. Arrives
        // per-subscriber right after `replay_done` and live after every
        // `result`, so drift between snapshots is bounded to one turn.
        // Idempotent by construction (absolute values), so SSE reconnect
        // re-emits need no uuid dedupe.
        setUsage({ ...ev.usage });
        return;
      }
      if (ev.type === "plan_usage") {
        subscriptionTypeRef.current = ev.subscriptionType ?? null;
        setPlanUsage({
          subscriptionType: ev.subscriptionType,
          rateLimitsAvailable: ev.rateLimitsAvailable,
          rateLimits: ev.rateLimits ?? null,
          ...(ev.modelScoped ? { modelScoped: ev.modelScoped } : {}),
          // CC parity 2.1.251 — gateway spend limit, sibling of rateLimits.
          ...(ev.spendLimit ? { spendLimit: ev.spendLimit } : {}),
          // CC parity 2.1.236 — usage-credits ("extra usage") spend.
          ...(ev.extraUsage ? { extraUsage: ev.extraUsage } : {}),
          fetchedAt: ev.fetchedAt,
          stale: false,
        });
        return;
      }
      if (ev.type === "plan_usage_unavailable") {
        // A fetch attempt failed — flag whatever plan-usage data we're
        // already showing as stale (last-known, not live). Nothing to flag
        // if we've never had a successful fetch yet.
        setPlanUsage((prev) => (prev ? { ...prev, stale: true } : prev));
        return;
      }
      if (ev.type === "plan_approval_request") {
        const next: PendingPlan = {
          requestId: ev.requestId,
          toolUseId: ev.toolUseId,
          plan: ev.plan,
          ...(ev.raw ? { raw: ev.raw } : {}),
        };
        setPendingPlan(next);
        pendingPlanRef.current = next;
        return;
      }
      if (ev.type === "mode_changed") {
        setPermissionModeState(ev.mode);
        return;
      }
      if (ev.type === "effort_applied") {
        setAppliedEffort(ev.effort);
        // CC 2.1.312 — a pick that resolves back to the level in force (or a
        // model that takes no effort) leaves nothing to wait for.
        if (effortWaitRef.current.inForce !== null) {
          updateEffortWait(effortApplied(effortWaitRef.current, ev.effort));
        }
        return;
      }
      if (ev.type === "model_changed") {
        setModelState(ev.model ?? null);
        // When the switch came from a `/model` chat command (not the picker),
        // surface the "Your pick becomes the default for new sessions" notice.
        if (ev.source === "chat_command" && ev.model) {
          // CC 2.1.316 — the unknown-model warning sticks until dismissed, so
          // a reload replaying an old switch must not resurrect it, and each
          // server-minted warning id shows at most once. An already-handled
          // id means the POST response raised it first (keep that notice) or
          // the user dismissed it (keep it gone) — leave the notice alone.
          const warningId = ev.unrecognizedModelWarningId;
          if (!warningId || !handledUnknownModelWarningIdsRef.current.has(warningId)) {
            if (warningId) handledUnknownModelWarningIdsRef.current.add(warningId);
            const warning = !replayingRef.current ? ev.unrecognizedModelWarning : undefined;
            setChatCommandModelNotice({
              uuid: crypto.randomUUID(),
              model: ev.model,
              reason: "chat_command",
              ...(warning ? { unrecognizedModelWarning: warning } : {}),
            });
          }
        } else if (ev.source === "auto" && ev.model) {
          // Automatic fallback (SDK 0.3.251 PostModelSwitch hook) — this used
          // to swap the running model with no client-visible signal at all.
          setChatCommandModelNotice({ uuid: crypto.randomUUID(), model: ev.model, reason: "auto" });
        } else {
          // CC 2.1.316 — any other switch (picker, resume, sdk) to a
          // different model makes the "Switched to X" notice — and its sticky
          // unknown-model warning about X — stale. The same model (the
          // subscribe-time `sdk` re-emit) leaves it up.
          const next = ev.model ?? null;
          setChatCommandModelNotice((prev) => (prev && prev.model !== next ? null : prev));
        }
        // `"resume"` / `"sdk"` sources update the model pill (setModelState
        // above) without a toast — resume happens before the user is looking
        // at a live turn, and an external sdk/IDE caller setting the model
        // isn't a Claudius-initiated action worth interrupting the chat for.
        // CC 2.1.218 parity: announce a fast-mode capability change caused by
        // this switch (see `fastModeNowSupported`'s doc in lib/shared/events.ts).
        // CC 2.1.341 — the new model can't run fast mode, so it is off: drop
        // the toggle's "on" now instead of showing it until the next result.
        if (ev.fastModeNowSupported === false) setFastEnabled(false);
        if (ev.fastModeNowSupported !== undefined && ev.model) {
          setFastModeNotice({
            uuid: crypto.randomUUID(),
            kind: "model-switch",
            model: ev.model,
            nowSupported: ev.fastModeNowSupported,
          });
        }
        // CC 2.1.299 parity: the switch took the session out of auto mode
        // (the `mode_changed` that flips the pill arrived just before this).
        // Gated on `!replayingRef` — `model_changed` is buffered, and a
        // reload replaying a switch from an hour ago shouldn't re-announce it.
        if (ev.autoModeOffFor && !replayingRef.current) {
          setAutoModeOffNotice({ uuid: crypto.randomUUID(), model: ev.autoModeOffFor });
        }
        return;
      }
      if (ev.type === "advisor_disabled_on_model_change") {
        // Mirror the advisor clear so the SessionCard badge reflects "no
        // advisor" immediately without a round-trip to the GET endpoint.
        setAdvisorModelState(null);
        setAdvisorDisabledNotice({
          uuid: crypto.randomUUID(),
          previousAdvisor: ev.previousAdvisor,
          newModel: ev.newModel,
        });
        return;
      }
      if (ev.type === "account_changed") {
        // The user switched the global default account while this session was
        // live. Our credential is unchanged (pinned); what changed is whether
        // we're still the default — repaint the StatusLine badge.
        setAccount(ev.account);
        return;
      }
      if (ev.type === "agent_changed") {
        setMainAgent(ev.agent);
        return;
      }
      if (ev.type === "session_title") {
        setSessionTitle(ev.title ?? null);
        return;
      }
      if (ev.type === "goal_changed") {
        // Full goal-state snapshot — set, replaced, cleared, or achieved.
        // `goal === null` clears the banner; otherwise mirror the server's
        // achievement + summary so the banner can switch to its done state.
        setGoalState(
          ev.goal
            ? {
                text: ev.goal,
                achieved: Boolean(ev.achieved),
                summary: ev.summary ?? null,
                setAt: ev.setAt ?? null,
                achievedAt: ev.achievedAt ?? null,
                // CC 2.1.354 — an ended goal from an older server (no
                // `endedBy`) could only have been achieved.
                endedBy: ev.achieved ? (ev.endedBy === "limit" ? "limit" : "achieved") : null,
              }
            : null,
        );
        return;
      }
      if (ev.type === "session_snapshot") {
        // Server-side derived-state rehydration. Carries derived state
        // that lives upstream of the tail-replay window:
        //   - Latest TodoWrite payload (so the rail repopulates).
        //   - Last real user prompt (so the chat shows "what did I ask?"
        //     even when the prompt is buried under a long tool chain
        //     and the tail window dropped it off the top).
        if (Array.isArray(ev.todos)) setLatestTodos(coerceTodos(ev.todos));
        // Re-seed the chrome that only ever arrives on `system:init` — which
        // sits at buffer index ~1 and is sliced off the replay window on any
        // session longer than `tail`. Without this, reconnecting or
        // tab-switching into a long session leaves the slash-command picker
        // empty and the cwd badge blank on a perfectly healthy session.
        //
        // Guarded on non-empty exactly like the init branch: an empty list
        // means "the server has nothing to say about this", not "the session
        // genuinely has zero slash commands", and clobbering a populated list
        // with `[]` would be a regression rather than a rehydration.
        if (ev.init) {
          if (ev.init.slashCommands.length) setSlashCommands(ev.init.slashCommands);
          if (ev.init.agents.length) setAgents(ev.init.agents);
          if (ev.init.skills.length) setSkills(ev.init.skills);
          if (ev.init.cwd) setCwd(ev.init.cwd);
        }
        // Mirror the server's staleness flag. Optional on the wire — absent
        // means "unchanged", so only react when it's an explicit boolean.
        if (typeof ev.todosStale === "boolean") setTodosStale(ev.todosStale);
        const prompt = ev.lastUserPrompt;
        if (prompt && prompt.uuid && prompt.text) {
          // Inject the user message into the transcript if the SSE replay
          // didn't already deliver it. Dedupe by uuid so a later replay-
          // window fix or a history load doesn't double-render it.
          //
          // Insert in CHRONOLOGICAL position by `prompt.at`, not blind-
          // prepend. The previous prepend assumed the snapshot's prompt
          // was older than everything currently in the replay window — but
          // the snapshot is the server's most-recent prompt, and when the
          // SSE replay window happens to include an OLDER prompt while
          // missing the snapshot's, prepending puts a chronologically
          // NEWER bubble at array index 0. The pin walk and turn grouping
          // then disagree about which prompt is "latest" and the wrong
          // one ends up sticky-pinned. Inserting by timestamp keeps the
          // array chronological so downstream consumers (groupTurns,
          // lastUserUuid, the auto-scroll anchor) stay in agreement.
          //
          // Fallback: if `prompt.at` is missing, drop to the legacy
          // prepend — better than appending blindly, since "no timestamp"
          // is correlated with the original tail-truncation case where
          // the prompt really is older than the visible tail.
          setMessages((prev) => {
            if (prev.some((m) => m.uuid === prompt.uuid)) return prev;
            const newBubble: DisplayMessage = {
              uuid: prompt.uuid,
              role: "user",
              blocks: [{ kind: "text", text: prompt.text }],
              ...(typeof prompt.at === "number" ? { createdAt: prompt.at } : {}),
            };
            if (typeof prompt.at !== "number") {
              return [newBubble, ...prev];
            }
            // Find the first existing message that's strictly NEWER than
            // the snapshot — insert before it. Messages without a
            // timestamp are skipped (treated as "unknown position"), so
            // the snapshot doesn't get pushed past them either way.
            let insertAt = prev.length;
            for (let i = 0; i < prev.length; i++) {
              const at = prev[i]?.createdAt;
              if (typeof at === "number" && at > prompt.at) {
                insertAt = i;
                break;
              }
            }
            return [...prev.slice(0, insertAt), newBubble, ...prev.slice(insertAt)];
          });
        }
        return;
      }
      if (ev.type === "task_snapshot") {
        // Rehydrate subagent (Task) metadata + inner conversations persisted
        // server-side. These ride on transient SSE-only events (task_progress
        // / task_notification + parent_tool_use_id messages) that never reach
        // the JSONL, so a session rebuilt from disk loses them. We only fill
        // gaps: anything already restored from the buffer replay (a still-live
        // session) is fresher and wins — so this never clobbers live state and
        // never double-counts usage (the handler deliberately leaves `usage`
        // alone).
        setTasks((prev) => {
          let changed = false;
          const next = { ...prev };
          for (const t of ev.tasks) {
            // A replayed Workflow launch ack (a normal sdk event in the replay
            // window) may have re-seeded a provisional keyed by this task's
            // tool_use_id. The snapshot carries the authoritative real task, so
            // drop the placeholder to avoid a duplicate row (handles the
            // ordering where the ack replays before this snapshot; the reverse
            // order is covered by upsertProvisionalTask's real-task guard).
            if (t.toolUseId && next[t.toolUseId]?.provisional) {
              delete next[t.toolUseId];
              changed = true;
            }
            if (next[t.taskId]) continue;
            next[t.taskId] = {
              taskId: t.taskId,
              toolUseId: t.toolUseId,
              description: t.description ?? "(no description)",
              taskType: t.taskType,
              workflowName: t.workflowName,
              status: (t.status as TaskInfo["status"]) ?? "completed",
              totalTokens: t.totalTokens,
              toolUses: t.toolUses,
              durationMs: t.durationMs,
              summary: t.summary,
              error: t.error,
              resourceLinks: t.resourceLinks,
              reason: t.reason,
              outputFile: t.outputFile,
            };
            changed = true;
          }
          return changed ? next : prev;
        });
        setSubagentMessages((prev) => {
          let changed = false;
          const next = { ...prev };
          for (const t of ev.tasks) {
            if (!t.toolUseId) continue;
            if ((next[t.toolUseId]?.length ?? 0) > 0) continue;
            const built = buildSubagentMessages(t.innerMessages, t.toolUseId);
            if (built.length > 0) {
              next[t.toolUseId] = built;
              changed = true;
            }
          }
          return changed ? next : prev;
        });
        // If any persisted task pills live in a part of the transcript that's
        // beyond the current tail window (or were compacted away), make them
        // visible. Two paths:
        //   1. hasMoreAbove=true  → load older pages until the parent message
        //      arrives in the rendered list (normal "scrolled past tail" case).
        //   2. hasMoreAbove=false → the message no longer exists in history
        //      (SDK automatic compaction removed it). Synthesize a minimal
        //      assistant message carrying the tool_use block so the TaskBlock
        //      still renders with all the SQLite-recovered metadata and the
        //      inner conversation.
        {
          // Only recover GENUINELY orphaned tasks. `shouldRecoverOrphanTask`
          // excludes running tasks: on reattach to a live session the snapshot
          // can land before replay paints the running subagent's tool_use
          // block, and synthesizing a placeholder for it prepends a duplicate
          // pill ABOVE the user's prompt ("agent started before my message").
          // The live stream links the real pill by tool_use_id instead.
          const unlinked = ev.tasks
            .filter((t) => shouldRecoverOrphanTask(t, messagesRef.current))
            .map((t) => ({ toolUseId: t.toolUseId, entry: t }));
          if (unlinked.length > 0) {
            void loadUntilTasksFoundRef.current?.(unlinked);
          }
        }
        return;
      }
      if (ev.type === "turn_status") {
        // Authoritative "is the agent busy?" signal from the server. Fires
        // on transitions of `turnInFlight` / pending-prompt maps, and is
        // re-emitted after `replay_done` so a tab that attached mid-turn
        // (long Bash, slow tool) paints the StatusLine / tab dot correctly
        // even when no further assistant chunks arrive.
        setPendingTracked(ev.status === "running");
        // CC 2.1.212 — server-authoritative "blocked on a user prompt" signal.
        setNeedsInput(ev.status === "needs_input");
        // CC 2.1.275 — any turn-status transition means the server has taken
        // the message off our hands (it's running, needs input, or already
        // finished), so clear the "sent, not yet received" dimming.
        setMessages(clearPendingMessages);
        // Backgrounded work that runs while `status` reads "idle" (fire-and-
        // forget subagents / Workflows). Header uses it for the "Idle · N
        // running" cue. Absent on older payloads ⇒ 0.
        setBackgroundTasks(ev.backgroundTasks ?? 0);
        // Idle turn → clear any stuck "running" rail rows / streaming markers
        // (a tab attaching to an already-idle session gets this via the
        // server's turn_status re-emit on subscribe).
        if (ev.status === "idle") reconcileToIdle();
        return;
      }
      if (ev.type === "cwd_changed") {
        // The agent's effective working directory moved (typically into a git
        // worktree). Store the absolute path; StatusLine compares it against
        // the session root to decide whether to show the "worktree" badge. No
        // explicit exit-reset is needed: when the agent returns to the root,
        // this event fires with `cwd === root`, the stored value equals the
        // root, and the badge self-clears.
        setAgentCwd(ev.cwd);
        // CC 2.1.337 — only Claude's own `cd`, in transcript order, moves the
        // base for file links in the replies that follow it.
        if (ev.source === "cd") {
          const marker = { afterUuid: lastAssistantUuidRef.current || null, cwd: ev.cwd };
          setCwdMarkers((prev) => addCwdMarker(prev, marker));
        }
        return;
      }
      if (ev.type === "replay_done") {
        setReplaying(false);
        replayingRef.current = false;
        setHasMoreAbove(ev.hasMoreAbove);
        setCatchingUp(false);
        // The assistant-message handler marks every replayed message as
        // `streaming: true` and flips pending — that's correct for live
        // turns but wrong for historical ones. Reconcile here once the
        // replay window is over.
        setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
        setPendingTracked(false);
        // Recovery for in-flight interactive prompts. The server's
        // subscribe() re-emits these on attach, but in dev-mode HMR an
        // existing Session instance can stay bound to a pre-edit
        // prototype — the resolved API route below always picks up edits,
        // so this fetch is the belt to the subscribe()'s suspenders.
        const id = sessionIdRef.current;
        if (id) {
          void fetch(`/api/sessions/${id}/pending-prompts`)
            .then(async (res) => {
              if (!res.ok) return;
              const j = (await res.json().catch(() => ({}))) as {
                asks?: AskUserQuestionEvent[];
                permissions?: PermissionRequestEvent[];
                elicitations?: McpElicitationRequestEvent[];
              };
              if (sessionIdRef.current !== id) return; // user switched
              // Each list is the server's full pending set, oldest first —
              // merged into the queue, never replacing it (see
              // `mergeServerPrompts` for why). A list missing from the body
              // (older server) is simply skipped.
              const gone = promptGoneRef.current;
              const { asks, permissions, elicitations } = j;
              if (Array.isArray(asks)) setPendingAsks((prev) => mergeServerPrompts(prev, asks, gone));
              if (Array.isArray(permissions)) setPendingPermissions((prev) => mergeServerPrompts(prev, permissions, gone));
              if (Array.isArray(elicitations)) {
                setPendingElicitations((prev) => mergeServerPrompts(prev, elicitations, gone));
              }
            })
            .catch(() => {
              // Best-effort — the subscribe() path is the primary delivery.
            });
        }
        return;
      }
      if (ev.type !== "sdk") return;

      const msg = ev.message;

      if (msg.type === "assistant") {
        // A real assistant message means the request succeeded (with or
        // without prior retries) — clear any in-flight retry indicator so
        // the spinner tip doesn't keep announcing a retry that's over.
        setApiRetry((prev) => (prev ? null : prev));
        const beta = msg.message as {
          id?: string;
          content?: unknown;
          usage?: {
            input_tokens?: number;
            output_tokens?: number;
            cache_read_input_tokens?: number;
            cache_creation_input_tokens?: number;
            cache_creation?: {
              ephemeral_5m_input_tokens?: number;
              ephemeral_1h_input_tokens?: number;
            } | null;
          };
        };
        const sdkUuid = msg.uuid;
        // Anthropic message id, shared across every SDK split of one API
        // response. The SDK emits one `SDKAssistantMessage` per content block
        // with its own wrapper uuid but the same `message.id` — coalesce on
        // that id so [thinking, tool_use] renders as one bubble rather than
        // two. Fall back to the wrapper uuid when the inner id is missing
        // (defensive: synthetic events, older replays).
        const messageId = typeof beta.id === "string" && beta.id ? beta.id : sdkUuid;
        // For token / cost dedupe, key on `messageId` rather than the wrapper
        // uuid. Each split carries the full turn `usage` payload — keying on
        // wrapper uuid double-counts by the number of splits (a thinking +
        // tool_use response would count usage twice).
        const usageDedupKey = messageId;

        // Accumulate per-API-call token usage so the rail meters update
        // mid-turn (the `result` event only fires when the whole turn ends).
        // Counted before the subagent early-return so sub-agent tokens land
        // in the session total too. Cost is left alone — that needs the
        // pricing math the SDK does in its result event.
        if (beta.usage && !countedUsageRef.current.has(usageDedupKey)) {
          countedUsageRef.current.add(usageDedupKey);
          const u = beta.usage;
          // Estimate per-call cost so the `$` tile updates alongside the
          // token tiles. Superseded by the server's authoritative
          // `usage_snapshot` at turn-end (broadcast right after every SDK
          // `result`), which replaces the whole usage state. Falls back to
          // Sonnet pricing when the model is unknown, which is good enough
          // for a mid-turn indicator — the snapshot replaces it within a
          // few seconds anyway.
          const turnEstimate = costFromTokens(
            (beta as { model?: string }).model ?? modelRef.current ?? undefined,
            {
              input: u.input_tokens ?? 0,
              output: u.output_tokens ?? 0,
              cacheRead: u.cache_read_input_tokens ?? 0,
              cacheWrite5m: u.cache_creation_input_tokens ?? 0,
              cacheWrite1h: 0,
            },
          );
          setUsage((prev) => ({
            totalCostUsd: (prev?.totalCostUsd ?? 0) + turnEstimate,
            numTurns: prev?.numTurns ?? 0,
            durationMs: prev?.durationMs ?? 0,
            durationApiMs: prev?.durationApiMs ?? 0,
            inputTokens: (prev?.inputTokens ?? 0) + (u.input_tokens ?? 0),
            outputTokens: (prev?.outputTokens ?? 0) + (u.output_tokens ?? 0),
            cacheReadInputTokens:
              (prev?.cacheReadInputTokens ?? 0) + (u.cache_read_input_tokens ?? 0),
            cacheCreationInputTokens:
              (prev?.cacheCreationInputTokens ?? 0) + (u.cache_creation_input_tokens ?? 0),
            modelUsage: prev?.modelUsage,
          }));
        }

        // SDK 0.3.323 — `supersedes` now also names the earlier messages this
        // one replaces after a response whose tool call could not be parsed
        // (previously refusal-fallback only). Evict them on arrival.
        const superseded = supersededUuidsOf(msg);
        if (superseded) {
          setMessages((prev) => evictSupersededMessages(prev, superseded));
          setSubagentMessages((prev) => evictSupersededFromRecord(prev, superseded));
        }
        const parent = (msg as { parent_tool_use_id?: string | null }).parent_tool_use_id ?? null;
        // SDK 0.3.214 — true when this split was truncated by an
        // interrupt/abort before the stream completed (content may end
        // mid-word). Forwarded to `upsertAssistantSplit` for both the
        // top-level and subagent paths below.
        const aborted = (msg as { aborted?: true }).aborted === true;
        const blocks = blocksFromSDKContent(beta?.content);
        // If we already have a streaming scratch keyed on this messageId, the
        // bubble's blocks are being assembled live from content_block_*
        // deltas — the terminal split's content is already represented there.
        // Append from terminal only when no scratch exists (replay path or
        // SDK builds without partials).
        const hasStreamScratch = (scratchRef.current.get(messageId)?.blocks.size ?? 0) > 0;
        if (parent) {
          // Subagent traffic — keep separate from the main transcript. Note:
          // the rate-limit-hit detection below this early-return is top-level
          // only, so a subagent that hits the wall shows bare prose without the
          // panel. Acceptable for now (the wall is a session-wide condition the
          // top-level turn surfaces too); revisit if subagents need it.
          setSubagentMessages((prev) => ({
            ...prev,
            [parent]: upsertAssistantSplit(
              prev[parent] ?? [],
              messageId,
              sdkUuid,
              blocks,
              hasStreamScratch,
              parent,
              ev.at,
              undefined,
              undefined,
              aborted,
            ),
          }));
          // CC 2.1.243 — record the model this subagent actually ran on, from
          // its forwarded assistant message (the task messages don't carry it).
          // Keyed to the task by its tool_use_id; set once.
          const subModel = (msg as { message?: { model?: string } }).message?.model;
          if (subModel) {
            setTasks((prev) => setTaskModelForToolUse(prev, parent, subModel));
          }
          // Don't override the main lastAssistantUuid — deltas anchor to top-level.
          return;
        }
        // CC 2.1.347 — main-thread only (after the subagent return above):
        // remember which TTL bucket this call's cache write used.
        const cacheTtl = promptCacheTtlFromUsage(beta.usage);
        if (cacheTtl) setObservedPromptCacheTtl(cacheTtl);
        // …and when it last touched the cache (real calls with a cache read or
        // write only; stream-start time preferred over this envelope's).
        const cacheTouchAt = promptCacheTouchAt({
          model: (beta as { model?: string }).model,
          usage: beta.usage,
          streamStartAt: promptCacheStreamStartRef.current.get(messageId),
          at: ev.at,
        });
        if (cacheTouchAt !== null) {
          setPromptCacheTouchedAt((prev) => (prev !== null && prev >= cacheTouchAt ? prev : cacheTouchAt));
        }
        // Hard rate-limit hit. The SDK reports the *wall* as an assistant
        // message ("You've hit your session limit · resets …") rather than a
        // structured `rate_limit_event`, so the rich `RateLimitPill` never
        // fires on its own and the user is left with bare prose and no next
        // step. Tag the bubble so it renders an inline actionable panel (CLI
        // `/rate-limit-options` parity: countdown + upgrade links). See
        // `AssistantMessage` / `RateLimitHitPanel`.
        //
        // Two detection paths (see `isRateLimitHitText`): the `error` field
        // live, the prose when replaying — `getSessionMessages` and the
        // `/transcript` route both strip `error` and the warning events.
        // Carried on the message (not a system pill) because the bubble is
        // built by three separate paths — this live one, resume replay, and
        // `synthesizeOlder` pagination — and only the message reaches them all.
        const assistantError = (msg as { error?: string }).error;
        const rateLimitHit =
          isRateLimitHitMessage(msg, blocks)
            ? rateLimitHitFromBlocks(
                blocks,
                lastRateLimitInfoRef.current,
                fallbackModelRef.current,
                subscriptionTypeRef.current,
              )
            : undefined;
        // Opus-4 high-demand banner: backend emits the CTA as assistant prose
        // (no `error` field, no structured event), so it's prose-only on both
        // live and replay paths. Tagging the bubble lets `AssistantMessage`
        // render the inline `OpusHighDemandPanel` with the /model hint.
        const opusHighDemand = isOpusHighDemandText(blocks) ? true : undefined;
        // Model-unavailable notice: replace the SDK's "issue with the selected
        // model" prose with our actionable copy (use a different model + learn
        // more). The selected model isn't enabled for this account/region.
        const displayBlocks = rewriteModelUnavailableBlocks(blocks, assistantError);
        // CC 2.1.243 — a generic SDKAssistantMessageError frame (server_error,
        // billing_error, invalid_request, …) that isn't already handled by the
        // rate-limit panel gets error styling instead of rendering as plain
        // model prose.
        const errorTag =
          assistantError && assistantError !== "rate_limit" ? assistantError : undefined;
        lastAssistantUuidRef.current = messageId;
        setMessages((prev) =>
          upsertAssistantSplit(
            prev,
            messageId,
            sdkUuid,
            displayBlocks,
            hasStreamScratch,
            undefined,
            ev.at,
            rateLimitHit,
            opusHighDemand,
            aborted,
            errorTag,
          ),
        );
        setPendingTracked(true);

        // Activity-rail: surface thinking phases that arrived on the
        // terminal assistant split (i.e. JSONL replay on reload, or a
        // turn whose stream_event partials never reached this tab).
        // The live path adds the same key from `content_block_start` —
        // the dedup-by-id below means we don't double-insert. We mark
        // these "done" because by the time the terminal split lands the
        // thinking block is complete; for the live path the entry is
        // already present and is marked done by `message_stop`.
        for (let i = 0; i < blocks.length; i++) {
          const b = blocks[i];
          if (b.kind !== "thinking") continue;
          const thinkingId = `thinking:${messageId}:${i}`;
          setToolHistory((prev) => {
            if (prev.some((e) => e.toolUseId === thinkingId)) return prev;
            const entry: ToolHistoryEntry = {
              toolUseId: thinkingId,
              toolName: b.redacted ? "Thinking (encrypted)" : "Thinking",
              startedAt: Date.now(),
              done: true,
              endedAt: Date.now(),
              kind: "thinking",
            };
            return [entry, ...prev].slice(0, 100);
          });
        }
        // Activity-rail reducers: per-tool side effects.
        for (const b of blocks) {
          if (b.kind !== "tool_use") continue;

          // Tool history — record every tool_use exactly once, regardless of
          // whether downstream tool_progress events ever fire.
          setToolHistory((prev) => {
            if (prev.some((e) => e.toolUseId === b.id)) return prev;
            const entry: ToolHistoryEntry = {
              toolUseId: b.id,
              toolName: b.name,
              primaryArg: pickPrimaryArg(b.name, b.input),
              startedAt: Date.now(),
              parentToolUseId: parent,
            };
            return [entry, ...prev].slice(0, 100);
          });

          // ExitPlanMode is intercepted server-side in canUseTool — the
          // browser receives a `plan_approval_request` event instead, so the
          // tool_use block doesn't need any special handling here.

          // TodoWrite — capture the latest todos snapshot (legacy; kept for
          // backward compat with sessions predating the Task tools).
          if (b.name === "TodoWrite") {
            const raw = (b.input as { todos?: unknown }).todos;
            if (Array.isArray(raw)) setLatestTodos(coerceTodos(raw));
            // NOTE: do NOT optimistically clear `todosStale` here. A touch is
            // not progress — the runaway failure mode IS the model re-emitting
            // / growing the list without completing anything. The server flips
            // `todosStale` only on real progress (more items done, or pruned)
            // and broadcasts it via `session_snapshot`; we mirror that.
            continue;
          }

          // TaskCreate — add a pending todo keyed by tool_use_id; the real
          // task id arrives in the matching tool_result and will be promoted
          // there. Dedup by id so replayed streams don't create duplicates.
          if (b.name === "TaskCreate") {
            const inp = b.input as {
              subject?: unknown;
              description?: unknown;
              activeForm?: unknown;
            };
            const content = typeof inp.subject === "string" ? inp.subject : "";
            setLatestTodos((prev) => {
              if (prev.some((t) => t.id === b.id)) return prev;
              return [
                ...prev,
                {
                  id: b.id, // temp key; re-keyed on tool_result
                  content,
                  status: "pending",
                  activeForm: typeof inp.activeForm === "string" ? inp.activeForm : undefined,
                },
              ];
            });
            // No optimistic un-stale — adding an item isn't progress; the
            // server owns the `todosStale` flag (see the TodoWrite note above).
            continue;
          }

          // TaskUpdate — apply status/subject changes in-place by taskId.
          // Applied eagerly on tool_use (same pattern as CronDelete).
          if (b.name === "TaskUpdate") {
            const inp = b.input as {
              taskId?: unknown;
              subject?: unknown;
              status?: unknown;
            };
            const taskId = typeof inp.taskId === "string" ? inp.taskId : null;
            if (taskId) {
              setLatestTodos((prev) => {
                const idx = prev.findIndex((t) => t.id === taskId);
                if (idx === -1) return prev;
                const status = typeof inp.status === "string" ? inp.status : null;
                // Deleted tasks are removed from the list entirely.
                if (status === "deleted") return prev.filter((_, i) => i !== idx);
                const updated = { ...prev[idx] };
                if (status) updated.status = status;
                if (typeof inp.subject === "string" && inp.subject) updated.content = inp.subject;
                const copy = prev.slice();
                copy[idx] = updated;
                return copy;
              });
            }
            // The server re-evaluates progress at turn end and broadcasts the
            // authoritative `todosStale` — a completion there un-stales, a
            // status churn does not. We don't second-guess it client-side.
            continue;
          }

          // Edit / MultiEdit / Write — record the path for the Recent Edits widget.
          if (b.name === "Edit" || b.name === "MultiEdit" || b.name === "Write") {
            const fp = (b.input as { file_path?: unknown }).file_path;
            if (typeof fp === "string" && fp) {
              setRecentEdits((prev) => {
                if (prev.some((r) => r.toolUseId === b.id)) return prev;
                return [
                  { toolUseId: b.id, toolName: b.name, filePath: fp, startedAt: Date.now() },
                  ...prev,
                ].slice(0, 20);
              });
            }
            continue;
          }

          // Bash with run_in_background — track as a backgrounded shell.
          if (b.name === "Bash") {
            const inp = b.input as { command?: unknown; run_in_background?: unknown };
            if (inp.run_in_background === true && typeof inp.command === "string") {
              setBackgroundBashes((prev) => {
                if (prev[b.id]) return prev;
                const entry: BackgroundBash = {
                  toolUseId: b.id,
                  command: inp.command as string,
                  // Anchor to when the shell was originally launched. `ev.at` is
                  // the JSONL timestamp on replay (page refresh / tab switch) and
                  // the live broadcast time otherwise — using Date.now() here
                  // would restart the elapsed timer every time the event replays.
                  // Mirrors the scheduled-loops `startedAt` handling below.
                  startedAt: ev.at ?? Date.now(),
                };
                return { ...prev, [b.id]: entry };
              });
            }
            continue;
          }

          // KillBash — mark the matching bash entry as killed.
          if (b.name === "KillBash") {
            const sid = (b.input as { shell_id?: unknown; bash_id?: unknown }).shell_id ??
              (b.input as { bash_id?: unknown }).bash_id;
            if (typeof sid === "string") {
              setBackgroundBashes((prev) => {
                // shell_id may be a SDK-side id (not the tool_use_id) — try
                // both: exact tool_use_id match, else best-effort by command
                // start substring.
                if (prev[sid]) {
                  return { ...prev, [sid]: { ...prev[sid], killed: true } };
                }
                return prev;
              });
            }
            continue;
          }

          // CronCreate — store a *pending* entry keyed by tool_use_id; the
          // matching tool_result carries the real cron id and humanSchedule,
          // and that's where we re-key into the active loops map. We seed the
          // entry here so the rail can show "Arming…" the instant the tool
          // fires (before its result lands).
          if (b.name === "CronCreate") {
            const inp = b.input as {
              cron?: unknown;
              prompt?: unknown;
              recurring?: unknown;
            };
            const cron = typeof inp.cron === "string" ? inp.cron : "";
            const prompt = typeof inp.prompt === "string" ? inp.prompt : "";
            if (cron) {
              setScheduledLoops((prev) => {
                if (prev[b.id]) return prev;
                // Also skip if this same tool_use was already promoted
                // to its real cron id under a *different* map key by an
                // earlier tool_result. Without this scan, a replayed
                // CronCreate would re-create the pending entry beside
                // the promoted one — two chips for one loop.
                for (const v of Object.values(prev)) {
                  if (v.toolUseId === b.id) return prev;
                }
                const entry: ScheduledLoop = {
                  kind: "cron",
                  id: b.id, // re-keyed to real cron id on tool_result
                  toolUseId: b.id,
                  cron,
                  humanSchedule: null,
                  delaySeconds: null,
                  prompt,
                  // CronCreateInput.recurring: "true (default)" — omitted means recurring.
                  recurring: inp.recurring !== false,
                  durable: false,
                  // CC 2.1.330 — copied from a fork's source session: that
                  // session's loop, not this one's (see `isForkedCopy`).
                  ...(isForkedCopy(msg) ? { inherited: true } : {}),
                  // Anchor to when the loop was originally armed (the
                  // SSE event's `at` is the JSONL timestamp on replay,
                  // or the live broadcast time otherwise). Using
                  // Date.now() here would reset the countdown on every
                  // page refresh. See `lib/server/session.ts`
                  // `trackScheduledLoops` for the matching server-side
                  // logic — keep these in sync.
                  startedAt: ev.at ?? Date.now(),
                };
                return { ...prev, [b.id]: entry };
              });
            }
            continue;
          }

          // CronDelete — mark the matching loop as cancelled. The agent
          // calls this when the user (or this UI's Cancel button) asks to
          // stop a loop. We don't actually remove the entry — leaving it
          // visible with a "cancelled" tone gives the user closure.
          if (b.name === "CronDelete") {
            const idRaw = (b.input as { id?: unknown }).id;
            const id = typeof idRaw === "string" ? idRaw : null;
            if (id) {
              setScheduledLoops((prev) => {
                if (!prev[id]) return prev;
                return { ...prev, [id]: { ...prev[id], cancelled: true } };
              });
            }
            continue;
          }

          // ScheduleWakeup — one-shot dynamic wake-up. There's no result-side
          // id to bind (the tool returns nothing useful), so we key by the
          // tool_use_id itself. Lives in the rail until either replaced by
          // the next ScheduleWakeup or the session ends.
          if (b.name === "ScheduleWakeup") {
            // CC 2.1.295 parity — `stop: true` ends the self-paced loop; it
            // is not a new arm. Flip the pending wake-up to "cancelled" (the
            // same notice a CronDelete gives a cron chip) instead of letting
            // the supersede step below drop it silently and insert a blank
            // ghost chip in its place.
            // Idempotent on replay: a stop is applied once (by tool_use id),
            // and only to wake-ups armed at or before it — a tail replayed on
            // SSE reconnect must not cancel a newer, still-live wake-up.
            if (isScheduleWakeupStop(b.input)) {
              if (!appliedWakeupStopsRef.current.has(b.id)) {
                appliedWakeupStopsRef.current.add(b.id);
                const stopAt = ev.at ?? Date.now();
                setScheduledLoops((prev) => markWakeupsStopped(prev, stopAt));
              }
              continue;
            }
            const inp = b.input as {
              delaySeconds?: unknown;
              reason?: unknown;
              prompt?: unknown;
              noop?: unknown;
            };
            const delay = typeof inp.delaySeconds === "number" ? inp.delaySeconds : null;
            const prompt = typeof inp.prompt === "string" ? inp.prompt : "";
            const reason = typeof inp.reason === "string" ? inp.reason : undefined;
            // `noop` (SDK 0.3.245) — the agent reporting a tick that changed
            // nothing. Per-tick, so the run length has to be accumulated as
            // each wake-up supersedes the last (mirrors `trackScheduledLoops`).
            const noop = inp.noop === true;
            setScheduledLoops((prev) => {
              // Dedup: if we've already tracked this exact tool_use,
              // don't reset its startedAt by re-running the "delete
              // prior wake-ups" step. Replays of the same SSE event
              // (page refresh, tab switch) must be idempotent or the
              // chip's countdown jumps back to the full delay every
              // time. The first observation already captured the real
              // arming time via `ev.at`.
              if (prev[b.id]) return prev;
              // Replace any prior pending wake-up — dynamic-mode loops chain
              // one wake-up per turn, so only the latest is "armed". Inherit
              // the quiet streak from the entry being superseded; a tick that
              // did something resets it to 0.
              const next: Record<string, ScheduledLoop> = {};
              let noopStreak = 0;
              for (const [k, v] of Object.entries(prev)) {
                if (v.kind === "wakeup" && !v.cancelled) {
                  if (noop) noopStreak = Math.max(noopStreak, (v.noopStreak ?? 0) + 1);
                  continue;
                }
                next[k] = v;
              }
              // A first quiet tick with no predecessor is still a streak of one.
              if (noop && noopStreak === 0) noopStreak = 1;
              const entry: ScheduledLoop = {
                kind: "wakeup",
                id: b.id,
                toolUseId: b.id,
                cron: null,
                humanSchedule: null,
                delaySeconds: delay,
                prompt,
                reason,
                recurring: false,
                durable: false,
                // Original arming time — JSONL timestamp on replay, live
                // broadcast time otherwise. Critical for countdown
                // stability across reloads (see server-side
                // `trackScheduledLoops` for the matching logic).
                startedAt: ev.at ?? Date.now(),
                ...(noop ? { noop: true, noopStreak } : {}),
                // CC 2.1.330 — a wake-up copied from a fork's source session.
                ...(isForkedCopy(msg) ? { inherited: true } : {}),
              };
              next[b.id] = entry;
              return next;
            });
            continue;
          }
        }
        return;
      }

      if (msg.type === "stream_event") {
        const sm = msg as {
          uuid: string;
          parent_tool_use_id?: string | null;
          event: {
            type: string;
            index?: number;
            content_block?: SDKContentBlock;
            delta?: { type: string; text?: string; thinking?: string; partial_json?: string };
            message?: { id?: string };
          };
        };
        const evt = sm.event;
        // Anchor partials on the inner Anthropic `message.id`, not on the
        // SDK wrapper uuid — those wrappers are minted PER stream_event and
        // PER terminal split, so they don't match each other and don't match
        // across deltas. Capture the message.id from `message_start` and
        // hold it per-scope until `message_stop`, then key the scratch and
        // bubble lookup on that id. The eventual `SDKAssistantMessage`
        // splits carry the same id directly, so the assistant-handler and
        // this branch land on the same bubble.
        const subagentParent = sm.parent_tool_use_id ?? null;
        const scopeKey = subagentParent ?? "";
        if (evt.type === "message_start" && evt.message?.id) {
          // CC 2.1.312 — a new main-thread request went out, and it carries
          // the newly picked effort, so the "may wait" note no longer applies.
          // A subagent's requests run at their own effort and don't count.
          if (subagentParent === null && effortWaitRef.current.inForce !== null) {
            updateEffortWait(effortRequestStarted(effortWaitRef.current));
          }
          scopeMessageIdRef.current.set(scopeKey, evt.message.id);
          // CC 2.1.347 — the cache is refreshed when the request is served, so
          // remember when the main-thread stream started for the chip.
          if (subagentParent === null && typeof ev.at === "number") {
            promptCacheStreamStartRef.current.set(evt.message.id, ev.at);
          }
          // Initialize a (possibly empty) scratch so subsequent
          // content_block_start events have a slot. No bubble yet — we wait
          // for the first content_block_start so an empty placeholder bubble
          // doesn't flash.
          if (!scratchRef.current.has(evt.message.id)) {
            scratchRef.current.set(evt.message.id, { blocks: new Map() });
          }
          return;
        }
        // Resolve anchor from the per-scope map. Fall back to sm.uuid for
        // defensive coverage — message_start may be missing from a buffer
        // window that started mid-message after a reconnect.
        const anchor = scopeMessageIdRef.current.get(scopeKey) ?? sm.uuid;
        if (!anchor) return;
        let scratch = scratchRef.current.get(anchor);
        if (!scratch) {
          scratch = { blocks: new Map() };
          scratchRef.current.set(anchor, scratch);
        }
        if (evt.type === "content_block_start" && typeof evt.index === "number" && evt.content_block) {
          const cb = evt.content_block;
          if (cb.type === "text")
            scratch.blocks.set(evt.index, { kind: "text", text: typeof cb.text === "string" ? cb.text : "" });
          else if (cb.type === "thinking" || cb.type === "redacted_thinking") {
            const redacted = cb.type === "redacted_thinking";
            scratch.blocks.set(evt.index, {
              kind: "thinking",
              text: cb.type === "thinking" && typeof cb.thinking === "string" ? cb.thinking : "",
              ...(redacted ? { redacted: true } : {}),
            });
            // Surface the thinking phase in the right-pane Tools list as a
            // synthetic spinner row. Keyed on `thinking:<msgId>:<idx>` so a
            // subsequent message_stop / replay can mark this exact entry
            // done without colliding with real tool_use ids. Skipped for
            // subagent turns — those don't push into the top-level tool
            // history today (only the parent Task tool_use is tracked).
            if (!subagentParent) {
              const thinkingId = `thinking:${anchor}:${evt.index}`;
              setToolHistory((prev) => {
                if (prev.some((e) => e.toolUseId === thinkingId)) return prev;
                const entry: ToolHistoryEntry = {
                  toolUseId: thinkingId,
                  toolName: redacted ? "Thinking (encrypted)" : "Thinking",
                  startedAt: Date.now(),
                  kind: "thinking",
                };
                return [entry, ...prev].slice(0, 100);
              });
            }
          } else if (cb.type === "tool_use") {
            const tu = cb as Extract<SDKContentBlock, { type: "tool_use" }>;
            scratch.blocks.set(evt.index, { kind: "tool_use", toolUseId: tu.id, toolName: tu.name, partialJson: "" });
          }
        } else if (evt.type === "content_block_delta" && typeof evt.index === "number" && evt.delta) {
          const slot = scratch.blocks.get(evt.index);
          if (!slot) return;
          if (evt.delta.type === "text_delta" && evt.delta.text) slot.text = (slot.text ?? "") + evt.delta.text;
          else if (evt.delta.type === "thinking_delta" && evt.delta.thinking)
            slot.text = (slot.text ?? "") + evt.delta.thinking;
          else if (evt.delta.type === "input_json_delta" && evt.delta.partial_json)
            slot.partialJson = (slot.partialJson ?? "") + evt.delta.partial_json;
        } else if (evt.type === "content_block_stop" && typeof evt.index === "number" && evt.content_block) {
          // Some SDK builds emit the final block payload here rather than
          // streaming deltas through the whole turn (notably for short
          // thinking blocks). Fold the stop payload into the slot if the
          // deltas didn't fill it.
          const cb = evt.content_block;
          const slot = scratch.blocks.get(evt.index);
          if (
            slot &&
            slot.kind === "thinking" &&
            !slot.text &&
            cb.type === "thinking" &&
            typeof cb.thinking === "string"
          ) {
            // Narrow on the discriminator AND the field — the catch-all arm
            // of `SDKContentBlock` carries an `[k: string]: unknown` index
            // signature that poisons a bare `cb.thinking` access. The typeof
            // guard collapses it back to `string`.
            slot.text = cb.thinking;
          }
        } else if (evt.type === "message_stop") {
          if (subagentParent) {
            setSubagentMessages((prev) => ({
              ...prev,
              [subagentParent]: (prev[subagentParent] ?? []).map((m) =>
                m.uuid === anchor ? { ...m, streaming: false } : m,
              ),
            }));
          } else {
            setMessages((prev) => prev.map((m) => (m.uuid === anchor ? { ...m, streaming: false } : m)));
            // Close out any synthetic thinking rows owned by this message —
            // their id namespace is `thinking:<anchor>:<idx>`. Real tool_use
            // rows resolve via their tool_result; thinking has no result, so
            // we use message_stop as the falling edge.
            setToolHistory((prev) => {
              const prefix = `thinking:${anchor}:`;
              let changed = false;
              const next = prev.map((e) => {
                if (e.kind !== "thinking" || e.done) return e;
                if (!e.toolUseId.startsWith(prefix)) return e;
                changed = true;
                // Clear the live estimate on close — it's approximate and the
                // authoritative billed tokens come from the result's usage.
                return { ...e, done: true, endedAt: Date.now(), estimatedThinkingTokens: undefined };
              });
              return changed ? next : prev;
            });
          }
          // Release the scope so the next message_start in this scope mints
          // a fresh anchor instead of inheriting the just-closed message's.
          if (scopeMessageIdRef.current.get(scopeKey) === anchor) {
            scopeMessageIdRef.current.delete(scopeKey);
          }
          return;
        } else {
          return;
        }
        const buildMerged = (existingBlocks: DisplayBlock[]): DisplayBlock[] => {
          const merged: DisplayBlock[] = [];
          const indices = [...scratch!.blocks.keys()].sort((a, b) => a - b);
          for (const i of indices) {
            const slot = scratch!.blocks.get(i)!;
            if (slot.kind === "text") merged.push({ kind: "text", text: slot.text ?? "" });
            else if (slot.kind === "thinking")
              merged.push({
                kind: "thinking",
                text: slot.text ?? "",
                ...(slot.redacted ? { redacted: true } : {}),
              });
            else if (slot.kind === "tool_use") {
              let parsed: Record<string, unknown> = {};
              try {
                parsed = slot.partialJson ? coerceToolInput(JSON.parse(slot.partialJson)) : {};
              } catch {
                parsed = { __partial: slot.partialJson ?? "" };
              }
              merged.push({
                kind: "tool_use",
                id: slot.toolUseId ?? "",
                name: slot.toolName ?? "",
                input: parsed,
              });
            }
          }
          // Preserve any tool_result already folded onto a tool_use we own —
          // the result lands via a separate `user`/`tool_result` event and
          // would otherwise get wiped on every scratch flush.
          const preservedResults = new Map<string, { content: string; isError?: boolean }>();
          // Same preservation for `startedAt` — the elapsed-time badge needs
          // a stable start, not one that resets every streamed delta.
          const preservedStartedAt = new Map<string, number>();
          for (const b of existingBlocks) {
            if (b.kind === "tool_use" && b.result) preservedResults.set(b.id, b.result);
            if (b.kind === "tool_use" && b.startedAt) preservedStartedAt.set(b.id, b.startedAt);
          }
          for (const b of merged) {
            if (b.kind === "tool_use" && preservedResults.has(b.id)) b.result = preservedResults.get(b.id);
            if (b.kind === "tool_use") b.startedAt = preservedStartedAt.get(b.id) ?? Date.now();
          }
          return merged;
        };
        if (subagentParent) {
          setSubagentMessages((prev) => {
            const list = prev[subagentParent] ?? [];
            const idx = list.findIndex((m) => m.uuid === anchor);
            if (idx === -1) {
              // Partial for a subagent whose terminal `assistant` hasn't
              // landed yet — seed a placeholder at the Anthropic message.id
              // so the eventual terminal splits land on the same bubble.
              const placeholder: DisplayMessage = {
                uuid: anchor,
                role: "assistant",
                blocks: buildMerged([]),
                streaming: true,
                parentToolUseId: subagentParent,
                ...(typeof ev.at === "number" ? { createdAt: ev.at } : {}),
              };
              return { ...prev, [subagentParent]: [...list, placeholder] };
            }
            const next = list.slice();
            next[idx] = { ...next[idx], blocks: buildMerged(next[idx].blocks) };
            return { ...prev, [subagentParent]: next };
          });
        } else {
          setMessages((prev) => {
            const idx = prev.findIndex((m) => m.uuid === anchor);
            if (idx === -1) {
              // Partial whose terminal `assistant` event hasn't landed yet
              // (the common path with includePartialMessages: true) — seed
              // a placeholder keyed on the Anthropic message.id so the
              // eventual terminal splits merge into this same bubble.
              const placeholder: DisplayMessage = {
                uuid: anchor,
                role: "assistant",
                blocks: buildMerged([]),
                streaming: true,
                ...(typeof ev.at === "number" ? { createdAt: ev.at } : {}),
              };
              // Keep the "latest top-level assistant" pointer in sync so
              // system pills (status, rate_limit) anchor under the active
              // bubble rather than the previous turn's.
              lastAssistantUuidRef.current = anchor;
              return [...prev, placeholder];
            }
            const next = prev.slice();
            next[idx] = { ...next[idx], blocks: buildMerged(next[idx].blocks) };
            return next;
          });
        }
        return;
      }

      if (msg.type === "user") {
        const inner = (msg as { message: { content?: unknown } }).message;
        const isSynthetic = (msg as { isSynthetic?: boolean }).isSynthetic === true;
        const parent = (msg as { parent_tool_use_id?: string | null }).parent_tool_use_id ?? null;
        const result = extractToolResult(
          inner?.content,
          (msg as { tool_use_result?: unknown }).tool_use_result,
          (msg as { tool_result_meta?: unknown }).tool_result_meta,
        );
        if (result) {
          // Tool results land on whichever tool_use carries that id, in main or subagent.
          const toolResult = {
            content: result.text,
            isError: result.isError,
            staged: result.staged,
            detached: result.detached,
            notRun: result.notRun,
            rejected: result.rejected,
            fetchStatus: result.fetchStatus,
            found: result.found,
          };
          setMessages((prev) =>
            prev.map((m) => ({
              ...m,
              blocks: m.blocks.map((b) =>
                b.kind === "tool_use" && b.id === result.tool_use_id
                  ? { ...b, result: toolResult }
                  : b,
              ),
            })),
          );
          // Subagent trails keep every untouched list / message / block by
          // reference (CC 2.1.301 — TaskBlock's memoized SubMessage relies on
          // it), so a result only re-renders the one message it lands on.
          setSubagentMessages((prev) => applyToolResultToTrails(prev, result.tool_use_id, toolResult));
          setToolProgress((prev) => {
            if (!(result.tool_use_id in prev)) return prev;
            const copy = { ...prev };
            delete copy[result.tool_use_id];
            return copy;
          });
          // Mark the tool_history entry done.
          setToolHistory((prev) => {
            const idx = prev.findIndex((e) => e.toolUseId === result.tool_use_id);
            if (idx === -1) return prev;
            const copy = prev.slice();
            copy[idx] = {
              ...copy[idx],
              done: true,
              endedAt: Date.now(),
              isError: result.isError,
              ...(result.notRun ? { notRun: true } : {}),
              ...(result.rejected ? { rejected: true } : {}),
            };
            return copy;
          });
          // Mark a tracked recent-edit as done (best-effort — toolUseId match).
          setRecentEdits((prev) => {
            const idx = prev.findIndex((r) => r.toolUseId === result.tool_use_id);
            if (idx === -1) return prev;
            const copy = prev.slice();
            copy[idx] = {
              ...copy[idx],
              done: true,
              isError: result.isError,
              ...(result.notRun ? { notRun: true } : {}),
              ...(result.rejected ? { rejected: true } : {}),
            };
            return copy;
          });
          // Reconcile subagent (Task) status off its tool_result. The SDK's
          // terminal `task_notification` isn't reliably delivered for parallel
          // subagents (and can arrive under a mismatched task_id), which left
          // the TaskBlock and the background-tasks rail stuck on "running"
          // after the agent had already finished. The tool_result on the Task
          // tool_use is the authoritative "subagent returned" signal. Skip
          // backgrounded tasks — their first tool_result is just a "started in
          // background" ack; their real completion rides on task_notification.
          // (Nested subagent Tasks live in subagentMessages, not the main
          // transcript, so the input lookup can miss them — `reconcileTasksOnToolResult`
          // also honours each task's own `isBackgrounded` flag as a fallback.)
          const taskToolBlock = findToolUseBlock(result.tool_use_id, messagesRef.current);
          setTasks((prev) =>
            reconcileTasksOnToolResult(
              prev,
              result.tool_use_id,
              result.isError,
              isBackgroundedToolUse(taskToolBlock, result.text),
            ),
          );
          // The Workflow tool returns a "started in background, here's the
          // runId" ack in ~0s, but the SDK's `task_started` for the underlying
          // `local_workflow` task can lag until the runtime spins up its first
          // agent — a dead-zone where the workflow is alive but the rail shows
          // nothing. Seed a provisional "running" row off the ack so "Tasks"
          // lights up immediately; `task_started` later replaces it (same
          // tool_use_id) with the real task, carrying the start time forward.
          if (taskToolBlock?.name === "Workflow" && !result.isError) {
            const meta = parseWorkflowMeta(
              (taskToolBlock.input as { script?: unknown }).script as string | undefined,
            );
            const toolUseId = result.tool_use_id;
            setTasks((prev) =>
              upsertProvisionalTask(prev, {
                taskId: toolUseId,
                toolUseId,
                description:
                  meta.description ??
                  (meta.name ? `Workflow ${meta.name}` : "Workflow running in background"),
                taskType: "local_workflow",
                workflowName: meta.name,
                status: "running",
                isBackgrounded: true,
                startedAt: Date.now(),
                provisional: true,
              }),
            );
          }
          // SDK 0.3.321 — a `CronDelete` whose id was the self-paced loop's
          // wake-up reports `endedLoopWakeup: true`. Wake-ups are keyed by
          // tool_use id in the rail, so the CronDelete branch on the tool_use
          // never matched; cancel the pending wake-up here. Applied once per
          // tool_use id (SSE tail replays) and only to wake-ups armed at or
          // before the delete.
          if (
            taskToolBlock?.name === "CronDelete" &&
            !result.isError &&
            readEndedLoopWakeup((msg as { tool_use_result?: unknown }).tool_use_result) &&
            !appliedWakeupStopsRef.current.has(result.tool_use_id)
          ) {
            appliedWakeupStopsRef.current.add(result.tool_use_id);
            const endedAt = ev.at ?? Date.now();
            setScheduledLoops((prev) => markWakeupsStopped(prev, endedAt));
          }
          // If this tool_result is the launch acknowledgement for a background
          // bash, extract the SDK-side `bash_id` so the viewer can stitch
          // subsequent BashOutput results.
          setBackgroundBashes((prev) => {
            const entry = prev[result.tool_use_id];
            if (!entry || entry.bashId) return prev;
            const m = result.text.match(/bash[_-]?(?:id)?[: ]+([\w-]+)/i);
            const bashId = m?.[1];
            if (!bashId) return prev;
            return { ...prev, [result.tool_use_id]: { ...entry, bashId } };
          });
          // Auto-backgrounded-on-timeout (SDK 0.3.210): the structured
          // `tool_use_result` sibling of `message.content` carries the raw
          // `BashOutput`, including `timedOutAfterMs` when the command hit
          // its timeout and was moved to background — regardless of
          // whether it was launched with `run_in_background`. Reuses
          // `taskToolBlock` resolved above (any tool_use lookup by id).
          if (taskToolBlock?.name === "Bash") {
            const toolUseResult = (msg as { tool_use_result?: unknown }).tool_use_result as
              | BashToolUseResult
              | undefined;
            const command = (taskToolBlock.input as { command?: unknown }).command;
            setBackgroundBashes((prev) =>
              applyBashAutoBackground(prev, {
                toolUseId: result.tool_use_id,
                command: typeof command === "string" ? command : "",
                toolUseResult,
                startedAt: ev.at ?? Date.now(),
              }),
            );
          }
          // CronCreate result — re-key the pending entry under the real cron
          // id and fold in `humanSchedule` / durability flags. The text shape
          // we parse against (recorded from a real session) looks like:
          //
          //   "Scheduled recurring job 1545ddb6 (Every minute). Session-only
          //    (not written to disk, dies when Claude exits). Auto-expires
          //    after 30 days. Use CronDelete to cancel sooner."
          //
          // (CC 2.1.330 raised that from 7 days; jobs made before still say 7.)
          //
          // If parsing fails (text shape changes), we leave the pending
          // entry in place keyed by tool_use_id — visible but with a
          // synthetic id. Better than dropping it on the floor.
          setScheduledLoops((prev) => {
            const pending = prev[result.tool_use_id];
            if (!pending || pending.kind !== "cron") return prev;
            if (result.isError) {
              const copy = { ...prev };
              delete copy[result.tool_use_id];
              return copy;
            }
            const idMatch = result.text.match(/job\s+([a-z0-9]+)\s*\(([^)]+)\)/i);
            const cronId = idMatch?.[1] ?? pending.toolUseId;
            const humanSchedule = idMatch?.[2] ?? null;
            const durable = !/session[- ]only/i.test(result.text);
            // SDK 0.3.299 — structured CronCreate output carries `nextFireAt`.
            const toolUseResult = (msg as { tool_use_result?: unknown }).tool_use_result;
            const nextFireAt = readCronNextFireAt(toolUseResult);
            // CC 2.1.330 / SDK 0.3.332 — whether it repeats and when a
            // recurring job ends. Same reads as the server — keep in sync.
            const recurring = readCronRecurring(toolUseResult, result.text) ?? pending.recurring;
            const maxAgeMs = recurring ? readCronMaxAgeMs(toolUseResult, result.text) : undefined;
            const promoted: ScheduledLoop = {
              ...pending,
              id: cronId,
              humanSchedule,
              durable,
              recurring,
              ...(nextFireAt !== undefined ? { nextFireAt } : {}),
              ...(maxAgeMs !== undefined ? { maxAgeMs } : {}),
            };
            const copy = { ...prev };
            delete copy[result.tool_use_id];
            copy[cronId] = promoted;
            return copy;
          });
          // TaskCreate result — re-key the pending entry (stored under tool_use_id)
          // to the real task id returned in the result payload `{ task: { id } }`.
          // On error, remove the pending entry so a stale placeholder isn't shown.
          setLatestTodos((prev) => {
            const pendingIdx = prev.findIndex((t) => t.id === result.tool_use_id);
            if (pendingIdx === -1) return prev;
            if (result.isError) return prev.filter((_, i) => i !== pendingIdx);
            try {
              const payload = JSON.parse(result.text) as { task?: { id?: string } };
              const realId = payload?.task?.id;
              if (!realId) return prev;
              const copy = prev.slice();
              copy[pendingIdx] = { ...copy[pendingIdx], id: realId };
              return copy;
            } catch {
              // Parsing failed; leave the temp-id entry rather than losing it.
              return prev;
            }
          });
          // TaskList result — rebuild the rail from the SDK's authoritative
          // task list. Self-heal after the rail desyncs (the auto-clear at
          // stop-reason "completed", the staleness auto-clear, or the user
          // hitting the Clear button can null `latestTodos` while the SDK
          // task store still has live items — then every subsequent
          // TaskUpdate is silently dropped by the gated branch above and
          // the rail stays at 0 forever). Any TaskList call refreshes the
          // view from the source of truth. Uses the already-resolved
          // `taskToolBlock` (looked up above for the Task/Workflow rail
          // reconciliation) rather than a second findToolUseBlock pass.
          if (taskToolBlock?.name === "TaskList" && !result.isError) {
            const parsed = parseTaskListResult(result.text);
            if (parsed !== null) setLatestTodos(coerceTodos(parsed));
          }
          return;
        }
        // Subagent user-shaped message (typically the spawning prompt). Route to subagent.
        if (parent && inner) {
          const content = inner.content;
          // When a subagent's background task finishes, the engine wakes the
          // subagent with a parented <task-notification> wrapper. Drop it here
          // like the top-level filter below does — it's model context, not a
          // prompt, and the trail would otherwise show raw XML.
          if (isSyntheticTaskNotification(content)) return;
          let text = "";
          if (typeof content === "string") text = content;
          else if (Array.isArray(content)) {
            for (const c of content as Array<{ type?: string; text?: string }>) {
              if (c?.type === "text" && c.text) text += c.text;
            }
          }
          if (text) {
            const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
            setSubagentMessages((prev) => {
              const list = prev[parent] ?? [];
              if (list.some((m) => m.uuid === uuid)) return prev;
              return {
                ...prev,
                [parent]: [
                  ...list,
                  {
                    uuid,
                    role: "user",
                    blocks: [{ kind: "text", text }],
                    parentToolUseId: parent,
                    ...(typeof ev.at === "number" ? { createdAt: ev.at } : {}),
                  },
                ],
              };
            });
          }
          return;
        }
        // Surface user messages from a resumed transcript so the chat shows history.
        if (!isSynthetic && inner) {
          const content = inner.content;
          // The SDK synthesizes a "This session is being continued from a
          // previous conversation…" user-shaped record after a manual or
          // automatic compaction. It's flagged `isCompactSummary` on the JSONL
          // envelope (the disk-replay / resync paths see it), but the live
          // `query` iterator strips that flag — so we also match on content
          // shape. Rather than silently drop it like the other plumbing
          // filters below, surface a `compact_boundary` divider in its place:
          // on RESUME the SDK does not re-emit the live `system`/
          // `compact_boundary` event, so without this the user gets NO
          // indication the thread was compacted (and the summary itself used
          // to leak in as a user bubble via the session_snapshot path — see
          // the prompt filter in lib/shared/user-prompt.ts). Dedupe against an
          // existing compact_boundary entry sharing this anchor so a LIVE
          // compaction — which emits the system event AND this summary
          // back-to-back with no assistant message between them — shows a
          // single divider regardless of which arrives first.
          if (
            (msg as { isCompactSummary?: boolean }).isCompactSummary === true ||
            isCompactSummaryContent(content)
          ) {
            const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
            const anchor = lastAssistantUuidRef.current;
            // CC 2.1.347 — on resume this record is the only compaction marker;
            // the old cached prefix is gone, so drop the chip's timestamp.
            setPromptCacheTouchedAt(null);
            // The record content IS the full compaction summary — capture it so
            // the divider can expand it on demand (the CLI's ctrl+o view).
            let summaryText = "";
            if (typeof content === "string") summaryText = content;
            else if (Array.isArray(content)) {
              for (const c of content as Array<{ type?: string; text?: string }>) {
                if (c?.type === "text" && c.text) summaryText += c.text;
              }
            }
            summaryText = summaryText.trim();
            setSystemEntries((prev) =>
              mergeCompactBoundary(
                prev,
                uuid,
                anchor,
                summaryText ? { compactSummary: summaryText } : {},
              ),
            );
            return;
          }
          // Drop the remaining transcript-only plumbing the SDK flags on the
          // envelope — the <local-command-caveat> wrapper around slash runs
          // (isMeta) and any isVisibleInTranscriptOnly record. These were
          // authored by the SDK for the model's eyes only and carry no user
          // prose worth surfacing (the isCompactSummary case is handled above,
          // so it becomes a divider rather than being dropped here).
          if (isSdkInternalEnvelope(msg)) return;
          if (isLocalCommandCaveatContent(content)) return;
          // The CLI's image-downscale coordinate note. `isMeta` on disk, but
          // the live iterator drops the flag, so the envelope check above
          // misses it here and only here — it used to stream in as a user
          // bubble and then disappear on reload.
          if (isImageResizeNoteContent(content)) return;
          // Drop SDK-injected <task-notification> wrappers — they're context
          // for the model, not user-authored prose, and rendering them as a
          // user bubble surfaces XML the user didn't write. The matching
          // system `task_notification` event still updates the TaskBlock UI.
          if (isSyntheticTaskNotification(content)) {
            // CC 2.1.332 — "[VSCode] Fixed the chat showing no notice when a
            // background command, agent, workflow or monitor finished while
            // Claude was idle". A finished task's wrapper becomes a pill with
            // its summary (the bubble itself stays dropped).
            const notice = taskNotificationNotice(content);
            if (notice) {
              const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
              const anchor = lastAssistantUuidRef.current;
              setSystemEntries((prev) => {
                if (prev.some((e) => e.uuid === uuid)) return prev;
                return [...prev, { uuid, afterMessageUuid: anchor, kind: "info", label: notice }];
              });
            }
            return;
          }
          // Same idea for SDK-handled slash commands replayed from disk: a
          // prior `/compact` lives on in the JSONL as a user message, and
          // re-rendering it as user prose would re-introduce the echo bug on
          // reload. Render a small system pill instead — symmetric with the
          // live-send path's `slash_invoked` event.
          const slash = isSdkSlashUserMessage(content);
          if (slash) {
            const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
            const anchor = lastAssistantUuidRef.current;
            setSystemEntries((prev) => {
              if (prev.some((e) => e.uuid === uuid)) return prev;
              return [
                ...prev,
                {
                  uuid,
                  afterMessageUuid: anchor,
                  kind: "info",
                  label: `Ran ${slash.command}${slash.args ? ` ${slash.args}` : ""}`,
                },
              ];
            });
            return;
          }
          // CLI plumbing wrappers around a slash command run:
          //   <command-name>/X</command-name><command-message>…</command-message><command-args>…</command-args>
          //   <local-command-stdout>…</local-command-stdout>
          //   <local-command-stderr>…</local-command-stderr>
          // The subprocess sends these as user-role messages so the model can
          // see what command ran and what its output was. Render them as
          // assistant-side system pills so the user doesn't see XML in their
          // own bubble.
          const cli = parseSyntheticCliWrapper(content);
          if (cli) {
            // Drop control-plane confirmation chatter. The SDK echoes
            // `<local-command-stdout>Set model to <model>[<effort>]</local-command-stdout>`
            // whenever `setModel` or `applyFlagSettings({ effortLevel })`
            // fires — including when the change came from our own picker
            // (the SessionCard already mirrors the new model + effort, so
            // the pill is pure redundancy). Worse, on effort changes the
            // stdout says "Set model" even though only the effort moved,
            // which reads as a bug to the user. Suppress those specific
            // stdouts here. Other CLI stdout/stderr still surfaces as a
            // pill so legit slash-command output stays visible.
            //
            // Even though we suppress the pill, we must still sync the
            // model state: when the user types `/model X` directly in
            // the chat the picker never fires, so this stdout is the
            // only signal the client gets that the model changed. For
            // picker-driven changes the optimistic update already ran,
            // so calling setModelState again is a harmless no-op.
            if (
              cli.kind === "stdout" &&
              /^set\s+model\s+to\s+/i.test(cli.text)
            ) {
              // "Set model to <model>[<effort label>]" — capture the first
              // whitespace-delimited token then strip any trailing effort
              // suffix like "[medium effort]" or "[high]".
              const m = /^set\s+model\s+to\s+(\S+)/i.exec(cli.text);
              if (m?.[1]) {
                const rawModel = m[1].replace(/\[.*$/, "");
                if (rawModel) setModelState(rawModel);
              }
              return;
            }
            const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
            const anchor = lastAssistantUuidRef.current;
            let label: string;
            if (cli.kind === "command") {
              label = `Ran ${cli.command}${cli.args ? ` ${cli.args}` : ""}`;
            } else if (cli.kind === "stdout") {
              label = cli.text ? `CLI: ${cli.text}` : "CLI ran";
            } else {
              // stderr: surface as plain info with a "CLI error:" prefix; we
              // don't promote to a red ShieldAlert pill (that kind is reserved
              // for blocked tool calls — a slash that writes a warning to
              // stderr shouldn't look like a security alert).
              label = cli.text ? `CLI error: ${cli.text}` : "CLI error";
            }
            setSystemEntries((prev) => {
              if (prev.some((e) => e.uuid === uuid)) return prev;
              return [...prev, { uuid, afterMessageUuid: anchor, kind: "info", label }];
            });
            // CC 2.1.285 — a user message that leads with a quoted CC/IDE tag
            // still has its real text after the wrapper. Render that as a normal
            // user bubble instead of dropping it with the pill.
            // CC 2.1.334 — the trailing text can hold a paste wrapper too.
            const trailing = cli.trailing ? stripPastedContentTags(cli.trailing) : "";
            if (trailing.trim()) {
              // CC 2.1.295 — display-only id; Rewind maps it back to `uuid`
              // (the JSONL record) via forkableUuid before forking.
              const trailUuid = trailingBubbleUuid(uuid);
              setMessages((prev) => {
                if (prev.some((m) => m.uuid === trailUuid)) return prev;
                return [
                  ...prev,
                  { uuid: trailUuid, role: "user", blocks: [{ kind: "text", text: trailing }] },
                ];
              });
            }
            return;
          }
          // Rebuild text + image attachments together (see extractUserContent
          // for why we reconstruct [Image #N] tokens here). The bail is on
          // BOTH text and images so an image-only paste still produces a
          // bubble on replay — the previous text-only gate dropped it.
          const { text, images, reminderBodies } = extractUserContent(content);
          const uuid = (msg as { uuid?: string }).uuid ?? crypto.randomUUID();
          // Cross-turn `<system-reminder>` blocks the server prepended to this
          // user record (every-turn todos nudge, stale-todowrite, etc. — see
          // `lib/server/system-reminders.ts`). The live broadcast deliberately
          // omits them, but a session resumed cold from disk re-broadcasts the
          // JSONL copy with the wrappers intact. Lift each into its own
          // `system_reminder` pill anchored to the previous assistant message
          // so they render *above* the user bubble (mirrors the slash / compact
          // pill anchoring), instead of leaking the wrapper into the user's
          // own bubble.
          //
          // Derived uuid `${msgUuid}-reminder-${i}` keeps the entry stable
          // across watcher-driven `resyncFromDisk` re-fires: the same user
          // record can rebroadcast many times over a long session and we must
          // not multiply the pill on each one.
          if (reminderBodies.length > 0) {
            const anchor = lastAssistantUuidRef.current;
            setSystemEntries((prev) => {
              const next = prev.slice();
              for (let i = 0; i < reminderBodies.length; i++) {
                const entryUuid = `${uuid}-reminder-${i}`;
                if (next.some((e) => e.uuid === entryUuid)) continue;
                next.push({
                  uuid: entryUuid,
                  afterMessageUuid: anchor,
                  kind: "system_reminder",
                  label: "System reminder",
                  reminderBody: reminderBodies[i],
                });
              }
              return next;
            });
          }
          // SDK 0.3.205 — peer-authored turn (e.g. via the `SendMessage`
          // tool). Prefer the origin's decoded `body` (byte-exact with what
          // the model saw) over the re-parsed `text` when present — the
          // envelope-stripped body is authoritative, `text` is just our own
          // reconstruction of the wrapped content.
          const peerOrigin = extractPeerOrigin(msg);
          const displayText = peerOrigin?.body ?? text;
          if (displayText || images.length) {
            setMessages((prev) => {
              // Optimistic dedup: a fresh send seeded the bubble with the
              // composer's actual ordinals + uuids; don't replace it with our
              // replay-renumbered version when the SDK echo lands.
              if (prev.some((m) => m.uuid === uuid)) return prev;
              return [
                ...prev,
                {
                  uuid,
                  role: "user",
                  blocks: displayText ? [{ kind: "text", text: displayText }] : [],
                  ...(images.length ? { images } : {}),
                  ...(typeof ev.at === "number" ? { createdAt: ev.at } : {}),
                  ...(peerOrigin
                    ? { peer: toDisplayPeer(peerOrigin) }
                    : {}),
                },
              ];
            });
          }
        }
        return;
      }

      if (msg.type === "result") {
        setPendingTracked(false);
        // The turn is over (success or terminal error) — an in-flight retry
        // indicator would otherwise survive as a stale "still retrying" line
        // on the next render.
        setApiRetry((prev) => (prev ? null : prev));
        // Tear down in-flight UI markers first (rail tools / thinking rows /
        // "Claude streaming…") — the per-block close events may not all have
        // landed. Runs before the cost/usage processing below.
        reconcileToIdle();
        // The active session just transitioned running → idle. Pull a fresh
        // sessions list so the SessionTabs strip can repaint the non-active
        // tabs' status dots — they get no live signal of their own and would
        // otherwise stay stuck at whatever was true when the dropdown was
        // last opened.
        void refreshSessions();
        const anchor = lastAssistantUuidRef.current;
        if (anchor) setMessages((prev) => prev.map((m) => (m.uuid === anchor ? { ...m, streaming: false } : m)));
        const r = msg as {
          uuid?: string;
          subtype?: string;
          duration_ms?: number;
          duration_api_ms?: number;
          num_turns?: number;
          total_cost_usd?: number;
          usage?: {
            input_tokens?: number;
            output_tokens?: number;
            cache_read_input_tokens?: number;
            cache_creation_input_tokens?: number;
          };
          modelUsage?: Record<string, unknown>;
          fast_mode_state?: "off" | "cooldown" | "on";
          // SDK 0.3.219 — why fast mode can't serve right now. Absent when
          // nothing blocks it (see lib/shared/fast-mode.ts for the reason
          // catalog).
          fast_mode_disabled_reason?: string;
          // SDK 0.3.269 — set only on the automatic re-run of a turn that a
          // host restart interrupted mid-way. Claudius persists sessions to
          // SQLite and can resume the Node process independently of the
          // browser tab, so this is a real (if rare) path here, not just a
          // hosted-container concern.
          resume_reason?: string;
          // SDK 0.3.274 — set on the zeroed error result a stream-json run
          // (which is what Claudius's session process is) writes before
          // exiting on a known, fixable startup failure. Absent on every
          // other result and on startup failures without a known cause.
          startup_failure_reason?: string;
          // SDK 0.3.325 — set with `config_file_invalid`: the broken config
          // file and its backup as separate fields (never parse `errors`).
          invalid_config_file?: unknown;
        };
        if (r.fast_mode_state) {
          setFastModeState(r.fast_mode_state);
          setFastAwaitingEngine(false);
          // Mirror the reason alongside the state on every observation
          // (not just when a reason string is present) — otherwise a
          // recovery to "on", or a later cooldown that happens to omit the
          // field, would leave the StatusLine chip's tooltip showing a
          // stale reason from an earlier, unrelated cooldown. "on" always
          // clears it (nothing's blocking fast mode); off/cooldown mirrors
          // whatever this message reported, including absent → null.
          setFastModeDisabledReason(
            r.fast_mode_state === "on" ? null : (r.fast_mode_disabled_reason ?? null),
          );
          // Edge-detect fast-mode transitions for the transient toast. The
          // first observation just seeds the ref (no toast), so a session
          // that lands in cooldown via the replay buffer doesn't flash a
          // stale notice. Also gated on `!replayingRef` so a turn that
          // entered+exited cooldown during the replay window doesn't pop
          // mid-rehydrate. See FastModeNoticePanel for the scope note.
          const prev = prevFastModeStateRef.current;
          const next = r.fast_mode_state;
          if (prev !== null && prev !== next && !replayingRef.current) {
            if (next === "cooldown" && prev !== "cooldown") {
              setFastModeNotice({
                uuid: crypto.randomUUID(),
                kind: "cooldown",
                reason: r.fast_mode_disabled_reason,
              });
            } else if (next === "on" && prev === "cooldown") {
              setFastModeNotice({ uuid: crypto.randomUUID(), kind: "recovered" });
            }
          }
          prevFastModeStateRef.current = next;
        }

        // Idempotency: every SDK result event carries a uuid (see
        // SDKResultSuccess / SDKResultError). If we've already folded this
        // one into session state, the SSE stream is just replaying it — bail
        // out before double-counting cost/turns. No queue-drain call needed
        // here: the server's `flushQueueIfIdle()` already fired on this same
        // `result` and any pending queued message is on its way.
        if (r.uuid && seenResultUuidsRef.current.has(r.uuid)) {
          return;
        }
        if (r.uuid) seenResultUuidsRef.current.add(r.uuid);

        // SDK 0.3.269 — `resume_reason` marks the result of a turn that was
        // automatically re-run because a prior host restart interrupted it
        // mid-way (the CLI's CLAUDE_CODE_RESUME_INTERRUPTED_TURN rescue
        // path). Surface it as a transcript-anchored info pill so a user who
        // sees an unexplained repeated/continued turn after Claudius itself
        // restarted (e.g. a `bun run dev` reload, a service restart) knows
        // why, instead of wondering if their prompt silently duplicated.
        if (r.resume_reason) {
          // Narrowed to `string` here, but TS doesn't carry a member-access
          // narrow (`r.resume_reason`) across the closure below — capture it
          // in a local so the lookup stays typed instead of `string | undefined`.
          const resumeReason = r.resume_reason;
          setSystemEntries((prev) => [
            ...prev,
            {
              uuid: r.uuid ? `${r.uuid}-resumed` : crypto.randomUUID(),
              afterMessageUuid: anchor,
              kind: "info",
              label: "Turn resumed after interruption",
              detail: RESUME_REASON_LABELS[resumeReason] ?? resumeReason,
            },
          ]);
        }

        // SDK 0.3.274 — a known, fixable startup failure (org policy
        // conflict, unusable temp dir, missing shell tool, etc.) ended the
        // session before any turn ran. Surface the specific reason instead
        // of a bare "session failed" — the whole point of the field is to
        // let a host offer the fix instead of a blind retry.
        if (r.startup_failure_reason) {
          const reason = r.startup_failure_reason;
          const resultErrors = (msg as { errors?: string[] }).errors;
          const detail = STARTUP_FAILURE_REASON_LABELS[reason] ?? reason;
          const configFileNote =
            reason === "config_file_invalid" ? describeInvalidConfigFile(r.invalid_config_file) : "";
          setErrors((e) => [
            ...e,
            `Session failed to start: ${detail}.${configFileNote}${resultErrors?.length ? ` (${resultErrors[0]})` : ""}`,
          ]);
        }

        // Surface the spend-cap stop as a clear banner. When Options.maxBudgetUsd
        // is exceeded the SDK ends the turn with this result subtype instead of
        // continuing; without a message the turn would just stop silently.
        if (r.subtype === "error_max_budget_usd") {
          const spent = typeof r.total_cost_usd === "number" ? ` ($${r.total_cost_usd.toFixed(2)} spent)` : "";
          setErrors((e) => [
            ...e,
            `Session stopped: max budget reached${spent}. Raise the cap in workspace settings to continue.`,
          ]);
        }

        // A tracked /compact that never produced a `compact_boundary` failed
        // (or was a no-op) rather than succeeding. An error subtype means it
        // genuinely failed; surface that explicitly instead of letting the
        // "Compacting…" indicator quietly revert with no explanation (CC
        // 2.1.216 parity). Skip `error_max_budget_usd` — that's already
        // surfaced by its own clearer banner above; a second "Compaction
        // failed: error_max_budget_usd" would just be visual noise for the
        // same underlying stop.
        if (pendingCompactRef.current) {
          pendingCompactRef.current = false;
          if (r.subtype && r.subtype !== "success" && r.subtype !== "error_max_budget_usd") {
            const resultErrors = (msg as { errors?: string[] }).errors;
            const detail = resultErrors && resultErrors.length ? resultErrors[0] : r.subtype;
            setErrors((e) => [...e, `Compaction failed: ${detail}`]);
          }
        }

        // NO local cost folding here anymore. The old code added each
        // result's `total_cost_usd`/`num_turns`/durations onto the previous
        // state — but those fields are RUNNING TOTALS per SDK process in
        // streaming-input sessions ("read the latest result rather than
        // summing across results" — SDK docs), so summing over-counted every
        // turn after the first. The server now owns the accumulator
        // (persisted in `session_usage`, cross-process safe) and broadcasts
        // an authoritative `usage_snapshot` immediately after every result;
        // the handler above adopts it wholesale, superseding the mid-turn
        // per-message estimates layered on in the assistant branch.
        // Queue drain is server-driven now (see
        // `Session.flushQueueIfIdle()` in lib/server/session.ts); no client
        // trigger needed on result-event handling.
        return;
      }

      if (msg.type === "tool_progress") {
        // SDK 0.3.323 — a periodic heartbeat while a turn waits on long-running
        // hooks arrives as `tool_progress` with a `hook-` id and the hook event
        // as `tool_name`. It names no tool call we render, so keep it out of the
        // per-tool progress map (it would only accumulate dead entries).
        if (isHookHeartbeatToolProgress(msg as { tool_use_id?: unknown })) return;
        const info = toolProgressInfoFromSdkMessage(
          msg as {
            tool_use_id: string;
            tool_name: string;
            elapsed_time_seconds: number;
            parent_tool_use_id: string | null;
            description?: string;
            subagent_type?: string;
            subagent_retry?: {
              agent_id: string;
              attempt: number;
              max_retries: number;
              retry_delay_ms: number;
              error_status: number | null;
              error_category: string;
            };
          },
        );
        setToolProgress((prev) => ({ ...prev, [info.toolUseId]: info }));
        return;
      }

      if (msg.type === "system") {
        const sysAny = msg as { subtype?: string; uuid: string; [k: string]: unknown };
        const anchor = lastAssistantUuidRef.current;
        const baseEntry: Omit<SystemEntry, "kind" | "label"> = {
          uuid: sysAny.uuid,
          afterMessageUuid: anchor,
        };
        if (sysAny.subtype === "init") {
          // Normalize via the shared parser so the SDK→state mapping (incl.
          // the subagent `agents` list) is defensively typed and unit-tested
          // in one place rather than inline here. See lib/shared/parse-init.ts.
          const init = parseInitSystemMessage(sysAny);
          // A CLI (re)start resets the SDK's background-task set to empty and
          // emits nothing until the next membership change. Drop our snapshot
          // back to `null` (gate inactive) rather than empty, so any genuinely
          // live task on a resumed session isn't hidden before the first fresh
          // `background_tasks_changed` arrives.
          setLiveBackgroundTaskIds(null);
          if (init.slashCommands.length) setSlashCommands(init.slashCommands);
          if (init.agents.length) setAgents(init.agents);
          if (init.skills.length) setSkills(init.skills);
          if (init.cwd) setCwd(init.cwd);
          if (init.model) setModelState(init.model);
          if (init.permissionMode) setPermissionModeState(init.permissionMode);
          // SDK 0.3.219: init now carries a trustworthy `fast_mode_state`
          // (previously it could echo the spawn-time model's state after a
          // `/model` switch). Seed the StatusLine chip from it so the initial
          // paint doesn't have to wait for the first `result` message.
          // `prevFastModeStateRef` is intentionally left untouched here — the
          // edge-detector below still treats the first `result` observation
          // as the seed, so this can't spuriously fire a transition toast.
          if (init.fastModeState) setFastModeState(init.fastModeState);
          if (init.fastModeDisabledReason) setFastModeDisabledReason(init.fastModeDisabledReason);
          // SDK 0.3.234: correct the optimistic effort mirror from the
          // session's authoritative applied value (post env/session/org-cap/
          // model-support resolution). Only the three literal levels count —
          // `null` (no effort param for this model) or `undefined` (older
          // CLI, host that doesn't publish the field) leave the mirror
          // exactly as the user last set it via the picker.
          if (init.effort) setEffortState(init.effort);
          // Belt-and-braces advisor priming: the bind-time `GET /advisor`
          // is the *authoritative* source (returns the literal value the
          // SDK is honoring), but it can come back null on edge cases
          // (stale dev-server build that doesn't have the route, a
          // settings.json read failure, profile-dir divergence with
          // CLAUDE_CONFIG_DIR). The init message's `tools` array carries
          // a strong "advisor is on" signal — the SDK only registers the
          // `advisor` tool when one is configured. We *don't* know the
          // exact model id from init, so seed with `"(active)"` only if
          // our mirror is still null AND the SDK confirms the tool is
          // registered — the badge renders, just with a less specific
          // label, until the GET resolves and overwrites this with the
          // real id. Never *clears* the mirror on `advisorActive: false`;
          // POST-driven optimistic updates set the real value too, and
          // they should win.
          if (init.advisorActive) {
            setAdvisorModelState((prev) => prev ?? ADVISOR_ACTIVE_SENTINEL);
          }
          setSystemEntries((prev) =>
            appendCoalescedSystemEntry(prev, {
              ...baseEntry,
              kind: "init",
              label: `Session ready · ${init.model ?? ""}`,
              detail: `${init.tools.length} tools · ${init.slashCommands.length} commands · ${init.agents.length} agents`,
            }),
          );
          return;
        }
        if (sysAny.subtype === "hook_started") {
          const h = sysAny as { hook_id?: string; hook_name?: string; hook_event?: string };
          const event = h.hook_event ?? h.hook_name ?? "";
          // CC 2.1.271 — with includeHookEvents every PreToolUse/UserPromptSubmit
          // hook now streams; show the frequent ones as a transient status-line
          // indicator rather than flooding the transcript with a pill each.
          // The one-time lifecycle hooks keep their durable pill.
          if (hookEventGetsDurablePill(event, false)) {
            setSystemEntries((prev) => [
              ...prev,
              { ...baseEntry, kind: "hook_started", label: `Hook ${h.hook_name ?? event}` },
            ]);
          } else {
            runningHookIdRef.current = h.hook_id ?? null;
            setRunningHook({ event, startedAt: Date.now() });
          }
          return;
        }
        if (sysAny.subtype === "hook_response") {
          // CC 2.1.199: SessionStart/Setup/SubagentStart hooks that exit 2
          // (a blocking failure) previously had their stderr silently
          // swallowed — the SDK's `hook_response` message has always carried
          // a `stderr` field, but until now it went unread here. Surface it
          // whenever the hook didn't succeed so the failure reason is
          // visible instead of just a bare "→ error" pill.
          const h = sysAny as {
            hook_id?: string;
            hook_name?: string;
            hook_event?: string;
            exit_code?: number;
            outcome?: string;
            stderr?: string;
          };
          // CC 2.1.271 — clear the transient "Running <event> hook" indicator.
          if (h.hook_id && h.hook_id === runningHookIdRef.current) {
            runningHookIdRef.current = null;
            setRunningHook(null);
          }
          const failed = h.outcome === "error" || h.outcome === "cancelled";
          const stderr = failed && h.stderr?.trim() ? h.stderr.trim() : undefined;
          // Keep a durable pill for the one-time lifecycle hooks and for ANY
          // hook that failed (so the error is visible); a routine success of a
          // frequent hook just clears the indicator above with no pill.
          if (hookEventGetsDurablePill(h.hook_event ?? "", failed)) {
            // CC 2.1.257 — coalesce repeated identical hook-completion notices
            // onto one `×N` line (keyed on kind+label+anchor) instead of
            // stacking a pill per response, the same way init/status bursts fold.
            setSystemEntries((prev) =>
              appendCoalescedSystemEntry(prev, {
                ...baseEntry,
                kind: "hook_response",
                label: `Hook ${h.hook_name ?? ""} → ${h.outcome ?? "ok"}`,
                detail: typeof h.exit_code === "number" ? `exit ${h.exit_code}` : undefined,
                hookFailed: failed,
                hookStderr: stderr,
              }),
            );
          }
          return;
        }
        if (sysAny.subtype === "status") {
          const s = sysAny as { status?: string; compact_result?: unknown; compact_error?: unknown };
          // CC 2.1.336 — an automatic compaction that failed gets its own
          // warning line (the CLI's "Could not compact · try /compact" is
          // terminal-only). `info` rather than `status`, so compact verbosity
          // keeps it; repeats fold onto one ×N pill.
          if (isAutoCompactFailure(s, pendingCompactRef.current)) {
            setSystemEntries((prev) =>
              appendCoalescedSystemEntry(prev, {
                ...baseEntry,
                kind: "info",
                infoLevel: "warning",
                compactFailure: true,
                label: describeAutoCompactFailure(s.compact_error),
              }),
            );
            return;
          }
          // A compaction that then succeeds clears the earlier failure line:
          // the engine retries, and only a failure it didn't recover from
          // should stay in the chat.
          if (s.compact_result === "success") {
            setSystemEntries((prev) => (prev.some((e) => e.compactFailure) ? prev.filter((e) => !e.compactFailure) : prev));
          }
          // A cleared status (`status: null`, e.g. the end of a compaction)
          // has nothing to say; it used to leave an empty "Status:" pill.
          if (!s.status) return;
          setSystemEntries((prev) =>
            appendCoalescedSystemEntry(prev, {
              ...baseEntry,
              kind: "status",
              label: `Status: ${s.status}`,
            }),
          );
          return;
        }
        if (sysAny.subtype === "compact_boundary") {
          // Merge onto a single divider (deduped by anchor): a live compaction
          // emits this system event AND the synthesized continuation summary
          // (handled in the `user` branch above). This event carries the token
          // deltas / duration; the summary record carries the text. Whichever
          // lands first creates the divider and the other enriches it.
          const stats = normalizeCompactStats(
            (sysAny as { compact_metadata?: unknown; compactMetadata?: unknown }).compact_metadata ??
              (sysAny as { compactMetadata?: unknown }).compactMetadata,
          );
          pendingCompactRef.current = false;
          // CC 2.1.347 — the next request runs on the summary, not the old
          // cached prefix: stop counting down for it.
          setPromptCacheTouchedAt(null);
          setSystemEntries((prev) =>
            mergeCompactBoundary(
              // CC 2.1.336 — a compaction landed: drop any earlier failure line.
              prev.some((e) => e.compactFailure) ? prev.filter((e) => !e.compactFailure) : prev,
              baseEntry.uuid,
              baseEntry.afterMessageUuid,
              stats ? { compactStats: stats } : {},
            ),
          );
          return;
        }
        if (sysAny.subtype === "slash_invoked") {
          // Server-side breadcrumb for an SDK-handled slash command. We
          // render it as a small "Running /compact…" pill so the chat
          // doesn't go silent while the SDK works — the eventual outcome
          // (compact_boundary, init reload, etc.) lands as its own pill.
          const s = sysAny as { command?: string; args?: string };
          const cmd = (s.command ?? "").trim() || "/?";
          const args = (s.args ?? "").trim();
          if (cmd === "/compact" && !seenCompactSlashUuidsRef.current.has(sysAny.uuid)) {
            seenCompactSlashUuidsRef.current.add(sysAny.uuid);
            // Only track it if no other turn was already running — see
            // `pendingCompactRef`'s doc comment for why a mid-turn-queued
            // compact is intentionally left untracked rather than risking a
            // misattributed banner.
            if (!pendingRef.current) pendingCompactRef.current = true;
          }
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "info",
              label: `Running ${cmd}${args ? ` ${args}` : ""}…`,
            },
          ]);
          return;
        }
        if (sysAny.subtype === "task_started") {
          const t = sysAny as unknown as {
            task_id: string;
            tool_use_id?: string;
            description?: string;
            task_type?: string;
            workflow_name?: string;
            is_backgrounded?: boolean;
            spawn_depth?: number;
            ambient?: boolean;
            skip_transcript?: boolean;
          };
          // SSE ordering can deliver the Task's tool_result before this
          // task_started; seed the terminal status in that case so the pill
          // doesn't get stuck "running" after the tool_result reconciler has
          // already run and found no matching task.
          const startedBlock = t.tool_use_id
            ? findToolUseBlock(t.tool_use_id, messagesRef.current)
            : null;
          setTasks((prev) => {
            // A provisional row (seeded off a background launch ack) is keyed by
            // its tool_use_id; the real task arrives under a distinct task_id.
            // Drop the placeholder and carry its wall-clock start forward so the
            // ticking elapsed timer doesn't reset to 0 on the handoff.
            const { tasks: cleared, carriedStartedAt } = dropProvisionalForToolUse(
              prev,
              t.tool_use_id,
            );
            return {
              ...cleared,
              [t.task_id]: {
                taskId: t.task_id,
                toolUseId: t.tool_use_id,
                description: t.description ?? "(no description)",
                taskType: t.task_type,
                workflowName: t.workflow_name,
                status: seedTaskStatus(startedBlock),
                startedAt: carriedStartedAt ?? Date.now(),
                // SDK 0.3.238: a task registered in the background from
                // birth (e.g. a resumed subagent) never gets a follow-up
                // task_updated patch, so this is the only chance to seed
                // isBackgrounded. spawn_depth is likewise start-only.
                isBackgrounded: t.is_backgrounded,
                spawnDepth: t.spawn_depth,
                // SDK 0.3.247: housekeeping tasks the CLI doesn't surface as
                // user work. Seeded here; kept current by task_notification
                // and background_tasks_changed below.
                ambient: t.ambient,
                // CC 2.1.285 — Claude Code's own housekeeping tasks; folded
                // under a single "System tasks" group instead of one row each.
                skipTranscript: t.skip_transcript,
              },
            };
          });
          return;
        }
        if (sysAny.subtype === "task_updated") {
          const t = sysAny as unknown as {
            task_id: string;
            patch: {
              status?: TaskStatus;
              description?: string;
              error?: string;
              is_backgrounded?: boolean;
              // CC 2.1.271 — cumulative paused time for a usage-limit-paused
              // dynamic-workflow agent.
              total_paused_ms?: number;
            };
          };
          setTasks((prev) => {
            const existing = prev[t.task_id];
            if (!existing) return prev;
            return {
              ...prev,
              [t.task_id]: {
                ...existing,
                status: t.patch.status ?? existing.status,
                description: t.patch.description ?? existing.description,
                error: t.patch.error ?? existing.error,
                isBackgrounded: t.patch.is_backgrounded ?? existing.isBackgrounded,
                totalPausedMs: t.patch.total_paused_ms ?? existing.totalPausedMs,
              },
            };
          });
          return;
        }
        if (sysAny.subtype === "task_progress") {
          const t = sysAny as unknown as {
            task_id: string;
            description?: string;
            usage?: { total_tokens?: number; tool_uses?: number; duration_ms?: number };
            last_tool_name?: string;
            summary?: string;
          };
          setTasks((prev) => {
            const existing = prev[t.task_id];
            if (!existing) return prev;
            return {
              ...prev,
              [t.task_id]: {
                ...existing,
                description: t.description ?? existing.description,
                totalTokens: t.usage?.total_tokens ?? existing.totalTokens,
                toolUses: t.usage?.tool_uses ?? existing.toolUses,
                durationMs: t.usage?.duration_ms ?? existing.durationMs,
                lastToolName: t.last_tool_name ?? existing.lastToolName,
                summary: t.summary ?? existing.summary,
              },
            };
          });
          return;
        }
        if (sysAny.subtype === "task_notification") {
          const t = sysAny as unknown as {
            task_id: string;
            tool_use_id?: string;
            status: "completed" | "failed" | "stopped";
            summary?: string;
            output_file?: string;
            usage?: { total_tokens?: number; tool_uses?: number; duration_ms?: number };
            // SDK 0.3.334 — how long a shell task's command ran (shell tasks carry no `usage`).
            duration_ms?: number;
            ambient?: boolean;
            // SDK 0.3.257 — files an auto-backgrounded MCP tool call returned
            // by reference, joined to this notification via tool_use_id.
            resource_links?: TaskResourceLink[];
            // SDK 0.3.273 / 0.3.337 — set only when a resumed process closed
            // the task (worker-restart orphan, or unfinished at resume).
            reason?: TaskEndReason;
            // SDK 0.3.337 — only with reason "unfinished_at_resume" (no
            // task_started was sent): "local_agent" | "local_workflow".
            task_type?: string;
          };
          setTasks((prev) => {
            // Authoritative cleanup: a notification can arrive WITHOUT a prior
            // task_started (the task-status module exists precisely because
            // these events aren't reliably ordered/delivered). Drop the
            // provisional placeholder keyed by tool_use_id so it can't strand a
            // phantom "running" row forever, then settle the real task.
            const { tasks: cleared } = dropProvisionalForToolUse(prev, t.tool_use_id);
            const existing = cleared[t.task_id];
            const base: TaskInfo = existing ?? {
              taskId: t.task_id,
              toolUseId: t.tool_use_id,
              description: t.summary ?? "(unknown)",
              status: "completed",
              ambient: t.ambient,
              taskType: t.task_type,
            };
            return {
              ...cleared,
              [t.task_id]: {
                ...base,
                status: t.status,
                summary: t.summary ?? base.summary,
                totalTokens: t.usage?.total_tokens ?? base.totalTokens,
                toolUses: t.usage?.tool_uses ?? base.toolUses,
                durationMs: t.usage?.duration_ms ?? t.duration_ms ?? base.durationMs,
                // SDK 0.3.247: task_notification carries the authoritative
                // late/final ambient value — prefer it, but keep whatever
                // task_started already seeded when this notification omits it.
                ambient: t.ambient ?? base.ambient,
                resourceLinks: t.resource_links ?? base.resourceLinks,
                // CC 2.1.284 — the file holding what this task/Monitor printed.
                outputFile: t.output_file ?? base.outputFile,
                reason: t.reason ?? base.reason,
              },
            };
          });
          return;
        }
        if (sysAny.subtype === "background_tasks_changed") {
          // SDKBackgroundTasksChangedMessage (0.3.203): the authoritative set of
          // every live background task after a membership change. REPLACE
          // semantics — swap our whole liveness set for this payload. Ids only,
          // so this drives the independent `liveBackgroundTaskIds` gate, NOT the
          // `tasks` map. An empty `tasks` array is meaningful ("nothing live")
          // — it settles anything the rail still shows as running.
          const payload = sysAny as unknown as {
            tasks?: { task_id?: string; ambient?: boolean }[];
          };
          const entries = payload.tasks ?? [];
          const ids = new Set(
            entries
              .map((t) => t.task_id)
              .filter((id): id is string => typeof id === "string" && id.length > 0),
          );
          setLiveBackgroundTaskIds(ids);
          // SDK 0.3.247: this snapshot now also re-fires whenever an entry's
          // `ambient` flag flips, so it's the authoritative place to catch a
          // late change (not just membership). Only refresh tasks we already
          // know about — this is a level signal over an existing id space,
          // never a source for creating new rows.
          setTasks((prev) => {
            let changed = false;
            const next = { ...prev };
            for (const entry of entries) {
              if (typeof entry.task_id !== "string") continue;
              const existing = next[entry.task_id];
              if (!existing) continue;
              const ambient = entry.ambient === true;
              // `!!existing.ambient` normalizes a freshly-seeded `undefined`
              // (non-ambient tasks never get an explicit `ambient: false`
              // from task_started) to `false` before comparing — otherwise
              // the very first snapshot after every non-ambient task starts
              // would spuriously look like a "flip" and trigger a no-op update.
              if (!!existing.ambient === ambient) continue;
              next[entry.task_id] = { ...existing, ambient };
              changed = true;
            }
            return changed ? next : prev;
          });
          return;
        }
        // SDKThinkingTokensMessage (0.3.153): live token-count estimate emitted
        // during the redacted-thinking phase. Not a persistent chat entry —
        // attach the estimate to the most-recent open thinking row in the
        // Activity rail so users see a live token counter in the spinner.
        // `SDKThinkingTokensMessage` carries no `message_id`, so we target the
        // latest open thinking entry by heuristic (in practice at most one
        // thinking block is in flight at a time). SDK 0.3.260 adds
        // `user_message_uuid` (the triggering send's client uuid) to each
        // frame; forward it so `applyThinkingTokensEstimate` can prefer an
        // exact match over recency when a stale frame from an interrupted
        // turn races a freshly-opened row.
        if (sysAny.subtype === "thinking_tokens") {
          const tt = sysAny as unknown as { estimated_tokens: number; user_message_uuid?: string };
          if (typeof tt.estimated_tokens === "number") {
            setToolHistory((prev) =>
              applyThinkingTokensEstimate(prev, tt.estimated_tokens, tt.user_message_uuid),
            );
          }
          return;
        }
        // Automatic model-fallback announcement (Options.fallbackModel kicked in).
        // The SDK emits one of these for all fallback triggers: `overloaded`,
        // `model_not_found`, `permission_denied`, `server_error`, and
        // `last_resort` (the latter two added in SDK 0.3.174). The spawned
        // `claude` binary builds the human-readable `content` string the CLI
        // prints ("Switched to <new> because <old> is not available…"). Reuse
        // `content` verbatim so the wording tracks the SDK across all triggers.
        if (sysAny.subtype === "model_fallback") {
          const f = sysAny as unknown as {
            trigger?: "overloaded" | "model_not_found" | "permission_denied" | "server_error" | "last_resort";
            original_model?: string;
            fallback_model?: string;
            content?: string;
          };
          const label =
            (typeof f.content === "string" && f.content.trim()) ||
            (f.fallback_model && f.original_model
              ? `Switched to ${f.fallback_model} because ${f.original_model} is not available`
              : "Switched models");
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "model_fallback",
              label,
              detail: f.trigger,
            },
          ]);
          return;
        }
        // SDKAPIRetryMessage — emitted when an API request fails with a
        // retryable error (connection drop, 5xx, rate limit, 529 overload)
        // and the SDK is about to retry with backoff. CLI 2.1.198 ("Improved
        // API retry UX") surfaces this in the spinner rather than the
        // transcript; we mirror that with `session.apiRetry`, consumed by
        // `WorkingRow`/`SpinnerTip` (see `describeApiRetry` in
        // `lib/client/api-retry.ts`) — not as a SystemEntry pill, so a
        // resolved turn doesn't leave a stale "still retrying" marker behind
        // in the transcript. Cleared below on the next assistant/result
        // message.
        if (sysAny.subtype === "api_retry") {
          const rt = sysAny as {
            attempt?: number;
            max_retries?: number;
            retry_delay_ms?: number;
            error_status?: number | null;
            error?: string;
            // SDK 0.3.261: present only when the retry was caused by no
            // response headers arriving within the first-byte timeout.
            no_response?: { waited_ms?: number; retry_wait_ms?: number } | null;
            // SDK 0.3.348: present only while an unattended retry waits for
            // the account's usage limit to reset. `resets_at` is unix seconds.
            usage_limit?: { rate_limit_type?: string; resets_at?: number } | null;
          };
          setApiRetry({
            attempt: typeof rt.attempt === "number" ? rt.attempt : 1,
            maxRetries: typeof rt.max_retries === "number" ? rt.max_retries : 0,
            retryDelayMs: typeof rt.retry_delay_ms === "number" ? rt.retry_delay_ms : 0,
            errorStatus: rt.error_status ?? null,
            error: rt.error ?? "unknown",
            noResponse:
              rt.no_response &&
              typeof rt.no_response.waited_ms === "number" &&
              typeof rt.no_response.retry_wait_ms === "number"
                ? { waitedMs: rt.no_response.waited_ms, retryWaitMs: rt.no_response.retry_wait_ms }
                : undefined,
            usageLimit:
              rt.usage_limit && typeof rt.usage_limit.resets_at === "number"
                ? {
                    rateLimitType: rt.usage_limit.rate_limit_type,
                    resetsAt: rt.usage_limit.resets_at,
                  }
                : undefined,
          });
          return;
        }
        // SDKPermissionDeniedMessage (0.3.178): emitted when a tool call is
        // auto-denied without an interactive permission prompt (auto-mode
        // classifier, dontAsk, headless-agent auto-deny, or a deny rule). The
        // `decision_reason_type` discriminator now reliably carries values like
        // `safetyCheck` and `asyncAgent` so hosts can programmatically match
        // denial causes. The `permission_denied` kind was already defined in
        // SystemEntry and registered in SystemPill.tsx (ShieldAlert, red tone)
        // — this handler wires it up for the first time.
        if (sysAny.subtype === "permission_denied") {
          const p = sysAny as {
            tool_name?: string;
            decision_reason_type?: string;
            decision_reason?: string;
          };
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "permission_denied",
              label: `Permission denied: ${p.tool_name ?? "(unknown tool)"}`,
              detail: p.decision_reason_type ?? p.decision_reason,
            },
          ]);
          return;
        }
        // SDKInformationalMessage (0.3.178 fix): generic text banner — non-error
        // status lines, hook feedback (e.g. a UserPromptSubmit hook's block
        // reason), slash-command output. Previously this subtype fell through to
        // the catch-all `system/informational` pill, losing the `content` text.
        // Now renders `content` as the pill label so hook block reasons and other
        // informational messages are visible to users.
        if (sysAny.subtype === "informational") {
          const inf = sysAny as { content?: string; level?: string; prevent_continuation?: boolean };
          const content = typeof inf.content === "string" ? inf.content.trim() : "";
          // CC 2.1.217 — `level: 'info'` is transcript-mode-only; don't surface
          // it in the chat. Other levels tone the pill (notice gray, suggestion
          // sky, warning amber) so a data-loss warning stops looking like
          // routine info. CC 2.1.326 — a hook that stops Claude
          // (`prevent_continuation`) is always shown, amber.
          const { hidden, infoLevel } = classifyInformationalLevel(inf.level, inf.prevent_continuation);
          if (hidden) return;
          if (content) {
            setSystemEntries((prev) =>
              // CC 2.1.327 — a stitched reconnect can replay the same message
              // (e.g. the resume-gap warning); keep one entry per uuid.
              typeof baseEntry.uuid === "string" && baseEntry.uuid && prev.some((e) => e.uuid === baseEntry.uuid)
                ? prev
                : [
                    ...prev,
                    {
                      ...baseEntry,
                      kind: "info",
                      label: content,
                      detail: inf.prevent_continuation ? "blocked" : undefined,
                      ...(infoLevel ? { infoLevel } : {}),
                    },
                  ],
            );
          }
          return;
        }
        // SDK 0.3.317 — `session_writes_lost`: the CLI could not save part of the
        // transcript and/or ~/.claude.json (ENOSPC / EDQUOT). Surface a warning
        // pill so the user knows a later resume may be incomplete.
        if (sysAny.subtype === "session_writes_lost") {
          const { label, detail } = describeSessionWritesLost(
            sysAny as { error_code?: string; lost?: unknown; transcript_session_ids?: unknown },
          );
          setSystemEntries((prev) => [
            ...prev,
            { ...baseEntry, kind: "info", label, detail, infoLevel: "warning" },
          ]);
          return;
        }
        // SDKWorkerShuttingDownMessage (0.3.178): emitted by Remote Control
        // workers on graceful exit so remote clients can show why the session
        // ended instead of waiting for heartbeat timeout. Carries a short
        // snake_case `reason` set by the host CLI (e.g. 'host_exit',
        // 'remote_control_disabled'). Previously fell through to the generic
        // `system/worker_shutting_down` catch-all pill; now renders the reason.
        if (sysAny.subtype === "worker_shutting_down") {
          const w = sysAny as { reason?: string };
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "info",
              label: `Session ended: ${w.reason ?? "worker shutting down"}`,
            },
          ]);
          return;
        }
        // SDKCommandsChangedMessage (0.3.195 fix): fire-and-forget push of
        // the full slash-command list after a mid-session change (e.g. skills
        // discovered dynamically as the agent works in a subdirectory). The
        // SDK docs say supportedCommands() is captured once at initialize and
        // never reflects mid-session changes — so replace the cached list
        // outright with the pushed one rather than re-fetching via the API.
        // Note: this is a live-session-only fix; on tab-switch/reload the
        // list rehydrates from the stale system:init snapshot (see run-notes
        // 0.3.195 Risks/follow-ups for the full-fix approach).
        if (sysAny.subtype === "commands_changed") {
          const cc = sysAny as { commands?: Array<{ name?: unknown }> };
          const names = commandNamesFromChanged(cc.commands);
          if (names.length > 0) setSlashCommands(names);
          return;
        }
        // Drop SDK system plumbing that carries no user-facing value instead
        // of rendering it as a cryptic `system/<subtype ?? "?">` pill. The
        // Ralph-loop Stop hook fires a `stop_hook_summary` per iteration whose
        // subtype is stripped to `undefined` before it reaches us — without
        // this guard, a long loop floods the chat with `system/?` rows that
        // aren't even durable across a reload. See isSuppressedSystemEvent.
        // CC 2.1.288 — an MCP server confirmed a URL-mode elicitation is
        // complete. Surface a brief confirmation instead of the cryptic
        // `system/elicitation_complete` catch-all pill.
        if (sysAny.subtype === "elicitation_complete") {
          const e = sysAny as { mcp_server_name?: string };
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "info",
              label: e.mcp_server_name
                ? `${e.mcp_server_name}: link confirmed`
                : "MCP link confirmed",
            },
          ]);
          return;
        }
        // CC 2.1.284 — a safeguards/refusal block. `model_refusal_fallback`
        // (a fallback model answered) and `model_refusal_no_fallback` (the
        // turn stopped with no retry) both carry `content`, an
        // `api_refusal_explanation`, and the refused user message's uuid for
        // edit-and-retry. Surface it prominently instead of dropping it.
        if (
          sysAny.subtype === "model_refusal_fallback" ||
          sysAny.subtype === "model_refusal_no_fallback"
        ) {
          const r = sysAny as {
            content?: string;
            api_refusal_explanation?: string | null;
            refused_user_message_uuid?: string | null;
          };
          const label =
            typeof r.content === "string" && r.content.trim()
              ? r.content.trim()
              : "The model declined this request for safety reasons.";
          const detail =
            typeof r.api_refusal_explanation === "string" && r.api_refusal_explanation.trim()
              ? r.api_refusal_explanation.trim()
              : undefined;
          setSystemEntries((prev) => [
            ...prev,
            {
              ...baseEntry,
              kind: "model_refusal",
              label,
              ...(detail ? { detail } : {}),
              ...(typeof r.refused_user_message_uuid === "string" && r.refused_user_message_uuid
                ? { refusedUserMessageUuid: r.refused_user_message_uuid }
                : {}),
            },
          ]);
          return;
        }
        // CC 2.1.267/2.1.274 — loop-side `system/notification` carries
        // `{text, priority}`; render the text (priority-toned) instead of a
        // text-less `system/notification` pill.
        if (sysAny.subtype === "notification") {
          const n = sysAny as {
            text?: string;
            priority?: "low" | "medium" | "high" | "immediate";
          };
          const text = typeof n.text === "string" ? n.text.trim() : "";
          // CC 2.1.300 — fast mode was refused because usage credits ran out.
          // The server has already turned it off (`session.ts`); flip the
          // picker toggle / FastBadge mirror to match without POSTing again.
          // The notice itself renders below as an `immediate` (red) pill.
          if (isFastModeCreditsRejectedNotice(sysAny)) {
            const nUuid = (sysAny as { uuid?: unknown }).uuid;
            const firstSight =
              typeof nUuid !== "string" || !handledFastCreditsNoticeUuidsRef.current.has(nUuid);
            if (typeof nUuid === "string") handledFastCreditsNoticeUuidsRef.current.add(nUuid);
            if (firstSight && !replayingRef.current) setFastEnabled(false);
          }
          // CC 2.1.316 — the engine's Opus 4.8 fast-mode deprecation notice
          // duplicates the FastModeNoticePanel one Claudius raised for the
          // same toggle; drop it while ours is showing. On the typed
          // `/fast on` path no local notice exists, so it still renders.
          const dupOfLocalDeprecation =
            (sysAny as { key?: unknown }).key === OPUS48_FAST_DEPRECATION_KEY &&
            fastDeprecationShownRef.current;
          if (text && !dupOfLocalDeprecation) {
            // CC 2.1.316 — the engine's `color` (e.g. `warning` on the
            // `immediate` Opus 4.8 deprecation) tones the pill over priority.
            const color = notificationColor(sysAny as { key?: unknown; color?: unknown });
            setSystemEntries((prev) => [
              ...prev,
              {
                ...baseEntry,
                kind: "notification",
                label: text,
                ...(n.priority ? { priority: n.priority } : {}),
                ...(color ? { notificationColor: color } : {}),
              },
            ]);
          }
          return;
        }
        // CC 2.1.267 — `system/local_command_output` carries the rendered
        // output of a local command (e.g. `/context`); show its `content`
        // rather than dropping it behind a bare `system/local_command_output`
        // label (the mobile-blank-output bug class).
        if (sysAny.subtype === "local_command_output") {
          const c = sysAny as { content?: string };
          const content = typeof c.content === "string" ? c.content.trim() : "";
          if (content) {
            setSystemEntries((prev) => [
              ...prev,
              { ...baseEntry, kind: "info", label: content },
            ]);
          }
          return;
        }
        if (isSuppressedSystemEvent(sysAny.subtype)) return;
        setSystemEntries((prev) => [
          ...prev,
          { ...baseEntry, kind: "info", label: `system/${sysAny.subtype ?? "?"}` },
        ]);
        return;
      }

      if (msg.type === "conversation_reset") {
        // SDK 0.3.281 added `trigger` / `user_message_uuid` / `timestamp` to
        // the pre-existing `conversation_reset` message (emitted on /clear,
        // plan-mode-exit-with-clear-context, a fresh-session-for-approved-
        // plan flow, or an in-session onboarding re-run). Claudius's own
        // `/clear` (and its /reset, /new aliases — see runNative "clear" in
        // ChatSurface.tsx) never reaches the SDK: it's intercepted client-
        // side and spins up a brand-new session instead, so that path never
        // produces this frame. The other three triggers, however, originate
        // inside the CLI itself and are outside Claudius's control — until
        // now the client silently dropped them (this `if` branch didn't
        // exist), leaving the visible transcript stale after an out-of-band
        // reset. We don't yet remount the transcript under
        // `new_conversation_id` (that's a materially bigger change to how
        // sessions are loaded/replayed — see run-notes Risks/follow-ups);
        // this surfaces the event as a divider row so the user at least
        // sees *that* and *why* a reset happened, with the SDK's own
        // wall-clock timestamp when it sent one.
        const r = msg as {
          uuid: string;
          trigger?: "clear" | "plan_mode_exit" | "fresh_session" | "onboarding";
          user_message_uuid?: string;
          timestamp?: string;
        };
        const anchor = lastAssistantUuidRef.current;
        // CC 2.1.347 — a fresh conversation won't hit the old cached prefix.
        setPromptCacheTouchedAt(null);
        setSystemEntries((prev) => [
          ...prev,
          {
            uuid: r.uuid,
            afterMessageUuid: anchor,
            kind: "conversation_reset",
            label: "Conversation reset",
            detail: CONVERSATION_RESET_TRIGGER_LABEL[r.trigger ?? ""] ?? "reason unspecified",
            ts: r.timestamp,
            resetTrigger: r.trigger,
          },
        ]);
        return;
      }

      if (msg.type === "rate_limit_event") {
        // Mirror SDKRateLimitInfo (see node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts).
        // We carry the full payload through so the pill can render a live
        // countdown + overage status; the legacy `label` is kept as a
        // text fallback for kinds that don't have a custom renderer.
        const r = msg as {
          rate_limit_info?: {
            status?: "allowed" | "allowed_warning" | "rejected";
            rateLimitType?: "five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "seven_day_overage_included" | "overage";
            resetsAt?: number;
            utilization?: number;
            overageStatus?: "allowed" | "allowed_warning" | "rejected";
            overageResetsAt?: number;
            overageDisabledReason?: string;
            isUsingOverage?: boolean;
            // CC 2.1.295 parity — drives the pill's "extra usage is on/off" line.
            overageInUse?: boolean;
            // SDK 0.3.295 — whether the account has extra usage turned on.
            overageEnabled?: boolean;
            surpassedThreshold?: number;
            // SDK 0.3.181 — credits-required rate-limit signal.
            errorCode?: "credits_required";
            canUserPurchaseCredits?: boolean;
            hasChargeableSavedPaymentMethod?: boolean;
            // SDK 0.3.268 — which spend limit blocked the request when it's
            // not the member's own cap ('group_pool' = a shared team budget).
            limitScope?: "service" | "channel" | "group_pool";
          };
          uuid: string;
        };
        const info = r.rate_limit_info;
        // Remember the latest structured payload so a subsequent *hard* limit
        // hit (which arrives as an assistant `error: "rate_limit"` message with
        // no structured fields) can reuse this window's resetsAt / tier for the
        // inline panel's countdown.
        if (info) lastRateLimitInfoRef.current = info;
        const anchor = lastAssistantUuidRef.current;
        const incoming: SystemEntry = {
          uuid: r.uuid,
          afterMessageUuid: anchor,
          kind: "rate_limit",
          label: `Rate limit: ${info?.status ?? "?"} (${info?.rateLimitType ?? ""})`,
          rateLimit: info,
        };
        // De-dupe: a single session can emit many `rate_limit_event`s as
        // utilization climbs (allowed → allowed_warning → rejected). Stacking
        // them spams the transcript and obscures the *current* state, which
        // is what the user actually needs to see. Collapse to one entry per
        // `rateLimitType`, keeping the latest payload but reusing the
        // original anchor so it doesn't jump around the thread.
        const dedupeKey = info?.rateLimitType ?? "__no_type__";
        setSystemEntries((prev) => {
          const idx = prev.findIndex(
            (e) => e.kind === "rate_limit" && (e.rateLimit?.rateLimitType ?? "__no_type__") === dedupeKey,
          );
          if (idx === -1) return [...prev, incoming];
          const next = prev.slice();
          next[idx] = {
            ...incoming,
            // Preserve the original anchor so the pill stays put even
            // after several updates within the same turn.
            afterMessageUuid: prev[idx].afterMessageUuid,
            uuid: prev[idx].uuid,
          };
          return next;
        });
        return;
      }

      if (msg.type === "prompt_suggestion") {
        const s = (msg as { suggestion?: string }).suggestion;
        if (typeof s === "string" && s.trim()) {
          setPromptSuggestions((prev) => (prev.includes(s) ? prev : [...prev, s].slice(-4)));
        }
        return;
      }
    },
    [
      refreshSessions,
      setPendingTracked,
      reconcileToIdle,
      writeQueueLocal,
      updateEffortWait,
      cancelStreamRecovery,
    ],
  );

  const bindToSession = useCallback(
    (id: string, opts?: { rebuildOnOpen?: boolean }) => {
      // This binding supersedes any armed reconnect — including the one that
      // may have scheduled THIS call.
      cancelStreamRecovery();
      eventSourceRef.current?.close();
      sessionIdRef.current = id;
      setSessionId(id);
      // Queue paint comes from the server's `queue:updated` SSE echo on
      // subscribe — see `Session.sendQueueSnapshot()` re-emitted in
      // `Session.subscribe()`. Local state stays empty until that echo
      // lands; no rehydration step.
      //
      // One-shot migration from the previous (sessionStorage) queue: drain
      // any leftover entries for this session id back through the normal
      // `/input` endpoint with `forceQueue: true`, then delete the key.
      // Best-effort — a malformed JSON or a network blip silently drops
      // the stash; the user will have already moved on.
      void migrateLegacySessionStorageQueue(id);
      // Rehydrated items stay visible in the QueueIndicator; the server's
      // `flushQueueIfIdle` drains them at the next idle transition.
      // URL reflection of the bound session id used to live here (a raw
      // window.history.replaceState). It moved out to a useEffect-driven
      // writer (see the `reflect bound session in URL` effect below)
      // because doing the replaceState synchronously inside bindToSession
      // races with any in-flight Next.js Link navigation: the boot's
      // createSession resolves while the user's Link click is mid-RSC-
      // fetch, our replaceState commits `/?session=X` before Next.js
      // pushState commits to the target path, and the new path never
      // wins. Regression that broke the customizations-drawer "Manage
      // all navigates to /customize" e2e once the verbose hook slowed
      // boot enough to widen the race. The effect-based writer reads
      // the committed pathname (via usePathname) which Next.js mutates
      // BEFORE re-rendering — so a navigation away from `/` naturally
      // suppresses the URL write.
      //
      // A split-view pane skips this: the "foreground session" the
      // notification layer tracks is the main chat's, and re-pointing it at
      // the pane would make the main chat's session look backgrounded.
      if (typeof window !== "undefined" && !isPane) {
        // Next.js's `useSearchParams` doesn't observe `replaceState`, so the
        // workspace-level NotificationsProvider would stall on the previous
        // session id after an in-app tab switch (and notify on / auto-read
        // the wrong tab). Dispatch a custom event so `useActiveSessionId`
        // can pick up the new binding without waiting for the next router
        // navigation.
        try {
          window.dispatchEvent(
            new CustomEvent("claudius:session-bound", { detail: { sessionId: id } }),
          );
        } catch {
          // ignore — non-fatal
        }
      }
      // Prime the advisor mirror from the server. The SDK's `system:init`
      // message doesn't carry `advisorModel`, so the SessionCard would
      // otherwise render "No advisor" even when settings.json sets one
      // (i.e. the recommended Sonnet-main / Opus-advisor setup). Reads
      // the effective value the server stashed at start; the guard against
      // a late response after the user moved on uses the bound-id check.
      void fetch(`/api/sessions/${id}/advisor`, { method: "GET" })
        .then(async (r) => {
          if (!r.ok) return;
          if (sessionIdRef.current !== id) return;
          const body = (await r.json().catch(() => null)) as
            | { model?: string | null }
            | null;
          if (!body) return;
          setAdvisorModelState(
            typeof body.model === "string" && body.model.length > 0
              ? body.model
              : null,
          );
        })
        .catch(() => {
          // Non-fatal — picker just opens with "No advisor" pre-selected;
          // user can still pick something and it'll persist normally.
        });
      // Capture the bound id in the closure so SSE callbacks can early-out
      // when this tab has moved on. Two race shapes this defends against:
      //   1. `close()` is supposed to stop event delivery synchronously, but
      //      already-queued onmessage tasks can still fire one more time on
      //      some browsers — without a guard those bleed events from the
      //      outgoing session into the freshly-cleared state of the next one
      //      (user reported "messages from other sessions appear").
      //   2. Rapid switches (notification jump fires while a tab click is
      //      still mid-await on the wake POST) can stack two bindToSession
      //      invocations whose closures both hold live EventSources for a
      //      few ms; the guard makes sure only the latest closure wins.
      // `sessionIdRef.current` is the single source of truth for the active
      // binding — bindToSession sets it synchronously above.
      const boundId = id;
      const es = new EventSource(`/api/sessions/${id}/stream?tail=20&tabId=${myTabId}`);
      eventSourceRef.current = es;
      es.onopen = () => {
        if (sessionIdRef.current !== boundId) return;
        // A completed handshake means the replay window is on its way, so the
        // transcript is about to be authoritative again. Clearing the attempt
        // counter here (rather than when we schedule) is what makes the
        // backoff measure *consecutive* failures — an hourly blip shouldn't
        // inherit yesterday's 30s delay.
        reconnectAttemptsRef.current = 0;
        const downSince = streamDownSinceRef.current;
        streamDownSinceRef.current = null;
        // Drop the stale transcript when the replay can't be stitched onto
        // it — either we rebuilt this socket ourselves after the browser gave
        // up, or the outage outran the 20-turn replay window. Safe to do from
        // `onopen`: it fires before any `message`, and React applies queued
        // updaters in call order, so the replay's `setMessages(prev => …)`
        // runs against the cleared list rather than racing it.
        if (
          opts?.rebuildOnOpen ||
          (downSince !== null && shouldRebuildTranscript(Date.now() - downSince))
        ) {
          resetState();
        }
        clearReconnectingBadge();
        setStreamStatus("live");
        if (replayDebugEnabled()) {

          console.log(
            `[replay-debug] === EventSource open/reconnect for ${id} (replay window follows) ===`,
          );
        }
      };
      es.onmessage = (msg) => {
        if (sessionIdRef.current !== boundId) return;
        try {
          const ev = JSON.parse(msg.data) as ServerEvent;
          applyEvent(ev);
        } catch (err) {
          console.error("bad SSE payload", err, msg.data);
        }
      };
      es.onerror = () => {
        if (sessionIdRef.current !== boundId) return;
        // EventSource fires `error` for both transient drops (it will retry
        // automatically) and permanent failures. Distinguish by readyState:
        //   CONNECTING (0) → the browser's own retry is in flight; leave the
        //                    socket alone. We only mark the stream unhealthy,
        //                    because a server that is simply down keeps the
        //                    socket cycling here FOREVER without ever
        //                    reaching CLOSED — silent, and identical on
        //                    screen to an idle session. When the retry lands,
        //                    `onopen` decides merge-vs-rebuild and
        //                    `replay_done` re-asserts pending state.
        //   CLOSED (2)     → browser has given up (server returned non-2xx,
        //                    or repeated retries failed). No more events will
        //                    arrive on this socket, so a `pending` flag set
        //                    to true earlier is now stuck — clear it so the
        //                    StatusLine stops claiming "Working" against a
        //                    dead stream, and arm our own rebuild since the
        //                    browser won't retry again. Without that rebuild
        //                    this is terminal for the tab: the transcript
        //                    freezes at the instant of death while every
        //                    HTTP-polled surface around it keeps updating.
        // Stamp the start of the outage once per outage — `onerror` can fire
        // repeatedly while the browser retries, and we want the elapsed time
        // since the stream ACTUALLY died, not since the latest failed retry.
        if (streamDownSinceRef.current === null) streamDownSinceRef.current = Date.now();
        // Debounced — a blip the browser fixes within one retry cycle isn't
        // worth a warning. Armed for CONNECTING too: a server that's simply
        // down leaves the socket cycling there forever without ever reaching
        // CLOSED, and that state is otherwise indistinguishable on screen
        // from an idle session with nothing to say.
        armReconnectingBadge();
        if (es.readyState === EventSource.CONNECTING) return;
        if (es.readyState === EventSource.CLOSED) {
          // Unconditional (not gated on the replay-debug flag): reaching here
          // means the browser has permanently abandoned the transcript feed,
          // and the cause lives in whatever response killed it — a dev-server
          // rebuild, a 404 from `getOrResumeSession` inside the idle-reap
          // window, a proxy. That cause is invisible after the fact, and
          // recovery now papers over the symptom, so without a breadcrumb the
          // underlying trigger would never get diagnosed. Mirrors the server's
          // "silent transcript corruption" warn in `session.ts`.
          console.warn(
            `[claudius] SSE stream for session ${boundId} was closed by the browser (it will not retry) — rebuilding. Check the Network tab for the failed /stream response.`,
          );
          setPendingTracked(false);
          scheduleStreamRecovery(boundId);
        }
      };
    },
    [
      applyEvent,
      setPendingTracked,
      myTabId,
      cancelStreamRecovery,
      scheduleStreamRecovery,
      resetState,
      armReconnectingBadge,
      clearReconnectingBadge,
      isPane,
    ],
  );

  // Mirror `bindToSession` for the recovery call sites — see `rebindRef`.
  useEffect(() => {
    rebindRef.current = bindToSession;
  }, [bindToSession]);

  /** U23a/b — the chat no longer rests on a tab (it binds, or moves on). */
  const clearResting = useCallback(() => {
    restingIdRef.current = null;
    setRestingId(null);
    ownedElsewhereRef.current = null;
    setOwnedElsewhere(null);
  }, []);

  /**
   * U23b — rest on `id`: show its transcript from disk with no stream and no
   * CLI (a restored tab the server doesn't hold; U23a: a session another
   * Claudius process owns, read-only, `owner` set). The messages go through
   * the reducer as the stream's replay delivers them (`{ type: "sdk",
   * message, at }`, `at` the message's own time or one past the last), then
   * `replay_done` and `ready`. `sessionId` names the tab; `sessionIdRef`
   * stays null, so an action wakes it (`wake`) instead of posting to it.
   */
  const restOn = useCallback(
    async (id: string, owner: SessionOwner | null): Promise<void> => {
      const gen = ++switchGenRef.current;
      cancelStreamRecovery();
      eventSourceRef.current?.close();
      eventSourceRef.current = null;
      sessionIdRef.current = null;
      resetState();
      restingIdRef.current = id;
      setRestingId(id);
      ownedElsewhereRef.current = owner;
      setOwnedElsewhere(owner);
      setSessionId(id);
      setCatchingUp(true);
      setCreateError(null);
      let messages: unknown[] = [];
      try {
        const res = await fetch(`/api/sessions/transcript/${encodeURIComponent(id)}`);
        if (res.ok) {
          const body = (await res.json()) as { messages?: unknown } | null;
          if (Array.isArray(body?.messages)) messages = body.messages;
        }
      } catch {
        // An unreadable transcript rests on an empty pane.
      }
      if (switchGenRef.current !== gen) return;
      let carried: number | null = null;
      for (const message of messages) {
        const stamp = (message as { timestamp?: unknown } | null)?.timestamp;
        const parsed = typeof stamp === "string" ? Date.parse(stamp) : NaN;
        const at: number | null = Number.isFinite(parsed) ? parsed : carried !== null ? carried + 1 : null;
        if (at !== null) carried = at;
        applyEvent((at !== null ? { type: "sdk", message, at } : { type: "sdk", message }) as ServerEvent);
      }
      applyEvent({ type: "replay_done", hasMoreAbove: false });
      applyEvent({ type: "ready", sessionId: id });
    },
    [applyEvent, cancelStreamRecovery, resetState],
  );

  const switchSession = useCallback(
    async (id: string): Promise<void> => {
      if (sessionIdRef.current === id) return;
      // U23b — the tab this chat already rests on stays resting.
      if (sessionIdRef.current === null && restingIdRef.current === id) return;
      // Bump the generation counter FIRST. Any concurrent switchSession
      // / createSession call that's awaiting its wake POST will see the
      // bumped value and bail out before its bindToSession runs — that
      // prevents two transitions from interleaving and bleeding state
      // from one into the other.
      const gen = ++switchGenRef.current;

      // Hard-cut the outgoing session.
      //  - Close the EventSource synchronously per the WHATWG spec, so
      //    the browser stops dispatching its events immediately.
      //  - Null sessionIdRef BEFORE the await: every read site (send,
      //    resolvePermission, …) checks `if (!id) return`,
      //    so any user activity during the ~30–100 ms wake POST window
      //    fail-softs instead of POSTing to the OUTGOING session and
      //    leaving an optimistic bubble that then renders against the
      //    INCOMING session's freshly-replayed state. (The user kept
      //    reporting "my messages went somewhere else / disappeared";
      //    this synchronous in-band leak via setMessages was the path
      //    that survived the earlier SSE-close fix.)
      //  - resetState clears the transcript so the user sees an empty
      //    pane while the new session loads, not a half-stale view.
      eventSourceRef.current?.close();
      eventSourceRef.current = null;
      sessionIdRef.current = null;
      setSessionId(null);
      resetState();
      clearResting();
      // CC 2.1.316 — the cleared pane is an existing session catching up,
      // not a new one: "Catching up…" until its replay lands. A failed wake
      // POST still binds (below), so the line stays until `replay_done`.
      setCatchingUp(true);
      let owner: SessionOwner | null = null;
      // AWAIT the wake POST before opening the SSE — this mirrors the
      // boot path exactly (`createSession` does `await fetch(...)` then
      // `bindToSession`). Earlier we used `void fetch(...)` for a tighter
      // perceived latency, but the POST and SSE then raced and the SSE
      // sometimes subscribed to a Session whose `start()` had only
      // half-populated the buffer — the symptom the user reported as
      // "old session is empty until I refresh."
      //
      // POST is idempotent on the server: `sessionManager.create` with a
      // `resume` opt returns the in-memory Session if one exists, and
      // otherwise loads from the JSONL — in BOTH cases awaiting `start()`
      // so by the time POST resolves, the buffer is fully populated and
      // the SSE subscribe immediately replays the whole transcript.
      //
      // Cost: one extra round-trip (~30-100ms typical on localhost). The
      // user sees the same brief "Starting" state they'd see during boot
      // refresh — strictly an improvement over the broken empty-until-
      // reload behaviour.
      let elsewhere: OpenElsewhereInfo | null = null;
      try {
        const res = await fetch("/api/sessions", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ resume: id }),
        });
        if (process.env.NEXT_PUBLIC_CLAUDIUS_DEBUG_SESSIONS) {
           
          console.log("[sess-load] switchSession wake POST", {
            id,
            status: res.status,
            ok: res.ok,
          });
        }
        // The id is already known; the reply is read for two things. U23a: a
        // 409 means another Claudius process owns it, so binding would only
        // have the stream refused: rest on it read-only. CC 2.1.354: an OK
        // reply's `openElsewhere` (the conversation is still open in another
        // process), applied below once this switch is known to still be
        // current.
        if (res.status === 409) owner = await ownerOf409(res);
        else if (res.ok) {
          const reply = (await res.json().catch(() => null)) as { openElsewhere?: unknown } | null;
          elsewhere = parseOpenElsewhere(reply?.openElsewhere);
        }
      } catch (err) {
        if (process.env.NEXT_PUBLIC_CLAUDIUS_DEBUG_SESSIONS) {
           
          console.warn("[sess-load] switchSession wake POST failed", {
            id,
            err: err instanceof Error ? err.message : String(err),
          });
        }
        // Non-fatal: the stream route still does its own getOrResumeSession
        // fallback, so we proceed to bindToSession either way.
      }
      // A newer transition started while we were awaiting? Give up.
      // The newer call has already bumped the generation, closed any ES,
      // and will run its own bindToSession when its await resolves.
      // Continuing here would clobber it.
      if (switchGenRef.current !== gen) return;
      if (owner) {
        setOpenElsewhere(null);
        await restOn(id, owner);
        return;
      }
      setOpenElsewhere(elsewhere ? { sessionId: id, info: elsewhere } : null);
      bindToSession(id);
      void refreshSessions();
    },
    [bindToSession, resetState, refreshSessions, clearResting, restOn],
  );

  const createSession = useCallback(
    async (opts: CreateSessionRequest = {}): Promise<string | null> => {
      // Mirror switchSession's discipline. Bump the generation counter so
      // any in-flight switch bails when it next checks. Cut the outgoing
      // session (ES + sessionIdRef) at the top so user activity during
      // the create POST can't leak into the outgoing session. resetState
      // wipes the transcript so the user sees an empty pane while the
      // new session is being born.
      const gen = ++switchGenRef.current;
      eventSourceRef.current?.close();
      eventSourceRef.current = null;
      sessionIdRef.current = null;
      setSessionId(null);
      resetState();
      clearResting();
      // CC 2.1.316 — a boot `resume` (`?session=` / last-active tab) is an
      // existing session catching up; a brand-new session keeps the splash.
      setCatchingUp(Boolean(opts.resume));
      setCreateError(null);
      try {
        let res: Response;
        // A workspace chat names its workspace so the server doesn't fall
        // back to the shared cookie for the cwd (an explicit cwd still wins,
        // and a resume still uses the session's own cwd server-side).
        const ctx = contextRef.current;
        const payload: CreateSessionRequest =
          !opts.cwd && !opts.workspaceId && ctx?.kind === "workspace" && ctx.id
            ? { ...opts, workspaceId: ctx.id }
            : opts;
        try {
          res = await fetch("/api/sessions", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(payload),
          });
        } catch {
          // CC 2.1.302 — say "connection lost", not the browser's raw
          // "Failed to fetch" TypeError, when the server can't be reached.
          throw new Error(sessionStartConnectionLost());
        }
        // U23a — another Claudius process owns the session being resumed:
        // show it read-only (its transcript) with "Take over", not an error.
        if (res.status === 409 && typeof opts.resume === "string" && opts.resume) {
          const owner = await ownerOf409(res);
          if (owner) {
            if (switchGenRef.current !== gen) return null;
            await restOn(opts.resume, owner);
            return null;
          }
        }
        if (!res.ok) {
          // Read the route's JSON `{ error, name }` (see app/api/sessions/route.ts).
          // Falling back to a bare status code makes the failure unreadable
          // when the toast is the only visible signal — packaged Electron
          // sinks server stderr to /dev/null on Finder launches.
          let detail: string | undefined;
          try {
            const body = (await res.json()) as { error?: string; name?: string };
            if (body?.error) detail = body.name ? `${body.name}: ${body.error}` : body.error;
          } catch {
            // Body wasn't JSON — keep the status code.
          }
          // CC 2.1.302 — a 5xx reads "server error", distinct from a 4xx.
          throw new Error(sessionStartHttpError(res.status, detail));
        }
        const { id, cwd: createdCwd, openElsewhere: openElsewhereRaw } = (await res.json()) as {
          id: string;
          cwd?: string;
          openElsewhere?: unknown;
        };
        // A newer transition superseded this one — don't bind.
        if (switchGenRef.current !== gen) return null;
        const elsewhere = parseOpenElsewhere(openElsewhereRaw);
        setOpenElsewhere(elsewhere ? { sessionId: id, info: elsewhere } : null);
        bindToSession(id);
        // Apply the server's authoritative cwd immediately. Without this,
        // `cwd` stays null until the SDK's `init` system message arrives via
        // SSE — and for a brand-new session that message doesn't arrive until
        // the first prompt. (The CLI process itself is NOT lazy: this POST
        // ran `Session.start()`, which calls `query()` and spawns it before
        // responding; `system:init` is just emitted at the start of each
        // turn, so an unused blank chat holds a live CLI child until the
        // idle reaper in `session-manager.ts` ends it.) That left the page-
        // level auto-add-tab logic (which gates on `cwd === workspaceRoot`)
        // stalled until the user typed something, so the new tab only popped
        // into the strip after the first prompt. The init handler will
        // setCwd again later with the same value — no-op.
        if (typeof createdCwd === "string" && createdCwd.length > 0) {
          setCwd(createdCwd);
        }
        await refreshSessions();
        return id;
      } catch (err) {
        // A newer create/switch superseded this one — its failure is moot.
        if (switchGenRef.current !== gen) return null;
        const msg = err instanceof Error ? err.message : String(err);
        setCatchingUp(false);
        setErrors((e) => [...e, msg]);
        setCreateError(msg);
        return null;
      }
    },
    [bindToSession, refreshSessions, resetState, clearResting, restOn],
  );

  /**
   * U23b — wake the tab this chat rests on: resume it (one `--resume`) and
   * bind, as a tab click does. The acts that rest on it (a send, a mode or
   * model change) call this first. Null when nothing rests here, the session
   * is owned elsewhere (only "Take over" resumes that), or the resume failed.
   */
  const wake = useCallback(async (): Promise<string | null> => {
    const id = restingIdRef.current;
    if (!id || sessionIdRef.current || ownedElsewhereRef.current) return null;
    return await createSession({ resume: id });
  }, [createSession]);

  const createNewSession = useCallback(async () => {
    const cwd = defaultCwdRef.current;
    return await createSession(cwd ? { cwd } : {});
  }, [createSession]);

  const createSessionAt = useCallback(
    async (newCwd: string) => {
      await createSession({ cwd: newCwd });
    },
    [createSession],
  );

  /**
   * Open a fresh session and seed its composer with `draftText` without
   * auto-sending. The text is plumbed through the create POST body
   * (`initialDraftText`) so the server writes the prompt-draft row
   * BEFORE the response returns — the renderer's per-session draft GET
   * then reads our text back authoritatively, with no race against
   * `bindToSession`'s render or any in-memory injection.
   *
   * Caller (currently the Electron context-menu handler) doesn't care
   * about the new session id — `bindToSession` inside `createSession`
   * already wires the URL + SSE, so once this resolves the active tab
   * IS the new session.
   */
  const createNewSessionWithDraft = useCallback(
    async (draftText: string) => {
      const text = typeof draftText === "string" ? draftText : "";
      const cwd = defaultCwdRef.current;
      await createSession({
        ...(text ? { initialDraftText: text } : {}),
        ...(cwd ? { cwd } : {}),
      });
    },
    [createSession],
  );

  // CC 2.1.301 — a session's history replayed and the result committed (an
  // effect never runs after a render that threw), so a crash-loop marker
  // naming it is stale: drop it. Keyed on the marker's own id, not on "the
  // session this boot resumed": switching to another tab before the booted
  // one replayed must not disarm the guard for it, but a session the guard
  // skipped that the user then opens fine via its tab must not stay skipped
  // on every reload. (`resetState` flips `replaying` back on before a newly
  // bound id lands, so this can't fire on the previous session's settled
  // replay.)
  useEffect(() => {
    if (!replaying && sessionId) clearBootAttemptFor(sessionId, window.sessionStorage);
  }, [replaying, sessionId]);

  // The notice belongs to the fresh session the boot opened instead of the
  // skipped one: switching to any other session (the skipped one included)
  // drops it, like the /clear banner. Derived for this render so it never
  // flashes above the wrong session; the effect makes the drop stick.
  const scopedSkippedBoot = scopeSkippedBoot(skippedBoot, sessionId);
  const skippedBootSession = scopedSkippedBoot?.id ?? null;
  useEffect(() => {
    if (scopedSkippedBoot !== skippedBoot) setSkippedBoot(scopedSkippedBoot);
  }, [scopedSkippedBoot, skippedBoot]);

  const openSkippedBootSession = useCallback(() => {
    const id = skippedBootSession;
    if (!id) return;
    try {
      window.sessionStorage.setItem(BOOT_FORCE_KEY, id);
    } catch {
      // ignore — the boot will just decline it once more
    }
    const url = new URL(window.location.href);
    url.searchParams.delete("new");
    url.searchParams.set("session", id);
    window.location.assign(url.toString());
  }, [skippedBootSession]);
  const dismissSkippedBootSession = useCallback(() => setSkippedBoot(null), []);

  // CC 2.1.354 — the resumed conversation is still open in another process
  // (a terminal, the desktop app, another Claudius). Shown only above the
  // session it was reported for.
  const openElsewhereNotice =
    openElsewhere && openElsewhere.sessionId === sessionId ? openElsewhere.info : null;
  const dismissOpenElsewhere = useCallback(() => setOpenElsewhere(null), []);

  // Boot on mount; honor URL ?session=, ?at=, and ?prompt= (seed initial input).
  useEffect(() => {
    // React Strict Mode (dev only, always on for the e2e webServer) mounts
    // this effect, cleans it up, then mounts it again — synchronously,
    // before the `await fetch("/api/sessions/open-tabs")` below ever
    // resolves. Without this flag, the FIRST (discarded) instance's async
    // continuation still runs to completion once its fetch resolves and
    // calls `createSession`. `createSession` bumps `switchGenRef` ITSELF
    // (`gen = ++switchGenRef.current`), so its post-POST guard only catches
    // a *newer* transition starting during its own fetch — it has no way to
    // tell that its own effect instance was already cleaned up before it
    // even ran. So both Strict-Mode instances complete a full create→bind
    // cycle, and ChatSurface's render-time auto-add permanently appends
    // EACH bound id to `openTabs` in turn — leaving one orphaned "phantom"
    // tab per boot (see the session-tabs-* e2e specs' flaky off-by-one tab
    // counts). Checking `cancelled` right before `createSession` closes
    // that window by skipping the call entirely for a cleaned-up instance;
    // `switchGenRef` alone only protects a *later* race, not this one.
    let cancelled = false;
    // A split-view pane boots from its prop alone — the URL's params all
    // belong to the main chat, so it reads an empty query instead.
    const params = new URLSearchParams(paneBoot ? "" : window.location.search);
    // ?new=1 forces creating a fresh session, even if ?session= is present
    // and even if a last-active tab is persisted. Used by /clear and any
    // explicit "new chat" entry point.
    const forceNew = params.get("new") === "1";
    let resume: string | undefined = paneBoot
      ? (paneBoot.sessionId ?? undefined)
      : forceNew
        ? undefined
        : params.get("session") || undefined;
    const at = forceNew ? undefined : params.get("at") || undefined;
    const seed = params.get("prompt") || undefined;
    if (forceNew && typeof window !== "undefined") {
      try {
        const url = new URL(window.location.href);
        url.searchParams.delete("new");
        url.searchParams.delete("session");
        url.searchParams.delete("at");
        window.history.replaceState(null, "", url.toString());
      } catch {
        // ignore
      }
    }
    (async () => {
      // A pane has no lookup to await, so yield once: Strict Mode's synthetic
      // unmount runs before this continuation and `cancelled` stops the
      // discarded instance from creating a session nobody will bind (for a
      // fresh split pane that would leak a whole CLI process).
      if (paneBoot) await Promise.resolve();
      // Fall back to the last-active tab when no explicit session was
      // requested in the URL — otherwise every page load would spawn a
      // brand-new session on top of the persisted strip. Never for a pane
      // (it's opened on a specific session or a fresh one) or the detached
      // chat window (the main window's active tab is already live there).
      // U23b — whether `resume` is the strip's saved tab (not one the URL
      // asked for): that one rests unless the server already holds it.
      let restored = false;
      if (!resume && !forceNew && !paneBoot && restoreLastActive) {
        try {
          const r = await fetch(openTabsUrl(contextRef.current));
          if (r.ok) {
            const data = (await r.json()) as { activeId?: unknown };
            if (typeof data.activeId === "string" && data.activeId) {
              resume = data.activeId;
              restored = true;
            }
          }
        } catch {
          // Best-effort: a network failure just means we create fresh.
        }
      }
      // This effect instance was already cleaned up (Strict Mode's
      // synthetic double-invoke, or a genuine unmount before the
      // open-tabs lookup finished) — don't spawn a session nobody will
      // use. See the comment above the `cancelled` declaration.
      if (cancelled) return;
      // CC 2.1.301 — crash-loop guard (see `lib/client/boot-guard.ts`). If
      // the previous boot resumed this same session and never got it on
      // screen, open a fresh session instead and say so; "Open anyway"
      // retries it on purpose.
      let resumeAt = at;
      let skippedId: string | null = null;
      // The guard's markers and its "open a fresh session instead" fallback
      // are about the page boot; a pane opening a tab the user just picked
      // isn't one.
      if (resume && !paneBoot) {
        const forced = consumeForcedResume(resume, window.sessionStorage);
        if (shouldSkipResume(resume, window.sessionStorage, Date.now(), forced)) {
          // The marker is left in place so a Strict Mode re-run of this
          // effect reaches the same decision, and so later reloads keep
          // skipping this session until it actually renders. It's cleared
          // whenever it does: "Open anyway" (which re-marks it first), or
          // the user opening it from its tab — see `clearBootAttemptFor`.
          skippedId = resume;
          setSkippedBoot({ id: resume, freshId: null });
          resume = undefined;
          resumeAt = undefined;
          try {
            const url = new URL(window.location.href);
            url.searchParams.delete("session");
            url.searchParams.delete("at");
            window.history.replaceState(null, "", url.toString());
          } catch {
            // ignore
          }
        } else {
          markBootAttempt(resume, window.sessionStorage, Date.now());
        }
      }
      // U23b — a restored tab the server doesn't hold rests on its
      // transcript: resuming it would spawn a CLI the user hasn't asked for
      // yet (and, with the tab live in another Claudius process, a second
      // one on its transcript — U23). The first send, mode or model change
      // resumes it. A held session resumes as before (no new CLI), so a
      // reload mid-turn reattaches at once; a `?prompt=` seed is an act.
      if (resume && restored && !seed) {
        let held = false;
        try {
          const r = await fetch("/api/sessions");
          const rows = r.ok ? ((await r.json()) as unknown) : null;
          held =
            Array.isArray(rows) &&
            rows.some((row) => !!row && typeof row === "object" && (row as { id?: unknown }).id === resume);
        } catch {
          // Can't tell: rest, which spawns nothing.
        }
        if (cancelled) return;
        if (!held) {
          await restOn(resume, null);
          return;
        }
      }
      const created = await createSession(
        resume
          ? { resume, resumeSessionAt: resumeAt }
          : defaultCwdRef.current
            ? { cwd: defaultCwdRef.current }
            : {},
      );
      if (skippedId && !cancelled) {
        // Pin the notice to the session opened in the skipped one's place.
        // No session (create failed, or a tab click superseded it): there's
        // no fresh session for it to describe. A cleaned-up instance (Strict
        // Mode's discarded first run, whose create the second run superseded)
        // must not touch it — the live instance owns the notice.
        const skipped = skippedId;
        setSkippedBoot((prev) =>
          prev?.id !== skipped ? prev : created ? { id: skipped, freshId: created } : null,
        );
      }
      if (created && seed) {
        // Wait briefly for the session to be `ready` before sending.
        const start = Date.now();
        while (!sessionIdRef.current && Date.now() - start < 5000) {
          await new Promise((r) => setTimeout(r, 100));
        }
        // Strip ?prompt from URL so refresh doesn't re-fire it.
        try {
          const url = new URL(window.location.href);
          url.searchParams.delete("prompt");
          window.history.replaceState({}, "", url.toString());
        } catch {
          // ignore
        }
        // Push to the input queue once ready.
        const tick = () => {
          if (pendingRef.current === false) {
            const id = sessionIdRef.current;
            if (id) {
              void fetch(`/api/sessions/${id}/input`, {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ text: seed }),
              });
            }
          } else {
            setTimeout(tick, 250);
          }
        };
        setTimeout(tick, 600);
      }
    })();
    return () => {
      // Stop this instance's own continuation from calling `createSession`
      // at all (see the `cancelled` comment above). This is the first line
      // of defense — it prevents the wasted POST /api/sessions entirely
      // when cleanup runs before that call site is reached.
      cancelled = true;
      // Supersede any in-flight boot transition. Without this, a `createSession`
      // POST still awaiting when the page unmounts (e.g. user navigates chat →
      // git/schedule before the session is born) resolves AFTER cleanup, passes
      // its `switchGenRef.current !== gen` guard (the gen was never bumped), and
      // calls `bindToSession` — which opens a fresh EventSource on an unmounted
      // component. Nothing ever closes that socket, so it leaks. Over a long
      // session these orphans accumulate until the browser's 6-connections-per-
      // origin HTTP/1.1 cap is saturated and every navigation queues for seconds.
      // Bumping the generation here makes the late bind bail (returns null) —
      // this is the second line of defense, covering the window where
      // `cancelled` was already read as false (we're already inside/past the
      // `createSession` call by the time cleanup runs).
      // We intentionally read/mutate the LIVE ref at cleanup time (not a value
      // snapshotted at mount) — snapshotting, as the lint rule suggests, would
      // defeat the guard.
      // eslint-disable-next-line react-hooks/exhaustive-deps
      switchGenRef.current++;
      eventSourceRef.current?.close();
      // Same leak, one step removed: an armed reconnect that fires after
      // unmount would open a socket on a dead component with nothing left to
      // close it. Cleared inline (rather than via `cancelStreamRecovery`) to
      // keep this cleanup free of the dependency it would otherwise need.
      if (reconnectTimerRef.current !== null) {
        clearTimeout(reconnectTimerRef.current);
        reconnectTimerRef.current = null;
      }
      if (badgeTimerRef.current !== null) {
        clearTimeout(badgeTimerRef.current);
        badgeTimerRef.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const send = useCallback(
    async (
      text: string,
      images?: Array<{ id?: string; ordinal?: number; data: string; mediaType: string }>,
      opts?: {
        asSlashCommand?: boolean;
        fromSuggestion?: boolean;
        fromGoal?: boolean;
        inlinePastes?: string[];
        reportsFailureInline?: boolean;
        expectSessionId?: string;
      },
    ): Promise<SendResult> => {
      let id = sessionIdRef.current;
      const trimmedText = text.trim();
      const hasImages = Array.isArray(images) && images.length > 0;
      // Nothing to send is not a failure — there's nothing to put back.
      if (!trimmedText && !hasImages) return { ok: true };
      // U23b — a resting tab wakes on its first send (or slash command).
      if (!id && restingIdRef.current) id = await wake();
      // No bound session yet: the message can't go anywhere, so report it
      // undelivered and let the composer keep it (CC 2.1.299 parity).
      if (!id) return { ok: false, error: "no session" };
      // The caller started on another session (it switched during an await):
      // don't deliver this message to the session that is bound now.
      if (opts?.expectSessionId && opts.expectSessionId !== id) return { ok: false, error: "no session" };
      const isSlash = !!opts?.asSlashCommand;
      const fromSuggestion = !!opts?.fromSuggestion;
      const fromGoal = !!opts?.fromGoal;
      // Clear any standing recap banner — once the user is talking again
      // the "where were we?" hint is by definition stale. The server-side
      // session also aborts any in-flight recap on sendInput, so this is
      // just the visible mirror of that contract.
      setSessionRecap({
        status: "idle",
        text: null,
        at: null,
        origin: null,
        errorReason: null,
      });
      // Normalize image shape (mint a stable client id + ordinal) for the
      // optimistic user bubble we may render below.
      const normalized = hasImages
        ? images!.map((img, i) => ({
            id: img.id ?? crypto.randomUUID(),
            ordinal: typeof img.ordinal === "number" ? img.ordinal : i + 1,
            data: img.data,
            mediaType: img.mediaType,
          }))
        : undefined;
      // Mint the uuid up front so the optimistic bubble and the server POST
      // share the same id — needed for the rollback path below when the
      // server decides this message landed in the queue instead of running.
      const uuid = crypto.randomUUID();
      // Slash commands don't render as user messages — the server emits a
      // `slash_invoked` system pill in their place. Skipping the optimistic
      // add keeps the chat clean even before the SSE pill arrives.
      const showedOptimisticBubble = !isSlash;
      if (showedOptimisticBubble) {
        const sentAt = Date.now();
        setMessages((prev) => [
          ...prev,
          {
            uuid,
            role: "user",
            blocks: [{ kind: "text", text }],
            ...(normalized ? { images: normalized } : {}),
            createdAt: sentAt,
            // CC 2.1.275 — dimmed until the model receives it (turn_status
            // running clears this).
            pending: true,
          },
        ]);
      }
      // Badge this bubble as auto-suggested right away (the server persists it
      // server-side so it survives reload). Keyed by the same uuid that lands
      // in the JSONL, so the reload-time DB lookup re-marks the same message.
      if (fromSuggestion) {
        setSuggestedUuids((prev) => new Set(prev).add(uuid));
      }
      if (fromGoal) {
        setGoalUuids((prev) => new Set(prev).add(uuid));
      }
      setPromptSuggestions([]);
      // We DON'T flip `pending` to true here anymore — the server decides
      // whether this message runs now or gets enqueued, and we won't know
      // which until the POST resolves. The SSE `turn_status` echo (and
      // `queue:updated` if it was enqueued) will set the right state.
      setErrors([]);
      setProcessExited(false);
      // Roll back any optimistic bubble we added — there's no message in
      // flight, so it must not sit in the transcript (dimmed "Sending…"
      // forever) as if it had been sent. The caller gets `ok: false` and the
      // composer puts the text back in the box.
      const rollBack = () => {
        if (showedOptimisticBubble) {
          setMessages((prev) => prev.filter((m) => m.uuid !== uuid));
        }
      };
      let res: Response;
      try {
        res = await fetch(`/api/sessions/${id}/input`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            text,
            images: normalized,
            uuid,
            ...(isSlash ? { slash: true } : {}),
            ...(fromSuggestion ? { fromSuggestion: true } : {}),
            ...(fromGoal ? { fromGoal: true } : {}),
            ...(opts?.inlinePastes?.length ? { inlinePastes: opts.inlinePastes } : {}),
          }),
        });
      } catch {
        // CC 2.1.299 parity — "Fixed Remote Control sessions whose computer
        // can't be reached still appearing to send your messages; your text
        // now stays in the box". A network failure used to throw straight out
        // of here (callers fire-and-forget), leaving the optimistic bubble
        // stuck as pending and the composer already wiped. The composer
        // passes `reportsFailureInline` and shows its own "Couldn't reach
        // Claudius" hint, so it skips the banner (a second one would just
        // duplicate it); every other caller fires and forgets, so it keeps
        // the banner rather than dropping the message silently. (An HTTP
        // rejection below always keeps its banner — it carries the status.)
        if (!opts?.reportsFailureInline) {
          setErrors((e) => [...e, "send failed: couldn't reach Claudius"]);
        }
        rollBack();
        return { ok: false, error: "network" };
      }
      if (!res.ok) {
        // CC 2.1.311 — a 503 means the session's SDK process is gone and
        // couldn't be restarted; the server says why.
        let detail = String(res.status);
        if (res.status === 503) {
          const body = (await res.json().catch(() => null)) as { error?: string } | null;
          if (body?.error) detail = body.error;
        }
        setErrors((e) => [...e, `send failed: ${detail}`]);
        rollBack();
        return { ok: false, error: `http ${res.status}` };
      }
      // Parse the server's decision: did the message dispatch now, or get
      // queued? If queued, we need to roll back the optimistic user bubble
      // — it'll reappear in the QueueIndicator strip via the next
      // `queue:updated` SSE echo, and only land in `messages` when the
      // server's drain feeds it through `sendInput` (which broadcasts the
      // bubble back to us via SSE with this same uuid).
      try {
        const body = (await res.json()) as { queued?: boolean };
        if (body?.queued && showedOptimisticBubble) {
          setMessages((prev) => prev.filter((m) => m.uuid !== uuid));
        }
      } catch {
        // best-effort — if the response body is unparseable, assume the
        // optimistic path and let the SSE echo reconcile.
      }
      return { ok: true };
    },
    [wake],
  );

  const enqueue = useCallback(
    async (text: string, images?: AttachedImage[]): Promise<SendResult> => {
      let id = sessionIdRef.current;
      if (!text.trim() && (!images || images.length === 0)) return { ok: true };
      // U23b — staging a message is an act too: wake a resting tab.
      if (!id && restingIdRef.current) id = await wake();
      if (!id) return { ok: false, error: "no session" };
      // CC 2.1.347 — a staged message keeps its first line's indentation too
      // (pasted code), like a direct send; see `outgoingPromptText`.
      const outgoing = outgoingPromptText(text);
      // Explicit "stage this for later" — bypass the server's idle check
      // with `forceQueue: true` so a fresh send doesn't sneak in front of
      // the already-staged item. The `queue:updated` SSE echo will paint
      // the new item into the QueueIndicator strip.
      try {
        const res = await fetch(`/api/sessions/${id}/input`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            text: outgoing,
            ...(images && images.length ? { images } : {}),
            forceQueue: true,
          }),
        });
        // CC 2.1.299 parity — report a rejected enqueue instead of letting
        // the caller believe the message was staged.
        if (!res.ok) return { ok: false, error: `http ${res.status}` };
        return { ok: true };
      } catch {
        // An offline tab can't stage anything; say so rather than silently
        // dropping it, so the caller can keep the text.
        return { ok: false, error: "network" };
      }
    },
    [wake],
  );

  const cancelQueued = useCallback(async (qid: string) => {
    const id = sessionIdRef.current;
    if (!id) return;
    try {
      await fetch(`/api/sessions/${id}/queue/${qid}`, { method: "DELETE" });
    } catch {
      // ignore — SSE echo will reflect whatever did/didn't change
    }
  }, []);

  const editQueued = useCallback(
    async (qid: string): Promise<{ text: string; images?: AttachedImage[] } | null> => {
      const id = sessionIdRef.current;
      if (!id) return null;
      // DELETE returns the full row content (text + images) for the
      // composer to pre-fill. Images aren't in the `queue:updated` snapshot
      // (kept slim), so this round-trip is the only way to get the
      // original base64 blobs back.
      let res: Response;
      try {
        res = await fetch(`/api/sessions/${id}/queue/${qid}`, { method: "DELETE" });
      } catch {
        return null;
      }
      if (!res.ok) return null;
      type EditedRow = { text?: string; images?: AttachedImage[] };
      let body: EditedRow | null = null;
      try {
        body = (await res.json()) as EditedRow;
      } catch {
        return null;
      }
      if (!body || typeof body.text !== "string") return null;
      return {
        text: body.text,
        ...(body.images && body.images.length ? { images: body.images } : {}),
      };
    },
    [],
  );

  const reorderQueued = useCallback(async (qid: string, dir: -1 | 1) => {
    const id = sessionIdRef.current;
    if (!id) return;
    const direction = dir === -1 ? "up" : "down";
    try {
      await fetch(`/api/sessions/${id}/queue/${qid}/move`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ direction }),
      });
    } catch {
      // ignore — SSE echo reflects any swap that landed
    }
  }, []);

  const sendQueuedNow = useCallback(async (qid: string) => {
    const id = sessionIdRef.current;
    if (!id) return;
    // Per-message override of the workspace `queueDispatchMode` setting:
    // server atomically pops this row and pushes it into the SDK input
    // pipe so it runs as the very next turn — even when the agent is
    // currently working. A `queue:updated` SSE echoes the removal and
    // the user bubble appears when `sendInput`'s broadcast lands.
    try {
      await fetch(`/api/sessions/${id}/queue/${qid}/send-now`, {
        method: "POST",
      });
    } catch {
      // best-effort — the item stays queued on transient failure
    }
  }, []);

  const sendAllQueuedNow = useCallback(async () => {
    const id = sessionIdRef.current;
    if (!id) return;
    // Ctrl+Enter send-now key (Claude Code parity, 2.1.275 / 2.1.281): flush
    // every queued message at once so it joins the in-flight turn; the CLI
    // moves running tools to the background rather than cancelling. Server
    // side this is the per-item pop+send primitive behind `sendQueuedNow`,
    // looped with `priority: "now"` — see
    // `app/api/sessions/[id]/queue/send-all/route.ts`.
    try {
      await fetch(`/api/sessions/${id}/queue/send-all`, { method: "POST" });
    } catch {
      // best-effort — items stay queued on transient failure, same as
      // sendQueuedNow above
    }
  }, []);

  const resolvePermission = useCallback(async (requestId: string, decision: PermissionDecision) => {
    const id = sessionIdRef.current;
    if (!id) return;
    // Drop just this one — the next queued request (if any) shows next.
    promptGoneRef.current.add(requestId);
    setPendingPermissions((prev) => dropPrompt(prev, requestId));
    await fetch(`/api/sessions/${id}/permission`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ requestId, decision }),
    });
    // Queue drain is server-driven now — `Session.resolvePermission` calls
    // `flushQueueIfIdle()` after a successful resolve. No client trigger.
  }, []);

  const resolveElicitation = useCallback(async (requestId: string, decision: ElicitationDecision) => {
    const id = sessionIdRef.current;
    if (!id) return;
    promptGoneRef.current.add(requestId);
    setPendingElicitations((prev) => dropPrompt(prev, requestId));
    await fetch(`/api/sessions/${id}/elicitation`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ requestId, decision }),
    }).catch(() => {});
  }, []);

  const submitAskAnswer = useCallback(
    async (requestId: string, answers: AskAnswer[]) => {
      const id = sessionIdRef.current;
      if (!id) return;
      promptGoneRef.current.add(requestId);
      setPendingAsks((prev) => dropPrompt(prev, requestId));
      await fetch(`/api/sessions/${id}/ask-answer`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ requestId, answers }),
      }).catch(() => {});
    },
    [],
  );

  // Forward the feedback nudge to `/api/feedback` (stores locally + forwards to
  // Anthropic). We DON'T clear `feedbackSurvey` here — the banner stays mounted
  // to show the result (and the graceful-fail message) and calls
  // `dismissFeedback` when it's done. The server defaults `surface`, so we only
  // send the session id + the user's rating/comment.
  const submitFeedback = useCallback(
    async (input: { rating?: "up" | "down"; comment: string; attachTranscript?: boolean }) => {
      const id = sessionIdRef.current;
      if (!id) return { ok: false, stored: false, forwarded: false };
      try {
        const res = await fetch(`/api/feedback`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            sessionId: id,
            rating: input.rating,
            comment: input.comment,
            attachTranscript: input.attachTranscript,
          }),
        });
        const j = (await res.json().catch(() => ({}))) as {
          ok?: boolean;
          stored?: boolean;
          forwarded?: boolean;
          /** CC 2.1.309 — why Anthropic refused the forward, when it said. */
          reason?: string;
        };
        if (!res.ok) {
          // Error responses carry machine codes in `reason` (e.g. the 409's
          // "session-unavailable") — never show those as a refusal.
          return { ok: false, stored: j.stored ?? false, forwarded: j.forwarded ?? false };
        }
        const reason = typeof j.reason === "string" && j.reason ? { reason: j.reason } : {};
        return { ok: j.ok ?? true, stored: j.stored ?? true, forwarded: j.forwarded ?? false, ...reason };
      } catch {
        return { ok: false, stored: false, forwarded: false };
      }
    },
    [],
  );

  const dismissFeedback = useCallback(() => {
    setFeedbackSurvey(null);
  }, []);

  const dismissOpusOverloadNudge = useCallback(() => {
    setOpusOverloadNudge(null);
  }, []);

  const dismissLongContextCreditsNudge = useCallback(() => {
    setLongContextCreditsNudge(null);
  }, []);

  const dismissAuthFailedNudge = useCallback(() => {
    setAuthFailedNudge(null);
  }, []);

  const dismissTokenExpiringNudge = useCallback(() => {
    setTokenExpiringNudge(null);
  }, []);

  const dismissFastModeNotice = useCallback(() => {
    setFastModeNotice(null);
  }, []);

  const dismissChatCommandModelNotice = useCallback(() => {
    setChatCommandModelNotice(null);
  }, []);

  const dismissModelSwitchNotice = useCallback(() => {
    setModelSwitchNotice(null);
  }, []);

  const dismissAdvisorDisabledNotice = useCallback(() => {
    setAdvisorDisabledNotice(null);
  }, []);

  const dismissAutoModeOffNotice = useCallback(() => {
    setAutoModeOffNotice(null);
  }, []);

  const dismissModeChangeRefusedNotice = useCallback(() => {
    setModeChangeRefusedNotice(null);
  }, []);

  /**
   * Re-enable the advisor after it was auto-disabled on a model change.
   * Calls the same advisor route the picker uses, so both settings.json and
   * the flag-settings layer are updated. Clears the toast on success.
   */
  const reEnableAdvisor = useCallback(
    async (advisorModel: string) => {
      const id = sessionIdRef.current;
      if (!id) return;
      // Optimistic: update the advisor state and clear the toast so the
      // button doesn't sit in a spinner state waiting for the network.
      setAdvisorModelState(advisorModel);
      setAdvisorDisabledNotice(null);
      await fetch(`/api/sessions/${id}/advisor`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ model: advisorModel }),
      }).catch(() => {});
    },
    [],
  );

  const requestRecap = useCallback(async (origin: "away" | "manual" = "manual") => {
    const id = sessionIdRef.current;
    if (!id) return;
    // Flip to "loading" optimistically so the UI can paint a spinner before
    // the SSE event lands. The server's `session_recap` /
    // `session_recap_error` transitions us back out of this state. If the
    // POST itself fails (network / 404), roll back to idle — the banner
    // shouldn't be stuck on a spinner.
    setSessionRecap((cur) => ({
      ...cur,
      status: "loading",
      origin,
    }));
    try {
      const res = await fetch(`/api/sessions/${id}/recap`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ origin }),
      });
      if (!res.ok) {
        setSessionRecap({
          status: "idle",
          text: null,
          at: null,
          origin: null,
          errorReason: null,
        });
      }
    } catch {
      setSessionRecap({
        status: "idle",
        text: null,
        at: null,
        origin: null,
        errorReason: null,
      });
    }
  }, []);

  const dismissRecap = useCallback(() => {
    setSessionRecap({
      status: "idle",
      text: null,
      at: null,
      origin: null,
      errorReason: null,
    });
  }, []);

  const interrupt = useCallback(async () => {
    const id = sessionIdRef.current;
    if (!id) return;
    const res = await fetch(`/api/sessions/${id}/interrupt`, { method: "POST" });
    setPendingTracked(false);
    // SDK 0.3.205 — on a CLI advertising `interrupt_receipt_v1`, the route
    // returns `stillQueued` uuids of async user messages that will still
    // run despite this Stop (queued commands, or a batch already dequeued
    // for the imminent turn). Surface an info pill so the user isn't
    // surprised when queued input keeps executing after they hit Stop.
    // Older CLIs / a rejected interrupt degrade to `[]` server-side, so
    // this is a no-op there.
    try {
      const data = (await res.json()) as { stillQueued?: unknown };
      const stillQueued = Array.isArray(data.stillQueued)
        ? data.stillQueued.filter((v): v is string => typeof v === "string")
        : [];
      if (stillQueued.length > 0) {
        const anchor = lastAssistantUuidRef.current;
        setSystemEntries((prev) => [
          ...prev,
          {
            uuid: crypto.randomUUID(),
            afterMessageUuid: anchor,
            kind: "info" as const,
            label: `Stop: ${stillQueued.length} queued message${stillQueued.length === 1 ? "" : "s"} will still run`,
          },
        ]);
      }
    } catch {
      // Non-JSON / network hiccup on an already-fired Stop — nothing to
      // recover, the interrupt itself already went out above.
    }
  }, [setPendingTracked]);

  /**
   * Forcefully reclaim the write lock for this session. Issues a PATCH to the
   * server; all connected clients receive `holder_changed` over SSE so any
   * tab that was previously the holder renders read-only immediately — even
   * across different browsers or Electron + browser contexts.
   */
  const takeOver = useCallback(async () => {
    // U23a — the session is owned by another Claudius process: resume it
    // here with `takeover: true`, which rewrites its lock (the other process
    // closes its CLI on its next check).
    const owned = restingIdRef.current;
    if (owned && ownedElsewhereRef.current) {
      await createSession({ resume: owned, takeover: true });
      return;
    }
    const id = sessionIdRef.current;
    if (!id) return;
    await fetch(`/api/sessions/${id}/holder`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ tabId: myTabId }),
    });
  }, [myTabId, createSession]);

  const setPermissionMode = useCallback(async (mode: PermissionMode) => {
    // U23b — a mode change is an act: wake a resting tab first.
    const id = sessionIdRef.current ?? (restingIdRef.current ? await wake() : null);
    if (!id) return;
    const req = ++permissionModeReqRef.current;
    setPermissionModeState(mode);
    setModeChangeRefusedNotice(null);
    const res = await fetch(`/api/sessions/${id}/mode`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ mode }),
    }).catch(() => null);
    // CC 2.1.314 — a refused switch (409) leaves the session in the mode it
    // was in. Show that mode and say so, unless a newer pick superseded this
    // request or the user moved to another session meanwhile.
    // SDK 0.3.332 — a 200 with `substituted`: the engine took the switch but
    // landed in another mode. Same notice slot, its own wording.
    if (!res || (res.status !== 409 && !res.ok)) return;
    const body = (await res.json().catch(() => null)) as {
      mode?: PermissionMode;
      refused?: { requested?: PermissionMode; reason?: string };
      substituted?: { requested?: PermissionMode };
    } | null;
    if (!body?.mode || req !== permissionModeReqRef.current || sessionIdRef.current !== id) return;
    if (res.status !== 409 && !body.substituted) return;
    setPermissionModeState(body.mode);
    setModeChangeRefusedNotice({
      uuid: crypto.randomUUID(),
      requested: body.refused?.requested ?? body.substituted?.requested ?? mode,
      mode: body.mode,
      reason: body.refused?.reason ?? "",
      ...(res.status !== 409 ? { kind: "substituted" as const } : {}),
    });
  }, [wake]);

  const resolvePlan = useCallback(async (decision: PlanDecision) => {
    const id = sessionIdRef.current;
    if (!id) return;
    // Snapshot the pending request so we can clear local state immediately
    // (closes the modal) while the POST is in flight. If there's nothing
    // pending, treat as a no-op — the prompt was already resolved.
    const pending = pendingPlanRef.current;
    if (!pending) return;
    setPendingPlan(null);
    pendingPlanRef.current = null;
    await fetch(`/api/sessions/${id}/plan`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ requestId: pending.requestId, decision }),
    }).catch(() => {});
  }, []);

  // One transcript page before `list`'s oldest bubble, merged into
  // `messages`. Resolves to the page's fresh bubbles and whether more history
  // is above, or null when the page couldn't be read. Takes the list to page
  // from rather than reading `messagesRef`, which only catches up once React
  // commits: `jumpToUuid` pages again before that (U01o).
  const fetchOlderPage = useCallback(
    async (
      id: string,
      list: DisplayMessage[],
    ): Promise<{ fresh: DisplayMessage[]; hasMore: boolean } | null> => {
      // The transcript route looks up `before` against the JSONL's raw
      // wrapper uuids — pass an SDK wrapper uuid (the first split folded
      // into the head bubble) instead of the bubble's primary identity
      // (which is the Anthropic `message.id`, not present in JSONL records'
      // top-level `uuid` field). For user-message heads, the primary uuid
      // IS the wrapper uuid, so the fallback works without extra cases.
      const headBubble = list[0];
      const head =
        headBubble?.foldedSdkUuids?.values().next().value ?? headBubble?.uuid;
      const url = head
        ? `/api/sessions/${id}/transcript?before=${encodeURIComponent(head)}&limit=50`
        : `/api/sessions/${id}/transcript?limit=50`;
      const res = await fetch(url);
      if (!res.ok) {
        // A non-OK response — most commonly the 400 "before uuid not found"
        // when the head cursor doesn't resolve against the JSONL's raw
        // wrapper uuids — means we cannot advance the cursor. Clear
        // hasMoreAbove so the top sentinel unmounts and its
        // IntersectionObserver stops re-firing loadOlder in a tight loop
        // (the "Loading older messages…" / "Scroll up" flicker).
        setHasMoreAbove(false);
        return null;
      }
      const data = (await res.json()) as {
        messages: Array<Record<string, unknown>>;
        hasMore: boolean;
        resumeGap?: { uuid?: unknown; content?: unknown };
      };
      const synth = synthesizeOlder(data.messages);
      // synthesizeOlder drops the compaction summary as plumbing; restore its
      // divider when this page reaches the top of the history (CC 2.1.301).
      setSystemEntries((prev) =>
        withPagedResumeGap(withPagedCompactBoundary(prev, data.messages, data.hasMore), data.resumeGap),
      );
      // Compute fresh prepends against the list up front so we can tell
      // whether this page actually moved the head cursor. The cursor is
      // always the list's oldest bubble; if nothing fresh is prepended the
      // head can't change, so a subsequent loadOlder would re-fetch this
      // exact page forever — the second source of the flicker.
      const seen = new Set(list.map((m) => m.uuid));
      const fresh = synth.messages.filter((m) => !seen.has(m.uuid));
      if (fresh.length > 0) {
        setMessages((prev) => {
          // Re-dedupe against the latest list in case the head/tail shifted
          // between snapshot and commit (SSE append, snapshot inject).
          const seenNow = new Set(prev.map((m) => m.uuid));
          const stillFresh = fresh.filter((m) => !seenNow.has(m.uuid));
          return stillFresh.length > 0 ? [...stillFresh, ...prev] : prev;
        });
        setHasMoreAbove(data.hasMore);
        return { fresh, hasMore: data.hasMore };
      }
      // Page resolved but every record dedupes against what's already
      // loaded — no forward progress is possible. Stop paginating.
      setHasMoreAbove(false);
      return { fresh, hasMore: false };
    },
    [],
  );

  const loadOlder = useCallback(async () => {
    const id = sessionIdRef.current;
    if (!id) return;
    if (!hasMoreAbove) return;
    if (loadingOlder) return;
    setLoadingOlder(true);
    try {
      await fetchOlderPage(id, messagesRef.current);
    } finally {
      setLoadingOlder(false);
    }
  }, [hasMoreAbove, loadingOlder, fetchOlderPage]);

  // Populate the ref declared before applyEvent: page older history in until
  // every orphaned task's tool_use shows, then stand in for the ones still
  // missing at the top. Like `jumpToUuid`, it pages from its own view (the
  // committed list plus the pages it merged): `messagesRef` and
  // `hasMoreAboveRef` only catch up once React commits, after each `await`
  // below has continued, so reading them re-fetched the same cursor (U01r).
  useEffect(() => {
    loadUntilTasksFoundRef.current = async (
      tasks: Array<{ toolUseId: string; entry: TaskSnapshotEntry }>,
    ) => {
      let loaded: DisplayMessage[] = [];
      let more = hasMoreAboveRef.current;
      const id = sessionIdRef.current;
      // Cap at 200 pages — same defensive limit as jumpToUuid.
      for (let i = 0; i < 200; i++) {
        const stillUnlinked = tasks.filter(
          ({ toolUseId }) => !findToolUseBlock(toolUseId, withPagesLoaded(messagesRef.current, loaded)),
        );
        if (stillUnlinked.length === 0) break;
        if (!more) {
          // Reached the beginning of history without finding the parent
          // messages. Most likely cause: the SDK's automatic compaction
          // rewrote the JSONL and the original assistant messages are gone.
          // Synthesize minimal assistant messages so the TaskBlock can still
          // render with the SQLite-recovered metadata and inner conversation.
          const synthetic: DisplayMessage[] = stillUnlinked.map(({ toolUseId, entry }) => {
            // A workflow's aggregate task never captures inner messages — its
            // child agents register their conversations under their own
            // tool_use_ids (each surfaces as a separate `local_agent` task).
            // Routing it through TaskBlock would always render an empty "No
            // subagent messages captured." box. Synthesize a "Workflow" block
            // instead so it routes to WorkflowBlock, which renders the
            // recovered name / status / summary joined from the snapshot task.
            const isWorkflow = entry.taskType === "local_workflow";
            return {
              uuid: `recovered-task-${toolUseId}`,
              role: "assistant" as const,
              blocks: [
                {
                  kind: "tool_use" as const,
                  id: toolUseId,
                  // "Workflow" routes to WorkflowBlock; "Agent" satisfies
                  // isSubagentToolName so AssistantMessage routes to TaskBlock.
                  name: isWorkflow ? "Workflow" : "Agent",
                  input: isWorkflow
                    ? {
                        // WorkflowBlock falls back to `input.name` for the pill
                        // when no script (and thus no parsed meta) is present.
                        name: entry.workflowName ?? "Workflow",
                      }
                    : {
                        // `subagent_type` is what TaskBlock shows as the pill label.
                        subagent_type: entry.taskType ?? "Agent",
                        description: entry.description ?? "",
                        prompt: "",
                      },
                  // Pre-populate the result so the pill shows "completed"
                  // rather than "running" when the status is known.
                  ...(entry.status !== "running"
                    ? {
                        result: {
                          content: entry.summary ?? "",
                          isError: entry.status === "failed",
                        },
                      }
                    : {}),
                },
              ],
            };
          });
          setMessages((prev) => {
            const seenUuids = new Set(prev.map((m) => m.uuid));
            const fresh = synthetic.filter((m) => !seenUuids.has(m.uuid));
            return fresh.length > 0 ? [...fresh, ...prev] : prev;
          });
          break;
        }
        // loadOlder's guards: no session, or a page already in flight.
        if (!id || loadingOlder) break;
        setLoadingOlder(true);
        let page: { fresh: DisplayMessage[]; hasMore: boolean } | null;
        try {
          page = await fetchOlderPage(id, withPagesLoaded(messagesRef.current, loaded));
        } finally {
          setLoadingOlder(false);
        }
        // A page that couldn't be read ends the history (fetchOlderPage
        // cleared hasMoreAbove): the next turn stands in for what's left.
        if (page) loaded = [...page.fresh, ...loaded];
        more = page?.hasMore ?? false;
      }
    };
  }, [loadingOlder, fetchOlderPage]);

  /**
   * Make sure a given uuid is loaded into `messages` state, paginating older
   * pages as needed. Accepts either a bubble's primary uuid (Anthropic
   * `message.id` for assistants, wrapper uuid for users) OR any SDK wrapper
   * uuid that was folded into a bubble — search hits carry the latter.
   *
   * Returns the bubble's primary uuid on success (use that for highlight /
   * scroll-into-view, which key on `data-message-uuid` set from the primary),
   * or null if the head of the transcript was reached without a match.
   */
  const jumpToUuid = useCallback(
    async (uuid: string): Promise<string | null> => {
      // The pages this jump merged, oldest first. `messagesRef` and
      // `hasMoreAboveRef` only catch up once React commits, which is after
      // each `await` below has continued, so the jump keeps its own view:
      // reading the refs alone re-fetched the same cursor and gave up after
      // the first page (U01o).
      let loaded: DisplayMessage[] = [];
      const known = (): DisplayMessage[] => withPagesLoaded(messagesRef.current, loaded);
      const resolve = (): string | null => {
        for (const m of known()) {
          if (m.uuid === uuid) return m.uuid;
          if (m.foldedSdkUuids?.has(uuid)) return m.uuid;
        }
        return null;
      };
      const first = resolve();
      if (first) return first;
      // loadOlder's guards: no session, or a page already in flight.
      const id = sessionIdRef.current;
      if (!id || loadingOlder) return null;
      let more = hasMoreAboveRef.current;
      // Cap iterations defensively — transcripts above ~10k messages are
      // pathological enough that we'd rather give up than spin.
      for (let i = 0; i < 200; i++) {
        if (!more) break;
        setLoadingOlder(true);
        let page: { fresh: DisplayMessage[]; hasMore: boolean } | null;
        try {
          page = await fetchOlderPage(id, known());
        } finally {
          setLoadingOlder(false);
        }
        if (!page) break;
        loaded = [...page.fresh, ...loaded];
        more = page.hasMore;
        const next = resolve();
        if (next) return next;
      }
      return resolve();
    },
    [loadingOlder, fetchOlderPage],
  );

  const setModel = useCallback(
    async (m: string | null, source: "picker" | "chat_command" = "picker") => {
    // U23b — so is a model pick.
    const id = sessionIdRef.current ?? (restingIdRef.current ? await wake() : null);
    if (!id) return;
    setModelState(m);
    try {
      const r = await fetch(`/api/sessions/${id}/model`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ model: m, source }),
      });
      if (!r.ok) {
        // SDK rejected the switch (route returns 409 + the authoritative
        // current model). Revert to what the server reports — using the
        // response avoids reading a stale closure of `model` here — and
        // raise the transient toast so the user sees why the picker
        // didn't take.
        const body = (await r.json().catch(() => ({}))) as {
          error?: string;
          model?: string | null;
        };
        setModelState(typeof body.model === "string" ? body.model : null);
        setModelSwitchNotice({
          uuid: crypto.randomUUID(),
          attempted: m,
          error: body.error ?? `HTTP ${r.status}`,
        });
      } else if (source === "chat_command" && m) {
        // CC 2.1.316 — the unknown-model warning also rides the response, so
        // this tab shows it whichever of the response / `model_changed`
        // broadcast lands first. Merge into the switch notice if the
        // broadcast already raised it, otherwise raise it. Skipped once the
        // user has moved to another session (both awaits are race windows)
        // or the broadcast already handled this warning id.
        const body = (await r.json().catch(() => ({}))) as {
          unrecognizedModelWarning?: string;
          unrecognizedModelWarningId?: string;
        };
        if (sessionIdRef.current !== id) return;
        const warning = body.unrecognizedModelWarning;
        const warningId = body.unrecognizedModelWarningId;
        const handled = !!warningId && handledUnknownModelWarningIdsRef.current.has(warningId);
        if (typeof warning === "string" && warning && !handled) {
          if (warningId) handledUnknownModelWarningIdsRef.current.add(warningId);
          setChatCommandModelNotice((prev) =>
            prev && prev.reason === "chat_command" && prev.model === m
              ? { ...prev, unrecognizedModelWarning: warning }
              : { uuid: crypto.randomUUID(), model: m, reason: "chat_command", unrecognizedModelWarning: warning },
          );
        }
      }
    } catch {
      // Network blip — leave the optimistic state and let the next event /
      // refresh reconcile. We deliberately don't toast here: a transient
      // network error isn't a model rejection.
    }
  }, [wake]);

  /**
   * Effort/reasoning level. Routed through a dedicated `/effort` API route
   * that calls `Query.applyFlagSettings({ effortLevel: <level> })` on the
   * server. The first cut sent `/effort <level>` as a slash command, but
   * the SDK doesn't register that command and answered with
   * "/effort isn't available in this environment." — leaving the picker
   * looking like it worked while the model kept its prior effort.
   *
   * `"auto"` clears the override and restores adaptive thinking. We
   * optimistic-mirror the pick locally so the SessionCard pill reflects
   * the chosen level immediately; the SDK doesn't emit an
   * `effort_changed` event we can subscribe to, so this mirror is the
   * source of truth as long as users only change effort through the
   * picker.
   */
  // CC 2.1.312 — the one decision behind the pill's "may wait" note and the
  // `/effort` toast: what picking `level` now would do to the wait state.
  const nextEffortWait = useCallback(
    (level: "low" | "medium" | "high" | "xhigh" | "max" | "auto"): EffortWaitState =>
      effortPicked(effortWaitRef.current, {
        pending: pendingRef.current,
        picked: level,
        shownBefore: appliedEffortRef.current ?? effortRef.current,
        noEffortParam: appliedEffortRef.current === null,
      }),
    [],
  );
  const effortChangeWouldWait = useCallback(
    (level: "low" | "medium" | "high" | "xhigh" | "max" | "auto") => nextEffortWait(level).waits,
    [nextEffortWait],
  );

  const setEffort = useCallback(
    async (
      level: "low" | "medium" | "high" | "xhigh" | "max" | "auto",
      opts?: { sessionOnly?: boolean },
    ) => {
      // U23b — and an effort change.
      const id = sessionIdRef.current ?? (restingIdRef.current ? await wake() : null);
      if (!id) return;
      // CC 2.1.284: ultracode is independent of effort and stays on across a
      // level change — send the current ultracode state so the server passes
      // both keys to applyFlagSettings (an effortLevel sent alone would turn it
      // off). The mirror is left untouched.
      // CC 2.1.312 — mid-turn, the running request keeps the level it was
      // sent with; note it on the pill until a later request picks this up.
      updateEffortWait(nextEffortWait(level));
      setEffortState(level);
      // Drop the old applied level so the pill shows the new pick right away
      // instead of the previous level. The server sends a fresh
      // `effort_applied` once the SDK has applied the change.
      setAppliedEffort(undefined);
      await fetch(`/api/sessions/${id}/effort`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          level,
          ultracode: ultracodeRef.current,
          ...(opts?.sessionOnly ? { sessionOnly: true } : {}),
        }),
      }).catch(() => {});
    },
    [updateEffortWait, nextEffortWait, wake],
  );

  /**
   * Toggle "ultracode" (Dynamic Workflows). Mirrors `setEffort` — POSTs to a
   * dedicated route that calls `applyFlagSettings({ ultracode })` server-
   * side. Since SDK 0.3.284 toggling ultracode (either way) keeps the
   * current effort level, so the effort mirror is left untouched.
   */
  const setUltracode = useCallback(
    async (enabled: boolean) => {
      const id = sessionIdRef.current;
      if (!id) return;
      setUltracodeState(enabled);
      await fetch(`/api/sessions/${id}/ultracode`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ enabled }),
      }).catch(() => {});
    },
    [],
  );

  /**
   * Toggle "fast mode". Mirrors `setUltracode` — POSTs to a dedicated route
   * that calls `applyFlagSettings({ fastMode })` server-side. Unlike ultracode
   * there's NO effort side effect: fast mode is orthogonal to effort, so the
   * effort mirror is left wherever the user last set it.
   *
   * CC 2.1.316 parity — "Deprecated fast mode for Opus 4.8 as of October 30,
   * 2026; it will be removed on November 30, 2026…Migrate to Opus 5.5 to
   * keep the speedup". The engine only tells the user from its own `/fast`
   * command; turning fast ON here (picker → `applyFlagSettings`) on Opus 4.8
   * raises the same text in the FastModeNoticePanel. `model` is the picker's
   * resolved id for the active row; without it the live model is used (an
   * unresolved alias like `opus` never matches).
   */
  const setFast = useCallback(async (enabled: boolean, model?: string) => {
    const id = sessionIdRef.current;
    if (!id) return;
    setFastEnabled(enabled);
    setFastAwaitingEngine(true);
    if (enabled) {
      const text = opus48FastDeprecationText(model ?? modelRef.current);
      if (text) setFastModeNotice({ uuid: crypto.randomUUID(), kind: "deprecation", text });
    }
    await fetch(`/api/sessions/${id}/fast`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ enabled }),
    }).catch(() => {});
  }, []);

  /**
   * Set the per-session advisor model. Mirrors `setFast` / `setUltracode`:
   * a dedicated route POSTs through to `applyFlagSettings({ advisorModel })`
   * server-side, and we optimistic-mirror locally so the picker reflects
   * the pick before the round-trip completes.
   *
   * `null` clears the per-session override and falls back to whatever
   * settings.json carries (forwarded once at session start). No SDK event
   * exists to confirm the change, so this mirror is the source of truth
   * until the user reloads — matching the effort/ultracode/fast story.
   */
  const setAdvisorModel = useCallback(async (model: string | null) => {
    const id = sessionIdRef.current;
    if (!id) return;
    setAdvisorModelState(model);
    await fetch(`/api/sessions/${id}/advisor`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ model }),
    }).catch(() => {});
  }, []);

  /**
   * Live-switch the main-thread agent via `applyFlagSettings` (SDK 0.3.161+).
   *
   * Optimistic: updates `mainAgent` immediately so the StatusLine badge
   * reflects the new agent before the network round-trip completes. Passes
   * `null` to reset to the default general-purpose agent. The server
   * broadcasts an `agent_changed` SSE event so all tabs stay in sync.
   */
  const setAgent = useCallback(async (name: string | null) => {
    const id = sessionIdRef.current;
    if (!id) return;
    setMainAgent(name);
    await fetch(`/api/sessions/${id}/agent`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ agent: name }),
    }).catch(() => {});
  }, []);

  /**
   * Escape hatch for session account pinning: move THIS session onto whatever
   * account profile is currently active, and rebuild its query so the new
   * credential takes effect immediately.
   *
   * The server restarts the SDK query under the same session id, so our
   * EventSource reconnects and replays on its own — we don't re-bind here.
   * Clearing `account` optimistically would flash the badge off and back on;
   * instead we let the fresh `ready` event be the source of truth.
   */
  const moveToActiveAccount = useCallback(async (): Promise<
    { ok: true } | { ok: false; error: string }
  > => {
    const id = sessionIdRef.current;
    if (!id) return { ok: false, error: "no active session" };
    try {
      const res = await fetch(`/api/sessions/${id}/account`, { method: "POST" });
      if (!res.ok) {
        const body = (await res.json().catch(() => ({}))) as { error?: string };
        return { ok: false, error: body.error ?? `HTTP ${res.status}` };
      }
      return { ok: true };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }, []);

  const renameTitle = useCallback(
    async (title: string): Promise<{ ok: true; warning?: string } | { ok: false; error: string }> => {
      const id = sessionIdRef.current;
      if (!id) return { ok: false, error: "no active session" };
      const trimmed = title.trim();
      if (!trimmed) return { ok: false, error: "title required" };
      // Optimistic local update — the SSE `session_title` event will confirm
      // (or, if the API call fails below, we revert).
      const prev = sessionTitle;
      setSessionTitle(trimmed);
      try {
        const res = await fetch(`/api/sessions/rename`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ sessionId: id, title: trimmed }),
        });
        if (!res.ok) {
          setSessionTitle(prev);
          const body = (await res.json().catch(() => ({}))) as { error?: string };
          return { ok: false, error: body.error ?? `HTTP ${res.status}` };
        }
        // Refresh the indexed sessions list so non-active *tabs* in the same
        // browser tab pick up the new title via tabLabelFor's lookup. The
        // active tab already reflects the rename through `sessionTitle` /
        // the SSE `session_title` event.
        void refreshSessions();
        // CC 2.1.319 — the rename took, but the transcript couldn't be updated.
        const body = (await res.json().catch(() => ({}))) as { warning?: unknown };
        return typeof body.warning === "string" && body.warning ? { ok: true, warning: body.warning } : { ok: true };
      } catch (err) {
        setSessionTitle(prev);
        return { ok: false, error: err instanceof Error ? err.message : String(err) };
      }
    },
    [sessionTitle, refreshSessions],
  );

  // Durably clear the agent's TodoWrite snapshot. POSTs to
  // `/api/sessions/:id/clear-todos`; the server nulls its in-memory
  // snapshot, persists the clear marker so a future server restart can't
  // resurrect the list from disk JSONL, and broadcasts
  // `session_snapshot { todos: [] }` which the reducer below collapses to
  // an empty `latestTodos`. We don't optimistically clear here — letting
  // the SSE round-trip drive the state update keeps this tab and siblings
  // in lock-step, and the round-trip is sub-frame for local servers.
  //
  // Errors are surfaced to the console (not silently swallowed) so a
  // broken click — most commonly a 503 from a stale dev-HMR Session
  // instance — actually tells the user what to do instead of looking like
  // the button does nothing.
  const clearTodos = useCallback(async (): Promise<void> => {
    const id = sessionIdRef.current;
    if (!id) return;
    try {
      const res = await fetch(`/api/sessions/${id}/clear-todos`, { method: "POST" });
      if (!res.ok) {
        const body = (await res.json().catch(() => ({}))) as { error?: string };

        console.warn(
          `[clearTodos] server returned ${res.status}: ${body.error ?? "no body"}`,
        );
      }
    } catch (err) {

      console.warn("[clearTodos] network error", err);
    }
  }, []);

  // Targeted per-item edit on the agent's TodoWrite snapshot — invoked
  // when the user clicks a status icon (toggle done) or × (delete) on a
  // banner / rail to-do entry. Routes to
  // `POST /api/sessions/:id/todos/:itemId`, which mutates the server's
  // in-memory snapshot, persists a `manualTodoOverrides[itemId]` entry
  // for restart durability, and broadcasts `session_snapshot { todos }`.
  // We let the SSE round-trip drive the state update (no optimistic mutation
  // here) so this tab and siblings stay in lock-step. Errors surface to
  // the console with the server-side reason — the most useful failure
  // modes (422 stale list, 503 dev-HMR stale instance) are diagnosable
  // from the console message.
  // Dismiss the auto-cleared toast — the toast component calls this when
  // its fade-out timer elapses, and the user's manual close button (×)
  // calls it eagerly. No-op if there's nothing showing.
  const dismissTodosAutoClearedCb = useCallback((): void => {
    setTodosAutoCleared(null);
  }, []);

  const updateTodoItem = useCallback(
    async (
      itemId: string,
      action: "complete" | "reopen" | "in_progress" | "delete",
    ): Promise<{ ok: true } | { ok: false; error: string }> => {
      const id = sessionIdRef.current;
      if (!id) return { ok: false, error: "no active session" };
      try {
        const res = await fetch(
          `/api/sessions/${id}/todos/${encodeURIComponent(itemId)}`,
          {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ action }),
          },
        );
        if (!res.ok) {
          const body = (await res.json().catch(() => ({}))) as { error?: string };
          const msg = body.error ?? `HTTP ${res.status}`;

          console.warn(`[updateTodoItem] server returned ${res.status}: ${msg}`);
          return { ok: false, error: msg };
        }
        return { ok: true };
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);

        console.warn("[updateTodoItem] network error", msg);
        return { ok: false, error: msg };
      }
    },
    [],
  );

  const clearGoal = useCallback(
    async (): Promise<{ ok: true } | { ok: false; error: string }> => {
      const id = sessionIdRef.current;
      if (!id) return { ok: false, error: "no active session" };
      const prev = goal;
      // Optimistic — the SSE `goal_changed` event confirms; revert on failure.
      setGoalState(null);
      try {
        const res = await fetch(`/api/sessions/${id}/goal`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ goal: null }),
        });
        if (!res.ok) {
          setGoalState(prev);
          const body = (await res.json().catch(() => ({}))) as { error?: string };
          return { ok: false, error: body.error ?? `HTTP ${res.status}` };
        }
        return { ok: true };
      } catch (err) {
        setGoalState(prev);
        return { ok: false, error: err instanceof Error ? err.message : String(err) };
      }
    },
    [goal],
  );

  const setGoal = useCallback(
    async (text: string): Promise<{ ok: true } | { ok: false; error: string }> => {
      const id = sessionIdRef.current;
      if (!id) return { ok: false, error: "no active session" };
      const trimmed = text.trim();
      if (!trimmed) return clearGoal();
      const prev = goal;
      // Optimistic — replacing a goal resets achievement. The SSE
      // `goal_changed` event confirms; revert on failure.
      setGoalState({
        text: trimmed,
        achieved: false,
        summary: null,
        setAt: Date.now(),
        achievedAt: null,
        endedBy: null,
      });
      try {
        const res = await fetch(`/api/sessions/${id}/goal`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ goal: trimmed }),
        });
        if (!res.ok) {
          setGoalState(prev);
          const body = (await res.json().catch(() => ({}))) as { error?: string };
          return { ok: false, error: body.error ?? `HTTP ${res.status}` };
        }
        return { ok: true };
      } catch (err) {
        setGoalState(prev);
        return { ok: false, error: err instanceof Error ? err.message : String(err) };
      }
    },
    [goal, clearGoal],
  );

  return {
    sessionId,
    ready,
    pending,
    backgroundTasks,
    turnStartedAt,
    lastTurnCompletedAt,
    observedPromptCacheTtl,
    promptCacheTouchedAt,
    readOnly: (holderTabId !== null && holderTabId !== myTabId) || ownedElsewhere !== null,
    takeOver,
    resting: restingId !== null && restingId === sessionId,
    ownedElsewhere,
    messages: sortedMessages,
    systemEntries,
    runningHook,
    needsInput,
    toolProgress,
    queue,
    pendingPermission,
    pendingPermissionCount: pendingPermissions.length,
    pendingBlockingPermission,
    pendingBlockingPermissionCount: blockingPermissions.length,
    pendingNonBlockingPermission,
    pendingAsk,
    pendingAskCount: pendingAsks.length,
    pendingElicitation,
    pendingElicitationCount: pendingElicitations.length,
    feedbackSurvey,
    opusOverloadNudge,
    apiRetry,
    longContextCreditsNudge,
    authFailedNudge,
    tokenExpiringNudge,
    tips,
    spinnerVerbs,
    sessionRecap,
    errors,
    processExited,
    createError,
    slashCommands,
    agents,
    mainAgent,
    account,
    transcriptPath,
    skippedBootSession,
    openElsewhereNotice,
    dismissOpenElsewhere,
    openSkippedBootSession,
    dismissSkippedBootSession,
    accountsConfigured,
    moveToActiveAccount,
    permissionMode,
    model,
    effort,
    appliedEffort,
    effortChangeWaits,
    effortChangeWouldWait,
    ultracode,
    // CC 2.1.341 — what the badge/toggle show: the engine's state once it
    // has reported one since the last toggle (see `effectiveFastMode`).
    fastMode: effectiveFastMode(fastMode, fastModeState, fastAwaitingEngine),
    advisorModel,
    sessions,
    skills,
    cwd,
    agentCwd,
    cwdMarkers,
    usage,
    planUsage,
    tasks,
    liveBackgroundTaskIds,
    subagentMessages,
    pendingPlan,
    fastModeState,
    fastModeDisabledReason,
    fastModeNotice,
    modelSwitchNotice,
    chatCommandModelNotice,
    advisorDisabledNotice,
    autoModeOffNotice,
    modeChangeRefusedNotice,
    promptSuggestions,
    suggestedUuids,
    goalUuids,
    replaying,
    streamStatus,
    hasMoreAbove,
    catchingUp,
    loadingOlder,
    latestTodos,
    todosStale,
    recentEdits,
    backgroundBashes,
    scheduledLoops,
    sdkQueuedTurns,
    toolHistory,
    sessionTitle,
    goal,
    send,
    enqueue,
    cancelQueued,
    editQueued,
    reorderQueued,
    sendQueuedNow,
    sendAllQueuedNow,
    resolvePermission,
    resolveElicitation,
    submitAskAnswer,
    submitFeedback,
    dismissFeedback,
    dismissOpusOverloadNudge,
    dismissLongContextCreditsNudge,
    dismissAuthFailedNudge,
    dismissTokenExpiringNudge,
    dismissFastModeNotice,
    dismissModelSwitchNotice,
    dismissChatCommandModelNotice,
    dismissAdvisorDisabledNotice,
    dismissAutoModeOffNotice,
    dismissModeChangeRefusedNotice,
    reEnableAdvisor,
    requestRecap,
    dismissRecap,
    interrupt,
    setPermissionMode,
    setModel,
    setEffort,
    setUltracode,
    setFast,
    setAdvisorModel,
    setAgent,
    switchSession,
    createNewSession,
    createSessionAt,
    createNewSessionWithDraft,
    refreshSessions,
    resolvePlan,
    loadOlder,
    jumpToUuid,
    renameTitle,
    setGoal,
    clearGoal,
    clearTodos,
    updateTodoItem,
    todosAutoCleared,
    dismissTodosAutoCleared: dismissTodosAutoClearedCb,
  };
}

type RawSDKMessage = {
  uuid?: string;
  type?: string;
  parent_tool_use_id?: string | null;
  message?: { id?: string; role?: string; content?: unknown };
  /**
   * ISO timestamp set by the SDK on user-message records in the JSONL.
   * Assistant records don't carry one — their `createdAt` stays undefined
   * on the older-pagination path and the UI hides the chip.
   */
  timestamp?: string;
  /**
   * Envelope flags the SDK writes on transcript-only plumbing messages —
   * `isMeta` (local-command-caveat wrappers around slash runs), and the
   * `isCompactSummary` / `isVisibleInTranscriptOnly` pair the SDK stamps on
   * the synthesized "Session continued from a previous conversation"
   * user-shaped record it emits right after a successful /compact. These
   * aren't in the SDK's TypeScript type but are present on the JSONL
   * envelope; `isSdkInternalEnvelope` reads them and the synthesizeOlder
   * loop skips matching records so paginated history doesn't show two
   * bonus user bubbles the user never typed.
   */
  isMeta?: boolean;
  isCompactSummary?: boolean;
  isVisibleInTranscriptOnly?: boolean;
  /**
   * SDK 0.3.205 — provenance of a user-role record (peer session, team
   * lead, channel). Only the `peer` shape is read (via `extractPeerOrigin`)
   * to drive the "From `<name>`" badge on the pagination path; other kinds
   * are ignored here the same as on the live path.
   */
  origin?: { kind?: string; from?: string; name?: string; body?: string };
};

/**
 * Attach a tool_result to the `tool_use` block with id `toolUseId` in `list`.
 * Returns `list` itself when no block matched, and otherwise a copy where only
 * the matching message (and its matching block) is replaced — every other
 * message keeps its object identity. CC 2.1.301: the subagent trail renders
 * each message through `memo(SubMessage)`, which a blanket `list.map(m =>
 * ({ ...m }))` on every tool_result defeated, reprocessing the whole trail.
 */
export function applyToolResultToList(
  list: DisplayMessage[],
  toolUseId: string,
  result: Extract<DisplayBlock, { kind: "tool_use" }>["result"],
): DisplayMessage[] {
  let next: DisplayMessage[] | null = null;
  for (let i = 0; i < list.length; i++) {
    const m = list[i];
    if (!m.blocks.some((b) => b.kind === "tool_use" && b.id === toolUseId)) continue;
    next ??= list.slice();
    next[i] = {
      ...m,
      blocks: m.blocks.map((b) => (b.kind === "tool_use" && b.id === toolUseId ? { ...b, result } : b)),
    };
  }
  return next ?? list;
}

/**
 * {@link applyToolResultToList} over every subagent trail: returns `trails`
 * itself when no trail held the tool_use, and otherwise replaces only the
 * trail(s) that did.
 */
export function applyToolResultToTrails(
  trails: Record<string, DisplayMessage[]>,
  toolUseId: string,
  result: Extract<DisplayBlock, { kind: "tool_use" }>["result"],
): Record<string, DisplayMessage[]> {
  let next: Record<string, DisplayMessage[]> | null = null;
  for (const [pid, list] of Object.entries(trails)) {
    const patched = applyToolResultToList(list, toolUseId, result);
    if (patched === list) continue;
    next ??= { ...trails };
    next[pid] = patched;
  }
  return next ?? trails;
}

/**
 * CC 2.1.301 — the resumed-transcript path after a `ready`. Only a `ready`
 * that CARRIES the field updates it: the stream route's belt-and-suspenders
 * `ready` (sent after the replay) and older server code paths emit one
 * without it, and treating that as "no path" wiped the value the replayed
 * `ready` had just set — so the compaction row never named the file. A
 * session switch clears it in `resetState`.
 */
export function nextTranscriptPath(
  prev: string | null,
  ev: { transcriptPath?: string },
): string | null {
  return "transcriptPath" in ev ? (ev.transcriptPath ?? null) : prev;
}

/**
 * CC 2.1.301 — re-create the top-of-thread compaction divider from a
 * `loadOlder` page. A resumed session's history starts at its last compaction
 * (`getSessionMessages` follows the chain from the boundary: a bare system
 * record, then the `isCompactSummary` continuation), and on reattach the
 * client only replays the last ~`tail` turns — so a resumed session with more
 * turns than that after the compaction never receives the summary record, and
 * `synthesizeOlder` drops it as plumbing. The divider (and the "earlier
 * messages are saved in …" line it carries for a resumed session) then never
 * appeared. When the page that reaches the top of the history (`hasMore`
 * false) holds the summary, add the anchorless divider — rendered above the
 * first message, below which pagination has nothing left to load.
 *
 * No-op (returns `prev`) when the divider already exists: an entry built from
 * the same summary or boundary record during replay (live compaction, or a
 * short resumed session whose window included it), or any anchorless one.
 */
export function withPagedCompactBoundary(
  prev: SystemEntry[],
  raw: ReadonlyArray<Record<string, unknown>>,
  hasMore: boolean,
): SystemEntry[] {
  if (hasMore) return prev;
  const summary = (raw as RawSDKMessage[]).find(
    (r) =>
      !!r &&
      r.type === "user" &&
      !r.parent_tool_use_id &&
      ((r as { isCompactSummary?: boolean }).isCompactSummary === true ||
        isCompactSummaryContent(r.message?.content)),
  );
  const uuid = typeof summary?.uuid === "string" ? summary.uuid : "";
  if (!summary || !uuid) return prev;
  const pageUuids = new Set<string>([uuid]);
  for (const r of raw as RawSDKMessage[]) {
    if (r?.type === "system" && typeof r.uuid === "string") pageUuids.add(r.uuid);
  }
  if (
    prev.some((e) => e.kind === "compact_boundary" && (pageUuids.has(e.uuid) || !e.afterMessageUuid))
  ) {
    return prev;
  }
  const content = summary.message?.content;
  let summaryText = "";
  if (typeof content === "string") summaryText = content;
  else if (Array.isArray(content)) {
    for (const c of content as Array<{ type?: string; text?: string }>) {
      if (c?.type === "text" && c.text) summaryText += c.text;
    }
  }
  summaryText = summaryText.trim();
  return [
    ...prev,
    {
      uuid,
      afterMessageUuid: "",
      kind: "compact_boundary",
      label: "Compacted earlier conversation",
      ...(summaryText ? { compactSummary: summaryText } : {}),
    },
  ];
}

/**
 * CC 2.1.327 — add the "earlier messages couldn't be loaded" warning that the
 * paged transcript route returns with the page reaching the top of a resumed
 * session's history. A reattach replays only the last turns, so on a long
 * session the copy at the top of the server's replay buffer never arrives
 * over SSE. Anchorless, so it renders above the first message. No-op when
 * absent or already shown (same uuid from a replay that included it).
 */
export function withPagedResumeGap(
  prev: SystemEntry[],
  gap: { uuid?: unknown; content?: unknown } | undefined,
): SystemEntry[] {
  if (!gap || typeof gap.uuid !== "string" || !gap.uuid) return prev;
  if (typeof gap.content !== "string" || !gap.content.trim()) return prev;
  if (prev.some((e) => e.uuid === gap.uuid)) return prev;
  return [
    ...prev,
    { uuid: gap.uuid, afterMessageUuid: "", kind: "info", label: gap.content.trim(), infoLevel: "warning" },
  ];
}

/**
 * Merge compaction metadata / summary onto a single `compact_boundary`
 * divider. The SDK delivers the boundary (token deltas, duration, trigger) and
 * the synthesized summary text as two separate records sharing an anchor;
 * whichever lands first creates the entry and the other enriches it. Idempotent
 * so an SSE replay re-delivering either record never clobbers captured fields.
 */
function mergeCompactBoundary(
  prev: SystemEntry[],
  uuid: string,
  anchor: string,
  patch: { compactStats?: SystemEntry["compactStats"]; compactSummary?: string },
): SystemEntry[] {
  const idx = prev.findIndex(
    (e) => e.kind === "compact_boundary" && (e.uuid === uuid || e.afterMessageUuid === anchor),
  );
  if (idx === -1) {
    return [
      ...prev,
      {
        uuid,
        afterMessageUuid: anchor,
        kind: "compact_boundary",
        label: "Compacted earlier conversation",
        ...(patch.compactStats ? { compactStats: patch.compactStats } : {}),
        ...(patch.compactSummary ? { compactSummary: patch.compactSummary } : {}),
      },
    ];
  }
  const existing = prev[idx];
  const next = prev.slice();
  next[idx] = {
    ...existing,
    ...(patch.compactStats
      ? { compactStats: { ...existing.compactStats, ...patch.compactStats } }
      : {}),
    ...(patch.compactSummary ? { compactSummary: patch.compactSummary } : {}),
  };
  return next;
}

/** Normalize the SDK's compact metadata (snake_case live, camelCase on disk). */
function normalizeCompactStats(meta: unknown): SystemEntry["compactStats"] | undefined {
  if (!meta || typeof meta !== "object") return undefined;
  const m = meta as Record<string, unknown>;
  const num = (...keys: string[]): number | undefined => {
    for (const k of keys) {
      const v = m[k];
      if (typeof v === "number" && Number.isFinite(v)) return v;
    }
    return undefined;
  };
  const trigger = typeof m.trigger === "string" ? m.trigger : undefined;
  const preTokens = num("pre_tokens", "preTokens");
  const postTokens = num("post_tokens", "postTokens");
  const durationMs = num("duration_ms", "durationMs");
  if (preTokens == null && postTokens == null && durationMs == null && !trigger) return undefined;
  return {
    ...(preTokens != null ? { preTokens } : {}),
    ...(postTokens != null ? { postTokens } : {}),
    ...(durationMs != null ? { durationMs } : {}),
    ...(trigger ? { trigger } : {}),
  };
}

/**
 * Convert a page of raw SDK messages (JSONL records) into DisplayMessages,
 * folding tool_results onto the matching tool_use blocks of prior assistant
 * messages. Subagent traffic (parent_tool_use_id) is dropped here — the older
 * pagination view shows top-level turns only, mirroring the live tail behavior.
 *
 * Multi-content-block model responses arrive as N consecutive JSONL records
 * (one per content block) sharing a `message.id` but differing in wrapper
 * uuid. We merge them into a single bubble keyed by `message.id`, matching
 * the live-stream identity so search hits and pagination heads round-trip
 * cleanly.
 *
 * Exported for unit testing.
 */
export function synthesizeOlder(raw: Array<Record<string, unknown>>): {
  messages: DisplayMessage[];
} {
  const out: DisplayMessage[] = [];
  // Carry-forward timestamp: JSONL only stamps user records, so paginated
  // assistants would otherwise land with `createdAt: undefined` and any
  // downstream chronological sort would have to bunch them at one end. Track
  // the most recent known epoch ms (from a user record's parsed timestamp,
  // bumped by 1ms per intervening assistant so successive splits stay in
  // emit order) and inherit it onto each assistant bubble we create.
  let carriedAt: number | undefined;
  for (const r of raw as RawSDKMessage[]) {
    if (!r || (r.type !== "assistant" && r.type !== "user")) continue;
    if (r.parent_tool_use_id) continue;
    const uuid = typeof r.uuid === "string" ? r.uuid : "";
    if (!uuid) continue;
    // Drop SDK transcript-only plumbing (isMeta caveats, isCompactSummary
    // continuations). Mirrors the live `applyEvent` branch — without this,
    // scrolling past a /compact in the paginated history showed the
    // "Session continued from a previous conversation…" summary AND the
    // <local-command-caveat> wrapper as user-typed bubbles.
    if (isSdkInternalEnvelope(r)) continue;
    const content = r.message?.content;

    if (r.type === "assistant") {
      const msgId = typeof r.message?.id === "string" && r.message.id ? r.message.id : uuid;
      const newBlocks = blocksFromSDKContent(content);
      // Merge into the most recent assistant bubble if it shares this
      // message.id. Intervening tool_results don't push new entries into
      // `out` (they patch in place), so consecutive same-message-id splits
      // remain adjacent even when their tool_results sit between them in
      // the JSONL.
      const last = out[out.length - 1];
      if (last && last.role === "assistant" && last.uuid === msgId) {
        const folded = new Set(last.foldedSdkUuids ?? []);
        if (!folded.has(uuid)) {
          folded.add(uuid);
          const existingToolIds = new Set<string>();
          for (const b of last.blocks) if (b.kind === "tool_use") existingToolIds.add(b.id);
          const toAppend = newBlocks.filter(
            (b) => !(b.kind === "tool_use" && existingToolIds.has(b.id)),
          );
          out[out.length - 1] = {
            ...last,
            blocks: [...last.blocks, ...toAppend],
            foldedSdkUuids: folded,
          };
        }
      } else {
        const at = typeof carriedAt === "number" ? carriedAt : undefined;
        if (typeof carriedAt === "number") carriedAt = carriedAt + 1;
        // Tag a hard rate-limit hit so the bubble renders the inline panel on
        // the pagination path too. `error` doesn't survive the `/transcript`
        // route, so detection is prose-only here; `null` for `last` means no
        // countdown (the reset time is already in the message text).
        // Pagination path: no `last` warning payload or session config in
        // scope, so `resetsAt` / `fallbackModel` aren't available here — the
        // panel falls back to the reset time already printed in the message
        // text and omits the "Now using <fallback>" takeover line.
        // CC 2.1.332 — gated on the synthetic API-error message
        // (`message.model: "<synthetic>"` survives this path).
        const rateLimitHit = isRateLimitHitMessage(r, newBlocks)
          ? rateLimitHitFromBlocks(newBlocks, null, null)
          : undefined;
        // Opus-4 high-demand banner — same prose-only signal on the
        // pagination path. See the live applyEvent branch for the parity
        // rationale.
        const opusHighDemand = isOpusHighDemandText(newBlocks) ? true : undefined;
        // Model-unavailable notice on the replay/pagination path. `error` is
        // stripped by `/transcript`, so detection is prose-only here (see the
        // live applyEvent branch for the structured signal).
        const replayBlocks = rewriteModelUnavailableBlocks(newBlocks);
        out.push({
          uuid: msgId,
          role: "assistant",
          blocks: replayBlocks,
          streaming: false,
          foldedSdkUuids: new Set([uuid]),
          ...(typeof at === "number" ? { createdAt: at } : {}),
          ...(rateLimitHit ? { rateLimitHit } : {}),
          ...(opusHighDemand ? { opusHighDemand } : {}),
        });
      }
      continue;
    }

    // user — could be plain text input, or a tool_result envelope.
    const tr = extractToolResult(
      content,
      (r as { tool_use_result?: unknown }).tool_use_result,
      (r as { tool_result_meta?: unknown }).tool_result_meta,
    );
    if (tr) {
      // Walk back through `out` and patch the matching tool_use block.
      for (let i = out.length - 1; i >= 0; i--) {
        const m = out[i];
        if (m.role !== "assistant") continue;
        const idx = m.blocks.findIndex((b) => b.kind === "tool_use" && b.id === tr.tool_use_id);
        if (idx === -1) continue;
        const blk = m.blocks[idx];
        if (blk.kind !== "tool_use") break;
        const patched = {
          ...blk,
          result: {
            content: tr.text,
            isError: tr.isError,
            staged: tr.staged,
            detached: tr.detached,
            notRun: tr.notRun,
            rejected: tr.rejected,
            fetchStatus: tr.fetchStatus,
            found: tr.found,
          },
        };
        const blocks = m.blocks.slice();
        blocks[idx] = patched;
        out[i] = { ...m, blocks };
        break;
      }
      continue;
    }

    // Skip SDK-injected <task-notification> wrappers on the replay path too —
    // see the live `if (msg.type === "user")` branch for the rationale.
    if (isSyntheticTaskNotification(content)) continue;

    // Content-shape fallback that mirrors the live `applyEvent` branch.
    // On the pagination/disk-replay path the envelope check above already
    // handles these via `isMeta` / `isCompactSummary`, but keeping the same
    // content-shape filters here means a future SDK change that drops the
    // flags on disk too (or a malformed JSONL line) still won't surface
    // these synthesized messages as user bubbles.
    if (isCompactSummaryContent(content)) continue;
    if (isLocalCommandCaveatContent(content)) continue;
    if (isImageResizeNoteContent(content)) continue;

    // Mirror the live path's slash-command filters: a `/compact` user-shape
    // message OR the synthetic `<command-name>/compact</command-name>` /
    // `<local-command-stdout>` plumbing the CLI wraps around a slash run
    // would otherwise render as user bubbles when the user scrolls past
    // them in paginated history. The live path lifts each to a small
    // `Ran /X` system pill — synthesizeOlder doesn't produce SystemEntries
    // (its only output channel is DisplayMessage[]), so we drop them
    // silently here. The `compact_boundary` divider already marks the
    // transition for the user; recreating per-record pills on the
    // pagination path would also double-count after a subsequent
    // resyncFromDisk.
    if (isSdkSlashUserMessage(content)) continue;
    {
      const cliWrap = parseSyntheticCliWrapper(content);
      if (cliWrap) {
        // CC 2.1.285 — the wrapper pill isn't reproduced on this path (no
        // SystemEntry channel), but real user text after the tag must survive.
        if (cliWrap.trailing) {
          out.push({
            uuid: trailingBubbleUuid(uuid),
            role: "user",
            blocks: [{ kind: "text", text: cliWrap.trailing }],
          });
        }
        continue;
      }
    }

    // Plain user message — text or array content. The SDK stamps user
    // records in the JSONL with an ISO `timestamp`; parse it so paginated
    // history shows the original send time rather than nothing, and seed
    // the carry-forward so subsequent assistants in this turn inherit it.
    const parsedTs = typeof r.timestamp === "string" ? Date.parse(r.timestamp) : NaN;
    if (Number.isFinite(parsedTs)) carriedAt = parsedTs;
    // Rehydrate image attachments alongside the text so paginated history
    // still renders thumbnail chips (and `[Image #N]` tokens) for older
    // user messages that the SSE replay buffer no longer covers.
    //
    // `reminderBodies` (cross-turn <system-reminder> blocks the server
    // prepended to this user record) is intentionally discarded here:
    // `synthesizeOlder`'s only output channel is `DisplayMessage[]`, so we
    // can't lift them into SystemEntries the way the live applyEvent path
    // does. The reminder text is still stripped from `text` so the user
    // bubble doesn't surface the wrapper — exactly the goal — and a
    // follow-up `resyncFromDisk` will mint the system-reminder pills via
    // the live path if the same record shows up in the active replay
    // window.
    const { text, images } = extractUserContent(content);
    // SDK 0.3.205 — same peer-origin preference as the live applyEvent
    // path: the decoded `body` is byte-exact with what the model saw, so
    // prefer it over our own re-parsed `text` when present.
    const peerOrigin = extractPeerOrigin(r);
    const displayText = peerOrigin?.body ?? text;
    out.push({
      uuid,
      role: "user",
      blocks: displayText ? [{ kind: "text", text: displayText }] : [],
      ...(images.length ? { images } : {}),
      ...(Number.isFinite(parsedTs) ? { createdAt: parsedTs } : {}),
      ...(peerOrigin
        ? { peer: toDisplayPeer(peerOrigin) }
        : {}),
    });
  }
  return { messages: out };
}

/**
 * SDK 0.3.323 — true for the hook-wait heartbeat `tool_progress` frame
 * (`tool_use_id` begins `hook-`; `tool_name` is the hook event).
 */
export function isHookHeartbeatToolProgress(tp: { tool_use_id?: unknown }): boolean {
  return typeof tp.tool_use_id === "string" && tp.tool_use_id.startsWith("hook-");
}

/**
 * Map a raw SDK `tool_progress` message (snake_case wire shape) to the
 * client's `ToolProgressInfo` (camelCase state shape). Pulled out as a pure
 * function — separate from the `applyEvent` switch it's called from — so
 * the SDK 0.3.214 `subagent_type` / `subagent_retry` field mapping has a
 * unit-testable seam (see `tests/unit/tool-progress-subagent-retry.test.ts`).
 */
export function toolProgressInfoFromSdkMessage(tp: {
  tool_use_id: string;
  tool_name: string;
  elapsed_time_seconds: number;
  parent_tool_use_id: string | null;
  description?: string;
  subagent_type?: string;
  subagent_retry?: {
    agent_id: string;
    attempt: number;
    max_retries: number;
    retry_delay_ms: number;
    error_status: number | null;
    error_category: string;
  };
}): ToolProgressInfo {
  return {
    toolUseId: tp.tool_use_id,
    toolName: tp.tool_name,
    elapsedSeconds: tp.elapsed_time_seconds,
    parentToolUseId: tp.parent_tool_use_id,
    // SDK 0.3.333 — non-empty strings only; an empty description is noise.
    description: typeof tp.description === "string" && tp.description ? tp.description : undefined,
    subagentType: tp.subagent_type,
    // SDK 0.3.214 — waiting-out-a-retry state for this subagent's tool
    // call. Self-clearing: a later frame without `subagent_retry` naturally
    // drops the badge.
    subagentRetry: tp.subagent_retry
      ? {
          agentId: tp.subagent_retry.agent_id,
          attempt: tp.subagent_retry.attempt,
          maxRetries: tp.subagent_retry.max_retries,
          retryDelayMs: tp.subagent_retry.retry_delay_ms,
          errorStatus: tp.subagent_retry.error_status,
          errorCategory: tp.subagent_retry.error_category,
        }
      : undefined,
  };
}

/**
 * Fold one SDK split (a single `SDKAssistantMessage`, carrying one content
 * block) into the bubble identified by `messageId`. See the comment on
 * `DisplayMessage.uuid` for why we coalesce by `message.id`.
 *
 * `hasStreamScratch` indicates that `stream_event` partials are driving block
 * assembly for this `message.id`. We used to early-return in that case on the
 * theory that the terminal's content was already represented in scratch — but
 * that assumption breaks when an Anthropic message contains a `server_tool_use`
 * (e.g. the advisor / web_search server tool). The SDK can resume the message
 * after the server tool with content blocks that arrive ONLY as terminal
 * `SDKAssistantMessage` splits — no `content_block_*` partials — so scratch
 * never sees them. The previous early-return then silently dropped every
 * post-server-tool block on the live wire; only a page refresh (which paints
 * from the replay buffer instead) surfaced them.
 *
 * Fix: always run a dedupe-and-append pass. Match `tool_use` by id (as the
 * pre-existing replay path did) and `text` / `thinking` by exact content
 * equality against existing same-kind blocks. Blocks scratch already
 * produced (via `buildMerged`) will match and be skipped; blocks scratch
 * never saw will append.
 */
export function upsertAssistantSplit(
  prev: DisplayMessage[],
  messageId: string,
  sdkUuid: string,
  newBlocks: DisplayBlock[],
  hasStreamScratch: boolean,
  parentToolUseId?: string | null,
  /** Server-stamped epoch ms for this SDK envelope (cf. `ServerEvent.sdk.at`). */
  at?: number,
  /**
   * Set when this split is a hard rate-limit hit, so the bubble renders the
   * inline `RateLimitHitPanel`. Sticky across splits — once any split marks the
   * bubble, a later (un-tagged) terminal split won't clear it.
   */
  rateLimitHit?: DisplayMessage["rateLimitHit"],
  /**
   * Set when this split is the Opus-4 high-demand banner, so the bubble
   * renders the inline `OpusHighDemandPanel`. Sticky like `rateLimitHit`.
   */
  opusHighDemand?: boolean,
  /**
   * SDK 0.3.214 — set when this split's `SDKAssistantMessage.aborted` is
   * true (interrupt truncated the stream mid-turn). Sticky like
   * `opusHighDemand` — once any split of a message is tagged aborted, the
   * merged bubble stays tagged even if a later split (e.g. a replayed
   * terminal event) omits it.
   */
  aborted?: boolean,
  /**
   * CC 2.1.243 — the `SDKAssistantMessageError` tag (`server_error`,
   * `billing_error`, `invalid_request`, …) when this split is an error frame
   * whose dedicated handler (rate-limit panel, model-unavailable rewrite)
   * didn't already claim it. Sticky like `opusHighDemand`; drives the error
   * styling in `AssistantMessage`.
   */
  errorTag?: string,
): DisplayMessage[] {
  const idx = prev.findIndex((m) => m.uuid === messageId);
  if (idx === -1) {
    return [
      ...prev,
      {
        uuid: messageId,
        role: "assistant",
        blocks: hasStreamScratch ? [] : newBlocks,
        streaming: true,
        foldedSdkUuids: new Set([sdkUuid]),
        ...(parentToolUseId ? { parentToolUseId } : {}),
        ...(typeof at === "number" ? { createdAt: at } : {}),
        ...(rateLimitHit ? { rateLimitHit } : {}),
        ...(opusHighDemand ? { opusHighDemand } : {}),
        ...(aborted ? { aborted } : {}),
        ...(errorTag ? { errorTag } : {}),
      },
    ];
  }
  const existing = prev[idx];
  const folded = existing.foldedSdkUuids ?? new Set<string>();
  if (folded.has(sdkUuid)) {
    // Replay of a split we've already folded — preserve blocks but make sure
    // the streaming flag reflects "still in flight" (SDK reconnect replays
    // the terminal events). The `result` event flips it back to false.
    if (existing.streaming === true) return prev;
    const copy = prev.slice();
    copy[idx] = { ...existing, streaming: true };
    return copy;
  }
  const nextFolded = new Set(folded);
  nextFolded.add(sdkUuid);
  // Dedupe-and-append. See the function-level comment above for why this runs
  // unconditionally (including when scratch is active) — `server_tool_use`
  // can leave scratch blind to post-advisor blocks that arrive only as
  // terminal splits.
  const existingToolIds = new Set<string>();
  const existingTextContents = new Set<string>();
  const existingThinkingContents = new Set<string>();
  for (const b of existing.blocks) {
    if (b.kind === "tool_use") existingToolIds.add(b.id);
    else if (b.kind === "text") existingTextContents.add(b.text);
    else if (b.kind === "thinking") existingThinkingContents.add(b.text);
  }
  const blocksToAppend: DisplayBlock[] = [];
  for (const b of newBlocks) {
    if (b.kind === "tool_use") {
      if (existingToolIds.has(b.id)) continue;
    } else if (b.kind === "text") {
      // Skip empties — scratch may have an empty placeholder slot whose
      // delta hasn't filled yet, and we don't want to duplicate that as
      // an empty bubble appendix. The next buildMerged will paint the
      // real text into the scratch-owned slot anyway.
      if (b.text === "" || existingTextContents.has(b.text)) continue;
    } else if (b.kind === "thinking") {
      // Dedupe by exact text match only. The earlier "skip on empty text"
      // early-out was inherited from the `text` branch, but it had a
      // different consequence here: it silently dropped thinking blocks
      // from terminal splits whenever the SDK didn't deliver readable
      // body text (adaptive thinking that summarised away to nothing, or
      // a turn where the model entered thinking mode but produced no
      // visible trace). The result was a chat with no thinking envelopes
      // even at verbose, while the right rail still showed the synthetic
      // "Thinking" entries from `content_block_start`. Keep the envelope
      // — `existingThinkingContents.has("")` still dedupes correctly when
      // the scratch path already produced an empty placeholder, so we
      // don't end up with multiple empty pills.
      if (existingThinkingContents.has(b.text)) continue;
    }
    blocksToAppend.push(b);
  }
  // Sticky: keep an earlier split's tag; only adopt this split's if the bubble
  // isn't marked yet, so a late untagged terminal split can't clear it.
  const stickyHit = existing.rateLimitHit ?? rateLimitHit;
  const stickyOpus = existing.opusHighDemand || opusHighDemand;
  const stickyAborted = existing.aborted || aborted;
  const stickyErrorTag = existing.errorTag ?? errorTag;
  const copy = prev.slice();
  copy[idx] = {
    ...existing,
    blocks:
      blocksToAppend.length === 0 ? existing.blocks : [...existing.blocks, ...blocksToAppend],
    foldedSdkUuids: nextFolded,
    streaming: true,
    ...(stickyHit ? { rateLimitHit: stickyHit } : {}),
    ...(stickyOpus ? { opusHighDemand: true } : {}),
    ...(stickyAborted ? { aborted: true } : {}),
    ...(stickyErrorTag ? { errorTag: stickyErrorTag } : {}),
  };
  return copy;
}
