import { describe, expect, test } from "vitest";
import { promptCachingOff, promptCachingOffDetail } from "@/lib/shared/prompt-caching-env";
import { makeTempHome } from "./helpers/tmp-home";

/**
 * CC 2.1.354 — "[VSCode] Added a dismissible warning when
 * DISABLE_PROMPT_CACHING or a per-model variable such as
 * DISABLE_PROMPT_CACHING_OPUS turns prompt caching off". Claudius's /doctor
 * row only checked the global variable.
 */
describe("promptCachingOff", () => {
  test("null when nothing is set, or set to a falsy value", () => {
    expect(promptCachingOff({})).toBeNull();
    expect(promptCachingOff({ DISABLE_PROMPT_CACHING: "0", DISABLE_PROMPT_CACHING_OPUS: "false" })).toBeNull();
    expect(promptCachingOff({ DISABLE_PROMPT_CACHING_SONNET: "" })).toBeNull();
  });

  test("the global variable turns it off for every model", () => {
    const off = promptCachingOff({ DISABLE_PROMPT_CACHING: "1" });
    expect(off).toEqual({ all: true, families: [] });
    expect(promptCachingOffDetail(off!)).toBe(
      "DISABLE_PROMPT_CACHING is set — prompt caching is off for every model; caching off increases token cost and latency. Unset it to turn caching back on.",
    );
  });

  test("names one per-model variable", () => {
    const off = promptCachingOff({ DISABLE_PROMPT_CACHING_OPUS: "true" });
    expect(off).toEqual({ all: false, families: [{ key: "DISABLE_PROMPT_CACHING_OPUS", family: "Opus" }] });
    expect(promptCachingOffDetail(off!)).toBe(
      "DISABLE_PROMPT_CACHING_OPUS is set — prompt caching is off for Opus models; caching off increases token cost and latency. Unset it to turn caching back on.",
    );
  });

  test("names several, in family order", () => {
    const off = promptCachingOff({
      DISABLE_PROMPT_CACHING_MYTHOS: "yes",
      DISABLE_PROMPT_CACHING_HAIKU: "on",
      DISABLE_PROMPT_CACHING_FABLE: "1",
      DISABLE_PROMPT_CACHING_SONNET: "TRUE",
    });
    expect(off?.families.map((f) => f.family)).toEqual(["Sonnet", "Haiku", "Fable", "Mythos"]);
    expect(promptCachingOffDetail(off!)).toContain(
      "DISABLE_PROMPT_CACHING_SONNET, DISABLE_PROMPT_CACHING_HAIKU, DISABLE_PROMPT_CACHING_FABLE and DISABLE_PROMPT_CACHING_MYTHOS are set — prompt caching is off for Sonnet, Haiku, Fable and Mythos models",
    );
    expect(promptCachingOffDetail(off!)).toContain("Unset them");
  });

  test("global plus per-model mentions both", () => {
    const off = promptCachingOff({ DISABLE_PROMPT_CACHING: "1", DISABLE_PROMPT_CACHING_OPUS: "1" });
    expect(promptCachingOffDetail(off!)).toMatch(
      /^DISABLE_PROMPT_CACHING is set \(DISABLE_PROMPT_CACHING_OPUS also set\) — prompt caching is off for every model/,
    );
  });
});

describe("GET /api/doctor — per-model prompt-caching row", () => {
  test("warns for DISABLE_PROMPT_CACHING_HAIKU alone", async () => {
    const prev = { all: process.env.DISABLE_PROMPT_CACHING, haiku: process.env.DISABLE_PROMPT_CACHING_HAIKU };
    delete process.env.DISABLE_PROMPT_CACHING;
    process.env.DISABLE_PROMPT_CACHING_HAIKU = "1";
    const tmp = makeTempHome();
    try {
      const { GET } = await import("@/app/api/doctor/route");
      const body = (await (await GET()).json()) as { checks: Array<{ id: string; status: string; detail?: string }> };
      const row = body.checks.find((c) => c.id === "prompt-caching");
      expect(row?.status).toBe("warn");
      expect(row?.detail).toContain("DISABLE_PROMPT_CACHING_HAIKU is set — prompt caching is off for Haiku models");
    } finally {
      tmp.restore();
      if (prev.all === undefined) delete process.env.DISABLE_PROMPT_CACHING;
      else process.env.DISABLE_PROMPT_CACHING = prev.all;
      if (prev.haiku === undefined) delete process.env.DISABLE_PROMPT_CACHING_HAIKU;
      else process.env.DISABLE_PROMPT_CACHING_HAIKU = prev.haiku;
    }
  }, 30_000);
});
