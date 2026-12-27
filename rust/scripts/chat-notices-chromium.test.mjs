// CC 2.1.354's chat notices in headless Chromium, on static pages (no dev
// server): `node --test rust/scripts/chat-notices-chromium.test.mjs`. Each
// notice is the TS's markup, class for class from its .tsx
// (components/chat/OpenElsewhereNotice.tsx, MemoryIndexLimitNotice.tsx), over
// the compiled globals.css and the bundled Geist, in the chat's full width
// (the strip spans the chat column, as ChatSurface mounts it); the numbers
// are the ones claudius-app's tests/chat_notices.rs pins:
//
// - the strip's box (one line, and wrapped onto two in an 880 px chat, as
//   the 2.1.355 screenshot shows it at 1280 px);
// - the icon's, the text's lines', the "Open Memory" link's and the x's
//   boxes, from the strip's left and top.
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const read = (path) => readFileSync(new URL(`../../components/${path}`, import.meta.url), "utf8");
const pick = (source, re) => {
  const m = source.match(re);
  if (!m) throw new Error(`no match for ${re}`);
  return m[1];
};
const elsewhere = read("chat/OpenElsewhereNotice.tsx");
const memory = read("chat/MemoryIndexLimitNotice.tsx");

const C = {
  elsewhereRow: pick(elsewhere, /data-testid="open-elsewhere-notice"[\s\S]*?className="([^"]+)"/),
  elsewhereIcon: pick(elsewhere, /<MonitorSmartphone className="([^"]+)" \/>/),
  elsewhereText: pick(elsewhere, /<span className="([^"]+)">\{openElsewhereNotice/),
  elsewhereDismiss: pick(elsewhere, /data-testid="open-elsewhere-dismiss"[\s\S]*?className="([^"]+)"/),
  elsewhereX: pick(elsewhere, /<X className="([^"]+)" \/>/),
  memoryRow: pick(memory, /data-testid="memory-index-limit-notice"[\s\S]*?className="([^"]+)"/),
  memoryIcon: pick(memory, /<BookOpen className="([^"]+)" \/>/),
  memoryText: pick(memory, /<span className="([^"]+)">\s*<strong>Auto memory:<\/strong>/),
  memoryOpen: pick(memory, /data-testid="memory-index-limit-open"\s+className="([^"]+)"/),
  memoryDismiss: pick(memory, /data-testid="memory-index-limit-dismiss"[\s\S]*?className="([^"]+)"/),
  memoryX: pick(memory, /<X className="([^"]+)" \/>/),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const components = realpathSync(fileURLToPath(new URL("../../components", import.meta.url)));
const globalsCss = globals.build(
  new Scanner({
    sources: [{ base: components, pattern: "chat/{OpenElsewhereNotice,MemoryIndexLimitNotice}.tsx", negated: false }],
  }).scan(),
);
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES = [["Regular", 400], ["Medium", 500], ["SemiBold", 600], ["Bold", 700]]
  .map(([name, weight]) => `@font-face { font-family: "Geist"; src: url("${fonts}Geist-${name}.ttf"); font-weight: ${weight}; }`)
  .join("\n");
const NEXT_FONTS = `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const svg = (cls, id) => `<svg id="${id}" xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" class="${cls}"></svg>`;

/** open-elsewhere.ts's sentence for a named `cli` session. */
const ELSEWHERE =
  "This conversation (billing webhook refactor) is still open in a terminal. " +
  "Claude in each copy won't see the other's turns \u2014 close one before continuing, or replies may interleave.";
const MEMORY = "MEMORY.md is 240 lines \u2014 only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";

const elsewhereHtml = () =>
  `<div id="row" role="status" class="${C.elsewhereRow}">${svg(C.elsewhereIcon, "icon")}` +
  `<span id="text" class="${C.elsewhereText}">${esc(ELSEWHERE)}</span>` +
  `<button id="dismiss" type="button" class="${C.elsewhereDismiss}">${svg(C.elsewhereX, "x")}</button></div>`;

const memoryHtml = () =>
  `<div id="row" role="status" class="${C.memoryRow}">${svg(C.memoryIcon, "icon")}` +
  `<span id="text" class="${C.memoryText}"><strong>Auto memory:</strong> ${esc(MEMORY)}</span>` +
  `<a id="open" href="#" class="${C.memoryOpen}">Open Memory</a>` +
  `<button id="dismiss" type="button" class="${C.memoryDismiss}">${svg(C.memoryX, "x")}</button></div>`;

// The strip in a `width` px chat: each part's box from the strip's
// top-left, and the text's lines (text, x, width), LayoutUnits.
async function lay(page, width, html) {
  await page.setViewportSize({ width, height: 900 });
  return await page.evaluate(
    ({ html, width }) => {
      document.body.innerHTML = `<div style="width: ${width}px">${html}</div>`;
      const row = document.getElementById("row").getBoundingClientRect();
      const box = (id) => {
        const el = document.getElementById(id);
        if (!el) return null;
        const r = el.getBoundingClientRect();
        return [r.left - row.left, r.top - row.top, r.width, r.height];
      };
      const t = document.getElementById("text");
      const walker = document.createTreeWalker(t, NodeFilter.SHOW_TEXT);
      const lines = [];
      let node;
      while ((node = walker.nextNode())) {
        const s = node.data;
        for (let i = 0; i < s.length; i++) {
          const r = document.createRange();
          r.setStart(node, i);
          r.setEnd(node, i + 1);
          const q = [...r.getClientRects()].filter((x) => x.width > 0)[0];
          if (!q) continue;
          let line = lines.find((l) => Math.abs(l.y - q.y) < 1);
          if (!line) {
            line = { y: q.y, text: "", x: q.x - row.left, right: 0 };
            lines.push(line);
          }
          line.text += s[i];
          line.right = Math.max(line.right, q.right - row.left);
        }
      }
      return {
        row: [row.width, row.height],
        icon: box("icon"),
        text: box("text"),
        open: box("open"),
        dismiss: box("dismiss"),
        lines: lines.map((l) => [l.text.length, l.x, l.right - l.x]),
      };
    },
    { html, width },
  );
}

async function measureAll(page, version) {
  await page.addStyleTag({ content: FACES + "\n" + NEXT_FONTS + "\n" + globalsCss });
  await page.evaluate(async () => {
    for (const w of [400, 700]) await document.fonts.load(`${w} 11px Geist`);
    document.body.style.cssText = "margin: 0; padding: 0;";
  });
  return {
    version,
    elsewhere1440: await lay(page, 1440, elsewhereHtml()),
    elsewhere880: await lay(page, 880, elsewhereHtml()),
    memory1440: await lay(page, 1440, memoryHtml()),
    memory880: await lay(page, 880, memoryHtml()),
  };
}

// What claudius-app's tests/chat_notices.rs pins.
const WANT = {
  elsewhere1440: {
    row: [1440, 31],
    icon: [16, 8, 14, 14],
    text: [38, 6.75, 869.15625, 16.5],
    open: null,
    dismiss: [1406, 6, 18, 18],
    lines: [[179, 38, 869.15625]],
  },
  elsewhere880: {
    row: [880, 46],
    icon: [16, 15.5, 14, 14],
    text: [38, 6, 800, 33],
    open: null,
    dismiss: [846, 13.5, 18, 18],
    lines: [
      [163, 38, 790.8125],
      [15, 38, 75.609375],
    ],
  },
  memory1440: {
    row: [1440, 34],
    icon: [16, 9.5, 14, 14],
    text: [38, 8.25, 655.078125, 16.5],
    open: [1315.5625, 6, 82.4375, 21],
    dismiss: [1406, 7.5, 18, 18],
    lines: [[125, 38, 655.078125]],
  },
  memory880: {
    row: [880, 34],
    icon: [16, 9.5, 14, 14],
    text: [38, 8.25, 655.078125, 16.5],
    open: [755.5625, 6, 82.4375, 21],
    dismiss: [846, 7.5, 18, 18],
    lines: [[125, 38, 655.078125]],
  },
};

test("the chat notices in Chromium", async (t) => {
  const result = await withPage(measureAll);
  t.diagnostic(JSON.stringify(result));
  const got = { ...result };
  delete got.version;
  assert.deepEqual(got, WANT);
});
