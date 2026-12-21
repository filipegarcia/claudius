import { describe, expect, test } from "vitest";
import { modelDeprecationDate, modelRetirementNotice } from "@/lib/shared/model-deprecations";

/**
 * CC 2.1.353 — "Added retirement warnings for Claude Opus 4.1, which retires
 * on Bedrock on January 8, 2027 and was retired on Vertex on September 14,
 * 2026; use `/model` to switch".
 */
describe("Opus 4.1 provider retirements (CC 2.1.353)", () => {
  const DEC_2026 = Date.parse("2026-12-18T12:00:00Z");
  const FEB_2027 = Date.parse("2027-02-01T00:00:00Z");

  test("Bedrock ids warn ahead of January 8th, 2027", () => {
    for (const id of [
      "us.anthropic.claude-opus-4-1-20250805-v1:0",
      "anthropic.claude-opus-4-1-20250805-v1:0",
      "global.anthropic.claude-opus-4-1-20250805-v1:0",
      "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-4-1-20250805-v1:0",
    ]) {
      const n = modelRetirementNotice(id, DEC_2026);
      expect(n, id).toMatchObject({ provider: "Bedrock", date: "January 8th, 2027", retired: false });
      expect(n!.message).toBe(
        "Claude Opus 4.1 retires on Bedrock on January 8th, 2027. Use /model to switch to a current model.",
      );
    }
  });

  test("Bedrock flips to past tense after the date", () => {
    const n = modelRetirementNotice("us.anthropic.claude-opus-4-1-20250805-v1:0", FEB_2027);
    expect(n?.retired).toBe(true);
    expect(n?.message).toMatch(/^Claude Opus 4\.1 was retired on Bedrock on January 8th, 2027\./);
  });

  test("Vertex ids read as already retired", () => {
    for (const id of ["claude-opus-4-1@20250805", "publishers/anthropic/models/claude-opus-4-1@20250805"]) {
      const n = modelRetirementNotice(id, DEC_2026);
      expect(n, id).toMatchObject({ provider: "Vertex", date: "September 14th, 2026", retired: true });
      expect(n!.message).toMatch(/^Claude Opus 4\.1 was retired on Vertex on September 14th, 2026\. Use \/model/);
    }
  });

  test("first-party and other Opus ids don't warn", () => {
    for (const id of [
      "claude-opus-4-1",
      "claude-opus-4-1-20250805",
      "us.anthropic.claude-opus-4-5-20251101-v1:0",
      "claude-opus-4-5@20251101",
      "us.anthropic.claude-opus-4-10-v1:0",
      "claude-opus-5-5",
    ]) {
      expect(modelRetirementNotice(id, DEC_2026), id).toBeNull();
    }
  });

  test("modelDeprecationDate includes the provider retirements", () => {
    expect(modelDeprecationDate("us.anthropic.claude-opus-4-1-20250805-v1:0")).toBe("January 8th, 2027");
    expect(modelDeprecationDate("claude-opus-4-1")).toBeNull();
  });

  test("verbatim-map entries keep their wording, in the right tense", () => {
    const past = modelRetirementNotice("claude-opus-4-0", DEC_2026);
    expect(past).toMatchObject({ date: "June 15th, 2026", retired: true });
    expect(past?.provider).toBeUndefined();
    expect(past?.message).toBe(
      "Model claude-opus-4-0 reached end-of-life on June 15th, 2026. Switch to a current model to avoid an automatic fallback.",
    );
    const future = modelRetirementNotice("claude-opus-4-0", Date.parse("2026-01-01T00:00:00Z"));
    expect(future?.message).toMatch(/reaches end-of-life on June 15th, 2026/);
  });
});
