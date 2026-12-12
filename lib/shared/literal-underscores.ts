/**
 * CC 2.1.346 parity — "[VSCode] Fixed file links such as `__init__.py` in
 * Claude's replies losing their underscores".
 *
 * CommonMark lets a `__` run open strong emphasis when a letter follows it and
 * close it before punctuation, so `__init__.py` rendered as
 * <strong>init</strong>.py — in a link label (`[__init__.py](src/pkg/__init__.py)`)
 * and in a bare path (`src/pkg/__init__.py`, `src/__tests__/a.ts`) alike, with
 * the underscores gone. This render-only pre-pass backslash-escapes the `_`
 * runs that could act as emphasis delimiters, but only inside a token that
 * reads as a file name or path:
 *  - the token is a run of path characters (letters, digits, `_ . - / ~ + :`);
 *  - with its edge `_` runs and trailing `.`/`:` peeled off, the core contains
 *    a `/` or ends in `.<ext>` (optionally `:line` or `:line:col`);
 *  - an `_` run with a letter or digit on both sides is left alone (it can
 *    never delimit emphasis, so `my_var_name.py` comes back unchanged);
 *  - a leading `_` run is escaped only when the core had one escaped too
 *    (`__init__.py`), and a trailing one never is, so emphasis wrapped around
 *    a path keeps working: `__src/a.py__`, `_see src/a.py_`.
 *
 * Normal prose is untouched (`__bold__`, `__Note:__`, `_emphasis_`), and so is
 * everything where a backslash would be wrong or visible: inline code (fenced
 * and indented code via `mapProseSegments`), link destinations (`](…)`, so a
 * link's href is exactly what Claude wrote), `<…>` autolinks, reference
 * definitions, URL / `www.` / e-mail tokens and, with math on, `$$…$$` spans
 * (KaTeX would show `\_` as a literal underscore instead of a subscript).
 * Existing backslash escapes are copied as pairs, so this pass runs after
 * `preserveLoneBackslashes` and `normalizeMathDelimiters` without anything it
 * inserts being doubled. The stored message is untouched, so copy still yields
 * exactly what was written.
 *
 * Known gaps (a line scanner, not a CommonMark parser): code fenced inside a
 * blockquote or indented code nested in a list item is seen as prose, like the
 * other pre-passes in `lib/shared/`.
 */

import { inlineCodeEnd, mapProseSegments } from "@/lib/shared/math-delimiters";

const PATH_CHAR = /[\p{L}\p{N}_.\-/~+:]/u;
const ALNUM = /[\p{L}\p{N}]/u;
const EXTENSION_END = /\.[\p{L}\p{N}]{1,10}(?::\d+){0,2}$/u;
/** Longest link destination scanned for its closing `)`; keeps a line of unclosed `](` linear. */
const MAX_DESTINATION = 2048;

/** Index just past the `)` closing a link destination that opens at `open`, or -1. */
function destinationEnd(text: string, open: number): number {
  const limit = Math.min(text.length, open + MAX_DESTINATION);
  let depth = 0;
  for (let j = open; j < limit; j++) {
    const ch = text[j];
    if (ch === "\n") return -1;
    if (ch === "\\") {
      j++;
      continue;
    }
    if (ch === "(") depth++;
    else if (ch === ")" && --depth === 0) return j + 1;
  }
  return -1;
}

/** Longest stretch looked back over for the start of a word; past it the word counts as a link. */
const MAX_WORD_LOOKBACK = 2048;
const EMAIL = /[\p{L}\p{N}.+_-]@[\p{L}\p{N}-]+\./u;

/**
 * Whether a whitespace-delimited word is a URL, `www.` link or e-mail (GFM
 * autolinks it). A `/@` (`packages/@app/x.ts`) is a path, not an e-mail.
 */
function isLinkWord(word: string): boolean {
  return word.includes("://") || /^[<([*_"']*www\./i.test(word) || EMAIL.test(word);
}

/** Escape the delimiter-capable `_` runs of one path-character run, when it reads as a path. */
function escapeRun(run: string): string {
  if (!run.includes("_")) return run;
  let end = run.length;
  while (end > 0 && (run[end - 1] === "." || run[end - 1] === ":")) end--;
  let coreEnd = end;
  while (coreEnd > 0 && run[coreEnd - 1] === "_") coreEnd--;
  let coreStart = 0;
  while (coreStart < coreEnd && run[coreStart] === "_") coreStart++;
  const core = run.slice(coreStart, coreEnd);
  if (!core || (!core.includes("/") && !EXTENSION_END.test(core))) return run;

  let out = "";
  let escaped = false;
  let i = coreStart;
  while (i < coreEnd) {
    if (run[i] !== "_") {
      out += run[i];
      i++;
      continue;
    }
    let j = i;
    while (j < coreEnd && run[j] === "_") j++;
    const seg = run.slice(i, j);
    const intraword = ALNUM.test(run[i - 1]) && ALNUM.test(run[j] ?? "");
    if (intraword) out += seg;
    else {
      // `seg` is all underscores (PATH_CHAR has no backslash), so prefix each.
      out += "\\_".repeat(seg.length);
      escaped = true;
    }
    i = j;
  }
  const lead = run.slice(0, coreStart);
  return (escaped ? "\\_".repeat(lead.length) : lead) + out + run.slice(coreEnd);
}

function escapeInProse(text: string, math: boolean): string {
  let out = "";
  let i = 0;
  const n = text.length;
  // End of the word last checked by `isLinkWord`, and its verdict.
  let wordEnd = -1;
  let wordIsLink = false;
  while (i < n) {
    const ch = text[i];
    // A reference definition (`[x]: dest`) is copied whole.
    if ((i === 0 || text[i - 1] === "\n") && /^ {0,3}\[[^\]\n]+\]:/.test(text.slice(i, i + 1024))) {
      const nl = text.indexOf("\n", i);
      const stop = nl === -1 ? n : nl;
      out += text.slice(i, stop);
      i = stop;
      continue;
    }
    if (ch === "`") {
      const end = inlineCodeEnd(text, i);
      out += text.slice(i, end);
      i = end;
      continue;
    }
    if (ch === "\\") {
      out += text.slice(i, i + 2);
      i += 2;
      continue;
    }
    if (math && ch === "$" && text[i + 1] === "$") {
      const close = text.indexOf("$$", i + 2);
      const stop = close === -1 ? n : close + 2;
      out += text.slice(i, stop);
      i = stop;
      continue;
    }
    if (ch === "]" && text[i + 1] === "(") {
      const end = destinationEnd(text, i + 1);
      if (end !== -1) {
        out += text.slice(i, end);
        i = end;
        continue;
      }
    }
    if (ch === "<") {
      // An autolink (`<https://…>`, `<a@b.c>`) has no whitespace inside.
      let j = i + 1;
      // Stopping at another `<` keeps a run of `<<<…` linear.
      while (j < n && text[j] !== ">" && text[j] !== "<" && !/\s/.test(text[j])) j++;
      if (j < n && text[j] === ">" && j > i + 1) {
        out += text.slice(i, j + 1);
        i = j + 1;
        continue;
      }
    }
    if (PATH_CHAR.test(ch)) {
      let j = i;
      while (j < n && PATH_CHAR.test(text[j])) j++;
      const run = text.slice(i, j);
      if (run.includes("_")) {
        if (i >= wordEnd) {
          // The word ends at whitespace or at a link's `](`, so the label of
          // `[__init__.py](https://…/__init__.py)` isn't judged by its URL
          // (the destination itself is copied verbatim above).
          let ws = i;
          while (ws > 0 && i - ws < MAX_WORD_LOOKBACK && !/\s/.test(text[ws - 1])) ws--;
          let we = j;
          while (we < n && !/\s/.test(text[we]) && !(text[we] === "]" && text[we + 1] === "(")) we++;
          wordEnd = we;
          wordIsLink = (ws > 0 && !/\s/.test(text[ws - 1])) || isLinkWord(text.slice(ws, we));
        }
        out += wordIsLink ? run : escapeRun(run);
      } else out += run;
      i = j;
      continue;
    }
    out += ch;
    i++;
  }
  return out;
}

/**
 * Escape the underscores of file names and paths in `markdown` so they render
 * as typed. Pass `math` when the message is rendered with math (after
 * `normalizeMathDelimiters`) so `$$…$$` bodies are skipped. Returns the input
 * unchanged (same string) when it has no `_`.
 */
export function keepLiteralUnderscores(markdown: string, { math = false }: { math?: boolean } = {}): string {
  if (!markdown.includes("_")) return markdown;
  return mapProseSegments(markdown, (prose) => escapeInProse(prose, math));
}
