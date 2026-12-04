"use client";

import { Markdown } from "./Markdown";
import { ThinkingBlock } from "./ThinkingBlock";
import { ToolCall } from "./ToolCall";
import { TaskBlock } from "./TaskBlock";
import { WorkflowBlock } from "./WorkflowBlock";
import { ProposeGoalBlock } from "./ProposeGoalBlock";
import { RateLimitHitPanel } from "./RateLimitHitPanel";
import { OpusHighDemandPanel } from "./OpusHighDemandPanel";
import type { DisplayMessage, TaskInfo, ToolProgressInfo } from "@/lib/client/types";
import { formatMessageTime } from "@/lib/client/format-message-time";
import { useClockOptionsContext } from "@/lib/client/clock-options-context";
import { useShowMessageTimestampsContext } from "@/lib/client/message-timestamps-context";
import { cn } from "@/lib/utils/cn";
import { useStreamDisconnected } from "@/lib/client/stream-status-context";
import { isSubagentToolName } from "@/lib/shared/subagent-tool";
import {
  DEFAULT_VERBOSE,
  filterAssistantBlocks,
  shouldExpandAllBlocks,
  type VerboseLevel,
} from "@/lib/shared/verbose";

type Props = {
  message: DisplayMessage;
  tasks?: Record<string, TaskInfo>;
  subagentMessages?: Record<string, DisplayMessage[]>;
  /**
   * tool_use id of the live AskUserQuestion the user is being asked, or null
   * when none is in flight. When this matches one of this message's tool_use
   * blocks, the corresponding ToolCall pill renders in its "live" pulsing
   * variant — non-matching ask rows still get a (non-pulsing) Reopen pill so
   * historic/errored asks remain clickable. Threaded straight from
   * `useSession.pendingAsk`.
   */
  pendingAskToolUseId?: string | null;
  /**
   * Click handler for the "Answer" / "Reopen" pill. Receives the row's
   * tool_use id + raw input so the caller can either re-show the live modal
   * or resurrect a historic one from the captured `input.questions`.
   */
  onReopenAsk?: (args: { toolUseId: string; input: Record<string, unknown> }) => void;
  /**
   * Chat verbosity level. Drops blocks the user has asked to hide before
   * rendering — see `lib/shared/verbose.ts`. `MessageList` already drops
   * messages whose blocks all filter out, so this component never renders
   * an empty bubble; it just trims content.
   */
  verbose?: VerboseLevel;
  /**
   * Live `tool_progress` state, keyed by tool_use_id. Threaded down to
   * `TaskBlock` so it can surface a subagent's rate-limit-retry state (SDK
   * 0.3.214) — see the prop doc on `TaskBlock`.
   */
  toolProgress?: Record<string, ToolProgressInfo>;
  /** CC 2.1.234 — the `autoContinueAtUsageLimit` setting is on (for the rate-limit panel). */
  autoContinueAtUsageLimit?: boolean;
  /** Turn auto-continue off (the panel's "Cancel"). */
  onCancelAutoContinue?: () => void;
  /**
   * The session is mid-turn. CC 2.1.337 — only then can a running Skill row
   * offer "Run in background" (a row left "running" by an interrupted turn
   * has nothing to move).
   */
  sessionBusy?: boolean;
};

export function AssistantMessage({
  message,
  tasks = {},
  subagentMessages = {},
  pendingAskToolUseId = null,
  onReopenAsk,
  verbose = DEFAULT_VERBOSE,
  toolProgress,
  autoContinueAtUsageLimit,
  onCancelAutoContinue,
  sessionBusy = false,
}: Props) {
  // CC 2.1.302 — no "streaming…" pulse while the stream is reconnecting.
  const disconnected = useStreamDisconnected();
  const streamingLive = !!message.streaming && !disconnected;
  const clock = useClockOptionsContext();
  const taskByToolUseId = new Map<string, TaskInfo>();
  for (const t of Object.values(tasks)) {
    if (t.toolUseId) taskByToolUseId.set(t.toolUseId, t);
  }

  const stamp = formatMessageTime(message.createdAt, clock);
  // CC 2.1.290 — times show by default (`showMessageTimestamps`); off = hover only.
  const alwaysShowStamp = useShowMessageTimestampsContext() || verbose === "ultra-verbose";

  // `ultra-verbose` opts every collapsible card open by default. Threaded
  // into each card's `defaultOpen`; the cards re-apply this whenever the
  // level flips (see their render-time sync), so switching to/from extra
  // verbose expands/collapses existing cards, not just freshly-rendered ones.
  const expandAll = shouldExpandAllBlocks(verbose);

  return (
    <div className="group">
      <div className="mb-1 flex items-center gap-2 text-[11px] font-medium text-[var(--muted)]">
        <span className={`inline-block h-1.5 w-1.5 rounded-full bg-[var(--accent)] ${streamingLive ? "animate-pulse" : ""}`} />
        Claude
        {streamingLive && <span className="text-[10px] opacity-60">streaming…</span>}
        {/* SDK 0.3.214 — this split was truncated by an interrupt/abort
            before the stream completed; the visible content may end
            mid-word. Badge instead of a full panel: unlike the rate-limit /
            high-demand cases there's no actionable follow-up, just a signal
            that the cutoff was intentional (a Stop click) rather than the
            model trailing off. */}
        {message.aborted && (
          <span
            data-testid="assistant-aborted-badge"
            className="rounded-md border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] text-amber-300"
            title="This message was cut short by an interrupt before it finished streaming."
          >
            Interrupted
          </span>
        )}
        {/* CC 2.1.243 — an API/client error frame (server_error, billing_error,
            …) is flagged so it doesn't read as ordinary model output. */}
        {message.errorTag && (
          <span
            data-testid="assistant-error-badge"
            className="rounded-md border border-red-500/40 bg-red-500/10 px-1.5 py-0.5 text-[10px] text-red-300"
            title={`The model turn ended with an error: ${message.errorTag}`}
          >
            Error · {message.errorTag.replace(/_/g, " ")}
          </span>
        )}
        {stamp && (
          <span
            className={`ml-auto font-mono text-[10px] transition ${alwaysShowStamp ? "opacity-60" : "opacity-0 group-hover:opacity-100"}`}
            title={stamp.full}
            aria-label={`Sent ${stamp.full}`}
          >
            {verbose === "ultra-verbose" ? stamp.shortWithSeconds : stamp.short}
          </span>
        )}
      </div>
      <div
        className={cn(
          "space-y-1 text-[length:var(--chat-text)] leading-7 2xl:leading-8",
          // CC 2.1.243 — error frames read as an error, not model prose.
          message.errorTag && "rounded-md border-l-2 border-red-500/50 bg-red-500/5 pl-3",
        )}
      >
        {filterAssistantBlocks(message.blocks, verbose).map((b, i) => {
          if (b.kind === "text")
            return (
              <div key={i} className="text-[var(--foreground)]">
                <Markdown math>{b.text}</Markdown>
              </div>
            );
          if (b.kind === "thinking") {
            // Always render once the SDK has emitted a thinking
            // `content_block_start` — the block envelope itself is the
            // signal that the model entered thinking mode for this turn,
            // independent of whether deltas ever delivered readable body
            // text. The previous "hide empty post-stream" branch raced
            // against `message_stop`: if the user clicked to expand right
            // as streaming flipped off, the block would unmount mid-click
            // and look like the click had dismissed it. ThinkingBlock's
            // own body copy handles the empty-text case gracefully — and
            // gets the `streaming` flag so it can tell "deltas en route"
            // from "no trace was emitted for this turn".
            return (
              <ThinkingBlock
                key={i}
                text={b.text}
                variant={b.redacted ? "redacted" : "thinking"}
                streaming={message.streaming === true}
                defaultOpen={expandAll}
              />
            );
          }
          if (b.kind === "tool_use") {
            // Subagent invocations route to TaskBlock. The SDK emits this
            // tool under both "Task" (legacy / system:init) and "Agent"
            // (current `tool_use.name`, since Claude Code v2.1.63), so the
            // predicate must match either — see lib/shared/subagent-tool.ts.
            if (isSubagentToolName(b.name)) {
              const inner = subagentMessages[b.id] ?? [];
              return (
                <TaskBlock
                  key={i}
                  toolUseId={b.id}
                  input={b.input}
                  result={b.result}
                  task={taskByToolUseId.get(b.id)}
                  innerMessages={inner}
                  defaultOpen={expandAll}
                  progress={toolProgress}
                />
              );
            }
            // The dynamic-workflow orchestrator gets its own rich card: the
            // raw tool input is an escaped multi-line script that renders as
            // noise in the generic JSON dump. WorkflowBlock parses the
            // `meta` (name/description/phases) and joins the live aggregate
            // `local_workflow` task by tool_use_id for status + progress.
            if (b.name === "Workflow") {
              return (
                <WorkflowBlock
                  key={i}
                  toolUseId={b.id}
                  input={b.input}
                  result={b.result}
                  task={taskByToolUseId.get(b.id)}
                  defaultOpen={expandAll || undefined}
                />
              );
            }
            // ProposeGoal (SDK 0.3.227+): the agent proposes a verifiable
            // completion condition. The raw JSON dump buries the one thing that
            // matters — the condition — so give it a compact dedicated card that
            // reads the condition + approval state. Distinct from Claudius's own
            // goal banner (the report_goal_achieved MCP tool); this is the
            // transcript record of the SDK-side proposal.
            if (b.name === "ProposeGoal") {
              return (
                <ProposeGoalBlock
                  key={i}
                  input={b.input}
                  result={b.result}
                  defaultOpen={expandAll || undefined}
                />
              );
            }
            // Live AskUserQuestion: the inline form (rendered by MessageList,
            // independent of verbose filtering) now carries the tool-call
            // identity in its own header — the ask row and the question are one
            // merged card. Suppress this standalone collapsed row while the ask
            // is live so it isn't a duplicate stacked above that card. Once
            // answered it's no longer `pendingAskToolUseId` and renders here
            // normally as the historic record (with the "Reopen" pill).
            if (b.name === "AskUserQuestion" && pendingAskToolUseId === b.id) {
              return null;
            }
            // Only AskUserQuestion rows get a click handler — the pill is
            // gated by `name === "AskUserQuestion"` inside ToolCall too, but
            // refusing to even hand the closure to non-ask rows keeps the
            // a11y tree clean (no dead button waiting to be activated).
            const askClick =
              b.name === "AskUserQuestion" && onReopenAsk
                ? () => onReopenAsk({ toolUseId: b.id, input: b.input })
                : undefined;
            // SDK 0.3.257 — an auto-backgrounded MCP tool call's real
            // completion (status + any returned files) only ever arrives via
            // task_notification, joined here by tool_use id. Gated to
            // taskType "mcp_task" so every other tool (Bash, etc.) keeps its
            // existing result-only status derivation untouched.
            const mcpTask = taskByToolUseId.get(b.id);
            const isMcpTask = mcpTask?.taskType === "mcp_task";
            return (
              <ToolCall
                key={i}
                name={b.name}
                toolUseId={b.id}
                canRunInBackground={sessionBusy}
                input={b.input}
                result={b.result}
                startedAt={b.startedAt}
                liveAsk={b.name === "AskUserQuestion" && pendingAskToolUseId === b.id}
                onReopenAsk={askClick}
                defaultOpen={expandAll}
                resourceLinks={isMcpTask ? mcpTask?.resourceLinks : undefined}
                taskStatus={isMcpTask ? mcpTask?.status : undefined}
              />
            );
          }
          return null;
        })}
        {/* Hard rate-limit hit: render the actionable panel (countdown +
            upgrade links) right under the SDK's "You've hit your … limit"
            text, mirroring the Claude Code CLI's `/rate-limit-options` menu. */}
        {message.rateLimitHit && (
          <RateLimitHitPanel
            hit={message.rateLimitHit}
            autoContinue={autoContinueAtUsageLimit}
            onCancelAutoContinue={onCancelAutoContinue}
          />
        )}
        {/* Opus-4 high-demand banner: render under the backend's
            "We are experiencing high demand for Opus 4." prose so the user
            sees the /model CTA inline (Claude Code TUI parity). */}
        {message.opusHighDemand && <OpusHighDemandPanel />}
      </div>
    </div>
  );
}
