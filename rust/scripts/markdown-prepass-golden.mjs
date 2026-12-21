#!/usr/bin/env node
// Golden fixture for the chat markdown renderer's pure pre-passes (U05c):
// what components/chat/Markdown.tsx runs on a bubble's text before
// react-markdown sees it, and what SystemPill.tsx runs on a compaction
// summary.
//
//   lib/shared/user-asterisks.ts        keepLiteralAsterisks
//   lib/shared/lone-backslash.ts        preserveLoneBackslashes
//   lib/shared/markdown-nesting.ts      markdownNestingDepth, isMarkdownTooDeep
//   lib/shared/compact-summary-tools.ts splitCompactSummaryTools
//
//   node rust/scripts/markdown-prepass-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` imports, twice; both recordings must
// agree byte for byte.
//
// Sections (each a list):
//   keepLiteralAsterisks / preserveLoneBackslashes / userPrompt: { in, out }
//     (userPrompt is Markdown.tsx's `literalAsterisks` order:
//     preserveLoneBackslashes(keepLiteralAsterisks(text)));
//   markdownNesting: { in, depth, depth64, tooDeep } (depth with the default
//     `stopAt = Infinity`, depth64 with MAX_MARKDOWN_NESTING);
//   splitCompactSummaryTools: { in, tools, body }.
// The file is ASCII, every other code unit written as a `\u` escape.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/markdown_prepass_golden.json
// and replayed by app/crates/claudius-chat/tests/prepass_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/markdown_prepass_golden.json");

if (!process.env.MARKDOWN_PREPASS_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "markdown-prepass-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", MARKDOWN_PREPASS_GOLDEN_CHILD: root },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  const counts = Object.entries(fixture.sections).map(([k, v]) => `${k} ${v.length}`);
  const total = Object.values(fixture.sections).reduce((n, v) => n + v.length, 0);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${total} cases (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.MARKDOWN_PREPASS_GOLDEN_CHILD;

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
export async function resolve(spec, ctx, next) {
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  return next(s, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const { keepLiteralAsterisks } = await import(join(repo, "lib/shared/user-asterisks.ts"));
const { preserveLoneBackslashes } = await import(join(repo, "lib/shared/lone-backslash.ts"));
const { markdownNestingDepth, isMarkdownTooDeep, MAX_MARKDOWN_NESTING } = await import(
  join(repo, "lib/shared/markdown-nesting.ts")
);
const { splitCompactSummaryTools } = await import(join(repo, "lib/shared/compact-summary-tools.ts"));

if (MAX_MARKDOWN_NESTING !== 64) throw new Error(`MAX_MARKDOWN_NESTING is ${MAX_MARKDOWN_NESTING}: update the port`);

/** Unique inputs, first occurrence kept. */
function uniq(list) {
  return [...new Set(list)];
}

// --------------------------------------------------------------- asterisks

const BS = "\\";
const FENCE = "```";

const asteriskHand = [
  "",
  "no stars here",
  "*",
  "**",
  "***",
  "a*",
  "*a",
  "\n*\n",
  "2*3*4",
  "10**6",
  "2 * 3",
  "2* 3",
  "2 *3",
  "a*b*c",
  "src/**/*.ts",
  "src/**/*.ts lib/**/*.ts",
  "lib/*.ts",
  "*.ts",
  "x.*y",
  "a.*",
  ".*a",
  "a.*b.*c",
  "x*.y",
  "x*.",
  "*now*.",
  "**bold**",
  "(*note*)",
  "**Note:** text",
  "foo**bar**",
  "**bold *it* x**",
  "*a **b** c*",
  "***x***",
  "_a_ *b* __c__",
  "a/*b*/c",
  "/*",
  "*/",
  "`2*3*4`",
  "``a*b`` 2*3",
  "` unclosed 2*3",
  "``` inline ``` 2*3",
  "`a``b` 2*3 `c`",
  BS + "*",
  "2" + BS + "*3*4",
  BS + BS + "*x",
  BS + BS + "2*3",
  "2*3" + BS,
  "http://x.com/*.ts",
  "<http://x/*>",
  "www.x.com/*.y",
  "(www.a.b/*)",
  "<(www.a/*",
  "WwW.x/*",
  "ww.x/*",
  "wwwx/*",
  "see https://a.b/c*d 2*3",
  "ftp://h/2*3 and 2*3",
  FENCE + "\n2*3*4\n" + FENCE + "\n2*3",
  "~~~\n2*3\n",
  "~~~~\n2*3\n~~~\n4*5\n~~~~\n6*7",
  "    2*3*4\n\n2*3",
  "para\n    2*3*4",
  "- item 2*3\n    2*3\n\npara 2*3",
  "- a\n\n    2*3\n\nb\n\n    4*5",
  "> 2*3*4",
  "1. src/**/*.ts",
  "2*3\n\n" + FENCE + "js\nconst x = 2*3;\n" + FENCE + "\n4*5",
  "  " + FENCE + "\n2*3\n  " + FENCE + "  \n4*5",
  FENCE + "\n2*3\n" + FENCE + "x\n4*5\n" + FENCE + "\n6*7",
  "tab\t*\tx",
  "a\t*b",
  "a\r\n2*3\r\n",
  "\u00e9.*x",
  "\u0663*\u0664",
  "\u0663.*x",
  "x*.\u0663",
  "\u0345.*x",
  "x*.\u0345",
  "\u24b6.*x",
  "\u2160.*x",
  "x*.\u2160",
  "\u00a0*x",
  "a\u3000*b",
  "a*\u2028b",
  "\ud835\udc00.*x",
  "x*.\ud835\udc00",
  "\ud835\udc00*\ud835\udc01",
  "\ud83d\ude00/*x",
  "1\ud83d\ude00*2",
  "caf\u00e9/*.md 2*3",
  "a\n\t\n    2*3*4",
  "p\n    - x\n\n    2*3*4",
  "p\n1234567890. x\n\n    2*3*4",
  "p\n123456789. x\n\n    2*3*4",
  "p\n-\n\n    2*3*4",
  FENCE + "\n2*3\n````\n4*5",
  "    2*3*4\n    5*6\n  7*8",
  "- a\nb\n\n    2*3*4",
  "- a\n\nb\n\n    2*3*4",
  BS + "`2*3`",
];

const pre1 = ["a", "1", "/", ".", " ", "(", "_", "\u00e9", "\u0663", "\ud83d\ude00"];
const asteriskGen = [];
for (const x of ["", "a"]) {
  for (const p of pre1) {
    for (const run of ["*", "**"]) {
      for (const q of pre1) {
        for (const y of ["", "1"]) asteriskGen.push(`${x}${p}${run}${q}${y}`);
      }
    }
  }
}

// ------------------------------------------------------------- backslashes

const backslashHand = [
  "",
  "no backslash",
  BS,
  BS + BS,
  BS + BS + BS,
  '"' + BS + '"',
  "'" + BS + "'",
  "(" + BS + ")",
  "[" + BS + "]",
  "{" + BS + "}",
  "<" + BS + ">",
  '"' + BS + "'",
  "(" + BS + "]",
  'use "' + BS + '" here',
  'path ("' + BS + '")',
  'x"' + BS + '"',
  BS + "(" + BS + ")",
  BS + "[" + BS + "]",
  BS + "{" + BS + "}",
  BS + BS + '"',
  '"' + BS + BS + '"',
  "a" + BS + BS + "b",
  BS + "*",
  BS + "_x" + BS + "_",
  "ends with " + BS,
  'line "' + BS + '"\nnext',
  '"' + BS + "\n" + '"',
  "a " + BS + "\nb",
  '"' + BS + '" "' + BS + '"',
  '""' + BS + '"',
  '> "' + BS + '"',
  '   > (' + BS + ")",
  '    > (' + BS + ")",
  '    "' + BS + '"',
  '\t"' + BS + '"',
  'a\n    "' + BS + '"',
  '- item\n    "' + BS + '"',
  "[" + BS + "](x)",
  "[x](" + BS + ")",
  "[x] (" + BS + ")",
  'a="' + BS + '"',
  "a='" + BS + "'",
  '<a href="' + BS + '">',
  'http://x/"' + BS + '"',
  '"' + BS + '" http://x',
  'see:"' + BS + '"',
  '`"' + BS + '"`',
  '``"' + BS + '"`` "' + BS + '"',
  '`x` "' + BS + '"',
  FENCE + '\n"' + BS + '"\n' + FENCE,
  FENCE + '\n"' + BS + '"',
  'a\n\n    "' + BS + '"\n\nb "' + BS + '"',
  "C:" + BS + "Users" + BS + "me" + BS + ".claude",
  "D:" + BS + "repo" + BS + "_build",
  "%APPDATA%" + BS + ".x",
  "%A_1(x)%" + BS + ".y",
  "%1A%" + BS + ".x",
  "%%" + BS + ".x",
  BS + BS + "server" + BS + "share" + BS + ".x",
  BS + BS + BS + "x" + BS + ".y",
  BS + BS + " x" + BS + ".y",
  "~" + BS + ".cfg",
  "." + BS + "_x",
  ".." + BS + ".x",
  "..." + BS + ".x",
  "*C:" + BS + "x" + BS + ".y",
  '"C:' + BS + "a" + BS + '.b"',
  "(C:" + BS + "a" + BS + "_b)",
  "[C:" + BS + "a" + BS + "-b]",
  "C:" + BS + "a" + BS + "b" + BS + ".c",
  "C:" + BS + "a" + BS + BS + ".b",
  "C:" + BS + " .x",
  "C:" + BS + "a" + BS + ".b" + BS + ".c",
  "C:" + BS + "a b" + BS + ".c",
  "x C:" + BS + "a" + BS + ".b",
  "> C:" + BS + "a" + BS + ".b",
  "    C:" + BS + "a" + BS + ".b",
  "http://C:" + BS + "a" + BS + ".b",
  "C:" + BS + "a" + BS + "#x",
  "C:" + BS + "a" + BS + "=x",
  "C:" + BS + "a" + BS + "?x",
  "C:" + BS + "a" + BS + ".." + BS + ".x",
  "C:/a" + BS + ".b",
  "1:" + BS + "a" + BS + ".b",
  "`C:" + BS + "a" + BS + ".b` C:" + BS + "a" + BS + ".b",
  "C:" + BS + "a" + BS + "`.b`",
  "C:" + BS + "a" + BS,
  "\ud83d\ude00\"" + BS + '"',
  '"' + BS + '"\ud83d\ude00',
  "C:" + BS + "\ud83d\ude00" + BS + ".x",
  "\u00e9(" + BS + ")",
  "\u3000(" + BS + ")",
  "C:" + BS + "caf\u00e9" + BS + "_x",
  "a\u00a0C:" + BS + "a" + BS + ".b",
  'a\n\t"' + BS + '"',
  '://"' + BS + '"',
  "%A%x" + BS + ".y",
  "C:" + BS + "a`x`" + BS + ".b",
  "C:" + BS + "a" + BS + "$" + BS + ".b",
  // CC 2.1.334: a kept separator's leading `_` run is escaped, never `*`.
  "See C:" + BS + "repo" + BS + "src" + BS + "__tests__" + BS + "a.ts here.",
  "C:" + BS + "proj" + BS + "pkg" + BS + "__init__.py",
  "C:" + BS + "a" + BS + "__tests__" + BS + "__snapshots__" + BS + "x.snap",
  "C:" + BS + "a" + BS + "___x",
  "C:" + BS + "a" + BS + "_*x",
  "C:" + BS + "a" + BS + "__",
  "C:" + BS + "a" + BS + "_" + BS + "_x",
  "see *D:" + BS + "repo" + BS + "_* now",
  "see **D:" + BS + "out" + BS + "_** now",
  "src" + BS + "__tests__" + BS + "x",
  "> C:" + BS + "a" + BS + "__x",
  "this is __bold__ text",
  "snake" + BS + "_case",
  "a__b__c",
  BS + "_" + BS + "_init" + BS + "_" + BS + "_",
];

const backslashGen = [];
const openers = ['"', "'", "(", "[", "{", "<", "x"];
const closers = ['"', "'", ")", "]", "}", ">", "x"];
for (const pre of ["", "a"]) {
  for (const o of openers) for (const c of closers) backslashGen.push(`${pre}${o}${BS}${c}`);
}
const pairs = [['"', '"'], ["'", "'"], ["(", ")"], ["[", "]"], ["{", "}"], ["<", ">"]];
for (const pre of ["", "a", " ", "=", "]", BS, "> ", "    ", "`", "*"]) {
  for (const [o, c] of pairs) for (const post of ["", "(", "x"]) backslashGen.push(`${pre}${o}${BS}${c}${post}`);
}
const leads = ["", "*", '("'];
const starts = ["C:" + BS, BS + BS + "srv" + BS, "%APPDATA%" + BS, "~" + BS, "." + BS, ".." + BS, "..." + BS, "C:/", "x" + BS];
const segs = [".claude", "_build", "__tests__", "_*x", "-x", "$x", "#x", "@x", "~x", "!x", "+x", "&x", "%x", "=x", "?x", "a"];
for (const l of leads) {
  for (const s of starts) {
    for (const g of segs) {
      backslashGen.push(`${l}${s}${g}`);
      backslashGen.push(`${l}${s}dir${BS}${g}`);
    }
  }
}

// ------------------------------------------------------------- user prompt

const userPrompt = [
  "",
  "plain",
  "2*3 and \"" + BS + "\"",
  "src/**/*.ts in C:" + BS + "repo" + BS + "_build",
  BS + "*not*" + BS + "* 2*3",
  "`2*3 " + BS + "` 2*3 (" + BS + ")",
  FENCE + "\n2*3 (" + BS + ")\n" + FENCE + "\n2*3 (" + BS + ")",
  "> 2*3 (" + BS + ")",
  "    2*3 (" + BS + ")",
  "x.*y " + BS + BS + " *a*",
  "**bold** " + BS + "_x " + BS + "( " + BS + ")",
  "2*" + BS + "*3",
  "a*" + BS + ")",
];

// ----------------------------------------------------------------- nesting

const nestingHand = [
  "",
  "plain text",
  "> x",
  ">x",
  "> > x",
  ">>>> x",
  "- x",
  "-x",
  "-",
  "- ",
  "-\tx",
  "* x",
  "+ x",
  "*x*",
  "1. x",
  "1) x",
  "1.x",
  "1.",
  "123456789. x",
  "1234567890. x",
  "12345678901) x",
  "1 x",
  "  - x",
  "   - x",
  "    - x",
  "\t- x",
  "\t\t- x",
  " \t- x",
  "  x",
  "- - - x",
  "- > 1. > * x",
  "> - > 1. x",
  ">\t>\tx",
  "-\t-\tx",
  "1.\t1)\tx",
  "> x\r\n> > y\r\n",
  "a\n> b\n> > c\n> d",
  FENCE + "\n> > > > >\n" + FENCE + "\n> x",
  FENCE + "\n> > > > >",
  "~~~\n> > >\n" + FENCE + "\n> > >\n~~~\n> x",
  "~~~~\n> > >\n~~~\n> > >\n~~~~~\n> x",
  "``\n> > >",
  "> " + FENCE + "\n> > > > > >\n> " + FENCE + "\n> x",
  "- " + FENCE + "ts\n> > > > > >\n" + FENCE + "\n> > x",
  "    " + FENCE + "\n> > > >\n    " + FENCE,
  "-" + FENCE + "\n> > >",
  "> ~~~ x\n> > >\n~~~",
  "- - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - - -",
];

const nestingGen = [];
for (const k of [1, 2, 31, 32, 33, 63, 64, 65, 66, 128, 3000]) {
  nestingGen.push(">".repeat(k) + " x");
  nestingGen.push("> ".repeat(k) + "x");
  nestingGen.push("1. ".repeat(k) + "x");
  nestingGen.push("- ".repeat(k) + "x");
}
const list = (levels, unit, marker) =>
  Array.from({ length: levels }, (_, l) => unit.repeat(l) + marker + " item " + l).join("\n");
for (const k of [1, 32, 33, 63, 64, 65, 66, 120]) {
  nestingGen.push(list(k, "  ", "-"));
  nestingGen.push(list(k, "  ", "1."));
  nestingGen.push(list(k, "  ", "1)"));
}
for (const k of [31, 32, 33, 70]) {
  nestingGen.push(list(k, "    ", "-"));
  nestingGen.push(list(k, "\t", "*"));
}
for (const k of [63, 64, 65, 70]) {
  nestingGen.push(FENCE + "\n" + ">".repeat(k) + " x\n" + FENCE + "\nafter");
  nestingGen.push("> " + FENCE + "\n" + ">".repeat(k) + " x\n> " + FENCE + "\n> > y");
  nestingGen.push(">".repeat(k) + " " + FENCE + "\n" + ">".repeat(k + 5) + " x");
  nestingGen.push("text\n\n" + list(k, "  ", "+") + "\n\nmore text");
}

// ----------------------------------------------------------------- compact

const OPEN = "<tools-used-before-summary>";
const CLOSE = "</tools-used-before-summary>";
const compactHand = [
  "",
  "Summary: plain",
  `${OPEN}Bash, Edit, Read${CLOSE}\nSummary: done`,
  `${OPEN}${CLOSE}\nSummary: none ran`,
  `${OPEN}${CLOSE}Summary: same line`,
  `${OPEN}Bash, Bash,Read ,  , Edit,Read${CLOSE}\nS`,
  `${OPEN}\tBash\t,\u00a0Edit\u00a0,\u3000Read${CLOSE}\nS`,
  `${OPEN}A,B${CLOSE}\r\nSummary`,
  `${OPEN}A,B${CLOSE} \t \r\nSummary`,
  `${OPEN}A,B${CLOSE}\rX`,
  `${OPEN}A,B${CLOSE}\n\nSummary`,
  `${OPEN}A,B${CLOSE}\n\r\nSummary`,
  `Marker line\n${OPEN}A, B${CLOSE}\nSummary: x`,
  `before ${OPEN}A${CLOSE} after`,
  `${OPEN}A${CLOSE}\n${OPEN}B${CLOSE}\nS`,
  `${OPEN}A<B${CLOSE}\nS`,
  `${OPEN}A<x> ${OPEN}B${CLOSE}\nS`,
  `${OPEN}A, B`,
  `${OPEN}A,\nB${CLOSE}\nS`,
  `${OPEN}Bash,,,${CLOSE}`,
  `${OPEN},,,${CLOSE}`,
  `${OPEN}   ${CLOSE}`,
  `<TOOLS-USED-BEFORE-SUMMARY>A</TOOLS-USED-BEFORE-SUMMARY>\nS`,
  `${OPEN}A</tools-used-before-summar>\nS`,
  `${OPEN}${OPEN}A${CLOSE}\nS`,
  `<tools-used-before-summary >A${CLOSE}\nS`,
  `${OPEN}mcp__srv__tool, Task, caf\u00e9, \ud83d\ude00${CLOSE}\nS`,
  `${OPEN}a, A, a ${CLOSE}`,
  `${OPEN}\ufeffBash\ufeff, \u0085Edit\u0085,\u2028Read${CLOSE}\nS`,
  `x${OPEN}A${CLOSE}`,
  `${CLOSE}${OPEN}A${CLOSE}y`,
];

// --------------------------------------------------------------------- run

const sections = {
  keepLiteralAsterisks: uniq([...asteriskHand, ...asteriskGen]).map((s) => ({ in: s, out: keepLiteralAsterisks(s) })),
  preserveLoneBackslashes: uniq([...backslashHand, ...backslashGen]).map((s) => ({
    in: s,
    out: preserveLoneBackslashes(s),
  })),
  userPrompt: uniq([...userPrompt, ...asteriskHand, ...backslashHand]).map((s) => ({
    in: s,
    out: preserveLoneBackslashes(keepLiteralAsterisks(s)),
  })),
  markdownNesting: uniq([...nestingHand, ...nestingGen]).map((s) => ({
    in: s,
    depth: markdownNestingDepth(s),
    depth64: markdownNestingDepth(s, MAX_MARKDOWN_NESTING),
    tooDeep: isMarkdownTooDeep(s),
  })),
  splitCompactSummaryTools: uniq(compactHand).map((s) => {
    const { tools, body } = splitCompactSummaryTools(s);
    return { in: s, tools, body };
  }),
};

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
