#!/usr/bin/env node
// Golden fixture for the chat transcript's math (U05b): which TeX
// components/chat/Markdown.tsx typesets, and the box KaTeX gives it.
//
//   lib/shared/math-delimiters.ts  normalizeMathDelimiters, hasPathologicalDollarRuns
//   remark-parse + remark-gfm + remark-math { singleDollarTextMath: false }
//   rehype-katex's options -> katex.renderToString (node only, no browser),
//     from the `katex` rehype-katex itself resolves (its nested 0.16.x copy,
//     which Markdown.tsx renders with; the root's `katex` only supplies the
//     CSS)
//
//   node rust/scripts/markdown-math-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` imports, twice; both recordings must
// agree byte for byte.
//
// Sections (each a list):
//   rules: { in, mathOn, normalized, nodes: [{ display, value, error }] }
//     `mathOn` is `!hasPathologicalDollarRuns(in)`; `normalized` is what
//     react-markdown parses (normalizeMathDelimiters when mathOn); `nodes`
//     are the math nodes rehype-katex renders, in document order: remark-math's
//     inlineMath (display false) and math (display true), and a ```math code
//     block (display true, rehype-katex's `language-math`); `error` is whether
//     KaTeX throws on it with rehype-katex's options (it then shows the source
//     in errorColor, `var(--muted)`, titled with the message).
//   errors: { tex, display, error }: whether KaTeX throws on TeX at the
//     edge of what it accepts (rehype-katex then shows the source).
//   katex: { tex, display, height, depth, error }: the box of
//     `katex.renderToString(tex, opts)` read from its struts (each `.base`'s
//     strut, `katex-strut` from 0.19, is `height + depth` em tall, `vertical-align: -depth`): the
//     formula's height and depth in em of the math font size.
// The file is ASCII, every other code unit written as a `\u` escape.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/markdown_math_golden.json
// and replayed by app/crates/claudius-chat/tests/math_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/markdown_math_golden.json");

if (!process.env.MARKDOWN_MATH_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "markdown-math-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", MARKDOWN_MATH_GOLDEN_CHILD: root },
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

const ROOT_DIR = process.env.MARKDOWN_MATH_GOLDEN_CHILD;

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const REHYPE_KATEX = ${JSON.stringify(import.meta.resolve("rehype-katex"))};
export async function resolve(spec, ctx, next) {
  // katex as rehype-katex imports it (its own dependency, not the root's).
  if (spec === "katex@rehype-katex") return next("katex", { ...ctx, parentURL: REHYPE_KATEX });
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

const { normalizeMathDelimiters, hasPathologicalDollarRuns, MAX_LONG_DOLLAR_RUNS } = await import(
  join(repo, "lib/shared/math-delimiters.ts")
);
const { unified } = await import("unified");
const { default: remarkParse } = await import("remark-parse");
const { default: remarkGfm } = await import("remark-gfm");
const { default: remarkMath } = await import("remark-math");
const { default: katex } = await import("katex@rehype-katex");

if (MAX_LONG_DOLLAR_RUNS !== 16) throw new Error(`MAX_LONG_DOLLAR_RUNS is ${MAX_LONG_DOLLAR_RUNS}: update the port`);

/** Markdown.tsx's REHYPE_MATH options (rehype-katex's first, throwing, try). */
const KATEX = { throwOnError: true, strict: "ignore", errorColor: "var(--muted)", output: "htmlAndMathml", trust: false, maxSize: 20 };

function katexError(value, displayMode) {
  try {
    katex.renderToString(value, { ...KATEX, displayMode });
    return false;
  } catch {
    return true;
  }
}

const processor = unified().use(remarkParse).use(remarkGfm).use(remarkMath, { singleDollarTextMath: false });

function mathNodes(markdown) {
  const tree = processor.runSync(processor.parse(markdown));
  const nodes = [];
  const walk = (n) => {
    if (n.type === "inlineMath") nodes.push({ display: false, value: n.value });
    else if (n.type === "math") nodes.push({ display: true, value: n.value });
    else if (n.type === "code" && n.lang === "math") nodes.push({ display: true, value: n.value });
    for (const c of n.children ?? []) walk(c);
  };
  walk(tree);
  return nodes.map((m) => ({ ...m, error: katexError(m.value, m.display) }));
}

/** Unique inputs, first occurrence kept. */
function uniq(list) {
  return [...new Set(list)];
}

const BS = "\\";
const FENCE = "```";
const D = "$";
const DD = "$$";

// ------------------------------------------------------------------- rules

const rulesHand = [
  "",
  "plain text",
  // currency and shell: never math
  "$5 and $10",
  "$5-$10",
  "costs $5, or $10 with tax",
  "US$5 and US$6",
  "$HOME/$PATH",
  "${OUT_DIR}/${NAME}.log",
  "$(pwd)/$(ls)",
  "$ x $",
  "$x $",
  "$ x$",
  "a$x$",
  "$x$a",
  "1$x$",
  "$x$1",
  "$x",
  "x$",
  "$",
  "$$",
  "$$$",
  // single-dollar math the Pandoc rule promotes
  "$x$",
  "$x^2$ and $y_1$",
  "the value $x$.",
  "($x$)",
  "$x$\n$y$",
  "$a+b$ is $c$",
  "$x$$y$",
  "$x\\$y$",
  "$x\n$",
  // escaped dollars
  BS + "$5 and " + BS + "$10",
  BS + "$x$",
  "$x" + BS + "$",
  BS + BS + "$x$",
  // code is never math
  "`$x$` and $y$",
  "``$x$`` $y$",
  "` $x$ `",
  "`unclosed $x$",
  FENCE + "\n$x$\n" + FENCE,
  FENCE + "sh\necho $HOME $x$\n" + FENCE,
  FENCE + "\n$x$",
  "~~~\n$$x$$\n~~~\n$y$",
  "    $x$ indented code",
  "para\n\n    $$x$$\n\nafter $y$",
  // double dollars: inline and display
  "$$x$$",
  "text $$x^2$$ text",
  "a $$x$$ b $$y$$ c",
  "$$x$$$$y$$",
  "$$$x$$$",
  "$$x$",
  "$$x",
  "$$\nx^2\n$$",
  "$$\na\nb\n$$",
  "before\n$$\nx\n$$\nafter",
  "$$\n\\frac{a}{b}\n$$\n\ntext",
  "$$ x^2 $$",
  "$$\n$$",
  "$$\nunclosed",
  "$$math meta\nx\n$$",
  "$$\na $b *c* d$ e",
  "$$\na $b *c* d$ e\n$$\nafter $f *g* h$",
  "> $$\n> a $b *c* $\n> $$",
  "$$x$$ then $a `b` c$",
  // LaTeX delimiters
  BS + "(x^2" + BS + ")",
  "inline " + BS + "(a+b" + BS + ") here",
  BS + "(see above" + BS + ")",
  BS + "(1" + BS + ")",
  BS + "(a\nb" + BS + ")",
  BS + "[Done" + BS + "]",
  BS + "[1" + BS + "]",
  BS + "[1-3" + BS + "]",
  BS + "[x=1" + BS + "]",
  BS + "[\nx^2 + y^2\n" + BS + "]",
  "text " + BS + "[x=1" + BS + "] more",
  BS + "[a+b" + BS + "]",
  BS + "[x",
  BS + "(x",
  BS + "(a" + BS + ") and " + BS + "(b" + BS + ")",
  "- item " + BS + "[x^2" + BS + "]",
  "> " + BS + "[\n> x^2\n> " + BS + "]",
  "1. " + BS + "[\n   a_1\n   " + BS + "]",
  // word characters, list markers and quotes around the delimiters
  "_$x$",
  "$x$_",
  "a_$x$ b",
  "-" + BS + "[x=1" + BS + "]",
  "1." + BS + "[x=1" + BS + "]",
  "123456789. " + BS + "[x=1" + BS + "]",
  "1234567890. " + BS + "[x=1" + BS + "]",
  "  * " + BS + "[x=1" + BS + "]",
  ">" + BS + "[x=1" + BS + "]",
  "> > " + BS + "[\n> > a+b\n> > " + BS + "]",
  ">\t" + BS + "[\n>\ta+b\n>\t" + BS + "]",
  BS + "(a+b\nc" + BS + ")",
  BS + "( " + BS + ")",
  BS + "[ \n " + BS + "]",
  // containers
  "- $x$ item",
  "> $x$ quote",
  "**$x$** bold",
  "*$x$* em",
  "[$x$](http://a.com)",
  "| a | b |\n|---|---|\n| $x$ | $$y$$ |",
  "# Heading $x^2$",
  "~~$x$~~",
  // fenced math
  FENCE + "math\nx^2\n" + FENCE,
  FENCE + "math\n" + BS + "frac{1}{2}\n" + FENCE,
  FENCE + "latex\nx^2\n" + FENCE,
  // single dollars around double: remark-math pairs only same-size runs
  "$a $$b$$ c$",
  "costs $5, formula $$x^2$$ and $3",
  "$5 then $$\\alpha$$ then $6",
  "$$x$$ $5 and $6",
  "x $ y $$z$$ w $ v",
  // invalid TeX
  "$$\\frac{1}{$$",
  "$\\frac{1}{0$",
  "$$\\undefinedcommand{x}$$",
  "$$\n\\begin{pmatrix} a \\\\ b\n$$",
  "$$x^^2$$",
  "$$\\left( x$$",
  "$$}$$",
  "$$\\href{http://x}{y}$$",
  // realistic replies
  "The roots are $x = \\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}$, so:\n\n$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$\n\nIt costs $5.",
  "Euler: " + BS + "(e^{i" + BS + "pi} + 1 = 0" + BS + ").\n\n" + BS + "[\n" + BS + "int_0^" + BS + "infty e^{-x^2}" + BS + ",dx = " + BS + "frac{" + BS + "sqrt{" + BS + "pi}}{2}\n" + BS + "]",
  "Matrix:\n\n$$\n\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\n$$",
  "Run `echo $HOME` then set $PATH.",
];

const rulesGen = [];
for (const pre of ["", "a", " ", "(", "1", BS]) {
  for (const open of [D, DD, BS + "(", BS + "["]) {
    for (const body of ["x", " x", "x ", "{x}", "(x)", "5"]) {
      for (const close of [D, DD, BS + ")", BS + "]"]) {
        for (const post of ["", "a", ".", " $1"]) rulesGen.push(`${pre}${open}${body}${close}${post}`);
      }
    }
  }
}

// Pathological dollar runs (CC 2.1.319): past 16 runs of 3+, no math.
const pathological = [
  "$$$ ".repeat(16) + "$x$",
  "$$$ ".repeat(17) + "$x$",
  "$$$$".repeat(17) + " $$y$$",
  "$$$ $$$$ ".repeat(9) + "$$z$$",
  "$$a$$ ".repeat(9),
];

// ------------------------------------------------------------------- katex

const formulas = [
  "x",
  "x^2",
  "x_i^2",
  "e^{i\\pi} + 1 = 0",
  "a_{i,j}^{(k)}",
  "\\frac{a}{b}",
  "\\frac{1}{1+\\frac{1}{x}}",
  "\\dfrac{a}{b} + \\tfrac{c}{d}",
  "\\sqrt{x}",
  "\\sqrt[3]{x^2+y^2}",
  "\\sqrt{\\frac{a}{b}}",
  "\\left( \\frac{a}{b} \\right)",
  "\\left[ x \\right]",
  "\\left\\{ \\frac{\\frac{a}{b}}{c} \\right\\}",
  "\\left| x \\right|",
  "\\left( \\sum_{i=1}^n a_i b_i \\right)^2",
  "\\left( \\sum_{i=1}^n a_i^2 \\right)\\left( \\sum_{i=1}^n b_i^2 \\right)",
  "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
  "\\begin{bmatrix} 1 & 0 & 0 \\\\ 0 & 1 & 0 \\\\ 0 & 0 & 1 \\end{bmatrix}",
  "\\begin{cases} x^2 & x \\ge 0 \\\\ -x & x < 0 \\end{cases}",
  "\\begin{aligned} a &= b + c \\\\ d &= e \\end{aligned}",
  "\\hat{x} + \\bar{y} + \\vec{v} + \\tilde{n} + \\dot{a}",
  "\\widehat{abc} + \\overline{xy}",
  "\\sum_{k=1}^{n} k^2",
  "\\int_0^\\infty e^{-x^2}\\,dx",
  "\\prod_{i=1}^{n} x_i",
  "\\lim_{x \\to 0} \\frac{\\sin x}{x}",
  "\\text{if } x > 0",
  "\\textbf{bold} + \\mathrm{d}x",
  "\\color{red}{x} + \\textcolor{blue}{y}",
  "\\mathbb{R}^n \\to \\mathcal{F}",
  "\\binom{n}{k}",
  "\\underbrace{a+\\cdots+a}_{n}",
  "\\nabla \\times \\mathbf{B} = \\mu_0 \\mathbf{J}",
  "\\alpha\\beta\\gamma\\Gamma\\Omega",
  "\\mathbb{P}(A \\mid B) = \\frac{\\mathbb{P}(B \\mid A)\\,\\mathbb{P}(A)}{\\mathbb{P}(B)}",
  // \left / \right, \middle and \binom in script styles (U05p): KaTeX
  // sizes the delimiter in em of the text size (traverseSequence).
  "x_{\\left( \\sum_i a_i \\right)}",
  "\\frac{\\left( \\sum_{i} x \\right)}{2}",
  "x^{y^{\\left( \\sum_i a \\right)}}",
  "x_{\\left| \\sum_i a \\right|}",
  "x_{\\left\\langle \\sum_i a \\right\\rangle}",
  "x_{\\left( a \\middle| \\sum_i b \\right)}",
  "x_{\\left[ \\begin{matrix} a \\\\ b \\\\ c \\\\ d \\end{matrix} \\right]}",
  "x^{\\binom{n}{k}}",
  // Boxes outside the first set (U05q).
  "\\xrightarrow{f}",
  "\\xrightarrow[g]{f}",
  "\\xRightarrow{\\int_0^1}",
  "\\href{http://x}{y}",
  "\\url{http://x}",
  "\\htmlClass{a}{b}",
  "\\cancel{x}",
  "\u4f60\u597d",
  "a \\\\ b",
  // \sqrt in script styles (U05z3): makeSqrtImage's surd and rule width.
  "x = \\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}",
  "\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}",
  "x^{\\sqrt{\\frac{a}{b}}}",
  "x^{\\sqrt{\\begin{matrix} a \\\\ b \\end{matrix}}}",
  "x^{\\sqrt{\\begin{matrix} a \\\\ b \\\\ c \\\\ d \\\\ e \\\\ f \\end{matrix}}}",
  "x^{x^{\\sqrt{\\frac{a}{b}}}}",
  "x^{x^{\\sqrt{\\rule{1pt}{0.45em}}}}",
  // em / ex / pt in scripts and under sizing commands (U05z2): calculateSize.
  "x^{\\rule{1em}{1em}}",
  "x^{x^{\\left(\\rule{0.1em}{0.68em}\\right)}}",
  "x^{\\rule{1ex}{1ex}}",
  "x^{x^{\\rule{1em}{1em}}}",
  "x^{\\rule{10pt}{10pt}}",
  "\\tiny \\rule{1em}{1em}",
  "\\large \\rule{10pt}{10pt}",
  // Sizing commands (U05z): sizeAtStyle, getGlobalMetrics, delimiters at the
  // base size (styleWrap).
  "\\large x_{\\sum_i a_i}",
  "\\large \\left( x \\right)",
  "\\large \\binom{a}{b}",
  "\\large x_{\\left( \\sum_i a_i \\right)}",
  "\\huge x^{\\left| \\sum_i a \\right|}",
  "\\small x_{\\left( \\frac{a}{b} \\right)}",
  "\\Large \\left( \\sum_i a_i \\right)",
  "\\tiny \\left( \\begin{matrix} a \\\\ b \\\\ c \\end{matrix} \\right)",
  "\\tiny \\frac{a}{b}",
  "\\Huge x^{y^z}",
  "\\footnotesize x^{y^z}",
  "\\large \\sum_{i=1}^n a_i",
  "\\Large {ab}^{c}",
  "\\large x^{\\small y}",
  "\\large {\\scriptstyle x^2}",
  "\\large \\xrightarrow{f}",
  // \big and friends (U05z4): makeSizedDelim at the base size.
  "\\Bigg| x \\Bigg|",
  "x^{\\big(}",
  "x_{\\bigg\\{}",
  "x^{\\Big\\|}",
  "\\large \\big( x \\big)",
  "\\tiny \\bigg\\langle x \\bigg\\rangle",
  // Gaps unrelated to sizing (U05z6): underline's vlist, the \dddot macro
  // (\overset), op.js's baseShift for a one-symbol \mathop, \smash, and a
  // stacked paren's SVG past its viewBox.
  "\\underline{x}",
  "\\large \\underline{x}",
  "\\dddot{x}",
  "\\mathop{x}\\limits_a^b",
  "\\smash{x^2}",
  "x_{\\left( \\begin{matrix} a \\\\ b \\\\ c \\\\ d \\end{matrix} \\right)}",
];

// Display-only formulas (KaTeX rejects them inline): their display box.
const displayFormulas = ["\\begin{CD} A @>a>> B \\end{CD}"];

// TeX at the edge of what KaTeX accepts (with the transcript's options),
// for whether RaTeX rejects the same: environments, extensions, `trust`,
// macros, Unicode and malformed input.
const errorFormulas = [
  "x^",
  "x_",
  "{",
  "}",
  "\\frac{a}",
  "\\frac12",
  "\\sqrt[3]",
  "\\left(",
  "\\right)",
  "\\left( x",
  "\\middle| x",
  "a & b",
  "a \\\\ b",
  "$",
  "\\$",
  "x^{^2}",
  "x^2^3",
  "x_1_2",
  "\\notacommand",
  "\\begin{foo} x \\end{foo}",
  "\\begin{matrix} a & b \\end{pmatrix}",
  "\\begin{array}{cc} a & b \\\\ c & d \\end{array}",
  "\\begin{align} a &= b \\end{align}",
  "\\begin{aligned} a &= b \\end{aligned}",
  "\\begin{gathered} a \\\\ b \\end{gathered}",
  "\\begin{CD} A @>a>> B \\end{CD}",
  "\\tag{1} x",
  "\\label{eq} x",
  "\\operatorname{tr} A",
  "\\mathscr{L}",
  "\\xrightarrow{f}",
  "\\cancel{x}",
  "\\boxed{x}",
  "\\phantom{x}",
  "\\overset{a}{b}",
  "\\ce{H2O}",
  "\\pu{1 m}",
  "\\newcommand{\\R}{\\mathbb{R}} \\R",
  "\\def\\x{1} \\x",
  "\\verb|x|",
  "\\text{$x$}",
  "\\textcolor{#ff0000}{x}",
  "\\color{notacolor}{x}",
  "\\href{http://x}{y}",
  "\\url{http://x}",
  "\\includegraphics{x.png}",
  "\\htmlClass{a}{b}",
  "\\char\"41",
  "\\unicode{41}",
  "\\mathrm{\u03b1}",
  "\u4f60\u597d",
  "\\big( \\Bigg)",
  "\\rule{1em}{2em}",
  "\\kern1em x",
  "\\hspace{1em} x",
  "\\displaystyle \\sum",
  "\\limits",
  "\\sum\\limits_{i}",
  "x \\over y",
  "a \\choose b",
  "\\substack{a \\\\ b}",
  "\\not=",
  "\\mathbf{\\alpha}",
  "\\vec{}",
  "\\sqrt{}",
];

/** The formula's box from its struts: max height, max depth (em). */
function strutBox(html) {
  let height = 0;
  let depth = 0;
  const re = /<span class="(?:katex-)?strut" style="height:(-?[0-9.]+)em;(?:vertical-align:(-?[0-9.]+)em;)?"><\/span>/g;
  let m;
  let n = 0;
  while ((m = re.exec(html))) {
    n++;
    const total = Number(m[1]);
    const d = m[2] === undefined ? 0 : -Number(m[2]);
    height = Math.max(height, total - d);
    depth = Math.max(depth, d);
  }
  if (n === 0) throw new Error(`no strut in ${html.slice(0, 200)}`);
  return { height: Math.round(height * 1e4) / 1e4, depth: Math.round(depth * 1e4) / 1e4 };
}

const katexCases = [];
for (const [tex, modes] of [
  ...formulas.map((tex) => [tex, [true, false]]),
  ...displayFormulas.map((tex) => [tex, [true]]),
]) {
  for (const display of modes) {
    let html;
    let error = false;
    try {
      html = katex.renderToString(tex, { ...KATEX, displayMode: display, output: "html" });
    } catch {
      error = true;
    }
    katexCases.push(error ? { tex, display, height: 0, depth: 0, error } : { tex, display, ...strutBox(html), error });
  }
}

// --------------------------------------------------------------------- run

const sections = {
  rules: uniq([...rulesHand, ...rulesGen, ...pathological]).map((s) => {
    const mathOn = !hasPathologicalDollarRuns(s);
    const normalized = mathOn ? normalizeMathDelimiters(s) : s;
    return { in: s, mathOn, normalized, nodes: mathOn ? mathNodes(normalized) : [] };
  }),
  katex: katexCases,
  errors: uniq(errorFormulas).flatMap((tex) =>
    [true, false].map((display) => ({ tex, display, error: katexError(tex, display) })),
  ),
};

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ katexVersion: katex.version, sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
