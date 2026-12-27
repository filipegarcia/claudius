import { describe, expect, test } from "vitest";
import { priceFor } from "@/lib/shared/cost-pricing";
import { priceForModel } from "@/lib/server/litellm-pricing";
import { advisorPairingRejected } from "@/lib/shared/advisor";
import bundled from "@/lib/server/litellm-prices.json";

/**
 * CC 2.1.354 — Claude Opus 5.6 (`claude-opus-5-6`, $4/$20 per Mtok) and
 * Claude Sonnet 5.6 (`claude-sonnet-5-6`, $2/$10) are the new default Opus
 * and Sonnet. They share the 5.5 list prices; the bundled engine has no new
 * pricing tier, so the cache rates are the 5.5 tiers'.
 */
describe("Opus 5.6 / Sonnet 5.6 pricing", () => {
  const row = (p: ReturnType<typeof priceFor>) => [p.input, p.output, p.cacheRead, p.cacheWrite5m, p.cacheWrite1h];

  test("the browser estimator prices Opus 5.6 at $4/$20, not Opus 5's $5/$25", () => {
    for (const id of ["claude-opus-5-6", "claude-opus-5-6[1m]", "us.anthropic.claude-opus-5-6", "claude-opus-5.6"]) {
      expect(row(priceFor(id))).toEqual([4, 20, 0.2, 5, 8]);
    }
    // Opus 5 keeps its own price.
    expect(priceFor("claude-opus-5").input).toBe(5);
  });

  test("the browser estimator prices Sonnet 5.6 on the $2/$10 tier with $0.10 cache reads", () => {
    for (const id of ["claude-sonnet-5-6", "global.anthropic.claude-sonnet-5-6", "claude-sonnet-5.6"]) {
      expect(row(priceFor(id))).toEqual([2, 10, 0.1, 2.5, 4]);
    }
    expect(priceFor("claude-sonnet-5").cacheRead).toBe(0.2);
  });

  test("the bundled LiteLLM table resolves both ids to their own entries", () => {
    const table = bundled as unknown as Parameters<typeof priceForModel>[1];
    const opus = priceForModel("claude-opus-5-6", table);
    expect(opus?.input_cost_per_token).toBe(0.000004);
    expect(opus?.output_cost_per_token).toBe(0.00002);
    expect(priceForModel("us.anthropic.claude-opus-5-6-v1:0", table)?.input_cost_per_token).toBe(0.000004);
    const sonnet = priceForModel("claude-sonnet-5-6", table);
    expect(sonnet?.input_cost_per_token).toBe(0.000002);
    expect(sonnet?.cache_read_input_token_cost).toBe(1e-7);
  });
});

describe("pinned Sonnet 5.6 probe row", () => {
  test("sits just ahead of Sonnet 5.5 and states the 1M window, not a price", async () => {
    const { PROBE_CANDIDATES } = await import("@/app/api/models/probe/route");
    const ids = PROBE_CANDIDATES.map((c) => c.value);
    expect(ids.indexOf("claude-sonnet-5-6")).toBe(ids.indexOf("claude-sonnet-5-5") - 1);
    const sonnet = PROBE_CANDIDATES.find((c) => c.value === "claude-sonnet-5-6")!;
    expect(sonnet.displayName).toBe("Sonnet 5.6");
    expect(sonnet.description).toMatch(/1M context/);
    expect(sonnet.description).not.toMatch(/\$/);
  });
});

describe("advisor pairing with 5.6 ids", () => {
  test("a 5.6 advisor is accepted wherever its 5.5 predecessor is", () => {
    for (const exec of ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-4-5", "claude-opus-4-8", "claude-fable-5"]) {
      expect(advisorPairingRejected(exec, "claude-opus-5-6")).toBe(false);
    }
    for (const exec of ["claude-sonnet-5-5", "claude-haiku-4-5", "claude-sonnet-5", "claude-opus-4-8", "claude-opus-4-6"]) {
      expect(advisorPairingRejected(exec, "claude-sonnet-5-6")).toBe(false);
    }
  });

  test("the Fable/Mythos 5.1+ executors still refuse them (they accept only each other)", () => {
    for (const exec of ["claude-fable-5-2", "claude-fable-5-1", "claude-mythos-5-2"]) {
      expect(advisorPairingRejected(exec, "claude-opus-5-6")).toBe(true);
      expect(advisorPairingRejected(exec, "claude-sonnet-5-6")).toBe(true);
    }
    // Sonnet 5.6 never advises an Opus 5.5 session, like Sonnet 5.5.
    expect(advisorPairingRejected("claude-opus-5-5", "claude-sonnet-5-6")).toBe(true);
  });

  test("a 5.6 executor flags nothing (its pairings aren't published)", () => {
    expect(advisorPairingRejected("claude-opus-5-6", "claude-sonnet-5")).toBe(false);
    expect(advisorPairingRejected("claude-sonnet-5-6", "claude-opus-4-8")).toBe(false);
  });

  test("known refusals still apply, including older ids outside the table", () => {
    expect(advisorPairingRejected("claude-opus-5-5", "claude-opus-4-8")).toBe(true);
    expect(advisorPairingRejected("claude-opus-4-7", "claude-opus-4-6")).toBe(true);
    expect(advisorPairingRejected("claude-opus-5-5", "claude-opus-4-5-20251101")).toBe(true);
    expect(advisorPairingRejected("claude-fable-5-2", "claude-opus-5-5")).toBe(true);
  });
});
