import { describe, expect, test } from "vitest";
import { normalizeVoiceLanguage } from "@/lib/shared/voice-language";

/**
 * CC 2.1.334 parity — "Fixed voice dictation falling back to English when the
 * language is Norwegian Bokmål or Nynorsk".
 */
describe("normalizeVoiceLanguage", () => {
  test("Norwegian Bokmål and Nynorsk map to `no`", () => {
    expect(normalizeVoiceLanguage("nb")).toBe("no");
    expect(normalizeVoiceLanguage("nn")).toBe("no");
    expect(normalizeVoiceLanguage("nb-NO")).toBe("no");
    expect(normalizeVoiceLanguage("NN_no")).toBe("no");
    expect(normalizeVoiceLanguage("no")).toBe("no");
  });

  test("other languages pass through as their primary subtag", () => {
    expect(normalizeVoiceLanguage("en-US")).toBe("en");
    expect(normalizeVoiceLanguage("ja")).toBe("ja");
    expect(normalizeVoiceLanguage("pt-BR")).toBe("pt");
  });

  test("missing or blank falls back to English", () => {
    expect(normalizeVoiceLanguage(null)).toBe("en");
    expect(normalizeVoiceLanguage(undefined)).toBe("en");
    expect(normalizeVoiceLanguage("  ")).toBe("en");
  });
});
