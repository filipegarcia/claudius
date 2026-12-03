/**
 * Hunk-aware unified-diff parser shared by the `/diff` overlay
 * (`components/git/DiffViewer.tsx`) and the git page editor stripes /
 * `+N/−N` badges (`components/git/FileEditor.tsx`).
 *
 * CC 2.1.335 parity — "Fixed `/diff` leaving out blank lines and showing
 * wrong line numbers when git's `diff.suppressBlankEmpty` is on" and "Fixed
 * added and removed line counts … leaving out changed lines that begin with
 * `++` or `--`". The old per-line parsers ignored the `@@ -a,b +c,d @@`
 * counts, so (1) a blank context line printed as `""` (suppressBlankEmpty)
 * instead of `" "` was dropped and every later row numbered one too low, and
 * (2) the `--- ` / `+++ ` file-header check ran inside hunks, so a removed
 * `-- sql comment` (printed `--- sql comment`) or an added `++ x` (printed
 * `+++ x`) was swallowed as a header.
 *
 * Rules:
 *   - Each `@@ -a[,b] +c[,d] @@` header opens a hunk owing `b` old-side and
 *     `d` new-side lines (a missing count means 1).
 *   - While either count remains, the only content shapes are `+`, `-`,
 *     ` ` and `""` (a blank context line). `+`/`-` are ALWAYS content there,
 *     whatever follows them. Counts saturate at 0 so a slightly-off header
 *     doesn't throw the rest of the hunk away.
 *   - `\ No newline at end of file` is a meta row and consumes no count.
 *   - Any other line (another `@@` header, `diff --git`, …) ends the hunk
 *     early. Combined `@@@` hunks (`diff --cc`) never match the header, so
 *     they and their bodies fall through to meta rows instead of crashing.
 *   - Outside a hunk, `""` produces no row (this swallows the trailing
 *     element `split("\n")` leaves behind) and everything else is meta.
 */

export type DiffRow =
  | { kind: "meta"; text: string }
  | {
      kind: "hunk";
      text: string;
      oldStart: number;
      oldCount: number;
      newStart: number;
      newCount: number;
    }
  | { kind: "context"; text: string; oldLine: number; newLine: number }
  | { kind: "add"; text: string; newLine: number }
  | { kind: "del"; text: string; oldLine: number };

const HUNK_HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;
/**
 * Combined-diff hunk (`diff --cc`, what `git diff-files -p` prints for an
 * unmerged path): `@@@ -a,b -c,d +e,f @@@` — one `-` range per parent and N-1
 * prefix columns per body line for N `@` signs. Group 1 is the `@` run, 2 the
 * first parent's start, 3 its count, 4/5 the result's start/count.
 */
const COMBINED_HUNK_HEADER = /^(@{3,}) -(\d+)(?:,(\d+))? (?:-\d+(?:,\d+)? )*\+(\d+)(?:,(\d+))? \1/;

export function parseUnifiedDiff(diff: string): DiffRow[] {
  const rows: DiffRow[] = [];
  if (!diff) return rows;
  let oldLine = 0;
  let newLine = 0;
  let oldLeft = 0;
  let newLeft = 0;
  // Prefix columns of the combined hunk being read (0 = a plain hunk).
  let cols = 0;
  for (const raw of diff.split("\n")) {
    if (cols > 0 && (oldLeft > 0 || newLeft > 0)) {
      // Combined hunk: a `+` in any column means the line is in the result
      // only; otherwise a `-` in any column means it was dropped from a
      // parent; all spaces is context. Line numbers follow the first parent
      // (old side) and the result (new side), like `git diff --cc`'s header.
      const prefix = raw.slice(0, cols);
      const blank = raw === "";
      if (blank || /^[ +-]+$/.test(prefix)) {
        const text = raw.slice(cols);
        // A line kept in the result is in parent i when column i is ` `; a
        // dropped line (any `-`) is in parent i when column i is `-`.
        const dropped = !blank && prefix.includes("-") && !prefix.includes("+");
        const inFirstParent = blank || (dropped ? prefix.charAt(0) === "-" : prefix.charAt(0) === " ");
        if (!blank && prefix.includes("+")) {
          rows.push({ kind: "add", text, newLine });
          newLine++;
          newLeft = Math.max(0, newLeft - 1);
        } else if (!blank && prefix.includes("-")) {
          rows.push({ kind: "del", text, oldLine });
        } else {
          rows.push({ kind: "context", text, oldLine, newLine });
          newLine++;
          newLeft = Math.max(0, newLeft - 1);
        }
        if (inFirstParent) {
          oldLine++;
          oldLeft = Math.max(0, oldLeft - 1);
        }
        continue;
      }
      if (raw.charAt(0) === "\\") {
        rows.push({ kind: "meta", text: raw });
        continue;
      }
      oldLeft = 0;
      newLeft = 0;
      cols = 0;
    }
    if (cols === 0 && (oldLeft > 0 || newLeft > 0)) {
      const c = raw.charAt(0);
      if (raw === "" || c === " ") {
        rows.push({ kind: "context", text: raw.slice(1), oldLine, newLine });
        oldLine++;
        newLine++;
        oldLeft = Math.max(0, oldLeft - 1);
        newLeft = Math.max(0, newLeft - 1);
        continue;
      }
      if (c === "+") {
        rows.push({ kind: "add", text: raw.slice(1), newLine });
        newLine++;
        newLeft = Math.max(0, newLeft - 1);
        continue;
      }
      if (c === "-") {
        rows.push({ kind: "del", text: raw.slice(1), oldLine });
        oldLine++;
        oldLeft = Math.max(0, oldLeft - 1);
        continue;
      }
      if (c === "\\") {
        rows.push({ kind: "meta", text: raw });
        continue;
      }
      // Not a content shape — the hunk was truncated or under-counted.
      // Close it and classify the line as if we were between hunks.
      oldLeft = 0;
      newLeft = 0;
    }
    const combined = COMBINED_HUNK_HEADER.exec(raw);
    if (combined) {
      cols = combined[1].length - 1;
      const oldStart = Number(combined[2]);
      const oldCount = combined[3] === undefined ? 1 : Number(combined[3]);
      const newStart = Number(combined[4]);
      const newCount = combined[5] === undefined ? 1 : Number(combined[5]);
      rows.push({ kind: "hunk", text: raw, oldStart, oldCount, newStart, newCount });
      oldLine = oldStart;
      newLine = newStart;
      oldLeft = oldCount;
      newLeft = newCount;
      continue;
    }
    cols = 0;
    const hunk = HUNK_HEADER.exec(raw);
    if (hunk) {
      const oldStart = Number(hunk[1]);
      const oldCount = hunk[2] === undefined ? 1 : Number(hunk[2]);
      const newStart = Number(hunk[3]);
      const newCount = hunk[4] === undefined ? 1 : Number(hunk[4]);
      rows.push({ kind: "hunk", text: raw, oldStart, oldCount, newStart, newCount });
      oldLine = oldStart;
      newLine = newStart;
      oldLeft = oldCount;
      newLeft = newCount;
      continue;
    }
    if (raw === "") continue;
    rows.push({ kind: "meta", text: raw });
  }
  return rows;
}

/** Added / removed line totals — matches `git diff --numstat` for text diffs. */
export function countDiffLines(diff: string): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const row of parseUnifiedDiff(diff)) {
    if (row.kind === "add") added++;
    else if (row.kind === "del") removed++;
  }
  return { added, removed };
}
