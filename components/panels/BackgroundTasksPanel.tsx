"use client";

import { useEffect, useState } from "react";
import { Activity, AlertTriangle, Bell, Bot, Brain, Check, CircleStop, Eraser, Loader2, MessageSquare, MinusCircle, PanelRightClose, PanelRightOpen, Plus, Terminal, WifiOff, Wrench } from "lucide-react";
import { useStreamDisconnected } from "@/lib/client/stream-status-context";
import { useActivityPanelCollapsed } from "@/lib/client/useActivityPanelCollapsed";
import { useNotificationsContext } from "@/components/notifications/NotificationsProvider";
import type { PermissionMode } from "@anthropic-ai/claude-agent-sdk";
import type {
  AgentTodo,
  BackgroundBash,
  PlanRateLimits,
  RecentEdit,
  ScheduledLoop,
  SessionUsage,
  TaskInfo,
  ToolHistoryEntry,
  ToolProgressInfo,
} from "@/lib/client/types";
import type { PermissionRequestEvent } from "@/lib/shared/events";
import { prettyModelName } from "@/lib/shared/advisor";
import {
  collectStoppableTaskIds,
  isActivityCountableTask,
  isBackgroundTaskLive,
  isSystemTask,
} from "@/lib/client/task-status";
import type { ContextSummary } from "@/lib/client/useContextWatcher";
import type { RateLimitInfo } from "@/lib/client/usage-windows";
import { isStaleWakeup } from "@/lib/shared/session-loops";
import { CostOverlay } from "@/components/overlays/CostOverlay";
import { NotificationsDrawer } from "@/components/nav/NotificationsDrawer";
import { CollapsibleSection } from "./widgets/CollapsibleSection";
import { SessionCard } from "./widgets/SessionCard";
import { ContextBar } from "./widgets/ContextBar";
import { PlanUsageCard } from "./widgets/PlanUsageCard";
import { TokenMeter } from "./widgets/TokenMeter";
import { PermissionPending } from "./widgets/PermissionPending";
import { TodoList } from "./widgets/TodoList";
import { AddTodosForm } from "./widgets/AddTodosForm";
import { BackgroundBashes } from "./widgets/BackgroundBashes";
import { ScheduledLoops } from "./widgets/ScheduledLoops";
import { RecentEdits } from "./widgets/RecentEdits";
import { cn } from "@/lib/utils/cn";
import { messageTaskMode, messageTaskTitle, openTaskInTranscript } from "@/lib/client/open-task";

type Props = {
  progress: Record<string, ToolProgressInfo>;
  tasks?: Record<string, TaskInfo>;
  /**
   * Authoritative set of live background-task ids from the SDK's
   * `background_tasks_changed` message (0.3.203), or `null` when no snapshot
   * has been received yet. Used purely as a liveness gate: a task the `tasks`
   * map still shows as `running` but this set no longer lists is stale (its
   * terminal `task_notification` was dropped) and is excluded from the running
   * derivations below. `null` disables the gate.
   */
  liveBackgroundTaskIds?: Set<string> | null;
  sessionId: string | null;
  model: string | null;
  /** Current reasoning effort, surfaced on the SessionCard as a pill. */
  effort: "low" | "medium" | "high" | "xhigh" | "max" | "auto";
  /** Effort the SDK actually applies (resolves "auto"); see ChatState.appliedEffort. */
  appliedEffort?: "low" | "medium" | "high" | "xhigh" | "max" | null;
  /** CC 2.1.312 — a mid-turn effort change hasn't reached a request yet; see ChatState.effortChangeWaits. */
  effortChangeWaits?: boolean;
  permissionMode: PermissionMode;
  cwd: string | null;
  usage: SessionUsage | null;
  /** Plan-level rate-limit utilization from the experimental SDK usage API. */
  planUsage?: PlanRateLimits | null;
  /**
   * Latest SDK `rate_limit_event` payload per limit type — the data behind the
   * chat's "You've used X% of your Weekly limit" pill. Merged with `planUsage`
   * in the rail's usage card (it's the only source of the hard-stop status).
   */
  rateLimitEvents?: readonly RateLimitInfo[];
  /** Account the session is billed to; forwarded to the cost overlay. */
  account?: { id: string; label: string; driftFromActive?: { id: string; label: string } } | null;
  accountsConfigured?: number;
  /** Fallback turn count from the transcript when usage is null (resumed sessions). */
  historicalTurnCount?: number;
  /** False while the session is still binding — combined with `pending`,
   *  drives the spinner in the Activity header. */
  ready?: boolean;
  pending: boolean;
  /**
   * Context usage for the active session, computed by the parent's single
   * `useContextWatcher`. Threaded down to `ContextBar` so it doesn't run a
   * second poller for the same session. Optional (defaults to null) so the dev
   * activity harness pages can mount the panel with mock data and no live poll.
   */
  ctxSummary?: ContextSummary | null;
  pendingPermission: PermissionRequestEvent | null;
  latestTodos: AgentTodo[];
  recentEdits: RecentEdit[];
  backgroundBashes: Record<string, BackgroundBash>;
  /**
   * Loops/wake-ups armed via CronCreate / ScheduleWakeup in this session.
   * Always populated (may be empty) — rendered when at least one active
   * entry exists. Cancellation happens through `onCancelScheduledLoop`,
   * which composes a user-side prompt asking the agent to call CronDelete.
   */
  scheduledLoops: Record<string, ScheduledLoop>;
  toolHistory: ToolHistoryEntry[];
  /** Open the live-tail viewer for this bash. */
  onOpenBash?: (b: BackgroundBash) => void;
  /**
   * CC 2.1.319 — "Earlier in this session" → Message: put a SendMessage
   * prompt for this finished subagent in the composer (not sent — the user
   * types the message). CC 2.1.345 — running subagents get it too (see
   * `messageTaskMode`). Omitting hides the Message buttons.
   */
  onMessageTask?: (task: TaskInfo) => void;
  /**
   * Open the full context-usage overlay. When provided, the compact
   * `ContextBar` summary becomes a clickable affordance. Optional — read-only
   * embeddings (e.g. the dev activity pages) leave it off.
   */
  onOpenContext?: () => void;
  /**
   * Ask the agent to cancel a scheduled loop. The handler should compose a
   * "Please cancel cron <id>" prompt and pipe it through useSession.send.
   * Omitting this hides the per-entry Cancel button.
   */
  onCancelScheduledLoop?: (loop: ScheduledLoop) => Promise<void> | void;
  /**
   * Ask the agent to append items to its TodoWrite list. The handler
   * should compose a prompt and pipe it through useSession.send (which
   * queues if a turn is in flight). Omitting this hides the `+` button.
   */
  onAddTodos?: (texts: string[]) => Promise<void> | void;
  /**
   * Durably clear the agent's TodoWrite snapshot — the rail counterpart
   * to the chat-level banner's Clear button. Hits the server endpoint so
   * the cleared state survives reload and server restart. Omitting hides
   * the eraser affordance.
   */
  onClearTodos?: () => Promise<void> | void;
  /**
   * Per-item mutation hook for the rail's `TodoList`. Wired through to
   * `useSession.updateTodoItem`. When provided, each rail row's status
   * icon becomes clickable (toggle complete ↔ pending) and a × on hover
   * deletes the item. The change is durable — persisted as a
   * `manualTodoOverrides` entry server-side so it survives reload. Omit
   * to render the rail list read-only.
   */
  onUpdateTodoItem?: (
    itemId: string,
    action: "complete" | "reopen" | "in_progress" | "delete",
  ) => void;
  /**
   * Switch the active model (the SDK's `setModel` control). Wired through
   * to `SessionCard` so the rail can offer a CLI-style `/model` picker.
   */
  onChangeModel?: (modelValue: string) => Promise<void> | void;
  /** Set reasoning effort. Same plumbing rationale as `onChangeModel`. */
  onChangeEffort?: (
    level: "low" | "medium" | "high" | "xhigh" | "max" | "auto",
  ) => Promise<void> | void;
  /** Whether ultracode (Dynamic Workflows) is on — shown as a SessionCard badge. */
  ultracode?: boolean;
  /** Toggle ultracode (Dynamic Workflows). Same plumbing rationale as `onChangeEffort`. */
  onChangeUltracode?: (enabled: boolean) => Promise<void> | void;
  /** Whether fast mode is on — shown as a SessionCard badge. */
  fastMode?: boolean;
  /** SDK-reported fast-mode state; drives the picker's per-row credits note
   *  when fast is on but the local toggle reset (e.g. after a reload). */
  fastModeState?: "off" | "cooldown" | "on" | null;
  /** Toggle fast mode. Same plumbing rationale as `onChangeUltracode`. */
  onChangeFast?: (enabled: boolean, model?: string) => Promise<void> | void;
  /** Per-session advisor model (the Claude Code "Advisor" picker). */
  advisorModel?: string | null;
  /** Pick the advisor model. Same plumbing rationale as `onChangeFast`. */
  onChangeAdvisorModel?: (model: string | null) => Promise<void> | void;
};

/**
 * Task types that represent *processes* rather than agentic work. These are
 * surfaced in the "Running" section (alongside background shells) and kept
 * OUT of "Tasks" so a backgrounded shell never double-shows. Mirrors the
 * SDK's BackgroundTaskSummary kinds: shell → local_bash, monitor →
 * local_monitor. Agentic kinds (local_agent / local_workflow) stay in "Tasks".
 */
const PROCESS_TASK_TYPES = new Set(["local_bash", "local_monitor"]);

/** Terminal statuses — used to drop a shell whose process has ended. */
const TERMINAL_STATUSES = new Set(["completed", "failed", "stopped", "killed"]);

/**
 * A subagent (`local_agent`) that has finished — the rows of "Earlier in this
 * session" (CC 2.1.319). Only subagents: they can be messaged (SendMessage
 * resumes one from its saved transcript); shells and workflows can't.
 */
function isFinishedSubagent(t: TaskInfo): boolean {
  return t.taskType === "local_agent" && TERMINAL_STATUSES.has(t.status);
}

const TASK_TONES: Record<string, string> = {
  pending: "border-[var(--border)] bg-[var(--panel-2)] text-[var(--muted)]",
  running: "border-sky-500/30 bg-sky-500/10 text-sky-200",
  completed: "border-emerald-500/30 bg-emerald-500/10 text-emerald-200",
  failed: "border-red-500/30 bg-red-500/10 text-red-200",
  killed: "border-red-500/30 bg-red-500/10 text-red-200",
  stopped: "border-amber-500/30 bg-amber-500/10 text-amber-200",
  // CC 2.1.271 — a usage-limit hold; amber like "stopped" but it auto-resumes.
  paused: "border-amber-500/30 bg-amber-500/10 text-amber-200",
};

/**
 * Short status label for a task row, with a `(restarted)` suffix when the
 * SDK reported `reason: "worker_restart"` (0.3.273) — a "stopped" task that
 * didn't stop because of the user or the agent, but because the worker
 * process itself restarted and found the task orphaned on resume. Worth
 * distinguishing from a normal stop so the user doesn't read it as
 * something they (or the agent) did.
 */
function taskStatusLabel(t: TaskInfo): string {
  if (t.reason === "worker_restart") return `${t.status} (restarted)`;
  // SDK 0.3.337 — closed on resume because the transcript had no record of its end.
  if (t.reason === "unfinished_at_resume") return `${t.status} (unfinished)`;
  return t.status;
}

/** Tooltip text explaining a `worker_restart` status, undefined otherwise. */
function taskStatusTitle(t: TaskInfo): string | undefined {
  if (t.reason === "worker_restart") {
    return "Stopped because the background worker process restarted and found this task orphaned — not a user or agent action.";
  }
  if (t.reason === "unfinished_at_resume") {
    return "Closed when the session resumed: the transcript had no record of this task ending, so it may have stopped earlier — not a user or agent action.";
  }
  return undefined;
}

/**
 * Row icon that reflects the task's *kind*, not a generic agent glyph: a
 * background shell gets a terminal, a monitor gets the activity pulse, and
 * agentic work (subagents / workflows) keeps the bot. Used anywhere a task
 * row renders (Tasks, Running, Recent) so a `local_bash` never looks like an
 * agent.
 */
function taskIcon(taskType?: string) {
  if (taskType === "local_bash") return Terminal;
  if (taskType === "local_monitor") return Activity;
  return Bot;
}

function fmtElapsed(s: number): string {
  if (s < 60) return `${s.toFixed(0)}s`;
  const m = Math.floor(s / 60);
  const r = Math.floor(s % 60);
  return `${m}m ${r}s`;
}

/**
 * Live wall-clock elapsed for a task row. While the task is running and we have
 * a client-stamped `startedAt`, this ticks every second (driven by the panel's
 * 1Hz `now`) — the visible "this is alive" signal a long-running, idle-turn
 * workflow otherwise lacks. Terminal/replayed tasks (no `startedAt`) fall back
 * to the SDK's `durationMs` snapshot. Returns null when neither is available.
 */
function taskElapsedSeconds(t: TaskInfo, now: number): number | null {
  if (t.startedAt && (t.status === "running" || t.status === "pending")) {
    return Math.max(0, (now - t.startedAt) / 1000);
  }
  if (t.durationMs != null) return t.durationMs / 1000;
  return null;
}

/** Trim the primary-arg subtitle to something that fits the activity rail. */
function compactArg(name: string, arg: string): string {
  // For file_path-shaped strings, show just the basename — the full path is in the title attr.
  if (name === "Edit" || name === "MultiEdit" || name === "Write" || name === "Read") {
    const base = arg.split("/").pop() ?? arg;
    return base || arg;
  }
  return arg;
}

export function BackgroundTasksPanel({
  progress,
  tasks = {},
  liveBackgroundTaskIds = null,
  sessionId,
  model,
  effort,
  appliedEffort,
  effortChangeWaits = false,
  permissionMode,
  cwd,
  usage,
  historicalTurnCount,
  ready = true,
  pending,
  ctxSummary = null,
  pendingPermission,
  latestTodos,
  recentEdits,
  backgroundBashes,
  scheduledLoops,
  toolHistory,
  onOpenBash,
  onMessageTask,
  onOpenContext,
  onCancelScheduledLoop,
  onAddTodos,
  onClearTodos,
  onUpdateTodoItem,
  onChangeModel,
  onChangeEffort,
  ultracode = false,
  onChangeUltracode,
  fastMode = false,
  fastModeState = null,
  onChangeFast,
  advisorModel = null,
  onChangeAdvisorModel,
  planUsage,
  rateLimitEvents,
  account,
  accountsConfigured,
}: Props) {
  const [showCost, setShowCost] = useState(false);
  const [addTodosOpen, setAddTodosOpen] = useState(false);
  // 1Hz tick so wake-up staleness (now > fireAt + grace) is recomputed
  // every second — drives both the chip's disappearance and the
  // attention counter dropping. Without this, a stale wake-up would
  // keep counting toward the rail header badge until the panel
  // re-rendered for another reason.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);

  const runningCount = toolHistory.filter((e) => !e.done).length;
  const visibleHistory = toolHistory.slice(0, 30);

  // Join key: a background shell shares its launching Bash `tool_use_id` with
  // the `tool_use_id` of its `local_bash` task. This map lets the Running
  // section resolve a shell's `taskId` (to stop it) and notice when its task
  // has gone terminal (to drop a stale "live" row).
  const taskByToolUseId = new Map<string, TaskInfo>();
  for (const t of Object.values(tasks)) {
    if (t.toolUseId) taskByToolUseId.set(t.toolUseId, t);
  }

  // Authoritative liveness gate (SDK `background_tasks_changed`, 0.3.203) —
  // drops stranded "running" rows the latest snapshot no longer lists. Pure +
  // unit-tested in lib/client/task-status.ts; see isBackgroundTaskLive for the
  // null-snapshot / non-running / self-correction semantics.
  const isLive = (t: TaskInfo) => isBackgroundTaskLive(t, liveBackgroundTaskIds);

  // "Tasks" = agentic work only (subagents + workflows). Process-like tasks
  // (shells / monitors) are partitioned out into "Running" below so nothing
  // double-shows.
  const subagents = Object.values(tasks)
    .filter(
      (t) =>
        // CC 2.1.271 — keep a usage-limit-paused workflow agent in the live
        // list (and Stop-all) instead of letting it vanish.
        (t.status === "running" || t.status === "pending" || t.status === "paused") &&
        !PROCESS_TASK_TYPES.has(t.taskType ?? "") &&
        // CC 2.1.285 — Claude Code's own housekeeping tasks fold under the
        // "System tasks" group below rather than listing each as its own row.
        !isSystemTask(t) &&
        isLive(t),
    )
    .sort((a, b) => (b.durationMs ?? 0) - (a.durationMs ?? 0));

  // CC 2.1.285 — Claude Code's own housekeeping tasks (`skip_transcript`),
  // folded under a single "System tasks" group so they don't clutter the
  // live Tasks list. Still live, still Stop-able from inside the group.
  const systemTasks = Object.values(tasks)
    .filter((t) => isSystemTask(t) && isLive(t))
    .sort((a, b) => (b.durationMs ?? 0) - (a.durationMs ?? 0));

  // Stop a single running task (B2.4). Self-contained fetch — the panel
  // already has `sessionId`, so we don't thread a callback through page.tsx.
  // Best-effort: a failure just leaves the task running (the row keeps its
  // status), which the SDK's own task_notification will eventually reconcile.
  const stopTask = (taskId: string) => {
    if (!sessionId) return;
    void fetch(`/api/sessions/${encodeURIComponent(sessionId)}/stop-task`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ taskId }),
    }).catch(() => {});
  };
  // CC 2.1.319 parity — "Added an 'Earlier in this session' row to /tasks
  // that lists finished subagents, so you can reopen one and message it even
  // after it leaves the list or you restart". Every finished subagent of this
  // session, uncapped (the task snapshot already survives a reload or server
  // restart via session-tasks-db), newest first; system tasks stay folded.
  const earlierSubagents = Object.values(tasks)
    .filter((t) => isFinishedSubagent(t) && !isSystemTask(t))
    .reverse();
  const recent = Object.values(tasks)
    .filter((t) => t.status !== "running" && t.status !== "pending" && t.status !== "paused")
    // Finished subagents live in "Earlier in this session" now.
    .filter((t) => !(isFinishedSubagent(t) && !isSystemTask(t)))
    .slice(-3)
    .reverse();
  // Live background shells. Beyond the explicit `killed` flag (set when the
  // agent calls KillBash), we also drop a shell whose matching `local_bash`
  // task has gone terminal — that catches a process that ended on its own so
  // the list doesn't show stale "live" rows. (A shell killed fully
  // out-of-band with no task event can still linger briefly — a known gap.)
  const runningBashes = Object.values(backgroundBashes).filter((b) => {
    if (b.killed) return false;
    const t = taskByToolUseId.get(b.toolUseId);
    return !(t && TERMINAL_STATUSES.has(t.status));
  });
  // Non-shell process work (monitors) + any process task we have no captured
  // shell entry for. De-duped against shells by tool_use_id so a tracked shell
  // never appears twice.
  const bashToolUseIds = new Set(Object.values(backgroundBashes).map((b) => b.toolUseId));
  const runningProcessTasks = Object.values(tasks).filter(
    (t) =>
      (t.status === "running" || t.status === "pending") &&
      PROCESS_TASK_TYPES.has(t.taskType ?? "") &&
      !(t.toolUseId && bashToolUseIds.has(t.toolUseId)) &&
      isLive(t),
  );
  // SDK 0.3.247: `ambient` housekeeping tasks (skip_transcript tasks, plus
  // auto-started live-update watchers) still get a row below — the SDK
  // deliberately distinguishes "exclude from activity indicators" (ambient)
  // from "hide from the transcript" (skip_transcript) — but they're dropped
  // from every *count*-shaped indicator (attention, the header's "N running"
  // cue) so housekeeping the user never asked for can't inflate them.
  const nonAmbientProcessTasks = runningProcessTasks.filter(isActivityCountableTask);
  const runningProcs = runningBashes.length + nonAmbientProcessTasks.length;

  // The set of task ids the Stop-all button fans stop-task out over — agentic
  // tasks + process tasks + resolvable background shells, deduped. See
  // collectStoppableTaskIds for why this is narrower than `attention` and why
  // shells without a resolved task are excluded (keeps the confirm count honest).
  const stoppableTaskIds = collectStoppableTaskIds(
    subagents,
    runningProcessTasks,
    runningBashes,
    taskByToolUseId,
  );

  // Stop everything stoppable at once (fan-out over `stoppableTaskIds`).
  // Confirm first, matching the closeAllTabs idiom (native confirm). Wording
  // says "tasks" not "everything" so it isn't misleading about scheduled
  // loops, which this can't cancel. Fire-and-forget like the per-item
  // stopTask — each fetch already swallows errors and the SDK's
  // task_notification reconciles row status.
  const stopAll = () => {
    if (!sessionId || stoppableTaskIds.size === 0) return;
    if (
      !confirm(
        `Stop all ${stoppableTaskIds.size} running task${stoppableTaskIds.size === 1 ? "" : "s"}?`,
      )
    )
      return;
    stoppableTaskIds.forEach((id) => stopTask(id));
  };
  // Show cancelled loops too so the user gets closure feedback — they fade
  // to the muted tone but stay in the list until the section is
  // re-rendered without them (next session reset). Only ACTIVE ones count
  // toward attention though.
  //
  // Stale wake-ups (fire moment + grace has passed without the agent
  // chaining a fresh wake-up) are dropped entirely — there's no useful
  // closure feedback for "the loop ended" beyond the chip disappearing,
  // and leaving them visible as "due now" forever was actively confusing
  // (the user-reported bug: an armed-1h-ago entry stuck at "due now").
  const allLoops = Object.values(scheduledLoops)
    .filter((l) => !isStaleWakeup(l, now))
    .sort((a, b) => b.startedAt - a.startedAt);
  const activeLoopCount = allLoops.filter((l) => !l.cancelled).length;

  // Counter math: things needing attention. Includes scheduled loops so
  // the rail header reflects "things that will keep running" — the
  // user's complaint was that schedules had no visible cue at all.
  // `nonAmbientSubagents` excludes SDK 0.3.247 `ambient` housekeeping tasks
  // from the count — see `nonAmbientProcessTasks` above for why they still
  // render as rows in `subagents` itself.
  const nonAmbientSubagents = subagents.filter(isActivityCountableTask);
  const attention =
    runningCount +
    nonAmbientSubagents.length +
    (pendingPermission ? 1 : 0) +
    runningProcs +
    activeLoopCount;

  // All background work surfaced as "running" in the header: shells + monitors
  // (PROCESS_TASK_TYPES) PLUS agentic tasks (subagents / workflows). The latter
  // were previously invisible at the header level — a backgrounded workflow
  // runs while the turn reads idle, so neither the spinner nor the "N running"
  // cue fired and the user had no signal it was alive ("I don't know what's
  // going on"). Counting subagents here is the always-visible fix.
  const runningBg = runningProcs + nonAmbientSubagents.length;

  // Reveal + scroll to a rail section (used by the header "running" cue). Force
  // the collapsible open by writing its persisted flag, then scroll — matches
  // CollapsibleSection's own storage protocol. Agentic work lives in "Tasks",
  // process work in "Running", so jump to whichever the cue represents.
  const reveal = (storageKey: string, anchorId: string) => {
    try {
      window.localStorage.setItem(`claudius.activity.${storageKey}.collapsed`, "0");
      window.dispatchEvent(new Event("claudius.activity.changed"));
    } catch {
      // ignore
    }
    document.getElementById(anchorId)?.scrollIntoView({ behavior: "smooth", block: "center" });
  };
  // Gated on `nonAmbientSubagents` (not the raw `subagents`, which can
  // include ambient-only rows) — `runningBg` is built from the same
  // ambient-filtered count, so a click on the "N running" cue must land on
  // whichever section actually contributes to that N.
  const revealBackground = () =>
    nonAmbientSubagents.length > 0
      ? reveal("tasks", "activity-tasks")
      : reveal("running", "activity-running");

  // "Busy" covers session boot, turn-in-flight, AND backgrounded work that
  // outlives the turn (workflows/agents/shells) — so the spinner keeps saying
  // "something is happening" even after the turn that launched it ends.
  const busy = !ready || pending || runningBg > 0;
  // CC 2.1.302 — while the session stream is reconnecting nothing about the
  // turn or its background work can arrive; say so instead of spinning.
  const disconnected = useStreamDisconnected();
  // Collapse to a slim stripe (persisted per browser; also toggled from
  // Settings → Layout). The stripe keeps the busy / attention / unread cues.
  const { collapsed, setCollapsed } = useActivityPanelCollapsed();
  const { totalUnread } = useNotificationsContext();

  if (collapsed) {
    return (
      <div
        data-pane-name="right-rail"
        data-testid="activity-panel-collapsed"
        className="flex h-full w-9 shrink-0 flex-col items-center border-l border-[var(--border)] bg-[var(--panel)]"
      >
        <button
          type="button"
          onClick={() => setCollapsed(false)}
          title="Show Activity panel"
          aria-label="Show Activity panel"
          data-testid="activity-panel-expand"
          className="flex h-9 w-full shrink-0 items-center justify-center border-b border-[var(--border)] text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
        >
          <PanelRightOpen className="h-3.5 w-3.5" />
        </button>
        {/* The whole stripe below the toggle is one big expand target, with
            the cues the full header would have shown stacked vertically. */}
        <button
          type="button"
          onClick={() => setCollapsed(false)}
          title={
            busy && disconnected
              ? "Activity — reconnecting…"
              : busy
                ? `Activity — ${!ready ? "starting…" : "working…"}`
                : "Activity"
          }
          aria-label="Show Activity panel"
          className="flex w-full flex-1 flex-col items-center gap-2 pt-2 text-[10px] text-[var(--muted)] hover:bg-[var(--panel-2)]/60"
        >
          <Activity className="h-3.5 w-3.5 text-[var(--accent)]" />
          {busy &&
            (disconnected ? (
              <WifiOff className="h-3 w-3 text-amber-300" aria-label="Reconnecting" />
            ) : (
              <Loader2
                className="h-3 w-3 animate-spin text-[var(--accent)]"
                aria-label={!ready ? "Starting session" : "Claude is working"}
              />
            ))}
          {attention > 0 && (
            <span
              data-testid="activity-panel-collapsed-attention"
              title={`${attention} item${attention === 1 ? "" : "s"} needing attention`}
              className="font-mono tabular-nums text-[var(--foreground)]"
            >
              {attention}
            </span>
          )}
          {totalUnread > 0 && (
            <span
              data-testid="activity-panel-collapsed-unread"
              title={`${totalUnread} unread notification${totalUnread === 1 ? "" : "s"}`}
              className="flex flex-col items-center gap-0.5"
            >
              <Bell className="h-3 w-3" />
              <span className="rounded-full bg-[var(--accent)]/85 px-1 py-px text-[9px] font-semibold leading-none tabular-nums text-[var(--background)]">
                {totalUnread > 99 ? "99+" : totalUnread}
              </span>
            </span>
          )}
        </button>
      </div>
    );
  }

  return (
    <div data-pane-name="right-rail" className="flex h-full w-64 shrink-0 flex-col border-l border-[var(--border)] bg-[var(--panel)] lg:w-72">
      <div className="sticky top-0 z-10 flex h-9 items-center gap-2 border-b border-[var(--border)] bg-[var(--panel)] px-3 text-xs">
        <Activity className="h-3.5 w-3.5 text-[var(--accent)]" />
        <span className="font-medium">Activity</span>
        {busy && disconnected ? (
          <span
            data-testid="activity-disconnected"
            className="flex items-center gap-1 text-[10px] font-medium text-amber-300"
            title="Lost the live connection to this session — reconnecting. What's shown here may be behind until it's back."
          >
            <WifiOff className="h-3 w-3" />
            Reconnecting…
          </span>
        ) : (
          <>
            {busy && (
              <Loader2
                className="h-3 w-3 animate-spin text-[var(--accent)]"
                aria-label={!ready ? "Starting session" : "Claude is working"}
              />
            )}
            {busy && (
              <span className="text-[10px] font-medium text-[var(--accent)]">
                {!ready ? "Starting…" : "Working…"}
              </span>
            )}
          </>
        )}
        {runningBg > 0 && (
          <button
            type="button"
            onClick={revealBackground}
            title={nonAmbientSubagents.length > 0 ? "Jump to running tasks" : "Jump to running processes"}
            aria-label={`${runningBg} background ${runningBg === 1 ? "task" : "tasks"} running — show them`}
            className="ml-auto flex items-center gap-1 rounded px-1 text-[10px] font-medium text-[var(--accent)] hover:bg-[var(--panel-2)]"
          >
            {nonAmbientSubagents.length > 0 ? <Bot className="h-3 w-3" /> : <Terminal className="h-3 w-3" />}
            {runningBg} running
          </button>
        )}
        {sessionId && stoppableTaskIds.size > 0 && (
          <button
            type="button"
            onClick={stopAll}
            title="Stop all running tasks"
            aria-label={`Stop all ${stoppableTaskIds.size} running task(s)`}
            data-testid="stop-all-tasks"
            className="shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-red-400"
          >
            <CircleStop className="h-3 w-3" />
          </button>
        )}
        <span className={cn("text-[var(--muted)]", runningBg > 0 ? "ml-1" : "ml-auto")}>
          {attention}
        </span>
        <button
          type="button"
          onClick={() => setCollapsed(true)}
          title="Hide Activity panel"
          aria-label="Hide Activity panel"
          data-testid="activity-panel-collapse"
          className="-mr-1 shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
        >
          <PanelRightClose className="h-3.5 w-3.5" />
        </button>
      </div>
      {/* Notifications inbox sits OUTSIDE the scroll container — the rail's
          `overflow-y-auto` would otherwise clip the popover horizontally and
          half of it would render behind the chat area (see screenshot
          regression). Kept above the scrollable model/session card so the
          bar stays pinned under the Activity header. */}
      {/* Plan usage — pinned with the notifications bar (outside the scroll
          container) so how much of the 5-hour / weekly limit is left stays in
          view however long the rail gets. Renders nothing without plan data. */}
      <PlanUsageCard
        className="mx-2 mt-2"
        planUsage={planUsage}
        rateLimitEvents={rateLimitEvents}
        model={model}
        effort={effort}
        onChangeModel={onChangeModel}
        onChangeEffort={onChangeEffort}
        onOpenDetails={usage ? () => setShowCost(true) : undefined}
      />
      <div data-pane-name="notifications" className="px-2 pt-2">
        <NotificationsDrawer />
      </div>
      <div className="flex-1 overflow-y-auto scroll-thin px-2 pb-2">
        {/* Always-on group */}
        <div data-pane-name="session-card">
        <SessionCard
          sessionId={sessionId}
          model={model}
          effort={effort}
          appliedEffort={appliedEffort}
          effortChangeWaits={effortChangeWaits}
          permissionMode={permissionMode}
          cwd={cwd}
          usage={usage}
          historicalTurnCount={historicalTurnCount}
          onOpenCost={() => setShowCost(true)}
          onChangeModel={onChangeModel}
          onChangeEffort={onChangeEffort}
          ultracode={ultracode}
          onChangeUltracode={onChangeUltracode}
          fastMode={fastMode}
          fastModeState={fastModeState}
          onChangeFast={onChangeFast}
          advisorModel={advisorModel}
          onChangeAdvisorModel={onChangeAdvisorModel}
        />
        </div>
        <div data-pane-name="context">
          <ContextBar summary={ctxSummary} onOpenContext={onOpenContext} />
        </div>
        <div data-pane-name="token-meter">
          <TokenMeter usage={usage} />
        </div>

        <div className="mb-3 border-t border-[var(--border)]/40" />

        {/* Active group — render only when there's something to show. */}
        <PermissionPending request={pendingPermission} />

        {(latestTodos.length > 0 || onAddTodos) && (
          <div data-pane-name="todos">
          <CollapsibleSection
            storageKey="todos"
            label="To-dos"
            badge={`(${latestTodos.length})`}
            action={
              onAddTodos || onClearTodos ? (
                <div className="flex items-center gap-0.5">
                  {/* Clear only shows when there's something to clear — an
                      empty list with just the "+ Add" affordance doesn't
                      need an eraser. Stays narrow + iconic to fit alongside +. */}
                  {onClearTodos && latestTodos.length > 0 && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        void onClearTodos();
                      }}
                      data-testid="todos-clear-button"
                      aria-label="Clear todos"
                      title="Clear this list — the agent will start fresh next time it tracks todos"
                      className="flex h-4 w-4 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
                    >
                      <Eraser className="h-3 w-3" />
                    </button>
                  )}
                  {onAddTodos && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        setAddTodosOpen((v) => !v);
                      }}
                      data-testid="todos-add-button"
                      aria-label="Add tasks"
                      title="Add tasks (asks the agent to update its todo list)"
                      className={cn(
                        "flex h-4 w-4 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]",
                        addTodosOpen && "bg-[var(--panel-2)] text-[var(--foreground)]",
                      )}
                    >
                      <Plus className="h-3 w-3" />
                    </button>
                  )}
                </div>
              ) : null
            }
          >
            {addTodosOpen && onAddTodos && (
              <AddTodosForm
                onSubmit={async (texts) => {
                  await onAddTodos(texts);
                  setAddTodosOpen(false);
                }}
                onCancel={() => setAddTodosOpen(false)}
              />
            )}
            {latestTodos.length > 0 ? (
              <TodoList todos={latestTodos} onUpdateItem={onUpdateTodoItem} />
            ) : !addTodosOpen ? (
              <div className="px-1 py-1 text-[10px] text-[var(--muted)]">
                No tasks yet. Click + to add.
              </div>
            ) : null}
          </CollapsibleSection>
          </div>
        )}

        {subagents.length > 0 && (
          <div data-pane-name="tasks">
          <CollapsibleSection storageKey="tasks" label="Tasks" badge={`(${subagents.length})`}>
            <ul id="activity-tasks" className="space-y-1">
              {subagents.map((t) => {
                const Icon = taskIcon(t.taskType);
                const elapsed = taskElapsedSeconds(t, now);
                const messageMode = messageTaskMode(t);
                const liveMessageMode =
                  messageMode === "running" || messageMode === "foreground" ? messageMode : null;
                return (
                <li
                  key={t.taskId}
                  className={cn(
                    "rounded-md border px-2 py-1.5",
                    TASK_TONES[t.status] ?? TASK_TONES.running,
                  )}
                >
                  <div className="flex items-center gap-1.5 text-xs">
                    <Icon className="h-3 w-3" />
                    <span className="truncate font-mono">{t.workflowName ?? t.taskType ?? "Task"}</span>
                    {/* Nesting depth (SDK 0.3.238, task_started.spawn_depth) — a
                        top-level spawn (depth 1) is the common case and stays
                        unbadged; depth ≥ 2 means this subagent was itself spawned
                        from inside another agent, which is worth flagging since
                        it's easy to lose track of in a flat task list. */}
                    {t.spawnDepth != null && t.spawnDepth >= 2 && (
                      <span
                        data-testid="task-nesting-badge"
                        title={`Nested subagent — spawned from inside a depth-${t.spawnDepth - 1} agent`}
                        className="shrink-0 rounded border border-current/30 px-1 text-[9px] font-medium opacity-80"
                      >
                        L{t.spawnDepth}
                      </span>
                    )}
                    <span
                      data-testid="task-status"
                      className="ml-auto text-[10px]"
                      title={taskStatusTitle(t)}
                    >
                      {taskStatusLabel(t)}
                    </span>
                    {/* CC 2.1.345 — "Added a message box to a running
                        subagent's panel": SendMessage reaches a live subagent
                        too, so a running/pending local_agent row gets the same
                        Message action as "Earlier in this session" (prefills
                        the composer). A backgrounded agent gets it at its next
                        step; a foreground one blocks Claude's turn, so the
                        tooltip points at Send now. Workflows / shells aren't
                        SendMessage targets. */}
                    {onMessageTask && liveMessageMode && (
                      <button
                        type="button"
                        data-testid="task-message"
                        onClick={() => onMessageTask(t)}
                        title={messageTaskTitle(liveMessageMode)}
                        aria-label="Message this subagent"
                        className="shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-[var(--foreground)]"
                      >
                        <MessageSquare className="h-3 w-3" />
                      </button>
                    )}
                    {sessionId && (
                      <button
                        onClick={() => stopTask(t.taskId)}
                        title="Stop this task"
                        aria-label="Stop this task"
                        className="shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-red-400"
                      >
                        <CircleStop className="h-3 w-3" />
                      </button>
                    )}
                  </div>
                  {t.description && (
                    <div className="mt-0.5 line-clamp-2 text-[10px] opacity-80">{t.description}</div>
                  )}
                  {/* AI-generated live progress summary (SDK
                      agentProgressSummaries). Refreshes roughly every 30s,
                      but not a heartbeat — a summary can wait up to 5 min on a
                      cold prompt cache (SDK 0.3.318); distinct from the static
                      `description`. */}
                  {t.summary && t.summary !== t.description && (
                    <div className="mt-0.5 line-clamp-2 text-[10px] italic opacity-70">
                      {t.summary}
                    </div>
                  )}
                  {/* CC 2.1.284 — the file holding what this task/Monitor
                      printed, instead of dropping its per-event output. */}
                  {t.outputFile && (
                    <div
                      data-testid="task-output-file"
                      title={t.outputFile}
                      className="mt-0.5 truncate font-mono text-[10px] opacity-60"
                    >
                      output: {t.outputFile}
                    </div>
                  )}
                  <div className="mt-1 flex flex-wrap gap-2 text-[10px] opacity-70">
                    {/* CC 2.1.243 — model the subagent ran on. */}
                    {t.model && <span>{prettyModelName(t.model)}</span>}
                    {t.totalTokens != null && <span>{t.totalTokens.toLocaleString()} tok</span>}
                    {t.toolUses != null && <span>{t.toolUses} tools</span>}
                    {/* Live ticking wall-clock while running (parity with the
                        background-shell box); the SDK `durationMs` snapshot is
                        the fallback for replayed/terminal rows. */}
                    {elapsed != null && <span className="tabular-nums">{fmtElapsed(elapsed)}</span>}
                    {t.lastToolName && <span>· {t.lastToolName}</span>}
                  </div>
                </li>
                );
              })}
            </ul>
          </CollapsibleSection>
          </div>
        )}

        {/* CC 2.1.285 — Claude Code's own housekeeping tasks, folded under one
            collapsed group so they don't clutter the live Tasks list. */}
        {systemTasks.length > 0 && (
          <div data-pane-name="system-tasks">
            <CollapsibleSection
              storageKey="system-tasks"
              label="System tasks"
              badge={`(${systemTasks.length})`}
            >
              <ul className="space-y-1">
                {systemTasks.map((t) => {
                  const Icon = taskIcon(t.taskType);
                  return (
                    <li
                      key={t.taskId}
                      data-testid="system-task-row"
                      className="flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 px-2 py-1 text-[10px] text-[var(--muted)]"
                    >
                      <Icon className="h-3 w-3 shrink-0" />
                      <span className="truncate font-mono">
                        {t.description ?? t.workflowName ?? t.taskType ?? "System task"}
                      </span>
                      <span className="ml-auto shrink-0">{taskStatusLabel(t)}</span>
                    </li>
                  );
                })}
              </ul>
            </CollapsibleSection>
          </div>
        )}

        <div data-pane-name="tools">
        <CollapsibleSection
          storageKey="tools"
          label="Tools"
          badge={
            toolHistory.length
              ? runningCount > 0
                ? `(${runningCount} running · ${toolHistory.length})`
                : `(${toolHistory.length})`
              : undefined
          }
        >
          {visibleHistory.length === 0 ? (
            <div className="px-2 py-3 text-center text-[10px] text-[var(--muted)]">
              No tools used yet.
            </div>
          ) : (
            <ul className="scroll-thin max-h-64 space-y-1 overflow-y-auto pr-1">
              {visibleHistory.map((e) => {
                const live = progress[e.toolUseId];
                // For finished entries we use the recorded duration; for live
                // ones we lean on tool_progress (which ticks server-side). If
                // neither is available (very brief tool, or progress events
                // not flowing), we show no time rather than a stale snapshot.
                const elapsedSeconds: number | null = e.done && e.endedAt
                  ? (e.endedAt - e.startedAt) / 1000
                  : live
                    ? live.elapsedSeconds
                    : null;
                // CC 2.1.296 — a call auto mode couldn't check never ran:
                // dim + neutral, not the red error treatment.
                const notRun = e.isError && e.notRun === true;
                const tone = notRun
                  ? "border-[var(--border)] bg-[var(--panel-2)]/40 opacity-60"
                  : e.isError
                    ? "border-red-500/30 bg-red-500/5"
                    : e.done
                      ? "border-[var(--border)] bg-[var(--panel-2)]/40"
                      : "border-sky-500/30 bg-sky-500/5";
                const StatusIcon = notRun ? MinusCircle : e.isError ? AlertTriangle : e.done ? Check : Loader2;
                const iconClass = notRun
                  ? "text-[var(--muted)]"
                  : e.isError
                    ? "text-red-400"
                    : e.done
                      ? "text-emerald-400"
                      : disconnected
                        ? "text-sky-400/50"
                        : "animate-spin text-sky-400";
                // Synthetic thinking rows have no `primaryArg` (no tool
                // input to summarize) and use the brain glyph rather than
                // the wrench — they're a phase of the model's turn, not a
                // tool invocation.
                const isThinking = e.kind === "thinking";
                const KindIcon = isThinking ? Brain : Wrench;
                const arg = !isThinking && e.primaryArg
                  ? compactArg(e.toolName, e.primaryArg)
                  : undefined;
                return (
                  <li
                    key={e.toolUseId}
                    className={cn("rounded-md border px-2 py-1.5", tone)}
                    title={
                      isThinking
                        ? undefined
                        : notRun
                          ? `${e.rejected ? "Not run · rejected" : "Not run — auto mode's check had no usable answer"}${e.primaryArg ? ` · ${e.primaryArg}` : ""}`
                          : live?.description && !e.done
                          ? `${live.description}${e.primaryArg ? ` · ${e.primaryArg}` : ""}`
                          : e.primaryArg
                    }
                    data-not-run={notRun ? "1" : undefined}
                  >
                    <div className="flex items-center gap-1.5 text-xs">
                      <StatusIcon className={cn("h-3 w-3 shrink-0", iconClass)} />
                      <KindIcon className="h-3 w-3 shrink-0 text-[var(--muted)] opacity-70" />
                      <span className="truncate font-mono">{e.toolName}</span>
                      {isThinking && !e.done && e.estimatedThinkingTokens != null && (
                        <span className="shrink-0 text-[10px] text-sky-400/70" title="Estimated thinking tokens (approximate)">
                          ~{e.estimatedThinkingTokens >= 1000
                            ? `${(e.estimatedThinkingTokens / 1000).toFixed(1)}k`
                            : e.estimatedThinkingTokens} tok
                        </span>
                      )}
                      {elapsedSeconds != null && (
                        <span className="ml-auto shrink-0 text-[10px] text-[var(--muted)]">
                          {fmtElapsed(elapsedSeconds)}
                        </span>
                      )}
                    </div>
                    {arg && (
                      <div className="mt-0.5 truncate font-mono text-[10px] text-[var(--muted)]">
                        {arg}
                      </div>
                    )}
                    {e.parentToolUseId && (
                      <div className="mt-0.5 text-[10px] text-[var(--muted)] opacity-60">
                        via subagent {e.parentToolUseId.slice(0, 8)}…
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </CollapsibleSection>
        </div>

        {allLoops.length > 0 && (
          <CollapsibleSection
            storageKey="loops"
            label="Scheduled loops"
            badge={
              activeLoopCount > 0
                ? `(${activeLoopCount}${
                    allLoops.length > activeLoopCount
                      ? ` · ${allLoops.length - activeLoopCount} cancelled`
                      : ""
                  })`
                : `(${allLoops.length})`
            }
          >
            <ScheduledLoops items={allLoops} onCancel={onCancelScheduledLoop} />
          </CollapsibleSection>
        )}

        {runningProcs > 0 && (
          <CollapsibleSection storageKey="running" label="Running" badge={`(${runningProcs})`}>
            <div id="activity-running" className="space-y-1">
              <BackgroundBashes
                items={runningBashes}
                onPick={onOpenBash}
                getStopTaskId={(b) => taskByToolUseId.get(b.toolUseId)?.taskId}
                onStop={(taskId) => stopTask(taskId)}
              />
              {runningProcessTasks.length > 0 && (
                <ul className="space-y-1">
                  {runningProcessTasks.map((t) => (
                    <li
                      key={t.taskId}
                      className={cn(
                        "rounded-md border px-2 py-1.5",
                        TASK_TONES[t.status] ?? TASK_TONES.running,
                      )}
                    >
                      <div className="flex items-center gap-1.5 text-xs">
                        <Activity className="h-3 w-3 shrink-0" />
                        <span className="truncate font-mono">
                          {t.workflowName ?? t.taskType ?? "Process"}
                        </span>
                        <span
                          data-testid="task-status"
                          className="ml-auto text-[10px]"
                          title={taskStatusTitle(t)}
                        >
                          {taskStatusLabel(t)}
                        </span>
                        {sessionId && (
                          <button
                            onClick={() => stopTask(t.taskId)}
                            title="Stop this process"
                            aria-label="Stop this process"
                            className="shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-red-400"
                          >
                            <CircleStop className="h-3 w-3" />
                          </button>
                        )}
                      </div>
                      {t.description && (
                        <div className="mt-0.5 line-clamp-2 text-[10px] opacity-80">
                          {t.description}
                        </div>
                      )}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </CollapsibleSection>
        )}

        {/* History group */}
        {(recentEdits.length > 0 || recent.length > 0 || earlierSubagents.length > 0) && (
          <div className="mb-3 border-t border-[var(--border)]/40" />
        )}

        {earlierSubagents.length > 0 && (
          <div data-pane-name="earlier-subagents" data-testid="earlier-subagents">
          <CollapsibleSection
            storageKey="earlier"
            label="Earlier in this session"
            badge={earlierSubagents.length}
          >
            <ul className="space-y-1">
              {earlierSubagents.map((t) => (
                <li
                  key={t.taskId}
                  data-testid="earlier-subagent-row"
                  data-task-id={t.taskId}
                  className={cn("rounded-md border px-2 py-1 text-[10px]", TASK_TONES[t.status])}
                >
                  <div className="flex items-center gap-1.5">
                    <Bot className="h-3 w-3 shrink-0" />
                    <span className="min-w-0 truncate font-mono" title={t.description}>
                      {t.description}
                    </span>
                    <span data-testid="task-status" className="ml-auto shrink-0" title={taskStatusTitle(t)}>
                      {taskStatusLabel(t)}
                    </span>
                  </div>
                  <div className="mt-1 flex items-center gap-1">
                    {t.toolUseId && (
                      <button
                        type="button"
                        data-testid="earlier-subagent-open"
                        onClick={() => openTaskInTranscript(t.toolUseId as string)}
                        className="rounded border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 text-[10px] text-[var(--muted)] hover:text-[var(--foreground)]"
                        title="Show this subagent's run in the conversation"
                      >
                        Open
                      </button>
                    )}
                    {onMessageTask && messageTaskMode(t) === "finished" && (
                      <button
                        type="button"
                        data-testid="earlier-subagent-message"
                        onClick={() => onMessageTask(t)}
                        className="rounded border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 text-[10px] text-[var(--muted)] hover:text-[var(--foreground)]"
                        title={messageTaskTitle("finished")}
                      >
                        Message
                      </button>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          </CollapsibleSection>
          </div>
        )}

        {recentEdits.length > 0 && (
          <div data-pane-name="recent-edits">
          <CollapsibleSection storageKey="edits" label="Recent edits">
            <RecentEdits items={recentEdits} />
          </CollapsibleSection>
          </div>
        )}

        {recent.length > 0 && (
          <div data-pane-name="recent">
          <CollapsibleSection storageKey="recent" label="Recent">
            <ul className="space-y-1">
              {recent.map((t) => {
                const Icon = taskIcon(t.taskType);
                return (
                <li
                  key={t.taskId}
                  className={cn("rounded-md border px-2 py-1 text-[10px]", TASK_TONES[t.status])}
                >
                  <div className="flex items-center gap-1.5">
                    <Icon className="h-3 w-3" />
                    <span className="truncate font-mono">{t.description}</span>
                    <span data-testid="task-status" className="ml-auto" title={taskStatusTitle(t)}>
                      {taskStatusLabel(t)}
                    </span>
                  </div>
                </li>
                );
              })}
            </ul>
          </CollapsibleSection>
          </div>
        )}
      </div>

      {showCost && usage && (
        <CostOverlay
          usage={usage}
          model={model}
          planUsage={planUsage}
          account={account}
          accountsConfigured={accountsConfigured}
          sessionId={sessionId}
          onClose={() => setShowCost(false)}
        />
      )}
    </div>
  );
}
