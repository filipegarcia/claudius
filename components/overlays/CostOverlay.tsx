"use client";

import { useEffect, useState } from "react";
import Link from "next/link";
import { Overlay } from "./Overlay";
import type { PlanRateLimits, SessionUsage } from "@/lib/client/types";
import { computePromptCacheStats } from "@/lib/shared/prompt-cache";
import { creditsToMajorUnits, extraUsageAtMonthlyLimit, formatPlanUtilization } from "@/lib/shared/plan-usage";
import {
  USAGE_FLAG_THRESHOLD_PCT,
  filterUsageFlags,
  usageFlagCopy,
  type UsageBehaviors,
  type UsageBehaviorsResponse,
} from "@/lib/shared/usage-behaviors";

type Props = {
  usage: SessionUsage | null;
  model: string | null;
  planUsage?: PlanRateLimits | null;
  /**
   * Account profile this session is pinned to (from the `ready` /
   * `account_changed` SSE events). Null when no profile is configured.
   * `driftFromActive` means the user has since switched the global default
   * — the numbers above are still billed to `label`, which is exactly the
   * surprise this panel should not let happen silently.
   */
  account?: { id: string; label: string; driftFromActive?: { id: string; label: string } } | null;
  /**
   * How many account profiles exist system-wide. The attribution line is
   * hidden at <= 1: with a single account every session is on it, so the
   * line would be noise on the one panel people scan for numbers.
   */
  accountsConfigured?: number;
  /**
   * Session to read the `/usage` behaviour warnings for (CC 2.1.299 parity).
   * Omit/null to hide that section.
   */
  sessionId?: string | null;
  onClose: () => void;
};

function fmtUsd(n: number): string {
  if (n === 0) return "$0.00";
  if (n < 0.01) return `$${n.toFixed(4)}`;
  return `$${n.toFixed(3)}`;
}

function fmtMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)}s`;
  return `${Math.floor(s / 60)}m ${(s % 60).toFixed(0)}s`;
}

function fmtTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)}K`;
  return `${(n / 1_000_000).toFixed(2)}M`;
}

// CC 2.1.299 parity clamps the text at 100; SDK 0.3.335 prefers the server's
// one-decimal `utilization_precise` when sent (display only — the bar below
// keeps reading the whole-number `utilization`). See formatPlanUtilization.
function fmtUtilization(pct: number | null, precise?: number | null): string {
  return formatPlanUtilization(pct, precise);
}

function fmtResetsAt(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "";
  return ` · resets ${d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}`;
}

function fmtAsOf(epochMs: number): string {
  const d = new Date(epochMs);
  if (isNaN(d.getTime())) return "";
  return d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

function UsageBar({ utilization }: { utilization: number | null }) {
  const pct = utilization ?? 0;
  const color =
    pct >= 90 ? "bg-red-500" : pct >= 70 ? "bg-amber-400" : "bg-emerald-500";
  return (
    <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-[var(--border)]">
      <div
        className={`h-full rounded-full transition-all ${color}`}
        style={{ width: `${Math.min(100, pct)}%` }}
      />
    </div>
  );
}

const WINDOW_LABELS: Record<string, string> = {
  fiveHour: "5-hour",
  sevenDay: "7-day",
  sevenDayOpus: "7-day (Opus)",
  sevenDaySonnet: "7-day (Sonnet)",
  sevenDayOauthApps: "7-day (OAuth apps)",
};

export function CostOverlay({
  usage,
  model,
  planUsage,
  account,
  accountsConfigured = 0,
  sessionId,
  onClose,
}: Props) {
  // CC parity 2.1.208: the CLI's `/usage` shows last-known bars with an
  // "as of <time>" note when the usage endpoint is rate-limited, instead of
  // an error screen. Claudius already showed last-known bars on a failed
  // fetch (the server-side catch swallows the error and just doesn't
  // broadcast fresh data), but had no freshness cue at all. `stale` is an
  // explicit signal from the server (a `plan_usage_unavailable` event after
  // a failed fetch attempt) rather than something inferred from elapsed
  // time here — Claude Code turns routinely run past any reasonable
  // wall-clock threshold, so timing out client-side would flag perfectly
  // healthy long-running turns as stale. See `PlanUsageUnavailableEvent` in
  // lib/shared/events.ts for the full rationale.
  const isStale = !!planUsage?.stale;
  const promptCache = usage
    ? computePromptCacheStats({
        inputTokens: usage.inputTokens,
        cacheReadInputTokens: usage.cacheReadInputTokens,
        cacheCreationInputTokens: usage.cacheCreationInputTokens,
      })
    : null;
  const spendLimit = planUsage?.spendLimit ?? null;
  const extraUsage = planUsage?.extraUsage ?? null;
  const windows =
    planUsage?.rateLimitsAvailable && planUsage.rateLimits
      ? (
          Object.entries(planUsage.rateLimits) as [
            string,
            { utilization: number | null; utilizationPrecise?: number | null; resetsAt: string | null } | null | undefined,
          ][]
        ).filter(([, v]) => v !== null && v !== undefined)
      : [];

  return (
    <Overlay title="Session cost & usage" subtitle="/cost · /usage · /stats" onClose={onClose} width={520}>
      <div className="grid grid-cols-2 gap-3 px-4 py-4">
        <Stat label="Total cost" value={usage ? fmtUsd(usage.totalCostUsd) : "—"} />
        <Stat label="Turns" value={usage ? String(usage.numTurns) : "—"} />
        <Stat label="API time" value={usage ? fmtMs(usage.durationApiMs) : "—"} />
        <Stat label="Wall time" value={usage ? fmtMs(usage.durationMs) : "—"} />
        <Stat label="Input tokens" value={usage ? fmtTokens(usage.inputTokens) : "—"} />
        <Stat label="Output tokens" value={usage ? fmtTokens(usage.outputTokens) : "—"} />
        <Stat label="Cache read" value={usage ? fmtTokens(usage.cacheReadInputTokens) : "—"} />
        <Stat label="Cache writes" value={usage ? fmtTokens(usage.cacheCreationInputTokens) : "—"} />
      </div>

      {/* CC parity 2.1.251: prompt-cache line ("/cost" hit ratio / misses).
          Derived client-side from the same cache token totals shown in the
          stat grid above (Cache read / Cache writes) — see
          lib/shared/prompt-cache.ts for why there's no new server field
          behind this. Deliberately just the two ratios: the raw token
          counts ("re-cached" == Cache read, cache-write tokens == Cache
          writes) already have a home in the grid above, so repeating them
          here would just be the same numbers twice. Also deliberately no
          warm/cold badge — with only session-cumulative totals available
          (no per-turn breakdown), "warm" would mean "hit cache at least
          once, ever, this session" and stay pinned to true past the first
          hit, which reads as live status but isn't; the hit-ratio % already
          conveys the same information honestly. */}
      {promptCache && (
        <div data-testid="prompt-cache-section" className="border-t border-[var(--border)] px-4 py-3">
          <div className="mb-2 flex items-center gap-2">
            <span className="text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
              Prompt cache
            </span>
          </div>
          <div className="grid grid-cols-2 gap-3 text-[11px]">
            <Stat
              label="Hit ratio"
              value={promptCache.hitRatioPct === null ? "—" : `${Math.round(promptCache.hitRatioPct)}%`}
            />
            <Stat
              label="Misses"
              value={promptCache.missRatioPct === null ? "—" : `${Math.round(promptCache.missRatioPct)}%`}
            />
          </div>
        </div>
      )}

      {planUsage && (
        <div
          data-testid="plan-usage-section"
          className="border-t border-[var(--border)] px-4 py-3"
        >
          <div className="mb-2 flex items-center gap-2">
            <span className="text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
              Plan
            </span>
            {planUsage.subscriptionType ? (
              <span
                data-testid="subscription-type-badge"
                className="rounded border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 font-mono text-[10px] capitalize"
              >
                {planUsage.subscriptionType}
              </span>
            ) : (
              <span
                data-testid="subscription-type-badge"
                className="rounded border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--muted)]"
              >
                API key
              </span>
            )}
            {isStale && (
              <span
                data-testid="plan-usage-stale-note"
                title="The usage endpoint didn't respond on the last attempt — showing the last known values."
                className="ml-auto text-[10px] text-[var(--muted)]"
              >
                as of {fmtAsOf(planUsage.fetchedAt)}
              </span>
            )}
          </div>

          {planUsage.rateLimitsAvailable && (windows.length > 0 || (planUsage.modelScoped?.length ?? 0) > 0) ? (
            <div
              data-stale={isStale ? "true" : undefined}
              // Stale: dim the bars so a frozen utilization % stops reading
              // as live, matching how TodosBanner.tsx dims a frozen list.
              className={`space-y-2 ${isStale ? "opacity-60" : ""}`}
            >
              {windows.map(([key, w]) => (
                <div key={key}>
                  <div className="flex items-baseline justify-between text-[11px]">
                    <span className="text-[var(--muted)]">
                      {WINDOW_LABELS[key] ?? key}
                    </span>
                    <span className="font-mono text-[var(--foreground)]">
                      {fmtUtilization(w?.utilization ?? null, w?.utilizationPrecise)}
                      <span className="text-[var(--muted)]">
                        {fmtResetsAt(w?.resetsAt ?? null)}
                      </span>
                    </span>
                  </div>
                  <UsageBar utilization={w?.utilization ?? null} />
                </div>
              ))}
              {planUsage.modelScoped?.map((ms, i) => (
                <div key={`model_scoped_${i}`} data-testid="model-scoped-window">
                  <div className="flex items-baseline justify-between text-[11px]">
                    <span className="text-[var(--muted)]">
                      7-day ({ms.displayName})
                    </span>
                    <span className="font-mono text-[var(--foreground)]">
                      {fmtUtilization(ms.utilization, ms.utilizationPrecise)}
                      <span className="text-[var(--muted)]">
                        {fmtResetsAt(ms.resetsAt)}
                      </span>
                    </span>
                  </div>
                  <UsageBar utilization={ms.utilization} />
                </div>
              ))}
            </div>
          ) : !planUsage.rateLimitsAvailable ? (
            <p
              data-testid="rate-limits-unavailable"
              className="text-[11px] text-[var(--muted)]"
            >
              Plan rate limits not available for this session type.
            </p>
          ) : null}

          {/* CC parity 2.1.251: gateway-enforced spend limit — separate from
              the percentage windows above (Anthropic-side) AND from
              Claudius's own client-enforced USD caps in the Cost page's
              Limits tab ("Spending limits" panel). Only for developers
              behind a Claude apps gateway with an org-configured spend
              limit; renders nothing when the field isn't present (which is
              always, today — see the doc comment on
              PlanUsageEvent.rateLimits.spendLimit). */}
          {spendLimit && (
            <div data-testid="spend-limit-bar" className="mt-3 border-t border-[var(--border)]/50 pt-3">
              <div className="flex items-baseline justify-between text-[11px]">
                <span className="text-[var(--muted)]">Gateway spend limit</span>
                <span className="font-mono text-[var(--foreground)]">
                  {fmtUsd(spendLimit.usedUsd ?? 0)} / {spendLimit.limitUsd === null ? "—" : fmtUsd(spendLimit.limitUsd)}
                  {spendLimit.currency && spendLimit.currency !== "USD" ? ` ${spendLimit.currency}` : ""}
                </span>
              </div>
              <UsageBar utilization={spendLimit.utilization} />
              <p className="mt-1 text-[10px] text-[var(--muted)]">
                Enforced by your organization&apos;s Claude apps gateway — separate from Anthropic&apos;s own
                rate-limit windows above and from Claudius&apos;s client-side caps under the Cost page&apos;s
                Limits tab.
              </p>
            </div>
          )}

          {/* CC parity 2.1.236 — usage-credits ("extra usage") spend row.
              Shown for Team/Enterprise (and anyone with credits enabled); the
              bar reads 0% before any spend. `monthlyLimit`/`usedCredits` are
              minor units of `currency` (cents for USD; CC 2.1.329).
              CC 2.1.329 — `isEnabled` also drops once the monthly limit is
              reached; keep the row then, captioned as reached, rather than
              hiding it exactly when it matters. */}
          {extraUsage && (extraUsage.isEnabled || extraUsageAtMonthlyLimit(extraUsage)) && (
            <div data-testid="extra-usage-bar" className="mt-3 border-t border-[var(--border)]/50 pt-3">
              <div className="flex items-baseline justify-between text-[11px]">
                <span className="text-[var(--muted)]">Usage credits</span>
                <span className="font-mono text-[var(--foreground)]">
                  {fmtUsd(creditsToMajorUnits(extraUsage.usedCredits ?? 0, extraUsage.currency))} /{" "}
                  {extraUsage.monthlyLimit === null
                    ? "—"
                    : fmtUsd(creditsToMajorUnits(extraUsage.monthlyLimit, extraUsage.currency))}
                  {extraUsage.currency && extraUsage.currency !== "USD" ? ` ${extraUsage.currency}` : ""}
                </span>
              </div>
              <UsageBar utilization={extraUsage.utilization ?? 0} />
              <p className="mt-1 text-[10px] text-[var(--muted)]" data-testid="extra-usage-caption">
                {extraUsageAtMonthlyLimit(extraUsage)
                  ? "Monthly limit reached."
                  : "Extra-usage credits spent this month beyond your plan's included limits."}
              </p>
            </div>
          )}
        </div>
      )}

      {/* Keyed on the session so a different session never flashes the
          previous one's behaviours while its own fetch is in flight. */}
      {sessionId && <UsageBehaviorsSection key={sessionId} sessionId={sessionId} />}

      {/* Cost attribution. These totals are billed to the account the session
          is PINNED to, which is not necessarily the one currently selected in
          the switcher — sessions keep their identity across an account switch
          on purpose (see `Session.resolveAccountProfile`). Spelling that out
          here is the whole point: this is the panel someone opens when a bill
          looks wrong. Hidden entirely with 0-1 profiles configured. */}
      {account && accountsConfigured > 1 && (
        <div
          className="flex flex-wrap items-center gap-x-2 gap-y-1 border-t border-[var(--border)] px-4 py-2 text-[11px]"
          data-testid="cost-overlay-account"
          data-account={account.id}
        >
          <span className="text-[10px] uppercase tracking-wide text-[var(--muted)]">Billed to</span>
          <span className="font-mono text-[var(--foreground)]">{account.label}</span>
          {account.driftFromActive && (
            <span className="text-amber-400" data-testid="cost-overlay-account-drift">
              · not your current default ({account.driftFromActive.label})
            </span>
          )}
        </div>
      )}

      <div className="flex items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/40 px-4 py-2 text-[11px] text-[var(--muted)]">
        <span>
          Model: <span className="font-mono">{model ?? "—"}</span> · totals persist across restarts; live turns
          update as estimates until the turn completes.
        </span>
        <Link
          href="/cost"
          onClick={onClose}
          className="ml-auto rounded-md border border-[var(--border)] bg-[var(--panel)] px-2 py-0.5 text-[var(--foreground)] hover:bg-[var(--panel-2)]"
        >
          View all cost →
        </Link>
      </div>
    </Overlay>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-md border border-[var(--border)] bg-[var(--panel)]/40 px-3 py-2">
      <div className="text-[10px] uppercase tracking-wide text-[var(--muted)]">{label}</div>
      <div className="mt-0.5 font-mono text-sm">{value}</div>
    </div>
  );
}

type UsagePeriod = "day" | "week";

/**
 * CC 2.1.299 parity — "Added /usage warnings for max effort, workflows,
 * always-on context and large tool results". The CLI `/usage` dialog's
 * "What's contributing to your limits usage?" section: one warning per
 * behaviour (cache misses, long context, max effort, workflows, …) that
 * accounts for >= 10% of local usage in the last 24h / 7d, with the CLI's
 * copy (lib/shared/usage-behaviors.ts). Fetched once when the overlay opens —
 * the server-side call scans local transcripts, so it is never polled.
 * Renders nothing when the SDK has no behaviours (non-subscriber session,
 * failed scan) or neither window has anything over the threshold; like the
 * CLI it starts on Day and says so when only the other window has flags.
 */
function UsageBehaviorsSection({ sessionId }: { sessionId: string }) {
  const [behaviors, setBehaviors] = useState<UsageBehaviors | null>(null);
  const [period, setPeriod] = useState<UsagePeriod>("day");

  useEffect(() => {
    const controller = new AbortController();
    fetch(`/api/sessions/${encodeURIComponent(sessionId)}/usage-behaviors`, { signal: controller.signal })
      .then(async (r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        return (await r.json()) as UsageBehaviorsResponse;
      })
      .then((d) => setBehaviors(d.behaviors ?? null))
      .catch(() => {
        // Experimental signal — on any failure the section just stays hidden.
      });
    return () => controller.abort();
  }, [sessionId]);

  if (!behaviors) return null;
  const dayFlags = filterUsageFlags(behaviors.day.behaviors);
  const weekFlags = filterUsageFlags(behaviors.week.behaviors);
  // `recommendations` is SDK 0.3.305; `?? []` also covers an older server body.
  const dayRecs = behaviors.day.recommendations ?? [];
  const weekRecs = behaviors.week.recommendations ?? [];
  if (dayFlags.length === 0 && weekFlags.length === 0 && dayRecs.length === 0 && weekRecs.length === 0) {
    return null;
  }
  const flags = period === "day" ? dayFlags : weekFlags;
  const recs = period === "day" ? dayRecs : weekRecs;

  return (
    <div
      data-testid="usage-behaviors-section"
      data-period={period}
      className="border-t border-[var(--border)] px-4 py-3"
    >
      <div className="mb-1 flex items-start gap-2">
        <div className="min-w-0">
          <div className="text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
            {"What's contributing to your limits usage?"}
          </div>
          <div className="mt-0.5 text-[10px] text-[var(--muted)]">
            Approximate, based on local sessions on this machine — does not include other devices or claude.ai
          </div>
        </div>
        <div
          role="group"
          aria-label="Usage period"
          className="ml-auto flex shrink-0 overflow-hidden rounded-md border border-[var(--border)] text-[10px]"
        >
          {(["day", "week"] as const).map((p) => (
            <button
              key={p}
              type="button"
              data-testid={`usage-behaviors-period-${p}`}
              aria-pressed={period === p}
              onClick={() => setPeriod(p)}
              className={
                period === p
                  ? "bg-[var(--panel-2)] px-2 py-0.5 font-medium text-[var(--foreground)]"
                  : "px-2 py-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)]/60"
              }
            >
              {p === "day" ? "Day" : "Week"}
            </button>
          ))}
        </div>
      </div>
      <p className="mb-2 text-[10px] text-[var(--muted)]">
        Last {period === "day" ? "24h" : "7d"} · these are independent characteristics of your usage, not a
        breakdown
      </p>
      {flags.length === 0 && recs.length === 0 ? (
        <p data-testid="usage-behaviors-empty" className="text-[11px] text-[var(--muted)]">
          Nothing over {USAGE_FLAG_THRESHOLD_PCT}% in this period — try the other window.
        </p>
      ) : (
        <ul className="space-y-2">
          {flags.map((f) => {
            const copy = usageFlagCopy(f);
            return (
              <li key={f.key} data-testid="usage-behavior-flag" data-key={f.key} className="text-[11px]">
                <div className="text-[var(--foreground)]">{copy.headline}</div>
                <div className="mt-0.5 pl-2 text-[10px] leading-4 text-[var(--muted)]">{copy.body}</div>
              </li>
            );
          })}
        </ul>
      )}
      {recs.length > 0 && (
        <div data-testid="usage-recommendations" className="mt-3">
          <div className="mb-1 text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
            Recommended changes
          </div>
          <ul className="space-y-1.5">
            {recs.map((r, i) => (
              <li key={`${r.key}-${i}`} data-testid="usage-recommendation" data-key={r.key} className="text-[11px]">
                <div className="text-[var(--foreground)]">
                  {r.title}
                  <span className="ml-1.5 text-[10px] text-[var(--muted)]">~{Math.round(r.pct)}% of usage</span>
                </div>
                {r.detail && (
                  <div className="mt-0.5 pl-2 text-[10px] leading-4 text-[var(--muted)]">{r.detail}</div>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
