/**
 * CC 2.1.336 — "[VSCode] Improved Grep and Glob rows: found files open as
 * links under the row, and counts say what they count".
 *
 * Claudius rendered Grep and Glob like any other tool: the result text sat in
 * a `<pre>` inside the collapsed card, with no count on the row and no way to
 * open a found file. The engine's structured output (`GlobOutput` /
 * `GrepOutput` in `sdk-tools.d.ts`, delivered as the message's
 * `tool_use_result`) already lists the files and the counts, so the row reads
 * them from there rather than parsing the text, whose shape differs by Grep
 * mode.
 */

export type SearchFound = {
  filenames: string[];
  numFiles: number;
  /** Grep's output mode; absent for Glob (and for Grep's default mode). */
  mode?: "content" | "files_with_matches" | "count";
  numLines?: number;
  /** Grep content mode: lines before `head_limit` cut `numLines`. */
  totalLines?: number;
  numMatches?: number;
  /** Grep: files before `head_limit`/`offset` were applied. */
  totalFiles?: number;
  /** Glob: matching files before the 100-file cut. */
  totalMatches?: number;
  truncated?: boolean;
  /** Glob: false when `totalMatches` is only a floor. */
  countIsComplete?: boolean;
  /** True when the time limit — or, since SDK 0.3.354, an interruption — cut the search short. */
  timedOut?: boolean;
  /**
   * SDK 0.3.354 `GrepOutput` / `GlobOutput.stoppedByMessage`: set together
   * with `timedOut` when a new message (not the clock) stopped the search, so
   * the count is a floor for a different reason than a slow search.
   */
  stoppedByMessage?: boolean;
};

/** Upper bound on the paths kept per row, so a huge result can't bloat state. */
export const SEARCH_FOUND_MAX_FILES = 500;

const num = (v: unknown): number | undefined =>
  typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : undefined;

/**
 * The Grep/Glob fields of a `tool_use_result`, or undefined when it doesn't
 * have their shape (`filenames: string[]` and a numeric `numFiles`).
 */
export function readSearchFound(toolUseResult: unknown): SearchFound | undefined {
  if (!toolUseResult || typeof toolUseResult !== "object") return undefined;
  const t = toolUseResult as Record<string, unknown>;
  const numFiles = num(t.numFiles);
  if (numFiles === undefined || !Array.isArray(t.filenames)) return undefined;
  const filenames = t.filenames
    .filter((f): f is string => typeof f === "string" && f.length > 0)
    .slice(0, SEARCH_FOUND_MAX_FILES);
  const mode =
    t.mode === "content" || t.mode === "files_with_matches" || t.mode === "count" ? t.mode : undefined;
  const out: SearchFound = { filenames, numFiles };
  if (mode) out.mode = mode;
  for (const k of ["numLines", "totalLines", "numMatches", "totalFiles", "totalMatches"] as const) {
    const v = num(t[k]);
    if (v !== undefined) out[k] = v;
  }
  if (t.truncated === true) out.truncated = true;
  if (t.countIsComplete === false) out.countIsComplete = false;
  if (t.timedOut === true) out.timedOut = true;
  // Only meaningful alongside `timedOut` (the SDK sets both); never reported alone.
  if (t.stoppedByMessage === true && out.timedOut) out.stoppedByMessage = true;
  return out;
}

function plural(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/**
 * The row's count, worded for what it counts: "12 files", "40 of 312 files",
 * "8 lines", "15 matches in 3 files". A trailing "+" marks a count that is
 * only a floor (a timed-out or cut-short search). Null for tools other than
 * Grep and Glob.
 */
export function searchFoundLabel(toolName: string, f: SearchFound): string | null {
  const floor = f.timedOut === true;
  if (toolName === "Glob") {
    if (f.numFiles === 0 && !floor) return "No files found";
    const total = f.totalMatches;
    const totalFloor = f.countIsComplete === false ? "+" : "";
    if (total !== undefined && total > f.numFiles) {
      return `${f.numFiles} of ${total}${totalFloor} files`;
    }
    const more = floor || (f.truncated === true && total === undefined) ? "+" : "";
    return `${f.numFiles}${more} ${f.numFiles === 1 && !more ? "file" : "files"}`;
  }
  if (toolName === "Grep") {
    const more = floor ? "+" : "";
    const mode = f.mode ?? "files_with_matches";
    if (mode === "content") {
      const lines = f.numLines ?? 0;
      if (lines === 0 && !floor) return "No matches";
      if (f.totalLines !== undefined && f.totalLines > lines) return `${lines} of ${f.totalLines} lines`;
      return `${lines}${more} ${lines === 1 && !more ? "line" : "lines"}`;
    }
    if (mode === "count") {
      const matches = f.numMatches ?? 0;
      if (matches === 0 && !floor) return "No matches";
      return `${matches}${more} ${matches === 1 && !more ? "match" : "matches"} in ${plural(f.numFiles, "file", "files")}`;
    }
    if (f.numFiles === 0 && !floor) return "No files found";
    if (f.totalFiles !== undefined && f.totalFiles > f.numFiles) {
      return `${f.numFiles} of ${f.totalFiles} files`;
    }
    return `${f.numFiles}${more} ${f.numFiles === 1 && !more ? "file" : "files"}`;
  }
  return null;
}

/**
 * The note shown next to the count when a new message stopped the search
 * (SDK 0.3.354), or null otherwise. The count is already a floor ("12+ files");
 * this says it was cut by the message, not by a slow search.
 */
export function searchStoppedNote(f: SearchFound): string | null {
  return f.stoppedByMessage === true ? "stopped by new message" : null;
}

/** How many found files the row lists before a "Show N more" toggle. */
export const SEARCH_FOUND_PREVIEW = 8;
