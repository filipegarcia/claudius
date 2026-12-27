// The Memory page's CLAUDE.md column in a narrow window, in headless
// Chromium on a static page (no dev server):
// `node --test rust/scripts/memory-narrow-clip.test.mjs` (node@22).
//
// U36b. At the desktop app's 800 px least width the column
// (app/[workspaceId]/memory/page.tsx, `min-w-0 flex-1` against the two
// `w-[30%] min-w-[300px] shrink-0` sections) gets about 144 px, and its tab
// row (the scope tabs, Resolved and Save) doesn't fit. Its buttons are flex
// items, so unclipped they ran over the Auto-memory header, under its 40%
// fill (Chromium hit-tests the later section first, so they never took its
// clicks; natively they did). The column is `overflow-hidden` now: the row
// is cut at the column's border. `MEMORY_NARROW_SHOT=<png>` keeps a shot
// of the page's top. The page alone at 744 px gives the column the same
// 144 px (claudius-memory's `tests/narrow_clip.rs` pins the native column
// the same way). The markup is page.tsx's, class for class from the
// source, over the compiled globals.css and the bundled Geist.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const page = readFileSync(new URL("../../app/[workspaceId]/memory/page.tsx", import.meta.url), "utf8");
const between = (from, to) => {
  const a = page.indexOf(from);
  const b = page.indexOf(to, a + from.length);
  if (a < 0 || b < 0) throw new Error(`page.tsx: no ${from} .. ${to}`);
  return page.slice(a, b);
};
const pick = (source, re) => {
  const m = source.match(re);
  if (!m) throw new Error(`page.tsx no longer matches ${re}`);
  return m[1];
};
const claude = between("function ClaudeMdSection(", "function ResolvedView(");
const auto = between("function AutoMemorySection(", "function slugFromName(");
const C = {
  body: pick(page, /<\/header>\s*<div className="([^"]+)">\s*<ClaudeMdSection/),
  column: pick(claude, /return \(\s*<section className="([^"]+)">/),
  tabs: pick(claude, /<section className="[^"]+">\s*<div className="([^"]+)">/),
  tab: pick(claude, /className=\{cn\(\s*"(rounded-md border border-transparent[^"]*)"/),
  tabOn: pick(claude, /active === s\s*\?\s*"([^"]+)"/),
  dot: pick(claude, /<span\s+className=\{cn\(\s*"([^"]+)"/),
  right: pick(claude, /<span className="(ml-auto [^"]+)">/),
  resolved: pick(claude, /onClick=\{\(\) => setShowResolved[^]*?className=\{cn\(\s*"([^"]+)"/),
  save: pick(claude, /data-testid="claudemd-save"[^]*?className="([^"]+)"/),
  editor: pick(claude, /data-testid="claudemd-editor"[^]*?className="([^"]+)"/),
  section: pick(auto, /return \(\s*<section className="([^"]+)">\s*<div/),
  head: pick(auto, /return \(\s*<section className="[^"]+">\s*<div className="([^"]+)">/),
  add: pick(auto, /onClick=\{\(\) => setCreating[^]*?className="([^"]+)"/),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const candidates = new Set(["flex", "h-full", "flex-1", "flex-col", "overflow-hidden", "font-medium", "text-[var(--muted)]", "bg-emerald-400"]);
for (const cls of Object.values(C)) for (const c of cls.split(/\s+/)) if (c) candidates.add(c);
const globalsCss = globals.build([...candidates]);
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES =
  `@font-face { font-family: "Geist"; src: url("${fonts}Geist-Regular.ttf"); font-weight: 400; }\n` +
  `@font-face { font-family: "Geist"; src: url("${fonts}Geist-Medium.ttf"); font-weight: 500; }\n` +
  `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

const tab = (label, on) =>
  `<button class="${C.tab} ${on ? C.tabOn : ""}">${label}<span class="${C.dot} bg-emerald-400"></span></button>`;
const icon = `<svg width="14" height="14" class="h-3.5 w-3.5"></svg>`;
// page.tsx:32-72 and the first two sections, the third left empty (the
// Rules section, as wide as Auto-memory).
const HTML =
  `<div class="flex h-full"><main class="flex h-full flex-1 flex-col overflow-hidden"><div class="${C.body}">` +
  `<section data-m="column" class="${C.column}"><div data-m="tabs" class="${C.tabs}">` +
  tab("Project", true) + tab("Project (.claude)", false) + tab("Local", false) +
  `<span class="${C.right}"><button data-m="resolved" class="${C.resolved}">Resolved (313 chars)</button>` +
  `<button data-m="save" class="${C.save}">${icon}Save</button></span></div>` +
  `<textarea class="${C.editor}"></textarea></section>` +
  `<section data-m="auto" class="${C.section}"><div data-m="head" class="${C.head}">${icon}` +
  `<span class="font-medium">Auto-memory</span><span class="text-[var(--muted)]">(4)</span>` +
  `<button class="${C.add}">${icon}</button></div></section>` +
  `<section class="${C.section}"></section>` +
  `</div></main></div>`;

async function measure(pg) {
  await pg.setViewportSize({ width: 744, height: 400 });
  await pg.addStyleTag({ content: FACES + "\n" + globalsCss });
  const out = await pg.evaluate(async (html) => {
    document.documentElement.dataset.theme = "dark";
    document.body.style.cssText = "margin: 0; padding: 0; height: 400px;";
    document.body.innerHTML = html;
    await document.fonts.load("400 12px Geist");
    await document.fonts.load("500 12px Geist");
    const box = (m) => {
      const r = document.querySelector(`[data-m="${m}"]`).getBoundingClientRect();
      return { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
    };
    return { column: box("column"), tabs: box("tabs"), resolved: box("resolved"), save: box("save"), auto: box("auto") };
  }, HTML);
  if (process.env.MEMORY_NARROW_SHOT) {
    await pg.screenshot({ path: process.env.MEMORY_NARROW_SHOT, clip: { x: 0, y: 0, width: 744, height: 140 } });
  }
  // The Auto-memory section as drawn, and again with the tab row hidden
  // (`visibility` keeps the layout): the same pixels when nothing of the
  // row paints over the section.
  const section = pg.locator('[data-m="auto"]');
  const drawn = await section.screenshot();
  await pg.evaluate(() => (document.querySelector('[data-m="tabs"]').style.visibility = "hidden"));
  const bare = await section.screenshot();
  out.sameAsBare = drawn.equals(bare);
  return out;
}

test("the CLAUDE.md column cuts its tab row at 144 px instead of running into Auto-memory", async (t) => {
  const m = await withPage(measure);
  t.diagnostic(JSON.stringify(m));
  // The row is laid out wider than its column (the clip doesn't move it):
  // Resolved lands over the Auto-memory section, and Save's middle too.
  assert.equal(m.column.right - m.column.left, 144);
  assert.equal(m.auto.left, m.column.right);
  assert.ok(m.resolved.left > m.auto.left && m.resolved.right < m.auto.right, "Resolved over Auto-memory");
  assert.ok(m.save.left > m.auto.left && (m.save.left + m.save.right) / 2 < m.auto.right, "Save over Auto-memory");
  // Cut: the Auto-memory section shows only itself. Unclipped, the row's
  // tabs, Resolved and Save painted over its header, under its 40% fill.
  assert.ok(m.sameAsBare, "the tab row paints over the Auto-memory section");
});
