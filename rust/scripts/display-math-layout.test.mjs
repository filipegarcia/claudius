// A display formula's block in headless Chromium (U05z7b), on static pages
// (no dev server): `node --test rust/scripts/display-math-layout.test.mjs`
// (node@22).
//
// The markup is the real Markdown.tsx with `math` (remark-math and
// rehype-katex, whose KaTeX 0.16.47 renders), drawn to static markup by
// react-dom/server as tool-cards-layout.test.mjs does (this file re-runs
// itself under `--experimental-transform-types` with the same resolve and
// load hooks). The page styles it with that KaTeX's own stylesheet (its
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
// The stylesheet is the one app/layout.tsx imports: since U05z7c the root
// `katex` (only there for that CSS) is pinned to rehype-katex's 0.16 line,
// so the app's KaTeX stylesheet is the markup's own (the second test holds
// that: the same version and the same katex.min.css). Before, the root
// `katex` was 0.19.0, whose renamed classes (`katex-strut`, `katex-base`,
// ...) left the 0.16.47 markup's `.strut` an inline span lowered by the
// box's depth, so the line reached that much below the root strut, and
// left `\Huge` and `\scriptstyle` unsized.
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
// The `katex` package as the root resolves it (app/layout.tsx's
// `katex/dist/katex.min.css`) and as rehype-katex does (the one
// Markdown.tsx renders with): the same one once the install dedupes them.
const katexFrom = (from) => {
  const require_ = createRequire(join(repo, from));
  const pkg = JSON.parse(readFileSync(require_.resolve("katex/package.json"), "utf8"));
  return { version: pkg.version, cssFile: require_.resolve("katex/dist/katex.min.css") };
};
const APP_KATEX = katexFrom("package.json");
const MARKUP_KATEX = katexFrom("node_modules/rehype-katex/package.json");
// A KaTeX stylesheet with its fonts by path.
const katexCss = ({ cssFile }) =>
  readFileSync(cssFile, "utf8").replaceAll("url(fonts/", `url(${pathToFileURL(join(dirname(cssFile), "fonts")).href}/`);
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
/** The markup with its own KaTeX's stylesheet: KaTeX's boxes. */
const KATEX_CSS = css(katexCss(MARKUP_KATEX));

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

if (process.env.DISPLAY_MATH_LAYOUT_DUMP === "1") {
  console.log("katex", MARKUP_KATEX.version, "chromium", MEASURED.version, "strut", JSON.stringify(MEASURED.strut));
  MEASURED.formulas.forEach((f, i) => console.log(JSON.stringify(FORMULAS[i]), JSON.stringify(f)));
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

// The root package.json's `katex` range: `^0.M.P`, 0.M.P up to 0.(M+1).
const rootRange = JSON.parse(readFileSync(join(repo, "package.json"), "utf8")).dependencies.katex;
const inRange = (version) => {
  const range = rootRange.match(/^\^0\.(\d+)\.(\d+)$/);
  if (!range) throw new Error(`package.json's katex is ${rootRange}: update the script`);
  const [major, minor, patch] = version.split(".").map(Number);
  return major === 0 && minor === Number(range[1]) && patch >= Number(range[2]);
};

test("the app's KaTeX stylesheet is the markup's own (U05z7c)", (t) => {
  t.diagnostic(`root katex ${APP_KATEX.version} (${rootRange}), rehype-katex's ${MARKUP_KATEX.version}`);
  // The root range takes the KaTeX rehype-katex renders with.
  assert.ok(inRange(MARKUP_KATEX.version), `${rootRange} doesn't take rehype-katex's ${MARKUP_KATEX.version}`);
  // And the install resolves both to it: the stylesheet app/layout.tsx
  // imports is the one the markup above was measured under.
  assert.equal(APP_KATEX.version, MARKUP_KATEX.version);
  assert.equal(readFileSync(APP_KATEX.cssFile, "utf8"), readFileSync(MARKUP_KATEX.cssFile, "utf8"));
});
