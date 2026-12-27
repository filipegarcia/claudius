// Display-oriented model derived from the SDK message stream.
import type { PermissionMode } from "@anthropic-ai/claude-agent-sdk";
import type {
  AskAnswer,
  AskUserQuestionEvent,
  AuthFailedNudgeEvent,
  FeedbackSurveyEvent,
  LongContextCreditsNudgeEvent,
  OpusOverloadNudgeEvent,
  PermissionDecision,
  PermissionRequestEvent,
  McpElicitationRequestEvent,
  ElicitationDecision,
  PlanDecision,
  ServerEvent,
  SessionOwner,
  SessionReadyEvent,
  SessionUsageTotals,
  TaskEndReason,
  TaskResourceLink,
  TokenExpiringNudgeEvent,
} from "@/lib/shared/events";
import type { Tip } from "@/lib/shared/tips";
import type { PromptCacheTtl } from "@/lib/shared/prompt-cache";
import type { SearchFound } from "@/lib/shared/search-found";
import type { SpinnerVerbs } from "@/lib/shared/spinner-verbs";
import type { CwdMarker } from "@/lib/client/link-cwd";
import type { ApiRetryState } from "@/lib/client/api-retry";
import type { OpenElsewhereInfo } from "@/lib/shared/open-elsewhere";

/**
 * Connection health of the per-session SSE stream, as seen by one tab.
 *
 * - `"live"` — socket open, or in a routine `EventSource` auto-retry that
 *   will replay on its own when it lands. The transcript is trustworthy.
 * - `"reconnecting"` — the socket is gone and a rebuild is armed. Everything
 *   the session has done since it died is missing from the transcript on
 *   screen (it is still on disk and in the server's buffer), so the
 *   StatusLine surfaces it rather than letting the chat look merely quiet.
 */
export type StreamStatus = "live" | "reconnecting";

export type DisplayBlock =
  | { kind: "text"; text: string }
  | { kind: "thinking"; text: string; redacted?: boolean }
  | {
      kind: "tool_use";
      id: string;
      name: string;
      input: Record<string, unknown>;
      /**
       * `detached`: SDK 0.3.287 — a WebFetch/WebSearch moved to the
       * background for a priority "now" message; its real result lands in a
       * later turn. `notRun`: CC 2.1.296 — an error result the engine tagged
       * `automode-unavailable` (auto mode's check had no usable answer, so the
       * call never ran); rendered as a dim "Not run" row, not a red error.
       * `rejected`: CC 2.1.323 — the not-run reason is the user's own
       * rejection from the permission card ("Not run · rejected").
       */
      result?: {
        content: string;
        isError?: boolean;
        staged?: boolean;
        detached?: boolean;
        notRun?: boolean;
        rejected?: boolean;
        /** CC 2.1.332 — WebFetch's HTTP status (see `lib/shared/web-fetch-outcome.ts`). */
        fetchStatus?: { code: number; codeText: string };
        /** CC 2.1.336 — Grep/Glob's found files and counts (see `lib/shared/search-found.ts`). */
        found?: SearchFound;
      };
      /**
       * Client-stamped wall-clock start (epoch ms), set the first time this
       * tool_use block is built and preserved across scratch-buffer rebuilds
       * while streaming (CC 2.1.210 parity — "live elapsed-time counter on
       * the collapsed tool summary line"). Drives `ToolCall`'s ticking
       * elapsed badge while `!result`; same `startedAt`-preserved-across-
       * rebuilds pattern as `TaskInfo.startedAt` and the `result` map below.
       */
      startedAt?: number;
    };

export type DisplayMessage = {
  /**
   * Stable bubble identity. For assistant messages this is the Anthropic
   * `message.id` so all SDK splits of one API response coalesce into one
   * bubble (the SDK emits a separate `SDKAssistantMessage` per content block,
   * each carrying its own wrapper uuid but sharing `message.id`). For user
   * messages — which have no Anthropic id — this is the SDK wrapper uuid.
   */
  uuid: string;
  role: "user" | "assistant";
  blocks: DisplayBlock[];
  /** When true, the message is still being streamed (deltas may keep arriving). */
  streaming?: boolean;
  /**
   * CC 2.1.275 — an optimistically-rendered user message that the model hasn't
   * received yet. The bubble renders dimmed until the turn starts (the server
   * flips `turn_status` to running once it feeds the message to the SDK), at
   * which point this clears. Only ever set on `role: "user"` bubbles.
   */
  pending?: boolean;
  /** Set when the message belongs to a subagent (Task tool_use_id). */
  parentToolUseId?: string | null;
  /**
   * SDK wrapper uuids whose content has been folded into this bubble. Used to
   * dedupe replays of the same split (same wrapper uuid arriving twice over
   * SSE) and to resolve search hits / jumps that carry a wrapper uuid back to
   * the merged bubble identity above.
   */
  foldedSdkUuids?: Set<string>;
  /**
   * Image attachments referenced by `[Image #N]` tokens in the text blocks.
   * Optimistically captured for user messages so the bubble inlines thumbnails.
   */
  images?: AttachedImage[];
  /**
   * Epoch ms when the message was first observed. Sourced from the server's
   * `sdk` event envelope (`evt.at`) — for live messages this is the receive
   * time at the broadcast funnel; for messages replayed from disk it's the
   * SDK's original `timestamp` parsed from the JSONL record. Absent when the
   * source provided no time (e.g. older assistant entries from `loadOlder`).
   */
  createdAt?: number;
  /**
   * Present when this assistant message IS a hard rate-limit hit — the SDK's
   * "You've hit your <tier> · resets …" wall. Drives the inline
   * `RateLimitHitPanel` (Claude Code CLI `/rate-limit-options` parity:
   * countdown + upgrade links). Set by every transcript builder — live stream,
   * resumed-session replay, paginated scrollback — so the panel renders on all
   * paths. `resetsAt` is epoch **seconds**; absent on replay/pagination (the
   * structured `rate_limit_event` payload doesn't survive those paths), where
   * the reset time already printed in the message text still tells the user
   * when the window reopens.
   */
  rateLimitHit?: {
    rateLimitType?: "five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "seven_day_overage_included" | "overage";
    resetsAt?: number;
    /**
     * Configured `fallbackModel` for the session (SDK Options.fallbackModel),
     * forwarded from `SessionReadyEvent`. Drives the "Now using <fallback>"
     * takeover line on the panel when the rejection is per-model
     * (`seven_day_opus` / `seven_day_sonnet`) — the SDK silently swaps to
     * this model for the next turn and the line tells the user why. Absent
     * on the replay/pagination paths (we don't have the session config there)
     * — same graceful-degradation pattern as `resetsAt` above.
     */
    fallbackModel?: string;
    /**
     * SDK 0.3.181 — forwarded from `SDKRateLimitInfo.errorCode` when the
     * hard-stop is a credits-required block rather than a plan-tier limit.
     * Drives a "Buy credits" CTA in `RateLimitHitPanel` instead of the
     * standard "Upgrade your plan" links.
     */
    errorCode?: "credits_required";
    /** True when the user is eligible to purchase credits to lift the block. */
    canUserPurchaseCredits?: boolean;
    /** True when the user already has a payment method saved. */
    hasChargeableSavedPaymentMethod?: boolean;
    /**
     * SDK 0.3.268 — forwarded from `SDKRateLimitInfo.limitScope` when the
     * block is a pooled group/team/channel budget rather than the member's
     * own personal cap. Present only on a `group_pool` denial (and only from
     * a CLI new enough to send it) — swaps the personal "Upgrade your plan"
     * links for a "contact your admin" line, since upgrading a personal plan
     * doesn't refill a shared pool.
     */
    limitScope?: "service" | "channel" | "group_pool";
    /**
     * CC 2.1.284 — the account's subscription tier (from the last `get_usage`),
     * so the panel can drop the personal "Upgrade your plan/Team" links for a
     * Team/Enterprise account (upgrading a personal plan wouldn't help) and
     * point at usage credits instead.
     */
    subscriptionType?: "pro" | "max" | "team" | "enterprise" | (string & {});
    /**
     * CC 2.1.323 — the hit is the engine's "<Model> requires usage credits."
     * (a model that runs only on usage credits, which are off or used up),
     * not a plan-tier window. Holds the model's name; the panel says it needs
     * usage credits instead of naming a tier or reset.
     */
    modelNeedsCredits?: string;
    /**
     * CC 2.1.328 — the hit is the engine's "You're out of usage credits…"
     * stop, not a plan-tier window: the panel says so instead of naming a
     * tier and a reset countdown, and offers buying more credits.
     */
    creditsExhausted?: true;
  };
  /**
   * Present when this assistant message IS the Anthropic backend's
   * Opus-4 high-demand banner — the literal CLI strings "We are experiencing
   * high demand for Opus 4." / "...use /model to switch to ... and continue
   * coding." Drives the inline `OpusHighDemandPanel` (Claude Code TUI parity).
   * Distinct from the generic 529 overload streak (see
   * `OpusOverloadNudgePanel` in feature 10): this one fires off the
   * backend-emitted prose, no streak counter, no SSE.
   *
   * Prose-only signal — set by every transcript builder (live stream,
   * resumed-session replay, paginated scrollback) so the panel renders on
   * all paths.
   */
  opusHighDemand?: boolean;
  /**
   * SDK 0.3.214 — true when this assistant message was truncated by an
   * interrupt/abort before the stream completed (`stop_reason` was never
   * received, content may end mid-word). Forwarded verbatim from the SDK's
   * `SDKAssistantMessage.aborted`. Sticky across splits like `opusHighDemand`
   * — once any split of a message carries it, the merged `DisplayMessage`
   * keeps it. Drives the "Interrupted" badge in `AssistantMessage.tsx`.
   * Live-stream only for now; the replay/pagination transcript builders
   * don't currently recompute it (same graceful-degradation trade as other
   * structured-payload flags above).
   */
  aborted?: boolean;
  /**
   * CC 2.1.243 — the `SDKAssistantMessageError` tag (`server_error`,
   * `billing_error`, `invalid_request`, `overloaded`, `cloud_credential_error`,
   * …) for an assistant frame that's actually an API/client error, when no
   * dedicated handler (rate-limit panel) already claimed it. Sticky across
   * splits like `opusHighDemand`; drives error styling in `AssistantMessage`
   * so an error frame stops looking like ordinary model output. Excludes
   * `rate_limit`, which has its own `rateLimitHit` panel.
   */
  errorTag?: string;
  /**
   * SDK 0.3.205 — present when this user turn's `SDKMessageOrigin` is
   * `kind: "peer"` (sent by another Claude Code session, e.g. via the
   * `SendMessage` tool) rather than typed by the local user. `from` is the
   * addressable sender identity; `name` is the harness-normalized display
   * name, absent on older emitters or when the wire wasn't exactly one
   * harness-formed envelope. Drives the "From `<name>`" badge in
   * `UserMessage.tsx`.
   *
   * `pid` (`origin.verifiedPeerPid`) and `msgId` (`origin.msg_id`) are what
   * `/api/sessions/peer-source` keys on to find the sending session for the
   * "open sender session" link — see `lib/server/peer-source.ts`.
   */
  peer?: { from: string; name?: string; pid?: number; msgId?: string };
};

// CC 2.1.271 — "paused": a dynamic-workflow agent paused on a usage limit,
// auto-continuing when it resets. Kept visible (and Stop-able) rather than
// vanishing from the live list.
export type TaskStatus = "pending" | "running" | "completed" | "failed" | "killed" | "stopped" | "paused";

export type TaskInfo = {
  taskId: string;
  toolUseId?: string;
  description: string;
  taskType?: string;
  workflowName?: string;
  status: TaskStatus;
  isBackgrounded?: boolean;
  /**
   * Nesting depth of a spawned subagent (`local_agent`) task: 1 for a
   * top-level spawn, N+1 when spawned from inside a depth-N agent (SDK
   * 0.3.238, `task_started.spawn_depth`). Absent on non-agent tasks and on
   * older SDKs. Drives the "L{n}" nesting badge in `BackgroundTasksPanel`
   * for depth ≥ 2 — a top-level spawn (depth 1) is the common case and
   * stays unbadged.
   */
  spawnDepth?: number;
  /**
   * Client-stamped wall-clock start (epoch ms), set when the task first
   * appears (provisional launch ack or `task_started`). Drives the 1Hz
   * ticking "elapsed" timer in the rail — the SDK's `durationMs` is a
   * periodic snapshot, so a live wall-clock counter is what makes a
   * long-running, idle-turn task visibly "alive" (parity with the
   * background-shell box).
   */
  startedAt?: number;
  /**
   * True for a placeholder row created the instant a background launcher
   * (e.g. the Workflow tool) returns its "started, here's the runId" ack,
   * before the SDK's own `task_started` arrives. Keyed by tool_use_id and
   * replaced by the real `task_started` entry. Closes the dead-zone where a
   * backgrounded workflow is alive but has no rail signal yet.
   */
  provisional?: boolean;
  /**
   * SDK 0.3.247 — true for housekeeping tasks the CLI does not surface as
   * user work (every `skip_transcript` task, plus auto-started live-update
   * watchers); hosts should exclude them from activity indicators. Seeded
   * from `task_started`/`task_notification` and kept current by
   * `background_tasks_changed` (which now also re-fires when an entry's
   * `ambient` flag flips). `BackgroundTasksPanel` excludes ambient tasks
   * from its `attention`/`runningBg` counts but still renders their rows —
   * mirrors the SDK's own distinction between `ambient` (indicators) and
   * `skip_transcript` (transcript).
   */
  ambient?: boolean;
  /**
   * CC 2.1.243 — the model this subagent actually ran on, captured from the
   * `message.model` of its first forwarded assistant message (the SDK's task
   * messages don't carry it). Shown in the task block / Activity panel.
   */
  model?: string;
  /**
   * CC 2.1.285 — `task_started.skip_transcript`: Claude Code's own
   * housekeeping work (compaction, title generation, …) that the CLI keeps
   * out of the transcript. The Background tasks panel folds every such task
   * under a single "System tasks" group row instead of listing each one.
   */
  skipTranscript?: boolean;
  totalTokens?: number;
  toolUses?: number;
  durationMs?: number;
  /** CC 2.1.271 — cumulative ms this task spent paused (usage-limit waits). */
  totalPausedMs?: number;
  lastToolName?: string;
  summary?: string;
  /**
   * CC 2.1.284 — `task_notification.output_file`: the path the task's full
   * output was written to (what a Monitor event printed, a background task's
   * stdout, …). Surfaced so the user can open it rather than having the
   * per-event output silently dropped.
   */
  outputFile?: string;
  error?: string;
  /**
   * SDK 0.3.257 — files an auto-backgrounded MCP tool call returned by
   * reference (the `resource_link` content blocks of its result), seeded
   * from `task_notification.resource_links`. Absent when the task's result
   * carried no resource links (the common case) or on older SDKs.
   */
  resourceLinks?: TaskResourceLink[];
  /**
   * SDK 0.3.273 — machine-readable cause, set only when a resumed process
   * closed the task: `'worker_restart'` (orphaned by a worker restart, always
   * `status: 'stopped'`) or, SDK 0.3.337, `'unfinished_at_resume'` (found in
   * the transcript with no record of its end). Drives the "restarted" /
   * "unfinished" notes in `BackgroundTasksPanel`.
   */
  reason?: TaskEndReason;
};

export type SystemEntry = {
  uuid: string;
  // Anchored after this assistant/user message (or "" for top-of-thread).
  afterMessageUuid: string;
  kind:
    | "init"
    | "hook_started"
    | "hook_response"
    | "status"
    | "compact_boundary"
    | "rate_limit"
    | "api_retry"
    | "permission_denied"
    | "model_fallback"
    | "system_reminder"
    | "conversation_reset"
    | "notification"
    | "model_refusal"
    | "info";
  label: string;
  detail?: string;
  ts?: string;
  /**
   * CC 2.1.267/2.1.274 — only for `kind === "notification"` (SDK
   * `system/notification`): the loop-side notice's priority, used to tone the
   * pill (low/medium muted, high amber, immediate red) instead of showing a
   * text-less `system/notification` label.
   */
  priority?: "low" | "medium" | "high" | "immediate";
  /**
   * CC 2.1.316 — only for `kind === "notification"`: the engine's `color`
   * when it names a tone the pill maps (`warning` amber, `error` red), which
   * then wins over the priority tone. The engine sends some `immediate`
   * notices as warnings (the Opus 4.8 fast-mode deprecation), which the
   * priority alone would paint red.
   */
  notificationColor?: "warning" | "error";
  /**
   * CC 2.1.217 — only for `kind === "info"` carrying an SDK
   * `system/informational` message: its render level, used to tone the pill
   * (notice gray, suggestion sky, warning amber). `info`-level lines are
   * transcript-mode-only and never create an entry.
   */
  infoLevel?: "notice" | "suggestion" | "warning";
  /**
   * CC 2.1.336 — this `info` line reports a failed compaction ("Could not
   * compact · try /compact"). Cleared when a later compaction succeeds, so a
   * failure the engine recovered from on its next try doesn't linger.
   */
  compactFailure?: boolean;
  /**
   * CC 2.1.284 — only for `kind === "model_refusal"` (SDK
   * `model_refusal_fallback` / `model_refusal_no_fallback`): the uuid of the
   * refused user message, the "Edit & retry" target. Absent when the refused
   * turn wasn't human-authored (nothing to edit-and-retry).
   */
  refusedUserMessageUuid?: string;
  /**
   * Number of consecutive identical emissions collapsed onto this pill. Only
   * set (and rendered as a `×N` badge) for the transient `init` / `status`
   * kinds, which the SDK re-emits many times in a row during an API-retry /
   * opus-overload storm. Absent (treated as 1) for a normal single emission.
   * See `appendCoalescedSystemEntry` in `lib/client/use-session.ts`.
   */
  count?: number;
  /**
   * Structured rate-limit payload. Only present (and used) when
   * `kind === "rate_limit"` — mirrors the SDK's `SDKRateLimitInfo` so the
   * pill can render a live countdown and surface overage / billing
   * status instead of stringifying it into `label`.
   *
   * Note on units: `resetsAt` and `overageResetsAt` are **epoch seconds**
   * (the Claude Code CLI computes `resetsAt - Date.now()/1000`), not ms.
   */
  rateLimit?: {
    status?: "allowed" | "allowed_warning" | "rejected";
    rateLimitType?: "five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "seven_day_overage_included" | "overage";
    resetsAt?: number;
    utilization?: number;
    overageStatus?: "allowed" | "allowed_warning" | "rejected";
    overageResetsAt?: number;
    overageDisabledReason?: string;
    isUsingOverage?: boolean;
    /** CC 2.1.295 parity — true while the account is drawing from extra usage. */
    overageInUse?: boolean;
    /** SDK 0.3.295 — whether the account has extra usage turned on. */
    overageEnabled?: boolean;
    surpassedThreshold?: number;
    /**
     * SDK 0.3.181 — present when the rejection is specifically because the
     * account lacks purchased credits (distinct from a plan-tier limit or overage cap).
     * Drives a "buy credits" CTA in RateLimitPill instead of the standard upgrade links.
     */
    errorCode?: "credits_required";
    /** True when the user is eligible to purchase credits to lift the block. */
    canUserPurchaseCredits?: boolean;
    /** True when the user already has a payment method saved, enabling a one-click buy. */
    hasChargeableSavedPaymentMethod?: boolean;
    /**
     * SDK 0.3.268 — present when the block is a pooled group/team/channel
     * budget rather than the member's own personal cap. See the matching
     * field on `DisplayMessage.rateLimitHit` above.
     */
    limitScope?: "service" | "channel" | "group_pool";
  };
  /**
   * Compaction stats + summary, only present on `kind === "compact_boundary"`.
   * Sourced from the SDK's `compact_metadata` (token deltas, duration, trigger)
   * and the synthesized "continued from a previous conversation…" summary
   * record — the same data the CLI shows on a `/compact` (the summary is what
   * its `ctrl+o` expands). The two arrive as separate records and are merged
   * onto one divider entry by anchor.
   */
  compactStats?: {
    preTokens?: number;
    postTokens?: number;
    durationMs?: number;
    trigger?: string;
  };
  compactSummary?: string;
  /**
   * Body text of a cross-turn `<system-reminder>` block the server
   * prepended to the user's SDK input (e.g. the every-turn `todos-current`
   * nudge, stale-todowrite, plan-mode-reentry — see
   * `lib/server/system-reminders.ts`). Only present (and used) when
   * `kind === "system_reminder"`. The pill renders a one-line collapsed
   * "System reminder" with a ▸ expand that reveals this body, so the
   * injection is visible-but-tidy instead of leaking into the user bubble.
   */
  reminderBody?: string;
  /**
   * `kind === "hook_response"` only. True when the hook's `outcome` was
   * `"error"` or `"cancelled"` (e.g. a `SessionStart`/`Setup`/`SubagentStart`
   * hook that exited 2) — used to give the pill an error tone instead of the
   * default informational one.
   */
  hookFailed?: boolean;
  /**
   * `kind === "hook_response"` only, present when `hookFailed` and the SDK's
   * `hook_response` message carried a non-empty `stderr`. CC 2.1.199 stopped
   * silently swallowing this on hooks that exit 2 — we mirror that by
   * surfacing it here instead of dropping the field on the floor.
   */
  hookStderr?: string;
  /**
   * `kind === "conversation_reset"` only. SDK 0.3.281 added `trigger` to
   * `SDKConversationResetMessage`: what discarded the conversation —
   * 'clear' (/clear or its /reset, /new aliases), 'plan_mode_exit' (leaving
   * plan mode with the clear-context option), 'fresh_session' (a flow that
   * starts a fresh session to implement an approved plan), or 'onboarding'
   * (an onboarding flow re-run inside an existing session). Absent from
   * older emitters or an unrecognized value — render as an unspecified
   * reset either way, per the SDK's own guidance.
   */
  resetTrigger?: "clear" | "plan_mode_exit" | "fresh_session" | "onboarding";
};

export type ToolProgressInfo = {
  toolUseId: string;
  toolName: string;
  elapsedSeconds: number;
  parentToolUseId?: string | null;
  /**
   * SDK 0.3.333 — what the call is doing (the Bash/PowerShell `description`
   * input, or the Agent/Monitor equivalent), carried on `tool_progress`
   * heartbeats so a client that connected mid-call can say what is running.
   * Absent for other tools and on pre-0.3.333 frames.
   */
  description?: string;
  /**
   * SDK 0.3.214 — subagent type for a `tool_progress` frame belonging to a
   * Task-tool subagent. Absent for non-subagent tool progress.
   */
  subagentType?: string;
  /**
   * SDK 0.3.214 — present while this subagent's tool call is waiting out an
   * API rate-limit retry. `errorStatus` is null for connection errors (no
   * HTTP response), mirroring `SDKAPIRetryMessage`. Self-clearing: absent on
   * the next `tool_progress` frame once the retry resolves, so no teardown
   * logic is needed — the reducer just reflects the latest frame.
   */
  subagentRetry?: {
    agentId: string;
    attempt: number;
    maxRetries: number;
    retryDelayMs: number;
    errorStatus: number | null;
    errorCategory: string;
  };
};

export type QueuedMessage = {
  /**
   * Server-side uuid (or client-minted uuid the server adopted). Stable from
   * the moment a message lands in the queue through to the eventual `sendInput`
   * broadcast — so the JSONL message, the provenance DB rows, and the inbox
   * notifications all use this same id. Field name kept as `id` for back-compat
   * with the `QueueIndicator` component.
   */
  id: string;
  text: string;
  /**
   * True when the queued entry carries one or more image attachments. The raw
   * base64 blobs stay server-side — they're not shipped on every `queue:updated`
   * SSE snapshot (multi-MB blobs × N reorders would crush the wire). The
   * composer's "Edit" action fetches them back via the DELETE-and-return
   * endpoint on demand.
   */
  hasImages?: boolean;
  /** CC 2.1.352 — held by a Stop: sends after the user's next turn, not now. */
  heldByStop?: boolean;
  /**
   * When true, this queued entry is an SDK-handled slash command (e.g.
   * `/compact`). The server's drain forwards it with `slash: true` so the
   * synthetic `slash_invoked` system pill is emitted in place of a user-message
   * echo.
   */
  slash?: boolean;
  /**
   * When true, this queued entry originated from a clicked suggestion chip. The
   * server persisted provenance at enqueue time (keyed by `id`) so the eventual
   * bubble is badged as auto-suggested.
   */
  fromSuggestion?: boolean;
  /**
   * When true, this queued entry was submitted as the session goal. The server
   * persisted provenance at enqueue time so the eventual bubble is badged as a
   * goal.
   */
  fromGoal?: boolean;
};

export type SessionInfo = {
  id: string;
  cwd?: string;
  model?: string;
  /**
   * Account profile this session is pinned to. Sourced from the live
   * session when it's resident, otherwise from the persisted pin in
   * `sessions.state.accountProfileId`. Undefined means "unknown" — either
   * the session predates account pinning or no profile is configured — and
   * must NOT be rendered as "the currently-active account".
   */
  accountId?: string;
  accountLabel?: string;
  /** Custom title set by the user. Null when none. */
  title?: string | null;
  /**
   * Last-modified timestamp (ms since epoch) from the on-disk JSONL. Present
   * for entries sourced from `/api/sessions/all`; absent for live-only
   * sessions that haven't been flushed yet. Used to sort the SessionPicker
   * dropdown by recency.
   */
  lastModified?: number;
  /**
   * Epoch ms when the server-side Session object was constructed. Populated
   * for all in-memory sessions by `/api/sessions`. Used to generate a readable
   * fallback label ("Jun 30 at 2:15 PM") in the tab strip for sessions that
   * have no user-set or SDK-derived title yet — computed at display time and
   * never persisted, so it does not clobber the SDK's aiTitle.
   */
  createdAt?: number;
  /**
   * Coarse session state for the tabs strip. Only present for sessions
   * currently held in memory by the server (returned from `/api/sessions`);
   * absent for disk-only entries. Disk-only sessions render as `background`
   * in the tab strip regardless.
   */
  status?: "running" | "idle";
};

export type PendingPlan = {
  /** Server-minted id used to resolve the SDK's canUseTool promise. */
  requestId: string;
  toolUseId: string;
  plan: string;
  /** Pulled from tool_use input if present (some agents pass extra metadata). */
  raw?: Record<string, unknown>;
};

/** A todo line as the agent reports it via the TodoWrite tool. */
export type AgentTodo = {
  /** Stable id from the agent (string or number), or synthesized from content. */
  id: string;
  content: string;
  status: "pending" | "in_progress" | "completed" | string;
  activeForm?: string;
};

/** A recent file edit recorded from Edit / MultiEdit / Write tool_use events. */
export type RecentEdit = {
  toolUseId: string;
  /** "Edit" | "MultiEdit" | "Write" */
  toolName: string;
  filePath: string;
  /** ms since epoch when the tool_use was first observed. */
  startedAt: number;
  /** When set, the tool_result has landed. */
  done?: boolean;
  isError?: boolean;
  /** CC 2.1.296 — auto mode's check had no usable answer; the edit never ran. */
  notRun?: boolean;
  /** CC 2.1.323 — not run because the user rejected it. */
  rejected?: boolean;
};

/**
 * One tool_use observed in the session, plus completion status once the
 * matching tool_result lands. Powers the "Tools" section of the activity rail.
 */
export type ToolHistoryEntry = {
  toolUseId: string;
  toolName: string;
  /** Best-effort one-line summary of the tool's input (file path, command, etc.). */
  primaryArg?: string;
  /** ms since epoch when the tool_use was first observed. */
  startedAt: number;
  /** ms since epoch when the matching tool_result landed. */
  endedAt?: number;
  done?: boolean;
  isError?: boolean;
  /**
   * CC 2.1.296 — the error result was auto mode's "no usable answer"
   * (`automode-unavailable`): the call never ran. The Tools rail shows it
   * dim and neutral instead of red, like the chat row.
   */
  notRun?: boolean;
  /** CC 2.1.323 — not run because the user rejected it ("Not run · rejected"). */
  rejected?: boolean;
  /** Set when the tool was invoked by a subagent. */
  parentToolUseId?: string | null;
  /**
   * Distinguishes synthetic activity rows from real tool invocations.
   * `"thinking"` rows come from the SDK's `thinking` content blocks
   * (no `tool_use_id` — `toolUseId` is a synthetic `thinking:<msgId>:<idx>`
   * key) and render with a brain icon in BackgroundTasksPanel so the user
   * can see thinking phases that don't open any tool. Defaults to `"tool"`.
   */
  kind?: "tool" | "thinking";
  /**
   * Live thinking-token estimate from `SDKThinkingTokensMessage` events.
   * Set while the thinking block is in-flight (only during the
   * redacted-thinking streaming phase); cleared on `message_stop`.
   * Approximate — not the authoritative billed output_tokens.
   */
  estimatedThinkingTokens?: number;
  /**
   * SDK 0.3.260 — the triggering user message's uuid, stamped from
   * `SDKThinkingTokensMessage.user_message_uuid` the first time an estimate
   * lands on this row. Lets `applyThinkingTokensEstimate` prefer an exact
   * match over "most recent open" when a stale trailing frame from an
   * interrupted turn races a freshly-opened thinking row for a new send.
   * Absent on rows whose first estimate arrived from an older CLI that
   * doesn't stamp the uuid.
   */
  userMessageUuid?: string;
};

/**
 * A backgrounded bash shell tracked either from Bash(run_in_background=true)
 * or from the SDK auto-backgrounding a foreground command that hit its
 * timeout (`BashOutput.timedOutAfterMs`, SDK 0.3.210+).
 */
export type BackgroundBash = {
  toolUseId: string;
  /** SDK-side shell id, parsed from the launching Bash tool_result. */
  bashId?: string;
  command: string;
  startedAt: number;
  killed?: boolean;
  /**
   * Set when this shell wasn't launched with `run_in_background: true` but
   * the SDK auto-backgrounded it after it hit its timeout — the timeout
   * value, in ms, from `BashOutput.timedOutAfterMs`. Absent for shells that
   * were explicitly launched in the background or manually backgrounded.
   */
  timedOutAfterMs?: number;
  /**
   * SDK 0.3.227+ (`BashOutput.backgroundEndsWithFinalResponse`): true when the
   * shell is owned by a synchronous subagent and will be terminated when that
   * agent gives its final response. Absent for shells that outlive their
   * launch (main loop, async subagents). Drives a "ends with agent" hint.
   */
  endsWithAgentFinalResponse?: boolean;
};

/**
 * A scheduled loop/wake-up created by the agent SDK's harness-provided
 * scheduling tools (`CronCreate` and `ScheduleWakeup`). These crons live
 * inside the Claude session (not in Claudius's own `/schedule` system) and
 * die when the session exits — there's no server-side persistence we can
 * query. We reconstruct visibility by listening to tool_use / tool_result
 * events flowing through the session and surfacing them in the Activity
 * rail so the user can see what's armed without having to scroll back to
 * the inline assistant message.
 */
export type ScheduledLoop = {
  /** Tool kind that armed this loop. */
  kind: "cron" | "wakeup";
  /**
   * Stable id used for cancellation:
   * - For `cron`: the job id returned by CronCreate (e.g. `"1545ddb6"`).
   * - For `wakeup`: the tool_use_id of the ScheduleWakeup call (no real
   *   handle exists — wake-ups are fire-and-forget).
   */
  id: string;
  /** tool_use_id of the call that created this entry. Used to track results. */
  toolUseId: string;
  /** Cron expression (cron kind) — `null` for wake-ups. */
  cron: string | null;
  /** Human-readable schedule from the tool_result (`humanSchedule`) — e.g. "Every minute". */
  humanSchedule: string | null;
  /** Delay until next fire, seconds (wakeup kind only). */
  delaySeconds: number | null;
  /** Original prompt the agent scheduled. */
  prompt: string;
  /** Wake-up reason (wakeup kind only — explanation the agent gave for the cadence). */
  reason?: string;
  /** Whether the cron repeats. Wake-ups are always one-shot. */
  recurring: boolean;
  /** True when CronCreate marked this durable (survives session exit). */
  durable: boolean;
  /** ms since epoch when the schedule was armed. */
  startedAt: number;
  /**
   * `noop` from the ScheduleWakeup call (SDK 0.3.245): the agent reporting
   * that this tick changed nothing — it checked and had nothing to report.
   * `false`/absent means the tick did something worth keeping (edited a
   * file, posted a message, surfaced a finding).
   */
  noop?: boolean;
  /**
   * How many consecutive quiet ticks this loop has now run, counting this
   * one. Claude Code collapses consecutive `noop: true` ticks in its
   * terminal view and tracks the run as a streak; we reconstruct the same
   * number as each wake-up supersedes the last, so a long quiet hold reads
   * as one chip instead of an indistinguishable series. `0`/absent for a
   * tick that did something.
   */
  noopStreak?: number;
  /**
   * Epoch ms of the cron's next run, from `CronCreate`'s structured result
   * (SDK 0.3.299 `nextFireAt`). A snapshot from creation time — not refreshed
   * after the job fires. Absent for wake-ups and older SDKs.
   */
  nextFireAt?: number;
  /**
   * CC 2.1.330 — age at which a recurring cron ends, ms from `startedAt`
   * (SDK 0.3.332 `CronCreateOutput.maxAgeMs`, or "Auto-expires after N
   * days"). Absent → the engine's 7-day default; see `loopEndsAt`.
   */
  maxAgeMs?: number;
  /**
   * CC 2.1.330 — armed in the session this one was forked from (the replayed
   * message carries `forkedFrom`). It runs there, not here.
   */
  inherited?: boolean;
  /** True once the agent has been asked to cancel via CronDelete. */
  cancelled?: boolean;
};

/**
 * Cumulative session cost/usage as shown in the /cost dialog. Alias of the
 * shared `SessionUsageTotals` — the same shape the server's `usage_snapshot`
 * event carries, so the client can adopt a snapshot wholesale.
 */
export type SessionUsage = SessionUsageTotals;

/**
 * One utilization window from the claude.ai plan rate-limit response.
 * Fields may be null when the backend cannot determine the value.
 */
export type PlanUsageWindow = {
  utilization: number | null;
  /** SDK 0.3.335 — one-decimal display percentage; see lib/shared/events.ts. */
  utilizationPrecise?: number | null;
  resetsAt: string | null;
};

/**
 * Structured plan-level usage data from
 * `Query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()`.
 *
 * `subscriptionType` is "pro" | "max" | "team" | "enterprise" | null (null for
 * API-key / Bedrock / Vertex sessions). When `rateLimitsAvailable` is false,
 * `rateLimits` is null (non-claude.ai session).
 *
 * EXPERIMENTAL: the underlying SDK API may change shape in any release.
 */
export type PlanRateLimits = {
  subscriptionType: string | null;
  rateLimitsAvailable: boolean;
  rateLimits: {
    fiveHour?: PlanUsageWindow | null;
    sevenDay?: PlanUsageWindow | null;
    sevenDayOauthApps?: PlanUsageWindow | null;
    sevenDayOpus?: PlanUsageWindow | null;
    sevenDaySonnet?: PlanUsageWindow | null;
  } | null;
  /**
   * Per-model weekly windows from the server limits[] array, filtered by the
   * overage-included-models allowlist. Additive — present only when the server
   * emits them. Each entry carries a server-supplied `displayName` (e.g.
   * "Fable") for labeling the usage bar in CostOverlay.
   */
  modelScoped?: Array<{ displayName: string; utilization: number | null; utilizationPrecise?: number | null; resetsAt: string | null }>;
  /**
   * CC parity 2.1.251: dollar-denominated cap from a Claude apps gateway's
   * org-configured spend limit. A sibling of `rateLimits`/`modelScoped`
   * rather than nested inside `rateLimits` — see
   * `PlanUsageEvent.spendLimit` in `lib/shared/events.ts` for the full
   * rationale (it doesn't share the `{utilization, resetsAt}` window shape).
   * Absent is the expected case until the SDK publishes the field.
   */
  spendLimit?: {
    limitUsd: number | null;
    usedUsd: number | null;
    utilization: number | null;
    currency: string | null;
  } | null;
  /**
   * CC 2.1.236 — usage-credits ("extra usage") spend. Mirrors
   * `PlanUsageEvent.extraUsage` in `lib/shared/events.ts`.
   */
  extraUsage?: {
    isEnabled: boolean;
    monthlyLimit: number | null;
    usedCredits: number | null;
    utilization: number | null;
    currency: string | null;
  } | null;
  /**
   * Epoch ms when this data was fetched. See `PlanUsageEvent.fetchedAt` in
   * `lib/shared/events.ts` for the full rationale (CC parity 2.1.208).
   */
  fetchedAt: number;
  /**
   * True when the most recent plan-usage fetch attempt failed (a
   * `plan_usage_unavailable` event arrived after this data), so the bars
   * below are last-known values, not live. Cleared by the next successful
   * `plan_usage` event. CC parity 2.1.208 — see `PlanUsageUnavailableEvent`
   * in `lib/shared/events.ts` for why this is an explicit signal rather than
   * an elapsed-time guess.
   */
  stale: boolean;
};

/**
 * Per-session goal state surfaced in the GoalBanner. Mirrors the server's
 * `goal_changed` event. Null in {@link ChatState.goal} means no goal is set
 * (banner hidden); `achieved` is sticky until the goal is cleared or replaced.
 * `achieved` means the goal has ENDED; `endedBy` says how — `"limit"` (CC
 * 2.1.354) when only a user-written stop condition ended it, which the
 * banner shows as a neutral "limit reached" strip, not a success.
 */
export type GoalState = {
  text: string;
  achieved: boolean;
  summary: string | null;
  setAt: number | null;
  achievedAt: number | null;
  endedBy: "achieved" | "limit" | null;
};

export type ChatState = {
  sessionId: string | null;
  ready: boolean;
  pending: boolean;
  /**
   * True when another browser/tab holds the write lock for this session.
   * The input is disabled and a banner is shown. The user can call
   * `takeOver()` to reclaim the lock from whatever tab currently holds it.
   * U23a — also true while another Claudius process owns the session
   * (`ownedElsewhere`).
   */
  readOnly: boolean;
  /**
   * U23b — the chat rests on a restored tab (`sessionId`): its transcript is
   * shown from disk, with no stream and no CLI, until the user acts in it (a
   * send, a mode, model or effort change), which resumes it. Per-session
   * polls that would resume it server-side (`/context`) wait for it.
   */
  resting: boolean;
  /**
   * U23a — the Claudius process (pid, host, when it took it) that owns this
   * tab's session, when another one does; the tab is read-only and
   * `takeOver()` resumes it here with `takeover: true`. Null otherwise.
   */
  ownedElsewhere: SessionOwner | null;
  messages: DisplayMessage[];
  systemEntries: SystemEntry[];
  /**
   * CC 2.1.271 — the hook currently running (non-lifecycle events, with
   * `includeHookEvents`), for the "Running <event> hook · Ns" status line.
   * Null when no hook is running.
   */
  runningHook: { event: string; startedAt: number } | null;
  /** CC 2.1.212 — true while the turn is blocked on a user prompt ("Needs input"). */
  needsInput: boolean;
  toolProgress: Record<string, ToolProgressInfo>;
  queue: QueuedMessage[];
  /** Oldest pending permission request — the one to show. Null when none. */
  pendingPermission: PermissionRequestEvent | null;
  /**
   * How many permission requests are queued, including `pendingPermission`.
   * Several can stack up when parallel subagents each ask; the prompt shows
   * "1 of N" (Claude Code 2.1.286 parity).
   */
  pendingPermissionCount: number;
  /**
   * CC 2.1.347 — oldest pending request Claude is waiting on (not
   * `nonBlocking`): the one the modal shows. Null when none.
   */
  pendingBlockingPermission: PermissionRequestEvent | null;
  /** How many blocking requests are queued, for the modal's "1 of N". */
  pendingBlockingPermissionCount: number;
  /**
   * CC 2.1.347 — oldest `nonBlocking` request (an action auto mode blocked,
   * offered after Claude stopped without it): shown as a card docked above
   * the composer, not a modal. Null when none.
   */
  pendingNonBlockingPermission: PermissionRequestEvent | null;
  errors: string[];
  /**
   * CC 2.1.311 — the SDK process behind this session ended on its own (an
   * `error` event with `sessionEnded`). The error banner adds "send a message
   * to restart it"; the next send rebuilds the session from its transcript.
   * Cleared together with `errors`.
   */
  processExited: boolean;
  /** CC 2.1.302 — why the last `createSession` failed (null once one succeeds or starts). */
  createError: string | null;
  slashCommands: string[];
  agents: string[];
  /**
   * Main-thread agent name this session runs as (SDK Options.agent), or null
   * for the default agent. From the `ready` event. Shown in the StatusLine.
   */
  mainAgent: string | null;
  /**
   * CC 2.1.301 — for a resumed session, the engine transcript holding the
   * turns from before its last compaction (from the `ready` event). Null for
   * fresh sessions.
   */
  transcriptPath: string | null;
  /**
   * CC 2.1.301 — a session the page load declined to resume because the
   * previous load that resumed it never finished (crash or freeze loop).
   */
  skippedBootSession: string | null;
  /**
   * CC 2.1.354 — the bound session was resumed while still open in another
   * process (from the resume POST's `openElsewhere`). Null otherwise.
   */
  openElsewhereNotice: OpenElsewhereInfo | null;
  dismissOpenElsewhere: () => void;
  /**
   * Account-switcher profile this session is actually running under, from the
   * `ready` event. Null when no account profile is configured.
   *
   * Sessions are *pinned* to the account they were spawned under, so a session
   * that was open across an account switch keeps its original credential
   * instead of silently changing identity and billing on resume. When that
   * pin diverges from the current default, `account.driftFromActive` names the
   * new default and the StatusLine badge offers `moveToActiveAccount()`.
   */
  account: SessionReadyEvent["account"] | null;
  /**
   * How many account profiles are configured system-wide, learned from
   * `/api/sessions/all` (which reports it alongside the listing, so no
   * separate `/api/accounts` fetch is needed).
   *
   * Every account badge in the UI is gated on this being > 1: with a single
   * profile the answer to "which account?" is never in doubt, and the badge
   * is pure clutter. 0 while the first listing fetch is in flight, which
   * correctly renders as "no badges yet" rather than flashing one on.
   */
  accountsConfigured: number;
  permissionMode: PermissionMode;
  model: string | null;
  /**
   * Currently selected reasoning effort. Optimistic — the SDK doesn't emit
   * a `effort_changed` event analogous to `model_changed`, so this mirrors
   * the last value the user picked through the model picker. Defaults to
   * `"auto"` (adaptive thinking) on fresh sessions.
   */
  effort: "low" | "medium" | "high" | "xhigh" | "max" | "auto";
  /**
   * The effort the SDK will actually send on the next request, from the
   * server's `effort_applied` event (`get_settings` → `applied.effort`). This
   * is how an `"auto"` pick resolves to a real level (model default or saved
   * level), and it also shows when an explicit pick got capped. `undefined` =
   * not known yet (fall back to `effort`); `null` = no effort parameter.
   */
  appliedEffort: "low" | "medium" | "high" | "xhigh" | "max" | null | undefined;
  /**
   * CC 2.1.312 — true while an effort change made mid-turn hasn't reached a
   * request yet: the running request keeps the level it was sent with, so the
   * pill says the new level "may wait for your next message". Clears at the
   * next main-thread request, when the level resolves back to the one in
   * force, or at turn end. See `lib/shared/effort-wait-note.ts`.
   */
  effortChangeWaits: boolean;
  /**
   * CC 2.1.312 — whether picking `level` right now would show the "may wait"
   * note. The `/effort` toast uses it, so the toast and the pill agree.
   */
  effortChangeWouldWait: (level: "low" | "medium" | "high" | "xhigh" | "max" | "auto") => boolean;
  /**
   * Whether "ultracode" (Dynamic Workflows) is enabled for the session —
   * Opus 4.8's xhigh-effort + parallel-subagent orchestration mode.
   * Optimistic, same as `effort`: the SDK emits no event for it, so this
   * mirrors the last toggle and resets to `false` on a fresh session.
   */
  ultracode: boolean;
  /**
   * User-selected fast-mode intent — the last toggle the user made through the
   * picker. Optimistic, same as `ultracode`/`effort`: the SDK emits no event
   * for the toggle, so this mirrors the last pick and resets to `false` on a
   * fresh session. Distinct from `fastModeState` below, which is the
   * SDK-reported runtime status (`off`/`cooldown`/`on`).
   */
  fastMode: boolean;
  /**
   * Per-session "Advisor" pick — the SDK escalates here for stronger judgment
   * mid-turn (`Settings.advisorModel`). Optimistic, same as `ultracode`/`effort`:
   * the SDK emits no event for this either, so we mirror the last pick and
   * reset to `null` on a fresh session. `null` here only means "no per-session
   * override"; the actual value the SDK uses still falls back to whatever
   * `settings.json` carries (forwarded once at session start in
   * `lib/server/session.ts`).
   */
  advisorModel: string | null;
  sessions: SessionInfo[];
  skills: string[];
  cwd: string | null;
  /**
   * The agent's *effective* working directory, tracked live from the SDK's
   * CwdChanged hook. Differs from `cwd` (the session root) when Claude Code
   * moves into a git worktree to isolate work; the StatusLine paints a
   * "worktree" badge whenever `agentCwd && agentCwd !== cwd`. Becomes === cwd
   * again (badge self-clears) when the agent returns to the root.
   */
  agentCwd: string | null;
  /**
   * CC 2.1.337 — Claude's own folder moves (`cwd_changed`, `source: "cd"`),
   * each anchored on the latest top-level message when it happened. The chat
   * resolves a reply's relative file links against the folder in effect for
   * it (`lib/client/link-cwd.ts`).
   */
  cwdMarkers: CwdMarker[];
  usage: SessionUsage | null;
  /**
   * Plan-level rate-limit utilization from
   * `Query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()`.
   * Updated at each successful turn end. Null until the first successful turn
   * or when the SDK call fails / is unavailable (non-fatal — cost data from
   * `usage` is unaffected). Shows subscription type and per-window utilization
   * in the "Session cost & usage" overlay.
   */
  planUsage: PlanRateLimits | null;
  /** All tasks ever started in this session, keyed by task_id. */
  tasks: Record<string, TaskInfo>;
  /**
   * Authoritative set of live background-task ids from the SDK's
   * `background_tasks_changed` message (0.3.203), or `null` when no snapshot has
   * been received (gate inactive). REPLACE semantics; ids only. Consumed as a
   * liveness gate to drop stranded "running" rows — never merged into `tasks`.
   */
  liveBackgroundTaskIds: Set<string> | null;
  /** Subagent messages keyed by their parent_tool_use_id. */
  subagentMessages: Record<string, DisplayMessage[]>;
  pendingPlan: PendingPlan | null;
  fastModeState: "off" | "cooldown" | "on" | null;
  /**
   * SDK 0.3.219 — why fast mode can't serve right now (`fast_mode_disabled_reason`
   * on the `result` / init messages). `null` when nothing blocks it, or when
   * no reason has been reported yet. See `lib/shared/fast-mode.ts` for the
   * reason → human-copy mapping used by the StatusLine chip and the notice.
   */
  fastModeDisabledReason: string | null;
  /**
   * Transient transition toast for fast-mode edges (entered cooldown /
   * recovered to on). Mirrors the Claude Code TUI's "Fast mode … is
   * temporarily unavailable" + "Fast limit reset" toasts. `reason` (SDK
   * 0.3.219) carries the disabled reason observed at the cooldown edge, when
   * the SDK reported one. The live "resets in <time>" countdown is still
   * omitted — the SDK exposes no fast-mode reset timestamp, only the
   * overall subscription `resetsAt` (a different signal — see
   * FastModeNoticePanel).
   *
   * A third variant, "model-switch" (CC 2.1.218 parity), fires when a model
   * switch changes fast-mode *capability* — see `FastModeNoticePanel`'s doc
   * and `Session.setModel`'s `fastModeNowSupported`.
   *
   * A fourth, "deprecation" (CC 2.1.316 parity — "Deprecated fast mode for
   * Opus 4.8 as of October 30, 2026; it will be removed on November 30,
   * 2026…"), carries the engine's notice text when fast mode is turned on
   * from the picker on Opus 4.8.
   */
  fastModeNotice:
    | { uuid: string; kind: "cooldown" | "recovered"; reason?: string }
    | { uuid: string; kind: "model-switch"; model: string; nowSupported: boolean }
    | { uuid: string; kind: "deprecation"; text: string }
    | null;
  /**
   * Transient toast for a rejected `/model` switch. Mirrors the Claude Code
   * TUI's "Remote session couldn't switch to <model>" notice (PARTIAL — no
   * remote/teleport concept exists in Claudius; this is the local analogue
   * surfacing an SDK `setModel` rejection that `lib/server/session.ts`
   * previously swallowed). `attempted` carries the model the user picked,
   * not the one currently active.
   */
  modelSwitchNotice: {
    uuid: string;
    attempted: string | null;
    error: string;
  } | null;
  /**
   * Transient toast shown when the user switches model via the `/model` slash
   * command typed in the chat (`reason: "chat_command"`, mirrors the Claude
   * Code TUI's help text: "Your pick becomes the default for new sessions"),
   * or when the server observes an automatic `fallbackModel` swap mid-turn
   * (`reason: "auto"`, SDK 0.3.251 `PostModelSwitch` hook) — previously a
   * silent swap with no client-visible signal at all.
   */
  chatCommandModelNotice: {
    /** Stable across re-renders of the same notice; bumped per switch. */
    uuid: string;
    /** Full model id emitted by the SDK (e.g. "claude-fable-5"). */
    model: string;
    reason: "chat_command" | "auto";
    /** CC 2.1.316 — the engine's unknown-model warning (`/model <id>` only). */
    unrecognizedModelWarning?: string;
  } | null;
  /**
   * CC 2.1.299 parity — transient notice shown when a model switch took the
   * session out of auto mode because the new model doesn't support it
   * ("Auto mode is off: <model> doesn't support auto mode."). Fired from the
   * `model_changed` handler on `autoModeOffFor`; see `AutoModeOffNoticePanel`.
   */
  autoModeOffNotice: {
    /** Stable across re-renders of the same notice; bumped per kick-out. */
    uuid: string;
    /** Display name of the model that doesn't support auto mode. */
    model: string;
  } | null;
  /**
   * CC 2.1.314 parity — transient notice shown when the session refused a
   * permission-mode switch: the pill shows `mode` (still in use) and this
   * says the switch to `requested` didn't happen, with the engine's reason.
   * See `ModeChangeRefusedNoticePanel`.
   */
  modeChangeRefusedNotice: {
    uuid: string;
    requested: PermissionMode;
    mode: PermissionMode;
    reason: string;
    /** SDK 0.3.332: "substituted" when the engine took the switch but landed in `mode` instead. */
    kind?: "refused" | "substituted";
  } | null;
  /**
   * Transient toast shown when the server automatically disabled the advisor
   * because the user switched to a model incompatible with the active advisor
   * tool. Carries the previous advisor id so the "Re-enable" button can
   * restore it in one click without another round-trip to read settings.
   */
  advisorDisabledNotice: {
    uuid: string;
    /** The advisor model id that was cleared (e.g. "claude-opus-4-8"). */
    previousAdvisor: string;
    /** The new main-thread model that triggered the disable. */
    newModel: string | undefined;
  } | null;
  promptSuggestions: string[];
  /**
   * Uuids of user messages that originated from a clicked suggestion chip.
   * Seeded from the DB on session bind and added to optimistically on send;
   * the chat overlays an auto-suggested badge on matching bubbles.
   */
  suggestedUuids: Set<string>;
  /**
   * Uuids of user messages submitted as the session goal. Seeded from the DB
   * on session bind and added to optimistically on send; the chat overlays a
   * "Goal" badge on matching bubbles.
   */
  goalUuids: Set<string>;
  /** True until the SSE replay window finishes (initial render only). */
  replaying: boolean;
  /** Connection health of this tab's SSE stream. See {@link StreamStatus}. */
  streamStatus: StreamStatus;
  /** True if older history exists above what's currently loaded. */
  hasMoreAbove: boolean;
  /**
   * CC 2.1.316 parity — "[Cloud sessions] Added a 'Catching up…' line that
   * shows while a cloud or Remote Control session you switch back to is
   * still bringing its messages up to date". True from a switch-back / boot
   * resume until the session's history replay finishes (`replay_done`).
   */
  catchingUp: boolean;
  /** True while a loadOlder() request is in flight. */
  loadingOlder: boolean;
  /** Latest payload from a TodoWrite tool_use — the agent's current task list. */
  latestTodos: AgentTodo[];
  /**
   * Server-derived staleness flag for `latestTodos`: true when the model has
   * open items but hasn't touched the list for several turns / many mid-turn
   * tool calls. The UI dims the banner + shows a "stale" badge so a frozen
   * "0/N" stops reading as live truth. Reset on model re-engagement or clear.
   */
  todosStale: boolean;
  /**
   * Transient toast payload set when the server auto-clears the to-do
   * snapshot (stale 24h sweep or all-completed turn-end). `null` when no
   * toast should be showing. `id` is a stable counter that retriggers
   * the toast component's fade-out timer on back-to-back fires.
   *
   * NOT set for manual user clears — the user already knows what they
   * just did, so a toast would be noise.
   */
  todosAutoCleared:
    | { id: number; reason: "stale" | "completed"; count: number }
    | null;
  /** Capped log of recent edits (Edit/MultiEdit/Write). Newest first; max 20. */
  recentEdits: RecentEdit[];
  /** Active background bash shells, keyed by tool_use_id. */
  backgroundBashes: Record<string, BackgroundBash>;
  /** Count of active background tasks reported with the latest turn_status. */
  backgroundTasks: number;
  /**
   * CC 2.1.246 parity — epoch ms the current turn started, or `null` when
   * idle. Drives `StatusLine`'s live "Ns" elapsed ticker via
   * `useElapsedSeconds`. Stamped on the `pending` false→true edge.
   */
  turnStartedAt: number | null;
  /**
   * CC 2.1.246 parity — epoch ms the most recently completed turn ended, or
   * `null` before any turn has completed this session. Drives `StatusLine`'s
   * "done H:MM AM/PM" label. Stamped on the `pending` true→false edge.
   */
  lastTurnCompletedAt: number | null;
  /**
   * CC 2.1.347 — the TTL bucket ("5m"/"1h") the last main-thread prompt-cache
   * write used, read from `usage.cache_creation`; null until one is seen.
   * Feeds `StatusLine`'s "cache Nm" chip via `resolvePromptCacheTtl`.
   */
  observedPromptCacheTtl: PromptCacheTtl | null;
  /**
   * CC 2.1.347 — epoch ms (stream start) of the last real main-thread API call
   * that read from or wrote to the prompt cache; null before one, and after a
   * compaction or conversation reset. The chip's countdown starts here.
   */
  promptCacheTouchedAt: number | null;
  /**
   * Scheduled loops the agent has armed in this session (CronCreate +
   * ScheduleWakeup). Keyed by the loop's stable id (cron id for crons,
   * tool_use_id for one-shot wake-ups). Lives in client state only — these
   * are session-scoped to the agent runtime and die when the session ends.
   */
  scheduledLoops: Record<string, ScheduledLoop>;
  /**
   * User sends still waiting inside the **SDK's own** command queue, from
   * `queued_turn_count` on the result message (SDK 0.3.243) — as opposed to
   * `queue`, which is Claudius's DB-backed table.
   *
   * Non-zero only under `queueDispatchMode: "asap"` or after a "Send now",
   * because those push into the SDK's input pipe mid-turn instead of parking
   * in our table. Without this the QueueIndicator reads empty while turns are
   * genuinely pending.
   */
  sdkQueuedTurns: number;
  /** Capped log of tool_use events (newest first; max 100). Includes running and finished tools. */
  toolHistory: ToolHistoryEntry[];
  /** Persisted human-readable session title. Null until set by the user. */
  sessionTitle: string | null;
  /**
   * Active session goal (see `/goal`, GoalBanner), or null when none is set.
   * Driven by the server's `goal_changed` event — set on `/goal`, replaced on
   * a new goal, and flipped to `achieved` when the agent calls the in-process
   * `report_goal_achieved` tool.
   */
  goal: GoalState | null;
  /**
   * In-flight AskUserQuestion form from the agent. The browser shows a modal;
   * resolving is `submitAskAnswer(requestId, answers)`.
   */
  pendingAsk: AskUserQuestionEvent | null;
  /** How many AskUserQuestion forms are queued, including `pendingAsk`. */
  pendingAskCount: number;
  /**
   * Oldest pending MCP elicitation — a server asking for form input or for
   * the user to open a URL (usually to sign in). Resolved with
   * `resolveElicitation`. Null when none.
   */
  pendingElicitation: McpElicitationRequestEvent | null;
  /** How many MCP elicitations are queued, including `pendingElicitation`. */
  pendingElicitationCount: number;
  /**
   * Active CLI-style feedback nudge, set when the server broadcasts a
   * `feedback_survey` after a turn. The browser shows a slim dismissible
   * banner; submitting calls `submitFeedback`, closing calls `dismissFeedback`.
   * Null when no nudge is pending.
   */
  feedbackSurvey: FeedbackSurveyEvent | null;
  /**
   * Active "Opus is experiencing high load — switch to Sonnet" nudge, set
   * when the server broadcasts an `opus_overload_nudge` after a streak of
   * 529 Overloaded errors on Opus. Distinct from the SDK's automatic
   * `fallbackModel` path (which swaps silently). The browser shows a slim
   * dismissible banner; click-through opens the model picker on Sonnet.
   * Null when no nudge is pending.
   */
  opusOverloadNudge: OpusOverloadNudgeEvent | null;
  /**
   * Live retry state derived from the SDK's `api_retry` system message
   * (emitted while a retryable API error — overload, rate limit, server
   * error, connection drop — is being retried with backoff). Drives the
   * "Claude is working…" row's spinner-tip swap (see `describeApiRetry` in
   * `lib/client/api-retry.ts`). Cleared on the next assistant/result message
   * so a resolved turn never leaves a stale "retrying" line behind. Null
   * when no retry is in flight.
   */
  apiRetry: ApiRetryState | null;
  /**
   * Active "Extra usage is required for long context" nudge, set when the
   * server broadcasts a `long_context_credits_required` event after the SDK
   * tags an assistant message with `billing_error` on a 1M-context session.
   * Mirrors the Claude Code TUI's dual-remediation hint: a link to the usage
   * settings page and a one-click switch to the model picker. Null when no
   * nudge is pending.
   */
  longContextCreditsNudge: LongContextCreditsNudgeEvent | null;
  /**
   * Active "Failed to authenticate" nudge, set when the server broadcasts an
   * `auth_failed_required` event after an SDK 401 (structured tag or
   * synthetic "API Error: 401" body, or a thrown auth failure caught in the
   * session consume loop). Mirrors the Claude Code TUI's "Please run /login"
   * hint — the banner links to the accounts section (`/usage#accounts`) so
   * the user can swap their credential without leaving the chat. Null when
   * no nudge is pending.
   */
  authFailedNudge: AuthFailedNudgeEvent | null;
  /**
   * Proactive "your login is about to expire" nudge (CC 2.1.203 parity) —
   * set from the server's `token_expiring_required` event, fired once per
   * session when the active account profile's OAuth token falls within
   * `TOKEN_EXPIRY_WARNING_WINDOW_MS` of expiring. The banner links to
   * `/usage#accounts` so the user can re-authenticate before a background
   * session gets interrupted. Null when no nudge is pending.
   */
  tokenExpiringNudge: TokenExpiringNudgeEvent | null;
  /**
   * Server-driven spinner tips (the `tips` SSE event). The catalog the chat
   * rotates through under the working spinner; empty until the server emits it,
   * at which point the renderer prefers it over its built-in defaults.
   */
  tips: Tip[];
  /**
   * CC 2.1.332 — the `spinnerVerbs` setting (user and managed) from the same
   * `tips` frame; null when unset, and the working row keeps its default line.
   */
  spinnerVerbs: SpinnerVerbs | null;
  /**
   * Active "where were we?" recap banner state. Set when the server
   * broadcasts a `session_recap` event after a long blur or a manual /recap
   * invocation; cleared the moment the user sends the next prompt or
   * explicitly dismisses the banner. `status` tracks the request lifecycle so
   * the banner can show a spinner before the text lands and surface a one-
   * liner reason on the sad path.
   */
  sessionRecap: {
    status: "idle" | "loading" | "ready" | "error";
    text: string | null;
    /** Server-stamped epoch ms (only populated when status === "ready"). */
    at: number | null;
    /** How the recap fired — informational, not styled differently today. */
    origin: "away" | "manual" | null;
    /** Reason from a `session_recap_error` event (only on status === "error"). */
    errorReason: string | null;
  };
};

export type AttachedImage = {
  /** Stable per-prompt id (UUID). */
  id: string;
  /** Monotonic ordinal printed in the `[Image #N]` token. Never decrements within a prompt. */
  ordinal: number;
  data: string;
  mediaType: string;
};

/**
 * Loose wire shape for image attachments — the hook fills in id/ordinal when
 * callers (e.g. legacy suggestion chips) don't supply them.
 */
export type SendableImage = Partial<Pick<AttachedImage, "id" | "ordinal">> &
  Pick<AttachedImage, "data" | "mediaType">;

/**
 * CC 2.1.299 parity — outcome of {@link ChatActions.send} / `enqueue`. A
 * `false` means the message never reached the server (network failure or a
 * non-2xx): the optimistic bubble has been rolled back and the composer should
 * put the text back in the box rather than act as if it was sent. "Queued" is
 * a success — the server has it.
 */
export type SendResult = { ok: true } | { ok: false; error: string };

export type ChatActions = {
  /** CC 2.1.301 — retry the declined session on purpose (full reload). */
  openSkippedBootSession: () => void;
  dismissSkippedBootSession: () => void;
  /**
   * Forcefully take over the write lock for this session from whichever tab
   * currently holds it. Issues a PATCH to the server so all connected clients
   * — across any browser or context — receive a `holder_changed` SSE event
   * and the caller becomes the new holder. U23a — for a session another
   * Claudius process owns (`ownedElsewhere`), resumes it here instead.
   */
  takeOver(): Promise<void>;
  send(
    text: string,
    images?: SendableImage[],
    opts?: {
      /**
       * When true, `text` is a registered SDK-handled slash command
       * (e.g. `/compact`). The send path will:
       *   - skip the optimistic user-message render (so the chat doesn't
       *     show `/compact` as if the user typed it),
       *   - post `slash: true` to `/api/sessions/[id]/input` so the server
       *     skips the user-message broadcast and emits a `slash_invoked`
       *     system pill instead.
       * The SDK still receives the text on its input queue and interprets
       * the slash; its eventual response (compact_boundary, init reload,
       * etc.) lands as its own SSE event.
       */
      asSlashCommand?: boolean;
      /**
       * When true, this message came from a clicked "Suggested follow-up"
       * chip. The send path badges the bubble as auto-suggested and posts
       * `fromSuggestion: true` so the server persists its provenance.
       */
      fromSuggestion?: boolean;
      /**
       * When true, this message was submitted as the session goal. The send
       * path badges the bubble as a goal and posts `fromGoal: true` so the
       * server persists its provenance.
       */
      fromGoal?: boolean;
      /**
       * Deliver only if this is still the bound session. A caller that awaits
       * something first (e.g. `/goal` setting the goal before it sends) passes
       * the id it started on, so a session switch in between reports the send
       * undelivered (`"no session"`) instead of sending it to the new session.
       */
      expectSessionId?: string;
      /**
       * The caller reports a failed send inline (the composer's "Couldn't
       * reach Claudius — your message is back in the box" hint), so a
       * network failure skips the session errors banner. Fire-and-forget
       * callers leave it unset and still get the banner (CC 2.1.299 parity).
       */
      reportsFailureInline?: boolean;
    },
  ): Promise<SendResult>;
  /**
   * Explicitly stage a message in the server-side queue, even if the session
   * is idle. Round-trips to `POST /api/sessions/[id]/input` with
   * `forceQueue: true`; the local `QueueIndicator` paints from the
   * `queue:updated` SSE echo that follows.
   */
  enqueue(text: string, images?: AttachedImage[]): Promise<SendResult>;
  /** Cancel a queued message. Round-trip; the SSE echo reflects the removal. */
  cancelQueued(id: string): Promise<void>;
  /**
   * Pull a queued item back into the composer: round-trips a DELETE that
   * returns the full row (text + images) so the composer can re-edit. Images
   * aren't in the `queue:updated` snapshot — this is the only path that
   * recovers their base64 bytes.
   */
  editQueued(id: string): Promise<{ text: string; images?: AttachedImage[] } | null>;
  /** Move a queued item up (-1) or down (+1) in the queue. Server-side swap. */
  reorderQueued(id: string, dir: -1 | 1): Promise<void>;
  /**
   * Per-message override of the workspace `queueDispatchMode` setting:
   * atomically pop this queued item and push it to the agent immediately,
   * jumping ahead of the other staged items. The SDK runs it as the very
   * next turn, even while the current turn is still in flight.
   */
  sendQueuedNow(id: string): Promise<void>;
  /**
   * Ctrl+Enter send-now key (Claude Code parity, 2.1.275 / 2.1.281):
   * dispatch every queued message at once, in FIFO order, joining the
   * in-flight turn. Running tools move to the background instead of the
   * turn being cancelled.
   */
  sendAllQueuedNow(): Promise<void>;
  resolvePermission(requestId: string, decision: PermissionDecision): Promise<void>;
  /** Answer a pending MCP elicitation (accept with form content, decline, or cancel). */
  resolveElicitation(requestId: string, decision: ElicitationDecision): Promise<void>;
  interrupt(): Promise<void>;
  setPermissionMode(mode: PermissionMode): Promise<void>;
  /**
   * Switch the main-thread model. `source` distinguishes the model picker
   * (default) from the `/model` slash command typed in chat — the latter
   * triggers the "your pick becomes the default" notice via the
   * `model_changed` broadcast's `source` field.
   */
  setModel(
    model: string | null,
    source?: "picker" | "chat_command",
  ): Promise<void>;
  /**
   * Set the reasoning/effort level. Routed through the SDK's `/effort`
   * slash command so the change matches the CLI exactly. `auto` re-enables
   * adaptive thinking; the numeric levels lock to a specific budget.
   */
  setEffort(
    level: "low" | "medium" | "high" | "xhigh" | "max" | "auto",
    opts?: { sessionOnly?: boolean },
  ): Promise<void>;
  /**
   * Toggle "ultracode" (Dynamic Workflows) — Opus 4.8's xhigh + parallel-
   * subagent orchestration. Routed through `applyFlagSettings({ ultracode })`
   * server-side. Enabling it also moves the effort mirror to `xhigh`.
   */
  setUltracode(enabled: boolean): Promise<void>;
  /**
   * Toggle "fast mode" — accelerated decoding on supported models (Opus 4.8).
   * Routed through `applyFlagSettings({ fastMode })` server-side. Orthogonal to
   * effort: unlike `setUltracode` it does NOT move the effort mirror.
   */
  /** `model` (CC 2.1.316): the picker's resolved id, for the Opus 4.8 deprecation notice. */
  setFast(enabled: boolean, model?: string): Promise<void>;
  /**
   * Set the per-session "Advisor" model — the SDK escalates to this model
   * for stronger judgment mid-turn. Routed through
   * `applyFlagSettings({ advisorModel })` server-side via
   * `POST /api/sessions/[id]/advisor`. Pass `null` to clear the per-session
   * override (the SDK then falls back to whatever `settings.json` carries).
   * Values are constrained to the three product-blessed options listed in
   * `lib/shared/advisor.ts`.
   */
  setAdvisorModel(model: string | null): Promise<void>;
  /**
   * Live-switch the main-thread agent for subsequent turns (SDK 0.3.161+).
   *
   * Calls `POST /api/sessions/[id]/agent` which in turn calls
   * `applyFlagSettings({ agent })` on the SDK Query. Pass `null` to reset
   * to the default general-purpose agent. The `mainAgent` field in
   * `ChatState` is updated optimistically before the network round-trip.
   */
  setAgent(name: string | null): Promise<void>;
  /**
   * Move this session onto the currently-active account profile — the escape
   * hatch for account pinning (see `ChatState.account`).
   *
   * Calls `POST /api/sessions/[id]/account`, which re-pins the session and
   * rebuilds its SDK query so the new credential takes effect (the SDK reads
   * credentials once, at `query()` construction, so a live swap isn't
   * possible). The session id is preserved, so the client's EventSource
   * reconnects and replays rather than the user losing their tab.
   */
  moveToActiveAccount(): Promise<{ ok: true } | { ok: false; error: string }>;
  /**
   * Bind to a different session id. Awaits a wake POST so a reaped session
   * has its buffer rehydrated before the SSE subscribes; fire-and-forget
   * callers (every UI tab-click in this codebase) just drop the returned
   * promise.
   */
  switchSession(id: string): Promise<void>;
  createNewSession(): Promise<string | null>;
  /** Open a fresh session in a specific working directory (e.g. a git worktree). */
  createSessionAt(cwd: string): Promise<void>;
  /**
   * Open a fresh session and prefill its composer with `draftText` — does
   * NOT auto-send. Used by the Electron right-click "Start New Chat With
   * Selection" entry (electron/ipc/context-menu.ts) and any future
   * caller that wants to seed the textarea without committing to send.
   *
   * The draft is written to `/api/sessions/${id}/prompt-draft` before the
   * promise resolves, so the composer's per-session draft load picks it
   * up authoritatively — no flicker, no race against the user typing.
   */
  createNewSessionWithDraft(draftText: string): Promise<void>;
  /**
   * Re-pull the merged sessions list from `/api/sessions` +
   * `/api/sessions/all`. Returns the merged list so callers that need to
   * act on the result inline (e.g. the visibility-change handler
   * reconciling the active session's `pending` flag against the server's
   * authoritative status) don't have to race on the next render of the
   * public `sessions` state. Most callers ignore the return value.
   */
  refreshSessions(): Promise<SessionInfo[]>;
  /**
   * Resolve the pending ExitPlanMode prompt. Accept flips the session out of
   * plan mode; reject sends feedback so the model can iterate. Closing the
   * overlay should call this with `{ kind: "reject" }` — without a decision
   * the SDK is left waiting on canUseTool and the agent hangs.
   */
  resolvePlan(decision: PlanDecision): Promise<void>;
  /** Fetch the page of messages older than the current head and prepend them. */
  loadOlder(): Promise<void>;
  /**
   * Paginate older pages until the given uuid is loaded. The argument may be
   * either a bubble's primary uuid (the Anthropic `message.id` for assistants,
   * or wrapper uuid for users) or any SDK wrapper uuid that was folded into a
   * bubble. Returns the bubble's primary uuid on success (use this for
   * highlight/scroll), or null if not found.
   */
  jumpToUuid(uuid: string): Promise<string | null>;
  /** Rename the current session (persists via SDK and broadcasts to the rail). */
  /** `warning` (CC 2.1.319): renamed, but the session transcript couldn't be updated. */
  renameTitle(title: string): Promise<{ ok: true; warning?: string } | { ok: false; error: string }>;
  /**
   * Set or replace the session goal. Persists server-side and broadcasts a
   * `goal_changed` event to every open tab. Replacing a goal resets any prior
   * achievement. Returns ok/error so the banner can flash on failure.
   */
  setGoal(text: string): Promise<{ ok: true } | { ok: false; error: string }>;
  /** Clear the session goal (and any achievement). */
  clearGoal(): Promise<{ ok: true } | { ok: false; error: string }>;
  /**
   * Clear the session todos durably. POSTs to
   * `/api/sessions/:id/clear-todos`; the server nulls its snapshot,
   * persists the clear marker, and broadcasts `session_snapshot { todos: [] }`
   * which `applyEvent` collapses to an empty `latestTodos`. Used by the
   * chat-level TodosBanner's "Clear" affordance.
   */
  clearTodos(): Promise<void>;
  /**
   * Mutate a single to-do item — status flip or delete — without going
   * through the model. POSTs to `/api/sessions/:id/todos/:itemId`; the
   * server mutates `latestTodosSnapshot` in place, persists a
   * `manualTodoOverrides[itemId]` entry for restart durability, and
   * broadcasts `session_snapshot { todos }` which `applyEvent` folds into
   * `latestTodos`. Wired to the clickable status icon (toggle done ↔
   * pending) and × delete button on TodosBanner / TodoList rows.
   *
   * Resolves with `{ok: false, error}` for diagnosable failures (stale
   * list, item id not in current snapshot, network) rather than throwing
   * so the UI can surface the reason; success is `{ok: true}`.
   */
  updateTodoItem(
    itemId: string,
    action: "complete" | "reopen" | "in_progress" | "delete",
  ): Promise<{ ok: true } | { ok: false; error: string }>;
  /** Dismiss the transient auto-clear toast (manual × or fade-out timer). */
  dismissTodosAutoCleared(): void;
  /** Resolve a pending AskUserQuestion form. */
  submitAskAnswer(requestId: string, answers: AskAnswer[]): Promise<void>;
  /**
   * Submit the feedback nudge. Forwards to Anthropic AND persists locally via
   * `POST /api/feedback`; clears the nudge. The result tells the UI whether the
   * Anthropic forward landed (`forwarded`) so it can suggest an alternate share
   * channel when only the local copy was kept (`stored`).
   */
  submitFeedback(input: {
    rating?: "up" | "down";
    comment: string;
  }): Promise<{ ok: boolean; stored: boolean; forwarded: boolean; reason?: string }>;
  /** Dismiss the feedback nudge without submitting. */
  dismissFeedback(): void;
  /** Dismiss the Opus overload nudge banner. Client-side only. */
  dismissOpusOverloadNudge(): void;
  /** Dismiss the long-context credits-required nudge banner. Client-side only. */
  dismissLongContextCreditsNudge(): void;
  /** Dismiss the authentication-failed nudge banner. Client-side only. */
  dismissAuthFailedNudge(): void;
  /** Dismiss the token-expiring-soon nudge banner. Client-side only. */
  dismissTokenExpiringNudge(): void;
  /** Dismiss the transient fast-mode transition toast. Client-side only. */
  dismissFastModeNotice(): void;
  /** Dismiss the transient model-switch-rejected toast. Client-side only. */
  dismissModelSwitchNotice(): void;
  /** Dismiss the transient /model chat-command notice. Client-side only. */
  dismissChatCommandModelNotice(): void;
  /** Dismiss the auto-mode-off-on-model-switch notice. Client-side only. */
  dismissAutoModeOffNotice(): void;
  /** Dismiss the refused-permission-mode-switch notice. Client-side only. */
  dismissModeChangeRefusedNotice(): void;
  /** Dismiss the advisor-auto-disabled notice. Client-side only. */
  dismissAdvisorDisabledNotice(): void;
  /**
   * Re-enable the advisor after it was auto-disabled on a model change.
   * Writes the given model id back to settings.json and applies it at the
   * flag-settings layer for this session. Clears the notice optimistically.
   */
  reEnableAdvisor(advisorModel: string): Promise<void>;
  /**
   * Request a "where were we?" recap for the current session. The actual
   * recap text arrives asynchronously via a `session_recap` SSE event;
   * errors land as `session_recap_error`. `origin` lets the auto-trigger and
   * a manual button distinguish themselves on the wire — defaults to
   * `"manual"` so a hand-built caller doesn't accidentally pose as the
   * automatic path.
   */
  requestRecap(origin?: "away" | "manual"): Promise<void>;
  /** Dismiss the recap banner without erasing the underlying text. Client-side only. */
  dismissRecap(): void;
};

export type ServerEventEnvelope = ServerEvent;
