/**
 * CC parity 2.1.251 — pure derivation behind the CostOverlay's "Prompt cache"
 * line (hit ratio, misses, tokens re-cached, warm/cold). See
 * lib/shared/prompt-cache.ts for why this is computed client-side instead of
 * threaded through a new SSE field.
 */
import { describe, expect, test } from "vitest";
import {
  computePromptCacheStats,
  PROMPT_CACHE_TTL_MS,
  promptCacheMinutesLeft,
  promptCacheTouchAt,
  promptCacheTtlFromUsage,
  resolvePromptCacheTtl,
} from "@/lib/shared/prompt-cache";

describe("computePromptCacheStats", () => {
  test("no prompt tokens yet — ratios are null, cold", () => {
    const stats = computePromptCacheStats({
      inputTokens: 0,
      cacheReadInputTokens: 0,
      cacheCreationInputTokens: 0,
    });
    expect(stats).toEqual({
      hitRatioPct: null,
      missRatioPct: null,
      tokensRecached: 0,
      cacheWriteTokens: 0,
      warm: false,
    });
  });

  test("all-miss first turn — cold, 0% hit ratio", () => {
    const stats = computePromptCacheStats({
      inputTokens: 100,
      cacheReadInputTokens: 0,
      cacheCreationInputTokens: 500,
    });
    expect(stats.hitRatioPct).toBe(0);
    expect(stats.missRatioPct).toBe(100);
    expect(stats.warm).toBe(false);
    expect(stats.cacheWriteTokens).toBe(500);
  });

  test("mixed hit/miss — warm, ratio reflects cache-read share", () => {
    const stats = computePromptCacheStats({
      inputTokens: 50,
      cacheReadInputTokens: 900,
      cacheCreationInputTokens: 50,
    });
    // total = 1000, hit ratio = 900/1000 = 90%
    expect(stats.hitRatioPct).toBe(90);
    expect(stats.missRatioPct).toBe(10);
    expect(stats.tokensRecached).toBe(900);
    expect(stats.warm).toBe(true);
  });

  test("fully warm — 100% hit ratio", () => {
    const stats = computePromptCacheStats({
      inputTokens: 0,
      cacheReadInputTokens: 1000,
      cacheCreationInputTokens: 0,
    });
    expect(stats.hitRatioPct).toBe(100);
    expect(stats.missRatioPct).toBe(0);
    expect(stats.warm).toBe(true);
  });

  test("negative inputs (defensive) are clamped to zero", () => {
    const stats = computePromptCacheStats({
      inputTokens: -5,
      cacheReadInputTokens: -1,
      cacheCreationInputTokens: -1,
    });
    expect(stats).toEqual({
      hitRatioPct: null,
      missRatioPct: null,
      tokensRecached: 0,
      cacheWriteTokens: 0,
      warm: false,
    });
  });
});

// CC 2.1.347 — the status line's "cache Nm" chip.
describe("promptCacheTtlFromUsage", () => {
  test("1h bucket only", () => {
    expect(
      promptCacheTtlFromUsage({
        cache_creation: { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 5 },
      }),
    ).toBe("1h");
  });
  test("mixed buckets → 5m (the newest segment is the 5m one)", () => {
    expect(
      promptCacheTtlFromUsage({
        cache_creation: { ephemeral_5m_input_tokens: 10, ephemeral_1h_input_tokens: 5 },
      }),
    ).toBe("5m");
  });
  test("5m bucket only", () => {
    expect(
      promptCacheTtlFromUsage({
        cache_creation: { ephemeral_5m_input_tokens: 10, ephemeral_1h_input_tokens: 0 },
      }),
    ).toBe("5m");
  });
  test("no write (pure cache hit), missing buckets, or no usage → null", () => {
    expect(
      promptCacheTtlFromUsage({
        cache_creation: { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 0 },
      }),
    ).toBeNull();
    expect(promptCacheTtlFromUsage({})).toBeNull();
    expect(promptCacheTtlFromUsage({ cache_creation: null })).toBeNull();
    expect(promptCacheTtlFromUsage(undefined)).toBeNull();
  });
});

describe("resolvePromptCacheTtl", () => {
  test("the observed bucket wins over the user-scope setting", () => {
    expect(resolvePromptCacheTtl({ setting: "5m", observed: "1h" })).toBe("1h");
    expect(resolvePromptCacheTtl({ setting: "1h", observed: "5m" })).toBe("5m");
  });
  test("the setting only covers the time before the first write", () => {
    expect(resolvePromptCacheTtl({ setting: "1h", observed: null })).toBe("1h");
    expect(resolvePromptCacheTtl({ setting: "5m", observed: undefined })).toBe("5m");
  });
  test("unset/auto falls back to the observed bucket", () => {
    expect(resolvePromptCacheTtl({ setting: undefined, observed: "1h" })).toBe("1h");
    expect(resolvePromptCacheTtl({ setting: "auto", observed: "5m" })).toBe("5m");
  });
  test("unset with nothing observed is unknown — never guessed", () => {
    expect(resolvePromptCacheTtl({ setting: undefined, observed: null })).toBeNull();
    expect(resolvePromptCacheTtl({ setting: "bogus", observed: undefined })).toBeNull();
  });
});

describe("promptCacheTouchAt", () => {
  const usageWrite = { cache_creation_input_tokens: 100, cache_creation: { ephemeral_5m_input_tokens: 100, ephemeral_1h_input_tokens: 0 } };
  test("a <synthetic> message never touches the cache", () => {
    expect(promptCacheTouchAt({ model: "<synthetic>", usage: usageWrite, streamStartAt: 10, at: 20 })).toBeNull();
  });
  test("a call with no cache read or write doesn't count", () => {
    expect(
      promptCacheTouchAt({
        model: "claude-sonnet-4-6",
        usage: { cache_read_input_tokens: 0, cache_creation_input_tokens: 0 },
        streamStartAt: 10,
        at: 20,
      }),
    ).toBeNull();
    expect(promptCacheTouchAt({ model: "claude-sonnet-4-6", usage: undefined, streamStartAt: 10, at: 20 })).toBeNull();
  });
  test("a pure cache read refreshes the TTL", () => {
    expect(
      promptCacheTouchAt({ model: "claude-sonnet-4-6", usage: { cache_read_input_tokens: 5 }, streamStartAt: null, at: 20 }),
    ).toBe(20);
  });
  test("a write counts, by total or by bucket", () => {
    expect(promptCacheTouchAt({ model: "claude-sonnet-4-6", usage: { cache_creation_input_tokens: 7 }, streamStartAt: null, at: 20 })).toBe(20);
    expect(
      promptCacheTouchAt({
        model: "claude-sonnet-4-6",
        usage: { cache_creation: { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 3 } },
        streamStartAt: null,
        at: 20,
      }),
    ).toBe(20);
  });
  test("prefers the stream-start time over the terminal envelope's", () => {
    expect(promptCacheTouchAt({ model: "claude-sonnet-4-6", usage: usageWrite, streamStartAt: 10, at: 20 })).toBe(10);
  });
  test("no timestamp at all → null (never guessed from the clock)", () => {
    expect(promptCacheTouchAt({ model: "claude-sonnet-4-6", usage: usageWrite, streamStartAt: undefined, at: undefined })).toBeNull();
  });
});

describe("promptCacheMinutesLeft", () => {
  const at = 1_000_000_000_000;
  const fiveMin = PROMPT_CACHE_TTL_MS["5m"];
  const oneHour = PROMPT_CACHE_TTL_MS["1h"];

  test("rounds remaining time up to whole minutes", () => {
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at })).toBe(5);
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at + 61_000 })).toBe(4);
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at + 4 * 60_000 + 59_000 })).toBe(1);
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: oneHour, now: at + 30 * 60_000 })).toBe(30);
  });
  test("null once expired", () => {
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at + fiveMin })).toBeNull();
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at + fiveMin + 1 })).toBeNull();
  });
  test("null when activity or TTL is unknown", () => {
    expect(promptCacheMinutesLeft({ lastActivityAt: null, ttlMs: fiveMin, now: at })).toBeNull();
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: null, now: at })).toBeNull();
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: 0, now: at })).toBeNull();
  });
  test("a clock read from before the activity never exceeds the TTL", () => {
    expect(promptCacheMinutesLeft({ lastActivityAt: at, ttlMs: fiveMin, now: at - 10 * 60_000 })).toBe(5);
  });
});
