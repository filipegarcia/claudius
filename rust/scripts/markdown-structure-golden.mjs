#!/usr/bin/env node
// Golden fixture for the transcript's markdown parse (I45a): the mdast the
// TS pipeline builds for the texts markdown-rs 1.0.0 panics on, and for a
// sample of markdown_panic.rs's generated texts, so the native parse
// (markdown-rs 1.0.0 with upstream PR wooorm/markdown-rs#267, vendored in
// rust/app/vendor/markdown-1.0.0) is checked against it. And (U22f2e) the
// tables after a head row that ends in `|` and a lazy or container-opening
// line, which 1.0.0 read as paragraphs (issue wooorm/markdown-rs#298, fixed
// in the vendored copy), with generated texts of table and container
// pieces.
//
// The parser is what components/chat/Markdown.tsx hands react-markdown:
// unified + remark-parse with remark-gfm `{ singleTilde: false }` and
// remark-math (mdast-util-from-markdown over micromark), run with the
// options of the native parse it is compared with
// (claudius_chat::markdown_a11y::parse_options, gpui-base's with
// `raw_html(false)`): raw HTML off (micromark's `htmlFlow` / `htmlText`
// disabled, as markdown-rs's `html_flow` / `html_text`), and single-dollar
// inline math at both parsers' default.
//
//   node rust/scripts/markdown-structure-golden.mjs     (node@22)
//
// Re-runs itself twice with HOME in a temp dir; both recordings must agree
// byte for byte.
//
// Each case is { in, tree }. `tree` is the mdast without positions, one
// node as `type(fields)[children]` (see `tree` below; the Rust test builds
// the same string from markdown-rs's `Node`). `texts` is markdown_panic.rs's
// `PANICKING` list, in order; `generated` is the first `count` texts of its
// `generated_texts_never_panic_through_the_fixed_paths` (the same xorshift,
// seed and pieces; each step draws a text and a tail, only the text is
// kept).
// `tables` (U22f2e): `texts` are handwritten, each case also with `cells`,
// its tables' rows' cells as text (mdast-util-to-string's), what the
// native view draws and the accessibility nodes name; `cases` are the first
// `count` texts of TABLE_PIECES drawn by the same xorshift from `seed`
// (the Rust tests read them from here, not drawing them again).
// `cjkUrls` (CC 2.1.353): handwritten texts with CJK text glued to an
// autolink's port, through the pipeline with Markdown.tsx's
// `remarkCjkUrlBoundary` (lib/shared/cjk-url-boundary.ts) run after
// remark-gfm, as react-markdown runs it (`run` after `parse`); each case
// also with `links`, its links' `[url, text]`. Replayed through
// claudius_chat::markdown_a11y::parse, which splits them as gpui-base does.
// The file is ASCII, every other code unit written as a `\u` escape.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/markdown_structure_golden.json
// and replayed by app/crates/claudius-chat/tests/markdown_panic.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/markdown_structure_golden.json");

if (!process.env.MARKDOWN_STRUCTURE_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "markdown-structure-golden-")));
    try {
      const r = spawnSync(process.execPath, ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)], {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 26,
        env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", MARKDOWN_STRUCTURE_GOLDEN_CHILD: root },
      });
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
  console.log(
    `wrote ${out.slice(repo.length + 1)}: ${fixture.texts.length} texts, ` +
      `${fixture.generated.cases.length} generated, ${fixture.tables.texts.length} table texts, ` +
      `${fixture.tables.cases.length} generated table texts, ${fixture.cjkUrls.length} CJK URL texts (stable)`,
  );
  process.exit(0);
}

const ROOT_DIR = process.env.MARKDOWN_STRUCTURE_GOLDEN_CHILD;

const { unified } = await import("unified");
const { default: remarkParse } = await import("remark-parse");
const { default: remarkGfm } = await import("remark-gfm");
const { default: remarkMath } = await import("remark-math");
const { remarkCjkUrlBoundary } = await import(join(repo, "lib/shared/cjk-url-boundary.ts"));

/** The native parse's `html_flow = false` / `html_text = false`. */
function noRawHtml() {
  const data = this.data();
  (data.micromarkExtensions || (data.micromarkExtensions = [])).push({
    disable: { null: ["htmlFlow", "htmlText"] },
  });
}

const processor = unified().use(remarkParse).use(remarkGfm, { singleTilde: false }).use(remarkMath).use(noRawHtml);
/** With Markdown.tsx's CC 2.1.353 transformer after remark-gfm. */
const cjkProcessor = unified()
  .use(remarkParse)
  .use(remarkGfm, { singleTilde: false })
  .use(remarkCjkUrlBoundary)
  .use(remarkMath)
  .use(noRawHtml);

const str = (v) => JSON.stringify(v);
const opt = (v) => (v == null ? "null" : str(v));

/** A node without positions: `type(fields)[children]`. */
function tree(n) {
  let s;
  switch (n.type) {
    case "list":
      s = `list(ordered=${!!n.ordered},start=${n.start == null ? "null" : n.start},spread=${!!n.spread})`;
      break;
    case "listItem":
      s = `listItem(spread=${!!n.spread},checked=${n.checked == null ? "null" : n.checked})`;
      break;
    case "code":
      s = `code(lang=${opt(n.lang)},meta=${opt(n.meta)},value=${str(n.value)})`;
      break;
    case "math":
      s = `math(meta=${opt(n.meta)},value=${str(n.value)})`;
      break;
    case "text":
    case "inlineCode":
    case "inlineMath":
    case "html":
      s = `${n.type}(${str(n.value)})`;
      break;
    case "heading":
      s = `heading(${n.depth})`;
      break;
    case "definition":
      s = `definition(${str(n.identifier)},${str(n.url)})`;
      break;
    case "footnoteDefinition":
    case "footnoteReference":
      s = `${n.type}(${str(n.identifier)})`;
      break;
    default:
      s = n.type;
  }
  if (n.children && n.children.length) s += `[${n.children.map(tree).join(",")}]`;
  return s;
}

const parse = (text) => ({ in: text, tree: tree(processor.parse(text)) });

// markdown_panic.rs's `PANICKING`.
const FENCE = "```";
const texts = [
  `1. ${FENCE}\n-`,
  `- ${FENCE}\n1. step`,
  `1. Apply this:\n\n   ${FENCE}diff\n- a\n+ b\n   ${FENCE}`,
  `1. a\n   ${FENCE}\n- b`,
  "1. $$\n-",
  "[a]: b\n- \na\n=",
  "[a]: ba\n- \n   a$$* \n- \n   - ",
];

// markdown_panic.rs's `Rng` and `generated`.
const PIECES = [
  "- ", "1. ", "* ", "+ ", "2) ", "> ", FENCE, "~~~", "$$", "   ", "  ", " ", "\n", "\n\n",
  "a", "a\n", "step ", "# ", "=", "---", "\n- ", "\n1. ", "\n> ", "\n   ", "[a]: b",
  "[^1]: ", "\\", "`", "*", "<div>",
];
const SEED = 0x9e3779b97f4a7c15n;
const MASK = (1n << 64n) - 1n;
let state = SEED;
function next() {
  state ^= (state << 13n) & MASK;
  state ^= state >> 7n;
  state ^= (state << 17n) & MASK;
  return state;
}
function generated() {
  const len = 1 + Number(next() % 12n);
  let s = "";
  for (let i = 0; i < len; i++) s += PIECES[Number(next() % BigInt(PIECES.length))];
  return s;
}
const COUNT = 2000;
const corpus = [];
for (let i = 0; i < COUNT; i++) {
  corpus.push(generated());
  generated(); // the tail
}

// U22f2e: a head row that ends in `|`, then a lazy line or one that opens a
// container (or a blank line after a quote or an item: lazy too), then a
// table whose head row starts with `|`: micromark makes it a table,
// markdown-rs 1.0.0 a paragraph.
const TABLE_TEXTS = [
  // A quote's last line, a blank line.
  "> x |\n\n| a |\n|-",
  // A lazy line in a quote.
  "> x\n| a |\n\n| a |\n|-",
  // A line before one that opens a quote, or a list.
  "a |\n> # q\n\n| b |\n|-",
  "a |\n- b\n\n| c |\n|-",
  // A heading between, a body row.
  "> x |\n\n# h\n\n| b |\n|-|\n| 1 |\n",
  // In an item: a quote's last line, a rule between.
  "1. a\n\n   > b |\n\n   ---\n\n   | c |\n   |-",
  // A nested quote's lazy line, two columns.
  "> > x |\n> y\n\n| a | b |\n|---|---|\n| 1 | 2 |",
  // A lazy line in an item; the next item's line.
  "- a |\nb\n\n| c |\n|-",
  "- a |\n- b\n\n| c |\n|-",
  // The table after it in a quote, in an item.
  "> x |\n\n> | a |\n> |-",
  "- x |\n\n- | a |\n  |-",
  // A table between (1.0.0 made the second one a table, not the first).
  "> x |\n\n| a |\n|-|\n\n| b |\n|-|\n",
  // Deep in a list (the a11y split's random texts' first find, U22f2b).
  "- > 1. nested\n\n- > a $b$ c\n  > [link\n  > [ ] task\n| a |\n- > $$\n  >\n  > *emph\n  >\n  >\n\n- > ~~~\n- > | a |\n  > |---|\n[ ] task",
];

/** Text of a node's leaves, as mdast-util-to-string joins them. */
function plain(n) {
  if (typeof n.value === "string") return n.value;
  return (n.children || []).map(plain).join("");
}

/** Each table's rows' cells as text, in document order. */
function cells(n, out = []) {
  if (n.type === "table") out.push(n.children.map((row) => row.children.map(plain)));
  else for (const c of n.children || []) cells(c, out);
  return out;
}

const TABLE_PIECES = [
  "| a |", "| a | b |", "a |", "| a", "a | b", "|", "|-|", "|---|---|", "| - |", "-|-",
  ":-", "> ", "- ", "1. ", "   ", "  ", "\n", "\n", "\n\n", "x", "# ", "---", "\n> ",
  "\n- ", "\n| a |\n|-|",
];
const TABLE_SEED = 0x022f2e5eed000001n;
const TABLE_COUNT = 2000;
state = TABLE_SEED;
const tableCorpus = [];
for (let i = 0; i < TABLE_COUNT; i++) {
  const len = 1 + Number(next() % 14n);
  let s = "";
  for (let k = 0; k < len; k++) s += TABLE_PIECES[Number(next() % BigInt(TABLE_PIECES.length))];
  tableCorpus.push(s);
}

// CC 2.1.353: CJK text glued to an autolink's port.
const CJK_TEXTS = [
  "\u30b5\u30fc\u30d0\u30fc\u306f http://localhost:3000\u3067\u52d5\u3044\u3066\u3044\u307e\u3059",
  "open http://localhost:5173\uc744 \ud655\uc778\ud558\uc138\uc694",
  "https://example.com:443\u3002",
  "\u6253\u5f00 http://localhost:5173\uff0c\u7136\u540e\u5237\u65b0",
  "see http://localhost:3000/\u4e2d\u6587 now",
  "http://localhost:3000?q=\u4e2d\u6587",
  "[docs](http://localhost:3000)\u3067\u78ba\u8a8d",
  "[x](http://localhost:3000\u3067)",
  "\u898b\u3066 www.example.com:3000\u3067",
  "<http://localhost:3000\u3067>",
  "`http://localhost:3000\u3067` \u306f\u30b3\u30fc\u30c9",
  "http://localhost:3000\u3068 http://localhost:4000\u3067",
  "x http://user:pass@host:3000\u3067",
  "- \u9805\u76ee http://localhost:3000\u3067\u78ba\u8a8d\n- **\u592a\u5b57 http://localhost:8000\u3067\u3059**",
  "> \u5f15\u7528 http://127.0.0.1:8080\uc5d0\uc11c",
  "| a |\n|---|\n| http://localhost:3000\u3067 |",
  "http://localhost:\uff13\u3067",
  "http://localhost:3000",
];

function toText(n) {
  return n.type === "text" || n.type === "inlineCode" ? n.value : (n.children ?? []).map(toText).join("");
}
function links(n, out = []) {
  if (n.type === "link") out.push([n.url, toText(n)]);
  for (const c of n.children ?? []) links(c, out);
  return out;
}

const fixture = {
  texts: texts.map(parse),
  generated: { seed: `0x${SEED.toString(16)}`, cases: corpus.map(parse) },
  tables: {
    texts: TABLE_TEXTS.map((text) => ({ ...parse(text), cells: cells(processor.parse(text)) })),
    seed: `0x${TABLE_SEED.toString(16)}`,
    cases: tableCorpus.map(parse),
  },
  cjkUrls: CJK_TEXTS.map((text) => {
    const root = cjkProcessor.runSync(cjkProcessor.parse(text));
    return { in: text, tree: tree(root), links: links(root) };
  }),
};

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify(fixture, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
