"use client";

import { memo, useCallback, type ReactNode } from "react";
import { cn } from "@/lib/utils/cn";
import { AssistantMessage } from "./AssistantMessage";
import { UserMessage } from "./UserMessage";
import { MessageRowErrorBoundary } from "./MessageRowErrorBoundary";
import { SystemPill, type SystemPillLevers } from "./SystemPill";
import { FileLinkProvider, type FileLinkBase } from "@/lib/client/file-link-context";
import type { Turn } from "@/lib/client/transcript-turns";
import type { DisplayMessage, SystemEntry, TaskInfo, ToolProgressInfo } from "@/lib/client/types";
import { forkableUuid } from "@/lib/shared/forkable-uuid";
import { isSubagentToolName } from "@/lib/shared/subagent-tool";
import type { VerboseLevel } from "@/lib/shared/verbose";

/**
 * What every turn of the transcript shares. `MessageList` memoises this
 * object, so while a reply streams only the turn being written re-renders.
 * Every callback in it must be stable (`useStableCallback`).
 */
export type TurnShared = {
  sessionId?: string;
  verbose: VerboseLevel;
  /** Local calendar day: rows show "Yesterday" etc., so a new day redraws them. */
  day: string;
  pending: boolean;
  lastUserUuid: string;
  highlightUuid: string | null;
  rewindingUuid?: string | null;
  suggestedUuids?: Set<string>;
  goalUuids?: Set<string>;
  pendingAskToolUseId: string | null;
  tasks?: Record<string, TaskInfo>;
  /** `tasks`' tool_use ids. */
  taskToolUseIds: Set<string>;
  subagentMessages?: Record<string, DisplayMessage[]>;
  toolProgress?: Record<string, ToolProgressInfo>;
  autoContinueAtUsageLimit?: boolean;
  onCancelAutoContinue?: () => void;
  onRewind?: (uuid: string) => void;
  onReopenAsk?: (args: { toolUseId: string; input: Record<string, unknown> }) => void;
  onJumpTo: (uuid: string) => void;
  systemPillLevers?: SystemPillLevers;
  fileLink: FileLinkBase | null;
  fileLinkByCwd: Map<string, FileLinkBase>;
  linkCwds: Map<string, string | null>;
  entriesByMessage: Map<string, SystemEntry[]>;
};

const NO_ENTRIES: SystemEntry[] = [];

/** One turn. `tail` is the last turn's working row. */
export const TranscriptTurn = memo(function TranscriptTurn({
  turn,
  shared: s,
  tail,
}: {
  turn: Turn;
  shared: TurnShared;
  tail?: ReactNode;
}) {
  return (
    <section
      className="transcript-turn space-y-4"
      // The pinned prompt is wider than its turn, and skipping would clip it.
      data-pinned={turn.items.some((m) => m.uuid === s.lastUserUuid) ? "" : undefined}
    >
      {turn.items.map((m) => {
        const cwd = s.linkCwds.get(m.uuid) ?? null;
        // A row gets the live task state only when it shows some, and "busy"
        // only when it has a call still running: both change many times a
        // turn and would re-render every row.
        let usesTasks = false;
        let running = false;
        let asking = false;
        for (const b of m.blocks) {
          if (b.kind !== "tool_use") continue;
          if (!b.result) running = true;
          if (b.id === s.pendingAskToolUseId) asking = true;
          if (isSubagentToolName(b.name) || s.taskToolUseIds.has(b.id)) usesTasks = true;
        }
        return (
          <MessageRow
            key={m.uuid}
            message={m}
            day={s.day}
            verbose={s.verbose}
            sessionId={s.sessionId}
            // Pin the chronologically-latest user message at the top
            // of the scroll viewport. `position: sticky` is scoped to
            // its <section>, so scrolling past that turn naturally
            // releases the pin — older user messages render inline.
            //
            // Match by uuid against `lastUserUuid` rather than
            // "positional last turn led by a user." The two diverge
            // when `messages` is non-chronological — most commonly
            // when the session_snapshot fallback prepends the
            // server's latest prompt to the front while the SSE
            // replay window also contains an older prompt at a later
            // index. Picking by uuid keeps the pin on the actual
            // latest prompt regardless of array shape.
            pinned={m.uuid === s.lastUserUuid}
            highlighted={s.highlightUuid === m.uuid}
            // onRewind receives the forkable (record) uuid —
            // CC 2.1.295, see lib/shared/forkable-uuid.ts.
            rewinding={s.rewindingUuid != null && s.rewindingUuid === forkableUuid(m.uuid)}
            suggested={!!s.suggestedUuids?.has(m.uuid)}
            fromGoal={!!s.goalUuids?.has(m.uuid)}
            pendingAskToolUseId={asking ? s.pendingAskToolUseId : null}
            sessionBusy={s.pending && running}
            tasks={usesTasks ? s.tasks : undefined}
            subagentMessages={usesTasks ? s.subagentMessages : undefined}
            toolProgress={usesTasks ? s.toolProgress : undefined}
            autoContinueAtUsageLimit={s.autoContinueAtUsageLimit}
            onCancelAutoContinue={s.onCancelAutoContinue}
            onRewind={s.onRewind}
            onReopenAsk={s.onReopenAsk}
            onJumpTo={s.onJumpTo}
            fileLink={(cwd !== null ? s.fileLinkByCwd.get(cwd) : undefined) ?? s.fileLink}
            entries={s.entriesByMessage.get(m.uuid) ?? NO_ENTRIES}
            systemPillLevers={s.systemPillLevers}
          />
        );
      })}
      {tail}
    </section>
  );
});

type RowProps = {
  message: DisplayMessage;
  pinned: boolean;
  highlighted: boolean;
  rewinding: boolean;
  suggested: boolean;
  fromGoal: boolean;
  sessionBusy: boolean;
  entries: SystemEntry[];
} & Pick<
  TurnShared,
  | "day"
  | "verbose"
  | "sessionId"
  | "pendingAskToolUseId"
  | "tasks"
  | "subagentMessages"
  | "toolProgress"
  | "autoContinueAtUsageLimit"
  | "onCancelAutoContinue"
  | "onRewind"
  | "onReopenAsk"
  | "onJumpTo"
  | "fileLink"
  | "systemPillLevers"
>;

/** Shallow, with `entries` compared by element: any new pill regroups them all. */
function sameRow(a: RowProps, b: RowProps): boolean {
  for (const k of Object.keys(b) as (keyof RowProps)[]) {
    if (k !== "entries" && !Object.is(a[k], b[k])) return false;
  }
  return a.entries.length === b.entries.length && a.entries.every((e, i) => e === b.entries[i]);
}

const MessageRow = memo(function MessageRow({
  message: m,
  pinned,
  highlighted,
  rewinding,
  suggested,
  fromGoal,
  sessionBusy,
  entries,
  verbose,
  sessionId,
  pendingAskToolUseId,
  tasks,
  subagentMessages,
  toolProgress,
  autoContinueAtUsageLimit,
  onCancelAutoContinue,
  onRewind,
  onReopenAsk,
  onJumpTo,
  fileLink,
  systemPillLevers,
}: RowProps) {
  const { uuid } = m;
  const jump = useCallback(() => onJumpTo(uuid), [onJumpTo, uuid]);
  return (
    <FileLinkProvider value={fileLink}>
      <div
        data-message-uuid={uuid}
        data-message-role={m.role}
        className={cn(
          "space-y-2 rounded-md transition-colors",
          highlighted && "bg-[var(--accent)]/15 ring-1 ring-[var(--accent)]/40",
          pinned &&
            // Cap the pinned area with internal scroll so a long prompt can
            // never block the viewport: short messages still pin cleanly,
            // long ones expose their own scrollbar and let assistant content
            // below remain reachable.
            //
            // Mirror the scroll-container padding (px-2 on
            // narrow viewports, px-4 from sm up). The negative
            // margin pulls the pinned bar flush to the
            // scrollbar edges so the bottom border spans the
            // full chat width regardless of breakpoint.
            "sticky top-0 z-10 -mx-2 max-h-[20vh] overflow-y-auto scroll-thin border-b border-[var(--border)] bg-[var(--background)]/90 px-2 py-2 shadow-[0_2px_4px_rgba(0,0,0,0.04)] backdrop-blur sm:-mx-4 sm:px-4",
        )}
      >
        {/* CC 2.1.334 parity — a row that throws while
            rendering shows a placeholder instead of taking
            the whole app down to global-error. */}
        <MessageRowErrorBoundary message={m}>
          {m.role === "user" ? (
            <UserMessage
              message={m}
              onRewind={onRewind}
              rewinding={rewinding}
              sessionId={sessionId}
              onJumpTo={jump}
              suggested={suggested}
              fromGoal={fromGoal}
              verbose={verbose}
            />
          ) : (
            <AssistantMessage
              message={m}
              tasks={tasks}
              subagentMessages={subagentMessages}
              pendingAskToolUseId={pendingAskToolUseId}
              onReopenAsk={onReopenAsk}
              verbose={verbose}
              toolProgress={toolProgress}
              autoContinueAtUsageLimit={autoContinueAtUsageLimit}
              onCancelAutoContinue={onCancelAutoContinue}
              sessionBusy={sessionBusy}
            />
          )}
        </MessageRowErrorBoundary>
        {entries.map((e) => (
          <SystemPill key={e.uuid} entry={e} levers={systemPillLevers} />
        ))}
      </div>
    </FileLinkProvider>
  );
}, sameRow);
