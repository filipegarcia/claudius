#!/usr/bin/env node
// Golden fixture for the transcript's markdown parse (I45a): the mdast the
// TS pipeline builds for the texts markdown-rs 1.0.0 panics on, and for a
// sample of markdown_panic.rs's generated texts, so the native parse
// (markdown-rs 1.0.0 with upstream PR wooorm/markdown-rs#267, vendored in
// rust/app/vendor/markdown-1.0.0) is checked against it.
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
      const r = spawnSync(process.execPath, ["--no-warnings", fileURLToPath(import.meta.url)], {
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
      `${fixture.generated.cases.length} generated (stable)`,
  );
  process.exit(0);
}

const ROOT_DIR = process.env.MARKDOWN_STRUCTURE_GOLDEN_CHILD;

const { unified } = await import("unified");
const { default: remarkParse } = await import("remark-parse");
const { default: remarkGfm } = await import("remark-gfm");
const { default: remarkMath } = await import("remark-math");

/** The native parse's `html_flow = false` / `html_text = false`. */
function noRawHtml() {
  const data = this.data();
  (data.micromarkExtensions || (data.micromarkExtensions = [])).push({
    disable: { null: ["htmlFlow", "htmlText"] },
  });
}

const processor = unified().use(remarkParse).use(remarkGfm, { singleTilde: false }).use(remarkMath).use(noRawHtml);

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

const fixture = {
  texts: texts.map(parse),
  generated: { seed: `0x${SEED.toString(16)}`, cases: corpus.map(parse) },
};

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify(fixture, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
