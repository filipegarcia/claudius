/**
 * CC 2.1.236 — normalize `get_usage`'s `rate_limits.extra_usage` (usage
 * credits) from the SDK's snake_case shape into the camelCase form the
 * `PlanUsageEvent`/`PlanRateLimits` carry. Returns null when absent. Pure, so
 * the server mapping is unit-testable without a live session.
 */
export type ExtraUsageRaw = {
  is_enabled: boolean;
  monthly_limit?: number | null;
  used_credits?: number | null;
  utilization?: number | null;
  currency?: string | null;
} | null | undefined;

export type ExtraUsage = {
  isEnabled: boolean;
  monthlyLimit: number | null;
  usedCredits: number | null;
  utilization: number | null;
  currency: string | null;
};

/**
 * `monthly_limit` / `used_credits` are minor units of `currency`: the SDK's
 * `SDKUsageReport.extra_usage` doc says "Amounts are in minor units of
 * `currency` (cents for USD)", and the CLI's own `/usage` row divides by 100
 * except for the zero-decimal currencies below. Claudius printed the raw
 * number as dollars (100× too high). Fixed alongside CC 2.1.329 — "Fixed
 * `/usage` saying usage credits are off when they had run out or reached the
 * monthly limit".
 */
const ZERO_DECIMAL_CURRENCIES: ReadonlySet<string> = new Set(["JPY", "KRW", "VND"]);

export function creditsToMajorUnits(amount: number, currency: string | null | undefined): number {
  return ZERO_DECIMAL_CURRENCIES.has((currency ?? "USD").toUpperCase()) ? amount : amount / 100;
}

/**
 * CC 2.1.329 — "Fixed `/usage` saying usage credits are off when they had run
 * out or reached the monthly limit". The SDK's `SDKUsageReport.extra_usage`
 * doc says "is_enabled is false while extra usage cannot cover sends", so the
 * flag also drops when the monthly limit is reached. True for that case,
 * where `/cost` keeps the row (captioned as reached) instead of hiding it.
 */
export function extraUsageAtMonthlyLimit(eu: ExtraUsage | null | undefined): boolean {
  if (!eu || eu.isEnabled) return false;
  return eu.monthlyLimit !== null && eu.usedCredits !== null && eu.usedCredits >= eu.monthlyLimit;
}

export function normalizeExtraUsage(raw: ExtraUsageRaw): ExtraUsage | null {
  if (!raw) return null;
  return {
    isEnabled: raw.is_enabled,
    monthlyLimit: raw.monthly_limit ?? null,
    usedCredits: raw.used_credits ?? null,
    utilization: raw.utilization ?? null,
    currency: raw.currency ?? null,
  };
}

/**
 * SDK 0.3.335 — `utilization_precise` on `get_usage`'s rate-limit windows: the
 * same percentage to one decimal, "when the server sends it". Spread this into
 * a window object so the field is omitted (not `undefined`/`null`) when
 * absent. Display only — the SDK doc warns a blocked account can read just
 * under 100 here, so limit-reached logic keeps using `utilization`.
 */
export function preciseField(w: { utilization_precise?: number | null } | null | undefined): {
  utilizationPrecise?: number;
} {
  const v = w?.utilization_precise;
  return typeof v === "number" && Number.isFinite(v) ? { utilizationPrecise: v } : {};
}

/**
 * Format a plan-usage percentage for display. Prefers the one-decimal
 * `utilizationPrecise` ("42.7%") and falls back to the rounded whole
 * `utilization`. Clamped to 0-100 like the rest of the usage text (CC 2.1.299
 * parity); null utilization with no precise value reads "—".
 */
export function formatPlanUtilization(
  utilization: number | null | undefined,
  precise?: number | null,
): string {
  if (typeof precise === "number" && Number.isFinite(precise)) {
    const c = Math.min(100, Math.max(0, precise));
    return `${c.toFixed(1)}%`;
  }
  if (typeof utilization !== "number" || !Number.isFinite(utilization)) return "—";
  return `${Math.min(100, Math.max(0, Math.round(utilization)))}%`;
}
