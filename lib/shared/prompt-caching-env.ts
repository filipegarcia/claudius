/**
 * CC 2.1.354 — "[VSCode] Added a dismissible warning when
 * DISABLE_PROMPT_CACHING or a per-model variable such as
 * DISABLE_PROMPT_CACHING_OPUS turns prompt caching off".
 *
 * The engine reads `DISABLE_PROMPT_CACHING` (every model) and one variable
 * per model family (verified in the 2.1.354 engine's env list). Truthiness
 * follows the engine's other boolean env vars: 1 / true / yes / on, so `=0`
 * doesn't warn. Pure, so the /doctor row is unit-testable.
 */

export const PROMPT_CACHING_FAMILY_VARS = [
  { key: "DISABLE_PROMPT_CACHING_OPUS", family: "Opus" },
  { key: "DISABLE_PROMPT_CACHING_SONNET", family: "Sonnet" },
  { key: "DISABLE_PROMPT_CACHING_HAIKU", family: "Haiku" },
  { key: "DISABLE_PROMPT_CACHING_FABLE", family: "Fable" },
  { key: "DISABLE_PROMPT_CACHING_MYTHOS", family: "Mythos" },
] as const;

export type PromptCachingOff = {
  /** `DISABLE_PROMPT_CACHING` is set — caching is off for every model. */
  all: boolean;
  /** Per-family variables that are set, in the order above. */
  families: Array<{ key: string; family: string }>;
};

function truthy(v: string | undefined): boolean {
  return ["1", "true", "yes", "on"].includes((v ?? "").toLowerCase().trim());
}

/** Which prompt-caching kill switches `env` sets, or null when none are. */
export function promptCachingOff(env: Record<string, string | undefined>): PromptCachingOff | null {
  const all = truthy(env.DISABLE_PROMPT_CACHING);
  const families = PROMPT_CACHING_FAMILY_VARS.filter((v) => truthy(env[v.key])).map((v) => ({
    key: v.key,
    family: v.family,
  }));
  if (!all && families.length === 0) return null;
  return { all, families };
}

/** The /doctor detail for {@link promptCachingOff}'s result. */
export function promptCachingOffDetail(off: PromptCachingOff): string {
  const cost = "caching off increases token cost and latency";
  if (off.all) {
    const extra = off.families.length > 0 ? ` (${off.families.map((f) => f.key).join(", ")} also set)` : "";
    return `DISABLE_PROMPT_CACHING is set${extra} — prompt caching is off for every model; ${cost}. Unset it to turn caching back on.`;
  }
  const keys = off.families.map((f) => f.key);
  const names = off.families.map((f) => f.family);
  const list = (xs: string[]) =>
    xs.length <= 1 ? (xs[0] ?? "") : `${xs.slice(0, -1).join(", ")} and ${xs[xs.length - 1]}`;
  return (
    `${list(keys)} ${keys.length === 1 ? "is" : "are"} set — prompt caching is off for ${list(names)} models; ` +
    `${cost}. Unset ${keys.length === 1 ? "it" : "them"} to turn caching back on.`
  );
}
