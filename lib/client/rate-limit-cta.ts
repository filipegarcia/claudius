/**
 * Which call-to-action the `RateLimitHitPanel` shows for a hard rate-limit
 * hit. Pure (React-free) so the branching is unit-testable.
 *
 * Precedence:
 *  - `credits_required` → buy credits (or contact-admin when the seat can't
 *    purchase);
 *  - a shared group-pool denial → contact-admin (upgrading a personal plan
 *    wouldn't refill a shared pool);
 *  - CC 2.1.284: a Team/Enterprise account is already top-tier, so point at
 *    usage credits rather than the personal "Upgrade your plan/Team" links;
 *  - otherwise (Pro/Max/unknown) → the upgrade links.
 *
 * CC 2.1.323: a model that runs only on usage credits ("<Model> requires
 * usage credits.") comes first → `model-needs-credits` (turn on usage
 * credits + the upgrade links, or the contact-admin line when the seat can't
 * buy them).
 */
export type RateLimitCtaKind =
  | "model-needs-credits"
  | "credits-exhausted"
  | "buy-credits"
  | "contact-admin-credits"
  | "contact-admin-pool"
  | "usage-credits"
  | "upgrade";

/** Team and Enterprise are already on the top plan: no personal upgrade links (CC 2.1.284). */
export function isTopPlan(subscriptionType: string | null | undefined): boolean {
  return subscriptionType === "team" || subscriptionType === "enterprise";
}

export function rateLimitCtaKind(hit: {
  errorCode?: string;
  canUserPurchaseCredits?: boolean;
  limitScope?: string;
  subscriptionType?: string;
  modelNeedsCredits?: string;
  creditsExhausted?: boolean;
}): RateLimitCtaKind {
  if (hit.modelNeedsCredits) return "model-needs-credits";
  // CC 2.1.328 — usage credits ran out: buy more, or ask the admin when the
  // seat can't buy them.
  if (hit.creditsExhausted) {
    return hit.canUserPurchaseCredits === false ? "contact-admin-credits" : "credits-exhausted";
  }
  if (hit.errorCode === "credits_required") {
    return hit.canUserPurchaseCredits !== false ? "buy-credits" : "contact-admin-credits";
  }
  if (hit.limitScope === "group_pool") return "contact-admin-pool";
  if (isTopPlan(hit.subscriptionType)) return "usage-credits";
  return "upgrade";
}

/**
 * CC 2.1.301 ([VSCode] "Added a 'Get more usage' link to the usage-limit
 * banner for Pro and Max plans"). Pro and Max can keep going past a limit by
 * buying extra usage — the CLI's own limit line reads "/upgrade or
 * /usage-credits to finish what you're working on". The upgrade links alone
 * told a Max user to upgrade to the plan they already have. Unknown tier
 * (no `plan_usage` yet) keeps the old upgrade-only row.
 */
export function offersGetMoreUsage(subscriptionType: string | null | undefined): boolean {
  return subscriptionType === "pro" || subscriptionType === "max";
}

/**
 * CC 2.1.326 parity — "Fixed an upgrade hint appearing under an old usage
 * limit message after the limit had reset". True once the limit's reset time
 * (epoch **seconds**, as the SDK reports it) is at or before `nowMs`. An
 * unknown reset (`undefined` / 0) never counts as reset: the panel keeps its
 * next steps rather than guessing the wall has lifted.
 */
export function limitHasReset(resetsAtSec: number | null | undefined, nowMs: number): boolean {
  if (typeof resetsAtSec !== "number" || !Number.isFinite(resetsAtSec) || resetsAtSec <= 0) return false;
  return Math.floor(resetsAtSec - nowMs / 1000) <= 0;
}

/** Muted line shown in place of the upgrade/credits row once the limit has reset (CC 2.1.326). */
export const LIMIT_RESET_NOTICE = "This limit has reset.";

const RATE_LIMIT_TIER_LABEL: Record<string, string> = {
  five_hour: "5-hour limit",
  seven_day: "weekly limit",
  seven_day_opus: "weekly Opus limit",
  seven_day_sonnet: "weekly Sonnet limit",
  seven_day_overage_included: "weekly limit (overage incl.)",
  overage: "extra-usage limit",
};

/**
 * Plans whose `seven_day_sonnet` window is the account's weekly limit, so the
 * CLI calls it just "weekly limit" there.
 */
function sonnetWindowIsWeeklyLimit(subscriptionType: string | null | undefined): boolean {
  return subscriptionType === "pro" || subscriptionType === "enterprise";
}

/**
 * Human label for an SDK `rateLimitType` ("weekly limit", "5-hour limit", …),
 * shared by the inline `RateLimitHitPanel` and the event-driven
 * `RateLimitPill`. `undefined` for a missing / unknown type — each caller
 * keeps its own generic fallback.
 *
 * CC 2.1.334 parity — "[VSCode] Fixed the limit-reached banner calling the
 * weekly limit 'weekly Sonnet limit' on Pro and Enterprise plans". On those
 * plans the CLI names `seven_day_sonnet` "weekly limit"; every other plan
 * (Max, Team, unknown) keeps "weekly Sonnet limit".
 */
export function rateLimitTierLabel(
  rateLimitType: string | null | undefined,
  subscriptionType: string | null | undefined,
  opts: { capitalized?: boolean } = {},
): string | undefined {
  if (!rateLimitType) return undefined;
  const label =
    rateLimitType === "seven_day_sonnet" && sonnetWindowIsWeeklyLimit(subscriptionType)
      ? RATE_LIMIT_TIER_LABEL.seven_day
      : RATE_LIMIT_TIER_LABEL[rateLimitType];
  if (!label) return undefined;
  return opts.capitalized ? label.charAt(0).toUpperCase() + label.slice(1) : label;
}
