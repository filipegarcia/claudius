"use client";

import {
  AlertCircle,
  AlertTriangle,
  Bell,
  CheckCircle2,
  Clock,
  Cpu,
  Eraser,
  GitMerge,
  Info,
  ShieldAlert,
  Timer,
  Webhook,
  Wrench,
} from "lucide-react";
import Link from "next/link";
import { useMemo, useState } from "react";
import { cn } from "@/lib/utils/cn";
import { usePathname } from "next/navigation";
import type { SystemEntry } from "@/lib/client/types";
import { splitCompactSummaryTools } from "@/lib/shared/compact-summary-tools";
import { workspaceIdFromPathname } from "@/lib/shared/route-params";
import { formatMessageTime } from "@/lib/client/format-message-time";
import { useClockOptionsContext } from "@/lib/client/clock-options-context";
import {
  shouldShowRateLimitPill,
  useRateLimitWarningPct,
} from "@/lib/client/useRateLimitWarning";
import { formatResetClock, useResetCountdown } from "@/lib/client/use-countdown";
import { PURCHASE_CREDITS_URL, RateLimitUpgradeLinks } from "./RateLimitHitPanel";
import { LIMIT_RESET_NOTICE, offersGetMoreUsage, rateLimitTierLabel } from "@/lib/client/rate-limit-cta";
import { OPUS_OVERLOAD_NUDGE_SONNET_TARGET } from "./OpusOverloadNudgePanel";
import { extraUsageState } from "@/lib/shared/rate-limit-extra-usage";
import { rateLimitEventPct } from "@/lib/shared/usage-pct";

/**
 * Remediation-lever context for the soft `allowed_warning` branch of
 * {@link RateLimitPill}. The CLI pairs the "Approaching <limit>" headline with
 * "try /model sonnet" / "try /effort medium" hints — we mirror that as
 * one-click chips when the active session is on Opus (model burn-down) or on
 * a high reasoning-effort level (output-token burn-down). All optional: a
 * SystemPill rendered without these props (splash screen, dev pages) still
 * works, the chips just don't appear.
 */
export type SystemPillLevers = {
  model?: string | null;
  effort?: "low" | "medium" | "high" | "xhigh" | "max" | "auto";
  onSwitchToSonnet?: () => void | Promise<void>;
  onStepEffortDown?: () => void | Promise<void>;
  /**
   * CC 2.1.284 — "Edit & retry" on a model-refusal pill: prefill the composer
   * with the refused user message's text so the user can reword and resend.
   */
  onEditAndRetry?: (refusedUserMessageUuid: string) => void;
  /**
   * CC 2.1.301 — the account's plan tier from the latest `plan_usage` event,
   * so the rejected rate-limit pill offers "Get more usage" to Pro/Max the
   * same way the inline `RateLimitHitPanel` does.
   */
  subscriptionType?: string | null;
  /**
   * CC 2.1.301 — set for a resumed session: the transcript file holding the
   * turns from before its compaction (not replayed into this view).
   */
  resumedTranscriptPath?: string | null;
  /**
   * The chat's session id. With `resumedTranscriptPath`, the compaction row
   * links to the session viewer, which shows the turns before compaction.
   */
  sessionId?: string | null;
};

const KIND_META: Record<SystemEntry["kind"], { icon: typeof Info; tone: string }> = {
  init: { icon: Cpu, tone: "text-emerald-400" },
  hook_started: { icon: Webhook, tone: "text-sky-400" },
  hook_response: { icon: CheckCircle2, tone: "text-sky-400" },
  status: { icon: Clock, tone: "text-amber-400" },
  compact_boundary: { icon: GitMerge, tone: "text-violet-400" },
  rate_limit: { icon: AlertTriangle, tone: "text-amber-400" },
  api_retry: { icon: AlertTriangle, tone: "text-amber-400" },
  permission_denied: { icon: ShieldAlert, tone: "text-red-400" },
  // Automatic model-fallback announcement — the SDK's
  // `Switched to <new> because <old> is not available [due to high demand
  // for <old>]` line. Amber `Cpu` mirrors the CLI's own pip and pairs with
  // the `init` pill (same icon, different tone) so a reader scans both as
  // "model state" rows.
  model_fallback: { icon: Cpu, tone: "text-amber-400" },
  // Cross-turn `<system-reminder>` blocks the server prepends to the user's
  // SDK input (every-turn todos nudge, stale-todowrite, plan-mode-reentry,
  // etc. — see `lib/server/system-reminders.ts`). Rendered with the same
  // muted tone as `info` because these are background nudges to the model,
  // not events that demand the user's attention.
  system_reminder: { icon: Bell, tone: "text-[var(--muted)]" },
  // SDK 0.3.281 — `conversation_reset` frame (trigger/timestamp now
  // attached). Violet like `compact_boundary` since both are thread-state
  // transitions, but its own icon so the two are still distinguishable at a
  // glance.
  conversation_reset: { icon: Eraser, tone: "text-violet-400" },
  // CC 2.1.267/2.1.274 — loop-side `system/notification`. Default tone is
  // muted; the render overrides it from `entry.priority` (see NOTIFICATION_TONE).
  notification: { icon: Bell, tone: "text-[var(--muted)]" },
  // CC 2.1.284 — a model safeguards/refusal block. Red like permission_denied
  // since both are "the request did not run as asked".
  model_refusal: { icon: ShieldAlert, tone: "text-red-400" },
  info: { icon: Info, tone: "text-[var(--muted)]" },
};

/** CC 2.1.267/2.1.274 — map a notification's priority to its pill tone. */
const NOTIFICATION_TONE: Record<NonNullable<SystemEntry["priority"]>, string> = {
  low: "text-[var(--muted)]",
  medium: "text-[var(--muted)]",
  high: "text-amber-400",
  immediate: "text-red-400",
};

/** CC 2.1.316 — map a notification's engine `color` to its pill tone. */
const NOTIFICATION_COLOR_TONE: Record<NonNullable<SystemEntry["notificationColor"]>, string> = {
  warning: "text-amber-400",
  error: "text-red-400",
};

/** CC 2.1.217 — map a system/informational level to its pill tone. */
const INFO_LEVEL_TONE: Record<NonNullable<SystemEntry["infoLevel"]>, string> = {
  notice: "text-[var(--muted)]",
  suggestion: "text-sky-400",
  warning: "text-amber-400",
};

export function SystemPill({
  entry,
  levers,
}: {
  entry: SystemEntry;
  levers?: SystemPillLevers;
}) {
  const meta = KIND_META[entry.kind];
  const Icon = meta.icon;
  // CC 2.1.267/2.1.274 — a notification pill is toned by its priority
  // (CC 2.1.316: an engine `color` — warning / error — wins over priority);
  // CC 2.1.217 — an informational pill is toned by its level.
  const tone =
    entry.kind === "notification" && entry.notificationColor
      ? NOTIFICATION_COLOR_TONE[entry.notificationColor]
      : entry.kind === "notification" && entry.priority
        ? NOTIFICATION_TONE[entry.priority]
        : entry.kind === "info" && entry.infoLevel
          ? INFO_LEVEL_TONE[entry.infoLevel]
          : meta.tone;
  // Compact-boundary is a major thread-state transition (the SDK summarized
  // earlier turns into a single context block). Show it as a full-width
  // horizontal rule with the token-reduction stats and an expandable summary —
  // the same data the CLI shows on a `/compact` (its ctrl+o expands the full
  // summary). Delegated to its own component so the expand/collapse state
  // doesn't add hooks to the other (hookless) SystemPill render paths.
  if (entry.kind === "compact_boundary") {
    return (
      <CompactBoundaryDivider
        entry={entry}
        transcriptPath={levers?.resumedTranscriptPath ?? null}
        sessionId={levers?.sessionId ?? null}
      />
    );
  }
  // Conversation-reset gets the same full-width-divider treatment as
  // compact-boundary — both mark a thread-state transition the reader
  // should notice even skimming — with the SDK's own wall-clock timestamp
  // (SDK 0.3.281) when one was sent.
  if (entry.kind === "conversation_reset") {
    return <ConversationResetDivider entry={entry} />;
  }
  // Rate-limit gets a richer renderer: tier label + live mm:ss countdown
  // to the reset, plus overage / billing hints. The Claude Code CLI surfaces
  // the same data via "You've used X% of your <tier> · resets <time>" — we
  // reuse the structured SDK payload rather than parsing it from prose so
  // the value is always current.
  if (entry.kind === "rate_limit" && entry.rateLimit) {
    return <RateLimitPill entry={entry} levers={levers} />;
  }
  // System reminders are cross-turn nudges the server prepends to the user's
  // SDK input. They survive in the JSONL and would otherwise leak into the
  // user's own bubble on a cold resume; lifting them here keeps them
  // visible-but-tidy. Collapsed by default because `todos-current` fires
  // every turn — at one block per turn the chat would otherwise become
  // wallpaper.
  if (entry.kind === "system_reminder" && entry.reminderBody) {
    return <SystemReminderPill entry={entry} />;
  }
  // A failed hook (SessionStart/Setup/SubagentStart exiting 2, etc.) gets its
  // own renderer: red tone so it reads as an error rather than routine hook
  // chatter, plus an expandable stderr body when the SDK sent one — mirroring
  // CC 2.1.199's "stop hiding the stderr" fix instead of silently dropping it.
  if (entry.kind === "hook_response" && entry.hookFailed) {
    return <HookFailurePill entry={entry} />;
  }
  // CC 2.1.284 — a model safeguards/refusal block: show why (content +
  // explanation) and, when the refused turn was human-authored, an
  // "Edit & retry" that reloads the refused prompt into the composer.
  if (entry.kind === "model_refusal") {
    const retryUuid = entry.refusedUserMessageUuid;
    return (
      <div className="my-1 flex items-start gap-2 rounded-md border border-red-500/30 bg-red-500/5 px-2 py-1.5 text-[11px]">
        <ShieldAlert className="mt-px h-3.5 w-3.5 shrink-0 text-red-400" />
        <div className="min-w-0 flex-1">
          <div className="text-[var(--foreground)]">{entry.label}</div>
          {entry.detail && <div className="mt-0.5 text-[var(--muted)]">{entry.detail}</div>}
        </div>
        {retryUuid && levers?.onEditAndRetry && (
          <button
            data-testid="model-refusal-edit-retry"
            onClick={() => levers.onEditAndRetry?.(retryUuid)}
            className="shrink-0 rounded-md border border-red-500/40 bg-red-500/10 px-2 py-0.5 font-medium text-red-300 hover:bg-red-500/20"
          >
            Edit &amp; retry
          </button>
        )}
      </div>
    );
  }
  // CC 2.1.326 — a warning-level line (incl. a hook that stopped Claude, see
  // `classifyInformationalLevel`) reads amber, not just its icon, so it
  // stands apart from the grey routine pills.
  const rowTone =
    entry.kind === "info" && entry.infoLevel === "warning" ? "text-amber-400" : "text-[var(--muted)]";
  return (
    <div
      className={`my-1 flex items-center gap-2 text-[11px] ${rowTone}`}
      data-testid="system-pill"
      data-kind={entry.kind}
      data-info-level={entry.kind === "info" ? entry.infoLevel : undefined}
    >
      <Icon className={`h-3 w-3 ${tone}`} />
      <span>{entry.label}</span>
      {typeof entry.count === "number" && entry.count > 1 && (
        <span
          className="rounded-full bg-[var(--panel-2)] px-1.5 py-0.5 text-[10px] tabular-nums opacity-80"
          title={`Repeated ${entry.count}× in a row (collapsed)`}
        >
          ×{entry.count}
        </span>
      )}
      {entry.detail && <span className="opacity-70">— {entry.detail}</span>}
    </div>
  );
}

// ---------------------------------------------------------------------------
// System-reminder pill — collapsed by default, ▸ expand reveals the body
// ---------------------------------------------------------------------------

/**
 * Best-effort short title derived from the reminder body's opening line.
 * Used as the collapsed-pill label so a reader scanning the chat can tell
 * a `todos-current` nudge from a `plan-mode-reentry` without expanding.
 * Falls back to "System reminder" for bodies we don't recognise.
 */
function systemReminderTitle(body: string): string {
  const lead = body.trimStart().slice(0, 120).toLowerCase();
  if (lead.startsWith("the current to-do list")) return "Todos snapshot";
  if (lead.startsWith("the todowrite tool hasn't")) return "TodoWrite idle";
  if (lead.startsWith("the task tools haven't")) return "Task tools idle";
  if (lead.startsWith("## re-entering plan mode")) return "Re-entering plan mode";
  if (lead.startsWith("## exited auto mode")) return "Exited auto mode";
  if (lead.startsWith("you have completed implementing the plan")) return "Verify plan";
  if (lead.startsWith("the date has changed")) return "Date change";
  if (lead.startsWith("memory")) return "Memory update";
  return "System reminder";
}

function SystemReminderPill({ entry }: { entry: SystemEntry }) {
  const [expanded, setExpanded] = useState(false);
  const body = entry.reminderBody ?? "";
  const title = systemReminderTitle(body);
  return (
    <div className="my-1 text-[11px] text-[var(--muted)]">
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
        className="flex items-center gap-2 rounded px-1 py-0.5 text-left hover:bg-[var(--panel-2)]/40"
        title={expanded ? "Hide reminder text" : "Show reminder text"}
      >
        <Bell className="h-3 w-3 text-[var(--muted)]" />
        <span className="opacity-90">System reminder</span>
        <span className="opacity-60">— {title}</span>
        <span className="opacity-50">{expanded ? "▾" : "▸"}</span>
      </button>
      {expanded && (
        <div className="ml-5 mt-1 max-h-60 overflow-auto whitespace-pre-wrap rounded-md border border-[var(--border)] bg-[var(--panel)]/40 p-2 text-[10.5px] leading-5 text-[var(--foreground)]/75 scroll-thin">
          {body}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Hook-failure pill — red tone + expandable stderr (CC 2.1.199)
// ---------------------------------------------------------------------------

function HookFailurePill({ entry }: { entry: SystemEntry }) {
  // CC 2.1.326 — "the reason is shown under them": the first lines of the
  // stderr always show under the pill (a broken PreToolUse hook can fail on
  // every tool call, so a full box each time would flood the transcript);
  // the toggle opens the whole output.
  const [expanded, setExpanded] = useState(false);
  const hasStderr = typeof entry.hookStderr === "string" && entry.hookStderr.length > 0;
  return (
    <div className="my-1 text-[11px] text-red-300" data-testid="hook-failure-pill">
      <button
        type="button"
        onClick={() => hasStderr && setExpanded((v) => !v)}
        aria-expanded={hasStderr ? expanded : undefined}
        disabled={!hasStderr}
        className="flex items-center gap-2 rounded px-1 py-0.5 text-left hover:bg-red-500/10 disabled:cursor-default disabled:hover:bg-transparent"
        title={hasStderr ? (expanded ? "Show less of the hook output" : "Show all of the hook output") : undefined}
      >
        <AlertCircle className="h-3 w-3 text-red-400" />
        <span>{entry.label}</span>
        {entry.detail && <span className="opacity-70">— {entry.detail}</span>}
        {hasStderr && <span className="opacity-50">{expanded ? "▾" : "▸"}</span>}
      </button>
      {hasStderr && (
        <div
          data-testid="hook-failure-reason"
          data-expanded={expanded ? "true" : "false"}
          className={cn(
            "ml-5 mt-1 whitespace-pre-wrap rounded-md border border-red-500/30 bg-red-500/10 p-2 font-mono text-[10.5px] leading-5 text-red-200",
            expanded ? "max-h-60 overflow-auto scroll-thin" : "line-clamp-3",
          )}
        >
          {entry.hookStderr}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Compact-boundary divider — token-reduction stats + expandable summary
// ---------------------------------------------------------------------------

function formatCompactStats(s: NonNullable<SystemEntry["compactStats"]>): string | null {
  const parts: string[] = [];
  if (typeof s.preTokens === "number" && typeof s.postTokens === "number") {
    parts.push(`${s.preTokens.toLocaleString()}→${s.postTokens.toLocaleString()} tokens`);
  }
  // Only show duration when it's at least a second — sub-second compactions
  // round to "0s" and read as noise.
  if (typeof s.durationMs === "number" && s.durationMs >= 1000) {
    parts.push(`${Math.round(s.durationMs / 1000)}s`);
  }
  return parts.length ? parts.join(" · ") : null;
}

function CompactBoundaryDivider({
  entry,
  transcriptPath,
  sessionId,
}: {
  entry: SystemEntry;
  transcriptPath: string | null;
  sessionId: string | null;
}) {
  const [expanded, setExpanded] = useState(false);
  // Not `useParams()`: see lib/shared/route-params.ts.
  const workspaceId = workspaceIdFromPathname(usePathname());
  // CC 2.1.301 — "the compaction row in a resumed session … now says where
  // the earlier messages are saved". A resumed session replays from the
  // compaction on, so a boundary with nothing before it (no anchor message)
  // marks history that isn't loaded here. In a live session the earlier turns
  // are still above the row, so it stays as it was.
  const earlierNotLoaded = !!transcriptPath && !entry.afterMessageUuid;
  // The session viewer reads the whole transcript, turns before compaction
  // included, so the user can actually see them, not just a file path.
  const historyHref = sessionId
    ? `${workspaceId ? `/${workspaceId}` : ""}/sessions/${encodeURIComponent(sessionId)}`
    : null;
  const statText = entry.compactStats ? formatCompactStats(entry.compactStats) : null;
  const hasSummary = typeof entry.compactSummary === "string" && entry.compactSummary.length > 0;
  const summary = useMemo(
    () => (hasSummary ? splitCompactSummaryTools(entry.compactSummary as string) : null),
    [hasSummary, entry.compactSummary],
  );
  return (
    <div className="my-4 w-full text-[11px] text-[var(--muted)]">
      <div className="flex items-center gap-3">
        <div className="h-px flex-1 bg-[var(--border)]" />
        <div className="flex flex-wrap items-center justify-center gap-x-2 gap-y-1">
          <GitMerge className="h-3.5 w-3.5 shrink-0 text-violet-400" />
          <span className="font-medium">{entry.label}</span>
          {statText && <span className="opacity-70">· {statText}</span>}
          {entry.detail && <span className="opacity-70">— {entry.detail}</span>}
          {hasSummary && (
            <button
              type="button"
              onClick={() => setExpanded((v) => !v)}
              aria-expanded={expanded}
              className="rounded border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--panel)]"
            >
              {expanded ? "▾ hide summary" : "▸ show summary"}
            </button>
          )}
        </div>
        <div className="h-px flex-1 bg-[var(--border)]" />
      </div>
      {earlierNotLoaded && (
        <div data-testid="compact-earlier-saved" className="mt-1 text-center text-[10px] opacity-80">
          Earlier messages aren&apos;t loaded in this resumed session — they&apos;re saved in{" "}
          <span className="select-all break-all font-mono" title={transcriptPath ?? undefined}>
            {transcriptPath}
          </span>
          {historyHref && (
            <>
              {" · "}
              <Link
                href={historyHref}
                data-testid="compact-earlier-history-link"
                className="underline underline-offset-2 hover:text-[var(--foreground)]"
              >
                View full history
              </Link>
            </>
          )}
        </div>
      )}
      {expanded && summary && (
        <div
          data-testid="compact-summary-body"
          className="mx-auto mt-2 max-h-80 max-w-[var(--chat-col)] overflow-auto whitespace-pre-wrap rounded-md border border-[var(--border)] bg-[var(--panel)]/40 p-3 text-[11px] leading-5 text-[var(--foreground)]/80 scroll-thin"
        >
          {summary.tools.length > 0 && (
            // CC 2.1.304 — the engine's `<tools-used-before-summary>` tag,
            // shown with the terminal's wording instead of raw.
            <div
              data-testid="compact-summary-tools"
              className="mb-2 flex flex-wrap items-baseline gap-x-1.5 gap-y-1 whitespace-normal border-b border-[var(--border)] pb-2 text-[var(--muted)]"
            >
              <Wrench className="h-3 w-3 shrink-0 self-center" />
              <span>Tools called before this summary:</span>
              {summary.tools.map((t) => (
                <code
                  key={t}
                  className="rounded bg-[var(--panel-2)] px-1 py-px font-mono text-[10px] text-[var(--foreground)]/80"
                >
                  {t}
                </code>
              ))}
            </div>
          )}
          {summary.body}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Conversation-reset divider — SDK 0.3.281 trigger + timestamp
// ---------------------------------------------------------------------------

function ConversationResetDivider({ entry }: { entry: SystemEntry }) {
  const clock = useClockOptionsContext();
  const parsedTs = entry.ts ? new Date(entry.ts) : null;
  const formatted =
    parsedTs && !Number.isNaN(parsedTs.getTime())
      ? formatMessageTime(parsedTs.getTime(), clock)
      : null;
  return (
    <div
      className="my-4 w-full text-[11px] text-[var(--muted)]"
      data-testid="conversation-reset-divider"
    >
      <div className="flex items-center gap-3">
        <div className="h-px flex-1 bg-[var(--border)]" />
        <div className="flex flex-wrap items-center justify-center gap-x-2 gap-y-1">
          <Eraser className="h-3.5 w-3.5 shrink-0 text-violet-400" />
          <span className="font-medium">{entry.label}</span>
          {entry.detail && <span className="opacity-70">— {entry.detail}</span>}
          {formatted && (
            <span className="opacity-50" title={formatted.full}>
              · {formatted.short}
            </span>
          )}
        </div>
        <div className="h-px flex-1 bg-[var(--border)]" />
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Rate-limit pill — live countdown + billing hint
// ---------------------------------------------------------------------------

// Human copy keyed off SDKRateLimitInfo.overageDisabledReason. Strings mirror
// the CLI wording so users who've seen the terminal warning recognise this UI.
const OVERAGE_DISABLED_COPY: Record<string, string> = {
  out_of_credits: "Out of credits — add funds to keep going.",
  org_level_disabled: "Your org has disabled extra usage.",
  // CC 2.1.329 — the engine treats this as the org's monthly limit being
  // reached ("org's monthly usage limit · resets …"), not as credits disabled.
  org_level_disabled_until: "Your org's monthly usage-credit limit is reached for this period.",
  seat_tier_level_disabled: "Your seat tier doesn't allow extra usage.",
  member_level_disabled: "Extra usage isn't enabled for your account.",
  seat_tier_zero_credit_limit: "Your seat tier has a $0 extra-usage cap.",
  group_zero_credit_limit: "Your group has a $0 extra-usage cap.",
  member_zero_credit_limit: "Your account has a $0 extra-usage cap.",
  org_service_level_disabled: "Your org's service level disables extra usage.",
  overage_not_provisioned: "Extra usage isn't set up on this account.",
  no_limits_configured: "No usage allowance configured.",
  fetch_error: "Couldn't read your usage status — try again.",
  unknown: "Extra usage unavailable.",
};

// CC 2.1.295 parity — soft-warning line saying whether extra usage will
// carry the session past this limit. "Off" prefers the specific
// OVERAGE_DISABLED_COPY reason when the event carries one.
const EXTRA_USAGE_ON_COPY = "Extra usage is on — you'll keep going on extra usage after this limit.";
const EXTRA_USAGE_OFF_COPY = "Extra usage is off — you'll be paused when this limit is reached.";
// CC 2.1.329 — credits are on but spent (out of credits / monthly limit):
// don't call them off.
const EXTRA_USAGE_USED_UP_COPY = "Usage credits are used up — you'll be paused when this limit is reached.";
// CC 2.1.329 — "[VSCode] Fixed the limit banner not saying when usage credits
// are in use": a rejected base limit the session carries on past on credits.
const ON_USAGE_CREDITS_COPY = "You're now using usage credits.";

// Effort levels considered "high" for the step-down chip. The CLI's soft
// warning specifically calls out `/effort medium` as the burn-down lever when
// the user is on `high` or `xhigh` — we extend that to `max` (strictly higher
// than what the spec enumerates) so the chip surfaces wherever stepping down
// to `medium` would meaningfully reduce per-turn output-token spend.
const HIGH_EFFORT_LEVELS = new Set<string>(["high", "xhigh", "max"]);

function RateLimitPill({
  entry,
  levers,
}: {
  entry: SystemEntry;
  levers?: SystemPillLevers;
}) {
  const info = entry.rateLimit!;
  const status = info.status ?? "allowed";

  // Pick the "live" reset: when the user has burned through the base quota
  // *and* the overage bucket (overageStatus === "rejected"), the only path
  // forward is to wait for the *later* of the two windows. The CLI follows
  // the same fallback order — base resetsAt first, overage second.
  const isFullyRejected = status === "rejected" && info.overageStatus === "rejected";
  const liveReset = isFullyRejected
    ? Math.max(info.resetsAt ?? 0, info.overageResetsAt ?? 0) || undefined
    : info.resetsAt;

  // All hooks first, before any conditional return — rules-of-hooks.
  // The countdown interval is cheap (one setInterval per visible pill),
  // and the threshold gate below decides whether to *render*; the
  // dedupe in use-session.ts means at most one pill per `rateLimitType`
  // exists at any time, so we're not running runaway timers in hidden
  // pills.
  const { countdown, hasReset } = useResetCountdown(liveReset);
  const workspaceId = workspaceIdFromPathname(usePathname());
  const { value: warningThresholdPct } = useRateLimitWarningPct();

  // Gate non-rejected pills on the user's chosen threshold. The pill
  // still exists in `systemEntries` after this return — we just don't
  // render it — so *lowering* the threshold mid-session immediately
  // reveals previously hidden events without needing a replay.
  if (!shouldShowRateLimitPill(info, warningThresholdPct)) return null;

  // CC 2.1.334 parity — "[VSCode] Fixed the limit-reached banner calling the
  // weekly limit 'weekly Sonnet limit' on Pro and Enterprise plans".
  const tierLabel =
    rateLimitTierLabel(info.rateLimitType, levers?.subscriptionType, { capitalized: true }) ?? "limit";

  const tone =
    status === "rejected"
      ? "border-red-500/30 bg-red-500/10 text-red-200 light-theme:text-red-800"
      : status === "allowed_warning"
        ? "border-amber-500/30 bg-amber-500/10 text-amber-200 light-theme:text-amber-800"
        : "border-[var(--border)] bg-[var(--panel)]/40 text-[var(--muted)]";

  // SDK reports `utilization` as a 0–1 fraction; the Claude CLI does
  // `Math.floor(H.utilization*100)` before rendering. We mirror that
  // here rather than at the storage layer so the value-on-the-wire and
  // the value-in-the-pref stay in their natural units.
  // CC 2.1.299 parity — "Fixed /usage, the approaching-limit warning … and
  // the status line sometimes showing more than 100% used": clamp to 100.
  const utilizationPct =
    typeof info.utilization === "number" ? rateLimitEventPct(info.utilization) : null;

  const headline =
    status === "rejected"
      ? `You've hit your ${tierLabel}`
      : status === "allowed_warning" && utilizationPct !== null
        ? `You've used ${utilizationPct}% of your ${tierLabel}`
        : `Approaching ${tierLabel}`;

  // Pay-as-you-go pivot. When the base quota is rejected but the overage
  // bucket still says "allowed" (or "allowed_warning") and the user isn't
  // already on it, the Claude Code CLI offers to flip billing. We can't
  // perform the flip from the browser (it's CLI/credential-level config),
  // but we can mirror the messaging and link to the workspace's cost page
  // for the manual switchover.
  // CC 2.1.326 — a rejection whose reset time has passed is an old message:
  // no upgrade / credits / pay-as-you-go next steps under it, just a note that
  // the limit has reset.
  const rejectedAndReset = status === "rejected" && hasReset;

  const canSwitchToOverage =
    !rejectedAndReset &&
    status === "rejected" &&
    (info.overageStatus === "allowed" || info.overageStatus === "allowed_warning") &&
    !info.isUsingOverage;

  const overageBlockedCopy =
    info.overageDisabledReason && !rejectedAndReset
      ? OVERAGE_DISABLED_COPY[info.overageDisabledReason] ?? null
      : null;

  // CC 2.1.295 parity — a soft warning says whether the account has extra
  // usage turned on, i.e. what happens when this limit is actually reached.
  // `null` (no overage signal on the event) renders nothing rather than
  // guessing. On "off" the specific disabled-reason copy wins over the
  // generic line, and the standalone reason span below is suppressed so it
  // isn't printed twice.
  const extraUsage = status === "allowed_warning" ? extraUsageState(info) : null;
  const extraUsageCopy =
    extraUsage === "on"
      ? EXTRA_USAGE_ON_COPY
      : extraUsage === "off"
        ? overageBlockedCopy ?? EXTRA_USAGE_OFF_COPY
        : extraUsage === "used_up"
          ? overageBlockedCopy ?? EXTRA_USAGE_USED_UP_COPY
          : null;

  // CC 2.1.329 — the base limit is rejected but the session keeps going on
  // usage credits (the CLI shows no stop for it). Say so, and drop the
  // hard-stop next steps below: nothing is blocked.
  const onUsageCredits =
    status === "rejected" && !rejectedAndReset && info.isUsingOverage === true && info.overageStatus !== "rejected";

  // Compute reset wall-clock label once per render. Intl will pick the
  // user's locale + timezone automatically — matches the CLI's "6:30pm
  // (Europe/Berlin)" wording in spirit even though we don't append the TZ
  // (the browser already knows where the user is).
  const resetClock = liveReset ? formatResetClock(liveReset) : null;

  // Workspace-aware deep link. SystemPill is rendered inside the chat, at
  // /[workspaceId]/... (or /customize/<id>/chat, which has no workspace), so
  // the pathname gives us the workspace id without threading it through
  // props. Not `useParams()`: see lib/shared/route-params.ts.
  const costHref = workspaceId ? `/${workspaceId}/cost` : "/cost";

  // Soft-warning remediation chips. The CLI pairs "Approaching <limit>" with
  // one-line hints — "try /model sonnet" when the active model is Opus
  // (burns Opus minutes), "try /effort medium" when reasoning effort is
  // high/xhigh/max (burns per-turn output tokens). The rejected branch owns
  // the upgrade links below, so chips are gated to non-rejected warnings.
  const showSonnetChip =
    status === "allowed_warning" &&
    !!levers?.onSwitchToSonnet &&
    !!levers.model &&
    levers.model.toLowerCase().includes("opus");
  const showEffortChip =
    status === "allowed_warning" &&
    !!levers?.onStepEffortDown &&
    !!levers.effort &&
    HIGH_EFFORT_LEVELS.has(levers.effort);
  // "Change the threshold" link — paired with the burn-down chips so a user
  // who'd rather hush the warning than switch model/effort can jump straight
  // to the preset that controls when this pill fires. Always offered on a
  // soft warning (the rejected branch is a hard stop the user must see).
  const showThresholdChip = status === "allowed_warning";

  return (
    <div className={`my-2 rounded-md border px-3 py-2 text-[11px] leading-5 ${tone}`}>
      <div className="flex items-center gap-2">
        <AlertTriangle className="h-3.5 w-3.5" />
        <span className="font-medium">{headline}</span>
        {resetClock && (
          <span className="opacity-80">
            {" · "}resets {resetClock}
          </span>
        )}
      </div>

      {countdown && !rejectedAndReset && (
        <div className="mt-1 flex items-center gap-1.5 opacity-90">
          <Timer className="h-3 w-3" />
          <span className="font-mono">{countdown}</span>
          <span className="opacity-70">until reset</span>
        </div>
      )}

      {(canSwitchToOverage || overageBlockedCopy || extraUsageCopy || onUsageCredits) && (
        <div className="mt-1.5 border-t border-current/10 pt-1.5 opacity-90">
          {onUsageCredits && <span data-testid="rate-limit-on-usage-credits">{ON_USAGE_CREDITS_COPY}</span>}
          {canSwitchToOverage && (
            <span>
              Need to keep going? Switch this session to pay-as-you-go billing in your{" "}
              <Link href={costHref} className="underline underline-offset-2 hover:opacity-80">
                cost settings
              </Link>
              .
            </span>
          )}
          {overageBlockedCopy && !extraUsageCopy && <span>{overageBlockedCopy}</span>}
          {extraUsageCopy && (
            <span data-testid="rate-limit-extra-usage-state" data-state={extraUsage}>
              {extraUsageCopy}
            </span>
          )}
        </div>
      )}

      {/* Soft-warning remediation chips. Surfaced on `allowed_warning`. The
          model/effort chips appear only when the active session is on a
          model/effort the lever can actually burn down — Sonnet pivot for
          Opus sessions, effort step-down for high/xhigh/max — mirroring the
          CLI's "try /model sonnet" / "try /effort medium" hints with
          one-click affordances that reuse the existing setModel/setEffort
          plumbing. The "change the threshold" link is always offered so a
          user who'd rather hush the warning than burn down can jump straight
          to the preset that controls when this pill fires. */}
      {(showSonnetChip || showEffortChip || showThresholdChip) && (
        <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 border-t border-current/10 pt-1.5">
          <span className="opacity-70">Slow your burn:</span>
          {showSonnetChip && (
            <button
              type="button"
              onClick={() => void levers!.onSwitchToSonnet!()}
              className="rounded border border-current/30 bg-current/10 px-1.5 py-0.5 font-medium hover:bg-current/20 light-theme:text-amber-900"
              title={`Switch this session to ${OPUS_OVERLOAD_NUDGE_SONNET_TARGET}`}
            >
              try /model sonnet
            </button>
          )}
          {showEffortChip && (
            <button
              type="button"
              onClick={() => void levers!.onStepEffortDown!()}
              className="rounded border border-current/30 bg-current/10 px-1.5 py-0.5 font-medium hover:bg-current/20 light-theme:text-amber-900"
              title="Step reasoning effort down to medium"
            >
              try /effort medium
            </button>
          )}
          {showThresholdChip && (
            <Link
              href="/settings#rate-limit-warning"
              className="rounded border border-current/30 bg-current/10 px-1.5 py-0.5 font-medium hover:bg-current/20 light-theme:text-amber-900"
              title="Change the utilization % at which this warning fires"
            >
              change the threshold
            </Link>
          )}
        </div>
      )}

      {/* Hard-stop next steps. SDK 0.3.181: when errorCode === "credits_required"
          AND canUserPurchaseCredits !== false, the user needs to buy credits —
          show the purchase CTA. When canUserPurchaseCredits is explicitly false
          (org-managed seat, non-admin) they can't act directly — show a
          contact-admin line. For ordinary plan limits mirror the CLI's
          `/rate-limit-options`: wait for the reset or upgrade to lift the cap.
          Only shown on rejection — a warning isn't a wall yet. */}
      {onUsageCredits ? null : rejectedAndReset ? (
        <div className="mt-1.5 border-t border-current/10 pt-1.5">
          <span className="opacity-70" data-testid="rate-limit-pill-reset-notice">
            {LIMIT_RESET_NOTICE}
          </span>
        </div>
      ) : status === "rejected" && info.errorCode === "credits_required" && info.canUserPurchaseCredits !== false ? (
        <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-current/10 pt-1.5">
          <span className="opacity-70">Credits required to continue:</span>
          <a
            href={PURCHASE_CREDITS_URL}
            target="_blank"
            rel="noreferrer"
            className="font-medium underline underline-offset-2 hover:opacity-80"
            data-testid="rate-limit-buy-credits-link"
          >
            {info.hasChargeableSavedPaymentMethod ? "Buy credits" : "Add payment method"}
          </a>
        </div>
      ) : status === "rejected" && info.errorCode === "credits_required" ? (
        <div className="mt-1.5 border-t border-current/10 pt-1.5">
          <span className="opacity-70" data-testid="rate-limit-credits-contact-admin">
            Credits required to continue — contact your administrator.
          </span>
        </div>
      ) : status === "rejected" && info.limitScope === "group_pool" ? (
        // SDK 0.3.268 — pooled team/channel budget, not the member's own
        // plan tier; point at an admin instead of the personal upgrade links.
        <div className="mt-1.5 border-t border-current/10 pt-1.5">
          <span className="opacity-70" data-testid="rate-limit-group-pool-contact-admin">
            This is a shared team limit — contact your administrator to increase it.
          </span>
        </div>
      ) : (
        status === "rejected" && (
          <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-current/10 pt-1.5">
            <span className="opacity-70">
              {offersGetMoreUsage(levers?.subscriptionType) ? "Out of usage?" : "Out of usage? Upgrade to keep going:"}
            </span>
            <RateLimitUpgradeLinks subscriptionType={levers?.subscriptionType} />
          </div>
        )
      )}
    </div>
  );
}
