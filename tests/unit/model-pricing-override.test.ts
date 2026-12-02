import { describe, expect, test } from "vitest";
import {
  applyModelPricing,
  costFromOverrideRate,
  hasModelPricingOverride,
  matchModelPricingRate,
} from "@/lib/server/model-pricing-override";

/**
 * Pure-function coverage for the `modelPricing` setting (Claude Code
 * 2.1.243 — "an organization's contracted per-model rates and discount
 * multiplier are used for /cost... instead of list price").
 */

describe("matchModelPricingRate", () => {
  test("exact key wins over a looser family match", () => {
    const rates = {
      opus: { input: 10 },
      "claude-opus-4-8": { input: 9 },
    };
    expect(matchModelPricingRate("claude-opus-4-8", rates)?.input).toBe(9);
  });

  test("falls back to a case-insensitive substring match", () => {
    const rates = { opus: { input: 10 } };
    expect(matchModelPricingRate("claude-OPUS-4-8", rates)?.input).toBe(10);
  });

  test("returns undefined when nothing matches", () => {
    expect(matchModelPricingRate("claude-sonnet-5", { opus: { input: 10 } })).toBeUndefined();
    expect(matchModelPricingRate("claude-sonnet-5", undefined)).toBeUndefined();
  });
});

describe("costFromOverrideRate", () => {
  test("computes $/MT rates against token counts", () => {
    const usd = costFromOverrideRate(
      { input: 3, output: 15, cacheRead: 0.3, cacheWrite5m: 3.75 },
      { input: 1_000_000, output: 1_000_000, cacheRead: 1_000_000, cacheWrite: 1_000_000 },
    );
    expect(usd).toBeCloseTo(3 + 15 + 0.3 + 3.75, 10);
  });

  test("prices the 1h cache-write slice at cacheWrite1h (CC 2.1.300)", () => {
    const usd = costFromOverrideRate(
      { cacheWrite5m: 3.75, cacheWrite1h: 6 },
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000, cacheWrite1h: 400_000 },
    );
    expect(usd).toBeCloseTo(0.6 * 3.75 + 0.4 * 6, 10);
  });

  test("falls back to cacheWrite5m for 1h writes when no 1h rate is set", () => {
    const usd = costFromOverrideRate(
      { cacheWrite5m: 3.75 },
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000, cacheWrite1h: 1_000_000 },
    );
    expect(usd).toBeCloseTo(3.75, 10);
  });

  test("an SDK `overrides` single cacheWrite prices both lifetimes (no 1h doubling)", () => {
    const usd = applyModelPricing(
      99,
      "claude-opus-4-8",
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000, cacheWrite1h: 1_000_000 },
      { overrides: { "claude-opus-4-8": { input: 4, output: 20, cacheRead: 0.4, cacheWrite: 5 } } },
    );
    expect(usd).toBeCloseTo(5, 10);
  });

  test("SDK 0.3.334: separate cacheWrite5m / cacheWrite1h rates price each lifetime", () => {
    const usd = applyModelPricing(
      99,
      "claude-opus-4-8",
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000, cacheWrite1h: 400_000 },
      {
        overrides: {
          "claude-opus-4-8": { input: 4, output: 20, cacheRead: 0.4, cacheWrite5m: 5, cacheWrite1h: 8 },
        },
      },
    );
    // 600k 5m tokens @ $5/MT + 400k 1h tokens @ $8/MT = 3 + 3.2
    expect(usd).toBeCloseTo(6.2, 10);
  });

  test("SDK 0.3.334: legacy cacheWrite fills whichever of 5m / 1h is unset", () => {
    const usd = applyModelPricing(
      99,
      "m",
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000, cacheWrite1h: 500_000 },
      { overrides: { m: { input: 0, output: 0, cacheRead: 0, cacheWrite: 4, cacheWrite1h: 10 } } },
    );
    // 500k 5m @ legacy $4 + 500k 1h @ explicit $10
    expect(usd).toBeCloseTo(7, 10);
  });

  test("treats missing rate fields as zero", () => {
    const usd = costFromOverrideRate(
      { input: 3 },
      { input: 1_000_000, output: 1_000_000, cacheRead: 0, cacheWrite: 0 },
    );
    expect(usd).toBeCloseTo(3, 10);
  });
});

describe("applyModelPricing", () => {
  const tokens = { input: 1_000_000, output: 0, cacheRead: 0, cacheWrite: 0 };

  test("returns the base cost unchanged when no setting is configured", () => {
    expect(applyModelPricing(1.23, "claude-opus-4-8", tokens, undefined)).toBe(1.23);
  });

  test("a matched per-model rate REPLACES the base cost (list price or authoritative JSONL cost)", () => {
    const usd = applyModelPricing(1.23 /* would-be list price */, "claude-opus-4-8", tokens, {
      rates: { opus: { input: 9 } },
    });
    expect(usd).toBeCloseTo(9, 10); // 1M input tokens @ $9/MT, not 1.23
  });

  test("an unmatched model keeps the base cost, but the discount multiplier still applies", () => {
    const usd = applyModelPricing(10, "claude-haiku-4-5", tokens, {
      rates: { opus: { input: 9 } },
      discountMultiplier: 0.9,
    });
    expect(usd).toBeCloseTo(9, 10); // 10 * 0.9, no rate match
  });

  test("discount multiplier applies on top of a matched rate", () => {
    const usd = applyModelPricing(1.23, "claude-opus-4-8", tokens, {
      rates: { opus: { input: 10 } },
      discountMultiplier: 0.5,
    });
    expect(usd).toBeCloseTo(5, 10); // 10 * 0.5
  });

  test("ignores a non-positive or non-finite discount multiplier", () => {
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: 0 })).toBe(10);
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: -1 })).toBe(10);
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: Infinity })).toBe(10);
  });

  // Claude Code 2.1.271 — "Added support for a multiplier above 1, up to 10...
  // for marked-up internal chargeback rates."
  test("a markup multiplier above 1 scales cost up", () => {
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: 2 })).toBe(20);
  });

  test("clamps a multiplier above 10 to 10", () => {
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: 25 })).toBe(100);
  });

  test("a multiplier of exactly 10 is not clamped away", () => {
    expect(applyModelPricing(10, "x", tokens, { discountMultiplier: 10 })).toBe(100);
  });
});

describe("hasModelPricingOverride", () => {
  test("false for undefined/empty settings", () => {
    expect(hasModelPricingOverride(undefined)).toBe(false);
    expect(hasModelPricingOverride({})).toBe(false);
    expect(hasModelPricingOverride({ rates: {} })).toBe(false);
  });

  test("true when a rate or a positive discount is configured", () => {
    expect(hasModelPricingOverride({ rates: { opus: { input: 1 } } })).toBe(true);
    expect(hasModelPricingOverride({ discountMultiplier: 0.9 })).toBe(true);
    expect(hasModelPricingOverride({ discountMultiplier: 0 })).toBe(false);
  });
});

// CC 2.1.271 (E7) — the real SDK keys `multiplier` + `overrides{input,output,
// cacheRead,cacheWrite}` are honored (and win over the legacy keys).
describe("SDK modelPricing keys (E7)", () => {
  const tokens = { input: 1_000_000, output: 0, cacheRead: 0, cacheWrite: 0 };

  test("`overrides` is applied like legacy `rates`", () => {
    const usd = applyModelPricing(1.23, "claude-opus-4-8", tokens, {
      overrides: { opus: { input: 9, output: 0, cacheRead: 0, cacheWrite: 0 } },
    });
    expect(usd).toBeCloseTo(9, 10);
  });

  test("`multiplier` scales cost (and is clamped at 10)", () => {
    expect(applyModelPricing(10, "x", tokens, { multiplier: 2 })).toBe(20);
    expect(applyModelPricing(10, "x", tokens, { multiplier: 25 })).toBe(100);
  });

  test("`cacheWrite` prices the single cacheWrite bucket", () => {
    const usd = applyModelPricing(
      0,
      "opus",
      { input: 0, output: 0, cacheRead: 0, cacheWrite: 1_000_000 },
      { overrides: { opus: { input: 0, output: 0, cacheRead: 0, cacheWrite: 7 } } },
    );
    expect(usd).toBeCloseTo(7, 10);
  });

  test("new keys win over legacy keys when both present", () => {
    expect(applyModelPricing(10, "x", tokens, { multiplier: 2, discountMultiplier: 5 })).toBe(20);
  });

  test("hasModelPricingOverride recognises the new keys", () => {
    expect(hasModelPricingOverride({ multiplier: 1.2 })).toBe(true);
    expect(
      hasModelPricingOverride({ overrides: { opus: { input: 1, output: 1, cacheRead: 1, cacheWrite: 1 } } }),
    ).toBe(true);
  });
});
