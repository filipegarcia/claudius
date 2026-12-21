"use client";

import { useState } from "react";
import Link from "next/link";
import { ChevronDown, ChevronRight, Wrench, AlertCircle, CheckCircle2, CircleStop, Clock, ExternalLink, MessageCircleQuestion, MessageSquareHeart, MinusCircle, Paperclip } from "lucide-react";
import { cn } from "@/lib/utils/cn";
import { useStreamDisconnected } from "@/lib/client/stream-status-context";
import { useTranscriptFindQuery } from "@/lib/client/transcript-find-context";
import { buildEditorUrl, pathFromToolInput, useEditor } from "@/lib/client/ide";
import { useFileLink } from "@/lib/client/file-link-context";
import { filesHref, toWorkspaceRelative } from "@/lib/client/file-paths";
import { useMediaPreferences } from "@/lib/client/useMediaPreferences";
import { formatElapsed, useElapsedSeconds } from "@/lib/client/use-elapsed";
import { settledToolLabel, settledToolTitle, type SettledToolReason } from "@/lib/client/subagent-tool-status";
import { getPreviewType } from "@/lib/shared/file-types";
import { extractFeedbackDraftText } from "@/lib/shared/feedback-draft";
import { splitPathForTruncation } from "@/lib/shared/truncate-path";
import { toolInputMatches, toolInputTextFields, toolInputTextKeys } from "@/lib/shared/tool-input-search";
import type { TaskResourceLink } from "@/lib/shared/events";
import { webFetchOutcome, type WebFetchStatus } from "@/lib/shared/web-fetch-outcome";
import { SEARCH_FOUND_PREVIEW, searchFoundLabel, searchStoppedNote, type SearchFound } from "@/lib/shared/search-found";
import { useChatPane } from "@/lib/client/chat-pane";
import { isSkillBackgroundAck } from "@/lib/client/task-status";
import { stripAnsi } from "@/lib/shared/hook-ask";
import { Markdown } from "./Markdown";
import { RunInBackgroundButton } from "./RunInBackgroundButton";
import { FilePreview } from "./FilePreview";
import { safePrettyJson } from "@/lib/shared/json-syntax";

/**
 * CC 2.1.239 (F5) — a tool-row file path that keeps its filename visible under
 * truncation. The directory `head` CSS-truncates (end-ellipsis) while the
 * `tail` (filename) stays whole and non-shrinking, so a long path reads
 * `/very/long/dir…/file.ts` instead of cutting the filename off the end.
 * Rendered as a fragment so the caller owns the clickable wrapper (Link/span);
 * that wrapper must be `flex min-w-0`.
 */
function TruncatedPath({ path }: { path: string }) {
  const { head, tail } = splitPathForTruncation(path);
  return (
    <>
      {head && <span className="min-w-0 truncate">{head}</span>}
      <span className="shrink-0 whitespace-pre">{tail}</span>
    </>
  );
}

/**
 * Readable labels for the cloud-routine tool's `action` (input schema
 * `RemoteTriggerInput`, surfaced as the "Schedule" tool). `list_runs` and
 * `get_run_log` arrived in SDK 0.3.227. Falls back to the raw action string
 * for anything not listed, so a future action still shows something sane.
 *
 * CC 2.1.332 — "Changed `/schedule`, permission prompts and `/loop`'s cloud
 * offer to say "cloud scheduled task" instead of "routine" or "cloud
 * schedule"". The engine's own copy for this tool now reads "cloud scheduled
 * task" ("Claude wants to create a cloud scheduled task …").
 */
const SCHEDULE_ACTION_LABELS: Record<string, string> = {
  list: "List cloud scheduled tasks",
  get: "Get cloud scheduled task",
  create: "Create cloud scheduled task",
  update: "Update cloud scheduled task",
  run: "Run now",
  create_webhook_trigger: "Create webhook trigger",
  list_runs: "List runs",
  get_run_log: "Get run log",
};

type Props = {
  /**
   * The tool_use id. CC 2.1.337 — a running Skill row offers "Run in
   * background", which targets this one call.
   */
  toolUseId?: string;
  /** The session is mid-turn, so a running Skill can be moved (CC 2.1.337). */
  canRunInBackground?: boolean;
  name: string;
  input: Record<string, unknown>;
  result?: {
    content: string;
    isError?: boolean;
    staged?: boolean;
    detached?: boolean;
    notRun?: boolean;
    rejected?: boolean;
    fetchStatus?: WebFetchStatus;
    /** CC 2.1.336 — Grep/Glob's found files and counts. */
    found?: SearchFound;
  };
  /**
   * Client-stamped wall-clock start (epoch ms) for this tool_use, from
   * `DisplayBlock`'s `startedAt`. Drives the live "Xs" / "Xm Ys" elapsed
   * badge next to the status dot while the tool is still running (CC
   * 2.1.210 parity — "live elapsed-time counter on the collapsed tool
   * summary line").
   */
  startedAt?: number;
  /**
   * For AskUserQuestion rows: when true, render the "Answer" pill in its
   * pulsing "live" variant to flag that the SDK is actively waiting on this
   * very tool_use. When false (or omitted), a non-pulsing pill still shows
   * as long as `onReopenAsk` is provided — the user can reopen the question
   * modal even for historic / errored asks (the permission stream commonly
   * aborts on reconnects, leaving an `isError` result behind, and the user
   * still wants to see what was asked).
   *
   * AssistantMessage is the gate that decides whether the parent considers
   * this row an ask at all; ToolCall additionally checks `name` to refuse
   * showing a phantom pill if a caller bypasses that gate.
   */
  liveAsk?: boolean;
  /** Called when the user clicks the "Answer" pill. Should re-show the modal. */
  onReopenAsk?: () => void;
  /**
   * Initial expand state, driven by the chat verbose level — `ultra-verbose`
   * passes `true` so cards render open. The user can still toggle manually;
   * if the level flips again the card re-applies this default (see the
   * render-time sync below).
   */
  defaultOpen?: boolean;
  /**
   * SDK 0.3.257 — files an auto-backgrounded MCP tool call returned by
   * reference (`task_notification.resource_links`, joined to this tool_use
   * by id). Populated by `AssistantMessage` from the tasks map, gated to
   * `taskType === "mcp_task"`; absent for every other tool.
   */
  resourceLinks?: TaskResourceLink[];
  /**
   * SDK 0.3.257 — the joined `mcp_task`'s authoritative status. An
   * auto-backgrounded MCP tool call's `tool_use_result` is only ever the
   * launch placeholder (per the SDK's own doc on `resource_links`) — the
   * real completion arrives solely via `task_notification`, which this
   * generic card otherwise has no way to observe (unlike `TaskBlock`, which
   * already prefers `task.status` over `result`). Only ever passed for a
   * `mcp_task`-backed tool call; every other tool keeps deriving status from
   * `result` alone, unchanged.
   */
  taskStatus?: string;
  /**
   * CC 2.1.326 — set by `TaskBlock` for a subagent's inner tool call once the
   * subagent itself has stopped or failed (see `settledToolReason`).
   * A result-less call can then never complete, so it reads "Interrupted · …"
   * instead of running forever with a live timer.
   */
  settledReason?: SettledToolReason | null;
  /**
   * CC 2.1.336 — list Grep/Glob's found files under the row (default). A
   * subagent's inner rows (`TaskBlock`) pass false and keep only the count, so
   * an Explore agent's many searches don't flood its transcript.
   */
  showFoundFiles?: boolean;
};

export function ToolCall({
  name,
  toolUseId,
  canRunInBackground: sessionBusy = false,
  input,
  result,
  startedAt,
  liveAsk,
  onReopenAsk,
  defaultOpen = false,
  resourceLinks,
  taskStatus,
  settledReason,
  showFoundFiles = true,
}: Props) {
  // CC 2.1.302 — a running call stops pulsing while the stream is reconnecting.
  const disconnected = useStreamDisconnected();
  const [open, setOpen] = useState(defaultOpen);
  // Re-apply the level-driven default when it changes (e.g. the user switches
  // to/from "extra verbose"), while leaving manual toggles in between intact.
  // The "store previous prop in render" pattern keeps this out of an effect.
  const [prevDefaultOpen, setPrevDefaultOpen] = useState(defaultOpen);
  if (prevDefaultOpen !== defaultOpen) {
    setPrevDefaultOpen(defaultOpen);
    setOpen(defaultOpen);
  }
  // CC 2.1.327 — while the find bar's query occurs in an Edit / Write card's
  // file text, open the card so the text is on screen to highlight. Only a
  // card the search opened is closed again when the query stops matching (or
  // the bar closes); one the user opened or closed themselves is left alone.
  const find = useTranscriptFindQuery();
  const searchHit = !!find && toolInputMatches(name, input, find.query, find.matchCase);
  const [prevSearchHit, setPrevSearchHit] = useState(false);
  const [openedBySearch, setOpenedBySearch] = useState(false);
  if (prevSearchHit !== searchHit) {
    setPrevSearchHit(searchHit);
    if (searchHit && !open) {
      setOpen(true);
      setOpenedBySearch(true);
    } else if (!searchHit && openedBySearch) {
      setOpen(false);
      setOpenedBySearch(false);
    }
  }
  const { editor } = useEditor();
  const { showPreviews } = useMediaPreferences();
  const status =
    taskStatus === "completed"
      ? "ok"
      : taskStatus === "failed" || taskStatus === "killed"
        ? "error"
        : !result
          ? settledReason
            ? "interrupted"
            : "running"
          : result.isError
            ? // CC 2.1.296 — auto mode's check had no usable answer, so the
              // call never ran: a dim "Not run" row, not a red error.
              result.notRun
              ? "notrun"
              : "error"
            : "ok";
  // SDK 0.3.272 — `FileEditOutput`/`FileWriteOutput` gained `staged`: true
  // when the edit/write was held for the machine owner to review instead of
  // applied — the file is UNCHANGED on disk. Without this the card would
  // show its ordinary green checkmark and (below) try to inline-preview a
  // file that was never actually written. `staged` is read (in
  // `use-session.ts`'s `extractToolResult`) off the SDK message's
  // `tool_use_result` — the structured per-tool Output object — NOT parsed
  // out of `result.content`, which for Edit/Write is plain prose ("The file
  // ... has been updated successfully."), never JSON.
  const staged = !result?.isError && result?.staged === true;
  // SDK 0.3.287 — a WebFetch/WebSearch that stepped aside for a "Send all
  // now" message reports `detachedToolCall`; it keeps loading in the
  // background and the real result reaches the model in a later turn.
  const detached = !result?.isError && result?.detached === true;
  // CC 2.1.332 — "[VSCode] Fixed Web Fetch showing "Fetched from" with a
  // success dot when the site returned an error or a redirect that wasn't
  // followed". Those come back as non-error results, so `status` stays "ok";
  // the row shows what happened instead of the green check.
  const fetchOutcome =
    name === "WebFetch" && result && !result.isError && !detached
      ? webFetchOutcome(result.fetchStatus, result.content)
      : null;
  // CC 2.1.336 — "[VSCode] Improved Grep and Glob rows: found files open as
  // links under the row, and counts say what they count". From the engine's
  // structured output, so it never depends on the result text's layout.
  const found = (name === "Grep" || name === "Glob") && status === "ok" ? result?.found : undefined;
  const foundLabel = found ? searchFoundLabel(name, found) : null;
  // SDK 0.3.354 — a new message cut the search short (`stoppedByMessage`).
  const foundStoppedNote = found ? searchStoppedNote(found) : null;
  const [showAllFound, setShowAllFound] = useState(false);
  const fileTarget = pathFromToolInput(input);
  // When the tool operates on a file inside the active workspace, link its
  // path to the in-app Files browser so the user can open it on our own file
  // structure (not just their external editor). Null when there's no workspace
  // context yet or the path lives outside the workspace root.
  const fileLink = useFileLink();
  const fileRel = fileTarget && fileLink ? toWorkspaceRelative(fileTarget.path, fileLink.cwd, fileLink.agentCwd) : null;
  // CC 2.1.335 parity — carry the tool's line so the Files view opens
  // scrolled to it with the line highlighted. Only for tools whose
  // `offset` / `line` IS a file line (Read's 1-based start line, LSP's
  // position): Grep's `offset` skips result entries, so it names no line.
  const linkLine = name === "Read" || name === "LSP" ? fileTarget?.line : undefined;
  const filesUrl = fileRel && fileLink ? filesHref(fileLink.workspaceId, fileRel, linkLine) : null;
  // Determine if an inline preview should be shown. Only shown when:
  //   1. The user has previews enabled.
  //   2. The tool completed without error.
  //   3. We have workspace context + a workspace-relative path.
  //   4. The file extension is a previewable type.
  const previewType =
    showPreviews && result && !result.isError && !staged && fileRel && fileTarget
      ? getPreviewType(fileTarget.path)
      : null;
  // ExitPlanMode carries the plan markdown in `input.plan`. Render it as
  // readable prose when expanded (instead of the escaped JSON dump) so the
  // user can review an already-accepted plan after the approval overlay is
  // gone. Falls back to the JSON view if the field is missing / not a string.
  const planText =
    name === "ExitPlanMode" && typeof input.plan === "string" ? (input.plan as string) : null;
  // Claude Code 2.1.247 — the model-drafted `SendFeedback` tool (see the
  // `feedbackDrafts` setting). Give it a readable label + icon instead of
  // the generic "Wrench" treatment, and prefer showing the drafted report
  // text over the raw JSON input — same shape as `planText` above.
  const isFeedbackDraft = name === "SendFeedback";
  const feedbackDraftText = isFeedbackDraft ? extractFeedbackDraftText(input) : null;
  // Cloud-routine tool: surface the `action` as a readable suffix so the user
  // sees intent (e.g. "Run now", "List runs") without expanding the JSON.
  // Handle both plausible tool names — the schema is `RemoteTriggerInput`, but
  // the tool is commonly surfaced as "Schedule".
  const scheduleAction =
    (name === "Schedule" || name === "RemoteTrigger") && typeof input.action === "string"
      ? (SCHEDULE_ACTION_LABELS[input.action as string] ?? (input.action as string))
      : null;
  // Show the "Answer" pill on every AskUserQuestion row that has a click
  // handler wired — live asks pulse, historic ones don't. Resurrecting a
  // historic ask doesn't try to feed the SDK (which has already moved on);
  // the click sends the user's answer as a regular follow-up message, so
  // it's safe to expose even after `result.isError = true`.
  const showAnswerPill = name === "AskUserQuestion" && !!onReopenAsk;
  // CC 2.1.327 — Edit / Write text shown as plain text (not escaped JSON) so
  // the find bar can match and highlight it; the other input keys stay JSON.
  const inputTextFields = toolInputTextFields(name, input);
  const restInput =
    inputTextFields.length > 0
      ? Object.fromEntries(Object.entries(input).filter(([k]) => !toolInputTextKeys(name).includes(k)))
      : input;
  const elapsedSeconds = useElapsedSeconds(startedAt, status === "running");
  // CC 2.1.337 — "Run in background" for a running skill (main thread only:
  // the caller passes `toolUseId` only for top-level rows), while the turn is
  // live. Once moved, the finished row keeps the "Continuing in background"
  // badge — the engine's ack result would otherwise read as done.
  const pane = useChatPane();
  const canRunInBackground = name === "Skill" && sessionBusy && !disconnected;
  const [movedToBackground, setMovedToBackground] = useState(false);
  // The engine's own ack ("Skill … launched (forked execution, running in the
  // background)") keeps the badge after a reload, and when the skill went to
  // the background without the button.
  const skillBackgrounded = name === "Skill" && !result?.isError && isSkillBackgroundAck(result?.content);
  const backgroundBadge = detached || skillBackgrounded || (movedToBackground && status !== "running");
  return (
    <div
      data-testid="tool-call"
      data-tool-name={name}
      data-open={open ? "1" : "0"}
      data-not-run={status === "notrun" ? "1" : undefined}
      className={cn(
        "my-2 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40",
        status === "notrun" && "opacity-60",
      )}
    >
      {/* The header row is a flex container — the toggle button covers the
          left/center, the Answer pill (if present) and status icon sit on the
          right. We deliberately don't nest another button inside the toggle
          button to keep the a11y tree clean. */}
      <div className={cn("flex w-full items-center gap-2 pr-3 text-xs", "hover:bg-[var(--panel-2)]")}>
        <button
          type="button"
          onClick={() => {
            setOpen((o) => !o);
            setOpenedBySearch(false);
          }}
          className={cn(
            "flex items-center gap-2 py-1.5 pl-3 text-left",
            // When a file path follows, the button hugs its content so the
            // path link takes the remaining width; otherwise it fills the row
            // so clicking anywhere on the header toggles.
            fileTarget ? "min-w-0 shrink-0" : "min-w-0 flex-1",
          )}
        >
          {open ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
          {isFeedbackDraft ? (
            <MessageSquareHeart className="h-3.5 w-3.5 text-[var(--accent)]" />
          ) : (
            <Wrench className="h-3.5 w-3.5 text-[var(--accent)]" />
          )}
          <span className="font-mono">{isFeedbackDraft ? "Feedback draft" : name}</span>
          {planText && <span className="text-[10px] text-[var(--muted)]">— Plan</span>}
          {scheduleAction && (
            <span data-testid="tool-call-schedule-action" className="text-[10px] text-[var(--muted)]">
              — {scheduleAction}
            </span>
          )}
        </button>
        {fileTarget &&
          (filesUrl ? (
            <Link
              href={filesUrl}
              title={fileTarget.path}
              // `draggable={false}` so click-and-drag on the path text starts a
              // text selection instead of the browser's built-in drag-the-link
              // behavior. Clicking still navigates to the Files browser.
              draggable={false}
              className="flex min-w-0 flex-1 font-mono text-[10px] text-[var(--muted)] hover:text-[var(--accent)] hover:underline"
            >
              <TruncatedPath path={fileTarget.path} />
            </Link>
          ) : (
            <span
              title={fileTarget.path}
              className="flex min-w-0 flex-1 font-mono text-[10px] text-[var(--muted)]"
            >
              <TruncatedPath path={fileTarget.path} />
            </span>
          ))}
        {showAnswerPill && (
          <button
            type="button"
            data-testid="tool-call-answer-pill"
            data-live-ask={liveAsk ? "true" : "false"}
            onClick={() => onReopenAsk?.()}
            className={cn(
              "inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-[10px] font-medium",
              liveAsk
                ? "animate-pulse border-[var(--accent)]/50 bg-[var(--accent)]/15 text-[var(--accent)] hover:bg-[var(--accent)]/25"
                : "border-[var(--border)] bg-[var(--panel-2)] text-[var(--muted)] hover:bg-[var(--panel)] hover:text-[var(--foreground)]",
            )}
            title={liveAsk ? "Open the question modal" : "Reopen this question — your answer will be sent as a follow-up message"}
          >
            <MessageCircleQuestion className="h-3 w-3" />
            {liveAsk ? "Answer" : "Reopen"}
          </button>
        )}
        <span className="inline-flex items-center gap-1 text-[var(--muted)]">
          {/* SDK 0.3.257 — visible without expanding, same treatment as the
              inline file preview below. */}
          {resourceLinks && resourceLinks.length > 0 && (
            <span
              data-testid="tool-call-resource-links-badge"
              className="inline-flex items-center gap-0.5 text-[10px] text-[var(--muted)]"
              title={`${resourceLinks.length} file${resourceLinks.length === 1 ? "" : "s"} returned`}
            >
              <Paperclip className="h-3 w-3" />
              {resourceLinks.length}
            </span>
          )}
          {staged && (
            <span
              data-testid="tool-call-staged-badge"
              className="inline-flex items-center gap-1 rounded-md border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] font-medium text-amber-300"
              title="Held for review — the file was not written to disk"
            >
              <Clock className="h-3 w-3" />
              Staged
            </span>
          )}
          {backgroundBadge && (
            <span
              data-testid="tool-call-detached-badge"
              className="inline-flex items-center gap-1 rounded-md border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 text-[10px] font-medium text-sky-300"
              title={
                detached
                  ? "Moved to the background so your message could go first — the result arrives in a later turn"
                  : "Moved to the background — the skill keeps running and reports back when it finishes"
              }
            >
              <Clock className="h-3 w-3" />
              Continuing in background
            </span>
          )}
          {status === "running" && (
            <>
              {canRunInBackground && pane.sessionId && toolUseId && (
                <RunInBackgroundButton
                  sessionId={pane.sessionId}
                  toolUseId={toolUseId}
                  onMoved={() => setMovedToBackground(true)}
                />
              )}
              {elapsedSeconds != null && (
                <span
                  data-testid="tool-call-elapsed"
                  className="tabular-nums text-[10px] text-[var(--muted)]"
                  title="Time since this tool call started"
                >
                  {formatElapsed(elapsedSeconds)}
                </span>
              )}
              <span className={cn("inline-block h-2 w-2 rounded-full bg-[var(--accent)]", disconnected ? "opacity-40" : "animate-pulse")} />
            </>
          )}
          {foundLabel && (
            <span
              data-testid="tool-call-found-count"
              className="tabular-nums text-[10px] text-[var(--muted)]"
              title={name === "Glob" ? "Files matching the pattern" : "What this search found"}
            >
              {foundLabel}
            </span>
          )}
          {foundStoppedNote && (
            <span
              data-testid="tool-call-found-stopped"
              className="text-[10px] text-amber-400"
              title="A new message stopped this search early, so more matches may exist"
            >
              {foundStoppedNote}
            </span>
          )}
          {status === "ok" && !fetchOutcome && <CheckCircle2 className="h-3.5 w-3.5 text-emerald-500" />}
          {status === "ok" && fetchOutcome && (
            <span
              data-testid="tool-call-fetch-outcome"
              data-fetch-outcome={fetchOutcome.kind}
              className={cn(
                "inline-flex items-center gap-1 text-[10px]",
                fetchOutcome.kind === "http-error" ? "text-red-400" : "text-amber-400",
              )}
              title={
                fetchOutcome.kind === "redirect"
                  ? "The site answered with a redirect that wasn't followed — the page wasn't fetched"
                  : fetchOutcome.kind === "http-error"
                    ? "The site answered with an HTTP error — the page wasn't fetched"
                    : "The page wasn't fetched"
              }
            >
              <AlertCircle className="h-3.5 w-3.5" />
              {fetchOutcome.label}
            </span>
          )}
          {status === "error" && <AlertCircle className="h-3.5 w-3.5 text-red-500" />}
          {status === "interrupted" && settledReason && (
            <span
              data-testid="tool-call-interrupted"
              data-interrupted-reason={settledReason}
              className="inline-flex items-center gap-1 text-[10px] text-amber-400"
              title={settledToolTitle(settledReason)}
            >
              <CircleStop className="h-3.5 w-3.5" />
              {/* CC 2.1.326 — a stopped/failed agent's unfinished call stops
                  "running" and says why. */}
              {settledToolLabel(settledReason)}
            </span>
          )}
          {status === "notrun" && (
            <span
              data-testid="tool-call-not-run"
              data-not-run-reason={result?.rejected ? "rejected" : "automode-unavailable"}
              className="inline-flex items-center gap-1 text-[10px] text-[var(--muted)]"
              title={
                result?.rejected
                  ? "Not run — you rejected this tool call"
                  : "Not run — auto mode's check had no usable answer, so this tool call was skipped"
              }
            >
              <MinusCircle className="h-3.5 w-3.5" />
              {/* CC 2.1.323 — a call the user rejected reads "Not run · rejected". */}
              {result?.rejected ? "Not run · rejected" : "Not run"}
            </span>
          )}
        </span>
      </div>
      {/* Inline file preview — shown OUTSIDE the JSON expander so it's visible
          without the user having to open the detail panel. Images default
          expanded; HTML defaults collapsed. */}
      {previewType && fileRel && fileLink && (
        <FilePreview
          fileName={fileTarget!.path.split("/").pop() ?? fileTarget!.path}
          relPath={fileRel}
          workspaceId={fileLink.workspaceId}
          type={previewType}
        />
      )}
      {/* CC 2.1.336 — Grep/Glob's found files, under the row and outside the
          expander like the file preview above. Files inside the workspace
          open in the Files view; anything else is shown as plain text. */}
      {showFoundFiles && found && found.filenames.length > 0 && (
        <ul
          data-testid="tool-call-found-files"
          aria-label={`Files found by ${name}`}
          className="space-y-0.5 border-t border-[var(--border)] px-3 py-1.5"
        >
          {(showAllFound ? found.filenames : found.filenames.slice(0, SEARCH_FOUND_PREVIEW)).map((f) => {
            const rel = fileLink ? toWorkspaceRelative(f, fileLink.cwd, fileLink.agentCwd) : null;
            return (
              <li key={f} className="flex min-w-0 items-center font-mono text-xs">
                {rel && fileLink ? (
                  <Link
                    href={filesHref(fileLink.workspaceId, rel)}
                    data-testid="tool-call-found-file"
                    title={`Open ${rel} in Files`}
                    draggable={false}
                    className="flex min-w-0 text-[var(--foreground)]/85 hover:text-[var(--accent)] hover:underline"
                  >
                    <TruncatedPath path={rel} />
                  </Link>
                ) : (
                  <span data-testid="tool-call-found-file-plain" title={f} className="flex min-w-0 text-[var(--muted)]">
                    <TruncatedPath path={f} />
                  </span>
                )}
              </li>
            );
          })}
          {/* Paths past the per-row cap aren't kept; say how many. */}
          {(showAllFound || found.filenames.length <= SEARCH_FOUND_PREVIEW) &&
            found.numFiles > found.filenames.length && (
              <li data-testid="tool-call-found-unlisted" className="text-[10px] text-[var(--muted)]">
                and {found.numFiles - found.filenames.length} more not listed
              </li>
            )}
          {found.filenames.length > SEARCH_FOUND_PREVIEW && (
            <li>
              <button
                type="button"
                data-testid="tool-call-found-more"
                onClick={() => setShowAllFound((v) => !v)}
                className="text-[10px] text-[var(--muted)] hover:text-[var(--foreground)] hover:underline"
              >
                {showAllFound ? "Show fewer" : `Show ${found.filenames.length - SEARCH_FOUND_PREVIEW} more`}
              </button>
            </li>
          )}
        </ul>
      )}
      {open && (
        <div className="border-t border-[var(--border)]">
          {planText ? (
            <div className="px-3 py-2">
              <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">plan</div>
              {/* CC 2.1.300 — the plan preview follows Settings → Chat size
                  (`--chat-text`) like the messages around it, instead of a
                  fixed text-sm. */}
              <div
                data-testid="tool-call-plan-preview"
                className="max-h-96 overflow-y-auto scroll-thin rounded bg-[var(--panel-2)] px-3 py-2 text-[length:var(--chat-text)] leading-7 2xl:leading-8"
              >
                <Markdown math>{planText}</Markdown>
              </div>
            </div>
          ) : feedbackDraftText ? (
            <div className="px-3 py-2">
              <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">
                drafted report
              </div>
              <div className="max-h-96 overflow-y-auto scroll-thin rounded bg-[var(--panel-2)] px-3 py-2 text-sm leading-6">
                {/* `details` is markdown-bulleted (**What happened:** …), and the
                    extractor bolds the title — render it formatted. allowExecute
                    is off: this is a report body, not model-proposed shell. */}
                <Markdown allowExecute={false}>{feedbackDraftText}</Markdown>
              </div>
              <div className="mt-1 text-[10px] text-[var(--muted)]">
                Review and send this report from <span className="font-mono">/feedback</span>.
              </div>
            </div>
          ) : (
            <div className="px-3 py-2">
              <div className="mb-1 flex items-center gap-2 text-[10px] uppercase tracking-wide text-[var(--muted)]">
                <span>input</span>
                {fileTarget && (
                  <a
                    href={buildEditorUrl(fileTarget.path, fileTarget.line, editor)}
                    className="ml-auto inline-flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-0.5 text-[10px] font-normal normal-case tracking-normal text-[var(--foreground)] hover:bg-[var(--panel)]"
                    title={`Open in editor (${editor})`}
                  >
                    <ExternalLink className="h-3 w-3" /> Open
                  </a>
                )}
              </div>
              {inputTextFields.map((f) => (
                <div key={f.label} data-testid="tool-call-input-text" data-field={f.label} className="mb-2">
                  <div className="mb-1 font-mono text-[10px] text-[var(--muted)]">{f.label}</div>
                  <pre className="max-h-60 overflow-auto whitespace-pre-wrap break-words rounded bg-[var(--panel-2)] p-2 font-mono text-xs scroll-thin">
                    {f.text}
                  </pre>
                </div>
              ))}
              {(inputTextFields.length === 0 || Object.keys(restInput).length > 0) && (
                <pre className="max-h-60 overflow-auto rounded bg-[var(--panel-2)] p-2 font-mono text-xs scroll-thin">
                  {safePrettyJson(restInput)}
                </pre>
              )}
            </div>
          )}
          {result && (
            <div className="px-3 pb-2">
              <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">
                {status === "notrun"
                  ? result.rejected
                    ? "rejected"
                    : "not run"
                  : result.isError
                    ? "error"
                    : "result"}
              </div>
              <pre
                className={cn(
                  "max-h-80 overflow-auto rounded bg-[var(--panel-2)] p-2 font-mono text-xs scroll-thin",
                  result.isError && status !== "notrun" && "text-red-400",
                  status === "notrun" && "text-[var(--muted)]",
                )}
              >
                {/* CC 2.1.337 — a coloured command (`FORCE_COLOR`, `--color=always`)
                    shows as text, not `[31m…[0m`. Display only: the stored
                    result is the engine's. */}
                {stripAnsi(result.content)}
              </pre>
            </div>
          )}
          {resourceLinks && resourceLinks.length > 0 && (
            <div data-testid="tool-call-resource-links" className="px-3 pb-2">
              <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">
                files returned
              </div>
              <ul className="space-y-0.5">
                {resourceLinks.map((link) => (
                  <li
                    key={link.uri}
                    className="flex items-center gap-1.5 truncate font-mono text-xs text-[var(--muted)]"
                    title={link.description ?? link.uri}
                  >
                    <Paperclip className="h-3 w-3 shrink-0" />
                    {link.title ?? link.name}
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
