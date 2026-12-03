import { describe, expect, it } from "vitest";
import {
  createUploadTracker,
  heldVoiceSendStep,
  VOICE_CLOSE_DRAIN_TIMEOUT_MS,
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

  it("outlasts the upload drain bound, so a stalled chunk still leaves time for the final transcript", () => {
    expect(VOICE_CLOSE_DRAIN_TIMEOUT_MS).toBeLessThan(VOICE_SEND_TAIL_TIMEOUT_MS);
  });
});

describe("createUploadTracker", () => {
  function deferred() {
    let resolve!: () => void;
    let reject!: (e: unknown) => void;
    const promise = new Promise<void>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    return { promise, resolve, reject };
  }

  it("drains right away when nothing is in flight", async () => {
    const t = createUploadTracker();
    await expect(t.drain()).resolves.toBeUndefined();
  });

  it("waits for EVERY earlier upload, not just the last (tail) one", async () => {
    const t = createUploadTracker();
    const early = deferred();
    const tail = deferred();
    t.track(early.promise);
    t.track(tail.promise);
    let drained = false;
    const d = t.drain().then(() => {
      drained = true;
    });
    tail.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(drained).toBe(false);
    early.resolve();
    await d;
    expect(drained).toBe(true);
  });

  it("counts a failed upload as settled and forgets finished ones", async () => {
    const t = createUploadTracker();
    const bad = deferred();
    const tracked = t.track(bad.promise);
    expect(t.size).toBe(1);
    bad.reject(new Error("network"));
    await expect(tracked).rejects.toThrow("network");
    await t.drain();
    expect(t.size).toBe(0);
  });
});
