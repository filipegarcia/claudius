"use client";

import { memo, useEffect, useRef, useState } from "react";
import { OPEN_TASK_EVENT, type OpenTaskDetail } from "@/lib/client/open-task";
import { Bot, ChevronDown, ChevronRight, AlertCircle, CheckCircle2, WifiOff } from "lucide-react";
import { cn } from "@/lib/utils/cn";
import type { DisplayBlock, DisplayMessage, TaskInfo, ToolProgressInfo } from "@/lib/client/types";
import { findSubagentRetry } from "@/lib/client/task-status";
import { settledToolReason, type SettledToolReason } from "@/lib/client/subagent-tool-status";
import { useStreamDisconnected } from "@/lib/client/stream-status-context";
import { prettyModelName } from "@/lib/shared/advisor";
import { parseSubagentHandBack } from "@/lib/shared/subagent-handback";
import { Markdown } from "./Markdown";
import { ThinkingBlock } from "./ThinkingBlock";
import { ToolCall } from "./ToolCall";
import { MessageRowErrorBoundary } from "./MessageRowErrorBoundary";

type Props = {
  toolUseId: string;
  input: Record<string, unknown>;
  result?: { content: string; isError?: boolean };
  task?: TaskInfo;
  /** Subagent messages routed to this Task. */
  innerMessages: DisplayMessage[];
  /**
   * Initial expand state, driven by the chat verbose level — `ultra-verbose`
   * passes `true` so the subagent transcript is visible inline. Re-applied
   * when the level flips; manual toggles in between are preserved.
   */
  defaultOpen?: boolean;
  /**
   * Live `tool_progress` state, keyed by tool_use_id — same map
   * `BackgroundTasksPanel` uses for the top-level Tools rail. Used here to
   * find a `subagent_retry` (SDK 0.3.214) belonging to one of THIS Task's
   * inner tool calls: `tool_progress.parent_tool_use_id` is the subagent's
   * *own* tool_use, not this outer Task/Agent tool_use, so we scan for any
   * entry whose `parentToolUseId` matches this block's `toolUseId`.
   */
  progress?: Record<string, ToolProgressInfo>;
};

// Tinted chip styles per status — icon + label live in a single pill so the
// state reads as one unit, distinct from the numeric metrics beside it.
const STATUS_CHIP: Record<string, string> = {
  pending: "border-[var(--border)] bg-[var(--panel-2)] text-[var(--muted)]",
  running: "border-sky-400/30 bg-sky-400/10 text-sky-300",
  completed: "border-emerald-400/30 bg-emerald-400/10 text-emerald-300",
  failed: "border-red-400/30 bg-red-400/10 text-red-300",
  killed: "border-red-400/30 bg-red-400/10 text-red-300",
  stopped: "border-amber-400/30 bg-amber-400/10 text-amber-300",
};

/** "1m 23s" / "45s" / "1h 2m" — compact elapsed-time label for the header. */
function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const totalMin = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  if (totalMin < 60) return `${totalMin}m ${sec}s`;
  const hours = Math.floor(totalMin / 60);
  const min = totalMin % 60;
  return `${hours}h ${min}m`;
}

export function TaskBlock({
  toolUseId,
  input,
  result,
  task,
  innerMessages,
  defaultOpen = false,
  progress,
}: Props) {
  // Collapsed by default — multiple parallel Task blocks otherwise flood the
  // transcript. Click the header to expand the subagent's inner messages.
  // `ultra-verbose` passes defaultOpen so they start expanded.
  const [open, setOpen] = useState(defaultOpen);
  const [prevDefaultOpen, setPrevDefaultOpen] = useState(defaultOpen);
  if (prevDefaultOpen !== defaultOpen) {
    setPrevDefaultOpen(defaultOpen);
    setOpen(defaultOpen);
  }
  // CC 2.1.280 / 2.1.319 — the report as the user should read it: no frame,
  // no agentId/usage trailer, canned provenance notes split out.
  const handBack = result ? parseSubagentHandBack(result.content) : null;
  // CC 2.1.319 — the rail's "Earlier in this session" → Open expands this
  // block and scrolls it into view.
  const rootRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    function onOpen(e: Event) {
      const detail = (e as CustomEvent<OpenTaskDetail>).detail;
      if (!detail || detail.toolUseId !== toolUseId) return;
      setOpen(true);
      rootRef.current?.scrollIntoView({ behavior: "smooth", block: "center" });
    }
    window.addEventListener(OPEN_TASK_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_TASK_EVENT, onOpen);
  }, [toolUseId]);
  const subagentName = (input as { subagent_type?: string; agent?: string }).subagent_type ?? (input as { agent?: string }).agent ?? "Task";
  // Title is the spawn *intent* (the Task tool's static `description` — the
  // "why"), with live progress shown as a trailing detail only when it diverges.
  // Previously live progress overwrote the intent, so parallel agents all read
  // "Reading <file>" and were indistinguishable by purpose. Fall back to live
  // progress when no static intent was supplied (older/recovered rows).
  const intent = (input as { description?: string }).description ?? "";
  const liveActivity = task?.description ?? "";
  const title = intent || liveActivity;
  const activity = intent && liveActivity && liveActivity !== intent ? liveActivity : "";
  const prompt = (input as { prompt?: string }).prompt ?? "";
  const status = task?.status ?? (result ? (result.isError ? "failed" : "completed") : "running");
  // SDK 0.3.214 — see `findSubagentRetry` for why this can't be a direct
  // `progress[toolUseId]` lookup.
  const retrying = findSubagentRetry(toolUseId, status, progress);
  // CC 2.1.302 — "a subagent's pane spinning forever … after your computer
  // goes offline; it now says Remote Control is disconnected". While the
  // session stream is reconnecting nothing about this subagent can arrive, so
  // a running card stops pulsing and says it's disconnected instead.
  const streamDisconnected = useStreamDisconnected();
  const disconnected = streamDisconnected && status === "running";
  // CC 2.1.326 — once this subagent has stopped or failed, an inner
  // tool call still without a result can never complete.
  // Only from a live task status: the result-only fallback above can't tell
  // a failed agent from one whose inner results weren't captured.
  const settledReason = settledToolReason(task?.status);

  // The numeric metrics render as a single "·"-joined run with tabular figures
  // so the digits don't jitter as they tick up during streaming. Each part is
  // omitted until the data exists.
  const stats: string[] = [];
  // CC 2.1.243 — the model this subagent ran on.
  if (task?.model) stats.push(prettyModelName(task.model));
  // CC 2.1.292 — the Agent tool's `effort` input: the effort level the user
  // asked this subagent to run at. Absent means its usual effort. SDK 0.3.302:
  // `effort` is ignored for `subagent_type: "fork"` (a fork runs at the parent's
  // own effort), so don't advertise a level that never applied.
  const effort = (input as { effort?: unknown }).effort;
  if (typeof effort === "string" && effort && subagentName !== "fork") stats.push(`${effort} effort`);
  if (task?.totalTokens != null) stats.push(`${task.totalTokens.toLocaleString()} tok`);
  if (task?.toolUses != null && task.toolUses > 0) stats.push(`${task.toolUses} tools`);
  if (task?.durationMs != null) stats.push(formatDuration(task.durationMs));

  return (
    <div
      ref={rootRef}
      data-testid="task-block"
      data-tool-use-id={toolUseId}
      data-task-status={status}
      data-stream-disconnected={disconnected ? "1" : undefined}
      data-open={open ? "1" : "0"}
      className="my-2 rounded-lg border border-[var(--accent)]/30 bg-[var(--accent)]/5"
    >
      <button
        onClick={() => setOpen((o) => !o)}
        className="flex w-full min-w-0 items-center gap-2 px-3 py-1.5 text-left text-xs hover:bg-[var(--panel-2)]/40"
      >
        {open ? (
          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--muted)]" />
        ) : (
          <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--muted)]" />
        )}
        <Bot className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
        {/* The agent-type pill is the title — the Bot icon already signals
            "subagent", so a separate "Task" label would be redundant noise. */}
        {/* `min-w-0 shrink truncate` (the form WorkflowBlock and
            ProposeGoalBlock already use) rather than `shrink-0`: the pill is
            `whitespace-nowrap`, so wrapping can't save it, and a long custom
            agent name under `shrink-0` can never yield — it pushes the row
            past the reading column and scrolls the whole transcript
            sideways. */}
        <span className="min-w-0 shrink truncate whitespace-nowrap rounded-md border border-[var(--accent)]/30 bg-[var(--accent)]/10 px-1.5 py-0.5 font-mono text-[10px] text-[var(--accent)]">
          {subagentName}
        </span>
        {title && (
          <span className="min-w-0 flex-1 truncate text-[var(--muted)]">
            — {title}
            {activity && <span className="text-[var(--muted)]/60"> · {activity}</span>}
          </span>
        )}
        {/* Trailing cluster never wraps: status chip + numeric metrics stay on
            one line; the description above truncates to yield space instead. */}
        <span className="ml-auto flex shrink-0 items-center gap-2 whitespace-nowrap">
          {/* SDK 0.3.214 — this subagent's current tool call is waiting out
              an API rate-limit retry. Self-clearing: a later `tool_progress`
              frame without `subagent_retry` drops it automatically. */}
          {retrying && !disconnected && (
            <span
              data-testid="subagent-retry-badge"
              className="inline-flex items-center gap-1 rounded-md border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] text-amber-300"
              title={`Waiting out an API rate-limit retry (attempt ${retrying.attempt}/${retrying.maxRetries})`}
            >
              retrying {retrying.attempt}/{retrying.maxRetries}
            </span>
          )}
          {disconnected && (
            <span
              data-testid="subagent-disconnected-badge"
              className="inline-flex items-center gap-1 rounded-md border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] text-amber-300"
              title="Lost the live connection to this session — reconnecting. This subagent's progress will show again once the connection is back."
            >
              <WifiOff className="h-3 w-3" />
              disconnected
            </span>
          )}
          <span
            className={cn(
              "inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-medium capitalize",
              STATUS_CHIP[status] ?? STATUS_CHIP.pending,
              disconnected && "opacity-60",
            )}
          >
            {status === "running" && !disconnected && (
              <span className="inline-block h-1.5 w-1.5 animate-pulse rounded-full bg-current" />
            )}
            {status === "completed" && <CheckCircle2 className="h-3 w-3" />}
            {(status === "failed" || status === "killed") && <AlertCircle className="h-3 w-3" />}
            {status}
          </span>
          {stats.length > 0 && (
            <span className="hidden tabular-nums text-[10px] text-[var(--muted)] sm:inline">
              {stats.join(" · ")}
            </span>
          )}
        </span>
      </button>
      {open && (
        <div className="border-t border-[var(--accent)]/20 px-3 py-2">
          {prompt && (
            <details className="mb-2">
              <summary className="cursor-pointer text-[10px] uppercase tracking-wide text-[var(--muted)]">
                Spawn prompt
              </summary>
              <pre className="mt-1 max-h-40 overflow-auto rounded bg-[var(--panel-2)] p-2 font-mono text-[11px] whitespace-pre-wrap scroll-thin">
                {prompt}
              </pre>
            </details>
          )}
          {task?.error && (
            <div className="mb-2 rounded-md border border-red-500/30 bg-red-500/10 px-2 py-1 text-[11px] text-red-300">
              {task.error}
            </div>
          )}
          {innerMessages.length === 0 ? (
            <div className="text-[11px] italic text-[var(--muted)]">
              {disconnected
                ? "Disconnected — reconnecting…"
                : status === "running"
                  ? "Subagent working…"
                  : "No subagent messages captured."}
            </div>
          ) : (
            <div className="space-y-2">
              {/* CC 2.1.334 parity — one subagent message that can't render
                  shows a placeholder instead of taking down the card. */}
              {innerMessages.map((m) => (
                <MessageRowErrorBoundary key={m.uuid} message={m}>
                  <SubMessage message={m} settledReason={settledReason} />
                </MessageRowErrorBoundary>
              ))}
            </div>
          )}
          {result && handBack && (
            <details className="mt-2" data-testid="task-returned-to-parent">
              <summary className="cursor-pointer text-[10px] uppercase tracking-wide text-[var(--muted)]">
                Returned to parent
              </summary>
              <pre
                className={cn(
                  "mt-1 max-h-72 overflow-auto rounded bg-[var(--panel-2)] p-2 font-mono text-[11px] whitespace-pre-wrap scroll-thin",
                  result.isError && "text-red-300",
                )}
              >
                {handBack.text}
              </pre>
              {/* CC 2.1.319 — the harness's canned provenance notes, shown
                  muted instead of as raw `<…/>` marker tags in the report. */}
              {handBack.provenance.map((note) => (
                <p
                  key={note}
                  data-testid="task-handback-provenance"
                  className="mt-1 text-[10px] italic text-[var(--muted)]"
                >
                  {note}
                </p>
              ))}
            </details>
          )}
          {process.env.NODE_ENV === "development" && (
            <div className="mt-1 text-[10px] font-mono text-[var(--muted)]/60">tool_use_id={toolUseId}</div>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * CC 2.1.301 — "a long-running subagent's progress trail now updates
 * incrementally instead of being reprocessed in full on every render". The
 * subagent upsert (`use-session.ts`) replaces only the message a delta
 * touched, and a tool_result replaces only the message holding that tool_use
 * (`applyToolResultToList`); every other entry keeps its object identity, so
 * memoizing on the `message` reference means only the changed message
 * re-renders; the rest of the trail (and its Markdown) is skipped.
 */
const SubMessage = memo(function SubMessage({
  message,
  settledReason,
}: {
  message: DisplayMessage;
  /** CC 2.1.326 — the owning subagent's settled state; see `settledToolReason`. */
  settledReason: SettledToolReason | null;
}) {
  if (message.role === "user") {
    const text = message.blocks.map((b) => (b.kind === "text" ? b.text : "")).join("");
    return (
      <div className="rounded-md bg-[var(--panel-2)]/60 px-2 py-1 text-[11px]">
        <div className="mb-0.5 text-[10px] uppercase tracking-wide text-[var(--muted)]">→ subagent</div>
        <div className="whitespace-pre-wrap font-mono">{text}</div>
      </div>
    );
  }
  return (
    <div className="rounded-md bg-[var(--panel)]/40 px-2 py-1 text-[11px]">
      <div className="mb-0.5 flex items-center gap-1.5 text-[10px] text-[var(--muted)]">
        <span className="inline-block h-1 w-1 rounded-full bg-[var(--accent)]" />
        Subagent
      </div>
      <div className="space-y-1.5">
        {message.blocks.map((b: DisplayBlock, i) => {
          if (b.kind === "text")
            return (
              <div key={i} className="text-xs leading-5">
                <Markdown math>{b.text}</Markdown>
              </div>
            );
          if (b.kind === "thinking") {
            // See AssistantMessage.tsx for the rationale — the empty-body
            // post-stream hide previously raced `message_stop` and made
            // the block disappear out from under a click. Always render
            // once the SDK has emitted a thinking content block.
            return (
              <ThinkingBlock
                key={i}
                text={b.text}
                variant={b.redacted ? "redacted" : "thinking"}
              />
            );
          }
          if (b.kind === "tool_use")
            return (
              <ToolCall
                key={i}
                name={b.name}
                input={b.input}
                result={b.result}
                startedAt={b.startedAt}
                settledReason={settledReason}
                showFoundFiles={false}
              />
            );
          return null;
        })}
      </div>
    </div>
  );
});
