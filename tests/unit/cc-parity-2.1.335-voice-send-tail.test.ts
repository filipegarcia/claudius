import { describe, expect, it } from "vitest";
import {
  heldVoiceSendStep,
  voiceSendAction,
  VOICE_SEND_TAIL_TIMEOUT_MS,
} from "@/lib/client/voice-send-tail";

describe("voiceSendAction", () => {
  it("sends right away when not dictating", () => {
    expect(voiceSendAction({ listening: false, pending: null })).toBe("send");
  });

  it("holds the send while dictating so the tail can land", () => {
    expect(voiceSendAction({ listening: true, pending: null })).toBe("defer");
  });

  it("ignores a second Send while one is held (no double-send)", () => {
    expect(voiceSendAction({ listening: true, pending: { sessionId: "a" } })).toBe("ignore");
    expect(voiceSendAction({ listening: false, pending: { sessionId: "a" } })).toBe("ignore");
  });
});

describe("heldVoiceSendStep", () => {
  it("waits while nothing is held or dictation is still finishing", () => {
    expect(heldVoiceSendStep({ pending: null, listening: false, sessionId: "a" })).toBe("wait");
    expect(heldVoiceSendStep({ pending: { sessionId: "a" }, listening: true, sessionId: "a" })).toBe("wait");
  });

  it("dispatches once dictation has ended in the same session", () => {
    expect(heldVoiceSendStep({ pending: { sessionId: "a" }, listening: false, sessionId: "a" })).toBe("dispatch");
    expect(heldVoiceSendStep({ pending: { sessionId: null }, listening: false, sessionId: null })).toBe("dispatch");
  });

  it("drops the held send if the composer switched sessions meanwhile", () => {
    expect(heldVoiceSendStep({ pending: { sessionId: "a" }, listening: false, sessionId: "b" })).toBe("drop");
  });

  it("drops right away on a session switch even while dictation is still finishing", () => {
    expect(heldVoiceSendStep({ pending: { sessionId: "a" }, listening: true, sessionId: "b" })).toBe("drop");
  });
});

describe("VOICE_SEND_TAIL_TIMEOUT_MS", () => {
  it("is a short fallback so Send never hangs", () => {
    expect(VOICE_SEND_TAIL_TIMEOUT_MS).toBeGreaterThan(1000);
    expect(VOICE_SEND_TAIL_TIMEOUT_MS).toBeLessThanOrEqual(3000);
  });
});
