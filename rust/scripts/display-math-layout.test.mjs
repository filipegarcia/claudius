// A display formula's block in headless Chromium (U05z7b), on static pages
// (no dev server): `node --test rust/scripts/display-math-layout.test.mjs`
// (node@22).
//
// The markup is the real Markdown.tsx with `math` (remark-math and
// rehype-katex, whose nested KaTeX 0.16.47 renders), drawn to static
// markup by react-dom/server as tool-cards-layout.test.mjs does (this file
// re-runs itself under `--experimental-transform-types` with the same
// resolve and load hooks). The page styles it with a KaTeX stylesheet (its
// fonts from its own `fonts/`), app/globals.css's `.katex` and
// `.katex-display` rules, in the reply's column
// (`text-[length:var(--chat-text)] leading-7`, 14px text) with
// tailwindcss's preflight.
//
// What it shows (U05z7b): `.katex-display > .katex > .katex-html` is a
// block, so its one line is at least the strut of `.katex`'s own font
// (KaTeX_Main at 1.21em, `line-height: 1.2`: 15 px above the baseline and
// 5.3125 below at 16.94 px per em), and each run of glyphs on that line
// (not in a `.vlist`) brings its own font's strut at its size (a
// KaTeX_Math italic letter reaches 1 px further down, KaTeX_Script 2 px,
// `{\Huge x}` far more). The line reaches past the struts only where
// KaTeX's box (its `.strut`s) does. Chromium rounds each font's hhea
// ascent and descent to a whole px, floors the line height to 1/64 px and
// the half-leading to a whole px. The block is that line plus `padding:
// 0.25em 0` of the 14px text, and `overflow-y: hidden` clips ink past it.
//
// Two stylesheets: rehype-katex's own KaTeX 0.16.47 one (`WANT`, KaTeX's
// boxes as KaTeX styles them, which the native port follows, U05z7c) and
// the root katex 0.19.0 one app/layout.tsx imports today (`WANT_APP`),
// whose renamed classes leave `.strut` an inline span lowered by the
// box's depth, so the line reaches that much below the root strut, and
// leave `\Huge` and `\scriptstyle` unsized.
// app/crates/claudius-chat/tests/math_display_line.rs holds the native
// lines to `WANT` (bar `\smash{\rule{0.5em}{2em}}`: KaTeX 0.16's smash is a
// `.vlist` table, which grows to a rule's CSS height).
// `DISPLAY_MATH_LAYOUT_DUMP=1` prints the numbers.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createRequire, register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");

/** The formulas: TeX as the reply writes it between `$$` lines. */
const FORMULAS = [
  "1+1=2",
  "x=1",
  "a",
  "x^2",
  "y_1",
  "\\frac{a}{b}",
  "\\sqrt{x}",
  "\\sum_{i=1}^n i",
  "\\int_0^1 f(x)\\,dx",
  "\\left( \\frac{a}{b} \\right)",
  "\\smash{x^2}",
  "\\frac{1}{2}",
  "(1)",
  "\\mathbb{R}",
  "\\mathcal{A}",
  "\\mathfrak{g}",
  "\\mathtt{x}",
  "\\mathsf{x}",
  "\\mathscr{L}",
  "\\boldsymbol{x}",
  "\\textit{x}",
  "\\sum",
  "\\big( x \\big)",
  "\\left( x \\right)",
  "{\\Huge x}",
  "{\\scriptstyle x}",
  "\\coloneqq",
  "\\mathop{\\Huge x}",
  "\\cancel{x}",
  "\\smash{\\rule{0.5em}{2em}}",
  "\\smash[b]{\\rule[-2em]{0.5em}{2em}}",
  "\\int_0^1 x\\,dx = \\tfrac12",
  "\\smash{y}",
  "\\smash y",
  "\\raisebox{0.5em}{$y$}",
  "\\overbrace{x}^{a}",
  "\\raisebox{-0.25em}{$y$}",
  "\\hat{x}",
  "\\begin{pmatrix} a \\\\ b \\end{pmatrix}",
];

// ------------------------------------------------------------ the markup

if (process.env.DISPLAY_MATH_LAYOUT_CHILD) {
  const hook = `
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from ${JSON.stringify(pathToFileURL(join(repo, "node_modules/typescript/lib/typescript.js")).href)};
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
  try {
    return await next(s, ctx);
  } catch (e) {
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.startsWith("file:") && url.endsWith(".tsx") && !url.includes("/node_modules/")) {
    const src = readFileSync(fileURLToPath(url), "utf8");
    const js = ts.transpileModule(src, {
      compilerOptions: { jsx: ts.JsxEmit.ReactJSX, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
      fileName: fileURLToPath(url),
    }).outputText;
    return { format: "module", source: js, shortCircuit: true };
  }
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
  register(`data:text/javascript,${encodeURIComponent(hook)}`);
  const { createElement: h } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { Markdown } = await import(join(repo, "components/chat/Markdown.tsx"));
  const out = FORMULAS.map((tex) => renderToStaticMarkup(h(Markdown, { math: true }, `$$\n${tex}\n$$`)));
  writeFileSync(join(process.env.DISPLAY_MATH_LAYOUT_CHILD, "markup.json"), JSON.stringify(out));
  process.exit(0);
}

function renderMarkup() {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "display-math-layout-")));
  try {
    const r = spawnSync(
      process.execPath,
      ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 26,
        env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", NODE_ENV: "production", DISPLAY_MATH_LAYOUT_CHILD: root },
      },
    );
    if (r.status !== 0) throw new Error(`rendering the formulas failed:\n${r.stderr}`);
    return JSON.parse(readFileSync(join(root, "markup.json"), "utf8"));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------- layout

const { test } = await import("node:test");
const assert = (await import("node:assert/strict")).default;
const { compile } = await import("tailwindcss");
const { withPage } = await import("./clamp-chromium.mjs");

const MARKUP = renderMarkup();
const COLUMN = "text-[length:var(--chat-text)] leading-7";
const read = (u) => readFileSync(new URL(import.meta.resolve(u)), "utf8");
const candidates = new Set(COLUMN.split(" "));
for (const html of MARKUP) {
  for (const m of html.matchAll(/class="([^"]*)"/g)) for (const c of m[1].split(/\s+/)) if (c) candidates.add(c);
}
const compiler = await compile(
  read("tailwindcss/theme.css") + "\n" + read("tailwindcss/preflight.css") + "\n@tailwind utilities;",
);
// A KaTeX stylesheet with its fonts by path: the root katex's (0.19.0, what
// app/layout.tsx imports) or rehype-katex's own (0.16.47, the markup's).
const katexCss = (from) => {
  const file = createRequire(join(repo, from)).resolve("katex/dist/katex.min.css");
  return readFileSync(file, "utf8").replaceAll("url(fonts/", `url(${pathToFileURL(join(dirname(file), "fonts")).href}/`);
};
// globals.css's two KaTeX rules, as written there.
const globals = readFileSync(join(repo, "app/globals.css"), "utf8");
const rule = (sel) => {
  const m = globals.match(new RegExp(`\\n${sel.replace(".", "\\.")} \\{[^}]*\\}`));
  if (!m) throw new Error(`app/globals.css has no ${sel} rule: update the script`);
  return m[0];
};
const css = (katex) =>
  compiler.build([...candidates]) +
  katex +
  rule(".katex") +
  rule(".katex-display") +
  `:root { --font-sans: "Geist"; --chat-text: 14px; --foreground: #000; --muted: #666; }
   html { font-family: var(--font-sans); }`;
/** The page as the app styles it today (U05z7c). */
const APP_CSS = css(katexCss("package.json"));
/** The markup with its own KaTeX's stylesheet: KaTeX's boxes. */
const KATEX_CSS = css(katexCss("node_modules/rehype-katex/package.json"));

/** px per em of the math font: `.katex`'s 1.21em of the 14px text. */
const EM = 14 * 1.21;

/**
 * Each formula's `.katex-display`: its height, the line box (`.katex-html`)
 * from its top, the baseline from the line's top (a 0x0 inline-block at the
 * line's end sits on it), in 1/64 px, and KaTeX's box in em (over its
 * struts, each `height + depth` tall at `vertical-align: -depth`).
 */
async function lay(pg) {
  return pg.evaluate(async ([htmls]) => {
    const host = document.getElementById("host");
    const q = (v) => Math.round(v * 64) / 64;
    const out = [];
    for (const html of htmls) {
      host.innerHTML = html;
      await document.fonts.ready;
      const display = host.querySelector(".katex-display");
      const line = display.querySelector(".katex-html");
      const mark = document.createElement("span");
      mark.style.cssText = "display:inline-block;width:0;height:0";
      line.appendChild(mark);
      const d = display.getBoundingClientRect();
      const l = line.getBoundingClientRect();
      const base = mark.getBoundingClientRect().top;
      // KaTeX's box: over its struts (one per `.base`), the tallest
      // height and the deepest depth.
      let [h, dp] = [-Infinity, -Infinity];
      for (const strut of line.querySelectorAll(".strut")) {
        const depth = -parseFloat(strut.style.verticalAlign || "0");
        h = Math.max(h, parseFloat(strut.style.height) - depth);
        dp = Math.max(dp, depth);
      }
      out.push({
        block: q(d.height),
        line: [q(l.top - d.top), q(l.height)],
        baseline: q(base - l.top),
        box: [Math.round(h * 1e4) / 1e4, Math.round(dp * 1e4) / 1e4],
      });
    }
    return out;
  }, [MARKUP.map((m) => `<div class="${COLUMN}" style="width: 720px">${m}</div>`), EM]);
}

/**
 * `.katex`'s root strut: a `.katex` block holding only a 0x0 inline-block
 * (its line box is the strut alone): the line's height and the baseline
 * from its top, in 1/64 px.
 */
async function strut(pg) {
  return pg.evaluate(async (column) => {
    const host = document.getElementById("host");
    host.innerHTML = `<div class="${column}"><span class="katex" style="display:block"><span id="mark" style="display:inline-block;width:0;height:0"></span></span></div>`;
    await document.fonts.ready;
    const q = (v) => Math.round(v * 64) / 64;
    const k = host.querySelector(".katex").getBoundingClientRect();
    const m = document.getElementById("mark").getBoundingClientRect();
    return { line: q(k.height), baseline: q(m.top - k.top) };
  }, COLUMN);
}

const measure = (content) =>
  withPage(async (pg, version) => {
    await pg.setViewportSize({ width: 1280, height: 2000 });
    await pg.addStyleTag({ content });
    await pg.evaluate(() => document.fonts.ready);
    return { version, strut: await strut(pg), formulas: await lay(pg) };
  });
const MEASURED = await measure(KATEX_CSS);
const MEASURED_APP = await measure(APP_CSS);

if (process.env.DISPLAY_MATH_LAYOUT_DUMP === "1") {
  for (const [name, m] of [["katex", MEASURED], ["app", MEASURED_APP]]) {
    console.log(name, "chromium", m.version, "strut", JSON.stringify(m.strut));
    m.formulas.forEach((f, i) => console.log(JSON.stringify(FORMULAS[i]), JSON.stringify(f)));
  }
}

/** `.katex`'s root strut alone: the line and its baseline, px. */
const STRUT = { line: 20.3125, baseline: 15 };

/** Each formula's baseline from its line's top and the line, px. */
const WANT = [
  ["1+1=2", 15, 20.3125],
  ["x=1", 15, 21.3125],
  ["a", 15, 21.3125],
  ["x^2", 15, 21.3125],
  ["y_1", 15, 21.3125],
  ["\\frac{a}{b}", 18.765625, 30.375],
  ["\\sqrt{x}", 15, 20.3125],
  ["\\sum_{i=1}^n i", 27.96875, 49.609375],
  ["\\int_0^1 f(x)\\,dx", 26.5, 41.9375],
  ["\\left( \\frac{a}{b} \\right)", 19.484375, 31.09375],
  ["\\smash{x^2}", 15, 20.3125],
  ["\\frac{1}{2}", 22.390625, 34],
  ["(1)", 15, 20.3125],
  ["\\mathbb{R}", 15, 21.3125],
  ["\\mathcal{A}", 15, 20.3125],
  ["\\mathfrak{g}", 15, 21.3125],
  ["\\mathtt{x}", 15, 21.3125],
  ["\\mathsf{x}", 15, 21.3125],
  ["\\mathscr{L}", 15, 22.3125],
  ["\\boldsymbol{x}", 15, 21.3125],
  ["\\textit{x}", 15, 21.3125],
  ["\\sum", 17.78125, 27.09375],
  ["\\big( x \\big)", 15, 21.3125],
  ["\\left( x \\right)", 15, 21.3125],
  ["{\\Huge x}", 35, 50.5625],
  ["{\\scriptstyle x}", 15, 20.3125],
  ["\\coloneqq", 15, 20.3125],
  ["\\mathop{\\Huge x}", 35, 50.5625],
  ["\\cancel{x}", 15, 20.3125],
  ["\\smash{\\rule{0.5em}{2em}}", 33, 38.3125],
  ["\\smash[b]{\\rule[-2em]{0.5em}{2em}}", 15, 20.3125],
  ["\\int_0^1 x\\,dx = \\tfrac12", 26.5, 41.9375],
  ["\\smash{y}", 15, 20.3125],
  ["\\smash y", 15, 20.3125],
  ["\\raisebox{0.5em}{$y$}", 15.75, 21.0625],
  ["\\overbrace{x}^{a}", 26.75, 32.0625],
  ["\\raisebox{-0.25em}{$y$}", 15, 22.515625],
  ["\\hat{x}", 15, 20.3125],
  ["\\begin{pmatrix} a \\\\ b \\end{pmatrix}", 24.5625, 40.640625],
];

/** The same as the app styles it today (U05z7c). */
const WANT_APP = [
  ["1+1=2", 15, 21.71875],
  ["x=1", 15, 21.3125],
  ["a", 15, 21.3125],
  ["x^2", 15, 21.3125],
  ["y_1", 15, 23.59375],
  ["\\frac{a}{b}", 18.75, 35.671875],
  ["\\sqrt{x}", 15, 23.53125],
  ["\\sum_{i=1}^n i", 27.96875, 54.921875],
  ["\\int_0^1 f(x)\\,dx", 26.484375, 47.234375],
  ["\\left( \\frac{a}{b} \\right)", 18.75, 35.671875],
  ["\\smash{x^2}", 15, 21.3125],
  ["\\frac{1}{2}", 22.375, 39.296875],
  ["(1)", 15, 24.546875],
  ["\\mathbb{R}", 15, 21.3125],
  ["\\mathcal{A}", 15, 20.3125],
  ["\\mathfrak{g}", 15, 23.515625],
  ["\\mathtt{x}", 15, 21.3125],
  ["\\mathsf{x}", 15, 21.3125],
  ["\\mathscr{L}", 15, 22.3125],
  ["\\boldsymbol{x}", 15, 21.3125],
  ["\\textit{x}", 15, 21.3125],
  ["\\sum", 15, 29.625],
  ["\\big( x \\big)", 15, 26.234375],
  ["\\left( x \\right)", 15, 24.546875],
  ["{\\Huge x}", 15, 21.3125],
  ["{\\scriptstyle x}", 15, 21.3125],
  ["\\coloneqq", 15, 20.3125],
  ["\\mathop{\\Huge x}", 15, 21.3125],
  ["\\cancel{x}", 15, 20.3125],
  ["\\smash{\\rule{0.5em}{2em}}", 15, 20.3125],
  ["\\smash[b]{\\rule[-2em]{0.5em}{2em}}", 15, 20.3125],
  ["\\int_0^1 x\\,dx = \\tfrac12", 26.484375, 47.234375],
  ["\\smash{y}", 15, 21.3125],
  ["\\smash y", 15, 21.3125],
  ["\\raisebox{0.5em}{$y$}", 15.75, 21.0625],
  ["\\overbrace{x}^{a}", 26.75, 32.0625],
  ["\\raisebox{-0.25em}{$y$}", 15, 27.828125],
  ["\\hat{x}", 15, 20.3125],
  ["\\begin{pmatrix} a \\\\ b \\end{pmatrix}", 24.5625, 45.953125],
];

/** `want` against `measured`: the block is the line and 3.5 px padding. */
function check(measured, want) {
  assert.deepEqual(measured.strut, STRUT);
  assert.deepEqual(
    want.map(([tex]) => tex),
    FORMULAS,
    "a row per formula, in order",
  );
  const got = measured.formulas.map((f, i) => [FORMULAS[i], f.baseline, f.line[1]]);
  assert.deepEqual(got, want);
  for (const [i, f] of measured.formulas.entries()) {
    assert.deepEqual([f.line[0], f.block], [3.5, f.line[1] + 7], FORMULAS[i]);
  }
}

test("a display formula's line is at least the struts on it", (t) => {
  t.diagnostic(`chromium ${MEASURED.version}`);
  check(MEASURED, WANT);
});

test("the app's stylesheet lowers the line by KaTeX's depth (U05z7c)", () => {
  check(MEASURED_APP, WANT_APP);
});
