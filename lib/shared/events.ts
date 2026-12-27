// Event envelope sent from server -> browser over SSE.
// Mirrors SDK message types but adds a few synthetic events the UI needs
// (permission_request, error, ready).

import type { SDKMessage, PermissionMode } from "@anthropic-ai/claude-agent-sdk";
import type { Tip } from "./tips";
import type { SpinnerVerbs } from "./spinner-verbs";
import type { HookAsk, WorktreeRemoval } from "./hook-ask";

export type PermissionRequestEvent = {
  type: "permission_request";
  requestId: string;
  toolName: string;
  toolUseId: string;
  input: Record<string, unknown>;
  title?: string;
  description?: string;
  displayName?: string;
  /**
   * Set when the permission request originates from a background subagent
   * rather than the main session thread. Added in SDK 0.3.186: background
   * agents now forward prompts to canUseTool (with this id) instead of
   * auto-denying.
   */
  agentId?: string;
  /**
   * SDK 0.3.268 — the prompt must not be approvable by a single stray
   * keystroke: it should open on its decline option, with no one-key
   * approve shortcut. Forwarded verbatim from `canUseTool`'s options.
   */
  defaultToNo?: boolean;
  /**
   * SDK 0.3.268 — the prompt must not offer a persistent "always allow"
   * choice: the rule it would write grants more than this ask's own action.
   * Forwarded verbatim from `canUseTool`'s options.
   */
  suppressAlwaysAllowRule?: boolean;
  /**
   * SDK 0.3.339 — auto mode's safety check did not run for this call (e.g.
   * behind a gateway that drops it). Only sent because Claudius passes
   * `askWhenAutoModeCannotCheck: true` — a person answers every parked card.
   * An allow covers this call only: permission updates sent with it are
   * dropped by the SDK, so the card hides every "Always" affordance.
   */
  autoModeUnchecked?: true;
  /**
   * CC 2.1.347 — "a prompt to allow an action that auto mode blocked, shown
   * when Claude stops without it". Claude is NOT waiting on this answer (the
   * turn that tried the call has ended), so the card docks above the composer
   * instead of covering it, and the ask doesn't hold up the next message.
   * Allowing still lets the engine run the action. Forwarded from
   * `canUseTool`'s options (`nonBlocking`, sent at runtime but left out of the
   * SDK's public type).
   */
  nonBlocking?: true;
  /**
   * CC 2.1.235 — the narrow permission rules an "Always allow" click will
   * write, derived from the SDK's `canUseTool` `suggestions` (e.g.
   * `Bash(git status:*)` rather than a blanket `Bash` grant). Shown next to
   * the standing-grant buttons so the user sees the exact scope they're
   * granting; empty/absent means the SDK offered no narrow rule and the
   * grant falls back to the whole tool. `toolName` + optional `ruleContent`
   * mirror the SDK's `PermissionRuleValue`.
   */
  suggestedRules?: { toolName: string; ruleContent?: string }[];
  /**
   * SDK 0.3.274 — for `mcp__*` tools, the MCP server serving this tool and
   * where its definition came from. `source: "sdk"` means one of the
   * in-process servers this host registered (name is a key we chose); any
   * other value is a server from configuration, whose `name` is untrusted
   * text as authored there — never used for a trust decision, only shown.
   * Forwarded verbatim from `canUseTool`'s options; absent for non-MCP
   * tools and on CLIs that predate the field.
   */
  mcpServer?: { name: string; source: string };
  /**
   * CC 2.1.301 — set when a PreToolUse hook raised this ask
   * (`canUseTool`'s `decisionReasonType: "hook"`), even when the hook gave no
   * reason. `reason` is the hook's own text (`decisionReason`), ANSI-stripped
   * and length-capped by `hookAsk`; absent when the hook gave none. Display
   * only. Absent for every other kind of ask.
   */
  hookAsk?: HookAsk;
  /**
   * CC 2.1.329 — why one of the engine's safety checks asks (`canUseTool`'s
   * `decisionReason` when `decisionReasonType` is `"safetyCheck"`, or
   * `"subcommandResults"` for a compound Bash command), ANSI-stripped and
   * length-capped by `safetyAskReason`. Display only. Absent for every other
   * kind of ask.
   */
  safetyReason?: string;
  /**
   * CC 2.1.336 — this ask is `ExitWorktree` removing a worktree. The card warns
   * that removing it may discard work; `reason` is the engine's own warning
   * (`decisionReason` when `decisionReasonType` is `"other"`, e.g. uncommitted
   * files or commits not on the base branch), cleaned by `worktreeRemovalAsk`.
   * Display only. Absent for every other ask.
   */
  worktreeRemoval?: WorktreeRemoval;
  /**
   * CC 2.1.331 — managed settings set `allowManagedPermissionRulesOnly`, so
   * the engine ignores any allow rule an "Always" button would write (see
   * `resolveManagedRulesOnly`). The card offers only Allow once and Deny.
   * Absent when the policy is off or couldn't be read.
   */
  managedRulesOnly?: boolean;
  /**
   * CC 2.1.310 — the file this Read/Edit/Write/NotebookEdit ask is about is a
   * symbolic link; `target` is where it leads (resolved server-side by
   * `resolvePermissionSymlink`; the SDK doesn't forward the engine's own
   * value). `outsideWorkingDirs` flags a target outside the session cwd and
   * every additional directory. Display only. Absent for non-links.
   */
  symlink?: { target: string; outsideWorkingDirs: boolean; operation: "read" | "modify" };
};

export type SessionReadyEvent = {
  type: "ready";
  sessionId: string;
  /**
   * Main-thread agent name (SDK Options.agent) this session was started with,
   * if any. Surfaced here because the SDK's system:init message doesn't carry
   * the main agent; the StatusLine reads it to show "running as <agent>".
   */
  agent?: string;
  /**
   * Configured fallback model id (SDK Options.fallbackModel) this session was
   * started with, if any. Surfaced here because the SDK doesn't echo it in
   * any other event and the client needs it for the per-model weekly-limit
   * takeover toast — when `seven_day_opus` / `seven_day_sonnet` rejects, the
   * `RateLimitHitPanel` appends "Now using <fallback>" so the user knows why
   * the next turn comes back on a different model. Mirrors the `agent` field
   * above (same rationale: SDK init doesn't carry it).
   */
  fallbackModel?: string;
  /**
   * CC 2.1.301 — for a resumed session, the engine transcript (JSONL) that
   * holds the turns from before its last compaction, which the resume replay
   * doesn't load. `~`-shortened, display only. Absent for fresh sessions and
   * when the file couldn't be found. The client treats absence as "no news"
   * (keeps the value it has) — a `ready` re-emitted by an older code path
   * without the field must not wipe it; a session switch clears it instead.
   */
  transcriptPath?: string;
  /**
   * Account-switcher profile this session is actually running under (see
   * `Session.resolveAccountProfile`). Absent when no account is configured,
   * i.e. the SDK is using the ambient environment.
   *
   * Carried on `ready` for the same reason as `agent` / `fallbackModel`: no
   * SDK message reports it, and the client can't infer it — `/api/accounts`
   * only knows which profile is *active*, which is precisely the value that
   * can disagree with a resumed session's own credential.
   */
  account?: {
    id: string;
    /** Display label ("Personal Max"), for the StatusLine badge. */
    label: string;
    /**
     * Set when this session is pinned to a profile that is NOT the current
     * global default — the "you switched accounts, this old session is
     * still on the previous one" case. Carries the active profile so the
     * UI can offer a one-click "Use <label> here" without a second fetch.
     * Absent when the session is on the active account (the quiet path).
     */
    driftFromActive?: { id: string; label: string };
  };
};

/**
 * The session's account standing changed *without* the session restarting.
 *
 * Fired when the user switches the global active account while this session
 * is still live. The session keeps its own credential (the SDK reads env once,
 * at `query()` construction — see `Session.resolveAccountProfile`), so nothing
 * about the running conversation changes; what changes is that it is now
 * pinned to a NON-default account, which is what the StatusLine badge warns
 * about. Without this event the warning would only appear after the session
 * was reaped and resumed, i.e. long after the user made the switch.
 */
export type SessionAccountChangedEvent = {
  type: "account_changed";
  account: {
    id: string;
    label: string;
    /** Present when the session is no longer on the active account. */
    driftFromActive?: { id: string; label: string };
  };
};

export type SessionErrorEvent = {
  type: "error";
  message: string;
  /**
   * CC 2.1.311 — set when the error ended the SDK process (the iterator
   * threw). The client adds "send a message to restart it": the next send
   * rebuilds the session from its transcript (`SessionManager.restartIfDead`).
   */
  sessionEnded?: boolean;
};

export type ModeChangedEvent = {
  type: "mode_changed";
  mode: PermissionMode;
};

/**
 * The reasoning effort the session will *actually* send on its next request,
 * read from the SDK's `get_settings` control response (`applied.effort`).
 * The client's `effort` state only mirrors the user's last picker pick, which
 * is `"auto"` until they choose a level, so the SessionCard pill used to say
 * "auto" without showing the real level (the model default, or the level
 * saved in settings.json). This event carries that real level.
 *
 * `null` = no effort parameter will be sent (a model without effort support,
 * `CLAUDE_CODE_EFFORT_LEVEL=unset`). Refreshed server-side on live init and
 * after every effort / ultracode / model change. It's a snapshot, not a log
 * entry, so it isn't buffered: `subscribe()` re-emits the latest value
 * to each new subscriber, the same way it handles `mode_changed`.
 */
export type EffortAppliedEvent = {
  type: "effort_applied";
  effort: "low" | "medium" | "high" | "xhigh" | "max" | null;
};

export type ModelChangedEvent = {
  type: "model_changed";
  model?: string;
  /**
   * Where the switch originated. `"picker"` is the default (model dropdown →
   * `setModel` → this broadcast). `"chat_command"` is reserved for a switch
   * driven by the `/model` slash command typed in the chat; the client uses
   * it to decide whether to show the "your pick becomes the default" notice.
   * Optional so older broadcasts (and the SDK-side `/model` path, which the
   * client detects via CLI stdout instead) remain valid.
   *
   * `"auto"` / `"resume"` / `"sdk"` (SDK 0.3.251): observed via the new
   * `PostModelSwitch` hook in `lib/server/session.ts`, covering switches
   * neither the picker nor the chat-command parser can see — an automatic
   * `fallbackModel` swap mid-turn (previously applied "silently", see the
   * `opusOverloadStreak` doc comment in session.ts), a resumed session
   * landing on a different model than requested, or an external SDK/IDE/
   * Remote Control caller setting the model out of band. `"auto"` fires a
   * toast but is NOT persisted to `sessions.model` (transient — shouldn't
   * become the sticky resume default); `"resume"`/`"sdk"` are persisted.
   */
  source?: "picker" | "chat_command" | "auto" | "resume" | "sdk";
  /**
   * CC 2.1.218 parity — set only when this switch changed fast-mode
   * *capability* (the old and new model disagreed on `supportsFastMode` in
   * the SDK's model catalog). `true` = fast mode just became available on
   * `model`; `false` = it just became unavailable. Omitted (not `undefined`
   * written to JSON, simply absent) when capability didn't change or
   * couldn't be determined — see `Session.setModel`.
   */
  fastModeNowSupported?: boolean;
  /**
   * CC 2.1.299 parity — set only when this switch took the session OUT of
   * auto mode because the new model's catalog row says
   * `supportsAutoMode: false` (see `Session.leaveAutoIfModelUnsupported`).
   * Carries the model's display name for the "Auto mode is off: <model>
   * doesn't support auto mode." notice. The mode change itself rides its own
   * `mode_changed`, broadcast just before this event.
   */
  autoModeOffFor?: string;
  /**
   * CC 2.1.316 parity — "Fixed /model <id> not warning when the model isn't
   * recognized by this version and auto-compact will assume a 200K context
   * window". Set only on a `chat_command` switch to an id Claudius can't
   * recognize (see `lib/shared/model-recognition.ts`); carries the engine's
   * warning (its wording, except "Update Claudius" and the docs URL moved
   * into the notice's link) for the chat-command model notice.
   */
  unrecognizedModelWarning?: string;
  /**
   * Server-minted id of that warning (also on the `/model` POST response),
   * so the client shows each warning at most once across SSE replays.
   */
  unrecognizedModelWarningId?: string;
};

/**
 * Broadcast when the server auto-disables the advisor because the main-thread
 * model changed to one incompatible with the active advisor tool. Carries the
 * previous advisor id so the client's "Re-enable" button can restore it in a
 * single click without re-reading settings.
 */
export type AdvisorDisabledOnModelChangeEvent = {
  type: "advisor_disabled_on_model_change";
  /** The advisor model id that was cleared (e.g. "claude-opus-4-8"). */
  previousAdvisor: string;
  /** The new main-thread model that triggered the disable. */
  newModel?: string;
};

export type ReplayDoneEvent = {
  type: "replay_done";
  hasMoreAbove: boolean;
};

/**
 * Coarse "is the agent busy?" signal broadcast on every transition of
 * `Session.getStatus()` (turn-in-flight or an interactive prompt open) and
 * re-emitted to every new SSE subscriber. Lets late-attaching tabs paint
 * the StatusLine / tab dot correctly even when no further assistant chunks
 * arrive (long-running Bash, slow tool, etc.) — the buffer replay alone
 * doesn't carry this truth.
 */
export type TurnStatusEvent = {
  type: "turn_status";
  // CC 2.1.212 — "needs_input": the turn is blocked on a user prompt
  // (permission / ask / plan / elicitation). Distinct from "running" (agent is
  // working) and "idle" so the tab strip / status line can say "Needs input".
  status: "running" | "idle" | "needs_input";
  /**
   * Count of live *backgrounded* subagent/Task/Workflow runs
   * (`run_in_background: true`). These are deliberately excluded from `status`
   * — they're fire-and-forget by contract, so the session must still read
   * "idle" for queue-flush / idle-reap purposes even while they run. Without a
   * separate signal the StatusLine header would show a bare "Idle" and the user
   * gets no feedback that work is still in flight. The header uses this to paint
   * an honest "Idle · N running" cue. Optional for back-compat with older wire
   * payloads (absent ⇒ treat as 0).
   */
  backgroundTasks?: number;
};

/**
 * Per-session goal state. Broadcast whenever the goal is set, cleared, or
 * marked achieved (the latter from the in-process `report_goal_achieved` SDK
 * tool the agent calls). Carries the full state so the client can render the
 * GoalBanner from a single event — `goal === null` means "no goal, hide the
 * banner"; `achieved` is sticky until the goal is cleared or replaced.
 *
 * Re-emitted to every new SSE subscriber in `Session.subscribe()` (like
 * `mode_changed` / `cwd_changed`) so a reconnecting tab repaints the banner
 * even when the replay buffer has scrolled past the original transition.
 */
export type GoalChangedEvent = {
  type: "goal_changed";
  goal: string | null;
  achieved: boolean;
  summary?: string | null;
  setAt?: number | null;
  achievedAt?: number | null;
  /**
   * CC 2.1.354 — how an ended goal (`achieved: true`) ended: `"achieved"`
   * (objective met) or `"limit"` (only the stop condition the user wrote
   * into the goal ended it, without success — not celebrated). Absent/null
   * on an active goal; an ended goal without it reads as `"achieved"`
   * (older servers).
   */
  endedBy?: "achieved" | "limit" | null;
};

export type SessionTitleEvent = {
  type: "session_title";
  title?: string;
};

/**
 * Occasional nudge to ask the user for feedback — Claudius's take on the CLI's
 * session-quality survey. Broadcast from `session.ts` after a turn completes,
 * gated by a low probability (the `feedbackSurveyRate` setting) and an
 * in-process throttle. The browser shows a slim, dismissible banner; on submit
 * the comment is forwarded to Anthropic via `Session.submitFeedback` AND
 * persisted locally (see `lib/server/feedback-store.ts`).
 *
 * Live-only: skipped in the SSE replay loop so a stale nudge doesn't re-pop on
 * reload (same treatment as `permission_request` / `ask_user_question`).
 */
export type FeedbackSurveyEvent = {
  type: "feedback_survey";
  sessionId: string;
  /** SDK feedback surface tag forwarded on submit. */
  surface?: string;
};

/**
 * One-shot nudge to ask the user to manually switch from Opus to Sonnet after
 * repeated 529 "Overloaded" errors. Mirrors the Claude Code TUI line "Opus is
 * experiencing high load, please use /model to switch to Sonnet" — distinct
 * from the SDK's automatic `fallbackModel` path, which swaps silently. The
 * server (`lib/server/session.ts` + `opus-overload-detector.ts`) counts
 * consecutive overload signals and fires this event when the threshold trips;
 * a successful turn resets the counter.
 *
 * Live-only: skipped in the SSE replay loop alongside `feedback_survey` /
 * `permission_request` so a stale nudge doesn't re-pop on reload after the
 * overload event has passed.
 */
export type OpusOverloadNudgeEvent = {
  type: "opus_overload_nudge";
  /** The Opus model id active when the nudge fired (informational). */
  model: string;
  /** Consecutive overload count that triggered the nudge (informational). */
  count: number;
};

/**
 * One-shot nudge fired when a session with the 1M-context beta enabled hits
 * the SDK's `billing_error` on an assistant message — the Claude Code TUI
 * surfaces this as "Extra usage is required for long context · run
 * /usage-credits to turn them on, or /model to switch to standard context".
 * We mirror the dual-remediation: open the model picker (mirrors `/model`)
 * and link to claude.ai/settings/usage (mirrors `/usage-credits`). Live-only
 * on the wire (skipped in the SSE replay loop) so a stale event never
 * re-pops on reload; the server's fire-once guard prevents re-emission
 * inside one session lifetime.
 */
export type LongContextCreditsNudgeEvent = {
  type: "long_context_credits_required";
  /** The model id active when the nudge fired (informational). */
  model: string;
};

/**
 * One-shot nudge fired when a session's SDK iterator surfaces an
 * authentication failure (HTTP 401 from Anthropic) — either as the SDK's
 * structured `authentication_failed` tag on an assistant message or as a
 * synthetic "API Error: 401 / Failed to authenticate" body, with the
 * thrown-error path covered too. The Claude Code TUI surfaces this as
 * "Please run /login"; Claudius mirrors that with a dismissible banner
 * linking to the accounts section (`/usage#accounts`) so the user can
 * swap their credential without leaving the chat. Live-only on the wire
 * (skipped in the SSE replay buffer) so a stale event never re-pops on
 * reload; the server's fire-once guard prevents re-emission inside one
 * session lifetime.
 */
export type AuthFailedNudgeEvent = {
  type: "auth_failed_required";
  /** The model id active when the nudge fired (informational). */
  model: string;
  /**
   * Why, when known. `oauth_revoked` (SDK 0.3.287 / CC 2.1.287): the
   * claude.ai login was revoked — "Failed to authenticate: OAuth token
   * revoked" — so the fix is signing in again rather than replacing a key.
   */
  reason?: "oauth_revoked";
};

/**
 * One-shot notice fired when any configured MCP server is in `needs-auth`
 * state at session startup. Emitted from `Session.noteMcpNeedsAuthAtStartup()`
 * on the first live (non-replayed) `system:init`. The client renders it as a
 * `kind: "info"` transcript pill pointing the user at `/mcp` to authenticate.
 * Excluded from the SSE replay buffer so a stale notice never re-pops on
 * reload; the server's fire-once guard prevents re-emission inside one
 * session lifetime.
 */
export type McpNeedsAuthNoticeEvent = {
  type: "mcp_needs_auth_notice";
  /** Names of the MCP servers currently in `needs-auth` state. */
  servers: string[];
};

/**
 * One-shot notice fired when any configured MCP server is observed in
 * `failed` state at a status check (CC 2.1.273 parity: "Added a
 * notification when an MCP server disconnects mid-session and automatic
 * reconnection gives up, pointing at `/mcp`"). Emitted from
 * `Session.noteMcpDisconnectedAtStartup()`, mirroring
 * `McpNeedsAuthNoticeEvent`'s shape and timing exactly. The client renders
 * it as a `kind: "info"` transcript pill pointing the user at `/mcp` to
 * check on the server — worded "unavailable", not "disconnected", because
 * a single point-in-time `failed` read can't distinguish a mid-session
 * drop from a server that never connected at all. Excluded from the SSE
 * replay buffer so a stale notice never
 * re-pops on reload; the server's fire-once guard prevents re-emission
 * inside one session lifetime, and `mcp-disconnected-db.ts` dedupes across
 * session lifetimes per server.
 */
export type McpDisconnectedNoticeEvent = {
  type: "mcp_disconnected_notice";
  /** Names of the MCP servers currently observed as `failed`. */
  servers: string[];
};

/**
 * One-shot proactive nudge fired when the active account profile's OAuth
 * token is within `TOKEN_EXPIRY_WARNING_WINDOW_MS` of expiring (CC 2.1.203
 * parity: "Added a warning when your login is about to expire, so you can
 * re-authenticate before background sessions are interrupted"). Emitted from
 * `Session.noteTokenExpiringAtStartup()` on the first live (non-replayed)
 * `system:init`, mirroring `McpNeedsAuthNoticeEvent`'s timing. The client
 * renders a dismissible banner (`TokenExpiringPanel`) linking to
 * `/usage#accounts` so the user can re-authenticate before it lapses.
 * Excluded from the SSE replay buffer so a stale warning never re-pops on
 * reload; the server's fire-once guard prevents re-emission inside one
 * session lifetime.
 */
export type TokenExpiringNudgeEvent = {
  type: "token_expiring_required";
  /** Unix-ms instant the active credential's access token expires. */
  expiresAt: number;
  /**
   * CC 2.1.318 — `"sign_in"`: `expiresAt` is when the stored claude.ai
   * sign-in itself ends (the result's `credential_expires_at`; renewing the
   * access token doesn't move it), so the fix is signing in again rather than
   * re-authenticating a profile. Absent = the access-token nudge (CC 2.1.203).
   */
  kind?: "sign_in";
};

/**
 * Server-driven spinner tips — the catalog the client rotates through under
 * the "Claude is working…" row. Routed through SSE (rather than hardcoded on
 * the client) so the backend is the single source of truth: new-feature tips
 * can ship, or be gated by what the session actually supports, without a
 * client deploy. Emitted per-subscriber in `Session.subscribe` (like
 * `turn_status` / `mode_changed`), so every reload/tab gets the current list.
 *
 * Ambient + idempotent: each event simply replaces the client's list, so —
 * unlike the one-shot `feedback_survey` nudge — re-delivering it is harmless.
 * It never enters the replay buffer (emitted directly to each subscriber), so
 * it needs no replay-skip handling.
 */
export type TipsEvent = {
  type: "tips";
  tips: Tip[];
  /**
   * CC 2.1.332 — the `spinnerVerbs` setting (user and managed), for the
   * working row's verb. Absent when unset: the row keeps "Claude is working…".
   */
  spinnerVerbs?: SpinnerVerbs;
};

/**
 * The agent's effective working directory changed mid-session — most often
 * because Claude Code created (or moved into) a git worktree to isolate its
 * edits. Derived from the SDK's `CwdChanged` hook (observational; fires on
 * every cwd transition with `old_cwd`/`new_cwd`).
 *
 * The client compares `cwd` against the session root: when they differ it
 * paints a "worktree" badge in the StatusLine so the user knows the edits
 * aren't landing in their current checkout. When the agent moves back to the
 * root the same event fires with `cwd === root`, which clears the badge — so
 * `cwd` is always the *absolute* new path, never a relative delta.
 */
export type CwdChangedEvent = {
  type: "cwd_changed";
  /** Absolute new working directory (SDK `new_cwd`). */
  cwd: string;
  /**
   * What produced this event. Only `"cd"` — the main thread's own
   * `CwdChanged` hook, in transcript order — tells the client which folder
   * Claude's *later* replies are relative to (CC 2.1.337, file links). The
   * worktree badge reads every source.
   *   - `"cd"`: main-thread `CwdChanged` hook.
   *   - `"subagent"`: a subagent's `CwdChanged` (its own folder, not Claude's).
   *   - `"worktree"`: the edit-path heuristic (a write under
   *     `.claude/worktrees/<name>/`), live or rebuilt on disk replay.
   *   - `"resync"`: the current value re-sent to a new subscriber; says
   *     nothing about where in the transcript the move happened.
   * Absent on events from older servers — treat as not `"cd"`.
   */
  source?: "cd" | "subagent" | "worktree" | "resync";
};

/**
 * Per-option choice in an AskUserQuestion form.
 * Mirrors the SDK's AskUserQuestionInput option shape; `preview` is HTML
 * because we set toolConfig.askUserQuestion.previewFormat = 'html'.
 */
export type AskQuestionOption = {
  label: string;
  description: string;
  /** HTML string the model emits to compare options. May be empty/unset. */
  preview?: string;
};

export type AskQuestion = {
  question: string;
  /** Short chip label (≤ 12 chars). */
  header: string;
  options: AskQuestionOption[];
  multiSelect: boolean;
};

/**
 * The agent invoked the built-in AskUserQuestion tool. The browser should
 * render a form, collect the user's choices, and POST them to the
 * `ask-answer` endpoint with the requestId echoed.
 */
export type AskUserQuestionEvent = {
  type: "ask_user_question";
  requestId: string;
  toolUseId: string;
  questions: AskQuestion[];
};

/**
 * A pending interactive prompt left the server's pending set: it was answered
 * (from this tab or another), aborted along with its tool call, or drained
 * when the session ended.
 *
 * The client keeps a FIFO queue per prompt kind (several background subagents
 * can each be waiting on a permission at once — Claude Code 2.1.286 added the
 * "2 of 5" count for exactly this). This event is what removes an entry the
 * local tab didn't answer itself, so a second tab — or a prompt whose tool
 * call was interrupted — doesn't keep showing a dead modal.
 *
 * Live-only: never buffered for replay (see `shouldBufferEvent`). A reconnecting
 * tab gets the authoritative pending set from `subscribe()`'s re-emit and the
 * `/pending-prompts` fetch instead.
 */
export type PromptSettledEvent = {
  type: "prompt_settled";
  kind: "permission" | "ask" | "elicitation";
  requestId: string;
};

/**
 * An MCP server asked the user for input via elicitation (SDK
 * `Options.onElicitation`). Two modes:
 *
 * - `form` — fill in fields described by `requestedSchema` (a flat JSON
 *   Schema object of primitives, per the MCP spec).
 * - `url` — open `url` in a browser to finish something out-of-band, usually
 *   signing in. Claude Code 2.1.287 turned these on for servers speaking the
 *   2025-11-25 protocol.
 *
 * Everything here is server-authored and untrusted: `url` must be checked for
 * an http(s) scheme before it's ever made clickable, and `message` is shown
 * as plain text.
 */
export type McpElicitationRequestEvent = {
  type: "mcp_elicitation_request";
  requestId: string;
  serverName: string;
  message: string;
  mode: "form" | "url";
  url?: string;
  elicitationId?: string;
  requestedSchema?: Record<string, unknown>;
  /** MCP `_meta['anthropic/permissionDisplay']` hints, forwarded verbatim. */
  title?: string;
  displayName?: string;
  description?: string;
};

/** Values an elicitation form can carry back (MCP `ElicitResult.content`). */
export type ElicitationContent = Record<string, string | number | boolean | string[]>;

/** The user's answer to an `mcp_elicitation_request`. */
export type ElicitationDecision =
  | { action: "accept"; content?: ElicitationContent }
  | { action: "decline" }
  | { action: "cancel" };

/**
 * Best-effort coercion of the SDK's AskUserQuestion tool input into our
 * server-event shape. Defensive against schema drift — if the SDK changes
 * the field names, we drop unknown shapes rather than throw.
 *
 * Lives in `lib/shared` (not the server) because the client needs the same
 * shape to "resurrect" the modal for a historic AskUserQuestion row whose
 * permission stream got aborted (cf. `resurrectedAsk` in app/page.tsx).
 */
export function parseAskQuestions(input: unknown): AskQuestion[] {
  if (!input || typeof input !== "object") return [];
  const raw = (input as Record<string, unknown>).questions;
  if (!Array.isArray(raw)) return [];
  const out: AskQuestion[] = [];
  for (const q of raw) {
    if (!q || typeof q !== "object") continue;
    const qo = q as Record<string, unknown>;
    const question = typeof qo.question === "string" ? qo.question : "";
    const header = typeof qo.header === "string" ? qo.header : "";
    const multiSelect = qo.multiSelect === true;
    const optsRaw = Array.isArray(qo.options) ? qo.options : [];
    const options: AskQuestionOption[] = [];
    for (const o of optsRaw) {
      if (!o || typeof o !== "object") continue;
      const oo = o as Record<string, unknown>;
      const label = typeof oo.label === "string" ? oo.label : "";
      const description = typeof oo.description === "string" ? oo.description : "";
      const preview = typeof oo.preview === "string" ? oo.preview : undefined;
      if (label) options.push({ label, description, preview });
    }
    if (question && options.length >= 2) {
      out.push({ question, header, options, multiSelect });
    }
  }
  return out;
}

/**
 * The agent invoked ExitPlanMode to surface a plan for the user to approve.
 * Routed through canUseTool, so the browser must POST a decision back to the
 * `plan` endpoint to unblock the SDK — accepting it also flips the session
 * out of plan mode.
 */
export type PlanApprovalRequestEvent = {
  type: "plan_approval_request";
  requestId: string;
  toolUseId: string;
  plan: string;
  raw?: Record<string, unknown>;
};

export type PlanDecision =
  | {
      kind: "accept";
      /**
       * When set, this becomes the plan text fed to the SDK's ExitPlanMode
       * tool via `PermissionResult.updatedInput.plan`. The tool writes this
       * to disk and the model's next turn references the edited version
       * rather than what it originally drafted.
       */
      editedPlan?: string;
      /**
       * CC 2.1.328 — "Yes, and use auto mode": execute the plan in `auto`
       * instead of `acceptEdits`. The server falls back to `acceptEdits`
       * when `disableAutoMode` is set or the model's catalog row says it
       * can't run auto (see `Session.resolvePlan`).
       */
      mode?: "auto";
    }
  | { kind: "reject"; message?: string };

export type PlanDecisionSubmission = {
  requestId: string;
  decision: PlanDecision;
};

/** One answer per question, in the same order as `questions`. */
export type AskAnswer = {
  /** For single-select: the chosen option label, or null when picking "Other". */
  label?: string | null;
  /** For multi-select: the chosen option labels. */
  selected?: string[];
  /** Free-text "Other" — the form's escape hatch. */
  custom?: string;
};

export type AskAnswerSubmission = {
  requestId: string;
  answers: AskAnswer[];
};

/**
 * Build the `updatedInput` object that is returned to the SDK when resolving
 * an AskUserQuestion permission request. Extracted as a pure function so it
 * can be unit-tested without instantiating a Session.
 *
 * Shape matches `AskUserQuestionOutput` from sdk-tools.d.ts:
 *   { questions, answers, response?, annotations? }
 *
 * `response` (new in SDK 0.3.158) is populated only for single-question
 * forms where the user chose the "Other" path (label === null + custom text).
 * Multi-question forms leave it unset — the field is a single string and the
 * question mapping would be ambiguous.
 */
export function buildAskUpdatedInput(
  questions: AskQuestion[],
  answers: AskAnswer[],
  opts: { reportUnanswered?: boolean } = {},
): {
  questions: AskQuestion[];
  answers: Record<string, string>;
  response?: string;
  annotations?: Record<
    string,
    { preview?: string; notes?: string; unanswered?: "skipped" | "replied_in_chat" | "dismissed" }
  >;
} {
  const answersMap: Record<string, string> = {};
  const annotations: Record<
    string,
    { preview?: string; notes?: string; unanswered?: "skipped" | "replied_in_chat" | "dismissed" }
  > = {};

  for (let i = 0; i < questions.length; i++) {
    const q = questions[i];
    const a = answers[i] ?? {};
    let value = "";
    if (q.multiSelect) {
      const labels = Array.isArray(a.selected) ? a.selected : [];
      const all = a.custom && a.custom.trim() ? [...labels, a.custom.trim()] : labels;
      value = all.join(", ");
    } else if (a.custom && a.custom.trim()) {
      value = a.custom.trim();
    } else if (typeof a.label === "string" && a.label) {
      value = a.label;
    }
    answersMap[q.question] = value;
    const chosen = q.options.find((o) => o.label === a.label);
    if (chosen?.preview) {
      annotations[q.question] = { preview: chosen.preview };
    }
    // SDK 0.3.312 — `annotations[q].unanswered`: how a question went
    // unanswered. Claudius's form submits a blank answer only when the user
    // left that question empty, i.e. skipped it. Sent only when `system/init`
    // advertised `ask_user_question_unanswered_v1` (the CLI otherwise ignores
    // or rejects the key). The model never sees it; `answers[q]` stays "".
    if (opts.reportUnanswered && value === "") {
      annotations[q.question] = { ...(annotations[q.question] ?? {}), unanswered: "skipped" };
    }
  }

  // SDK 0.3.158: populate `response` for single-question / "Other" path.
  let response: string | undefined;
  if (questions.length === 1) {
    const a0 = answers[0] ?? {};
    // label === null means no structured option was chosen (the "Other"
    // path set by AskUserQuestionPrompt). custom being non-empty confirms
    // the user actually typed something.
    if (a0.label === null && a0.custom && a0.custom.trim()) {
      response = a0.custom.trim();
    }
  }

  return {
    questions,
    answers: answersMap,
    ...(response !== undefined ? { response } : {}),
    ...(Object.keys(annotations).length > 0 ? { annotations } : {}),
  };
}

/**
 * Server-side derived-state snapshot, replayed to every new SSE subscriber
 * right after the tail-replay window finishes. Lets clients rehydrate
 * state that was set by tool_uses earlier than the replay window — todos
 * being the most painful loss (a long-running TodoWrite can pre-date the
 * tail by many turns and disappear on tab-switch).
 *
 * Single-event-with-many-optional-fields shape is deliberate: keeps the
 * SSE wire flat and lets later fields land without a new event type.
 */
export type SessionSnapshotEvent = {
  type: "session_snapshot";
  /**
   * Raw `todos` payload from the most recent `TodoWrite` tool_use. The
   * server doesn't normalize — it passes through whatever the model
   * emitted — because the client already knows how to coerce that shape
   * (see `latestTodos` in `lib/client/use-session.ts`).
   */
  todos?: unknown[];
  /**
   * Staleness flag for the to-do list. Set true by the server when the
   * model has gone several turns (or many mid-turn tool calls) with open
   * items but no TodoWrite/Task* touch — the list is no longer being kept
   * in sync with reality. The client dims the banner and shows a "stale"
   * badge so a frozen "0/N" stops reading as live truth. Cleared back to
   * false the moment the model re-engages the list or it's cleared. Only
   * meaningful alongside (or after) a `todos` field; absent means
   * "unchanged".
   */
  todosStale?: boolean;
  /**
   * Chrome the client seeds from the SDK's `system:init` message — the slash
   * command list, subagent names, skills, and the session cwd.
   *
   * `system:init` is broadcast exactly once, at session start, so it sits at
   * buffer index ~1 and any session with more turns than `tail` slices it off
   * the replay window. `ready`, `mode_changed` and `model_changed` are already
   * re-emitted in `subscribe()` for exactly this reason; these four were the
   * remaining hole, and they go empty on every reconnect or tab switch into a
   * long session (no slash-command picker, no cwd badge) even though the
   * session is perfectly healthy.
   *
   * Carried here rather than by re-broadcasting the raw init event, because
   * the client's init branch also appends a "Session ready" transcript pill
   * and resets the background-task gate — replaying those on every reconnect
   * would stamp a stale pill at the bottom of the chat. This field is inert
   * state only: the client applies the setters and nothing else.
   */
  init?: {
    slashCommands: string[];
    agents: string[];
    skills: string[];
    cwd?: string;
  };
  /**
   * Latest top-level user prompt — the actual one the user typed, not a
   * tool_result wrapper. Replayed so a client that reconnects to a long
   * session (tail window dropped the prompt off the top) still gets the
   * "what was I asking?" anchor pinned at the top of the chat. The
   * client injects this into the message list if the prompt's `uuid`
   * isn't already present from the SSE replay.
   */
  lastUserPrompt?: {
    uuid: string;
    text: string;
    /** Epoch ms when the prompt was captured. */
    at?: number;
  };
};

/**
 * Cumulative cost/usage totals for a session — the payload of
 * `usage_snapshot` and the shape persisted in the `session_usage` table.
 * Mirrors the client's `SessionUsage` (see `lib/client/types.ts`, which
 * aliases this type).
 */
export type SessionUsageTotals = {
  totalCostUsd: number;
  numTurns: number;
  durationMs: number;
  durationApiMs: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadInputTokens: number;
  cacheCreationInputTokens: number;
  /** Merged per-model breakdown (SDK `ModelUsage` shape), if available. */
  modelUsage?: Record<string, unknown>;
};

/**
 * Authoritative cumulative session cost/usage, emitted by the server after
 * every SDK `result` message and re-echoed fresh to each new subscriber in
 * `subscribe()` (like `turn_status` / `mode_changed`).
 *
 * WHY THIS EXISTS: SDK `result` messages never reach the session JSONL and
 * the SDK's own running totals reset on every resume — so a client rebuilding
 * usage from the (tail-sliced) SSE replay always under-counted, and the /cost
 * dialog visibly reset whenever a session was rebuilt from disk. The server
 * now owns the accumulator (persisted in `session_usage`, see
 * `lib/server/session-usage-db.ts`); clients treat this snapshot as the
 * baseline and only layer live mid-turn estimates on top.
 *
 * A SNAPSHOT, not a log entry — excluded from the replay buffer in
 * `shouldBufferEvent` (a stale replayed snapshot would regress the tiles);
 * `subscribe()` re-emits the current totals per-subscriber instead.
 */
export type UsageSnapshotEvent = {
  type: "usage_snapshot";
  usage: SessionUsageTotals;
};

/**
 * One persisted subagent (Task) row, replayed inside `task_snapshot`. Mirrors
 * the client's `TaskInfo` plus the captured inner conversation. Carries
 * everything the live `task_started` / `task_progress` / `task_notification`
 * system events would have populated — those are transient SSE-only events
 * absent from the on-disk JSONL, so they vanish once a session is rebuilt
 * from disk. See `lib/server/db-migrations/007_session_tasks.sql`.
 */
/** SDK 0.3.257 `SDKMcpResourceLink` — a file an MCP tool result points to by reference. */
export type TaskResourceLink = {
  uri: string;
  name: string;
  title?: string;
  description?: string;
  mimeType?: string;
  size?: number;
};

/**
 * `task_notification.reason` — why a resumed process closed a task
 * (SDK 0.3.273 `worker_restart`, 0.3.337 `unfinished_at_resume`).
 */
export type TaskEndReason = "worker_restart" | "unfinished_at_resume";

/** Narrow an untrusted string (e.g. a SQLite column) to a known {@link TaskEndReason}. */
export function parseTaskEndReason(v: unknown): TaskEndReason | undefined {
  return v === "worker_restart" || v === "unfinished_at_resume" ? v : undefined;
}

export type TaskSnapshotEntry = {
  taskId: string;
  /** Parent Task tool_use block id — the client's JOIN key. */
  toolUseId?: string;
  subagentType?: string;
  description?: string;
  taskType?: string;
  workflowName?: string;
  status: string;
  /**
   * True if the parent launched this Task with `run_in_background: true`
   * (or the task was otherwise registered in the background from birth —
   * e.g. a resumed subagent, always backgrounded per the SDK). Backgrounded
   * tasks legitimately outlive a parent turn (their real completion rides
   * on a later `task_notification`), so the session's "is busy?" check must
   * exclude them — otherwise one fire-and-forget Task would pin the session
   * at `running` forever. Populated from `task_started.is_backgrounded`
   * (SDK 0.3.238) and kept current by any later `task_updated.patch.is_backgrounded`
   * (a foreground task moving to the background mid-run).
   */
  isBackgrounded?: boolean;
  /**
   * Nesting depth of a spawned subagent (`local_agent`) task: 1 for a
   * top-level spawn, N+1 when spawned from inside a depth-N agent. Absent
   * on non-agent tasks (bash/monitor/workflow) and on SDKs older than
   * 0.3.238. Populated from `task_started.spawn_depth`; the SDK never
   * revises it after the task starts. Drives the "L{n}" nesting badge in
   * `BackgroundTasksPanel` for depth ≥ 2.
   */
  spawnDepth?: number;
  /**
   * SDK 0.3.247 — true for housekeeping tasks the CLI does not surface as
   * user work (every `skip_transcript` task, plus auto-started live-update
   * watchers). Populated from `task_started.ambient` / `task_notification.ambient`
   * and kept current by `background_tasks_changed`, which re-fires (per its
   * updated JSDoc) whenever an entry's `ambient` flag flips. Unlike
   * `skip_transcript` (hide from the inline transcript), `ambient` means
   * "exclude from activity indicators" — the task still renders in the
   * Tasks/Running panel, it's just excluded from `hasActiveSubagents()` /
   * `countActiveBackgroundTasks()` and the Activity rail's attention count.
   */
  ambient?: boolean;
  totalTokens?: number;
  toolUses?: number;
  durationMs?: number;
  summary?: string;
  error?: string;
  /**
   * CC 2.1.284 — `task_notification.output_file`: the path the task's full
   * output was written to (a Monitor event's print, a background task's
   * stdout). Persisted so it survives a reload. Absent on older SDKs.
   */
  outputFile?: string;
  /**
   * SDK 0.3.257 — files an auto-backgrounded MCP tool call returned by
   * reference (the `resource_link` content blocks of its result), from
   * `task_notification.resource_links`. Absent when the task's result
   * carried no resource links (the common case) or on older SDKs.
   */
  resourceLinks?: TaskResourceLink[];
  /**
   * SDK 0.3.273 — machine-readable cause, set only when a resumed process
   * closed the task. `'worker_restart'`: the worker process restarted and the
   * resumed process found the task orphaned (always `status: 'stopped'`).
   * SDK 0.3.337 adds `'unfinished_at_resume'`: a resumed process found, in the
   * transcript, a task with no record of its end and closed it (`status`
   * 'stopped' or 'failed'). Absent on any other termination, and on older
   * SDKs. Populated from `task_notification.reason`.
   */
  reason?: TaskEndReason;
  /**
   * Raw subagent SDK messages (those tagged with `parent_tool_use_id`),
   * in arrival order. `at` is the server-stamped epoch ms for ordering.
   * `message` is the untouched SDK envelope so the client can rebuild
   * `DisplayMessage`s through the same path the live stream uses.
   */
  innerMessages: Array<{ at?: number; message: unknown }>;
};

/**
 * Replayed to every new SSE subscriber after `replay_done`, alongside
 * `session_snapshot`. Rehydrates subagent (Task) metadata and inner
 * conversations that only ever existed in the live SSE buffer. The client
 * fills these in idempotently — it skips any task/subagent already restored
 * from the buffer replay (a still-live session), so this only "wins" for
 * sessions rebuilt from disk where the transient data was lost.
 */
export type TaskSnapshotEvent = {
  type: "task_snapshot";
  tasks: TaskSnapshotEntry[];
};

/**
 * One-line "where were we?" summary, fired when the user returns to a session
 * after stepping away. Generated server-side via an ephemeral, no-tools query
 * over the last few transcript turns (see `lib/server/session-recap.ts`). The
 * client renders this as a slim banner above the composer with a
 * "(disable recaps in /config)" hint — mirrors the Claude Code TUI's away-summary
 * feature, which Claudius cannot inherit from the SDK directly (the SDK only
 * ships the on/off flag; recap rendering is TUI-side).
 *
 * Live-only on the wire: skipped in the SSE replay loop so a stale recap
 * doesn't re-pop on tab switch. The client also clears the banner the moment
 * the next user prompt fires, so a recap never sits stale against an active
 * conversation.
 *
 * Server-side multi-tab guard: `Session.requestRecap()` rate-limits firings
 * per-session so two tabs returning to focus simultaneously don't double-fire.
 */
export type SessionRecapEvent = {
  type: "session_recap";
  /** Model-generated recap text (≤ ~40 words, plain prose). */
  text: string;
  /** Server-stamped epoch ms when the recap was produced. */
  at: number;
  /**
   * How this recap fired. `away` = automatic on return-from-blur;
   * `manual` = explicit user request (e.g. `/recap` button). Clients can use
   * this for analytics or to tweak banner phrasing, but the default render is
   * identical for both.
   */
  origin: "away" | "manual";
};

/**
 * Recap generation was attempted but skipped or failed. Lets the client clear
 * any "loading" indicator and (for manual triggers) surface a one-line reason.
 * `disabled` / `running` / `draft` / `no_history` are intentional skips — these
 * mirror the TUI's `[awaySummary] skipped: …` debug paths. `rate_limited`
 * fires when another tab beat this one to it within the dedupe window.
 */
export type SessionRecapErrorEvent = {
  type: "session_recap_error";
  reason:
    | "disabled"
    | "running"
    | "draft"
    | "no_history"
    | "rate_limited"
    | "failed";
  /** Optional human-readable detail (only `failed` populates this today). */
  message?: string;
};

/**
 * Emitted once when the account-switcher's "auto-rotate on rate limit"
 * fires for this session — i.e. the active account hit its limit and
 * the global active-profile pointer was rotated to the next configured
 * account. Surfaces as an inline banner in chat so the user knows why
 * subsequent sessions start under a different credential. Does NOT
 * affect the current (rate-limited) session — the SDK reads env at
 * query() construction, so the rotation only takes effect on the next
 * new session.
 */
export type AccountAutoRotatedEvent = {
  type: "account_auto_rotated";
  fromLabel: string;
  toLabel: string;
};

/**
 * The main-thread agent for this session changed mid-session via
 * `applyFlagSettings({ agent })`. Broadcast optimistically from
 * `Session.setAgent()` — the SDK emits no dedicated event for this, so
 * we mirror the same pattern used for `model_changed` / `mode_changed`.
 *
 * `agent === null` means the session was reset to the default general-
 * purpose agent (same as not specifying `agent` at all in Options). The
 * StatusLine agent badge clears on null.
 *
 * Persisted: `Session.agent` is mutable (unlike `effort`/`ultracode`
 * which are session-scoped), so a reap→resume will start with the
 * switched agent rather than resetting to the workspace default.
 */
export type AgentChangedEvent = {
  type: "agent_changed";
  /** New main-thread agent name, or null to reset to the default agent. */
  agent: string | null;
};

/**
 * Metadata view of one queued user message. Broadcast inside `QueueUpdatedEvent`
 * so every connected tab can render the QueueIndicator strip without holding
 * its own copy of the queue. Crucially does NOT include the base64 `images`
 * blobs that may also be queued — those can be multi-MB and we'd be shipping
 * them on every reorder/edit. The composer only needs to know `hasImages` to
 * render the paperclip badge; the actual bytes never leave the server until
 * the message is drained into `sendInput()`.
 */
export type QueuedMessageMeta = {
  uuid: string;
  text: string;
  slash?: boolean;
  fromSuggestion?: boolean;
  fromGoal?: boolean;
  hasImages?: boolean;
  /** CC 2.1.352 — held by a Stop (CC 2.1.316): no drain sends it until the
   * user's next turn ends in success (or Send now). */
  heldByStop?: true;
  createdAtMs: number;
};

/**
 * Server-authoritative snapshot of this session's pending-message queue.
 * Emitted whenever the queue changes (enqueue / pop / remove / edit / reorder),
 * and re-emitted fresh on subscribe so a late-joining tab sees current state
 * without dependency on the replay buffer. Excluded from the replay buffer
 * itself — it's a snapshot, not an event log.
 */
export type QueueUpdatedEvent = {
  type: "queue:updated";
  sessionId: string;
  queue: QueuedMessageMeta[];
  /**
   * User sends still pending inside the **SDK's own** command queue, from
   * `queued_turn_count` on the result message (SDK 0.3.243). Distinct from
   * `queue` above, which is Claudius's DB-backed `queued_messages` table.
   *
   * The two are normally disjoint: in the default `queueDispatchMode: "wait"`
   * everything parks in our table and this stays 0. But under
   * `queueDispatchMode: "asap"` — and for every "Send now" click — we push
   * straight to the SDK's input pipe mid-turn (`Session.send`,
   * `sendQueuedNow`), so sends stack up on the SDK side where our table can't
   * see them and the strip would otherwise read empty while turns are
   * genuinely pending.
   *
   * `> 0` means at least one more turn (and result) follows without further
   * input, barring cancellation. Absent on surfaces without a command queue
   * and on fatal startup results; treat absent as "unknown", not zero.
   */
  sdkQueuedTurns?: number;
};

/**
 * One utilization window from the claude.ai plan rate-limit response.
 * `utilization` is 0-100 (percentage used), `resetsAt` is an ISO 8601 string.
 * Either field may be null when the backend cannot determine the value.
 */
export type PlanUsageWindow = {
  utilization: number | null;
  /**
   * SDK 0.3.335 — the same percentage to one decimal, for display only.
   * Absent/null when the server didn't send it. Reached-limit logic must keep
   * reading `utilization` (a blocked account can read just under 100 here).
   */
  utilizationPrecise?: number | null;
  resetsAt: string | null;
};

/**
 * Structured plan-level usage data fetched after each successful turn via
 * `Query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()`.
 *
 * `subscriptionType` is "pro" | "max" | "team" | "enterprise" | null (null
 * for API-key / Bedrock / Vertex sessions). `rateLimitsAvailable` is false
 * (and `rateLimits` null) for non-claude.ai sessions.
 *
 * EXPERIMENTAL: the underlying SDK API may change shape in any release.
 */
export type PlanUsageEvent = {
  type: "plan_usage";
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
   * overage-included-models allowlist (SDK 0.3.190). Additive — present only
   * when the server emits them. Each entry carries the server-supplied
   * `displayName` (e.g. "Fable") for labeling the usage bar in CostOverlay.
   */
  modelScoped?: Array<{ displayName: string; utilization: number | null; utilizationPrecise?: number | null; resetsAt: string | null }>;
  /**
   * CC parity 2.1.251: a dollar-denominated cap for sessions running behind
   * a Claude apps gateway with an org-configured spend limit (distinct from
   * Anthropic's own percentage rate-limit windows in `rateLimits` above, and
   * distinct from Claudius's own client-enforced `LimitsPanel` caps). A
   * sibling of `rateLimits`/`modelScoped` rather than nested inside
   * `rateLimits` — same reason `modelScoped` isn't nested there either: it
   * doesn't share the `{utilization, resetsAt}` window shape, so keeping it
   * separate avoids a special-case filter everywhere `rateLimits` is mapped
   * over as a homogeneous list of windows (see CostOverlay.tsx). Optional
   * because, as of the SDK version this repo currently builds against, the
   * upstream `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()`
   * response does not publish a `spend_limit` field yet (checked against the
   * latest published `@anthropic-ai/claude-agent-sdk` `.d.ts` at review
   * time) — the field names below are our best-effort guess at the eventual
   * shape, mirroring the sibling `extra_usage` object's
   * `{limit,used,utilization}` pattern. Renders only when present; absent is
   * the expected case today.
   */
  spendLimit?: {
    limitUsd: number | null;
    usedUsd: number | null;
    utilization: number | null;
    currency: string | null;
  } | null;
  /**
   * CC 2.1.236 — usage-credits ("extra usage") spend, from `get_usage`'s
   * `rate_limits.extra_usage`. Present for Team/Enterprise (and others) once
   * credits are enabled; `/usage` shows a spend row (capped at 0% before any
   * spend). Mirrors the SDK shape 1:1.
   */
  extraUsage?: {
    isEnabled: boolean;
    monthlyLimit: number | null;
    usedCredits: number | null;
    utilization: number | null;
    currency: string | null;
  } | null;
  /**
   * Epoch ms when this event's data was fetched (CC parity 2.1.208 — mirrors
   * the CLI's `/usage` "as of <time>" note shown when the usage endpoint is
   * rate-limited/unavailable). Stamped server-side on every *successful*
   * `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()` call, so
   * CostOverlay can render "as of <this time>" once `PlanUsageUnavailableEvent`
   * has flagged the data as stale (see that type for why staleness is an
   * explicit signal rather than inferred from elapsed time).
   */
  fetchedAt: number;
};

/**
 * Broadcast when the per-turn plan-usage fetch
 * (`usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()`) fails or the
 * experimental API is unavailable — CC parity 2.1.208. Carries no payload:
 * the client already holds the last-known `PlanUsageEvent` data and just
 * flags it stale, mirroring the CLI's `/usage` "last-known bars with an
 * 'as of' note ... when the usage endpoint is rate-limited" behavior.
 *
 * Deliberately NOT inferred from "how long since the last successful
 * `plan_usage` event" — Claude Code turns routinely run well past any
 * reasonable staleness threshold (multi-minute agentic turns are normal),
 * so a purely time-based heuristic would flag perfectly healthy long-running
 * turns as stale. An explicit per-attempt failure signal avoids that false
 * positive entirely: the note only appears when a fetch actually failed,
 * never merely because one hasn't happened recently.
 */
export type PlanUsageUnavailableEvent = {
  type: "plan_usage_unavailable";
};

/**
 * Broadcast whenever session holder changes — identifies which tab (by its
 * random `tabId`) currently holds the write lock. All connected clients
 * compare this against their own `tabId`; mismatches render read-only. Set to
 * `null` when no holder is registered (e.g. all tabs disconnected). Excluded
 * from the SSE replay buffer — the current holder is echoed fresh in
 * `Session.subscribe()` so every connecting client gets the live value.
 */
export type HolderChangedEvent = {
  type: "holder_changed";
  holderId: string | null;
};

/**
 * U23a — the Claudius process that owns a session (its lock file under
 * `~/.claude/.claudius/session-locks/`, see `lib/server/session-locks.ts`), as
 * the create route's 409 and the `claim_lost` event name it.
 */
export type SessionOwner = {
  pid: number;
  host: string;
  takenAt: number;
};

/**
 * U23a — another Claudius process took this session over (its "Take over"
 * rewrote the lock). This process has closed its CLI and dropped the session;
 * the tab shows the transcript read-only until the user takes it back.
 */
export type ClaimLostEvent = {
  type: "claim_lost";
  owner: SessionOwner;
};

export type ServerEvent =
  | {
      type: "sdk";
      message: SDKMessage;
      /**
       * Epoch ms when this SDK message was first observed. Stamped at the
       * server broadcast funnel so it survives the SSE replay buffer — every
       * subscriber (live, reload, tab-switch) sees the same value. Defaults to
       * `Date.now()` for live SDK iterator output and user-input echoes; the
       * disk-replay path (session resume) parses the SDK's native ISO
       * `timestamp` field when available so historical messages keep their
       * original time.
       */
      at?: number;
    }
  | PermissionRequestEvent
  | SessionReadyEvent
  | SessionAccountChangedEvent
  | SessionErrorEvent
  | ModeChangedEvent
  | EffortAppliedEvent
  | ModelChangedEvent
  | AdvisorDisabledOnModelChangeEvent
  | AgentChangedEvent
  | ReplayDoneEvent
  | TurnStatusEvent
  | SessionTitleEvent
  | GoalChangedEvent
  | FeedbackSurveyEvent
  | OpusOverloadNudgeEvent
  | LongContextCreditsNudgeEvent
  | AuthFailedNudgeEvent
  | McpNeedsAuthNoticeEvent
  | McpDisconnectedNoticeEvent
  | TokenExpiringNudgeEvent
  | TipsEvent
  | CwdChangedEvent
  | AskUserQuestionEvent
  | PromptSettledEvent
  | McpElicitationRequestEvent
  | PlanApprovalRequestEvent
  | SessionSnapshotEvent
  | UsageSnapshotEvent
  | TaskSnapshotEvent
  | TodosAutoClearedEvent
  | AccountAutoRotatedEvent
  | SessionRecapEvent
  | SessionRecapErrorEvent
  | QueueUpdatedEvent
  | PlanUsageEvent
  | PlanUsageUnavailableEvent
  | HolderChangedEvent
  | ClaimLostEvent
  | LoopWakeupsCancelledEvent;

/**
 * CC 2.1.346 — "Fixed Stop not ending a /loop that sets its own pace". The
 * user's Stop cancelled `count` pending self-paced `/loop` wake-ups
 * (`ScheduleWakeup`) inside the engine. Nothing in the SDK message stream
 * says so, so the client's loop reducer gets this instead and marks every
 * wake-up armed at or before `at` as cancelled (crons are untouched).
 * Buffered: a reload / second tab replays it after the wake-up's tool_use,
 * and the `at` bound keeps it from ending a newer wake-up.
 */
export type LoopWakeupsCancelledEvent = {
  type: "loop_wakeups_cancelled";
  at: number;
  count: number;
};

/**
 * One-shot notification that the SERVER auto-cleared the to-do snapshot —
 * either because every item finished (`reason: "completed"`) or because
 * the list went idle past the staleness threshold (`reason: "stale"`).
 *
 * NOT emitted for manual user-driven clears: when the user clicks Clear
 * they already know what they just did, so a toast would be noise. Manual
 * clears emit only the empty `session_snapshot` and rely on the banner
 * disappearing for feedback.
 *
 * The client renders a transient toast / inline banner that fades out
 * after a few seconds. State is not persisted across the SSE replay
 * buffer trim — late tabs that connect after the toast lifetime would
 * just paint the empty list (the snapshot is authoritative), so missing
 * this event is at worst "the user doesn't see the disappearance was
 * automatic," which is identical to today's behavior.
 *
 * `count` is the number of items dropped at clear time. Useful for the
 * UI string ("Cleared 6 completed todos" vs "Cleared 1 stale todo").
 */
export type TodosAutoClearedEvent = {
  type: "todos_auto_cleared";
  reason: "stale" | "completed";
  count: number;
};

export type PermissionDecision =
  | { kind: "allow_once" }
  | { kind: "allow_always_session" }
  | { kind: "allow_always_save"; destination: "userSettings" | "projectSettings" | "localSettings" }
  | { kind: "deny"; message?: string };

export type CreateSessionRequest = {
  cwd?: string;
  /**
   * Workspace the requesting chat is showing. Gives the session its cwd when
   * no `cwd` is sent and (for a resume) the session's own cwd can't be found,
   * ahead of the shared active-workspace cookie. Resolved against the
   * workspace store; an unknown id is ignored.
   */
  workspaceId?: string;
  model?: string;
  /**
   * Main-thread agent name (SDK Options.agent / `--agent`). Applies the named
   * agent's system prompt, tools, and model to the main conversation. The
   * agent must be defined (a file under .claude/agents or ~/.claude/agents).
   */
  agent?: string;
  /**
   * Hard spend cap (USD) for this session — SDK Options.maxBudgetUsd. The
   * query stops with an `error_max_budget_usd` result once exceeded.
   */
  maxBudgetUsd?: number;
  /** Soft token budget the model paces against — SDK Options.taskBudget.total. */
  taskBudgetTokens?: number;
  /** Hard cap on agentic turns — SDK Options.maxTurns. */
  maxTurns?: number;
  /** Fallback model id for this session — SDK Options.fallbackModel. */
  fallbackModel?: string;
  /** Run shell commands in a sandbox — SDK Options.sandbox.enabled. */
  sandboxEnabled?: boolean;
  /**
   * Skip filesystem isolation while keeping network egress control — SDK
   * Options.sandbox.filesystem.disabled. Only meaningful with sandboxEnabled.
   */
  sandboxFilesystemDisabled?: boolean;
  /**
   * CC 2.1.219 — sandbox network egress allow-list, forwarded as
   * SDK Options.sandbox.network.{allowedDomains,strictAllowlist}. Only
   * meaningful with sandboxEnabled; strictAllowlist makes allowedDomains
   * exhaustive (deny everything else).
   */
  sandboxNetworkAllowedDomains?: string[];
  sandboxNetworkStrictAllowlist?: boolean;
  /**
   * CC 2.1.341 — let sandboxed commands read saved logins (SSH keys, cloud
   * CLI credentials and similar), forwarded as
   * `Options.sandbox.credentials.preset: "none"`. Claude Code 2.1.341 stopped
   * letting sandboxed commands read them by default, which breaks git over
   * SSH and `aws`/`gcloud`/`az` inside the sandbox. Only meaningful with
   * `sandboxEnabled`; absent/false ⇒ the engine's default (hidden).
   */
  sandboxAllowSavedLogins?: boolean;
  /** SDK 0.3.346 — `Options.sandbox.allowNewRepositories` (macOS; only with `sandboxEnabled`). */
  sandboxAllowNewRepositories?: boolean;
  /** Enable the 1M-token context beta — SDK Options.betas (Sonnet 4/4.5). */
  enable1mContext?: boolean;
  /** Persist this session to disk — SDK Options.persistSession (false = ephemeral). */
  persistSession?: boolean;
  /** Extra absolute dirs the agent may access — SDK Options.additionalDirectories. */
  additionalDirectories?: string[];
  /** Extra text appended to the default system prompt — SDK Options.systemPrompt.append. */
  systemPromptAppend?: string;
  /** Custom plan-mode workflow body — SDK Options.planModeInstructions. */
  planModeInstructions?: string;
  permissionMode?: PermissionMode;
  /**
   * Restricted mode (Claude Code 2.1.248 `--restricted`). Blocks the
   * command/code-execution tools (Bash family) + WebFetch via
   * Options.disallowedTools and refuses `bypassPermissions`.
   */
  restrictedMode?: boolean;
  /** If set, resume an existing session by id. */
  resume?: string;
  /** When resuming, only replay messages up to and including this message uuid. */
  resumeSessionAt?: string;
  /**
   * U23a — "Take over": resume even though another Claudius process owns the
   * session, rewriting its lock. That process closes its CLI on its next
   * check. Without it, a resume of an owned session answers 409.
   */
  takeover?: boolean;
  /**
   * Seed the composer textarea with this text. Written to the per-session
   * prompt-draft row as part of session creation so the renderer's draft
   * GET reads it back authoritatively — no race against any in-memory
   * injection. Does NOT auto-send.
   *
   * Used by the Electron right-click "Start New Chat With Selection"
   * entry (electron/ipc/context-menu.ts). Trimmed to a defensive ceiling
   * by the server.
   */
  initialDraftText?: string;
};

export type AttachedImage = {
  /** base64 (no data: prefix). */
  data: string;
  /** e.g. "image/png" */
  mediaType: string;
  /**
   * Per-prompt ordinal that matches the `[Image #N]` token in the text. Required
   * for the server to interleave the right image at the right token position.
   */
  ordinal?: number;
};

export type SendInputRequest = {
  text: string;
  images?: AttachedImage[];
  /**
   * Client-minted uuid for this user message. Pinning it from the client lets
   * us:
   *   1. Broadcast the message into the session's SSE buffer with a stable id
   *      so other tabs (and reload-of-this-tab) see user history alongside
   *      assistant replies. The SDK doesn't echo user inputs back through its
   *      iterator, so without this the buffer would only ever contain
   *      assistant/result events.
   *   2. Forward the same id into the SDK's inputQueue, so the JSONL on disk
   *      uses it too — keeping `loadOlder`'s `?before=<uuid>` cursor in sync
   *      with the in-memory buffer.
   *   3. Dedupe against the optimistic local add (which already mints a uuid
   *      via crypto.randomUUID()) when the broadcast echoes back over SSE.
   */
  uuid?: string;
  /**
   * When true, `text` is a slash command meant for the SDK to interpret
   * (e.g. `/compact`, `/init`, `/recap`). The server still pushes it to
   * the SDK inputQueue verbatim, but skips the synthetic user-message
   * broadcast that would otherwise echo `/compact` into the chat as if
   * the user had said it. A small `slash_invoked` system event takes its
   * place so the chat doesn't go silent while the SDK runs the command.
   */
  slash?: boolean;
  /**
   * When true, this message originated from a clicked "Suggested follow-up"
   * chip (PromptSuggestions) rather than the user typing it. The server records
   * (session_id, uuid, text) in the `suggested_messages` table so the chat can
   * badge the bubble as auto-suggested — including after a reload, where the
   * message is replayed from the SDK JSONL with no in-memory provenance.
   */
  fromSuggestion?: boolean;
  /**
   * When true, this message was submitted as the session goal (the header goal
   * input or `/goal <text>`): it's sent as a normal prompt AND tracked as the
   * goal. The server records (session_id, uuid, text) in the `goal_messages`
   * table so the chat can badge the bubble as a goal — surviving reloads, where
   * the message is replayed from the SDK JSONL with no in-memory provenance.
   */
  fromGoal?: boolean;
  /**
   * When true, always enqueue this message instead of running it immediately,
   * even if the session is idle. Preserves the explicit `enqueue()` semantics
   * from the previous client-side queue (stage a message to send after the
   * current train of thought, without interrupting). When omitted/false the
   * server decides: idle + empty queue → run now; otherwise enqueue.
   */
  forceQueue?: boolean;
  /**
   * CC 2.1.280 — substrings of `text` the user pasted (>800 chars or >2 line
   * breaks) rather than typed. Forwarded to the SDK as
   * `SDKUserMessage.inline_pastes`; the paste text stays inline in `text` where
   * the user put it, and the CLI wraps each entry in `<pasted_content>` tags so
   * the model treats that span as not user-authored (prompt-injection
   * provenance).
   */
  inlinePastes?: string[];
};

/**
 * Response shape for `POST /api/sessions/[id]/input`. The server decides
 * whether the message ran immediately or got enqueued; the client uses
 * `queued` to reconcile any optimistic local state (e.g. roll back the
 * optimistic user bubble when the message actually landed in the queue
 * instead of starting a turn). `uuid` echoes the id used for the action —
 * either the client-supplied uuid or one the server minted.
 */
export type SendInputResponse = {
  ok: true;
  queued: boolean;
  uuid: string;
};

/**
 * Request shape for `POST /api/sessions/[id]/bash` — the `!` input-box bash
 * mode (Claude Code parity). The command runs on the session's persistent
 * bash (anchored at `session.cwd`) without invoking the model. The result
 * is echoed into the chat as a synthetic user-turn for the UI AND queued
 * onto the bash-block pending channel so the model sees it as committed
 * conversation context on the NEXT real user turn.
 *
 * `sudoPassword` is one-shot: it's piped to `sudo -S` via stdin and is
 * never logged, broadcast, persisted to the JSONL, or included in the
 * `<bash-input>` block the model receives. The route handler is the
 * trust boundary.
 */
export type SendBashRequest = {
  /** Raw shell command (no leading `!`). */
  command: string;
  /** Sent only when the command starts with `sudo`; never persisted. */
  sudoPassword?: string;
  /**
   * Client-minted uuid for the synthetic user-turn echo, mirroring the
   * SendInput pattern so reloads dedupe cleanly.
   */
  uuid?: string;
};

export type SendBashResponse = {
  ok: true;
  uuid: string;
  stdout: string;
  stderr: string;
  exitCode: number;
  truncated: boolean;
  timedOut: boolean;
};
