import { describe, expect, test } from "vitest";
import { SEARCH_FOUND_MAX_FILES, readSearchFound, searchFoundLabel } from "@/lib/shared/search-found";

/**
 * CC 2.1.336 — "[VSCode] Improved Grep and Glob rows: found files open as
 * links under the row, and counts say what they count". Read from the
 * structured `GlobOutput` / `GrepOutput`.
 */
describe("readSearchFound", () => {
  test("reads a Glob output", () => {
    expect(
      readSearchFound({ durationMs: 4, numFiles: 2, filenames: ["/r/a.ts", "/r/b.ts"], truncated: false }),
    ).toEqual({ numFiles: 2, filenames: ["/r/a.ts", "/r/b.ts"] });
  });
  test("reads a Grep output with its mode and counts", () => {
    expect(
      readSearchFound({ mode: "count", numFiles: 3, filenames: [], numMatches: 15, timedOut: true }),
    ).toEqual({ mode: "count", numFiles: 3, filenames: [], numMatches: 15, timedOut: true });
    expect(
      readSearchFound({ mode: "files_with_matches", numFiles: 2, filenames: ["a", "b"], totalFiles: 9 }),
    ).toEqual({ mode: "files_with_matches", numFiles: 2, filenames: ["a", "b"], totalFiles: 9 });
  });
  test("other tool outputs and junk are ignored", () => {
    expect(readSearchFound({ type: "text", file: { filePath: "/x" } })).toBeUndefined();
    expect(readSearchFound({ filenames: "a", numFiles: 1 })).toBeUndefined();
    expect(readSearchFound({ filenames: [], numFiles: -1 })).toBeUndefined();
    expect(readSearchFound(null)).toBeUndefined();
    expect(readSearchFound("Found 2 files")).toBeUndefined();
  });
  test("keeps at least Grep's default 250 paths", () => {
    expect(SEARCH_FOUND_MAX_FILES).toBeGreaterThanOrEqual(250);
  });
  test("drops non-string paths and caps the list", () => {
    const many = Array.from({ length: 900 }, (_, i) => `f${i}`);
    const f = readSearchFound({ numFiles: 900, filenames: [...many, 7, null, ""] });
    expect(f?.filenames.length).toBe(SEARCH_FOUND_MAX_FILES);
    expect(f?.numFiles).toBe(900);
  });
});

describe("searchFoundLabel", () => {
  const base = { filenames: [] as string[] };
  test("Glob counts files, and says when the list was cut", () => {
    expect(searchFoundLabel("Glob", { ...base, numFiles: 1 })).toBe("1 file");
    expect(searchFoundLabel("Glob", { ...base, numFiles: 12 })).toBe("12 files");
    expect(searchFoundLabel("Glob", { ...base, numFiles: 100, totalMatches: 340, truncated: true })).toBe(
      "100 of 340 files",
    );
    expect(
      searchFoundLabel("Glob", { ...base, numFiles: 100, totalMatches: 340, truncated: true, countIsComplete: false }),
    ).toBe("100 of 340+ files");
    expect(searchFoundLabel("Glob", { ...base, numFiles: 100, truncated: true })).toBe("100+ files");
    expect(searchFoundLabel("Glob", { ...base, numFiles: 0 })).toBe("No files found");
  });
  test("Grep words the count by mode", () => {
    expect(searchFoundLabel("Grep", { ...base, numFiles: 4 })).toBe("4 files");
    expect(searchFoundLabel("Grep", { ...base, mode: "files_with_matches", numFiles: 1 })).toBe("1 file");
    expect(searchFoundLabel("Grep", { ...base, numFiles: 250, totalFiles: 900 })).toBe("250 of 900 files");
    expect(searchFoundLabel("Grep", { ...base, mode: "content", numFiles: 0, numLines: 8 })).toBe("8 lines");
    expect(searchFoundLabel("Grep", { ...base, mode: "content", numFiles: 0, numLines: 1 })).toBe("1 line");
    expect(
      searchFoundLabel("Grep", { ...base, mode: "content", numFiles: 0, numLines: 250, totalLines: 1204 }),
    ).toBe("250 of 1204 lines");
    expect(searchFoundLabel("Grep", { ...base, mode: "count", numFiles: 3, numMatches: 15 })).toBe(
      "15 matches in 3 files",
    );
    expect(searchFoundLabel("Grep", { ...base, mode: "count", numFiles: 1, numMatches: 1 })).toBe(
      "1 match in 1 file",
    );
    expect(searchFoundLabel("Grep", { ...base, numFiles: 0 })).toBe("No files found");
    expect(searchFoundLabel("Grep", { ...base, mode: "content", numFiles: 0, numLines: 0 })).toBe("No matches");
  });
  test("a timed-out search is a floor", () => {
    expect(searchFoundLabel("Grep", { ...base, numFiles: 5, timedOut: true })).toBe("5+ files");
    expect(searchFoundLabel("Glob", { ...base, numFiles: 1, timedOut: true })).toBe("1+ files");
  });
  test("other tools get no label", () => {
    expect(searchFoundLabel("Read", { ...base, numFiles: 1 })).toBeNull();
  });
});
