"use client";

import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useSearchParams } from "next/navigation";
import { useNavIntentRouter } from "@/lib/client/nav-intent";
import { SideNav } from "@/components/nav/SideNav";
import { StatusLine } from "@/components/chat/StatusLine";
import { LoadingBar } from "@/components/chat/LoadingBar";
import { MessageList } from "@/components/chat/MessageList";
import { TodosBanner } from "@/components/chat/TodosBanner";
import { TodosAutoClearedToast } from "@/components/chat/TodosAutoClearedToast";
import { GoalBanner } from "@/components/chat/GoalBanner";
import { useGoalBannerHidden } from "@/lib/client/useGoalBannerHidden";
import { RecapBanner } from "@/components/chat/RecapBanner";
import { FeedbackBanner } from "@/components/chat/FeedbackBanner";
import { SessionRecapBanner } from "@/components/chat/SessionRecapBanner";
import { useAwayRecap } from "@/lib/client/useAwayRecap";
import {
  OpusOverloadNudgePanel,
  OPUS_OVERLOAD_NUDGE_SONNET_TARGET,
} from "@/components/chat/OpusOverloadNudgePanel";
import { LongContextCreditsPanel } from "@/components/chat/LongContextCreditsPanel";
import { AuthFailedPanel } from "@/components/chat/AuthFailedPanel";
import { TokenExpiringPanel } from "@/components/chat/TokenExpiringPanel";
import { FastModeNoticePanel } from "@/components/chat/FastModeNoticePanel";
import { ModelSwitchNoticePanel } from "@/components/chat/ModelSwitchNoticePanel";
import { AutoModeOffNoticePanel } from "@/components/chat/AutoModeOffNoticePanel";
import { ModeChangeRefusedNoticePanel } from "@/components/chat/ModeChangeRefusedNoticePanel";
import { ModelChatCommandNoticePanel } from "@/components/chat/ModelChatCommandNoticePanel";
import { AdvisorDisabledNoticePanel } from "@/components/chat/AdvisorDisabledNoticePanel";
import { ClearedFromBanner } from "@/components/chat/ClearedFromBanner";
import { SkippedSessionNotice } from "@/components/chat/SkippedSessionNotice";
import { OpenElsewhereNotice } from "@/components/chat/OpenElsewhereNotice";
import { MemoryIndexLimitNotice } from "@/components/chat/MemoryIndexLimitNotice";
import { PromptInput } from "@/components/chat/PromptInput";
import { PermissionPrompt } from "@/components/chat/PermissionPrompt";
import { McpElicitationPrompt } from "@/components/chat/McpElicitationPrompt";
import { AskUserQuestionPrompt } from "@/components/chat/AskUserQuestionPrompt";
import { QueueIndicator } from "@/components/chat/QueueIndicator";
import { PromptSuggestions } from "@/components/chat/PromptSuggestions";
import { BackgroundTasksPanel } from "@/components/panels/BackgroundTasksPanel";
import type { PermissionMode } from "@anthropic-ai/claude-agent-sdk";
import { nextPermissionMode } from "@/components/chat/ModeSelector";
import { useDisableAutoMode } from "@/lib/client/useDisableAutoMode";
import { useEmojiCompletionEnabled } from "@/lib/client/useEmojiCompletionEnabled";
import { useSpellcheckEnabled } from "@/lib/client/useSpellcheckEnabled";
import { useProseMaxWidth } from "@/lib/client/useProseMaxWidth";
import { useClockOptions } from "@/lib/client/useClockOptions";
import { usePromptCacheTtl } from "@/lib/client/usePromptCacheTtl";
import { PROMPT_CACHE_TTL_MS, resolvePromptCacheTtl } from "@/lib/shared/prompt-cache";
import { useShowMessageTimestamps } from "@/lib/client/useShowMessageTimestamps";
import { MessageTimestampsProvider } from "@/lib/client/message-timestamps-context";
import { ClockOptionsProvider } from "@/lib/client/clock-options-context";
import { StreamDisconnectedProvider } from "@/lib/client/stream-status-context";
import { ComposerDraftProvider } from "@/lib/client/composer-draft-context";
import { TranscriptFindProvider } from "@/lib/client/transcript-find-context";
import { useReducedMotionSetting } from "@/lib/client/useReducedMotionSetting";
import { HelpOverlay } from "@/components/overlays/HelpOverlay";
import { helpTopic, isGoalClear, isHelpRequest } from "@/lib/shared/slash-help";
import { goalCommandWithImages, planGoalSubmit } from "@/lib/shared/goal-dispatch";
import { normalizePathArg } from "@/lib/shared/slash-path-arg";
import { SkillsOverlay } from "@/components/overlays/SkillsOverlay";
import { CostOverlay } from "@/components/overlays/CostOverlay";
import { DiffOverlay } from "@/components/overlays/DiffOverlay";
import { diffRefreshToken } from "@/lib/shared/diff-overlay";
import { waitingPromptAnnouncement } from "@/lib/shared/waiting-prompt-announcement";
import { MobileQrOverlay } from "@/components/overlays/MobileQrOverlay";
import { forkConfirmation, type ForkWorktreeInfo } from "@/lib/shared/fork-worktree";
import { forkFailedMessage } from "@/lib/shared/forkable-uuid";
import { OutputStyleOverlay } from "@/components/overlays/OutputStyleOverlay";
import { StatusOverlay } from "@/components/overlays/StatusOverlay";
import { RenameOverlay } from "@/components/overlays/RenameOverlay";
import { ContextOverlay } from "@/components/overlays/ContextOverlay";
import { PlanModeBanner } from "@/components/chat/PlanModeBanner";
import { PlanOverlay } from "@/components/overlays/PlanOverlay";
import { WorktreesOverlay } from "@/components/overlays/WorktreesOverlay";
import type { AttachedImage, SendResult, SessionInfo } from "@/lib/client/types";
import { useSession } from "@/lib/client/use-session";
import { openTabsUrl } from "@/lib/client/open-tabs-scope";
import { isTypingTarget, matchBinding, useBindingPlatform, useShortcut } from "@/lib/client/shortcuts";
import { useClaudius, useElectronAction, useElectronSubscription } from "@/lib/client/useElectron";
import { ChatPaneContext, type ChatPane, type ChatPaneVariant } from "@/lib/client/chat-pane";
import {
  pickSplitCandidate,
  resolveTabSelect,
  useSplitView,
  type SplitPaneId,
} from "@/lib/client/split-view";
import { dockChatWindow, openChatWindow, useDockTarget } from "@/lib/client/chat-window";
import { ChatPaneHeader } from "@/components/chat/ChatPaneHeader";
import { SplitDivider } from "@/components/chat/SplitDivider";
import { parseAskQuestions, type AskAnswer, type AskQuestion } from "@/lib/shared/events";
import { useLimits } from "@/lib/client/useLimits";
import { CapBreachBanner } from "@/components/chat/CapBreachBanner";
import { TranscriptSearch } from "@/components/chat/TranscriptSearch";
import {
  SessionTabs,
  activeTabStatus,
  clampReorderTarget,
  normalizePinnedOrder,
  reorderArray,
  tabLabelFor,
  type TabStatus,
} from "@/components/chat/SessionTabs";
import { TabClaimBanner } from "@/components/chat/TabClaimBanner";
import { BashViewer } from "@/components/panels/BashViewer";
import { ClaudiusMark } from "@/components/brand/ClaudiusMark";
import type { BackgroundBash } from "@/lib/client/types";
import { isFindChord } from "@/lib/client/composer-keys";

function todayKey(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/**
 * Render a resurrected AskUserQuestion submission as a single follow-up
 * prompt. The SDK's permission stream for the original tool_use already
 * closed (typically with `Aborted`), so we can't deliver the answer back
 * through `submitAskAnswer` — instead we frame it as a user message that
 * quotes each question + the user's pick. Keeping the question text inline
 * gives the model the same context it had at the time of the ask.
 */
function formatAskAsPrompt(questions: AskQuestion[], answers: AskAnswer[]): string {
  const lines: string[] = [];
  for (let i = 0; i < questions.length; i++) {
    const q = questions[i]!;
    const a = answers[i] ?? {};
    const picks: string[] = [];
    if (a.selected && a.selected.length > 0) picks.push(...a.selected);
    else if (a.label != null && a.label !== "") picks.push(a.label);
    if (a.custom && a.custom.trim()) picks.push(`Other: ${a.custom.trim()}`);
    const answerText = picks.length > 0 ? picks.join(", ") : "(declined)";
    lines.push(`> ${q.question}`);
    lines.push(answerText);
    if (i < questions.length - 1) lines.push("");
  }
  return lines.join("\n");
}
import { useContextWatcher, type ContextSummary } from "@/lib/client/useContextWatcher";
import {
  shouldShowContextWarning,
  useContextWarningPct,
} from "@/lib/client/useContextWarning";
import { ContextWarningBanner } from "@/components/chat/ContextWarningBanner";
import { contextWarningReading } from "@/lib/shared/context-warning-reading";
import { ResumeFromSummaryPanel } from "@/components/chat/ResumeFromSummaryPanel";
import { useResumeFromSummaryEnabled } from "@/lib/client/useResumeFromSummary";
import { lastActivityAt, staleResumeOffer } from "@/lib/shared/resume-from-summary";
import { useNotificationsContext } from "@/components/notifications/NotificationsProvider";
import { findListedSlashCommand, findSlashCommand, isMcpPromptHead, isSlashCommandHead, resolveFastCommandArgs, userCommandOwnsAlias, userCommandShadowsBuiltin } from "@/lib/shared/slash-commands";
import { renameToastText } from "@/lib/shared/rename-warning";
import { messageSubagentDraft } from "@/lib/client/open-task";

/** Long enough to read the CC 2.1.319 "may not last" rename warning. */
const WARNING_TOAST_MS = 6000;
import { OPEN_ADVISOR_PICKER_EVENT, requestOpenModelPicker } from "@/lib/client/model-picker-events";
import { useSdkCommands } from "@/lib/client/useSdkCommands";
import { parseEffortArgs } from "@/lib/shared/effort-flags";
import { effortToastText } from "@/lib/shared/effort-wait-note";
import {
  PROMPT_COLOR_NAMES,
  PROMPT_COLOR_RESET_WORDS,
  isPromptColorName,
  resolvePromptColor,
  type PromptColorName,
} from "@/lib/shared/prompt-colors";
import { DEFAULT_TIPS, selectClientTips } from "@/lib/shared/tips";
import { badgeAdvisorLabel, resolveAdvisorCommandArg } from "@/lib/shared/advisor";
import { describeReloadPluginsResult } from "@/lib/shared/reload-plugins";
import { scheduledLoopCancelPrompt } from "@/lib/shared/stop-self-paced-loop";
import {
  buildPromptHistoryEntries,
  type LiftedPromptEntry,
  type SentPromptEntry,
} from "@/lib/shared/prompt-history";
import { useWorkspaces } from "@/lib/client/useWorkspaces";
import { useVerbose } from "@/lib/client/useVerbose";
import { useFocusMode } from "@/lib/client/useFocusMode";
import { useTabPlacement } from "@/lib/client/useTabPlacement";
import { useStartupCount } from "@/lib/client/useStartupCount";
import { useTipLastShown } from "@/lib/client/useTipLastShown";

type OverlayKind = "help" | "skills" | "cost" | "status" | "rename" | "context" | "worktrees" | "diff" | "output-style" | "mobile" | null;

/**
 * Per-command toast for slash commands the registry classifies as `external`
 * — i.e. they're advertised in the picker but belong to the terminal CLI,
 * the hosted claude.ai surface, or another app entirely. The picker shows
 * them so users discover the feature exists; this map explains *why* hitting
 * them here doesn't do anything. Fallback below is generic.
 *
 * `/tui` is the most explicit because it's the one users instinctively reach
 * for when they want a "different UI" — the irony is that Claudius IS the
 * UI; there's no other renderer to switch to.
 *
 * NB: this map intentionally shrunk. Most of the 17 originally-external
 * commands flipped to native handlers (see `slash-commands.ts` and the cases
 * in `runNative` below) — `/voice` and `/tui` are the only survivors. Don't
 * re-add an entry here when promoting a command to native, or you'll create
 * dead-code that disagrees with the dispatcher.
 */
const EXTERNAL_SLASH_MESSAGE: Record<string, string> = {
  tui: "Claudius IS the UI — /tui switches between renderers in the terminal and has nowhere to switch to here",
  voice: "/voice is the terminal CLI's voice dictation mode",
};

/**
 * Canonical URLs used by the platform / integration slash commands. Centralised
 * so a future rename is a single-touch update. Each URL was probed live before
 * being added; the comment notes provenance so a future maintainer can re-verify.
 *
 *  - `claudiusReleases`:  download link reused from `components/chrome/WebDesktopBanner.tsx`
 *  - `upgradePlan`:       `UPGRADE_PLAN_URL` in `components/chat/RateLimitHitPanel.tsx`
 *  - `claudeCodeIssues`:  `FALLBACK_URL` in `components/chat/FeedbackBanner.tsx`
 *  - `githubApp`:         confirmed live — the Claude GitHub App install page
 *  - `slackApp`:          confirmed live — the "Claude for Slack" install page
 *  - `mobileApp`:         confirmed live (the older `claude.ai/download` 301s here)
 *  - `stickers`:          the canonical Claude Code merch store on Sticker Mule.
 *                         The terminal CLI's /stickers is an interactive shipping
 *                         form which we can't render in chat, so we link the store.
 *  - `webSetupDocs`:      the documented entry for Claude Code on the web. The
 *                         CLI's /web-setup is an interactive OAuth dance with no
 *                         static landing page, so we send users to the docs that
 *                         walk through the setup.
 *
 * NB: `/passes` is NOT in this map — it generates per-account codes server-side
 * (MAX-plan feature) and is SDK-forwarded. See `slash-commands.ts`.
 */
const SLASH_LINKS = {
  claudiusReleases: "https://github.com/filipegarcia/claudius/releases",
  upgradePlan: "https://claude.ai/upgrade/max",
  claudeCodeIssues: "https://github.com/anthropics/claude-code/issues",
  githubApp: "https://github.com/apps/claude",
  slackApp: "https://claude.com/slack",
  mobileApp: "https://claude.com/download",
  stickers: "https://www.stickermule.com/claudecode",
  webSetupDocs: "https://code.claude.com/docs/en/claude-code-on-the-web",
  gitlabCiDocs: "https://code.claude.com/docs/en/gitlab-ci-cd",
} as const;

/** Open a URL in a new tab. Works in both the browser and Electron — the
 * Electron main process registers a `window.open` handler that routes
 * external URLs to `shell.openExternal`, so the same call site is correct
 * in both runtimes. `noopener,noreferrer` matches the rest of the codebase.
 */
function openExternalUrl(url: string): void {
  if (typeof window !== "undefined") window.open(url, "_blank", "noopener,noreferrer");
}

/**
 * The chat surface — shared by the workspace chat route (`/[workspaceId]`) and
 * the customization chat route (`/customize/[id]/chat`). The `kind`/`id`/`cwd`
 * context props replace the old `useParams<{workspaceId}>` identity read so the
 * same component serves both. For a customization there is no Workspace record,
 * so `cwd` carries the mirror src dir (used for the foreign-session filters) and
 * `activeWorkspace` stays null.
 */
export type ChatSurfaceContext = {
  kind: "workspace" | "customization";
  /** workspace id or customization id, depending on `kind`. */
  id: string;
  /** Customization mirror src dir; null for a workspace (derived from the store). */
  cwd: string | null;
};

/**
 * Wiring between the main chat and the split-view pane it hosts. Only the
 * main ChatSurface renders a `variant="split"` ChatSurface, and passes this.
 */
export type SplitPaneBinding = {
  /**
   * Session the main chat wants this pane to show. Null only for a split
   * opened on a brand-new session (nothing else was open to show), which the
   * pane creates on mount. Changing it switches the pane in place.
   */
  sessionId: string | null;
  /** Whether this pane receives window-level keys / composer focus. */
  active: boolean;
  /**
   * Take the session's write lock if another subscriber still holds it right
   * after opening. True when the user explicitly put the session here; false
   * when the split is restored on reload (it must not steal from another tab).
   */
  claimOnOpen: boolean;
  /** The pane bound a session the main chat didn't ask for (/clear, fork, …). */
  onSessionChange: (id: string) => void;
  /** Live status / title for the pane's tab in the main strip. */
  onInfo: (info: { id: string; status: TabStatus; title: string | null }) => void;
  onClose: () => void;
  onPopOut: (id: string) => void;
};

type ChatSurfaceProps = ChatSurfaceContext & {
  /**
   * `"main"` (default) — the window's chat with tab strip and rails.
   * `"split"` — the second pane of the split view (rendered by the main chat).
   * `"window"` — a detached single-chat window (`/<wks>/chat?session=…`).
   */
  variant?: ChatPaneVariant;
  split?: SplitPaneBinding;
};

/** Window a claimed write lock may still be taken over after opening a session. */
const CLAIM_WINDOW_MS = 10_000;

export default function ChatSurface({
  kind,
  id: contextId,
  cwd: contextCwd,
  variant = "main",
  split,
}: ChatSurfaceProps) {
  const isMain = variant === "main";
  const isSplitPane = variant === "split";
  const isWindow = variant === "window";
  // For a customization, pass the mirror src dir so fresh sessions land there
  // without depending on the active-customization cookie. Workspaces pass null
  // and let the server resolve cwd from the active-workspace cookie.
  const session = useSession({
    defaultCwd: kind === "customization" ? contextCwd : null,
    // The split pane runs its own session, fully off the URL (see useSession).
    pane: isSplitPane ? { sessionId: split?.sessionId ?? null } : null,
    // A detached window opened without ?session= must not resume the main
    // window's active tab (that session is already live there).
    restoreLastActive: !isWindow,
    // Scope the last-active lookup and fresh-session cwd to this page's own
    // workspace / customization, not the shared active-context cookie.
    context: { kind, id: contextId },
  });
  // ── Split view (main chat only) ───────────────────────────────────────
  // The remembered split session + pane ratio (see lib/client/split-view.ts).
  // Which session is *actually* shown in the split pane is derived further
  // down, once the tab strip has hydrated (`splitId`).
  const splitView = useSplitView(isMain ? contextId : "");
  // The pane keyboard shortcuts / composer focus go to while split is open.
  const [focusedPane, setFocusedPane] = useState<SplitPaneId>("primary");
  // Live mirror of the derived `splitId` for event handlers declared above it.
  const splitIdRef = useRef<string | null>(null);
  // The tab the main pane was last asked to switch to from the strip. While
  // that switch is in flight `session.sessionId` is null, so this is the only
  // record of where the main pane is heading (see `popOutSession`).
  const primaryTargetRef = useRef<string | null>(null);
  // Live mirror of `paneActive` (derived below) for the window-level key
  // handlers: with the split open, only the pane the user is working in acts
  // on Cmd+F, Shift+Tab, etc.
  const paneActiveRef = useRef(true);
  // Pushes record a navigation intent so use-session's `?session=` writer
  // doesn't clobber them (native slash commands push right after a bind).
  const router = useNavIntentRouter();
  const [rewindingUuid, setRewindingUuid] = useState<string | null>(null);
  // Tracks the session this one was cleared from (set by /clear or the header
  // Clear button). Drives the ClearedFromBanner so the user can undo a /clear
  // by running /rewind in the fresh empty session. Scoped to the browser tab
  // (sessionStorage) — survives page refresh within the same tab.
  // Seeded during the initial render via `lastClearedSessionId` latch (same
  // "adjust state during rendering" pattern used for `lastAddedKey` etc.) so
  // the linter's react-hooks/set-state-in-effect rule is satisfied.
  const [clearedFromSessionId, setClearedFromSessionId] = useState<string | null>(null);
  const [lastClearedSessionId, setLastClearedSessionId] = useState<string | null>(null);
  const [overlay, setOverlay] = useState<OverlayKind>(null);
  // CC 2.1.326 — the command `/help <command>` / `/<command> --help` asked about.
  const [helpTopicName, setHelpTopicName] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  // Per-session prompt-bar accent (`/color`). Stored keyed by the session it
  // belongs to so the displayed color resets to the theme default the instant
  // a different tab is active — without a synchronous setState on switch. The
  // hex is resolved when passed to the composer; the name is persisted
  // server-side in the session `state` blob and refetched on switch.
  const [promptColor, setPromptColor] = useState<{
    sessionId: string | null;
    name: PromptColorName | null;
  }>({ sessionId: null, name: null });
  const activePromptColor =
    promptColor.sessionId === session.sessionId ? promptColor.name : null;
  // "Resurrected" ask — the user clicked the Reopen pill on a historic /
  // errored AskUserQuestion row whose permission stream had already closed
  // server-side. We can't route an answer back through the SDK (it received
  // a deny tool_result and moved on), so submitting here sends the choices
  // as a regular follow-up user message via `handleSend`.
  const [resurrectedAsk, setResurrectedAsk] = useState<
    | {
        /** Synthetic requestId — used only by the modal's local state. */
        requestId: string;
        toolUseId: string;
        questions: AskQuestion[];
      }
    | null
  >(null);
  // Context-window warning banner. The threshold is a browser-local pref
  // (mirrors useRateLimitWarning); when the active session's context usage
  // crosses it we surface a warning + one-click Compact above the composer.
  const { value: contextWarningPct } = useContextWarningPct();
  // Bumped after a manual compaction so the watcher re-polls promptly instead
  // of re-showing a stale, still-high percentage until the next idle poll.
  const [ctxRefreshSignal, setCtxRefreshSignal] = useState(0);
  // U23b — no poll on a resting tab: `/context` resumes the session
  // server-side (`getOrResumeSession`), spawning the CLI the rest avoids.
  const ctxSummary = useContextWatcher(
    session.resting ? null : session.sessionId,
    session.pending,
    ctxRefreshSignal,
  );
  // CC 2.1.287 — the SDK's rich command list (carries the `builtin` flag), used
  // to let a user/project/plugin command shadow a same-named built-in dialog.
  const sdkCommands = useSdkCommands(session.sessionId);

  // Load this session's saved prompt color on switch. `activePromptColor`
  // already shows the theme default for any session we haven't recorded, so no
  // synchronous reset is needed here — we only write once the fetch resolves.
  useEffect(() => {
    const id = session.sessionId;
    if (!id) return;
    const controller = new AbortController();
    fetch(`/api/sessions/${id}/prompt-color`, { signal: controller.signal })
      .then((res) => (res.ok ? (res.json() as Promise<{ color?: string | null }>) : null))
      .then((data) => {
        const name = data?.color && isPromptColorName(data.color) ? data.color : null;
        // Don't clobber a value already set for this session. If the user ran
        // `/color` (optimistic setPromptColor) while this bind-load was in
        // flight, its response — carrying the *pre-set* saved color — would
        // otherwise land late and revert the border. The only way `prev`
        // already holds THIS session's id here is such a mid-flight user set,
        // so defer to it; the load only seeds sessions we haven't recorded.
        setPromptColor((prev) => (prev.sessionId === id ? prev : { sessionId: id, name }));
      })
      .catch(() => {});
    return () => controller.abort();
  }, [session.sessionId]);

  // Hydrate `clearedFromSessionId` from sessionStorage when the active session
  // changes. Written by the /clear handler (and the header Clear button) after
  // `createNewSession()` resolves with the new session id. Cleared when the
  // user rewinds or explicitly dismisses the banner.
  // Uses the render-time "store previous props" pattern (like `lastAddedKey`)
  // rather than a useEffect to satisfy react-hooks/set-state-in-effect.
  if (lastClearedSessionId !== session.sessionId) {
    setLastClearedSessionId(session.sessionId);
    const stored =
      session.sessionId && typeof window !== "undefined"
        ? window.sessionStorage.getItem(`cleared:${session.sessionId}`)
        : null;
    setClearedFromSessionId(stored);
  }

  // "Where were we?" auto-recap — fires when the user returns to this tab
  // after a long blur (≥5 min). The settings gate and multi-tab dedupe live
  // on the server; this hook only signals the *intent*. Disabled when no
  // session is bound (a recap against nothing would just no-op anyway, but
  // skipping the listener is cheaper) and when there's typed-but-unsent
  // text in the composer (we never interrupt the user mid-sentence).
  useAwayRecap({
    enabled: !!session.sessionId,
    requestRecap: session.requestRecap,
    getHasDraft: () => {
      // Read the composer textarea live — the PromptInput uses a stable
      // testid that the focus helper in RecapBanner already relies on, so
      // we can lean on it here too. A null/whitespace-only value counts as
      // "no draft" so a freshly-cleared composer doesn't suppress the recap.
      if (typeof document === "undefined") return false;
      const el = document.querySelector<HTMLTextAreaElement>(
        '[data-testid="prompt-input"]',
      );
      return !!el?.value?.trim();
    },
  });
  // True while a /compact fired from the banner (or the StatusLine button) is
  // running; drives the banner's "Compacting…" indicator (elapsed timer +
  // animated bar). The SDK exposes no compaction-progress fraction, so we show
  // honest elapsed time rather than a fabricated percentage.
  const [compacting, setCompacting] = useState(false);
  // Suppresses the banner during the brief window between compaction finishing
  // and the watcher re-polling the now-lower percentage, so it doesn't flash
  // back as "still N% full" right after a successful compact.
  const [ctxSettling, setCtxSettling] = useState(false);
  // Chat verbosity — per-workspace default, persisted via PATCH on the
  // active workspace. The hook initialises from a localStorage cache so the
  // chat renders at the right level on first paint, then reconciles with
  // the server. Selector lives in the StatusLine (chat header).
  const { items: workspaceItems } = useWorkspaces();
  // The page is mounted under `/[workspaceId]/...`, so the URL is the
  // authoritative source for "which workspace is active on THIS page" —
  // synchronous, never stale. We deliberately don't use `useWorkspaces`'s
  // cookie-derived `activeId` here: it can lag the URL (e.g. right after
  // `create()` sets activeId optimistically while the cookie still points at
  // the previous workspace, or during the brief gap before the proxy syncs
  // the cookie on a fresh deeplink). The lag used to leak foreign sessions
  // into the picker — see the strict `pickerSessions` filter below for the
  // counterpart invariant. Mirrors the URL-over-cookie rule the sessions
  // list page already uses (`app/[workspaceId]/sessions/page.tsx`).
  // Identity comes from the context props (set by the route wrapper), not the
  // URL params — so this component serves both /[workspaceId] and
  // /customize/[id]/chat. For a customization there is no Workspace record.
  const activeWorkspaceId = kind === "workspace" ? contextId : null;
  const activeWorkspace =
    workspaceItems.find((w) => w.id === activeWorkspaceId) ?? null;
  // The root dir used for foreign-session filtering. A workspace uses its
  // rootPath; a customization uses the mirror src dir passed in `cwd`.
  const contextRoot = kind === "customization" ? contextCwd : (activeWorkspace?.rootPath ?? null);
  // Within-session latch for the "make Plan Mode sticky" spinner-tip nudge —
  // the client-side analog of the Claude Code TUI's `H.lastPlanModeUse`. Once
  // we observe `permissionMode === "plan"`, the flag stays true for the rest
  // of this session so the nudge keeps surfacing even after the user has
  // already left Plan Mode (which is the moment the nudge is most useful).
  // Resets when the session id changes. Uses the "adjusting state during
  // rendering" pattern from the React docs rather than a setState-in-effect
  // so the latch flips synchronously with the observed mode change.
  const [planModeUsed, setPlanModeUsed] = useState(false);
  const [planModeLatchSessionId, setPlanModeLatchSessionId] = useState(session.sessionId);
  if (planModeLatchSessionId !== session.sessionId) {
    setPlanModeLatchSessionId(session.sessionId);
    setPlanModeUsed(session.permissionMode === "plan");
  } else if (session.permissionMode === "plan" && !planModeUsed) {
    setPlanModeUsed(true);
  }
  const verbose = useVerbose(contextId);
  // Focus mode — a global, remembered three-level toggle (off → focus → zen).
  // "focus" hides the nav-icon rail + right BackgroundTasksPanel and forces
  // ultra-compact chat; "zen" additionally hides the workspace rail and all
  // header controls but the toggle. The verbose override is read-only over the
  // stored per-workspace level (see `effectiveVerbose`) so exiting restores the
  // user's saved verbosity.
  const { focusLevel, isFocus, isZen, cycleFocus, setFocusLevel } = useFocusMode();
  // IntelliJ-style "Tab placement" for the session strip (top / left / right).
  // Per-browser; switchable from the strip's right-click menu or Settings.
  const { placement: tabPlacement, setPlacement: setTabPlacement } = useTabPlacement();
  const effectiveVerbose = isFocus ? "ultra-compact" : verbose.verbose;
  // Per-browser launch counter for first-run tip gating. `< 10` mirrors the
  // Claude Code TUI's `numStartups < 10` first-run gate on the `/powerup`
  // onboarding nudge — bumped once per chat-page load (see useStartupCount).
  const startupCount = useStartupCount();
  // CC 2.1.247 (G6) — per-tip cooldown bookkeeping for spinner tips.
  const { lastShownAt: tipLastShownAt } = useTipLastShown();
  const [draftInjection, setDraftInjection] = useState<
    {
      token: number;
      text: string;
      images?: AttachedImage[];
      mode?: "replace" | "append";
      recalled?: boolean;
      // CC 2.1.334 — keep a non-empty draft and append (Edit & retry).
      keepDraft?: boolean;
    } | undefined
  >(undefined);
  const draftTokenRef = useRef(0);
  // CC 2.1.345 — transcript cards (the Workflow card's Resume) prefill this
  // pane's composer through ComposerDraftProvider; PromptInput focuses it.
  const injectComposerDraft = useCallback((text: string) => {
    draftTokenRef.current += 1;
    setDraftInjection({ token: draftTokenRef.current, text });
  }, []);
  const limits = useLimits(session.cwd);
  // Auto mode escape hatch (Claude Code TUI parity, 2.1.207's
  // `disableAutoMode` setting). Hides "Auto" from the ModeSelector dropdown
  // and skips it in the Shift+Tab cycle below; the server independently
  // enforces the same gate in `Session.setPermissionMode`.
  const autoModeDisabled = useDisableAutoMode(session.cwd);
  const disabledPermissionModes = useMemo<PermissionMode[] | undefined>(
    () => (autoModeDisabled ? ["auto"] : undefined),
    [autoModeDisabled],
  );
  // :shortcode: emoji autocomplete (Claude Code 2.1.217 parity), gated by the
  // user-scope `emojiCompletionEnabled` setting.
  const emojiCompletionEnabled = useEmojiCompletionEnabled(session.cwd);
  // Prompt-input spellcheck underline (Claude Code 2.1.235 parity), gated by
  // the user-scope `spellcheck` setting.
  const spellcheckEnabled = useSpellcheckEnabled(session.cwd);
  // CC 2.1.282 (F3) — cap prose width to the user-scope `maxProseWidth`
  // setting. Published as `--prose-max-width` on the chat area so the Markdown
  // prose renderers inherit it; tables/code opt out and keep full width. Null
  // when unset → the variable isn't set → prose fills the full chat column.
  const proseMaxWidth = useProseMaxWidth(session.cwd);
  // CC 2.1.257 (F4) — resolve `timeFormat`/`timeZone` once and share via
  // context so every message-bubble timestamp and the StatusLine turn-end
  // clock honor the user's clock settings.
  const clockOptions = useClockOptions(session.cwd);
  // CC 2.1.347 — explicit user-scope `promptCacheTtl` (null = auto) for the
  // StatusLine's "cache Nm" chip.
  const promptCacheTtlSetting = usePromptCacheTtl(session.cwd);
  // CC 2.1.290 — user-scope `showMessageTimestamps` (default on).
  const showMessageTimestamps = useShowMessageTimestamps(session.cwd);
  // CC 2.1.287 (F9) — force reduced motion when the setting is on (the OS
  // media query is honored independently in globals.css).
  useReducedMotionSetting(session.cwd);

  // Compute breach state. The override is keyed by `session:<id>:<today>` so
  // it lifts the cap only for the current calendar day, per the spec.
  const sessionCapUsd = limits.state?.limits.sessionUsd ?? 0;
  const sessionSpentUsd = session.usage?.totalCostUsd ?? 0;
  const overrideKey = session.sessionId
    ? `session:${session.sessionId}:${todayKey()}`
    : null;
  const sessionOverridden = !!(overrideKey && limits.state?.overrides[overrideKey]);
  const capBreached =
    sessionCapUsd > 0 && sessionSpentUsd >= sessionCapUsd && !sessionOverridden;

  // One-shot audit log when the cap first trips.
  const auditedSessionRef = useRef<string | null>(null);
  useEffect(() => {
    if (!capBreached || !session.sessionId) return;
    if (auditedSessionRef.current === session.sessionId) return;
    auditedSessionRef.current = session.sessionId;
    void limits.audit({
      ts: new Date().toISOString(),
      kind: "breach",
      scope: "session",
      target: session.sessionId,
      capUsd: sessionCapUsd,
      spentUsd: sessionSpentUsd,
    });
  }, [capBreached, session.sessionId, sessionCapUsd, sessionSpentUsd, limits]);

  const onOverride = useCallback(async () => {
    if (!session.sessionId) return;
    if (!(await limits.setOverride(session.sessionId, true))) return;
    void limits.audit({
      ts: new Date().toISOString(),
      kind: "override",
      scope: "session",
      target: session.sessionId,
      capUsd: sessionCapUsd,
      spentUsd: sessionSpentUsd,
      overrideDay: todayKey(),
    });
  }, [session.sessionId, sessionCapUsd, sessionSpentUsd, limits]);

  // Electron right-click → "Start New Chat With Selection": main pushes
  // the selection text over `chat:new-with-text`; we react by spawning a
  // new session and seeding its composer with the text (NOT auto-sending).
  // The page-level subscription is fine for the common case (user
  // right-clicks on a message in the chat pane). For right-clicks on
  // non-chat pages the IPC arrives but no handler is registered — V1
  // scope; can lift the listener to the global handler later if needed.
  // See `electron/ipc/context-menu.ts`.
  const claudiusBridge = useClaudius();
  const createNewSessionWithDraftAction = session.createNewSessionWithDraft;
  // Main chat only: a detached window or split pane starting a new chat would
  // replace the chat it exists to show.
  useElectronSubscription<string>(
    isMain ? claudiusBridge?.chat.onNewWithText : null,
    useCallback(
      (text: string) => {
        if (typeof text !== "string" || text.length === 0) return;
        void createNewSessionWithDraftAction(text);
      },
      [createNewSessionWithDraftAction],
    ),
  );

  // Electron right-click → "Append Selection to Current Chat": append the
  // selection onto the existing composer via the draftInjection contract.
  // No session creation — stays on the active tab. PromptInput honours
  // `mode: "append"` to join onto whatever the user already typed instead
  // of clobbering it.
  // Not in a split pane — both panes share the window's webContents, so the
  // main chat's composer takes it (a detached window has its own).
  useElectronSubscription<string>(
    isSplitPane ? null : claudiusBridge?.chat.onAppendToComposer,
    useCallback((text: string) => {
      if (typeof text !== "string" || text.length === 0) return;
      draftTokenRef.current += 1;
      setDraftInjection({
        token: draftTokenRef.current,
        text,
        mode: "append",
      });
    }, []),
  );

  // ?new=1 on the URL means "the user clicked Chat — give me a new session."
  // The boot effect in useSession handles this on initial mount, but a click
  // from the chat page to itself is a same-route navigation and won't remount,
  // so we also watch the URL reactively here.
  const searchParams = useSearchParams();
  // URL params belong to the window's main chat (or the detached window's
  // only chat) — a split pane never reads them.
  const newParam = isMain ? searchParams?.get("new") : null;
  const consumedNewRef = useRef(false);
  const createNewSessionAction = session.createNewSession;
  useEffect(() => {
    if (newParam !== "1") {
      consumedNewRef.current = false;
      return;
    }
    if (consumedNewRef.current) return;
    consumedNewRef.current = true;
    // Strip ?new and the stale ?session= so refresh doesn't loop.
    const url = new URL(window.location.href);
    url.searchParams.delete("new");
    url.searchParams.delete("session");
    url.searchParams.delete("at");
    window.history.replaceState(null, "", url.toString());
    void createNewSessionAction();
  }, [newParam, createNewSessionAction]);

  // Reactive ?session= watcher. Same problem as ?new=1: when an in-app link
  // (e.g. the notifications drawer's "jump to session" or the OS-toast
  // click) does `router.push("/?session=B")` while we're already on `/`,
  // the page doesn't remount and useSession's boot effect doesn't re-run,
  // so the URL ends up pointing at session B while we're still wired to
  // session A. Watch the param reactively and call switchSession when it
  // drifts away from the active id. Guard against the boot-time race where
  // sessionId is still null — useSession's boot effect will pick the right
  // session up via the initial URL read.
  //
  // IMPORTANT: `activeSessionId` is read via a ref so it is NOT a dep of the
  // effect. Otherwise tab clicks (which call `session.switchSession(B)` →
  // `bindToSession` → `window.history.replaceState`) update the state but
  // NOT Next.js's searchParams (replaceState is invisible to useSearchParams).
  // The effect would then re-fire when `activeSessionId` advances to B, see
  // `sessionParam` still at the stale "A", and immediately switch back to A
  // — i.e. silently revert the user's tab click. Reacting only to URL
  // changes preserves the original "URL push from notifications" use case
  // without fighting the in-app tab switcher.
  const sessionParam = isSplitPane ? null : searchParams?.get("session");
  const switchSessionAction = session.switchSession;
  const activeSessionIdRef = useRef<string | null>(null);
  // Keep the ref in lock-step with the active session id, in an effect so React
  // doesn't flag a render-time ref mutation. The ref-read inside the watcher
  // effect below sees the latest value because effects run after this one.
  useEffect(() => {
    activeSessionIdRef.current = session.sessionId;
  }, [session.sessionId]);
  useEffect(() => {
    if (!sessionParam) return;
    if (!activeSessionIdRef.current) return; // boot effect handles the initial value
    if (sessionParam === activeSessionIdRef.current) return;
    switchSessionAction(sessionParam);
  }, [sessionParam, switchSessionAction]);

  // In-app "jump to session" from the notifications drawer / OS toast.
  // NotificationsProvider dispatches this CustomEvent instead of doing a
  // `router.push("/?session=B")` because the App Router's soft navigation
  // for same-pathname query-only changes doesn't reliably re-render
  // `useSearchParams` here — the URL would update but the watcher above
  // wouldn't see it and the session would never switch. Calling
  // `switchSession` directly bypasses the router entirely; its internal
  // `replaceState` keeps the URL in sync so a refresh still resumes the
  // right session.
  useEffect(() => {
    // The main chat owns jumps; a split pane or detached window switching
    // itself on a notification click would yank the chat it exists to show.
    if (!isMain) return;
    function onJump(e: Event) {
      const detail = (e as CustomEvent<{ sessionId?: string }>).detail;
      const id = detail?.sessionId;
      if (!id) return;
      if (id === activeSessionIdRef.current) return;
      // Already on screen in the split pane — just move focus there.
      if (id === splitIdRef.current) {
        setFocusedPane("split");
        return;
      }
      switchSessionAction(id);
    }
    window.addEventListener("claudius:jump-to-session", onJump);
    return () => window.removeEventListener("claudius:jump-to-session", onJump);
  }, [switchSessionAction, isMain]);

  // ?prefill=<text> | ?prefill=1 → drop a draft into the prompt input on
  // mount. Used by Customize → "Auto-fix conflicts" so the user lands in
  // chat with the composed prompt ready to send. `=1` means "look in
  // sessionStorage under claudius.autofix-draft" (avoids ballooning the
  // URL for long prompts). Anything else is the literal prefill text.
  const prefillParam = isMain ? searchParams?.get("prefill") : null;
  const consumedPrefillRef = useRef(false);
  useEffect(() => {
    if (!prefillParam) {
      consumedPrefillRef.current = false;
      return;
    }
    if (consumedPrefillRef.current) return;
    consumedPrefillRef.current = true;

    let text: string | null = null;
    if (prefillParam === "1") {
      try {
        text = sessionStorage.getItem("claudius.autofix-draft");
        sessionStorage.removeItem("claudius.autofix-draft");
      } catch {
        text = null;
      }
    } else {
      text = prefillParam;
    }

    const url = new URL(window.location.href);
    url.searchParams.delete("prefill");
    window.history.replaceState(null, "", url.toString());

    if (text && text.trim()) {
      draftTokenRef.current += 1;
      setDraftInjection({ token: draftTokenRef.current, text });
    }
  }, [prefillParam]);

  // Session tabs (IntelliJ-style) ─────────────────────────────────────────
  // Open tabs persist in the per-cwd `.claudius.db` (via /api/sessions/open-tabs)
  // so closing the browser and coming back later restores the same strip —
  // labels resolve through the existing `sessions` table, which already holds
  // custom titles. The active tab is whichever sessionId useSession is bound to.
  const [openTabs, setOpenTabs] = useState<string[]>([]);
  // Pinned tab ids (a subset of `openTabs`). Pinned tabs sort to the front of
  // the strip and survive "Close all"; the set persists in the same per-cwd
  // `ui_state` table as the open-tab list. Hydrated alongside `openTabs`.
  const [pinnedTabs, setPinnedTabs] = useState<string[]>([]);
  const pinnedSet = useMemo(() => new Set(pinnedTabs), [pinnedTabs]);
  // Gate persistence until the initial fetch has resolved — otherwise the
  // first render's empty array would PUT-and-clobber the saved list before
  // the GET comes back. See the hydration-race note in the migration file.
  const [tabsHydrated, setTabsHydrated] = useState(false);
  // Persisted max-width applied to every tab label. Hydrated alongside the
  // tab list. `null` until the first fetch resolves so SessionTabs uses its
  // built-in default rather than flashing 0.
  const [tabLabelMaxWidth, setTabLabelMaxWidth] = useState<number | null>(null);
  // Server-resolved titles for the persisted tabs, hydrated alongside
  // `openTabs`. Used as a fallback in `tabLabelFor` for tabs that aren't
  // (yet, or anymore) present in `session.sessions` — the freshest source
  // remains `session.sessions` once `refreshSessions` resolves, so renames
  // flow through normally. This patches two gaps:
  //   1. The mount-race window where `session.sessions === []` before the
  //      first `refreshSessions` call returns.
  //   2. The "out-of-recency-slice" gap: `refreshSessions` sorts the disk
  //      listing by recency and locally slices to the top 20, then only
  //      re-adds *live* sessions. A disk-only tab older than the top 20
  //      falls out of the merge and would otherwise show its id prefix
  //      until the user clicks it (and SSE delivers `session_title`).
  const [openTabTitles, setOpenTabTitles] = useState<Record<string, string>>({});
  // Every open-tabs read and write names this page's context. The server used
  // to pick the DB from the active-context cookie, which all windows share and
  // which a workspace switch, another window or a prefetched link into another
  // workspace can move — this window then loaded another workspace's strip and
  // saved its own tabs over that workspace's (see the open-tabs route).
  const tabsUrl = useMemo(() => openTabsUrl({ kind, id: contextId }), [kind, contextId]);
  // Hydrate once on mount. Main chat only: the strip (and its persisted
  // open-tab list) belongs to the main window — a split pane or detached
  // window never hydrates, so `tabsHydrated` stays false and the persist
  // effect below never PUTs from them.
  useEffect(() => {
    if (!isMain) return;
    let cancelled = false;
    (async () => {
      try {
        const res = await fetch(tabsUrl);
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const data = (await res.json()) as {
          tabs?: unknown;
          labelMaxWidth?: unknown;
          titles?: unknown;
          pinned?: unknown;
        };
        if (cancelled) return;
        const saved = Array.isArray(data.tabs)
          ? (data.tabs.filter((x) => typeof x === "string") as string[])
          : [];
        if (Array.isArray(data.pinned)) {
          setPinnedTabs(data.pinned.filter((x) => typeof x === "string") as string[]);
        }
        // Merge: server list first, then anything the auto-add effect below
        // already pushed in (e.g. the boot session id) before the fetch
        // resolved, so we don't drop the active tab.
        setOpenTabs((prev) => {
          const merged = [...saved];
          for (const id of prev) if (!merged.includes(id)) merged.push(id);
          return merged;
        });
        if (typeof data.labelMaxWidth === "number" && Number.isFinite(data.labelMaxWidth)) {
          setTabLabelMaxWidth(data.labelMaxWidth);
        }
        if (data.titles && typeof data.titles === "object" && !Array.isArray(data.titles)) {
          const raw = data.titles as Record<string, unknown>;
          const cleaned: Record<string, string> = {};
          for (const [id, t] of Object.entries(raw)) {
            if (typeof t === "string" && t.trim()) cleaned[id] = t;
          }
          setOpenTabTitles(cleaned);
        }
      } catch {
        // Network/parse failure — fall through with whatever the auto-add
        // effect put in place. Persistence stays gated until we mark
        // hydrated so we don't overwrite the server with a stale empty.
      } finally {
        if (!cancelled) setTabsHydrated(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [isMain, tabsUrl]);

  const onTabLabelWidthChange = useCallback(
    (width: number) => {
      setTabLabelMaxWidth(width);
      void fetch(tabsUrl, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ labelMaxWidth: width }),
      }).catch(() => {
        // Best-effort — next reload falls back to default if the save failed.
      });
    },
    [tabsUrl],
  );
  // The last strip this window saved (URL + body). The persist effect below
  // re-runs on every `session.sessions` refresh — the 30 s poll, every
  // visibilitychange, every turn end — and used to PUT the whole strip each
  // time even when nothing changed. Skipping identical saves keeps a window
  // from re-asserting a stale strip over and over.
  const lastSavedTabsRef = useRef<string | null>(null);
  // Persist on change. Skip until hydrated so the boot-time empty state
  // can't clobber the saved list before we've read it.
  //
  // Foreign-session-leak protection lives HERE (not in the auto-add
  // below) — we filter tabs to ones whose live `session.cwd` matches
  // this workspace's `rootPath` before PUT, so a `?session=<foreignId>`
  // deeplink can't write its id into the persistent strip. Tabs we have
  // no `session.sessions` row for yet (brand-new sessions whose `init`
  // hasn't arrived; faked sessions in e2e) are kept — dropping them
  // would clobber the active-tab marker on first render. The old
  // approach (cwd-strict auto-add) blocked the *visible* tab during
  // boot whenever cwd hadn't landed yet, which left tests hanging on
  // an empty strip; filtering at persist time fixes that without
  // re-introducing the leak.
  useEffect(() => {
    if (!tabsHydrated) return;
    const root = contextRoot ?? undefined;
    const persistTabs = root
      ? openTabs.filter((id) => {
          const sess = session.sessions.find((s) => s.id === id);
          // Keep unknown sessions (no row yet) so the brand-new active
          // tab isn't dropped before its `init` event lands.
          return !sess || sess.cwd === root;
        })
      : openTabs;
    // The active marker is what the next page load resumes. Only treat
    // session.sessionId as "active" when it's actually in the persisted
    // strip — otherwise (e.g., closed-last-tab leaves sessionId
    // lingering, or the foreign-filter just removed it) we'd resume a
    // tab the user explicitly closed / shouldn't be opening here.
    const activeId =
      session.sessionId && persistTabs.includes(session.sessionId)
        ? session.sessionId
        : null;
    // Pinned ids are persisted as the subset that actually survives the
    // foreign-session filter, so a pin can never reference a tab that isn't
    // in the saved strip.
    const persistPinned = pinnedTabs.filter((id) => persistTabs.includes(id));
    const body = JSON.stringify({ tabs: persistTabs, activeId, pinned: persistPinned });
    const key = `${tabsUrl}\n${body}`;
    if (lastSavedTabsRef.current === key) return;
    lastSavedTabsRef.current = key;
    const forget = () => {
      // Let the next change retry instead of treating this one as saved.
      if (lastSavedTabsRef.current === key) lastSavedTabsRef.current = null;
    };
    void fetch(tabsUrl, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body,
    })
      .then((res) => {
        if (!res.ok) forget();
      })
      .catch(() => {
        // Best-effort — a failed save just means the next reload sees the
        // last successfully persisted strip.
        forget();
      });
  }, [
    openTabs,
    pinnedTabs,
    tabsHydrated,
    session.sessionId,
    session.sessions,
    contextRoot,
    tabsUrl,
  ]);
  // Auto-add the active session id to the strip the moment it changes.
  // No cwd check here on purpose — the foreign-leak protection moved
  // up to the persist effect above. Doing the check at add-time used
  // to leave the strip empty during the brief window between
  // `bindToSession` setting `sessionId` and the SDK `init` event
  // landing `cwd`, which (a) flickered to "No session open" in
  // production and (b) hung tests whose faked EventSource never emits
  // an `init` with a cwd at all.
  //
  // Render-time "store previous props" pattern (same shape as the
  // latched permission-mode flag above) — not a useEffect — because
  // `react-hooks/set-state-in-effect` rejects setState inside effects.
  const [lastAddedKey, setLastAddedKey] = useState<string | null>(null);
  if (session.sessionId && lastAddedKey !== session.sessionId) {
    setLastAddedKey(session.sessionId);
    const sid = session.sessionId;
    setOpenTabs((prev) => (prev.includes(sid) ? prev : [...prev, sid]));
  }

  // Keep `openTabs` canonical: pinned ids always sort to the front. Doing this
  // once here (render-time "adjust state" pattern) is the single chokepoint
  // for every producer above — hydration merge, auto-add, reopen — so none of
  // them have to know about pins. `normalizePinnedOrder` returns the same
  // array reference when already normalized, so this converges in one pass and
  // doesn't loop. Drag-reorder is clamped within-group in `reorderTab`, so it
  // never produces an un-normalized order this would fight.
  const normalizedTabs = normalizePinnedOrder(openTabs, pinnedSet);
  if (normalizedTabs !== openTabs) {
    setOpenTabs(normalizedTabs);
  }

  // Phase 3 of docs/electron-conversion/PLAN.md — closed-tab undo stack so
  // Cmd+Shift+T can restore the most recently closed tab. We only push when
  // closeTab actually removes a known id; reopen pops + reinserts at the
  // same index (clamped to the current length). The stack is in-memory only:
  // it doesn't survive a workspace switch or full reload, matching the
  // typical browser "reopen closed tab" UX.
  const closedTabsRef = useRef<{ id: string; index: number }[]>([]);

  const closeTab = useCallback(
    (id: string) => {
      // Drop any pin so a closed tab can't leave a dangling pinned id behind.
      setPinnedTabs((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : prev));
      setOpenTabs((prev) => {
        const idx = prev.indexOf(id);
        if (idx === -1) return prev;
        const next = prev.filter((x) => x !== id);
        closedTabsRef.current.push({ id, index: idx });
        // Cap the stack so a runaway loop can't OOM us.
        if (closedTabsRef.current.length > 64) closedTabsRef.current.shift();
        // If we just closed the active tab, switch to a neighbor — pick the
        // tab to the left of the closed one, falling back to the first tab.
        // The split pane's session is skipped: it's already live over there,
        // and pulling it into the main pane would collapse the split.
        if (id === session.sessionId) {
          const splitSession = splitIdRef.current;
          const left = next.slice(0, idx).reverse().find((x) => x !== splitSession);
          const right = next.slice(idx).find((x) => x !== splitSession);
          // Only the split's session left: it moves over to the main pane
          // (binding it there collapses the split — see the effect on
          // `session.sessionId` near `splitId`).
          const target =
            left ?? right ?? (splitSession && next.includes(splitSession) ? splitSession : null);
          if (target) {
            session.switchSession(target);
          }
          // If no tabs remain, leave the strip empty. session.sessionId
          // lingers at the just-closed id (harmless since nothing renders
          // against it while openTabs is empty); the next + click or
          // sidebar pick will create/select a session and re-populate.
        }
        return next;
      });
    },
    [session],
  );

  const reopenClosedTab = useCallback(() => {
    const last = closedTabsRef.current.pop();
    if (!last) return;
    setOpenTabs((prev) => {
      if (prev.includes(last.id)) return prev; // already back
      const clamped = Math.min(Math.max(last.index, 0), prev.length);
      const next = [...prev.slice(0, clamped), last.id, ...prev.slice(clamped)];
      return next;
    });
    // Focus the restored session immediately so reopen is one-step.
    session.switchSession(last.id);
  }, [session]);

  // Returns the ids that were actually closed so callers can react (e.g.
  // mark each session's unread notifications read). Empty array means the
  // user cancelled the confirm or there was nothing to close — either way
  // no state change happened, so no follow-up side effects should fire.
  const closeAllTabs = useCallback((): string[] => {
    // Pinned tabs survive "Close all" — that's the point of pinning. Only the
    // unpinned tabs are closable; if everything is pinned there's nothing to do.
    const closable = openTabs.filter((id) => !pinnedSet.has(id));
    if (closable.length === 0) return [];
    const keptPinned = openTabs.length - closable.length;
    const msg =
      keptPinned > 0
        ? `Close ${closable.length} unpinned tab${closable.length === 1 ? "" : "s"}? ${keptPinned} pinned tab${keptPinned === 1 ? "" : "s"} and sessions on disk remain.`
        : `Close all ${closable.length} tabs? Sessions remain on disk.`;
    if (!confirm(msg)) return [];
    setOpenTabs((prev) => prev.filter((id) => pinnedSet.has(id)));
    return closable;
  }, [openTabs, pinnedSet]);

  // Toggle a tab's pinned state. The render-time normalization above moves the
  // tab into / out of the pinned region; the persist effect saves the new set.
  const togglePin = useCallback((id: string) => {
    setPinnedTabs((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  }, []);

  // Drag-reorder: SessionTabs hands us splice-compatible indices and the
  // pure `reorderArray` helper handles the splice + bounds checks. The
  // persistence effect above will PUT the new order to /api/sessions/open-tabs
  // automatically — no extra wiring needed.
  const reorderTab = useCallback(
    (fromIdx: number, toIdx: number) => {
      setOpenTabs((prev) => {
        // `prev` is pinned-first normalized, so the count of leading pinned
        // tabs is the group boundary. Clamp the drop so a tab can't cross
        // between the pinned and unpinned regions.
        let pinnedCount = 0;
        for (const id of prev) {
          if (pinnedSet.has(id)) pinnedCount++;
          else break;
        }
        const clamped = clampReorderTarget(fromIdx, toIdx, pinnedCount, prev.length);
        return reorderArray(prev, fromIdx, clamped);
      });
    },
    [pinnedSet],
  );

  // Bash live-tail viewer ─────────────────────────────────────────────────
  const [openBash, setOpenBash] = useState<BackgroundBash | null>(null);
  // Re-pull the latest entry from state so the viewer reflects new tool_results
  // (status/killed updates) without remounting.
  const liveOpenBash = openBash
    ? session.backgroundBashes[openBash.toolUseId] ?? openBash
    : null;

  // Todos banner ──────────────────────────────────────────────────────────
  // The Clear button on the banner is wired to `session.clearTodos`, which
  // hits the durable server-side endpoint — so the cleared state survives
  // a reload and a server restart, not just a client-side banner hide. The
  // old local-only `todosBannerHidden` toggle (and its fingerprint-based
  // re-show) is gone now; the server's `latestTodosSnapshot` is the single
  // source of truth for whether the banner is visible.

  // Bumped by `/goal` with no args to open the GoalBanner's inline editor
  // (even before a goal exists). GoalBanner watches the value, not equality,
  // so each bump re-opens the editor.
  const [goalEditNonce, setGoalEditNonce] = useState(0);

  // Bumped by the `session.focusTitle` keybinding (Cmd+Option+T by default) to open the
  // RecapBanner's inline title editor and focus it. RecapBanner watches the
  // value, not equality, so each press re-opens the editor.
  const [titleEditNonce, setTitleEditNonce] = useState(0);

  // Per-browser pref: whether the empty "Set a session goal" prompt is hidden.
  // Only suppresses the empty state (an active goal still shows); restored from
  // the collapsed title row's hover affordance or from Settings.
  const { hidden: goalBannerHidden, setHidden: setGoalBannerHidden } = useGoalBannerHidden();

  // Transcript search ─────────────────────────────────────────────────────
  const [searchOpen, setSearchOpen] = useState(false);
  // Bumped on every Cmd/Ctrl+F so an already-open find bar re-focuses and
  // selects its text, like the browser's own bar.
  const [findNonce, setFindNonce] = useState(0);
  const bindingPlatform = useBindingPlatform();
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      // Split view: find in the pane the user is working in, not both.
      if (!paneActiveRef.current) return;
      // CC 2.1.330 — on macOS Ctrl+F in the message box (or any text field)
      // moves the caret forward; only Cmd+F opens the find bar there.
      if (isFindChord(e, { mac: bindingPlatform === "mac", typing: isTypingTarget(e.target) })) {
        e.preventDefault();
        setSearchOpen(true);
        setFindNonce((n) => n + 1);
      }
      if (e.key === "Escape" && searchOpen) {
        setSearchOpen(false);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [searchOpen, bindingPlatform]);

  // Focus session title ────────────────────────────────────────────────────
  // The `session.focusTitle` binding (Cmd+Option+T by default) opens the
  // RecapBanner's inline rename editor. The chord produces no character on any
  // keyboard layout, so it's safe to fire even while the chat composer holds
  // focus — no `isTypingTarget` gate needed.
  const focusTitleBinding = useShortcut("session.focusTitle");
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!paneActiveRef.current) return;
      if (!matchBinding(focusTitleBinding, e)) return;
      if (!session.sessionId) return;
      e.preventDefault();
      setTitleEditNonce((n) => n + 1);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [focusTitleBinding, session.sessionId]);

  // Toggle focus mode ───────────────────────────────────────────────────────
  // The `view.focusMode` binding (Cmd/Ctrl+. by default) hides the side rails
  // and switches chat to ultra-compact. The chord produces a character, so we
  // gate it behind the composer/inputs the same way other character chords do —
  // but Cmd/Ctrl is held, so it won't collide with typing a literal ".".
  const focusModeBinding = useShortcut("view.focusMode");
  useEffect(() => {
    // Focus mode is a window-wide layout toggle; the split pane leaves it to
    // the main chat so one press doesn't cycle it twice.
    if (isSplitPane) return;
    function onKey(e: KeyboardEvent) {
      if (!matchBinding(focusModeBinding, e)) return;
      e.preventDefault();
      cycleFocus();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [focusModeBinding, cycleFocus, isSplitPane]);

  // The find bar scans the rendered DOM, but the transcript is paginated.
  // Ask the server search for the OLDEST message matching `q` (hits come
  // back in transcript order, so limit=1 is exactly that) and paginate until
  // it's rendered — then every matching message is in the DOM and the bar's
  // count is complete. jumpToUuid accepts the JSONL wrapper uuid hits carry.
  const ensureFindMatchesLoaded = useCallback(
    async (q: string) => {
      const id = session.sessionId;
      if (!id || !session.hasMoreAbove) return;
      const res = await fetch(
        `/api/sessions/${id}/search?q=${encodeURIComponent(q)}&limit=1`,
      );
      if (!res.ok) return;
      const d = (await res.json().catch(() => ({}))) as {
        hits?: Array<{ messageUuid: string }>;
      };
      const oldest = d.hits?.[0];
      if (oldest) await session.jumpToUuid(oldest.messageUuid);
    },
    [session],
  );

  // "+" button in the Activity rail's To-dos section asks the agent to
  // append new TodoWrite items, preserving existing ones. Goes through
  // session.send so an in-flight turn just queues the request.
  const onAddTodos = useCallback(
    async (texts: string[]) => {
      const cleaned = texts.map((t) => t.trim()).filter(Boolean);
      if (cleaned.length === 0) return;
      const bullets = cleaned.map((t) => `- ${t}`).join("\n");
      const prompt = [
        "Use the TodoWrite tool to APPEND these item(s) to your current todo list.",
        "Preserve every existing item unchanged. New items have status `pending`.",
        "Do not run any other tool and do not write any text in your reply.",
        "",
        "Items to add:",
        bullets,
      ].join("\n");
      const res = await session.send(prompt);
      // send() reports delivery instead of throwing (CC 2.1.299 parity);
      // keep rejecting on failure so the add form stays open with the items.
      if (!res.ok) throw new Error(`couldn't add todos: ${res.error}`);
    },
    [session],
  );

  // "X" button on a scheduled-loop chip. The browser can't call CronDelete
  // / ScheduleWakeup directly (the tools only exist inside the agent
  // runtime, not as a Claudius API), so we send a short prompt asking the
  // agent to do it. The agent re-runs the loop reducer when it issues the
  // tool call, so the chip flips to "cancelled" naturally — but we don't
  // wait for that here; the user clicked X expecting immediate feedback.
  // CC 2.1.295 parity — self-paced (wakeup) loops are stoppable too, via
  // `ScheduleWakeup { stop: true }`; this used to return early for them.
  const onCancelScheduledLoop = useCallback(
    async (loop: { id: string; kind: "cron" | "wakeup" }) => {
      await session.send(scheduledLoopCancelPrompt(loop));
    },
    [session],
  );

  // CC 2.1.295 parity — queued messages pulled back into the composer via
  // QueueIndicator Edit, keyed by session id (ChatSurface stays mounted across
  // tab switches). Merged into `promptHistory` below so Cmd/Ctrl+↑ can recall
  // a lifted message that a later lift overwrote.
  const [liftedHistory, setLiftedHistory] = useState<Record<string, LiftedPromptEntry[]>>({});
  const liftQueued = useCallback(
    async (id: string) => {
      // `editQueued` round-trips to the server (DELETE-and-return), so it's
      // async now — await before pre-filling the composer.
      const item = await session.editQueued(id);
      if (item == null) return;
      // CC 2.1.295 parity — the row is gone server-side and the composer is
      // about to be replaced, so remember the text in this session's prompt
      // history; otherwise lifting A then B loses A for good.
      const sid = session.sessionId;
      if (sid && item.text.trim()) {
        const entry = { text: item.text, at: Date.now() };
        setLiftedHistory((prev) => ({ ...prev, [sid]: [...(prev[sid] ?? []), entry] }));
      }
      draftTokenRef.current += 1;
      // CC 2.1.300 — a lifted message is one the user already wrote: no menu
      // opens over it until they edit, so Enter re-queues it as written.
      setDraftInjection({
        token: draftTokenRef.current,
        text: item.text,
        images: item.images,
        recalled: true,
      });
    },
    [session],
  );
  // Notification dispatch (permission_request, finished-a-turn, errors,
  // scheduled-run-finished, etc.) now flows server-side through the
  // NotificationBus → SSE → NotificationsProvider, which calls
  // useNotifications.notify() for us. The ad-hoc effects that used to live
  // here are intentionally gone — keeping them would double-fire OS
  // notifications. The provider still honours the per-workspace prefs
  // and the per-session block/snooze, so we get richer behaviour for free.
  const notifications = useNotificationsContext();

  // Clear the active session's unread notifications whenever the bound id
  // changes — covers boot/resume, tab clicks, notification jumps, and the
  // /clear-driven new-session path. The action is a no-op when there's
  // nothing unread for that session, so the cost is just a closure call.
  const markSessionReadAction = notifications.markSessionRead;
  useEffect(() => {
    if (!session.sessionId) return;
    void markSessionReadAction(session.sessionId);
  }, [session.sessionId, markSessionReadAction]);

  // Repaint non-active session tab status dots whenever the notification
  // state ticks. A non-active session has no per-tab SSE feeding `pending`
  // back into useSession, so its dot would otherwise stay stuck at whatever
  // /api/sessions returned on last refresh — usually "running" if the user
  // switched away mid-turn. Every state event the bus emits is a strong
  // signal that *something* happened on some session in this workspace
  // (turn finished → session_idle row, error → session_error row, etc.),
  // which is exactly when we want a fresh status snapshot. The refresh is
  // a cheap in-memory read on the server (no SDK round-trip). Skip the
  // initial 0 → 0 boot tick.
  const stateVersion = notifications.stateVersion;
  const refreshSessionsAction = session.refreshSessions;
  useEffect(() => {
    if (stateVersion === 0) return;
    void refreshSessionsAction();
  }, [stateVersion, refreshSessionsAction]);

  const toastTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const showToast = useCallback((msg: string, durationMs = 2200) => {
    setToast(msg);
    // A newer toast owns the timer — an older one's 2.2s must not cut a
    // longer warning short (CC 2.1.319 rename warning).
    if (toastTimerRef.current) clearTimeout(toastTimerRef.current);
    toastTimerRef.current = setTimeout(() => {
      toastTimerRef.current = null;
      setToast(null);
    }, durationMs);
  }, []);


  // ── Split view + detached windows ──────────────────────────────────────
  // Take the write lock for a session the user explicitly put in this pane /
  // window if another subscriber still holds it for a moment — typically the
  // pane or window it just moved out of, whose stream hasn't closed yet. Only
  // within a short window after the request, so a later legitimate holder
  // (another browser tab the user opens it in) is never fought.
  const claimRef = useRef<{ id: string; until: number } | null>(null);
  const requestClaim = useCallback((id: string) => {
    claimRef.current = { id, until: Date.now() + CLAIM_WINDOW_MS };
  }, []);
  const takeOverAction = session.takeOver;
  useEffect(() => {
    const c = claimRef.current;
    // Only another tab's hold: a session another Claudius process owns
    // (U23a) is taken over by the user, never automatically.
    if (!c || session.sessionId !== c.id || !session.readOnly || session.ownedElsewhere) return;
    claimRef.current = null;
    if (Date.now() > c.until) return;
    void takeOverAction();
  }, [session.sessionId, session.readOnly, session.ownedElsewhere, takeOverAction]);

  // A detached window was opened (or reloaded) on purpose to work in this
  // session — claim it.
  useEffect(() => {
    if (isWindow && sessionParam) requestClaim(sessionParam);
    // Mount-only: later URL rewrites are this window's own session switches.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A pending "new session in the split" (the split was opened with nothing
  // else in the strip to show). Cleared once the pane reports its session.
  const [splitNewPending, setSplitNewPending] = useState(false);
  // Whether the split pane being mounted should claim its session's lock.
  // True for explicit opens, false for a split restored on page load (it must
  // not steal a session another browser tab is working in).
  const [splitClaimOnOpen, setSplitClaimOnOpen] = useState(false);
  // Live status/title the split pane reports for its tab in the strip.
  const [splitInfo, setSplitInfo] = useState<{
    id: string;
    status: TabStatus;
    title: string | null;
  } | null>(null);
  // Pane ratio while the divider is being dragged (storage is only written
  // on release).
  const [dragRatio, setDragRatio] = useState<number | null>(null);
  const splitAreaRef = useRef<HTMLDivElement | null>(null);
  // The left (main) pane's chat column.
  const mainRef = useRef<HTMLElement | null>(null);

  // The session actually shown in the split pane. The remembered id only
  // counts once the strip has hydrated and still lists it, and never while
  // the main pane is bound to that same session: a session is live in one
  // pane at a time (its write lock goes to a single subscriber).
  const storedSplitId = splitView.splitId;
  const splitId =
    isMain &&
    tabsHydrated &&
    storedSplitId !== null &&
    storedSplitId !== session.sessionId &&
    openTabs.includes(storedSplitId)
      ? storedSplitId
      : null;
  const splitOpen = isMain && (splitId !== null || splitNewPending);
  const paneActive = isSplitPane
    ? (split?.active ?? true)
    : !splitOpen || focusedPane === "primary";
  const splitRatio = dragRatio ?? splitView.ratio;
  useEffect(() => {
    splitIdRef.current = splitId;
  }, [splitId]);
  useEffect(() => {
    paneActiveRef.current = paneActive;
  }, [paneActive]);

  // Forget a remembered split session that's no longer in the strip (its
  // tab was closed or popped out, or it didn't survive a reload).
  const setSplitSession = splitView.setSplitId;
  useEffect(() => {
    if (!isMain || !tabsHydrated) return;
    if (storedSplitId && !openTabs.includes(storedSplitId)) setSplitSession(null);
  }, [isMain, tabsHydrated, storedSplitId, openTabs, setSplitSession]);

  // The main pane just bound the split pane's session (picked it from the
  // session picker, resumed it from the URL, took it over as the last tab…):
  // it now lives on the left, so the split closes. Keyed on the main pane's
  // bind only — opening the main pane's *current* session in the split sets
  // the split id while the main pane is still on it, and must not undo itself.
  const storedSplitIdRef = useRef(storedSplitId);
  useEffect(() => {
    storedSplitIdRef.current = storedSplitId;
  }, [storedSplitId]);
  useEffect(() => {
    if (!isMain) return;
    const id = session.sessionId;
    if (id && id === storedSplitIdRef.current) setSplitSession(null);
  }, [isMain, session.sessionId, setSplitSession]);

  /** Move keyboard focus (and the active-pane accent) to a split pane. */
  const focusPane = useCallback((pane: SplitPaneId) => {
    setFocusedPane(pane);
    requestAnimationFrame(() => {
      // After closing the split the area is gone; the left pane is `mainRef`.
      const root =
        splitAreaRef.current?.querySelector<HTMLElement>(`[data-chat-pane="${pane}"]`) ??
        (pane === "primary" ? mainRef.current : null);
      root?.querySelector<HTMLTextAreaElement>('[data-testid="prompt-input"]')?.focus();
    });
  }, []);

  /** Show `id` in the split pane (opening the split if needed). */
  const openInSplit = useCallback(
    (id: string) => {
      if (!isMain) return;
      if (id === session.sessionId) {
        // Moving the main pane's own session over to the right: the main pane
        // takes what the split was showing (a swap), else the neighboring
        // tab, else a fresh session.
        const current = splitIdRef.current;
        const next = current ?? pickSplitCandidate(openTabs, id);
        if (next) {
          requestClaim(next);
          void switchSessionAction(next);
        } else {
          void session.createNewSession();
        }
      }
      setSplitNewPending(false);
      setSplitClaimOnOpen(true);
      setSplitSession(id);
      setFocusedPane("split");
    },
    [isMain, session, openTabs, requestClaim, switchSessionAction, setSplitSession],
  );

  const closeSplit = useCallback(() => {
    setSplitSession(null);
    setSplitNewPending(false);
    focusPane("primary");
  }, [setSplitSession, focusPane]);

  /** Toolbar button / Cmd+\: open the next tab beside this one, or close the split. */
  const toggleSplit = useCallback(() => {
    if (!isMain) return;
    if (splitOpen) {
      closeSplit();
      return;
    }
    const candidate = pickSplitCandidate(openTabs, session.sessionId);
    if (candidate) {
      openInSplit(candidate);
    } else {
      // Nothing else open — the split pane starts a new session.
      setSplitClaimOnOpen(false);
      setSplitNewPending(true);
      setFocusedPane("split");
    }
  }, [isMain, splitOpen, closeSplit, openTabs, session.sessionId, openInSplit]);

  // The split pane bound a session the main chat didn't ask for (/clear, a
  // fork, "open new" from the read-only banner, or the fresh session of a
  // new split): it joins the strip and becomes the remembered split session.
  const onSplitSessionChange = useCallback(
    (id: string) => {
      setSplitNewPending(false);
      setOpenTabs((prev) => (prev.includes(id) ? prev : [...prev, id]));
      setSplitSession(id);
    },
    [setSplitSession],
  );

  /**
   * Move a session into its own window. "Move", not "copy": it leaves this
   * window's strip (Cmd+Shift+T reopens it here), which also closes its
   * stream here so the new window gets the session's write lock.
   */
  const popOutSession = useCallback(
    (id: string) => {
      if (!openChatWindow(kind, contextId, id)) {
        showToast("Couldn't open a new window — allow pop-ups for this site and try again", 4000);
        return;
      }
      // A double-click's first click already started switching the main pane
      // to this tab. If that switch is still in flight (`sessionId` stays null
      // until it binds), `closeTab` can't tell the main pane is heading here —
      // it would land on the session that just moved to its own window (and
      // re-add its tab). Redirect it to a neighbor now; the newer switch
      // supersedes the in-flight one before it binds.
      if (session.sessionId === null && primaryTargetRef.current === id) {
        const split = splitIdRef.current;
        const idx = openTabs.indexOf(id);
        const left = openTabs
          .slice(0, Math.max(0, idx))
          .reverse()
          .find((t) => t !== split);
        const target = left ?? openTabs.find((t) => t !== id && t !== split) ?? null;
        if (target) {
          primaryTargetRef.current = target;
          void switchSessionAction(target);
        }
      }
      closeTab(id);
    },
    [kind, contextId, showToast, closeTab, session.sessionId, openTabs, switchSessionAction],
  );

  // Split view toggle chord (Cmd+\ by default) — main chat only.
  const splitBinding = useShortcut("view.splitChat");
  useEffect(() => {
    if (!isMain) return;
    function onKey(e: KeyboardEvent) {
      if (!matchBinding(splitBinding, e)) return;
      e.preventDefault();
      toggleSplit();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isMain, splitBinding, toggleSplit]);

  // "Move to main window" from a detached window lands here: the session
  // rejoins the strip and opens in the main pane.
  useDockTarget(kind, contextId, isMain, (id) => {
    setOpenTabs((prev) => (prev.includes(id) ? prev : [...prev, id]));
    if (id === splitIdRef.current) {
      focusPane("split");
    } else {
      requestClaim(id);
      void switchSessionAction(id);
      focusPane("primary");
    }
    window.focus();
  });

  // ── Split pane side (variant="split") ─────────────────────────────────
  // The session the main chat last asked this pane to show, or the one this
  // pane last reported binding on its own.
  const splitPropRef = useRef<string | null>(split?.sessionId ?? null);
  useEffect(() => {
    if (isSplitPane && split?.claimOnOpen && split.sessionId) requestClaim(split.sessionId);
    // Mount-only: later switches claim in the effect below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // The main chat pointed this pane at another tab → switch in place.
  const wantSplitSession = isSplitPane ? (split?.sessionId ?? null) : null;
  useEffect(() => {
    if (!isSplitPane) return;
    if (wantSplitSession === splitPropRef.current) return;
    splitPropRef.current = wantSplitSession;
    if (wantSplitSession && wantSplitSession !== activeSessionIdRef.current) {
      requestClaim(wantSplitSession);
      void switchSessionAction(wantSplitSession);
    }
  }, [isSplitPane, wantSplitSession, switchSessionAction, requestClaim]);
  // This pane bound something the main chat didn't ask for → report it.
  const reportSplitSession = split?.onSessionChange;
  useEffect(() => {
    if (!isSplitPane) return;
    const id = session.sessionId;
    if (!id || id === splitPropRef.current) return;
    splitPropRef.current = id;
    reportSplitSession?.(id);
  }, [isSplitPane, session.sessionId, reportSplitSession]);
  // Feed the strip's tab dot + label for this pane's session.
  const paneStatus: TabStatus = activeTabStatus({
    ready: session.ready,
    pending: session.pending,
    hasError: session.errors.length > 0,
    needsInput: session.needsInput,
  });
  const reportSplitInfo = split?.onInfo;
  useEffect(() => {
    if (!isSplitPane || !session.sessionId) return;
    reportSplitInfo?.({ id: session.sessionId, status: paneStatus, title: session.sessionTitle });
  }, [isSplitPane, session.sessionId, paneStatus, session.sessionTitle, reportSplitInfo]);

  // ── Detached window side (variant="window") ───────────────────────────
  // Cmd+W in Electron arrives as the menu's "tab.close"; a detached window has
  // no tabs, so it closes the window. (In a browser popup Cmd+W is native.)
  useElectronAction("tab.close", () => {
    if (isWindow) window.close();
  });

  // Show another session in THIS chat. The main chat navigates, as it always
  // has (`?session=` drives its boot). A split pane or detached window
  // switches in place — navigating would drag the whole window to the main
  // chat and drop the session it was showing.
  const openSessionHere = useCallback(
    (id: string) => {
      if (isMain) router.push(`/?session=${encodeURIComponent(id)}`);
      else void switchSessionAction(id);
    },
    [isMain, router, switchSessionAction],
  );
  // The activity rail's ModelPicker (and advisor picker) is bound to the main
  // chat's session. From the split pane there's no rail picker for THIS
  // session, so take the same fallback as when the rail is hidden.
  const openRailModelPicker = useCallback(
    (detail?: { focus?: "fast" }) => !isSplitPane && requestOpenModelPicker(detail),
    [isSplitPane],
  );

  const onRewind = useCallback(
    async (messageUuid: string) => {
      const id = session.sessionId;
      if (!id) return;
      setRewindingUuid(messageUuid);
      try {
        const res = await fetch("/api/sessions/fork", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ sessionId: id, upToMessageId: messageUuid }),
        });
        // CC 2.1.295 parity — a failed fork ("Message not found in session",
        // …) used to only reach the console, so the click looked like a no-op.
        // Surface the server's reason in the chat toast instead.
        if (!res.ok) {
          const body = (await res.json().catch(() => ({}))) as { error?: string };
          showToast(forkFailedMessage(body.error ?? `HTTP ${res.status}`));
          return;
        }
        const data = (await res.json()) as { sessionId?: string };
        if (data.sessionId) openSessionHere(data.sessionId);
      } catch (err) {
        console.error("rewind failed", err);
        showToast(forkFailedMessage(err instanceof Error ? err.message : String(err)));
      } finally {
        setRewindingUuid(null);
      }
    },
    [session.sessionId, openSessionHere, showToast],
  );

  // Shift+Tab cycles permission mode (mirrors Claude Code).
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      // Split view: cycle the mode of the session the user is working in.
      if (!paneActiveRef.current) return;
      if (e.key === "Tab" && e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const target = e.target as HTMLElement | null;
        if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
          const v = (target as HTMLInputElement | HTMLTextAreaElement).value;
          if (v && v.length > 0) return;
        }
        e.preventDefault();
        void session.setPermissionMode(
          nextPermissionMode(session.permissionMode, disabledPermissionModes),
        );
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [session, disabledPermissionModes]);

  // CC 2.1.354 — the one "set the goal and start Claude on it" path, shared by
  // `/goal <text>` (runNative), `/goal <text>` sent with images attached
  // (handleSend), and the goal-banner composer (handleGoalSubmit). `setGoal`
  // is awaited first so the server arms the goal (and its one-shot reminder,
  // which carries the report_goal_achieved instruction) before the turn is
  // queued; the send carries the images, so an attachment is never dropped.
  // Resolves to the send's outcome so the composer can keep an undelivered
  // message (text + images) in the box; a failed `setGoal` is undelivered too,
  // unless `sendIfGoalFails` (the banner editor has already closed, so its
  // text would otherwise be lost — the historical behaviour there).
  const startGoal = useCallback(
    async (
      goalText: string,
      sendText: string,
      images?: Array<{ id?: string; ordinal?: number; data: string; mediaType: string }>,
      opts?: {
        announce?: boolean;
        sendIfGoalFails?: boolean;
        reportsFailureInline?: boolean;
        inlinePastes?: string[];
      },
    ): Promise<SendResult> => {
      const startedOn = session.sessionId;
      if (!startedOn) {
        showToast("No active session");
        return { ok: false, error: "no session" };
      }
      const r = await session.setGoal(goalText);
      if (!r.ok) {
        showToast(`Goal failed: ${r.error}`);
        if (!opts?.sendIfGoalFails) return { ok: false, error: "unknown" };
      } else if (opts?.announce) {
        showToast("Goal set — starting Claude");
      }
      // `setGoal` posted to `startedOn`; if the user switched sessions while
      // it was in flight, `send` refuses rather than delivering the goal
      // message (and its images) to the other session.
      return session.send(sendText, images, {
        fromGoal: true,
        expectSessionId: startedOn,
        ...(opts?.reportsFailureInline ? { reportsFailureInline: true } : {}),
        ...(opts?.inlinePastes?.length ? { inlinePastes: opts.inlinePastes } : {}),
      });
    },
    [session, showToast],
  );

  // Native slash dispatcher. Returns true if the command was handled.
  const runNative = useCallback(
    (id: string, args: string): boolean => {
      switch (id) {
        case "clear": {
          const oldId = session.sessionId;
          void session.createNewSession().then((newId) => {
            if (oldId && newId) {
              window.sessionStorage.setItem(`cleared:${newId}`, oldId);
              // Set state directly too — don't rely on the sessionId-change
              // latch to re-read storage. By the time this `.then` runs,
              // `createNewSession` has already bound `newId` (so the latch
              // fired and read an *empty* `cleared:${newId}` key). Since
              // `sessionId` doesn't change again, the latch never re-reads;
              // without this direct set the banner only appears after a page
              // refresh. (The storage write above is purely for that refresh.)
              setClearedFromSessionId(oldId);
            }
          });
          showToast("New session — /rewind to return");
          return true;
        }
        case "focus": {
          // Wire the /focus command to the same state the header button and
          // ⌘. shortcut drive (useFocusMode). Bare `/focus` cycles
          // off → focus → zen; `/focus <level>` jumps straight to a level.
          const lvl = args.trim().toLowerCase();
          if (lvl === "off" || lvl === "focus" || lvl === "zen") {
            setFocusLevel(lvl);
            showToast(lvl === "off" ? "Focus mode off" : lvl === "zen" ? "Zen mode" : "Focus mode");
          } else {
            cycleFocus();
          }
          return true;
        }
        case "zen": {
          // Jump straight in/out of zen — a shortcut past the focus level.
          const next = isZen ? "off" : "zen";
          setFocusLevel(next);
          showToast(next === "zen" ? "Zen mode" : "Focus mode off");
          return true;
        }
        case "resume": {
          if (args) openSessionHere(args.trim());
          else router.push("/sessions");
          return true;
        }
        case "fork": {
          const sid = session.sessionId;
          if (!sid) return true;
          const forkTitle = args || undefined;
          // CC 2.1.221 + 2.1.216 + 2.1.212 (DEC3) — the `/fork` slash path gives
          // the fork its own git worktree (passes `worktree` + the source `cwd`)
          // and shows a one-line confirmation. Per 2.1.212 the fork is a
          // background copy: we stay in the current session (no navigation) and
          // the confirmation names the fork so it can be opened from the session
          // list. (The rewind-fork path above is separate and still navigates
          // into its checkpoint on the shared checkout.)
          fetch("/api/sessions/fork", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              sessionId: sid,
              title: forkTitle,
              worktree: true,
              cwd: session.cwd,
            }),
          })
            .then((r) => r.json())
            .then((d: { sessionId?: string; worktree?: ForkWorktreeInfo | null; worktreeError?: string }) => {
              if (!d.sessionId) {
                showToast("Fork failed");
                return;
              }
              showToast(
                forkConfirmation({
                  title: forkTitle,
                  sessionId: d.sessionId,
                  worktree: d.worktree ?? null,
                  worktreeError: d.worktreeError,
                }),
                // A caveat (couldn't check for uncommitted changes, couldn't
                // make a worktree) is a warning: give it time to be read.
                d.worktree?.dirty === null || d.worktreeError ? WARNING_TOAST_MS : undefined,
              );
            })
            .catch(() => showToast("Fork failed"));
          return true;
        }
        case "rename": {
          if (args.trim()) {
            const sid = session.sessionId;
            if (!sid) return true;
            // CC 2.1.319 parity — through `renameTitle`, which checks the
            // response: a failed rename says why instead of "Renamed", and a
            // rename whose transcript write failed carries the warning.
            void session.renameTitle(args.trim()).then((r) => {
              if (!r.ok) showToast(`Rename failed: ${r.error}`, WARNING_TOAST_MS);
              else showToast(renameToastText(r.warning), r.warning ? WARNING_TOAST_MS : undefined);
            });
          } else {
            setOverlay("rename");
          }
          return true;
        }
        case "export": {
          const sid = session.sessionId;
          if (!sid) return true;
          const url = `/api/sessions/export/${sid}`;
          window.open(url, "_blank");
          return true;
        }
        case "goal": {
          if (!session.sessionId) {
            showToast("No active session");
            return true;
          }
          const text = args.trim();
          if (isGoalClear(text)) {
            // CC 2.1.326 — `/goal clear` (what the goal cards tell users to
            // type) clears the goal; it used to set the goal to "clear" and
            // send that word to Claude.
            if (!session.goal) {
              showToast("No goal to clear");
              return true;
            }
            void session.clearGoal().then((r) =>
              r.ok ? showToast("Goal cleared") : showToast(`Couldn't clear goal: ${r.error}`, WARNING_TOAST_MS),
            );
            return true;
          }
          if (text) {
            // `/goal <text>` sets the objective AND starts Claude on it (same
            // as submitting the header goal input) — a goal should "start
            // working" like the CLI, not sit passively. (With images attached
            // `handleSend` routes to `startGoal` directly, carrying them.)
            void startGoal(text, text, undefined, { announce: true });
          } else {
            // No args — open the banner's inline editor (prefilled with the
            // current goal, if any).
            setGoalEditNonce((n) => n + 1);
          }
          return true;
        }
        case "exit": {
          router.push("/sessions");
          return true;
        }
        case "advisor": {
          // The SDK doesn't expose `/advisor` (typing it raw would return
          // "isn't available in this environment."), so we intercept it
          // here. CC 2.1.260 added a text form — `/advisor`, `/advisor
          // <model>`, `/advisor off` — for headless/Desktop/Remote Control
          // sessions that can't click the picker. Mirror that here: with no
          // args, keep the existing behavior (open the SessionCard's picker,
          // which hosts the verbatim "Advisor (experimental)" UI shared with
          // the global Settings page); with an arg, act directly on
          // `session.setAdvisorModel` — the same call the picker itself
          // makes — so typing is a first-class equivalent to clicking.
          const parsed = resolveAdvisorCommandArg(args);
          if (parsed.action === "open-picker") {
            if (isSplitPane) {
              // The rail's advisor picker edits the main chat's session.
              showToast("In the split pane, use /advisor <model> or /advisor off");
              return true;
            }
            if (typeof window !== "undefined") {
              try {
                window.dispatchEvent(new CustomEvent(OPEN_ADVISOR_PICKER_EVENT));
              } catch {
                // ignore — non-fatal
              }
            }
            return true;
          }
          if (parsed.action === "invalid") {
            showToast(
              `Unknown advisor model: ${parsed.raw} — try opus, sonnet, fable, or off`,
            );
            return true;
          }
          void session.setAdvisorModel(parsed.choice);
          showToast(
            parsed.choice === null
              ? "Advisor off"
              : `Advisor → ${badgeAdvisorLabel(parsed.choice) ?? parsed.choice}`,
          );
          return true;
        }
        case "recap": {
          // Manual recap trigger — the same path the away-blur watcher uses,
          // just with `"manual"` origin. The SDK's own `/recap` is a no-op
          // (it's a TUI-only feature), so without this dispatch typing
          // `/recap` would do nothing visible. Args are ignored on purpose:
          // the recap shape is a single one-liner; any args text would just
          // confuse the model.
          if (!session.sessionId) {
            showToast("No active session");
            return true;
          }
          void session.requestRecap("manual");
          return true;
        }
        case "permissions":
          router.push("/permissions");
          return true;
        case "mcp":
          router.push("/mcp");
          return true;
        case "hooks":
          router.push("/hooks");
          return true;
        case "agents":
          router.push("/agents");
          return true;
        case "plugin":
          router.push("/plugins");
          return true;
        case "reload-plugins": {
          const sid = session.sessionId;
          if (!sid) {
            showToast("No active session");
            return true;
          }
          // SDK 0.3.268 — `reloadPlugins()` now holds by default when
          // applying would invalidate the session's prompt cache; `/reload-
          // plugins force` re-sends with the hold lifted (see
          // lib/shared/reload-plugins.ts for the shared toast copy).
          const force = args.trim().toLowerCase() === "force";
          const params = new URLSearchParams({ sessionId: sid });
          if (force) params.set("force", "1");
          fetch(`/api/plugins/reload?${params}`, { method: "POST" })
            .then(async (r) => {
              if (!r.ok) {
                showToast(`Reload failed: ${r.status}`);
                return;
              }
              showToast(describeReloadPluginsResult(await r.json()));
            })
            .catch(() => showToast("Reload failed"));
          return true;
        }
        case "settings":
          router.push("/settings");
          return true;
        case "keybindings":
          router.push("/keybindings");
          return true;
        case "statusline":
          // There's no dedicated statusline editor route in Claudius — the
          // few statusline knobs live inside the general settings page, so
          // the toast tells the user where to actually look.
          showToast("Statusline lives under Settings");
          router.push("/settings");
          return true;
        case "theme": {
          const valid = ["dark", "light", "midnight", "paper"] as const;
          const candidate = args.trim().toLowerCase();
          if ((valid as readonly string[]).includes(candidate) && typeof window !== "undefined") {
            window.localStorage.setItem("claudius.theme", candidate);
            document.documentElement.dataset.theme = candidate;
            showToast(`Theme → ${candidate}`);
          } else {
            router.push("/settings");
          }
          return true;
        }
        case "color": {
          if (!session.sessionId) {
            showToast("No active session");
            return true;
          }
          const raw = args.trim().toLowerCase();
          let name: PromptColorName | null;
          if (!raw) {
            // No argument: pick a random color, like the terminal CLI. Exclude
            // the current one so the border always visibly changes.
            const choices = PROMPT_COLOR_NAMES.filter((c) => c !== activePromptColor);
            // Cosmetic pick — Math.random is correct here. Do NOT "harden" this
            // with crypto.getRandomValues: CodeQL then flags js/biased-cryptographic-
            // random (both `% n` AND `/2**32 * n` scaling), and the crypto value
            // taints downstream modulo (nextTipIndex). The insecure-randomness alert
            // on this line is dismissed as a false positive. See CLAUDE.md.
            name = choices[Math.floor(Math.random() * choices.length)];
          } else if ((PROMPT_COLOR_RESET_WORDS as readonly string[]).includes(raw)) {
            name = null;
          } else if (isPromptColorName(raw)) {
            name = raw;
          } else {
            showToast(`Unknown color: ${raw} — try ${PROMPT_COLOR_NAMES.join(", ")}, or default`);
            return true;
          }
          setPromptColor({ sessionId: session.sessionId, name });
          // Persist to the session state blob; optimistic UI above doesn't wait.
          void fetch(`/api/sessions/${session.sessionId}/prompt-color`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ color: name }),
          }).catch(() => {});
          showToast(name ? `Session color set to: ${name}` : "Session color cleared");
          return true;
        }
        case "output-style": {
          // CC 2.1.269 parity — see Session.setOutputStyle/outputStyles doc
          // comments in lib/server/session.ts for why this needed a real
          // session round-trip rather than the localStorage-only shortcut
          // `/theme` and `/color` use above: output style is a server-side
          // setting the running SDK query needs to see live.
          if (!session.sessionId) {
            showToast("No active session");
            return true;
          }
          const raw = args.trim();
          if (!raw) {
            // CC 2.1.286 — open a picker (lands on the current style, a
            // description under each name) instead of a bare toast.
            setOverlay("output-style");
            return true;
          }
          fetch(`/api/sessions/${session.sessionId}/output-style`, {
            method: "PATCH",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ outputStyle: raw }),
          })
            .then(async (r) => {
              if (!r.ok) {
                const body = await r.json().catch(() => ({}) as { error?: string });
                showToast(`Output style change failed: ${body.error ?? r.status}`);
                return;
              }
              showToast(`Output style → ${raw}`);
            })
            .catch(() => showToast("Output style change failed"));
          return true;
        }
        case "plan": {
          void session.setPermissionMode("plan");
          showToast("Plan mode — Claude will produce a plan before executing");
          if (args.trim()) void session.send(args.trim());
          return true;
        }
        case "worktrees":
          setOverlay("worktrees");
          return true;
        case "files":
          router.push("/files");
          return true;
        case "add-dir": {
          // CC 2.1.339 parity: accept a quoted, shell-escaped, dropped
          // (`@<path>`) or `file://` path.
          const dir = normalizePathArg(args);
          if (!dir) {
            showToast("Usage: /add-dir <absolute path>");
            return true;
          }
          fetch("/api/settings/additional-dirs", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ scope: "project", cwd: session.cwd, add: [dir] }),
          })
            .then(async (r) => {
              if (r.ok) {
                showToast(`Added ${dir} (project) — restart session to apply`);
                return;
              }
              // CC 2.1.257 parity — network-path rejections (UNC shares,
              // /net/<host> automounts) come back with a descriptive
              // `error` message; surface it instead of the bare status.
              const body = await r.json().catch(() => null);
              showToast(body?.error ?? `add-dir failed: ${r.status}`);
            })
            .catch(() => showToast("add-dir failed"));
          return true;
        }
        case "tasks":
          showToast(
            "Background tasks panel is on the right rail — finished subagents are under “Earlier in this session”",
          );
          return true;
        case "skills":
          setOverlay("skills");
          return true;
        case "memory":
          router.push("/memory");
          return true;
        case "context":
        case "skill-doctor":
          setOverlay("context");
          return true;
        case "cost":
          setOverlay("cost");
          return true;
        case "diff":
          // CC 2.1.260: "/diff" opens a panel showing uncommitted changes.
          // Claudius has no beside-chat split-pane layout, so this reuses
          // the full-screen-overlay pattern already established by /cost
          // and /context — see DiffOverlay's doc comment for the rejected
          // split-pane alternative.
          setOverlay("diff");
          return true;
        case "usage":
          router.push("/usage");
          return true;
        case "rate-limit-options":
          showToast("Rate-limit options: switch accounts, auto-rotate, or buy credits on the Usage page");
          router.push("/usage");
          return true;
        // The four auth/provider commands all land on the Usage page (the
        // single screen that owns the API-key + Bedrock + Vertex switches).
        // Per-command toast so the user knows what action to take once they
        // arrive — generic "/login goes to /usage" would feel disconnected.
        case "login":
          showToast("Sign in to Anthropic on the Usage page");
          router.push("/usage");
          return true;
        case "logout":
          // CC 2.1.347 — `claude auth logout` doesn't sign out a Claudius
          // account profile; that's deleted/switched in Usage → Accounts.
          showToast(
            "Sign out with claude auth logout in a terminal; delete or switch a Claudius account profile in Usage → Accounts",
          );
          router.push("/usage");
          return true;
        case "setup-bedrock":
          showToast("Configure Amazon Bedrock under Usage → Provider");
          router.push("/usage");
          return true;
        case "setup-vertex":
          showToast("Configure Google Vertex AI under Usage → Provider");
          router.push("/usage");
          return true;
        case "effort": {
          // CC 2.1.284 — `/effort <level>` sets the level; `/effort ultracode
          // on|off` toggles ultracode; bare `/effort` shows the current state.
          const parsed = parseEffortArgs(args);
          if (parsed.kind === "level") {
            // CC 2.1.312 — a change made mid-task "may wait for your next
            // message". The toast says so too, because the effort pill lives
            // in the side rail, which can be hidden. Asked before the pick so
            // it sees the same wait state the pill will.
            const waits = session.effortChangeWouldWait(parsed.level);
            void session.setEffort(parsed.level, { sessionOnly: parsed.sessionOnly });
            showToast(
              effortToastText(
                `Effort set to ${parsed.level}${parsed.sessionOnly ? " (this session only)" : ""}`,
                waits,
              ),
            );
          } else if (parsed.kind === "ultracode") {
            void session.setUltracode(parsed.on);
            showToast(`Ultracode ${parsed.on ? "on" : "off"}`);
          } else if (parsed.kind === "show") {
            // CC 2.1.299 parity — "a bare /model, /effort or /fast there now
            // opens a picker": open the SessionCard's ModelPicker (its effort
            // row). Only when no card is mounted to claim the request (e.g.
            // focus mode hides the rail) fall back to toasting the level.
            if (openRailModelPicker()) return true;
            // Prefer the level the SDK actually applies: "auto" alone doesn't
            // say which level is running.
            const shownEffort = session.appliedEffort ?? session.effort ?? "auto";
            const effortNote =
              session.appliedEffort && session.effort === "auto" ? " (default)" : "";
            showToast(
              `Effort: ${shownEffort}${effortNote}${session.ultracode ? " · ultracode on" : ""}`,
            );
          } else {
            showToast(parsed.message);
          }
          return true;
        }
        case "status":
          setOverlay("status");
          return true;
        case "help":
          // CC 2.1.326 — `/help <command>` opens on that command's usage.
          setHelpTopicName(helpTopic(args));
          setOverlay("help");
          return true;
        case "release-notes":
          router.push("/release-notes");
          return true;
        case "doctor":
          // CC 2.1.283 — "/doctor prompt-audit" (also "/checkup
          // prompt-audit") deep-links into the new Prompt audit section
          // (`app/doctor/page.tsx`) instead of just the top of the page.
          router.push(args.trim().toLowerCase() === "prompt-audit" ? "/doctor?section=prompt-audit" : "/doctor");
          return true;
        // `/loop` is SDK-forwarded (CC 2.1.248) — handled by the `handler:"sdk"`
        // path, not here — so its arguments reach the SDK's loop skill.
        // `/schedule` stays native: it just opens the loops page.
        case "schedule":
          router.push("/schedule");
          return true;
        // /heapdump is now SDK-forwarded so the user sees the rich agent
        // subprocess diagnostic (.heapsnapshot + breakdown + native-memory
        // hints) instead of a single server-side process-report path. The
        // server-side variant is still reachable at `POST /api/heapdump`
        // when we need to introspect the Next process itself; it's just
        // not bound to a slash command anymore.

        // ─── Integration / install commands ─────────────────────────────
        // Each opens its install or settings page in the user's browser.
        // These used to be `external` toasts ("install from the terminal CLI")
        // which was meaningless guidance — the install URL is the install URL
        // whether you're in a terminal, a browser, or Electron.
        case "install-github-app":
          // CC 2.1.259 — the GitHub App is GitHub-only. In a GitLab repo,
          // explain that and open the GitLab CI/CD setup docs instead. Host is
          // read from the workspace's `origin` remote server-side; anything
          // that isn't GitLab (GitHub, other, unknown, or no workspace context)
          // keeps the existing GitHub App behavior.
          if (activeWorkspaceId) {
            void (async () => {
              let host: string | null = null;
              try {
                const r = await fetch(
                  `/api/workspaces/${encodeURIComponent(activeWorkspaceId)}/git/remote-host`,
                );
                if (r.ok) host = ((await r.json()) as { host?: string }).host ?? null;
              } catch {
                // best-effort — fall through to GitHub behavior
              }
              if (host === "gitlab") {
                openExternalUrl(SLASH_LINKS.gitlabCiDocs);
                showToast("The GitHub App is GitHub-only — opening GitLab CI/CD setup docs");
              } else {
                openExternalUrl(SLASH_LINKS.githubApp);
                showToast("Opening the Claude GitHub App install page");
              }
            })();
          } else {
            openExternalUrl(SLASH_LINKS.githubApp);
            showToast("Opening the Claude GitHub App install page");
          }
          return true;
        case "install-slack-app":
          openExternalUrl(SLASH_LINKS.slackApp);
          showToast("Opening the Claude Slack app install page");
          return true;
        case "chrome":
          // Premise doesn't apply: the CLI's /chrome lets a terminal drive a
          // browser. Claudius already runs *in* Chromium (Electron) and has
          // its own DOM. No URL — just say so.
          showToast("Claudius runs in Chromium already — no separate Chrome integration to configure");
          return true;
        case "ide":
          // CLI's /ide bridges a terminal to an editor. Claudius IS the
          // editor for the active workspace, so the Files page is the
          // closest analog. Same shape as the /powerup → /release-notes
          // remapping a few cases below.
          showToast("Claudius is the IDE — opening the Files browser");
          router.push("/files");
          return true;
        case "web-setup":
          // The terminal CLI's /web-setup is an interactive OAuth flow
          // (GitHub authorize → callback → token). No static landing page
          // exists — the docs are the closest stable destination and walk
          // the user through what /web-setup would have done.
          openExternalUrl(SLASH_LINKS.webSetupDocs);
          showToast("Opening the Claude Code on the web docs");
          return true;

        // ─── Platform / hosted ──────────────────────────────────────────
        case "desktop":
          // Branch on isElectron via the bridge we already capture above.
          // In Electron: small joke — the user IS the desktop user.
          // In the browser: nudge them at the GitHub Releases page (same
          // destination as the existing WebDesktopBanner — single source of
          // truth for the download URL).
          if (claudiusBridge?.isElectron) {
            showToast("You're already in the desktop app — /desktop is for CLI Claude trying to escape 🖥️");
          } else {
            openExternalUrl(SLASH_LINKS.claudiusReleases);
            showToast("Grab the Claudius desktop app from GitHub Releases");
          }
          return true;
        case "mobile":
          // CC 2.1.271 (H12) — show a scannable QR (desktop-browser analogue of
          // the CLI's /mobile QR) rather than only opening the page here.
          setOverlay("mobile");
          return true;
        case "passes":
          // CLI-only feature — the SDK does NOT advertise `/passes` in its
          // `supportedCommands()` response (verified by probing the live
          // SDK with a `query()` + `supportedCommands()` call). There's
          // also no public landing page to deep-link to; codes are minted
          // by the terminal-CLI flow against the user's MAX-plan account.
          // Honest toast beats a fake URL or a dead SDK forward.
          showToast("/passes mints guest passes from the terminal CLI — not exposed by the SDK or claude.ai");
          return true;
        case "stickers":
          // The CLI's /stickers shows an interactive shipping form which
          // Claudius can't render — but the Sticker Mule store is the
          // canonical Claude Code merch destination either way.
          openExternalUrl(SLASH_LINKS.stickers);
          showToast("Opening the Claude Code store on Sticker Mule");
          return true;
        case "upgrade":
          openExternalUrl(SLASH_LINKS.upgradePlan);
          showToast("Opening the Claude plan upgrade page");
          return true;

        // These three exist in the CLI but have no Claudius counterpart yet.
        // Toast instead of opening a URL so we don't dump the user on a
        // claude.ai page that won't recognise their local context.
        case "teleport":
          showToast("Teleport pulls a claude.ai session into the terminal CLI — Claudius doesn't import hosted sessions yet");
          return true;
        case "remote-control":
          showToast("Remote control lets claude.ai drive a terminal Claude Code session — not exposed by Claudius");
          return true;
        case "remote-env":
          showToast("Remote environments are configured on claude.ai");
          return true;

        // ─── Info / meta ────────────────────────────────────────────────
        case "feedback":
          // Same destination FeedbackBanner falls back to. /feedback is about
          // the agent experience, so it lands on claude-code's issues, not
          // Claudius's repo. (If a future user wants to file a Claudius bug,
          // they can use the picker / `/help`.)
          openExternalUrl(SLASH_LINKS.claudeCodeIssues);
          showToast("Opening the Claude Code issues page");
          return true;
        case "powerup":
          // No animated tour in Claudius. The Release notes page is the
          // closest analog — it's where "what's new in this version" lives.
          showToast("Feature tour lives on the Changelog page");
          router.push("/release-notes");
          return true;

        case "model": {
          if (args.trim()) {
            void session.setModel(args.trim(), "chat_command");
            // Fire-and-forget: the SDK may reject an unrecognized id
            // (0.3.200 rejects bad models before latching). So the toast
            // claims an *attempt*, not success — if the switch is rejected,
            // ModelSwitchNoticePanel follows with the reason and this line
            // no longer contradicts it.
            showToast(`Switching model → ${args.trim()}`);
          } else if (!openRailModelPicker()) {
            // CC 2.1.299 parity — a bare `/model` opens the SessionCard's
            // ModelPicker (the `requestOpenModelPicker()` above). Only when no
            // card claimed the request (rail hidden) keep the old hint.
            showToast("Pass a model id, e.g. /model claude-sonnet-4-6");
          }
          return true;
        }
        case "copy": {
          const last = [...session.messages].reverse().find((m) => m.role === "assistant");
          if (!last) {
            showToast("Nothing to copy");
            return true;
          }
          const text = last.blocks
            .filter((b) => b.kind === "text")
            .map((b) => (b as { text: string }).text)
            .join("\n");
          // CC 2.1.326 — only say "Copied" when something was copied: a reply
          // with no text (tool calls only) has nothing to copy, and on a
          // non-secure origin there is no clipboard API at all.
          if (!text.trim()) {
            showToast("The last response has no text to copy");
            return true;
          }
          if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) {
            showToast("Clipboard unavailable — select the text to copy");
            return true;
          }
          navigator.clipboard
            .writeText(text)
            .then(() => showToast("Copied last response"))
            .catch(() => showToast("Copy failed"));
          return true;
        }
        case "rewind": {
          // If the user is in a fresh session that was created by /clear
          // (signalled by `clearedFromSessionId`), navigate back to the
          // previous session — matching CC 2.1.191's "rewind after clear"
          // behaviour. Otherwise fall through to the existing hint toast.
          const hasUserMessages = session.messages.some((m) => m.role === "user");
          if (!hasUserMessages && clearedFromSessionId) {
            const target = clearedFromSessionId;
            setClearedFromSessionId(null);
            if (session.sessionId) {
              window.sessionStorage.removeItem(`cleared:${session.sessionId}`);
            }
            openSessionHere(target);
            showToast("Resuming previous session…");
          } else {
            showToast("Hover any user message and click ↺ Rewind here");
          }
          return true;
        }
        default:
          return false;
      }
    },
    // `claudiusBridge` identity is stable for the lifetime of the renderer
    // (see lib/client/useElectron.ts), so listing it doesn't churn the
    // callback — but eslint-rule-of-hooks wants it spelled out so a future
    // bridge-identity change doesn't silently break the /desktop branch.
    [router, session, showToast, startGoal, claudiusBridge, activePromptColor, cycleFocus, setFocusLevel, isZen, clearedFromSessionId, activeWorkspaceId, openSessionHere, openRailModelPicker, isSplitPane],
  );

  // CC 2.1.290 parity ("[VSCode] Added a screen reader announcement, "Message
  // queued.", when you send a message while Claude is working"). A polite
  // live region below; cleared before each announcement so a second queued
  // message is read out again, and emptied a few seconds later.
  const [liveAnnouncement, setLiveAnnouncement] = useState("");
  const announceTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const announce = useCallback((message: string) => {
    if (announceTimer.current) clearTimeout(announceTimer.current);
    // Clear on a timer, not synchronously: `announce` also runs from effects
    // (CC 2.1.337 waiting-prompt announcement), where a sync setState would
    // cascade a render.
    announceTimer.current = setTimeout(() => {
      setLiveAnnouncement("");
      announceTimer.current = setTimeout(() => {
        setLiveAnnouncement(message);
        announceTimer.current = setTimeout(() => setLiveAnnouncement(""), 5000);
      }, 100);
    }, 0);
  }, []);
  useEffect(
    () => () => {
      if (announceTimer.current) clearTimeout(announceTimer.current);
    },
    [],
  );

  // CC 2.1.337 parity — "[VSCode] Fixed screen readers missing a waiting
  // prompt when you return to its session". The prompt cards don't take
  // focus (a stray Enter must not answer them), so say which prompt this
  // session is waiting on: when you switch (back) to it, when you come back
  // to the browser tab or window, and when one arrives. Each prompt is read
  // once per visit.
  // U22l3 — a gating prompt card is pending in front of the composer: the
  // blocking permission modal or the docked non-blocking one, the live ask
  // (inline) or the resurrected one, the plan, an elicitation. When the last
  // one closes with the focus left on `body`, PromptInput takes it back.
  const promptCardOpen = Boolean(
    session.pendingBlockingPermission ||
      session.pendingNonBlockingPermission ||
      session.pendingAsk ||
      resurrectedAsk ||
      session.pendingPlan ||
      session.pendingElicitation,
  );
  const waiting = waitingPromptAnnouncement({
    // CC 2.1.347 — the modal's ask (the one stalling the turn) first; a
    // docked non-blocking ask is announced as such, after the others.
    permission: session.pendingBlockingPermission ?? session.pendingNonBlockingPermission,
    ask: session.pendingAsk,
    elicitation: session.pendingElicitation,
    plan: session.pendingPlan,
  });
  const waitingKey = waiting?.key ?? null;
  const waitingMessage = waiting?.message ?? null;
  const announcedWaitingRef = useRef<{ sessionId: string | null; key: string | null }>({
    sessionId: null,
    key: null,
  });
  useEffect(() => {
    const sid = session.sessionId ?? null;
    if (announcedWaitingRef.current.sessionId !== sid) {
      announcedWaitingRef.current = { sessionId: sid, key: null };
    }
    if (!waitingKey || !waitingMessage || announcedWaitingRef.current.key === waitingKey) return;
    if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
    announcedWaitingRef.current = { sessionId: sid, key: waitingKey };
    announce(waitingMessage);
  }, [session.sessionId, waitingKey, waitingMessage, announce]);
  // Coming back to the browser tab/window re-reads the waiting prompt: one
  // that arrived while the tab was hidden went into a live region nobody was
  // reading (and the effect above skips announcing while hidden).
  const currentWaitingRef = useRef<{ key: string | null; message: string | null }>({ key: null, message: null });
  useEffect(() => {
    currentWaitingRef.current = { key: waitingKey, message: waitingMessage };
  }, [waitingKey, waitingMessage]);
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState !== "visible") return;
      const { key, message } = currentWaitingRef.current;
      if (!key || !message) return;
      announcedWaitingRef.current = { ...announcedWaitingRef.current, key };
      announce(message);
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, [announce]);

  const handleSend = useCallback(
    (
      text: string,
      images?: Array<{ id?: string; ordinal?: number; data: string; mediaType: string }>,
      opts?: { fromSuggestion?: boolean; inlinePastes?: string[] },
    ): Promise<SendResult> | undefined => {
      // CC 2.1.299 parity — paths that hand the text to `session.send`
      // return its `SendResult` (ok = the server has it; otherwise `error`
      // says why, which picks the composer's hint copy) so the composer can
      // put an undelivered message back in the box. Paths that handle the
      // text locally (native dialogs, toasts) return undefined, which the
      // composer treats as consumed — the historical behaviour.
      const delivered = (p: Promise<SendResult>): Promise<SendResult> =>
        p.catch(() => ({ ok: false, error: "unknown" }));
      // A live AskUserQuestion blocks the agent in `canUseTool`. If the user
      // sends a new message instead of answering, treat it as moving on:
      // decline the ask (empty answers → the SDK gets a graceful deny), which
      // resolves that promise so the agent can process this message AND clears
      // `pendingAsk` so the inline form collapses into its historic position —
      // the AskUserQuestion tool-call row (with its "Reopen" pill) stays put in
      // the transcript. Without this the message would just queue behind the
      // still-blocked turn and the question would sit there unresolved.
      if (session.pendingAsk) {
        void session.submitAskAnswer(session.pendingAsk.requestId, []);
      }
      const trimmed = text.trim();
      // CC 2.1.354 — "Fixed /goal not setting a goal, or losing the file, when
      // sent with a file attached". The images gate below keeps every other
      // command away from attachments, but `/goal <objective>` with an image
      // sets the goal and starts Claude WITH the image. A user's own `/goal`
      // (or a command owning the alias) still wins; `clear`/`--help`/no
      // objective fall through to the plain send, which keeps the image.
      const goalWithImages = goalCommandWithImages(
        trimmed,
        images?.length ?? 0,
        (head) => userCommandShadowsBuiltin(head, sdkCommands) || userCommandOwnsAlias(head, sdkCommands),
      );
      if (goalWithImages) {
        if (session.pending) announce("Message queued.");
        return delivered(
          startGoal(goalWithImages.goalText, goalWithImages.sendText, images, {
            announce: true,
            reportsFailureInline: true,
            inlinePastes: opts?.inlinePastes,
          }),
        );
      }
      // Slash dispatch only when there are no images attached AND the head
      // actually looks like a command name. CC 2.1.246 — `/`-prefixed prose
      // whose head isn't a command identifier (`/--flag`, `/usr/bin/x …`, a
      // path) is ordinary text and must be sent to the model, not rejected as
      // "Unknown command". A command-shaped-but-unknown head still dispatches
      // (and toasts as a typo) via the branch below.
      const slashHead = trimmed.startsWith("/") ? (trimmed.slice(1).split(/\s+/, 1)[0] ?? "") : "";
      if (trimmed.startsWith("/") && !images?.length && isSlashCommandHead(slashHead)) {
        const head = slashHead;
        const args = trimmed.slice(1 + head.length).trim();
        // CC 2.1.287 — a user/project/plugin command that shares a name with a
        // built-in (/usage, /context, /cost, /stats, …) must run the user's
        // command, not Claudius's native dialog. When the SDK reports a
        // non-builtin command of this name, forward to the SDK first.
        // CC 2.1.346 — likewise a user command named like a built-in's ALIAS
        // (`/new` → `/clear`): a typed alias runs the command that has it as
        // its name, so the user's `/new` goes to the SDK, not native clear.
        if (userCommandShadowsBuiltin(head, sdkCommands) || userCommandOwnsAlias(head, sdkCommands)) {
          return delivered(session.send(text, undefined, { asSlashCommand: true, reportsFailureInline: true }));
        }
        const cmd = findSlashCommand(head);
        // CC 2.1.326 — `/clear --help` etc. show usage instead of running.
        // Only Claudius's own commands: the engine answers `--help` for the
        // ones it handles (`sdk`, and natives that forward their arguments
        // to it, like `/fast`), so those are still forwarded.
        if (cmd && cmd.handler !== "sdk" && !cmd.forwardsArgsToSdk && isHelpRequest(args)) {
          setHelpTopicName(cmd.name);
          setOverlay("help");
          return;
        }
        if (cmd?.id === "fast") {
          // CC 2.1.299 parity — a bare `/fast` opens the SessionCard's
          // ModelPicker (its fast-mode row). `/fast on|off` etc. still go to
          // the SDK unchanged, as does a bare `/fast` when no card claims the
          // request (rail hidden, or the active model has no fast mode — the
          // picker would have no fast row). Handled here rather than in
          // `runNative` so the forward keeps the send-outcome contract: an
          // undelivered `/fast on` goes back in the box like any other send.
          if (
            resolveFastCommandArgs(args).action === "open-picker" &&
            openRailModelPicker({ focus: "fast" })
          ) {
            return;
          }
          return delivered(session.send(text, undefined, { asSlashCommand: true, reportsFailureInline: true }));
        }
        if (cmd?.handler === "native") {
          if (runNative(cmd.id, args)) return;
          // Registry classifies as `native` but `runNative` returned false
          // (the `default:` arm — a registry entry whose case got removed
          // without delisting the command). Don't let it fall through to
          // the "unknown command" toast, which would misclassify a known
          // command as a typo. Surface the real condition.
          showToast(`/${cmd.name} isn't wired up yet`);
          return;
        }
        if (cmd?.handler === "external") {
          // Per-command explanation when we have one; generic fallback
          // otherwise. The toast is the *only* feedback for these, since
          // the registry classifies them as "advertise but don't run."
          showToast(EXTERNAL_SLASH_MESSAGE[cmd.id] ?? `/${cmd.name} is terminal/hosted only`);
          return;
        }
        if (cmd?.handler === "sdk") {
          // SDK-interpreted slash command (e.g. /compact, /init, /heapdump).
          // We trust the static registry — `session.slashCommands` is
          // populated async from the SDK's `system:init` event and is
          // legitimately empty during the brief startup window AND in
          // sessions where the init payload's slash_commands field came
          // back empty for any reason. Gating on it caused legit commands
          // like /compact to toast "not recognised" while the SDK was
          // perfectly ready to handle them.
          //
          // The trade-off: if a registry entry is misclassified as `sdk`
          // and the SDK truly doesn't know it, the SDK's own response —
          // an error message or a clarifying system event — lands in chat.
          // That's the right place for that signal, not a client-side
          // toast that can't see the live SDK state reliably.
          //
          // Route through the no-echo path so the chat shows a "Running
          // /compact…" pill instead of a user message whose text is the
          // literal slash command. The SDK still receives the text and
          // interprets it as a slash; its eventual reply (compact_boundary,
          // init system message, etc.) lands as its own event.
          return delivered(session.send(text, undefined, { asSlashCommand: true, reportsFailureInline: true }));
        }
        // Not in the curated registry. Two possibilities:
        //
        //  1. It's a plugin / SDK-supplied command the registry doesn't
        //     hardcode but the live SDK reports via system:init
        //     (`session.slashCommands`) — those should still flow through as
        //     SDK slash commands so plugin-installed commands keep working.
        //
        //  2. It's a typo or a command that doesn't exist anywhere — silently
        //     sending `/lkjasdf` to the model is the wrong default (it
        //     confuses the model AND eats the user's input). Toast and stop.
        //  3. CC 2.1.336 — an MCP prompt (`/mcp__srv__prompt`) whose server is
        //     still connecting isn't in that list yet. Forward it anyway: the
        //     engine waits for the server, or reports an unknown prompt inline.
        if (session.slashCommands.includes(head) || isMcpPromptHead(head)) {
          return delivered(session.send(text, undefined, { asSlashCommand: true, reportsFailureInline: true }));
        }
        // CC 2.1.352 — a name the SDK lists in another Unicode form (NFD
        // `café` read off APFS, typed as NFC). Send the SDK's own spelling,
        // keeping the arguments; still case-sensitive, like the check above.
        const listed = findListedSlashCommand(session.slashCommands, head);
        if (listed) {
          const respelled = `/${listed}${trimmed.slice(1 + head.length)}`;
          return delivered(session.send(respelled, undefined, { asSlashCommand: true, reportsFailureInline: true }));
        }
        showToast(`Unknown command: /${head} — type / to see what's available`);
        return;
      }
      // Sent mid-turn, the message waits behind the running turn — say so.
      // Checked from the send itself (not the queue's length), because under
      // `queueDispatchMode: "asap"` the message skips Claudius's queue and
      // goes straight into the SDK's.
      if (session.pending) announce("Message queued.");
      return delivered(
        session.send(
          text,
          images,
          {
            reportsFailureInline: true,
            ...(opts?.fromSuggestion ? { fromSuggestion: true } : {}),
            ...(opts?.inlinePastes?.length ? { inlinePastes: opts.inlinePastes } : {}),
          },
        ),
      );
    },
    [runNative, startGoal, session, showToast, sdkCommands, announce, openRailModelPicker],
  );

  // Goal submit — set the tracked objective AND kick off Claude with the same
  // text as the opening prompt (so a goal "starts working" like the CLI rather
  // than sitting passively), via the shared `startGoal`. The goal text is sent
  // verbatim — no slash dispatch — since the goal input disables commands.
  // CC 2.1.354 — an image-only submit has no objective: it used to call
  // `setGoal("")`, clearing the goal; now it just sends the images.
  const handleGoalSubmit = useCallback(
    async (text: string, images?: AttachedImage[]) => {
      const plan = planGoalSubmit(text, images?.length ?? 0);
      if (plan.kind === "none") return;
      if (plan.kind === "send-only") {
        void session.send(text.trim(), images);
        return;
      }
      void startGoal(plan.goalText, text.trim(), images, { sendIfGoalFails: true });
    },
    [session, startGoal],
  );

  // ── Prompt history (shell-style recall) ─────────────────────────────────
  // The previously sent user prompts, oldest → newest, for the composer's
  // Cmd/Ctrl+↑/↓ recall. We flatten each user message's text blocks and hand
  // them to `buildPromptHistoryEntries`, which strips the `[Image #N]`
  // attachment tokens that have no image to re-attach (CC 2.1.348 keeps the
  // rest), drops empties, and collapses consecutive duplicates so repeated
  // re-runs don't pad the history. CC 2.1.295 parity — queued messages lifted
  // back into the composer this session are merged in chronologically too.
  const liftedForSession = session.sessionId ? liftedHistory[session.sessionId] : undefined;
  // CC 2.1.348 — entries keep the images they were sent with, so recalling a
  // (stopped) prompt brings its screenshot back too.
  const promptHistory = useMemo(() => {
    const sent: SentPromptEntry<AttachedImage>[] = [];
    for (const m of session.messages) {
      if (m.role !== "user") continue;
      const text = m.blocks.map((b) => (b.kind === "text" ? b.text : "")).join("");
      sent.push({ text, at: m.createdAt, images: m.images });
    }
    return buildPromptHistoryEntries(sent, liftedForSession);
  }, [session.messages, liftedForSession]);

  // ── Context-warning Compact action ──────────────────────────────────────
  // Count of compaction dividers in the transcript. A successful /compact
  // (manual or summary-derived) increments this; we use the edge as the
  // "compaction finished" signal rather than `pending` alone, since /compact
  // is fired as a slash command and the boundary is the event we care about.
  // Latest SDK rate-limit payload per limit type (use-session de-dupes the
  // entries by `rateLimitType`) — fed to the Activity rail's usage card.
  const rateLimitEvents = useMemo(
    () => session.systemEntries.flatMap((e) => (e.kind === "rate_limit" && e.rateLimit ? [e.rateLimit] : [])),
    [session.systemEntries],
  );
  const compactBoundaryCount = session.systemEntries.filter(
    (e) => e.kind === "compact_boundary",
  ).length;
  const compactStartCountRef = useRef(0);
  const compactSawPendingRef = useRef(false);
  // Latest context reading, mirrored into a ref so the completion effect can
  // snapshot it without taking ctxSummary as a dep (which would re-run it on
  // every poll).
  const ctxSummaryRef = useRef<ContextSummary | null>(ctxSummary);
  useEffect(() => {
    ctxSummaryRef.current = ctxSummary;
  }, [ctxSummary]);
  // The context reading at the moment compaction finished — settle ends as
  // soon as a *different* reading (a fresh poll) replaces it.
  const ctxSettleBaselineRef = useRef<ContextSummary | null>(null);

  // Kick off a tracked /compact. Shared by both the warning banner's button
  // and the StatusLine header button — `setCompacting(true)` makes the
  // ContextWarningBanner render its "Compacting…" indicator for the duration
  // regardless of whether the warning threshold was crossed, so compacting
  // from the header surfaces the same feedback as compacting from the banner.
  const startCompaction = useCallback(() => {
    // Guard: send() queues behind a running turn, so don't kick off a
    // compaction we can't track. Both buttons are also disabled in this
    // state, but guard here too in case it's invoked another way.
    if (compacting || session.pending) return;
    compactStartCountRef.current = compactBoundaryCount;
    compactSawPendingRef.current = false;
    setCompacting(true);
    handleSend("/compact");
  }, [compacting, session.pending, compactBoundaryCount, handleSend]);

  // Resolve the compacting state. Done when a new compact_boundary lands;
  // fall back to a pending true→false edge (compaction errored / no-op) so the
  // indicator never sticks.
  useEffect(() => {
    if (!compacting) return;
    if (session.pending) compactSawPendingRef.current = true;
    const finishedWithBoundary = compactBoundaryCount > compactStartCountRef.current;
    const finishedWithoutBoundary = compactSawPendingRef.current && !session.pending;
    if (finishedWithBoundary || finishedWithoutBoundary) {
      setCompacting(false);
      // Re-poll context now and hide the banner until that fresh reading lands.
      ctxSettleBaselineRef.current = ctxSummaryRef.current;
      setCtxSettling(true);
      setCtxRefreshSignal((n) => n + 1);
    }
  }, [compacting, session.pending, compactBoundaryCount]);

  // Safety net: never leave the progress bar spinning forever.
  useEffect(() => {
    if (!compacting) return;
    const id = window.setTimeout(() => setCompacting(false), 120_000);
    return () => window.clearTimeout(id);
  }, [compacting]);

  // End the post-compact settle window as soon as a fresh context reading
  // lands (ctxSummary is a new object per poll), or after a short safety cap.
  useEffect(() => {
    if (!ctxSettling) return;
    if (ctxSummary !== ctxSettleBaselineRef.current) {
      setCtxSettling(false);
      return;
    }
    const id = window.setTimeout(() => setCtxSettling(false), 4_000);
    return () => window.clearTimeout(id);
  }, [ctxSettling, ctxSummary]);

  // ── "Resume from summary" offer ─────────────────────────────────────────
  // The session has sat idle long enough for the prompt cache to expire and
  // is big enough that the next turn re-sending it all is expensive, so offer
  // to /compact first (Claude Code TUI's stale-resume dialog). Staleness is
  // measured at the latest context reading, so it's re-checked on bind and on
  // every idle poll — see lib/shared/resume-from-summary.ts.
  const { enabled: resumeSummaryEnabled, setEnabled: setResumeSummaryEnabled } =
    useResumeFromSummaryEnabled();
  const lastActivity = useMemo(() => lastActivityAt(session.messages), [session.messages]);
  // CC 2.1.347 — TTL for the StatusLine's prompt-cache countdown: the bucket
  // the last main-thread cache write used (it reflects every settings source
  // and the env override), else the explicit user-scope setting, else null
  // (chip hidden — never guessed from the subscription type).
  const promptCacheTtl = resolvePromptCacheTtl({
    setting: promptCacheTtlSetting,
    observed: session.observedPromptCacheTtl,
  });
  // `${sessionId}:${lastActivityAt}` of the offer the user last answered. A
  // new message moves lastActivityAt, so the offer can return the next time
  // this session goes stale — but never re-pops for the same idle stretch.
  const [resumeOfferAnswered, setResumeOfferAnswered] = useState<string | null>(null);
  const resumeOfferCandidate =
    resumeSummaryEnabled &&
    session.sessionId &&
    !session.replaying &&
    !session.pending &&
    !session.readOnly &&
    !compacting &&
    !ctxSettling &&
    ctxSummary
      ? staleResumeOffer({
          lastActivityAt: lastActivity,
          totalTokens: ctxSummary.totalTokens,
          now: ctxSummary.readAt,
        })
      : null;
  const resumeOfferKey = resumeOfferCandidate
    ? `${session.sessionId}:${resumeOfferCandidate.lastActivityAt}`
    : null;
  const resumeOffer =
    resumeOfferCandidate && resumeOfferKey !== resumeOfferAnswered ? resumeOfferCandidate : null;

  // CC 2.1.334 — the nudge measures toward the auto-compact threshold when
  // auto-compact is on (auto now compacts near 400K on 1M models), not the
  // full window.
  const ctxWarningReading = useMemo(() => contextWarningReading(ctxSummary), [ctxSummary]);
  const showContextWarning =
    !ctxSettling &&
    // The offer already carries a Compact action; don't stack two.
    !resumeOffer &&
    shouldShowContextWarning(ctxWarningReading, contextWarningPct);

  const onRenameSubmit = useCallback(
    async (title: string) => {
      const sid = session.sessionId;
      if (!sid) return;
      const r = await session.renameTitle(title);
      setOverlay(null);
      if (!r.ok) showToast(`Rename failed: ${r.error}`, WARNING_TOAST_MS);
      else showToast(renameToastText(r.warning), r.warning ? WARNING_TOAST_MS : undefined);
    },
    [session, showToast],
  );
  /** RecapBanner's inline title edit — same warning toast as `/rename`. */
  const onRecapRename = useCallback(
    async (title: string) => {
      const r = await session.renameTitle(title);
      if (r.ok && r.warning) showToast(renameToastText(r.warning), WARNING_TOAST_MS);
      return r;
    },
    [session, showToast],
  );

  // Scope the session-picker dropdown to the active workspace. A session
  // belongs to this workspace when its cwd equals the workspace rootPath —
  // the same exact-match rule the server uses for `/api/sessions?workspaceId`.
  // The currently-bound `session.sessionId` is always kept so the picker
  // label has a matching row to highlight even when that session belongs to
  // another workspace (e.g. a stale `?session=` URL); the auto-add effect
  // below makes sure that escape-hatch session does NOT get persisted into
  // this workspace's openTabs strip — which used to be the leak that put
  // foreign sessions in the dropdown permanently.
  //
  // While the workspace list / URL param is still resolving (`root` null),
  // return [] rather than the unfiltered `session.sessions`. A briefly
  // empty dropdown is the correct UX; the previous fallback was responsible
  // for "new workspace opens with many sessions" because `session.sessions`
  // is server-fetched cross-workspace and only client-side filtering keeps
  // it scoped.
  const pickerSessions = useMemo(() => {
    const root = contextRoot;
    if (!root) return [];
    const activeId = session.sessionId;
    return session.sessions.filter((s) => s.cwd === root || s.id === activeId);
  }, [session.sessions, session.sessionId, contextRoot]);

  // Account shown in the cost overlay. `session.account` is the live,
  // authoritative answer, but it only arrives with the `ready` SSE event —
  // so a tab opened on a reaped session (or one still spinning up) would
  // show no attribution at all on the very panel where "who is being billed
  // for this?" is the question. Fall back to the pin persisted in the
  // sessions listing, which is the same value `ready` will report once it
  // lands. Undefined on both sides stays null: never guess the account.
  const costAccount = useMemo(() => {
    if (session.account) return session.account;
    const row = session.sessions.find((s) => s.id === session.sessionId);
    return row?.accountId && row.accountLabel
      ? { id: row.accountId, label: row.accountLabel }
      : null;
  }, [session.account, session.sessions, session.sessionId]);

  // Build the SessionInfo list used by `tabLabelFor` below. We patch
  // synthetic `{ id, title }` rows for any open tab that isn't (yet)
  // present in `session.sessions` but has a title in the persisted
  // `openTabTitles` map. Live entries always win — so renames flowing
  // through `refreshSessions` keep priority, and the fallback only fires
  // for the gaps described where `openTabTitles` is declared.
  const sessionsForTabs = useMemo<SessionInfo[]>(() => {
    const known = new Set(session.sessions.map((s) => s.id));
    const extras: SessionInfo[] = [];
    for (const id of openTabs) {
      if (known.has(id)) continue;
      const title = openTabTitles[id];
      if (title) extras.push({ id, title });
    }
    return extras.length === 0 ? session.sessions : [...session.sessions, ...extras];
  }, [session.sessions, openTabs, openTabTitles]);

  // The session tab strip, built once and mounted in one of three spots
  // depending on the IntelliJ-style "Tab placement" pref: above the chat
  // column ("top", inside <main>), or as a vertical column beside it
  // ("left" — between the side nav and the chat; "right" — between the chat
  // and the activity panel). Switching placement remounts the strip, which
  // only resets its transient UI (scroll offset, open menus).
  const sessionTabs = (
    <SessionTabs
      tabs={openTabs.map((id) => {
        // Status resolution for the dot on each tab:
        //   - active tab → derive from local useSession state (freshest;
        //     pending flips before the next server poll lands).
        //   - non-active but in `session.sessions` → use the server's
        //     in-memory status. Refreshed on the active session's
        //     `result` event and on visibilitychange, so the dots track
        //     real state without a dedicated SSE per tab.
        //   - reaped (id missing from the live list) → "background". The
        //     SDK process is gone; clicking the tab will resume from
        //     disk via /api/sessions/:id/stream.
        //   - the split pane's tab → the live status that pane reports
        //     (same freshness as the active tab, from its own stream).
        const splitLive = id === splitId && splitInfo?.id === id ? splitInfo : null;
        let status: TabStatus;
        if (id === session.sessionId) {
          status = paneStatus;
        } else if (splitLive) {
          status = splitLive.status;
        } else {
          const live = session.sessions.find((s) => s.id === id);
          status = live?.status ?? "background";
        }
        return {
          id,
          label:
            id === session.sessionId
              ? tabLabelFor(id, sessionsForTabs, session.sessionTitle)
              : tabLabelFor(id, sessionsForTabs, splitLive?.title),
          status,
          unread: notifications.unreadBySession[id],
          pinned: pinnedSet.has(id),
          split: id === splitId,
        };
      })}
      activeId={session.sessionId}
      onSelect={(id) => {
        // With the split open a tab click targets the focused pane, and a tab
        // already on screen just moves focus to its pane (see resolveTabSelect).
        const action = resolveTabSelect({
          id,
          primaryId: session.sessionId,
          splitId,
          focused: focusedPane,
        });
        if (action.kind === "focus") {
          focusPane(action.pane);
        } else if (action.pane === "split") {
          setSplitClaimOnOpen(true);
          setSplitSession(id);
        } else if (id !== session.sessionId) {
          primaryTargetRef.current = id;
          session.switchSession(id);
        }
        // "Selecting" a tab implies "I'm looking at this session now" —
        // clear its unread badge AND its contribution to the bell-tile
        // total. Re-selecting the current tab is harmless: the action
        // exits early when the per-session count is already 0.
        void notifications.markSessionRead(id);
      }}
      onClose={(id) => {
        // Closing a tab implies "I'm done with this session". Clear the
        // session's unread notifications so they don't linger as ghosts
        // on the workspace badge — orphaned counts were the symptom that
        // surfaced this code path. markSessionRead exits cheaply when the
        // per-session count is already 0, so the order doesn't matter.
        void notifications.markSessionRead(id);
        closeTab(id);
      }}
      onCloseAll={() => {
        // Same contract as onClose, but across every currently-open tab.
        // closeAllTabs returns the ids it actually closed (empty when the
        // user cancels its confirm), so we only mark notifications read
        // for tabs that really went away.
        const closed = closeAllTabs();
        for (const id of closed) void notifications.markSessionRead(id);
      }}
      onNew={() => void session.createNewSession()}
      onReopen={reopenClosedTab}
      onReorder={reorderTab}
      onTogglePin={togglePin}
      labelMaxWidth={tabLabelMaxWidth ?? undefined}
      onLabelWidthChange={onTabLabelWidthChange}
      placement={tabPlacement}
      onPlacementChange={setTabPlacement}
      splitOpen={splitOpen}
      focusedId={splitOpen && focusedPane === "split" ? splitId : null}
      onToggleSplit={toggleSplit}
      onOpenInSplit={openInSplit}
      onOpenInWindow={popOutSession}
    />
  );

  // Title shown in the pane header (split view) / detached window.
  const paneTitle = session.sessionId
    ? tabLabelFor(session.sessionId, isMain ? sessionsForTabs : session.sessions, session.sessionTitle)
    : "Starting…";
  // A detached window's OS title follows its chat, so Cmd+` / the Window
  // menu can tell several apart.
  useEffect(() => {
    if (!isWindow) return;
    document.title = `${paneTitle} · Claudius`;
  }, [isWindow, paneTitle]);

  const paneContext = useMemo<ChatPane>(
    () => ({ variant, active: paneActive, sessionId: session.sessionId }),
    [variant, paneActive, session.sessionId],
  );

  const proseStyle = proseMaxWidth
    ? ({ "--prose-max-width": proseMaxWidth } as CSSProperties)
    : undefined;
  // Split view sizes the left pane by the divider ratio, and makes it a
  // containing block (`contain: layout`) so `position: fixed` modals, toasts
  // and lightboxes rendered inside it cover this pane rather than the window.
  const mainStyle: CSSProperties | undefined = splitOpen
    ? { ...proseStyle, flex: `${splitRatio} 1 0px`, contain: "layout" }
    : proseStyle;

  // Modals, overlays and the toast. Rendered at the root normally (they cover
  // the window, as always); with the split open they move inside the left
  // pane so each pane's prompts stay with their own chat.
  const paneOverlays = (
    <>
      {liveOpenBash && (
        <BashViewer
          bash={liveOpenBash}
          messages={session.messages}
          onClose={() => setOpenBash(null)}
        />
      )}

      {overlay === "help" && (
        <HelpOverlay
          sdkSlashCommands={session.slashCommands}
          sdkSkills={session.skills}
          sessionId={session.sessionId}
          topic={helpTopicName}
          onClose={() => {
            setOverlay(null);
            setHelpTopicName(null);
          }}
        />
      )}
      {overlay === "skills" && (
        <SkillsOverlay
          agents={session.agents}
          skills={session.skills}
          slashCommands={session.slashCommands}
          sessionId={session.sessionId}
          cwd={session.cwd}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "cost" && (
        <CostOverlay
          usage={session.usage}
          model={session.model}
          planUsage={session.planUsage}
          account={costAccount}
          accountsConfigured={session.accountsConfigured}
          sessionId={session.sessionId}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "diff" && (
        <DiffOverlay
          workspaceId={activeWorkspaceId}
          onClose={() => setOverlay(null)}
          // CC 2.1.260 (H5) — refresh the diff live as Claude edits files.
          refreshToken={diffRefreshToken(session.recentEdits)}
        />
      )}
      {overlay === "mobile" && (
        <MobileQrOverlay url={SLASH_LINKS.mobileApp} onClose={() => setOverlay(null)} />
      )}
      {overlay === "output-style" && session.sessionId && (
        <OutputStyleOverlay
          sessionId={session.sessionId}
          onClose={() => setOverlay(null)}
          onNotice={showToast}
        />
      )}
      {overlay === "status" && (
        <StatusOverlay
          sessionId={session.sessionId}
          cwd={session.cwd}
          workspaceId={activeWorkspaceId}
          model={session.model}
          permissionMode={session.permissionMode}
          ready={session.ready}
          pending={session.pending}
          toolCount={0}
          agentCount={session.agents.length}
          skillCount={session.skills.length}
          slashCount={session.slashCommands.length}
          mainAgent={session.mainAgent}
          agentCwd={session.agentCwd}
          account={session.account ?? null}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "rename" && (
        <RenameOverlay onSubmit={onRenameSubmit} onClose={() => setOverlay(null)} />
      )}
      {overlay === "context" && (
        <ContextOverlay sessionId={session.sessionId} onClose={() => setOverlay(null)} />
      )}
      {overlay === "worktrees" && (
        <WorktreesOverlay
          cwd={session.cwd}
          onClose={() => setOverlay(null)}
          onOpen={(path) => {
            setOverlay(null);
            void session.createSessionAt(path);
            showToast(`New session in ${path}`);
          }}
        />
      )}

      {session.pendingPlan && (
        <PlanOverlay
          plan={session.pendingPlan}
          onClose={(feedback) => {
            // Closing without an explicit accept/reject is a soft reject —
            // we still have to resolve the SDK's canUseTool promise or the
            // agent hangs. Send a generic "user dismissed" deny, or the
            // feedback the user had typed (CC 2.1.341), so closing keeps it.
            void session.resolvePlan({ kind: "reject", message: feedback ?? "User dismissed the plan." });
            showToast(feedback ? "Plan closed — feedback sent, still in plan mode" : "Plan dismissed — still in plan mode");
          }}
          // CC 2.1.328 — "Accept & use auto mode" unless `disableAutoMode`.
          autoModeAvailable={!autoModeDisabled}
          onAccept={(editedPlan, mode) => {
            void session.resolvePlan({ kind: "accept", editedPlan, ...(mode ? { mode } : {}) });
            // The server can still refuse auto (a model that can't run it, or
            // a `disableAutoMode` this tab hadn't loaded yet) and use
            // acceptEdits, so the auto toast doesn't claim a mode: the mode
            // badge, driven by the server's `mode_changed`, shows which.
            const accepted = editedPlan ? "Edited plan accepted" : "Plan accepted";
            showToast(mode === "auto" ? `${accepted} — auto mode requested` : `${accepted} — switched to acceptEdits`);
          }}
          onReject={(feedback) => {
            // CC 2.1.341 — the feedback reaches Claude as the deny message.
            void session.resolvePlan(feedback ? { kind: "reject", message: feedback } : { kind: "reject" });
            showToast(feedback ? "Feedback sent — Claude keeps planning" : "Plan rejected — keep iterating");
          }}
        />
      )}

      {/* CC 2.1.347 — only asks Claude is waiting on get the modal; a
          `nonBlocking` one docks above the composer (see below). */}
      {session.pendingBlockingPermission && (
        <PermissionPrompt
          // Keyed per request so the deny panel / feedback text of an
          // answered prompt don't carry over to the next one in the queue.
          key={session.pendingBlockingPermission.requestId}
          request={session.pendingBlockingPermission}
          queueTotal={session.pendingBlockingPermissionCount}
          onResolve={(d) => session.resolvePermission(session.pendingBlockingPermission!.requestId, d)}
          autoModeAvailable={!autoModeDisabled && session.permissionMode !== "auto"}
          onSwitchToAutoMode={() => void session.setPermissionMode("auto")}
        />
      )}

      {/* MCP elicitation — form input or a URL to open (sign-in). Shown only
          when no permission prompt is up so two modals never stack; a
          pending permission is the agent's own tool call and goes first.
          (CC 2.1.347 — a docked non-blocking ask isn't a modal, so it
          doesn't hold the elicitation back.) */}
      {!session.pendingBlockingPermission && session.pendingElicitation && (
        <McpElicitationPrompt
          key={session.pendingElicitation.requestId}
          request={session.pendingElicitation}
          queueTotal={session.pendingElicitationCount}
          onResolve={(d) => session.resolveElicitation(session.pendingElicitation!.requestId, d)}
        />
      )}

      {/* The live ask now renders inline inside the transcript (see
          MessageList's `pendingAsk` prop) so the user can read the model's
          preceding message before answering. Only the resurrected/historic
          ask below still uses the fixed modal. */}

      {/* Resurrected modal — only renders when there's NO live ask in flight
          so the two can never stack. Submitting feeds the answers as a fresh
          user prompt instead of through `submitAskAnswer` (the SDK has no
          matching pending requestId on the server side anymore). */}
      {!session.pendingAsk && resurrectedAsk && (
        <AskUserQuestionPrompt
          request={{
            type: "ask_user_question",
            requestId: resurrectedAsk.requestId,
            toolUseId: resurrectedAsk.toolUseId,
            questions: resurrectedAsk.questions,
          }}
          sessionLabel={
            session.sessionId
              ? tabLabelFor(session.sessionId, session.sessions, session.sessionTitle)
              : null
          }
          onSubmit={(answers) => {
            const text = formatAskAsPrompt(resurrectedAsk.questions, answers);
            setResurrectedAsk(null);
            handleSend(text);
          }}
          onCancel={() => setResurrectedAsk(null)}
          onMinimize={() => setResurrectedAsk(null)}
        />
      )}

      {toast && (
        <div
          data-testid="chat-toast"
          className="pointer-events-none fixed bottom-24 left-1/2 z-50 -translate-x-1/2 rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-xs shadow-2xl"
        >
          {toast}
        </div>
      )}
    </>
  );

  // The chat column (status line, transcript, composer) for this pane.
  const chatMain = (
      <main
        ref={mainRef}
        data-pane-name="chat-area"
        // Split view: this is the left pane. The attribute scopes pane-local
        // DOM lookups (composer focus, find bar) and the containment below
        // keeps this pane's modals and toasts inside it.
        data-chat-pane={splitOpen ? "primary" : undefined}
        className="relative flex h-full min-w-0 flex-1 flex-col"
        style={mainStyle}
        onPointerDownCapture={splitOpen ? () => setFocusedPane("primary") : undefined}
        onFocusCapture={splitOpen ? () => setFocusedPane("primary") : undefined}
      >
        {isMain && tabPlacement === "top" && !splitOpen && sessionTabs}
        {splitOpen && (
          <ChatPaneHeader
            pane="primary"
            title={paneTitle}
            active={paneActive}
            onPopOut={session.sessionId ? () => popOutSession(session.sessionId!) : undefined}
          />
        )}
        {isSplitPane && (
          <ChatPaneHeader
            pane="split"
            title={paneTitle}
            active={paneActive}
            onPopOut={session.sessionId && split ? () => split.onPopOut(session.sessionId!) : undefined}
            onClose={split?.onClose}
          />
        )}
        {isWindow && (
          <ChatPaneHeader
            pane="window"
            title={paneTitle}
            active
            onDock={
              session.sessionId
                ? () => dockChatWindow(kind, contextId, session.sessionId!)
                : undefined
            }
          />
        )}
        {isMain && openTabs.length === 0 ? (
          <div className="flex flex-1 items-center justify-center text-center">
            <div className="flex max-w-sm flex-col items-center px-6 py-12">
              <ClaudiusMark color="var(--foreground)" size={120} className="mb-5 opacity-90" />
              <h1 className="mb-2 text-3xl font-semibold tracking-tight">Claudius</h1>
              <p className="mb-6 text-sm text-[var(--muted)]">No session open.</p>
              <button
                type="button"
                onClick={() => void session.createNewSession()}
                className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-4 py-2 text-sm hover:bg-[var(--panel-2)]"
              >
                + New session
              </button>
              {/* CC 2.1.302 — "Improved the error shown when a … session fails
                  to start". The chat's error banner only renders with a tab
                  open, so a failed "+ New session" from this empty state
                  used to do nothing visible at all. Only the create failure
                  is shown — not stale errors from a session just closed. */}
              {session.createError && (
                <div
                  data-testid="session-error"
                  className="mt-4 rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-300"
                >
                  {session.createError}
                </div>
              )}
            </div>
          </div>
        ) : (
        <>
        <StatusLine
          workspace={activeWorkspace}
          sessionId={session.sessionId}
          ready={session.ready}
          pending={session.pending}
          streamStatus={session.streamStatus}
          backgroundTasks={session.backgroundTasks}
          turnStartedAt={session.turnStartedAt}
          lastTurnCompletedAt={session.lastTurnCompletedAt}
          // CC 2.1.347 — when a real API call last touched the cache, not the
          // newest message (a turn that never reached the model adds bubbles
          // without refreshing the cache).
          promptCacheLastActivityAt={session.promptCacheTouchedAt}
          promptCacheTtlMs={promptCacheTtl ? PROMPT_CACHE_TTL_MS[promptCacheTtl] : null}
          runningHook={session.runningHook}
          // CC 2.1.271 — a real tool (not a thinking row) is executing; and the
          // turn is resuming after the output-token limit.
          toolActive={session.toolHistory.some((e) => !e.done && e.kind !== "thinking")}
          resumingThought={session.apiRetry?.error === "max_output_tokens"}
          permissionMode={session.permissionMode}
          model={session.model}
          mainAgent={session.mainAgent}
          account={session.account}
          onMoveToActiveAccount={session.moveToActiveAccount}
          sessionRoot={session.cwd}
          agentCwd={session.agentCwd}
          onPickAgent={session.setAgent}
          onModeChange={session.setPermissionMode}
          disabledModes={disabledPermissionModes}
          sessions={pickerSessions}
          accountsConfigured={session.accountsConfigured}
          onSwitchSession={(id) => {
            // Re-add to strip in case the user closed all tabs and is
            // re-picking the same session that's still bound internally —
            // switchSession is a no-op when ids match, so the auto-add
            // effect would never fire.
            setOpenTabs((prev) => (prev.includes(id) ? prev : [...prev, id]));
            session.switchSession(id);
          }}
          onCreateNewSession={session.createNewSession}
          onRefreshSessions={session.refreshSessions}
          contextPercent={ctxSummary?.percentage}
          onOpenContext={() => setOverlay("context")}
          fastModeState={session.fastModeState}
          fastModeDisabledReason={session.fastModeDisabledReason}
          totalCostUsd={session.usage?.totalCostUsd}
          outputTokens={session.usage?.outputTokens}
          onOpenCost={() => setOverlay("cost")}
          notificationsEnabled={notifications.workspaceEnabled}
          notificationsState={notifications.permissionState}
          onToggleNotifications={() => void notifications.toggleWorkspaceEnabled()}
          verbose={verbose.verbose}
          onChangeVerbose={verbose.setVerbose}
          focusLevel={focusLevel}
          onCycleFocus={cycleFocus}
          // Route the header Compact button through the same handler as the
          // warning banner's button so it surfaces the ContextWarningBanner
          // (with its progress bar) for the duration of the compaction — even
          // when context is below the warning threshold and the banner wasn't
          // already showing.
          onCompact={startCompaction}
          onClear={() => {
            if (
              session.messages.length === 0 ||
              confirm("Start a new session? The current conversation is preserved on disk.")
            ) {
              // Clear === reset: spin up a new session AND close the current
              // tab so the user lands on the fresh one with nothing left over.
              // Without the filter, the auto-add effect just appends the new
              // session next to the old one and the user has two tabs open.
              // We skip closeTab() because it would switchSession to a
              // neighbor when the active tab is the one being closed — we
              // already want the new session to take focus.
              const oldId = session.sessionId;
              void session.createNewSession().then((newId) => {
                if (oldId && newId) {
                  window.sessionStorage.setItem(`cleared:${newId}`, oldId);
                  // Set state directly — the sessionId-change latch already
                  // fired (and read empty storage) when `newId` bound, and
                  // won't re-read since `sessionId` no longer changes. Without
                  // this the banner only shows after a refresh. See the /clear
                  // slash handler above for the full explanation.
                  setClearedFromSessionId(oldId);
                }
              });
              if (oldId) {
                void notifications.markSessionRead(oldId);
                setOpenTabs((prev) => prev.filter((x) => x !== oldId));
              }
            }
          }}
        />
        <LoadingBar
          ready={session.ready}
          pending={session.pending}
          replaying={session.replaying}
        />
        <PlanModeBanner
          mode={session.permissionMode}
          onExit={() => void session.setPermissionMode("default")}
        />
        {/* Session header — title and goal share one panel (two rows, one
            border) since both are session-level metadata. Hidden in zen mode
            along with the rest of the chrome. */}
        {session.sessionId && !isZen && (
          <div
            data-testid="session-header"
            className="border-b border-[var(--border)] bg-[var(--panel-2)]/40"
          >
            <RecapBanner
              embedded
              goalRowBelow={Boolean(session.goal) || !goalBannerHidden}
              onShowGoal={
                !session.goal && goalBannerHidden
                  ? () => {
                      // Un-hide AND open the inline editor straight away (same
                      // nonce bump as `/goal`), so the click lands the user in
                      // the composer rather than back on the empty prompt. If
                      // they Esc out, the now-unhidden prompt remains.
                      setGoalBannerHidden(false);
                      setGoalEditNonce((n) => n + 1);
                    }
                  : undefined
              }
              sessionId={session.sessionId}
              title={session.sessionTitle}
              onRename={onRecapRename}
              openEditNonce={titleEditNonce}
            />
            <GoalBanner
              embedded
              goal={session.goal}
              onClear={session.clearGoal}
              onSubmitGoal={handleGoalSubmit}
              openEditNonce={goalEditNonce}
              hidden={goalBannerHidden}
              onHide={() => setGoalBannerHidden(true)}
              composer={{
                ready: session.ready,
                pending: session.pending,
                cwd: session.cwd,
                onInterrupt: session.interrupt,
              }}
            />
          </div>
        )}
        <TodosAutoClearedToast
          payload={session.todosAutoCleared}
          onDismiss={session.dismissTodosAutoCleared}
        />
        <TodosBanner
          todos={session.latestTodos}
          stale={session.todosStale}
          onDismiss={() => {
            // Durable clear: the server nulls its snapshot, persists the
            // marker so a JSONL-rebuild can't resurrect the list, and
            // broadcasts an empty `session_snapshot` that the client
            // reducer folds into `latestTodos = []`. No client-only hide
            // state — the server is authoritative for visibility now.
            void session.clearTodos();
          }}
          onUpdateItem={(itemId, action) => {
            // Targeted per-item edit: status flip or delete. Server
            // mutates the snapshot, persists a `manualTodoOverrides`
            // entry for restart durability, and broadcasts the new
            // snapshot. The SSE round-trip drives the UI update — no
            // optimistic state here.
            void session.updateTodoItem(itemId, action);
          }}
        />
        <FeedbackBanner
          survey={session.feedbackSurvey}
          onSubmit={session.submitFeedback}
          onDismiss={session.dismissFeedback}
        />
        <OpusOverloadNudgePanel
          nudge={session.opusOverloadNudge}
          onSwitchToSonnet={async () => {
            // One-click switch to the canonical Sonnet id used elsewhere in the
            // codebase. Dismiss BEFORE the await so the banner clears optimistically
            // even if the model API round-trip is slow.
            session.dismissOpusOverloadNudge();
            await session.setModel(OPUS_OVERLOAD_NUDGE_SONNET_TARGET);
          }}
          onDismiss={session.dismissOpusOverloadNudge}
        />
        <LongContextCreditsPanel
          nudge={session.longContextCreditsNudge}
          onOpenModelPicker={() => {
            // Prefill the composer with `/model ` — there's no model-id
            // autocomplete for its argument, so the user either types an id
            // or submits the bare command, which (CC 2.1.299 parity) opens the
            // SessionCard's ModelPicker. No hardcoded fallback target, since
            // "standard-context" covers any non-1M Sonnet/Opus the user prefers.
            // Dismiss optimistically; the prefill lands on the next tick.
            session.dismissLongContextCreditsNudge();
            draftTokenRef.current += 1;
            setDraftInjection({
              token: draftTokenRef.current,
              text: "/model ",
            });
          }}
          onDismiss={session.dismissLongContextCreditsNudge}
        />
        <AuthFailedPanel
          nudge={session.authFailedNudge}
          onDismiss={session.dismissAuthFailedNudge}
        />
        <TokenExpiringPanel
          nudge={session.tokenExpiringNudge}
          onDismiss={session.dismissTokenExpiringNudge}
        />
        <FastModeNoticePanel
          notice={session.fastModeNotice}
          onDismiss={session.dismissFastModeNotice}
        />
        <ModelSwitchNoticePanel
          notice={session.modelSwitchNotice}
          onDismiss={session.dismissModelSwitchNotice}
        />
        <ModelChatCommandNoticePanel
          notice={session.chatCommandModelNotice}
          onDismiss={session.dismissChatCommandModelNotice}
        />
        <AdvisorDisabledNoticePanel
          notice={session.advisorDisabledNotice}
          onDismiss={session.dismissAdvisorDisabledNotice}
          onReEnable={session.reEnableAdvisor}
        />
        <AutoModeOffNoticePanel
          notice={session.autoModeOffNotice}
          onDismiss={session.dismissAutoModeOffNotice}
        />
        <ModeChangeRefusedNoticePanel
          notice={session.modeChangeRefusedNotice}
          onDismiss={session.dismissModeChangeRefusedNotice}
        />
        <SkippedSessionNotice
          sessionId={session.skippedBootSession}
          onOpenAnyway={session.openSkippedBootSession}
          onDismiss={session.dismissSkippedBootSession}
        />
        <OpenElsewhereNotice info={session.openElsewhereNotice} onDismiss={session.dismissOpenElsewhere} />
        <MemoryIndexLimitNotice workspaceId={activeWorkspaceId} sessionId={session.sessionId} />
        {/* CC 2.1.191: "/rewind after /clear" — shows only in a fresh session
            that was created by /clear or the header Clear button. The user
            can click Rewind to navigate back, or × to stay in the new
            session. Driven by sessionStorage so it survives page refresh. */}
        <ClearedFromBanner
          clearedFromSessionId={
            session.messages.some((m) => m.role === "user") ? null : clearedFromSessionId
          }
          onRewind={() => {
            if (!clearedFromSessionId) return;
            const target = clearedFromSessionId;
            setClearedFromSessionId(null);
            if (session.sessionId) {
              window.sessionStorage.removeItem(`cleared:${session.sessionId}`);
            }
            openSessionHere(target);
            showToast("Resuming previous session…");
          }}
          onDismiss={() => {
            setClearedFromSessionId(null);
            if (session.sessionId) {
              window.sessionStorage.removeItem(`cleared:${session.sessionId}`);
            }
          }}
        />
        <div data-pane-name="message-list" className="flex flex-1 flex-col overflow-hidden">
          {/* CC 2.1.327 — the find bar shares its query with the transcript so
              matching Edit / Write cards open themselves. */}
          <TranscriptFindProvider>
          {searchOpen && (
            <TranscriptSearch
              sessionId={session.sessionId}
              onClose={() => setSearchOpen(false)}
              focusNonce={findNonce}
              hasMoreAbove={session.hasMoreAbove}
              onEnsureLoaded={ensureFindMatchesLoaded}
            />
          )}
          <MessageList
            messages={session.messages}
            cwdMarkers={session.cwdMarkers}
            systemEntries={session.systemEntries}
            pending={session.pending}
            onRewind={onRewind}
            rewindingUuid={rewindingUuid}
            sessionId={session.sessionId ?? undefined}
            tasks={session.tasks}
            subagentMessages={session.subagentMessages}
            toolProgress={session.toolProgress}
            replaying={session.replaying}
            hasMoreAbove={session.hasMoreAbove}
            catchingUp={session.catchingUp}
            loadingOlder={session.loadingOlder}
            onLoadOlder={session.loadOlder}
            onPickExample={handleSend}
            onRunCommand={handleSend}
            // Filter conditional tips (e.g. multi-Claude color/rename nudge,
            // gated on 2+ open tabs; the post-Plan-Mode "make it sticky"
            // nudge, gated on `planModeUsed && !defaults.permissionMode`;
            // the /powerup onboarding nudge, gated on `startupCount < 10`)
            // before they hit the rotation. Falling back to DEFAULT_TIPS
            // *before* filtering closes the pre-SSE window where SpinnerTip
            // would otherwise use its own unfiltered fallback and surface
            // the threshold tip with one session open.
            tips={selectClientTips(
              session.tips.length > 0 ? session.tips : DEFAULT_TIPS,
              openTabs.length,
              {
                planModeNudgeEligible:
                  planModeUsed && !activeWorkspace?.defaults?.permissionMode,
                newUser: startupCount < 10,
                startupCount,
                lastShownAt: tipLastShownAt,
              },
            )}
            spinnerVerbs={session.spinnerVerbs}
            apiRetry={session.apiRetry}
            suggestedUuids={session.suggestedUuids}
            goalUuids={session.goalUuids}
            verbose={effectiveVerbose}
            pendingAskToolUseId={session.pendingAsk?.toolUseId ?? null}
            pendingAsk={session.pendingAsk}
            askSessionLabel={
              session.sessionId
                ? tabLabelFor(session.sessionId, session.sessions, session.sessionTitle)
                : null
            }
            onSubmitAsk={(answers) =>
              session.submitAskAnswer(session.pendingAsk!.requestId, answers)
            }
            onCancelAsk={() =>
              // Cancel = decline-but-graceful: send empty answers so the SDK
              // doesn't hang. The model treats this as the user declining.
              session.submitAskAnswer(session.pendingAsk!.requestId, [])
            }
            // Two paths depending on which row was clicked:
            //   - Live: tool_use id matches `pendingAsk` — the form already
            //     renders inline at the bottom of the transcript, so just
            //     scroll it into view.
            //   - Historic: any other ask row. The SDK has already received
            //     a tool_result for this question (often an error from the
            //     permission stream closing). We can't answer it back to
            //     the agent, so we resurrect the modal locally and treat
            //     its submit as a fresh user prompt.
            onReopenAsk={({ toolUseId, input }) => {
              if (session.pendingAsk?.toolUseId === toolUseId) {
                document
                  .querySelector('[data-testid="ask-user-question-inline"]')
                  ?.scrollIntoView({ behavior: "smooth", block: "center" });
                return;
              }
              const questions = parseAskQuestions(input);
              if (questions.length === 0) {
                showToast("Couldn't recover the question — input shape unknown");
                return;
              }
              setResurrectedAsk({
                requestId: `resurrected:${toolUseId}`,
                toolUseId,
                questions,
              });
            }}
            // Approaching-limit remediation levers. The `allowed_warning`
            // branch of the inline RateLimitPill renders model-aware and
            // effort-aware chips that reuse the same setModel/setEffort
            // plumbing as the picker — gated on Opus / high-effort sessions
            // so the chip never offers a no-op.
            systemPillLevers={{
              model: session.model,
              effort: session.effort,
              subscriptionType: session.planUsage?.subscriptionType ?? null,
              resumedTranscriptPath: session.transcriptPath,
              sessionId: session.sessionId,
              onSwitchToSonnet: () =>
                session.setModel(OPUS_OVERLOAD_NUDGE_SONNET_TARGET),
              onStepEffortDown: () => session.setEffort("medium"),
              // CC 2.1.284 — "Edit & retry" on a refusal: reload the refused
              // prompt's text into the composer so the user can reword it.
              onEditAndRetry: (uuid: string) => {
                const m = session.messages.find(
                  (msg) => msg.uuid === uuid && msg.role === "user",
                );
                const text = (m?.blocks ?? [])
                  .filter((b): b is { kind: "text"; text: string } => b.kind === "text")
                  .map((b) => b.text)
                  .join("")
                  .trim();
                if (!text) return;
                draftTokenRef.current += 1;
                // CC 2.1.300 — "Edit prompt" on a flagged message: the
                // restored prompt opens with no command or file menu over
                // it, so Enter sends it as written.
                setDraftInjection({
                  token: draftTokenRef.current,
                  text,
                  mode: "replace",
                  recalled: true,
                  // CC 2.1.334 parity — "[VSCode] Fixed 'Edit prompt and
                  // retry' on a paused response replacing the text in the
                  // message box." A draft already in the composer stays;
                  // the refused prompt is appended below it.
                  keepDraft: true,
                });
              },
            }}
          />
          </TranscriptFindProvider>
          {session.errors.length > 0 && (
            <div className="mx-auto w-full max-w-[var(--chat-col)] px-4 pb-2">
              {session.errors.map((e, i) => (
                <div
                  key={i}
                  // `data-testid` lets the packaged-artifact smoke (and any
                  // future session-level e2e) assert "no error banner
                  // visible" — when a `{ type: "error" }` SSE event lands
                  // (SDK spawn failure, missing-cwd, etc.), this is the
                  // user-facing surface. The smoke that found the v0.3.170
                  // misleading-binary-error class needed a hook here.
                  data-testid="session-error"
                  className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-300"
                >
                  {e}
                </div>
              ))}
              {/* CC 2.1.311 parity — "Improved the messages shown when a
                  background session's process exits: they no longer promise
                  a restart that isn't coming, and they say how to resume the
                  session". The next send rebuilds the session from its
                  transcript (`SessionManager.restartIfDead`). */}
              {session.processExited && (
                <div
                  data-testid="session-ended-hint"
                  className="mt-1 px-3 text-xs text-[var(--muted)]"
                >
                  The session&apos;s process exited. Send a message to restart it — the conversation so far
                  is kept.
                </div>
              )}
            </div>
          )}
          <PromptSuggestions
            suggestions={session.promptSuggestions}
            onPick={(s) => handleSend(s, undefined, { fromSuggestion: true })}
          />
          <QueueIndicator
            queue={session.queue}
            onCancel={session.cancelQueued}
            onEdit={liftQueued}
            onReorder={session.reorderQueued}
            onSendNow={session.sendQueuedNow}
            onSendAllNow={session.sendAllQueuedNow}
            sdkQueuedTurns={session.sdkQueuedTurns}
          />
          {session.readOnly && (
            <TabClaimBanner
              owner={session.ownedElsewhere}
              onTakeOver={() => void session.takeOver()}
              onOpenNew={() => void session.createNewSession()}
            />
          )}
          {capBreached && (
            <CapBreachBanner
              capUsd={sessionCapUsd}
              spentUsd={sessionSpentUsd}
              onOverride={onOverride}
            />
          )}
          {resumeOffer && (
            <ResumeFromSummaryPanel
              offer={resumeOffer}
              onSummarize={() => {
                setResumeOfferAnswered(resumeOfferKey);
                startCompaction();
              }}
              onContinue={() => setResumeOfferAnswered(resumeOfferKey)}
              onNever={() => {
                setResumeOfferAnswered(resumeOfferKey);
                setResumeSummaryEnabled(false);
                showToast("Won't ask again. Turn it back on in Settings → Resume from summary.");
              }}
            />
          )}
          {(showContextWarning || compacting) && (
            <ContextWarningBanner
              percentage={ctxSummary?.percentage ?? 0}
              reading={ctxWarningReading}
              compacting={compacting}
              pending={session.pending}
              onCompact={startCompaction}
            />
          )}
          <SessionRecapBanner
            recap={session.sessionRecap}
            onDismiss={session.dismissRecap}
          />
          {/* CC 2.1.347 — "a prompt to allow an action that auto mode
              blocked, shown when Claude stops without it". Claude isn't
              waiting on it, so it docks here and the composer stays usable. */}
          {session.pendingNonBlockingPermission && (
            <PermissionPrompt
              key={session.pendingNonBlockingPermission.requestId}
              request={session.pendingNonBlockingPermission}
              onResolve={(d) => session.resolvePermission(session.pendingNonBlockingPermission!.requestId, d)}
            />
          )}
          <div data-pane-name="composer">
            <PromptInput
              ready={session.ready}
              pending={session.pending}
              slashCommands={session.slashCommands}
              skills={session.skills}
              cwd={session.cwd}
              sessionId={session.sessionId}
              promptColor={resolvePromptColor(activePromptColor)}
              onSend={(text, images, inlinePastes) =>
                handleSend(text, images, inlinePastes?.length ? { inlinePastes } : undefined)
              }
              onInterrupt={session.interrupt}
              onNotice={showToast}
              draftInjection={draftInjection}
              promptHistory={promptHistory}
              sendDisabled={capBreached || session.readOnly}
              emojiCompletionEnabled={emojiCompletionEnabled}
              spellcheckEnabled={spellcheckEnabled}
              queuedCount={session.queue.length}
              onSendQueuedNow={session.queue.length > 0 ? () => session.sendQueuedNow(session.queue[0].id) : undefined}
              onSendAllQueuedNow={session.sendAllQueuedNow}
              // CC 2.1.335 — the `/effort` argument menu offers this model's levels.
              currentModel={session.model}
              // …and checks the current effort / advisor / colour in theirs.
              currentEffort={session.effort}
              currentAdvisor={session.advisorModel}
              currentColor={activePromptColor}
              promptCardOpen={promptCardOpen}
              // Capture file drops across the whole chat-area pane (message
              // list, banners, tabs, gutters) — not just the composer row.
              // GoalBanner's PromptInput intentionally leaves this off so the
              // two instances don't race for the same drop.
              wideDropTarget
            />
          </div>
        </div>
        </>
        )}
        {splitOpen && paneOverlays}
      </main>
  );

  return (
    <ChatPaneContext.Provider value={paneContext}>
    <ClockOptionsProvider value={clockOptions}>
    <MessageTimestampsProvider value={showMessageTimestamps}>
    <StreamDisconnectedProvider value={session.streamStatus === "reconnecting"}>
    <ComposerDraftProvider value={injectComposerDraft}>
    <div className={isSplitPane ? "flex h-full w-full min-w-0" : "flex h-full"}>
      <div role="status" aria-live="polite" className="sr-only" data-testid="chat-live-announcer">
        {liveAnnouncement}
      </div>
      {/* Focus hides the nav-icon rail (and the right activity panel below)
          but keeps the workspace rail; zen hides the workspace rail too.
          SideNav handles the split internally. Only the main chat has the
          rails and the tab strip: a split pane sits inside the main chat's
          layout, and a detached window is just the one chat. */}
      {isMain && <SideNav running={session.pending} focusLevel={focusLevel} />}
      {isMain && tabPlacement === "left" && sessionTabs}
      {splitOpen ? (
        <div data-testid="split-view" className="flex min-w-0 flex-1 flex-col">
          {tabPlacement === "top" && sessionTabs}
          <div ref={splitAreaRef} className="flex min-h-0 flex-1">
            {chatMain}
            <SplitDivider
              areaRef={splitAreaRef}
              ratio={splitRatio}
              onDrag={setDragRatio}
              onCommit={(r) => {
                setDragRatio(null);
                splitView.setRatio(r);
              }}
            />
            <div
              data-chat-pane="split"
              data-testid="split-pane"
              className="relative flex min-w-0"
              style={{ flex: `${1 - splitRatio} 1 0px`, contain: "layout" }}
              onPointerDownCapture={() => setFocusedPane("split")}
              onFocusCapture={() => setFocusedPane("split")}
            >
              <ChatSurface
                key="split-pane"
                kind={kind}
                id={contextId}
                cwd={contextCwd}
                variant="split"
                split={{
                  sessionId: splitId,
                  active: focusedPane === "split",
                  claimOnOpen: splitClaimOnOpen,
                  onSessionChange: onSplitSessionChange,
                  onInfo: setSplitInfo,
                  onClose: closeSplit,
                  onPopOut: popOutSession,
                }}
              />
            </div>
          </div>
        </div>
      ) : (
        chatMain
      )}
      {isMain && tabPlacement === "right" && sessionTabs}
      {!isFocus && !isSplitPane && (
      <BackgroundTasksPanel
        account={costAccount}
        accountsConfigured={session.accountsConfigured}
        progress={session.toolProgress}
        tasks={session.tasks}
        liveBackgroundTaskIds={session.liveBackgroundTaskIds}
        sessionId={session.sessionId}
        model={session.model}
        effort={session.effort}
        appliedEffort={session.appliedEffort}
        effortChangeWaits={session.effortChangeWaits}
        permissionMode={session.permissionMode}
        cwd={session.cwd}
        usage={session.usage}
        planUsage={session.planUsage}
        rateLimitEvents={rateLimitEvents}
        historicalTurnCount={session.messages.filter((m) => m.role === "assistant").length}
        ready={session.ready}
        pending={session.pending}
        ctxSummary={ctxSummary}
        // CC 2.1.347 — the prompt Claude is waiting on comes first; a docked
        // non-blocking ask only when no blocking one is up.
        pendingPermission={session.pendingBlockingPermission ?? session.pendingNonBlockingPermission}
        latestTodos={session.latestTodos}
        recentEdits={session.recentEdits}
        backgroundBashes={session.backgroundBashes}
        scheduledLoops={session.scheduledLoops}
        toolHistory={session.toolHistory}
        onOpenBash={setOpenBash}
        onMessageTask={(t) => {
          // CC 2.1.319 — "Earlier in this session" → Message: prefill, don't
          // send; the model's SendMessage resumes the finished subagent (or,
          // CC 2.1.345, reaches a running one at its next step).
          draftTokenRef.current += 1;
          setDraftInjection({ token: draftTokenRef.current, text: messageSubagentDraft(t.taskId) });
        }}
        onCancelScheduledLoop={onCancelScheduledLoop}
        onAddTodos={onAddTodos}
        onClearTodos={session.clearTodos}
        onUpdateTodoItem={(itemId, action) => {
          // Per-item edit from the rail's To-dos widget — mirror of the
          // banner wiring above. Routes to `session.updateTodoItem` which
          // persists a manual override and broadcasts the new snapshot.
          void session.updateTodoItem(itemId, action);
        }}
        onOpenContext={() => setOverlay("context")}
        onChangeModel={session.setModel}
        onChangeEffort={session.setEffort}
        ultracode={session.ultracode}
        onChangeUltracode={session.setUltracode}
        fastMode={session.fastMode}
        fastModeState={session.fastModeState}
        onChangeFast={session.setFast}
        advisorModel={session.advisorModel}
        onChangeAdvisorModel={session.setAdvisorModel}
      />
      )}

      {!splitOpen && paneOverlays}
    </div>
    </ComposerDraftProvider>
    </StreamDisconnectedProvider>
    </MessageTimestampsProvider>
    </ClockOptionsProvider>
    </ChatPaneContext.Provider>
  );
}
