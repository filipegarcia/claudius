/**
 * CC parity 2.1.251: pure derivation for the "prompt cache" line the CLI
 * added to `/cost` (hit ratio, misses, tokens re-cached, warm/cold).
 *
 * Upstream's `/cost` line is computed CLI-side from data that never crosses
 * the wire to Claudius — there is no new field on
 * `Query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET()` for it
 * (checked against the latest published `@anthropic-ai/claude-agent-sdk`
 * `.d.ts`: the only "prompt cache" fields that exist anywhere in the SDK are
 * `prompt_cache_warm` / `prompt_cache_likely_expired` on the NEW
 * `PreModelSwitch` / `PostModelSwitch` / `SessionStart` HOOK INPUT payloads —
 * unrelated to `/cost` display and already bucket A). So this is reimplemented
 * entirely client-side from totals Claudius already has: `SessionUsage`'s
 * `inputTokens` / `cacheReadInputTokens` / `cacheCreationInputTokens`.
 *
 * CONSERVATIVE READING: these totals are cumulative for the whole session, not
 * per-turn, so a cumulative "warm/cold" derived here would reflect "has this
 * session ever hit cache" rather than a true last-turn warm/cold flag (which
 * would need per-turn granularity Claudius doesn't retain) — after one cache
 * hit it would stay pinned to "warm" for the rest of the session, reading as
 * live status when it isn't. `computePromptCacheStats` still returns `warm`
 * (and the raw `tokensRecached`/`cacheWriteTokens` split, which is just a
 * pass-through of the inputs) for completeness and testability, but
 * `CostOverlay` deliberately renders only `hitRatioPct`/`missRatioPct` — the
 * raw counts already have a home in the overlay's main stat grid (Cache
 * read / Cache writes), and the ratios convey the same "how warm is this
 * session" signal honestly without the misleading badge. See run-notes
 * Risks for the rejected per-turn alternative.
 */

export type PromptCacheStats = {
  /** Share of prompt tokens served from cache, 0-100. Null with no prompt tokens yet. */
  hitRatioPct: number | null;
  /** Share of prompt tokens that were NOT served from cache, 0-100. */
  missRatioPct: number | null;
  /** Cache-read tokens ("tokens re-cached"), i.e. cache hits. */
  tokensRecached: number;
  /** Cache-creation (cold write) tokens. */
  cacheWriteTokens: number;
  /**
   * Session-level warm/cold signal: true once any turn this session has hit
   * the cache. Not a live "is the cache warm right now" flag — see the
   * module doc comment.
   */
  warm: boolean;
};

export function computePromptCacheStats(usage: {
  inputTokens: number;
  cacheReadInputTokens: number;
  cacheCreationInputTokens: number;
}): PromptCacheStats {
  const inputTokens = Math.max(0, usage.inputTokens);
  const cacheReadInputTokens = Math.max(0, usage.cacheReadInputTokens);
  const cacheCreationInputTokens = Math.max(0, usage.cacheCreationInputTokens);

  const totalPromptTokens = inputTokens + cacheReadInputTokens + cacheCreationInputTokens;
  const hitRatioPct = totalPromptTokens > 0 ? (cacheReadInputTokens / totalPromptTokens) * 100 : null;

  return {
    hitRatioPct,
    missRatioPct: hitRatioPct === null ? null : 100 - hitRatioPct,
    tokensRecached: cacheReadInputTokens,
    cacheWriteTokens: cacheCreationInputTokens,
    warm: cacheReadInputTokens > 0,
  };
}

/**
 * CC 2.1.347 parity — "[VSCode] Added to the new look … the minutes left on
 * the prompt cache". Nothing crosses the wire for this (the SDK has no
 * countdown field; `cache_ttl` / `prompt_cache_warm` exist only on hook
 * inputs), so like the `/cost` line above it is derived client-side: when the
 * last real main-thread API call touched the cache (`promptCacheTouchAt`) plus
 * the main conversation's cache TTL.
 *
 * The TTL is only ever taken from something that states it — the 5m/1h bucket
 * the last main-thread cache write actually landed in, or, before any write
 * has been seen, the user's explicit `promptCacheTtl` setting. The observed
 * bucket wins because the client only sees the user-scope setting, while the
 * engine also honours project/local/managed settings and
 * `CLAUDE_CODE_PROMPT_CACHE_TTL`. With neither the chip stays hidden: a wrong
 * countdown is worse than none, so the subscription type alone is never used
 * to guess.
 */
export type PromptCacheTtl = "5m" | "1h";

export const PROMPT_CACHE_TTL_MS: Record<PromptCacheTtl, number> = {
  "5m": 5 * 60_000,
  "1h": 60 * 60_000,
};

/** The cache fields the API reports on an assistant `usage`. */
export type PromptCacheUsage = {
  cache_read_input_tokens?: number | null;
  cache_creation_input_tokens?: number | null;
  cache_creation?: {
    ephemeral_5m_input_tokens?: number | null;
    ephemeral_1h_input_tokens?: number | null;
  } | null;
} | null | undefined;

/**
 * The TTL a single API call's cache write used, from its usage buckets, or
 * null when the call wrote nothing to cache (a pure cache hit) — callers keep
 * the last known value in that case rather than forgetting it.
 *
 * A write with both buckets non-zero is "5m": with mixed TTLs the API requires
 * 1h breakpoints before 5m ones, so the newest part of the conversation sits
 * in the 5m segment and the next message only hits the 1h prefix once 5
 * minutes pass (CC 2.1.347).
 */
export function promptCacheTtlFromUsage(usage: PromptCacheUsage): PromptCacheTtl | null {
  const buckets = usage?.cache_creation;
  if (!buckets) return null;
  if ((Number(buckets.ephemeral_5m_input_tokens) || 0) > 0) return "5m";
  if ((Number(buckets.ephemeral_1h_input_tokens) || 0) > 0) return "1h";
  return null;
}

/**
 * CC 2.1.347 — when a main-thread assistant message refreshed the prompt
 * cache, or null when it didn't. Only a real API call counts: the
 * `<synthetic>` messages the CLI fabricates for a turn that never reached the
 * model (retries exhausted, the rate-limit wall, auth errors) touch nothing,
 * and neither does a call that neither read from nor wrote to the cache.
 * Prefers the stream-start time (the cache is refreshed when the request is
 * served, not when the reply finishes) and falls back to the envelope's own
 * timestamp. Never `Date.now()`: on a replay without timestamps that would
 * show a fresh countdown for a cache that may be long gone.
 */
export function promptCacheTouchAt(input: {
  model: unknown;
  usage: PromptCacheUsage;
  streamStartAt: number | null | undefined;
  at: number | null | undefined;
}): number | null {
  if (input.model === "<synthetic>") return null;
  const u = input.usage;
  if (!u) return null;
  const buckets = u.cache_creation;
  const touched =
    (Number(u.cache_read_input_tokens) || 0) > 0 ||
    (Number(u.cache_creation_input_tokens) || 0) > 0 ||
    (Number(buckets?.ephemeral_5m_input_tokens) || 0) > 0 ||
    (Number(buckets?.ephemeral_1h_input_tokens) || 0) > 0;
  if (!touched) return null;
  if (typeof input.streamStartAt === "number" && Number.isFinite(input.streamStartAt)) return input.streamStartAt;
  if (typeof input.at === "number" && Number.isFinite(input.at)) return input.at;
  return null;
}

/**
 * Resolve the main conversation's prompt-cache TTL: the bucket the last cache
 * write reported wins (it reflects every settings source and the env override,
 * which the client can't see); the explicit user-scope `"5m"`/`"1h"` setting
 * only covers the time before any write has been seen; otherwise null
 * (unknown — show nothing). CC 2.1.347.
 */
export function resolvePromptCacheTtl(input: {
  setting: unknown;
  observed: PromptCacheTtl | null | undefined;
}): PromptCacheTtl | null {
  if (input.observed === "5m" || input.observed === "1h") return input.observed;
  return input.setting === "5m" || input.setting === "1h" ? input.setting : null;
}

/**
 * Whole minutes (rounded up) until the prompt cache expires, or null when it
 * already has, when the TTL is unknown, or when there's no activity yet.
 * Clamped to the TTL so a clock read taken before `lastActivityAt` (a stale
 * ticker) can never show more minutes than the cache can hold.
 */
export function promptCacheMinutesLeft(input: {
  lastActivityAt: number | null | undefined;
  ttlMs: number | null | undefined;
  now: number;
}): number | null {
  const { lastActivityAt, ttlMs, now } = input;
  if (typeof lastActivityAt !== "number" || !Number.isFinite(lastActivityAt)) return null;
  if (typeof ttlMs !== "number" || !Number.isFinite(ttlMs) || ttlMs <= 0) return null;
  const leftMs = lastActivityAt + ttlMs - now;
  if (leftMs <= 0) return null;
  return Math.min(Math.ceil(leftMs / 60_000), Math.ceil(ttlMs / 60_000));
}
