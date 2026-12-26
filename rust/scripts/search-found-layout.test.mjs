// The Grep / Glob rows' found-files list (ToolCall.tsx:527-575, U21p11e) in
// headless Chromium, on static pages (no dev server):
// `node --test rust/scripts/search-found-layout.test.mjs`.
//
// The list's classes are the ones search-found-golden.mjs recorded from the
// real component (`styles`), compiled by tailwindcss with its preflight,
// inside the message column AssistantMessage.tsx draws (`leading-7
// 2xl:leading-8`, `text-[length:var(--chat-text)]`) and the card's own box,
// with the fonts the native app bundles (clamp-chromium.mjs).
//
// What it shows: the 10px items set no line height of their own, so they
// take the column's (28px, 32px at 2xl); and the toggle's `<li>` sets no
// font either, so its line is a strut of the column's text holding the
// inline-block button on the same baseline, a few px taller than the button
// and the button that far down. app/crates/claudius-chat/tests/
// search_found_view.rs holds the native list to the first test's numbers,
// and `view::found_toggle_strut` to the second's table.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { compile } from "tailwindcss";
import { withPage } from "./clamp-chromium.mjs";

const golden = JSON.parse(
  readFileSync(new URL("../app/crates/claudius-chat/tests/fixtures/search_found_golden.json", import.meta.url), "utf8"),
);
const cls = Object.fromEntries(golden.sections.styles.map((c) => [c.args[0], c.out.class]));
const CARD = "my-2 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40";
const read = (u) => readFileSync(new URL(import.meta.resolve(u)), "utf8");
const compiler = await compile(
  read("tailwindcss/theme.css") + "\n" + read("tailwindcss/preflight.css") + "\n@tailwind utilities;",
);
const css =
  compiler.build(Object.values(cls).concat(CARD.split(" ")).join(" ").split(/\s+/).filter(Boolean)) +
  `:root { --font-sans: "Geist"; --font-mono: "Geist Mono"; --border: #ccc; --panel: #eee;
           --foreground: #000; --muted: #666; --accent: #00f; }
   html { font-family: var(--font-sans); }`;

// The spec's Glob row, one item of each kind.
const LIST = `
  <div class="${CARD}">
    <ul id="ul" class="${cls.list}">
      <li id="li0" class="${cls.linkItem}"><a id="a0" href="#" class="${cls.link}"><span class="${cls.linkHead}">lib/shared/</span><span class="${cls.linkTail}">cron.ts</span></a></li>
      <li id="li1" class="${cls.linkItem}"><span id="p1" class="${cls.plain}"><span class="${cls.linkHead}">/etc/cron.d/</span><span class="${cls.linkTail}">system-job</span></span></li>
      <li id="unl" class="${cls.unlisted}">and 2 more not listed</li>
      <li id="moreLi" class="${cls.moreItem}"><button id="more" type="button" class="${cls.more}">Show 2 more</button></li>
    </ul>
  </div>`;

/** The list in the column at `chatText` px, `width` px wide (2xl from 1536). */
async function lay(pg, width, chatText) {
  await pg.setViewportSize({ width, height: 900 });
  return pg.evaluate(
    ([html, chatText]) => {
      const host = document.getElementById("host");
      host.innerHTML = html;
      document.getElementById("col").style.setProperty("--chat-text", `${chatText}px`);
      const ul = document.getElementById("ul").getBoundingClientRect();
      const rel = (id) => {
        const b = document.getElementById(id).getBoundingClientRect();
        return [b.x - ul.x, b.y - ul.y, b.height];
      };
      const lh = (id) => getComputedStyle(document.getElementById(id)).lineHeight;
      return {
        height: ul.height,
        li0: rel("li0"),
        a0: rel("a0"),
        li1: rel("li1"),
        unl: rel("unl"),
        moreLi: rel("moreLi"),
        more: rel("more"),
        lineHeights: [lh("li0"), lh("unl"), lh("moreLi"), lh("more")],
      };
    },
    [`<div id="col" class="${cls.column}" style="width: 720px">${LIST}</div>`, chatText],
  );
}

test("the list's items: 16px paths, the 10px items on the column's lines", async (t) => {
  const result = await withPage(async (pg, version) => {
    await pg.addStyleTag({ content: css });
    await pg.evaluate(() => document.fonts.ready);
    return { version, base: await lay(pg, 1280, 14), xl: await lay(pg, 1600, 14) };
  });
  t.diagnostic(JSON.stringify(result));
  // [x, y, height] from the list's top-left: the 1px border and 6px
  // padding, 2px between items.
  assert.deepEqual(result.base, {
    height: 109,
    li0: [12, 7, 16],
    a0: [12, 7, 16],
    li1: [12, 25, 16],
    unl: [12, 43, 28],
    moreLi: [12, 73, 30],
    more: [12, 75, 28],
    lineHeights: ["16px", "28px", "28px", "28px"],
  });
  assert.deepEqual(result.xl, {
    height: 117,
    li0: [12, 7, 16],
    a0: [12, 7, 16],
    li1: [12, 25, 16],
    unl: [12, 43, 32],
    moreLi: [12, 77, 34],
    more: [12, 79, 32],
    lineHeights: ["16px", "32px", "32px", "32px"],
  });
});

// [line height, --chat-text, the toggle <li>'s height, the button's top in
// it], over Settings' chat text range (13 to 48 px) and a few under it.
const STRUT = [
  [28, 10, 28, 0], [28, 11, 29, 1], [28, 12, 29, 1], [28, 12.25, 29, 1], [28, 13, 29, 1],
  [28, 14, 30, 2], [28, 15, 30, 2], [28, 16, 30, 2], [28, 17, 31, 3], [28, 17.6, 31, 3],
  [28, 18, 31, 3], [28, 19, 31, 3], [28, 20, 32, 4], [28, 22, 33, 5], [28, 24, 33, 5],
  [28, 26, 34, 6], [28, 28, 35, 7], [28, 36, 37, 9], [28, 48, 42, 14],
  [32, 10, 32, 0], [32, 11, 33, 1], [32, 12, 33, 1], [32, 12.25, 33, 1], [32, 13, 33, 1],
  [32, 14, 34, 2], [32, 15, 34, 2], [32, 16, 34, 2], [32, 17, 35, 3], [32, 17.6, 35, 3],
  [32, 18, 35, 3], [32, 19, 35, 3], [32, 20, 36, 4], [32, 22, 37, 5], [32, 24, 37, 5],
  [32, 26, 38, 6], [32, 28, 39, 7], [32, 36, 41, 9], [32, 48, 46, 14],
];

test("the toggle's <li> is the column's strut around the button", async (t) => {
  const rows = await withPage(async (pg) => {
    await pg.addStyleTag({ content: css });
    await pg.evaluate(() => document.fonts.ready);
    const out = [];
    for (const [lh, chatText] of STRUT) {
      const r = await lay(pg, lh === 28 ? 1280 : 1600, chatText);
      out.push([lh, chatText, r.moreLi[2], r.more[1] - r.moreLi[1]]);
    }
    return out;
  });
  t.diagnostic(JSON.stringify(rows));
  assert.deepEqual(rows, STRUT);
});
