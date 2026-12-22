import { describe, expect, test } from "vitest";
import { readSearchFound, searchFoundLabel, searchStoppedNote } from "@/lib/shared/search-found";

/**
 * SDK 0.3.354 — `GrepOutput` / `GlobOutput.stoppedByMessage`: set along with
 * `timedOut` when a new message stopped the search.
 */
describe("stoppedByMessage", () => {
  test("is read from a Grep output that was stopped by a message", () => {
    const f = readSearchFound({
      mode: "files_with_matches",
      numFiles: 2,
      filenames: ["a.ts", "b.ts"],
      timedOut: true,
      stoppedByMessage: true,
    });
    expect(f).toEqual({
      mode: "files_with_matches",
      numFiles: 2,
      filenames: ["a.ts", "b.ts"],
      timedOut: true,
      stoppedByMessage: true,
    });
    expect(searchStoppedNote(f!)).toBe("stopped by new message");
    // Still a floor, like any timed-out search.
    expect(searchFoundLabel("Grep", f!)).toBe("2+ files");
  });

  test("is read from a Glob output", () => {
    const f = readSearchFound({ numFiles: 1, filenames: ["x"], timedOut: true, stoppedByMessage: true });
    expect(f?.stoppedByMessage).toBe(true);
    expect(searchFoundLabel("Glob", f!)).toBe("1+ files");
  });

  test("a plain timeout has no stopped note", () => {
    const f = readSearchFound({ numFiles: 3, filenames: [], timedOut: true });
    expect(f?.stoppedByMessage).toBeUndefined();
    expect(searchStoppedNote(f!)).toBeNull();
  });

  test("is ignored without timedOut, and when not literally true", () => {
    expect(readSearchFound({ numFiles: 0, filenames: [], stoppedByMessage: true })?.stoppedByMessage).toBeUndefined();
    expect(
      readSearchFound({ numFiles: 0, filenames: [], timedOut: true, stoppedByMessage: "yes" })?.stoppedByMessage,
    ).toBeUndefined();
  });
});

/**
 * SDK 0.3.354 — Opus 5.6 is the new default Opus on Google Cloud's Agent
 * Platform; the picker's pinned-model list gets a row so `/model
 * claude-opus-5-6` resolves.
 */
describe("pinned Opus 5.6", () => {
  // CC 2.1.354 published Opus 5.6's 1M context (the SDK alone didn't), so the
  // row now states it like the Opus 5.5 row; it still makes no price claim.
  test("is in the probe candidates, next to Opus 5.5, with no price claim", async () => {
    const { PROBE_CANDIDATES } = await import("@/app/api/models/probe/route");
    const ids = PROBE_CANDIDATES.map((c) => c.value);
    expect(ids).toContain("claude-opus-5-6");
    expect(ids.indexOf("claude-opus-5-6")).toBeLessThan(ids.indexOf("claude-opus-5-5"));
    const row = PROBE_CANDIDATES.find((c) => c.value === "claude-opus-5-6")!;
    expect(row.displayName).toBe("Opus 5.6");
    expect(row.description).not.toMatch(/\$/);
    expect(row.description).toMatch(/1M context/);
  });
});
