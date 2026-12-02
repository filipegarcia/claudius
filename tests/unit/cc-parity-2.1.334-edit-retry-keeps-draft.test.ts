/**
 * CC 2.1.334 parity — "[VSCode] Fixed 'Edit prompt and retry' on a paused
 * response replacing the text in the message box."
 *
 * Edit & retry on a refusal pill injects the refused prompt with
 * `keepDraft: true`; `resolveInjectionMerge` decides whether the composer's
 * draft survives (append) or the composer is simply filled (replace).
 */

import { describe, expect, it } from "vitest";
import { appendToDraft, resolveInjectionMerge } from "@/lib/client/cleared-draft";

const RETRY = { text: "refused prompt", mode: "replace" as const, keepDraft: true };

describe("resolveInjectionMerge", () => {
  it("fills an empty composer (unchanged behaviour)", () => {
    expect(resolveInjectionMerge(RETRY, "", 0)).toBe("replace");
  });

  it("treats a whitespace-only draft with no images as empty", () => {
    expect(resolveInjectionMerge(RETRY, "  \n", 0)).toBe("replace");
  });

  it("keeps a text draft and appends the recalled prompt", () => {
    expect(resolveInjectionMerge(RETRY, "my draft", 0)).toBe("append");
  });

  it("keeps an images-only draft rather than dropping the images", () => {
    expect(resolveInjectionMerge(RETRY, "", 2)).toBe("append");
    expect(resolveInjectionMerge(RETRY, "   ", 1)).toBe("append");
  });

  it("leaves a draft that already is the recalled prompt alone (no duplicate)", () => {
    expect(resolveInjectionMerge(RETRY, "refused prompt", 0)).toBe("keep");
    expect(resolveInjectionMerge(RETRY, "refused prompt", 1)).toBe("keep");
  });

  it("a second Edit & retry after the prompt was appended doesn't stack another copy", () => {
    expect(resolveInjectionMerge(RETRY, "my draft\nrefused prompt", 0)).toBe("keep");
    // …but a draft that merely mentions the prompt mid-text still gets it appended.
    expect(resolveInjectionMerge(RETRY, "refused prompt was bad\nmy draft", 0)).toBe("append");
  });

  it("still replaces for injections without keepDraft (queued-message Edit lift)", () => {
    const lift = { text: "queued", recalled: true };
    expect(resolveInjectionMerge(lift, "my draft", 1)).toBe("replace");
    expect(resolveInjectionMerge({ text: "x", mode: "replace" }, "my draft", 0)).toBe("replace");
  });

  it("always appends for explicit append mode", () => {
    expect(resolveInjectionMerge({ text: "sel", mode: "append" }, "", 0)).toBe("append");
    expect(resolveInjectionMerge({ text: "sel", mode: "append" }, "draft", 0)).toBe("append");
  });
});

describe("appendToDraft", () => {
  it("returns the text alone when the draft is empty", () => {
    expect(appendToDraft("", "refused prompt")).toBe("refused prompt");
  });

  it("joins with one newline", () => {
    expect(appendToDraft("my draft", "refused prompt")).toBe("my draft\nrefused prompt");
  });

  it("adds no extra separator after a trailing newline", () => {
    expect(appendToDraft("my draft\n", "refused prompt")).toBe("my draft\nrefused prompt");
  });
});
