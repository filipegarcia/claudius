/**
 * Static mirror of the deprecation map baked into the upstream Claude Agent
 * SDK (`sdk.mjs`'s `jw` constant — model id → end-of-life date string). The
 * SDK only surfaces this via a console.warn at request time; nothing on
 * `ModelInfo` carries the flag, so we mirror it here to drive an in-app
 * "model deprecated" chip on the StatusLine before the next request fails
 * over.
 *
 * Source of truth: https://docs.anthropic.com/en/docs/resources/model-deprecations
 * Snapshot taken from claude-agent-sdk @ 2026-Q2. Refresh when bumping the
 * SDK and dates appear in the changelog.
 *
 * Note: the SDK keeps a second list (`Zv`) for models where `thinking.type=
 * enabled` is deprecated in favour of `thinking.type=adaptive`. That is a
 * thinking-config nag, NOT a model end-of-life signal, and is intentionally
 * not mirrored here.
 */
export const DEPRECATED_MODELS: Record<string, string> = {
  "claude-1.3": "November 6th, 2024",
  "claude-1.3-100k": "November 6th, 2024",
  "claude-instant-1.1": "November 6th, 2024",
  "claude-instant-1.1-100k": "November 6th, 2024",
  "claude-instant-1.2": "November 6th, 2024",
  "claude-2.0": "July 21st, 2025",
  "claude-2.1": "July 21st, 2025",
  "claude-3-sonnet-20240229": "July 21st, 2025",
  "claude-3-opus-20240229": "January 5th, 2026",
  "claude-3-7-sonnet-latest": "February 19th, 2026",
  "claude-3-7-sonnet-20250219": "February 19th, 2026",
  "claude-3-5-haiku-latest": "February 19th, 2026",
  "claude-3-5-haiku-20241022": "February 19th, 2026",
  "claude-opus-4-0": "June 15th, 2026",
  "claude-opus-4-20250514": "June 15th, 2026",
  "claude-sonnet-4-0": "June 15th, 2026",
  "claude-sonnet-4-20250514": "June 15th, 2026",
};

/**
 * EOL date for a model id, or null if it isn't on the deprecation list. The
 * id is matched verbatim — aliases like `claude-3-5-sonnet-latest` that the
 * SDK doesn't list resolve to null, mirroring the SDK's own behaviour.
 */
export function modelDeprecationDate(model: string | null | undefined): string | null {
  if (!model) return null;
  return DEPRECATED_MODELS[model] ?? retirementFor(model)?.date ?? null;
}

/** A third-party provider that retires a model on its own schedule. */
export type RetirementProvider = "Bedrock" | "Vertex";

type ProviderRetirement = {
  /** Friendly model name for the warning ("Claude Opus 4.1"). */
  name: string;
  provider: RetirementProvider;
  /** Display date, in the same style as {@link DEPRECATED_MODELS}. */
  date: string;
  /** ISO day, for the past/future decision. */
  isoDay: string;
  /** Matches the provider's id shape for the model. */
  match: RegExp;
};

/**
 * CC 2.1.353 — "Added retirement warnings for Claude Opus 4.1, which retires
 * on Bedrock on January 8, 2027 and was retired on Vertex on September 14,
 * 2026; use `/model` to switch".
 *
 * These dates are per provider, so they can't go in the verbatim map above:
 * the changelog names no first-party date, and a provider-agnostic
 * `claude-opus-4-1` entry would warn first-party users too. The provider is
 * read from the id itself — Bedrock ids carry `anthropic.` (`us.anthropic.
 * claude-opus-4-1-20250805-v1:0`, bare or inside an ARN) and Vertex ids an
 * `@` version (`claude-opus-4-1@20250805`) — which is also the only shape
 * the StatusLine sees for those providers.
 */
const PROVIDER_RETIREMENTS: readonly ProviderRetirement[] = [
  {
    name: "Claude Opus 4.1",
    provider: "Bedrock",
    date: "January 8th, 2027",
    isoDay: "2027-01-08",
    match: /(?:^|[./:])anthropic\.claude-opus-4-1(?!\d)/i,
  },
  {
    name: "Claude Opus 4.1",
    provider: "Vertex",
    date: "September 14th, 2026",
    isoDay: "2026-09-14",
    match: /(?:^|\/)claude-opus-4-1@/i,
  },
];

function retirementFor(model: string): ProviderRetirement | null {
  return PROVIDER_RETIREMENTS.find((r) => r.match.test(model)) ?? null;
}

export type ModelRetirementNotice = {
  /** Display date. */
  date: string;
  /** Set when only that provider retires the model. */
  provider?: RetirementProvider;
  /** True once the date has passed (`now` is on or after it, UTC). */
  retired: boolean;
  /** Tooltip / accessible text for the StatusLine chip. */
  message: string;
};

/** "November 6th, 2024" → epoch ms at UTC midnight, or NaN. */
function parseDisplayDate(date: string): number {
  return Date.parse(`${date.replace(/(\d+)(st|nd|rd|th)\b/, "$1")} UTC`);
}

/**
 * The warning the StatusLine chip shows for `model`, or null when it isn't
 * deprecated anywhere. Provider-scoped retirements name the provider and use
 * the past tense once the date has gone by; `now` is injectable for tests.
 */
export function modelRetirementNotice(
  model: string | null | undefined,
  now: number = Date.now(),
): ModelRetirementNotice | null {
  if (!model) return null;
  const listed = DEPRECATED_MODELS[model];
  if (listed) {
    const at = parseDisplayDate(listed);
    const retired = Number.isFinite(at) && now >= at;
    return {
      date: listed,
      retired,
      message: `Model ${model} ${retired ? "reached" : "reaches"} end-of-life on ${listed}. Switch to a current model to avoid an automatic fallback.`,
    };
  }
  const r = retirementFor(model);
  if (!r) return null;
  const retired = now >= Date.parse(`${r.isoDay}T00:00:00Z`);
  return {
    date: r.date,
    provider: r.provider,
    retired,
    message: `${r.name} ${retired ? "was retired" : "retires"} on ${r.provider} on ${r.date}. Use /model to switch to a current model.`,
  };
}
