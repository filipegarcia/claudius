#!/usr/bin/env node
// Golden fixture for the text rules `claudius_gpui_theme::clamp` follows
// (U36c2e, U36c2f, U36c2h), measured in headless Chromium apart from any
// clamp, the text set through the DOM as React sets it.
//
//   node rust/scripts/clamp-text-golden.mjs [out-dir]     (macOS; node@22)
//
// node 22 (PATH=/opt/homebrew/opt/node@22/bin:$PATH) and playwright's
// headless shell (`npx playwright install chromium-headless-shell` once);
// it loads a static file:// page only (clamp-chromium.mjs): never the
// Playwright test runner, never `next dev`. macOS only: the fixture holds
// glyph advances, which Chromium's Linux font stack may round otherwise.
// It records everything twice (two browser launches) and fails unless both
// recordings are byte-identical, then writes
// rust/app/crates/claudius-gpui-theme/tests/fixtures/clamp_text_golden.json
// (or into out-dir):
// - `pairs`: Blink's break opportunities between two printable ASCII
//   characters ("!" to "~"), per context (the text around the pair) and
//   white-space: each row is the first character, its value the second
//   characters a line may break before (clamp-chromium.mjs `pairTable`);
// - `sweeps`: every break opportunity in some realistic and non-ASCII
//   strings, as UTF-8 byte offsets (clamp-chromium.mjs `sweep`);
// - `tabs`: lines with tabs (tab-size 8, pre-wrap, one line each), the x of
//   every char as UTF-8 byte offset and px from the line's start, and the
//   font's space advance (canvas measureText(" ") in the same face).
// Replayed by rust/app/crates/claudius-gpui-theme/tests/clamp_rule.rs and
// clamp_view.rs.
// And pre_wrap_text_golden.json (U36c2i): the pre-wrap golden's texts laid
// out unclamped at each font claudius-chat's `PreWrapText` draws (`SITES`:
// a `!` command's output, the cards' pre-wrap text, a reminder body, a
// compaction summary, a tool call's `white-space: pre` `<pre>`), each line
// with the x of every char; replayed by
// rust/app/crates/claudius-chat/tests/pre_wrap_text.rs. Its `highlights`:
// where a find highlight (`::highlight()`, #ffe14d) paints over a `!`
// command's output with tabs (none under a tab), read from a 2x screenshot;
// replayed by rust/app/crates/claudius-chat/tests/pre_wrap_tab_pixels.rs.
// U36c2n adds `TabText`'s (claudius-gpui-theme) break-word sites, Geist
// 14px with `overflow-wrap: break-word` (Tailwind's `break-words`): the
// chat's PlainMarkdownFallback (Markdown.tsx:389-398) and community's
// MessageBody (MessageBody.tsx:23), at the same texts and at runs too long
// for any line (`BREAK_WORD_TEXTS`), replayed by
// rust/app/crates/claudius-gpui-theme/tests/tab_text.rs; and find
// highlights over a too-deep reply's fallback (`plain_fallback_finds_*`),
// replayed by rust/app/crates/claudius-chat/tests/tab_text_pixels.rs.
//
// Moved from the par scratch dir (par/cl-U36c2e/scratch/chrome/
// text-golden.mjs) by U36c2m; it re-records the fixture byte for byte.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  FIXTURES,
  PLAYWRIGHT,
  byteOffsets,
  highlightRuns,
  lay,
  pairTable,
  sweep,
  withPage,
} from "./clamp-chromium.mjs";

const CONTEXTS = [
  { pre: "", post: "", whiteSpace: "pre-wrap" },
  { pre: "x", post: "x", whiteSpace: "pre-wrap" },
  { pre: "1", post: "1", whiteSpace: "pre-wrap" },
  { pre: "(", post: ")", whiteSpace: "pre-wrap" },
  { pre: "", post: "", whiteSpace: "normal" },
  { pre: "x", post: "", whiteSpace: "normal" },
];

const SWEEPS = [
  "    at check (/Users/me/project/hooks/check-token.js:12:34)",
  "https://example.com/a/b?c=d&e=f#frag",
  "foo(bar) baz[0] {x} <y> a-b a--b -1 x-1 1-2 a?b a!b a/b 1/2 a.b 1.5 a:b a;b a,b",
  "a ) b a ! b a , b a . b a ; b a ? b a / b a } b a ] b a : b",
  "C:\\Users\\me\\file.txt key=value&other=thing;x|y~z^w`v@u#t",
  "1,000.50 -3.5 +4 #5 $6 %7 50% (5) [a]b {a}b",
  "na\u00efve/caf\u00e9-cr\u00e8me.txt a/\u00e9 \u00e9/a \u00e9-a a-\u00e9 \u00e9(a a(\u00e9",
  "\u00e9-1 \u00e9-a 1-\u00e9 a-\u00e9 \u00e9?a a?\u00e9 \u00e9/\u00e9 \u00e9.\u00e9 \u00e9,\u00e9 \u00e9!\u00e9",
  "a\u2014b a\u2013b a\u2026b a\u2019b \u201ca\u201db a\u2192b a\u00b7b a\u00b4b a\u00a7b a\u00b0b",
  "a \u2014 b a \u3002 b a \u300d b a\u00a0)b a\u00a0(b x\u0301y a\u0301/b \u00e9)a",
  "\u65e5\u672c\u8a9e\u306e\u30c6\u30ad\u30b9\u30c8\u3002\u6539\u884c\u3001\u53e5\u8aad\u70b9",
  "\ud83d\ude00\ud83d\ude00 a\ud83d\ude00 \ud83d\ude00a \ud83d\udc4d\ud83c\udffd ok \ud83d\udc68\u200d\ud83d\udc69\u200d\ud83d\udc67",
  "\u20ac5 5\u20ac a\u200bb 10\u00b0C a\u3001b\u3002c",
  "abc \r def a-\rbc a\r-bc a?\rbc a \rbc a\r bc ab\r(cd a.\r(cd a\u00e9\r/b x\r\u65e5\u672c",
];

const MONO = { family: "Geist Mono", fontPx: 10.5, lineHeight: 20, whiteSpace: "pre-wrap", width: 1000 };
const SANS = { family: "Geist", fontPx: 10, lineHeight: 14, whiteSpace: "pre-wrap", width: 1000 };
const TABS = [];
for (let k = 0; k <= 9; k++) TABS.push({ ...MONO, text: "abcdefghij".slice(0, k) + "\tx" });
TABS.push({ ...MONO, text: "\t\tx" });
TABS.push({ ...MONO, text: "ab\tcd\tx" });
TABS.push({ ...MONO, text: "ab\tx", fontPx: 11 });
TABS.push({ ...MONO, text: "ab\tx", fontPx: 12 });
for (const k of [0, 1, 4, 8, 9, 12, 16, 17]) TABS.push({ ...SANS, text: "i".repeat(k) + "\tx" });
for (const k of [1, 2, 3, 4, 7, 9, 12]) TABS.push({ ...SANS, text: "m".repeat(k) + "\tx" });
// Half a space (1.25 px) from a stop, either side: Chromium skips a stop
// nearer than that.
for (const t of [
  "iiiiiiii'\tx",
  "iiiiiii''\tx",
  "iiiiii|l\tx",
  "iiiiiill\tx",
  "iiiiii|i\tx",
  "iiiiiili\tx",
  "iiiiiiiiiWW\tx",
  "iiiiiiiiimW\tx",
]) TABS.push({ ...SANS, text: t });
TABS.push({ ...SANS, text: "\t\tx" });
TABS.push({ ...SANS, text: "ab\tx", fontPx: 13 });

// U36c2i: claudius-chat's `PreWrapText` (`white-space: pre-wrap`, unclamped)
// at each font it is drawn in, and `white-space: pre` (a tool call's
// `<pre>`, which never wraps) at the tool card's: the texts of
// clamp-golden.mjs's pre-wrap cases of the same names, laid out whole (no
// clamp), each set through the DOM as React sets a `<pre>`'s text. The box
// is as many columns wide as clamp-golden.mjs's (200 px, or 410 for the
// hook reasons, at Geist Mono 10.5px), so the same lines wrap at the same
// columns in the monospace fonts.
const PRE_WRAP_TEXTS = {
  pre_wrap_an_indented_line_cut:
    "Error: token missing\n    at check (/Users/me/project/hooks/check-token.js:12:34)\n    at main (/Users/me/project/hooks/index.js:3:1)",
  pre_wrap_keeps_the_wrap_space: "error: the hook could not find its token ".repeat(4).trim(),
  pre_wrap_a_final_break_makes_no_line: "one\ntwo\nthree\n",
  pre_wrap_a_final_blank_line_is_a_line: "one\ntwo\nthree\n\n",
  pre_wrap_a_tab: "one\ntwo\n\tindented by a tab\nfour",
  pre_wrap_a_tab_before_a_break: "one\ntwo\nthird\t\nfour",
  pre_wrap_a_run_wider_than_the_box: "one\ntwo\nab" + " ".repeat(60) + "cd\nmore",
  pre_wrap_tabs_set_at_8_columns: "one\ntwo\nab\tcdef\tgh\tij klmnop qrstu vwxyz\nfour",
  pre_wrap_a_tab_on_a_wrapped_line: "one\nabcdefghijklmnopqrstuvwxyz0123 ab\tcd efgh\nmore",
  pre_wrap_a_tab_hangs_at_the_wrap: "one\ntwo\nabcdefghijklmnopqrstuvwxyz012\tx y\nmore",
  pre_wrap_two_tabs_after_a_stop: "one\ntwo\nabcdefgh\t\tij\nfour",
  pre_wrap_a_url_breaks_after_its_query:
    "one\ntwo\nsee https://example.com/docs/hooks/configure?section=env&lang=en now\nfour",
  pre_wrap_a_path_breaks_after_its_dashes:
    "one\ntwo\n  at /usr/local/lib/node_modules/some-package/dist/index.js:120:7\nfour",
  pre_wrap_pipes_and_equals_do_not_break: "one\ntwo\nkey=value|other=thing|third=entry|x\nfour",
  pre_wrap_a_lone_cr_is_no_line_break: "10%\r50%\r100%\ndone\nmore\nlast",
  pre_wrap_crlf_ends_a_line: "one\r\ntwo\r\nthree\r\nfour",
  pre_wrap_a_lone_cr_blocks_a_break: "one\ntwo\nabcdefghijklmnopqrstu-\rvwxyzabcdefgh\nfour",
  hook_reason_with_tabs_at_the_chat_width:
    "goroutine 1 [running]:\n" +
    "main.main()\n" +
    "\t/Users/me/projects/claudius-hooks/pre-tool-use/check_token.go:120 +0x1d\n" +
    "main.run(0x1400012c000)\n" +
    "\t/Users/me/projects/claudius-hooks/pre-tool-use/main.go:31 +0x44\n" +
    "exit status 2",
  pre_wrap_a_tab_stops_from_its_wrapped_line_s_start:
    "one\nabcdefghijklmnopqrstuvwxyz0123 abcdefghijklmnopqrstuvw\tabcdefg more\nlast",
  pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap:
    "abcdefghijklmnopqrstuvwxyz0123 abcdefghijklmnopqrstuvw\tabcdefg more\nlast",
};
// The hook reasons were recorded 410 px wide, the rest 200 px.
const WIDE = new Set(["hook_reason_with_tabs_at_the_chat_width"]);
// Where `PreWrapText` draws (claudius-chat `src/view.rs`, `view/card_view.rs`)
// and the TS it mirrors.
const SITES = [
  // UserMessage.tsx:374-381: a `!` command's stdout / stderr
  // (`whitespace-pre-wrap font-mono text-[12px]`); the native box sets
  // 18px lines.
  { site: "bash_output", family: "Geist Mono", fontPx: 12, lineHeight: 18, whiteSpace: "pre-wrap" },
  // JsonBlock.tsx:44, TaskBlock.tsx:231, :263, WorkflowBlock.tsx:268
  // (`font-mono text-[11px] whitespace-pre-wrap`).
  { site: "card_pre_wrap", family: "Geist Mono", fontPx: 11, lineHeight: 15, whiteSpace: "pre-wrap" },
  // SystemPill.tsx:290: a system reminder's body (`text-[10.5px] leading-5
  // whitespace-pre-wrap`, the sans).
  { site: "reminder_body", family: "Geist", fontPx: 10.5, lineHeight: 20, whiteSpace: "pre-wrap" },
  // SystemPill.tsx:431: the compaction summary (`text-[11px] leading-5
  // whitespace-pre-wrap`).
  { site: "compaction_summary", family: "Geist", fontPx: 11, lineHeight: 20, whiteSpace: "pre-wrap" },
  // ToolCall.tsx:437, :455: a tool call's input and result (`<pre>`'s own
  // `white-space: pre`, `font-mono text-xs`): no wrap, tabs at their stops.
  { site: "call_pre", family: "Geist Mono", fontPx: 12, lineHeight: 16, whiteSpace: "pre" },
  // U36c2n, `TabText`'s break-word sites (claudius-gpui-theme): the chat's
  // PlainMarkdownFallback (Markdown.tsx:389-398: `whitespace-pre-wrap
  // break-words` at --chat-text, 14px below a 1536px window, on the
  // replies' 28px lines) and community's MessageBody (MessageBody.tsx:23:
  // `whitespace-pre-wrap break-words text-sm leading-6`).
  {
    site: "plain_fallback",
    family: "Geist",
    fontPx: 14,
    lineHeight: 28,
    whiteSpace: "pre-wrap",
    overflowWrap: "break-word",
  },
  {
    site: "message_body",
    family: "Geist",
    fontPx: 14,
    lineHeight: 24,
    whiteSpace: "pre-wrap",
    overflowWrap: "break-word",
  },
];
// U36c2n: runs too long for any line, which `break-words` breaks between
// graphemes (at the box's edge) and `overflow-wrap: normal` lets overflow.
const BREAK_WORD_TEXTS = {
  break_words_a_url_breaks_at_the_edge:
    "see https://example.com/docs/hooks/configure/section/env/language/english now\nfour",
  break_words_a_long_run_then_a_word: "a".repeat(60) + " bb\nfour",
  break_words_a_word_then_a_long_run: "xx " + "b".repeat(60) + "\nfour",
  break_words_a_tab_then_a_long_run: "one\n\t" + "c".repeat(60) + "\nfour",
  break_words_a_long_run_then_a_tab: "d".repeat(50) + "\tx\nfour",
  break_words_after_a_hyphen_first: "one\nabcdefgh-" + "e".repeat(50) + "\nfour",
  break_words_spaces_hang_after_a_run: "f".repeat(40) + "      gh\nfour",
  break_words_a_too_deep_quote: ">".repeat(65) + " deep\nfour",
};
// Every text at the Bash output's font; the tab, break and end-of-text
// texts at the others.
const SOME = [
  "pre_wrap_an_indented_line_cut",
  "pre_wrap_a_final_break_makes_no_line",
  "pre_wrap_tabs_set_at_8_columns",
  "pre_wrap_a_tab_hangs_at_the_wrap",
  "pre_wrap_two_tabs_after_a_stop",
  "pre_wrap_a_path_breaks_after_its_dashes",
  "hook_reason_with_tabs_at_the_chat_width",
  "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap",
];
const PRE_WRAP_TEXT = [];
const TEXTS = { ...PRE_WRAP_TEXTS, ...BREAK_WORD_TEXTS };
for (const s of SITES) {
  const names =
    s.site === "bash_output"
      ? Object.keys(PRE_WRAP_TEXTS)
      : s.overflowWrap
        ? [...SOME, ...Object.keys(BREAK_WORD_TEXTS)]
        : SOME;
  for (const name of names) {
    const columns = WIDE.has(name) ? 410 / 6.3 : 200 / 6.3;
    // The monospace fonts' advance is 0.6 em; the sans takes the same
    // width as Geist Mono at its size.
    const width = Math.round(columns * 0.6 * s.fontPx);
    PRE_WRAP_TEXT.push({ ...s, name, width, text: TEXTS[name] });
  }
}

// Where a find highlight paints over tabs (U36c2i): a `!` command's output
// with tabs, and TranscriptSearch's hits on it (a regular expression, every
// match). Replayed by claudius-chat's tests/pre_wrap_tab_pixels.rs.
const FIND_TEXT = "x\n\tx\n        x\n" + "a".repeat(39) + "\ty\nabc\tz";
const FIND = [
  { name: "bash_output_finds_x", query: "x" },
  { name: "bash_output_finds_across_tabs", query: "\\tx|a\\ty|\\tz" },
].map((f) => ({
  ...f,
  ...SITES[0],
  width: 469,
  text: FIND_TEXT,
  ranges: [...FIND_TEXT.matchAll(new RegExp(f.query, "g"))].map((m) => [m.index, m.index + m[0].length]),
}));
// U36c2n: the same lines in a reply too deep for markdown (more than 64
// levels of quotes: Markdown.tsx's PlainMarkdownFallback), drawn by
// `TabText` at the fallback's font, as wide as no line wraps.
const FALLBACK_FIND_TEXT = ">".repeat(65) + " deep\n" + FIND_TEXT;
for (const f of [
  { name: "plain_fallback_finds_x", query: "x" },
  { name: "plain_fallback_finds_across_tabs", query: "\\tx|a\\ty|\\tz" },
]) {
  FIND.push({
    ...f,
    ...SITES.find((s) => s.site === "plain_fallback"),
    width: 700,
    // Read 6 px down: Chromium paints the highlight over the text's own
    // height, which on 28 px lines starts 4.9 px down, and the glyphs'
    // ink starts lower (the ascenders' 8.6 px down).
    probeY: 6,
    text: FALLBACK_FIND_TEXT,
    ranges: [...FALLBACK_FIND_TEXT.matchAll(new RegExp(f.query, "g"))].map((m) => [
      m.index,
      m.index + m[0].length,
    ]),
  });
}

// One `PRE_WRAP_TEXT` case's measurement: the box's height and its lines
// (by each UTF-16 unit's rect's y; a unit with no rect joins no line), each
// with the x of every unit on it from the box's left (null: no rect) and,
// last, the right edge of its last unit. ASCII only, so a UTF-16 index is
// the UTF-8 byte offset.
function preWrapCase(c, laid, space) {
  if (!/^[\x00-\x7f]*$/.test(c.text)) throw new Error(`${c.name}: not ASCII`);
  const r = laid.rects;
  const ys = [];
  for (const q of r) if (q && !ys.some((y) => Math.abs(y - q[1]) < 0.5)) ys.push(q[1]);
  ys.sort((a, b) => a - b);
  const lines = ys.map(() => ({ start: null, end: null }));
  r.forEach((q, i) => {
    if (!q) return;
    const L = lines[ys.findIndex((y) => Math.abs(y - q[1]) < 0.5)];
    if (L.start === null) L.start = i;
    if (i < L.end) throw new Error(`${c.name}: line ${L.start} out of order at ${i}`);
    L.end = i + 1;
  });
  for (let k = 1; k < lines.length; k++) {
    if (lines[k].start !== lines[k - 1].end) throw new Error(`${c.name}: a gap before line ${k}`);
  }
  return {
    name: c.name,
    site: c.site,
    family: c.family,
    font_px: c.fontPx,
    line_height: c.lineHeight,
    white_space: c.whiteSpace,
    ...(c.overflowWrap ? { overflow_wrap: c.overflowWrap } : {}),
    width: c.width,
    space: +space.toFixed(4),
    text: c.text,
    height: laid.height,
    lines: lines.map((L) => {
      const x = [];
      for (let i = L.start; i < L.end; i++) x.push(r[i] ? +r[i][0].toFixed(4) : null);
      const last = r[L.end - 1];
      x.push(+(last[0] + last[2]).toFixed(4));
      return { start: L.start, end: L.end, x };
    }),
  };
}

const recordAll = () =>
  withPage(async (pg, version) => {
    const pairs = [];
    for (const c of CONTEXTS) {
      const rows = await pairTable(pg, c);
      pairs.push({ pre: c.pre, post: c.post, white_space: c.whiteSpace, rows });
    }
    const opps = await sweep(pg, SWEEPS, {});
    const sweeps = SWEEPS.map((t, i) => {
      const offs = byteOffsets(t);
      return { text: t, breaks: opps[i].map((j) => offs[j]) };
    });
    // The space advance per font and size, unrounded: a canvas's
    // measureText(" ") in the same face (a Range rect is snapped to 1/64 px).
    const sp = await pg.evaluate(
      (cs) =>
        cs.map((c) => {
          const g = document.createElement("canvas").getContext("2d");
          g.font = `${c.fontPx}px '${c.family}'`;
          return g.measureText(" ").width;
        }),
      TABS,
    );
    const laid = await lay(pg, TABS);
    const tabs = TABS.map((c, i) => {
      const offs = byteOffsets(c.text);
      const r = laid[i].rects;
      if (laid[i].height !== c.lineHeight) throw new Error(`${JSON.stringify(c.text)}: more than one line`);
      const x = r.map((q, j) => [offs[j], +q[0].toFixed(4)]);
      const last = r[r.length - 1];
      x.push([offs[c.text.length], +(last[0] + last[2]).toFixed(4)]);
      return {
        family: c.family,
        font_px: c.fontPx,
        space: +sp[i].toFixed(4),
        text: c.text,
        x,
      };
    });
    const chromium = `headless shell ${version} (playwright ${PLAYWRIGHT})`;
    // U36c2i: PreWrapText's fonts, and the space advance of each.
    const preSp = await pg.evaluate(
      (cs) =>
        cs.map((c) => {
          const g = document.createElement("canvas").getContext("2d");
          g.font = `${c.fontPx}px '${c.family}'`;
          return g.measureText(" ").width;
        }),
      PRE_WRAP_TEXT,
    );
    const preLaid = await lay(pg, PRE_WRAP_TEXT);
    const preWrap = PRE_WRAP_TEXT.map((c, i) => preWrapCase(c, preLaid[i], preSp[i]));
    const found = await highlightRuns(pg, FIND);
    const highlights = FIND.map((c, i) => ({
      name: c.name,
      site: c.site,
      family: c.family,
      font_px: c.fontPx,
      line_height: c.lineHeight,
      white_space: c.whiteSpace,
      ...(c.overflowWrap ? { overflow_wrap: c.overflowWrap } : {}),
      ...(c.probeY ? { probe_y: c.probeY } : {}),
      width: c.width,
      text: c.text,
      query: c.query,
      ranges: c.ranges,
      runs: found[i],
    }));
    return {
      text: { chromium, pairs, sweeps, tabs },
      preWrap: { chromium, cases: preWrap, highlights },
    };
  });


const dir = process.argv[2] || FIXTURES;
const render = (r) => ({
  text: JSON.stringify(r.text, null, 1) + "\n",
  preWrap: JSON.stringify(r.preWrap, null, 1) + "\n",
});
const first = render(await recordAll());
const second = render(await recordAll());
for (const k of ["text", "preWrap"]) {
  if (first[k] !== second[k]) throw new Error(`the two recordings of the ${k} golden differ`);
}
writeFileSync(join(dir, "clamp_text_golden.json"), first.text);
writeFileSync(join(dir, "pre_wrap_text_golden.json"), first.preWrap);
const out = JSON.parse(first.text);
for (const s of out.sweeps) {
  console.log("sweep", JSON.stringify(s.text), JSON.stringify(s.breaks));
}
for (const t of out.tabs) {
  console.log("tab", t.family, t.font_px, t.space, JSON.stringify(t.text), JSON.stringify(t.x.slice(-2)));
}
for (const c of JSON.parse(first.preWrap).cases) {
  const lines = c.lines.map((l) => JSON.stringify(c.text.slice(l.start, l.end)));
  console.log("pre", c.site, c.name, c.width, c.height, lines.join(" | "));
}
for (const h of JSON.parse(first.preWrap).highlights) {
  console.log("find", h.site, h.name, JSON.stringify(h.query), JSON.stringify(h.runs));
}
console.log(`wrote clamp_text_golden.json and pre_wrap_text_golden.json to ${dir} (stable over two recordings)`);
