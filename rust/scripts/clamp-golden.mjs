#!/usr/bin/env node
// Golden fixtures for `claudius_gpui_theme::clamp` (U36c2, U36c2a/U36c2b,
// U36c2e/U36c2f/U36c2h): Chromium's -webkit-line-clamp last line, measured
// in headless Chromium.
//
//   node rust/scripts/clamp-golden.mjs [out-dir]     (macOS; node@22)
//
// node 22 (PATH=/opt/homebrew/opt/node@22/bin:$PATH) and playwright's
// headless shell (`npx playwright install chromium-headless-shell` once);
// it loads static file:// pages only (clamp-chromium.mjs): never the
// Playwright test runner, never `next dev`. macOS only: the fixtures hold
// glyph advances, which Chromium's Linux font stack may round otherwise.
// It records everything twice (two browser launches) and fails unless both
// recordings are byte-identical, then writes them to
// rust/app/crates/claudius-gpui-theme/tests/fixtures/ (or out-dir):
// - clamp_golden.json: U36c2's 14 `white-space: normal` / `pre-line` cases
//   (Geist 10px, line-clamp-2: an Agents row's description), the Schedule
//   loop prompt at the aside's width (U36c2a) and a lone "\r" (U36c2h);
// - clamp_pre_wrap_golden.json: `white-space: pre-wrap` cases (Geist Mono
//   10.5px on 20px lines, line-clamp-3: the failed hook's reason,
//   SystemPill.tsx:329-330), plus the hook reason at the chat's width
//   (U36c2b), tabs, Blink's breaks and lone "\r"s (U36c2e/f/h). Where the
//   ellipsis went is read from its ink (clamp-chromium.mjs `measure`), as
//   pre-wrap can put it after preserved spaces.
// Replayed by rust/app/crates/claudius-gpui-theme/tests/clamp_rule.rs and
// clamp_view.rs, and claudius-chat's tests/spec_rows.rs.
//
// Moved from the par scratch dirs (par/cl-U36c2e/scratch/chrome/golden.mjs,
// itself U36c2a's and U36c2's) by U36c2m; it re-records both fixtures byte
// for byte.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { FIXTURES, PLAYWRIGHT, byteOffsets, measure, read } from "./clamp-chromium.mjs";

const REVIEW =
  "Independent code review on the current branch: reads the diff, surfaces correctness, performance and API-contract risks.";
const SPACE =
  "Reads every file in the working tree and writes a summary of what changed to a changelog-entry-in-the-repository-root.";
const SANS = { family: "Geist", fontPx: 10, lineHeight: 14, lines: 2, whiteSpace: "normal" };

// U36c2's cases, verbatim (par/cl-U36c2/scratch/chrome/golden.mjs).
const U36C2 = [
  { name: "fits_after_the_words", text: REVIEW, width: 264 },
  { name: "trims_the_last_word", text: REVIEW, width: 242 },
  { name: "trims_a_comma", text: REVIEW, width: 204 },
  { name: "keeps_a_comma", text: REVIEW, width: 210 },
  { name: "hangs_the_wrap_space", text: REVIEW, width: 230 },
  { name: "keeps_a_space_before_the_ellipsis", text: SPACE, width: 183 },
  {
    name: "a_long_word_on_the_last_line",
    text: "Reads the diff for Pneumonoultramicroscopicsilicovolcanoconiosis and more words",
    width: 180,
  },
  {
    name: "one_word_wider_than_the_box",
    text: "Pneumonoultramicroscopicsilicovolcanoconiosis",
    width: 120,
  },
  {
    name: "a_hard_break_ends_the_last_line",
    text: "First line of the note\nsecond line here\nthird line",
    width: 264,
    whiteSpace: "pre-line",
  },
  {
    name: "a_hard_break_line_trimmed",
    text: "Short\nA second line that runs to the very edge\nmore",
    width: 185,
    whiteSpace: "pre-line",
  },
  {
    name: "an_empty_last_line",
    text: "First line\n\nthird line",
    width: 264,
    whiteSpace: "pre-line",
  },
  {
    name: "trailing_spaces_hang",
    text: "Plans and writes database migrations safely, one step at a time.      ",
    width: 166,
  },
  {
    name: "a_grapheme_at_the_cut",
    text: "Notes from the caf\u00e9 meeting: r\u00e9sume\u0301 cafe\u0301 cafe\u0301 cafe\u0301 cafe\u0301 and so on",
    width: 102,
  },
  { name: "nothing_fits_keeps_one_grapheme", text: "wm wm wm", width: 12 },
];

// U36c2a: the Schedule page's loop prompt (page.tsx:1002, `line-clamp-2
// text-[10px]` in the `w-72` aside's `px-3` row: 288 - 1 - 24 px).
const SCHEDULE_PROMPT =
  "Check CI on the open PR, rerun the flaky e2e jobs, fix whatever broke, push the fix and report back with a short summary of every change.";
const NORMAL = [
  ...U36C2.map((c) => ({ ...SANS, ...c })),
  { ...SANS, name: "schedule_loop_prompt_at_the_aside_width", text: SCHEDULE_PROMPT, width: 263 },
  // U36c2h: a lone "\r" set through the DOM is a collapsible space in
  // `normal` (it takes a space's width and joins a run of spaces).
  {
    ...SANS,
    name: "a_lone_cr_is_a_space",
    text: "Reads every file\rin the working tree and \r writes a summary of what changed\rto the changelog.",
    width: 183,
    dom: true,
  },
];

const MONO = { family: "Geist Mono", fontPx: 10.5, lineHeight: 20, lines: 3, whiteSpace: "pre-wrap" };
const sp = (n) => " ".repeat(n);
// U36c2b: the chat's hook reason (a Node stack trace) at the reason box's
// width in claudius-chat's spec_rows test window.
const HOOK_REASON =
  "Error: CLAUDE_PROJECT_TOKEN is not set, so the deploy guard refuses to run this command against production.\n" +
  "    at checkToken (hooks/deploy-guard.js:14:11)   \n" +
  "    at main (hooks/deploy-guard.js:31:3)\n" +
  "    at Object.<anonymous> (hooks/deploy-guard.js:40:1)";
// The reason's text box in spec_rows' 900 px window: 410 px, 65 columns.
const HOOK_REASON_WIDTH = Number(process.env.HOOK_REASON_WIDTH || 410);
const W = 200;
const PRE_WRAP = [
  { name: "pre_wrap_hard_lines", text: "line 1 of the trace\nline 2 of the trace\nline 3 of the trace\nline 4 of the trace" },
  { name: "pre_wrap_spaces_before_a_break", text: "first\nsecond\nthird line" + sp(3) + "\nfourth" },
  { name: "pre_wrap_keeps_the_wrap_space", text: "error: the hook could not find its token ".repeat(4).trim() },
  { name: "pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap", text: "aaaa\nbbbb\nerror: missing token" + sp(20) + "in env" },
  { name: "pre_wrap_cuts_in_a_run_of_spaces", text: "x\ny\nkey:" + sp(26) + "v\nmore" },
  {
    name: "pre_wrap_an_indented_line_cut",
    text: "Error: token missing\n    at check (/Users/me/project/hooks/check-token.js:12:34)\n    at main (/Users/me/project/hooks/index.js:3:1)",
  },
  { name: "pre_wrap_an_empty_last_line", text: "one\ntwo\n\nfour" },
  { name: "pre_wrap_a_line_of_spaces", text: "one\ntwo\n" + sp(6) + "\nfour" },
  { name: "pre_wrap_a_final_break_makes_no_line", text: "one\ntwo\nthree\n" },
  { name: "pre_wrap_a_final_blank_line_is_a_line", text: "one\ntwo\nthree\n\n" },
  { name: "pre_wrap_final_spaces_after_a_break_are_a_line", text: "one\ntwo\nthree\n" + sp(3) },
  { name: "pre_wrap_final_spaces_hang", text: "one\ntwo\nthree" + sp(3) },
  { name: "pre_wrap_final_spaces_and_a_break", text: "one\ntwo\nthree" + sp(3) + "\n" },
  { name: "pre_wrap_a_final_line_of_spaces_fits", text: "one\ntwo\n" + sp(3) },
  { name: "pre_wrap_a_tab", text: "one\ntwo\n\tindented by a tab\nfour" },
  { name: "pre_wrap_a_tab_before_a_break", text: "one\ntwo\nthird\t\nfour" },
  { name: "pre_wrap_a_line_too_long_before_its_break", text: "one\ntwo\nabcdefghijklmnopqrstuvwxyz01234" + sp(3) + "\nfour" },
  { name: "pre_wrap_a_run_wider_than_the_box", text: "one\ntwo\nab" + sp(60) + "cd\nmore" },
].map((c) => ({ ...MONO, width: W, ...c }));
if (HOOK_REASON_WIDTH > 0) {
  PRE_WRAP.push({ ...MONO, name: "hook_reason_at_the_chat_width", text: HOOK_REASON, width: HOOK_REASON_WIDTH });
}
// U36c2e: tabs on the last allowed line (tab-size 8: stops every 8 spaces
// from the line's start, a stop nearer than half a space skipped), on a
// line that starts at a soft wrap, and a tab that hangs at a wrap.
// U36c2f: Blink's breaks in a URL, a path and a run of ASCII punctuation
// (after "?" and "-", never after "/"). U36c2h: a lone "\r" set through
// the DOM is zero-width, no line break and no break opportunity.
const U36C2E = [
  { name: "pre_wrap_tabs_set_at_8_columns", text: "one\ntwo\nab\tcdef\tgh\tij klmnop qrstu vwxyz\nfour" },
  { name: "pre_wrap_a_tab_on_a_wrapped_line", text: "one\nabcdefghijklmnopqrstuvwxyz0123 ab\tcd efgh\nmore" },
  { name: "pre_wrap_a_tab_hangs_at_the_wrap", text: "one\ntwo\nabcdefghijklmnopqrstuvwxyz012\tx y\nmore" },
  { name: "pre_wrap_two_tabs_after_a_stop", text: "one\ntwo\nabcdefgh\t\tij\nfour" },
  {
    name: "pre_wrap_a_url_breaks_after_its_query",
    text: "one\ntwo\nsee https://example.com/docs/hooks/configure?section=env&lang=en now\nfour",
  },
  {
    name: "pre_wrap_a_path_breaks_after_its_dashes",
    text: "one\ntwo\n  at /usr/local/lib/node_modules/some-package/dist/index.js:120:7\nfour",
  },
  { name: "pre_wrap_pipes_and_equals_do_not_break", text: "one\ntwo\nkey=value|other=thing|third=entry|x\nfour" },
  { name: "pre_wrap_a_lone_cr_is_no_line_break", text: "10%\r50%\r100%\ndone\nmore\nlast", dom: true },
  { name: "pre_wrap_crlf_ends_a_line", text: "one\r\ntwo\r\nthree\r\nfour", dom: true },
  { name: "pre_wrap_a_lone_cr_blocks_a_break", text: "one\ntwo\nabcdefghijklmnopqrstu-\rvwxyzabcdefgh\nfour", dom: true },
].map((c) => ({ ...MONO, width: W, ...c }));
PRE_WRAP.push(...U36C2E);
// U36c2e: a Go trace (tab-indented) as the hook reason at the chat's
// width: the third line starts with a tab and breaks after a "-", not
// after a "/".
const HOOK_REASON_TABS =
  "goroutine 1 [running]:\n" +
  "main.main()\n" +
  "\t/Users/me/projects/claudius-hooks/pre-tool-use/check_token.go:120 +0x1d\n" +
  "main.run(0x1400012c000)\n" +
  "\t/Users/me/projects/claudius-hooks/pre-tool-use/main.go:31 +0x44\n" +
  "exit status 2";
if (HOOK_REASON_WIDTH > 0) {
  PRE_WRAP.push({ ...MONO, name: "hook_reason_with_tabs_at_the_chat_width", text: HOOK_REASON_TABS, width: HOOK_REASON_WIDTH });
}
// U36c2e: a tab on a line that starts at a soft wrap counts its stop from
// that line's start, not the hard line's: from the hard line's start it
// would advance two columns, not one, and push "abcdefg" to the next line.
// As the last allowed line (the cut) and as a middle line (the wrap).
const WRAPPED_TAB = "abcdefghijklmnopqrstuvwxyz0123 abcdefghijklmnopqrstuvw\tabcdefg more\nlast";
PRE_WRAP.push(
  { ...MONO, width: W, name: "pre_wrap_a_tab_stops_from_its_wrapped_line_s_start", text: "one\n" + WRAPPED_TAB },
  { ...MONO, width: W, name: "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap", text: WRAPPED_TAB },
);

function graphemes(s) {
  const seg = new Intl.Segmenter("en", { granularity: "grapheme" });
  const offs = byteOffsets(s);
  const out = [];
  for (const g of seg.segment(s)) out.push(offs[g.index]);
  out.push(offs[s.length]);
  return out;
}

// Where the "..." went, in UTF-16: the grapheme boundary on the last line
// (its hard break aside) whose x is the ink's.
function keepFromInk(c, L, ellX) {
  const xs = new Map(L.xs);
  let end = L.end;
  if (c.text[end - 1] === "\n") end--;
  const seg = new Intl.Segmenter("en", { granularity: "grapheme" });
  const bounds = [];
  for (const g of seg.segment(c.text)) if (g.index >= L.start && g.index <= end) bounds.push(g.index);
  if (!bounds.includes(end)) bounds.push(end);
  const xOf = (i) => (xs.has(i) ? xs.get(i) : L.right);
  let best = null;
  for (const b of bounds) {
    const d = Math.abs(xOf(b) - ellX);
    if (best === null || d < best.d - 1e-6) best = { b, d };
  }
  if (best.d > 1) throw new Error(`${c.name}: no boundary at the ink's x ${ellX}`);
  return best.b;
}

async function record(cases, name, preWrap) {
  const ms = await measure(cases, { name, shot: true });
  return cases.map((c, i) => {
    const r = read(c, ms[i]);
    const offs = byteOffsets(c.text);
    const n = c.lines;
    const lines = r.lines.map((l) => ({ start: offs[l.start], end: offs[l.end] }));
    const li = Math.min(n, r.lines.length) - 1;
    const L = r.lines[li];
    const xs = L.xs.map(([j, x]) => [offs[j], x]);
    const [lastI, lastX] = L.xs[L.xs.length - 1];
    xs.push([offs[L.end], lastX + ms[i].twin[lastI][0].w]);
    const gs = graphemes(c.text).filter((b) => b >= offs[L.start] && b <= offs[L.end]);
    const cut = r.ellX !== null;
    let keep = null;
    if (cut) {
      if (r.lines.length <= n) throw new Error(`${c.name}: an ellipsis on a text of ${r.lines.length} lines`);
      const ink = keepFromInk(c, L, r.ellX);
      if (preWrap) {
        keep = r.dup !== null ? r.dup : ink;
      } else {
        // U36c2's rule for its own cases, checked against the ink.
        keep = r.dup;
        if (keep === null) {
          keep = L.end;
          while (keep > L.start && /[ \n\r]/.test(c.text[keep - 1])) keep--;
        }
      }
      if (keep !== ink) throw new Error(`${c.name}: the copy keeps ${keep}, the ink ${ink}`);
    } else if (preWrap ? r.lines.length > n : r.lines.length > n && c.text.slice(r.lines[n - 1].end).trim() !== "") {
      throw new Error(`${c.name}: ${r.lines.length} lines and no ellipsis`);
    }
    const base = {
      name: c.name,
      text: c.text,
      white_space: c.whiteSpace,
      width: c.width,
      lines_max: n,
      ellipsis_width: +r.ellW.toFixed(4),
      lines,
      last_line: li,
      x: xs.map(([b, x]) => [b, +x.toFixed(4)]),
      graphemes: gs,
      keep: cut ? offs[keep] : null,
      drawn_last_line: cut ? c.text.slice(r.lines[n - 1].start, keep) + "\u2026" : null,
    };
    if (preWrap) {
      base.ellipsis_x = cut ? +r.ellX.toFixed(2) : null;
      base.box_height = r.boxHeight;
    }
    return base;
  });
}

const CHROMIUM = `headless shell (playwright ${PLAYWRIGHT})`;

async function recordAll() {
  const normal = await record(NORMAL, "golden-normal", false);
  const pre = await record(PRE_WRAP, "golden-pre-wrap", true);
  return {
    normal: JSON.stringify({ font: "Geist-Regular 10px", chromium: CHROMIUM, cases: normal }, null, 1) + "\n",
    pre:
      JSON.stringify(
        { font: "GeistMono-Regular 10.5px", line_height: 20, white_space: "pre-wrap", chromium: CHROMIUM, cases: pre },
        null,
        1,
      ) + "\n",
  };
}

const dir = process.argv[2] || FIXTURES;
const first = await recordAll();
const second = await recordAll();
for (const k of ["normal", "pre"]) {
  if (first[k] !== second[k]) throw new Error(`the two recordings of the ${k} golden differ`);
}
writeFileSync(join(dir, "clamp_golden.json"), first.normal);
writeFileSync(join(dir, "clamp_pre_wrap_golden.json"), first.pre);
for (const c of [...JSON.parse(first.normal).cases, ...JSON.parse(first.pre).cases]) {
  console.log(c.name, "lines", c.lines.length, "keep", c.keep, JSON.stringify(c.drawn_last_line), c.box_height ?? "");
}
console.log(`wrote clamp_golden.json and clamp_pre_wrap_golden.json to ${dir} (stable over two recordings)`);
