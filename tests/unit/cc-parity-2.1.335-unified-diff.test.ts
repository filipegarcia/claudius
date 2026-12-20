import { describe, expect, test } from "vitest";
import { countDiffLines, parseUnifiedDiff, type DiffRow } from "@/lib/shared/unified-diff";
import {
  addedLineNumbers,
  buildLineMap,
  removedByNewLine,
  removedLineNumbers,
} from "@/components/git/FileEditor";

/**
 * CC 2.1.335 parity — "Fixed `/diff` leaving out blank lines and showing
 * wrong line numbers when git's `diff.suppressBlankEmpty` is on" and "Fixed
 * added and removed line counts … leaving out changed lines that begin with
 * `++` or `--`".
 *
 * Every fixture below is verbatim `git diff --no-color` output captured from
 * a scratch repo (trailing newline included, so `split("\n")` leaves the
 * usual empty last element). The `numstat` values are what
 * `git diff --numstat` printed for the same change.
 */

// `git -c diff.suppressBlankEmpty=true diff -- q.sql` — the blank context
// line (old 3 / new 2) is printed as "" instead of " ", and the content
// lines `-- old sql comment` / `++ plus line` (removed) and `++ new plus` /
// `-- new sql comment` (added) print as `---…` / `-++…` / `+++…` / `+--…`.
const SQL_SUPPRESS = [
  "diff --git a/q.sql b/q.sql",
  "index 2585a9b..c041cec 100644",
  "--- a/q.sql",
  "+++ b/q.sql",
  "@@ -1,6 +1,6 @@",
  " select 1;",
  "--- old sql comment",
  "",
  " select 2;",
  "-++ plus line",
  "+++ new plus",
  "+-- new sql comment",
  " keep",
  "",
].join("\n");

// Same change with the default config — the blank context line is " ".
const SQL_DEFAULT = SQL_SUPPRESS.replace("--- old sql comment\n\n", "--- old sql comment\n \n");

const MULTI_HUNK = [
  "diff --git a/multi.txt b/multi.txt",
  "index e8823e1..464930f 100644",
  "--- a/multi.txt",
  "+++ b/multi.txt",
  "@@ -1,6 +1,6 @@",
  " 1",
  " 2",
  "-3",
  "+three",
  " 4",
  " 5",
  " 6",
  "@@ -22,7 +22,7 @@",
  " 22",
  " 23",
  " 24",
  "-25",
  "+twenty-five",
  " 26",
  " 27",
  " 28",
  "",
].join("\n");

const NO_NEWLINE = [
  "diff --git a/nonl.txt b/nonl.txt",
  "index 0a207c0..817f660 100644",
  "--- a/nonl.txt",
  "+++ b/nonl.txt",
  "@@ -1,2 +1,2 @@",
  " a",
  "-b",
  "\\ No newline at end of file",
  "+c",
  "\\ No newline at end of file",
  "",
].join("\n");

// `git -c diff.suppressBlankEmpty=true diff -- new.txt` (intent-to-add) —
// added lines are never suppressed, so the blank added line is "+".
const NEW_FILE = [
  "diff --git a/new.txt b/new.txt",
  "new file mode 100644",
  "index 0000000..81113b0",
  "--- /dev/null",
  "+++ b/new.txt",
  "@@ -0,0 +1,3 @@",
  "+new 1",
  "+",
  "+new 3",
  "",
].join("\n");

const DELETED_FILE = [
  "diff --git a/del.txt b/del.txt",
  "deleted file mode 100644",
  "index a85183a..0000000",
  "--- a/del.txt",
  "+++ /dev/null",
  "@@ -1,2 +0,0 @@",
  "-gone 1",
  "-gone 2",
  "",
].join("\n");

const BINARY = [
  "diff --git a/bin.dat b/bin.dat",
  "index 8352675..cfaefd9 100644",
  "Binary files a/bin.dat and b/bin.dat differ",
  "",
].join("\n");

// `git diff -U0` — single-line hunks omit the counts (`@@ -3 +3 @@`), and
// the second file's header carries function context text after the `@@`.
const OMITTED_COUNTS = [
  "diff --git a/multi.txt b/multi.txt",
  "index e8823e1..464930f 100644",
  "--- a/multi.txt",
  "+++ b/multi.txt",
  "@@ -3 +3 @@",
  "-3",
  "+three",
  "@@ -25 +25 @@",
  "-25",
  "+twenty-five",
  "diff --git a/nonl.txt b/nonl.txt",
  "index 0a207c0..817f660 100644",
  "--- a/nonl.txt",
  "+++ b/nonl.txt",
  "@@ -2 +2 @@ a",
  "-b",
  "\\ No newline at end of file",
  "+c",
  "\\ No newline at end of file",
  "",
].join("\n");

// suppressBlankEmpty with the blank context line as the LAST hunk line —
// the real "" row is followed by the split artifact "", which must not
// become a second blank row.
const TRAILING_BLANK = [
  "diff --git a/tail.txt b/tail.txt",
  "index bfdaa0f..0072c0b 100644",
  "--- a/tail.txt",
  "+++ b/tail.txt",
  "@@ -1,3 +1,3 @@",
  "-a",
  "+A",
  " b",
  "",
  "",
].join("\n");

/** Compact a row list to the body rows (no meta/hunk) for assertions. */
function body(rows: DiffRow[]) {
  return rows.flatMap((r) => {
    switch (r.kind) {
      case "context":
        return [["ctx", r.oldLine, r.newLine, r.text]];
      case "add":
        return [["add", null, r.newLine, r.text]];
      case "del":
        return [["del", r.oldLine, null, r.text]];
      default:
        return [];
    }
  });
}

describe("parseUnifiedDiff (CC 2.1.335 parity)", () => {
  test("keeps a suppressBlankEmpty blank context line and numbers later rows correctly", () => {
    expect(body(parseUnifiedDiff(SQL_SUPPRESS))).toEqual([
      ["ctx", 1, 1, "select 1;"],
      ["del", 2, null, "-- old sql comment"],
      ["ctx", 3, 2, ""],
      ["ctx", 4, 3, "select 2;"],
      ["del", 5, null, "++ plus line"],
      ["add", null, 4, "++ new plus"],
      ["add", null, 5, "-- new sql comment"],
      ["ctx", 6, 6, "keep"],
    ]);
  });

  test("suppressBlankEmpty on and off parse to the same rows", () => {
    expect(body(parseUnifiedDiff(SQL_SUPPRESS))).toEqual(body(parseUnifiedDiff(SQL_DEFAULT)));
  });

  test("only the real file headers are meta; `---`/`+++` content inside the hunk is not", () => {
    const meta = parseUnifiedDiff(SQL_SUPPRESS).filter((r) => r.kind === "meta");
    expect(meta.map((r) => r.text)).toEqual([
      "diff --git a/q.sql b/q.sql",
      "index 2585a9b..c041cec 100644",
      "--- a/q.sql",
      "+++ b/q.sql",
    ]);
  });

  test("hunk rows carry the parsed header counts", () => {
    const hunks = parseUnifiedDiff(MULTI_HUNK).filter((r) => r.kind === "hunk");
    expect(hunks).toEqual([
      { kind: "hunk", text: "@@ -1,6 +1,6 @@", oldStart: 1, oldCount: 6, newStart: 1, newCount: 6 },
      { kind: "hunk", text: "@@ -22,7 +22,7 @@", oldStart: 22, oldCount: 7, newStart: 22, newCount: 7 },
    ]);
  });

  test("multiple hunks re-anchor line numbers", () => {
    expect(body(parseUnifiedDiff(MULTI_HUNK)).filter((r) => r[0] !== "ctx")).toEqual([
      ["del", 3, null, "3"],
      ["add", null, 3, "three"],
      ["del", 25, null, "25"],
      ["add", null, 25, "twenty-five"],
    ]);
  });

  test("`\\ No newline at end of file` is meta and consumes no count", () => {
    const rows = parseUnifiedDiff(NO_NEWLINE);
    expect(body(rows)).toEqual([
      ["ctx", 1, 1, "a"],
      ["del", 2, null, "b"],
      ["add", null, 2, "c"],
    ]);
    expect(rows.filter((r) => r.kind === "meta" && r.text.startsWith("\\"))).toHaveLength(2);
  });

  test("new file: every body line is an add, including a blank one", () => {
    expect(body(parseUnifiedDiff(NEW_FILE))).toEqual([
      ["add", null, 1, "new 1"],
      ["add", null, 2, ""],
      ["add", null, 3, "new 3"],
    ]);
  });

  test("deleted file: every body line is a del", () => {
    expect(body(parseUnifiedDiff(DELETED_FILE))).toEqual([
      ["del", 1, null, "gone 1"],
      ["del", 2, null, "gone 2"],
    ]);
  });

  test("binary stanza is all meta", () => {
    const rows = parseUnifiedDiff(BINARY);
    expect(rows.every((r) => r.kind === "meta")).toBe(true);
    expect(rows).toHaveLength(3);
  });

  test("omitted hunk counts default to 1 (and header context text is tolerated)", () => {
    const rows = parseUnifiedDiff(OMITTED_COUNTS);
    const hunks = rows.filter((r) => r.kind === "hunk");
    expect(hunks.map((h) => (h.kind === "hunk" ? [h.oldStart, h.oldCount, h.newStart, h.newCount] : []))).toEqual([
      [3, 1, 3, 1],
      [25, 1, 25, 1],
      [2, 1, 2, 1],
    ]);
    expect(body(rows)).toEqual([
      ["del", 3, null, "3"],
      ["add", null, 3, "three"],
      ["del", 25, null, "25"],
      ["add", null, 25, "twenty-five"],
      ["del", 2, null, "b"],
      ["add", null, 2, "c"],
    ]);
    // The second file's headers are meta, not content of the previous hunk.
    expect(rows.filter((r) => r.kind === "meta").map((r) => r.text)).toContain("--- a/nonl.txt");
  });

  test("a trailing blank context line is one row; the split artifact is not a row", () => {
    const rows = parseUnifiedDiff(TRAILING_BLANK);
    expect(body(rows)).toEqual([
      ["del", 1, null, "a"],
      ["add", null, 1, "A"],
      ["ctx", 2, 2, "b"],
      ["ctx", 3, 3, ""],
    ]);
    expect(rows[rows.length - 1]).toEqual({ kind: "context", text: "", oldLine: 3, newLine: 3 });
  });

  test("combined (`diff --cc`) hunks of a merge are parsed against the first parent and the result", () => {
    // Real `git diff-files -p` output for an unmerged path (both sides edited line 2).
    const cc = [
      "diff --cc f",
      "index af70335,f794161..0000000",
      "--- a/f",
      "+++ b/f",
      "@@@ -1,3 -1,3 +1,7 @@@",
      "  a",
      "++<<<<<<< HEAD",
      " +MAIN",
      "++=======",
      "+ SIDE",
      "++>>>>>>> side",
      "  c",
      "",
    ].join("\n");
    const rows = parseUnifiedDiff(cc);
    expect(rows.filter((r) => r.kind === "add").map((r) => (r.kind === "add" ? r.newLine : 0))).toEqual([2, 3, 4, 5, 6]);
    expect(rows.find((r) => r.kind === "add" && r.text === "MAIN")).toBeTruthy();
    expect(rows[rows.length - 1]).toEqual({ kind: "context", text: "c", oldLine: 3, newLine: 7 });
    expect(countDiffLines(cc)).toEqual({ added: 5, removed: 0 });
  });

  test("combined hunk lines dropped from a parent become del rows", () => {
    const cc = [
      "diff --cc f.txt",
      "index 1,2..3",
      "--- a/f.txt",
      "+++ b/f.txt",
      "@@@ -1,1 -1,1 +1,1 @@@",
      "- ours",
      " -theirs",
      "++merged",
      "",
    ].join("\n");
    const rows = parseUnifiedDiff(cc);
    expect(rows.map((r) => r.kind)).toEqual(["meta", "meta", "meta", "meta", "hunk", "del", "del", "add"]);
    expect(rows[5]).toEqual({ kind: "del", text: "ours", oldLine: 1 });
    expect(rows[7]).toEqual({ kind: "add", text: "merged", newLine: 1 });
  });

  test("empty input yields no rows", () => {
    expect(parseUnifiedDiff("")).toEqual([]);
  });
});

describe("added/removed counts match `git diff --numstat`", () => {
  const cases: Array<[string, string, number, number]> = [
    ["q.sql (suppressBlankEmpty)", SQL_SUPPRESS, 2, 2],
    ["q.sql (default)", SQL_DEFAULT, 2, 2],
    ["multi.txt", MULTI_HUNK, 2, 2],
    ["nonl.txt", NO_NEWLINE, 1, 1],
    ["new.txt", NEW_FILE, 3, 0],
    ["del.txt", DELETED_FILE, 0, 2],
    ["tail.txt", TRAILING_BLANK, 1, 1],
    ["binary", BINARY, 0, 0],
  ];
  test.each(cases)("%s", (_name, diff, added, removed) => {
    expect(countDiffLines(diff)).toEqual({ added, removed });
    expect(addedLineNumbers(diff).size).toBe(added);
    expect(removedLineNumbers(diff).size).toBe(removed);
  });
});

describe("FileEditor helpers on the 2.1.335 fixtures", () => {
  test("addedLineNumbers / removedLineNumbers include `++`/`--` lines at the right positions", () => {
    expect(addedLineNumbers(SQL_SUPPRESS)).toEqual(new Set([4, 5]));
    expect(removedLineNumbers(SQL_SUPPRESS)).toEqual(new Set([2, 5]));
  });

  test("removedByNewLine attributes the `++ plus line` removal to both added lines", () => {
    const m = removedByNewLine(SQL_SUPPRESS);
    expect(m.get(4)).toEqual(["++ plus line"]);
    expect(m.get(5)).toEqual(["++ plus line"]);
    expect(m.size).toBe(2);
  });

  test("a blank context line flushes the removed buffer", () => {
    // `-- old sql comment` is followed by the "" blank context line, so it
    // must not leak onto later additions.
    const m = removedByNewLine(SQL_SUPPRESS);
    for (const v of m.values()) expect(v).not.toContain("-- old sql comment");
  });

  test("buildLineMap anchors on the blank context line", () => {
    const { oldToNew, newToOld } = buildLineMap(SQL_SUPPRESS, 6, 6);
    expect(oldToNew(3)).toBe(2);
    expect(newToOld(2)).toBe(3);
    expect(oldToNew(4)).toBe(3);
  });
});
