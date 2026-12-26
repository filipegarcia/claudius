// The Settings page's text boxes in headless Chromium, on a static page (no
// dev server): `node --test rust/scripts/settings-inputs-chromium.test.mjs`.
// Each box is the TS's markup, class for class from app/settings/page.tsx and
// components/settings/*.tsx (picked from the source, so a change there shows
// here), inside the ancestors that set its inherited line height, over the
// compiled globals.css and the bundled Geist / Geist Mono. The numbers are
// the ones claudius-app's `settings_screen.rs` pins for the native boxes
// (U21p13l), and for the header's search box with its icon and clear button
// (U21p13o).
//
// A box's height is its border, its padding and its line: `text-xs` sets a
// 16 px line (Tailwind v4's unitless `calc(1 / 0.75)`), while `text-[11px]` /
// `text-[10px]` set only the size and inherit the page's 1.5 (preflight's
// `html { line-height: 1.5 }`; no ancestor of these boxes sets another), so
// `px-2 py-1 font-mono text-[11px]` is 1 + 4 + 16.5 + 4 + 1 = 26.5 px.
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const page = read("app/settings/page.tsx");
const between = (source, from, to) => {
  const a = source.indexOf(from);
  const b = source.indexOf(to, a + from.length);
  if (a < 0 || b < 0) throw new Error(`no ${from} .. ${to}`);
  return source.slice(a, b);
};
const pick = (source, re) => {
  const m = source.match(re);
  if (!m) throw new Error(`no match for ${re}`);
  return m[1];
};

const env = between(page, "function EnvEditor(", "const KNOWN_KEYS");
const otherRow = between(page, "function OtherRow(", "function JsonRow(");
const addKey = between(page, "function AddKeyRow(", "function CatalogField(");
const catalog = between(page, "function CatalogField(", "function ModelPickerCatalogField(");
const picker = between(page, "function ModelPickerCatalogField(", "function ModelPricingCatalogField(");
const pricing = between(page, "function ModelPricingCatalogField(", "function AutoCompactWindowCatalogField(");
const acw = between(page, "function AutoCompactWindowCatalogField(", "function PerModelAutoCompactRow(");
const perModel = between(page, "function PerModelAutoCompactRow(", "function AutoCompactWindowWarning(");
const header = between(page, "<header className=", "</header>");
const rate = read("components/settings/RateLimitWarningSection.tsx");
const heal = read("components/settings/ImportHealDialog.tsx");

const C = {
  section: pick(page, /<section id=\{id\} className="([^"]+)">/),
  sectionBody: pick(page, /<div className="(mt-3 space-y-3)">\{children\}<\/div>/),
  fieldLabel: pick(page, /<label className="(block)">\s*<div className="mb-1/),
  // page.tsx:613 (Model), and the Status line, Worktree and Memory fields.
  model: pick(page, /placeholder="\(unset \u2014 uses CLI default\)"\s+className="([^"]+)"/),
  envRow: pick(env, /<li\s+key=\{key\}\s+className="([^"]+)"/),
  envValue: pick(env, /<input\s+value=\{val\}[\s\S]*?className="([^"]+)"/),
  envAddRow: pick(env, /<div className="([^"]+)">\s*<input\s+value=\{k\}/),
  envKey: pick(env, /placeholder="KEY"\s+className="([^"]+)"/),
  envNewValue: pick(env, /placeholder="value"\s+className="([^"]+)"/),
  envAdd: pick(env, /disabled=\{!k\.trim\(\)\}\s+className="([^"]+)"/),
  otherRow: pick(otherRow, /typeof value === "string"[\s\S]*?<div className="([^"]+)">\s*<input/),
  otherText: pick(otherRow, /typeof value === "string"[\s\S]*?<input[\s\S]*?className="([^"]+)"/),
  addKeyRow: pick(addKey, /<div className="([^"]+)">\s*<input/),
  addKeyName: pick(addKey, /placeholder="newSettingKey"\s+className="([^"]+)"/),
  catalogBox: pick(catalog, /data-testid=\{`catalog-field-\$\{meta\.key\}`\}\s+className="([^"]+)"/),
  catalogInput: pick(catalog, /const inputCls =\s+"([^"]+)"/),
  pickerRow: pick(picker, /<li key=\{i\} className="([^"]+)">/),
  pickerId: pick(picker, /data-testid="model-picker-entry-id"[\s\S]*?className="([^"]+)"/),
  pickerLabel: pick(picker, /data-testid="model-picker-entry-label"[\s\S]*?className="([^"]+)"/),
  pricingCell: pick(pricing, /data-testid="model-pricing-discount"[\s\S]*?className="([^"]+)"/),
  pricingCellWrap: pick(pricing, /<div className="([^"]+)">\s*<span className="[^"]+">Pricing multiplier:/),
  pricingKey: pick(pricing, /data-testid="model-pricing-rate-key"[\s\S]*?className="([^"]+)"/),
  acwBox: pick(acw, /data-testid="catalog-field-autoCompactWindow"\s+className="([^"]+)"/),
  acwInput: pick(acw, /const inputCls =\s+"([^"]+)"/),
  acwAddRow: pick(acw, /<div className="([^"]+)">\s*<input\s+data-testid="auto-compact-window-new-model"/),
  acwNewModel: pick(acw, /data-testid="auto-compact-window-new-model"[\s\S]*?className="([^"]+)"/),
  acwNewWindow: pick(acw, /data-testid="auto-compact-window-new-window"[\s\S]*?className="([^"]+)"/),
  acwModelRow: pick(perModel, /<li>\s*<div className="([^"]+)">/),
  acwModel: pick(perModel, /data-testid="auto-compact-window-model-input"[\s\S]*?className="([^"]+)"/),
  // The add and remove icon buttons and their icons (U21p13q).
  acwAdd: pick(acw, /data-testid="auto-compact-window-add"[\s\S]*?className="([^"]+)"/),
  acwAddIcon: pick(between(acw, 'data-testid="auto-compact-window-add"', "</button>"), /<Plus className="([^"]+)" \/>/),
  acwRemove: pick(perModel, /data-testid="auto-compact-window-model-remove"[\s\S]*?className="([^"]+)"/),
  acwRemoveIcon: pick(between(perModel, 'data-testid="auto-compact-window-model-remove"', "</button>"), /<Trash2 className="([^"]+)" \/>/),
  rateRow: pick(rate, /<div className="([^"]+)">\s*<label className="[^"]+" htmlFor="rate-limit-threshold-input"/),
  rateInput: pick(rate, /id="rate-limit-threshold-input"[\s\S]*?className="([^"]+)"/),
  rename: pick(heal, /data-testid="import-collision-rename-input"\s+className="([^"]+)"/),
  // The header's search box (page.tsx:282-313, U21p13o).
  header: pick(page, /<header className="([^"]+)">/),
  searchOuter: pick(header, /<div className="([^"]+)">\s*<div className="[^"]+">\s*<Search /),
  searchWrap: pick(header, /<div className="([^"]+)">\s*<Search /),
  searchIcon: pick(header, /<Search className="([^"]+)" \/>/),
  search: pick(header, /aria-label="Search settings"\s+className="([^"]+)"/),
  searchClear: pick(header, /aria-label="Clear search"\s+className="([^"]+)"/),
  searchX: pick(between(header, 'aria-label="Clear search"', "</button>"), /<X className="([^"]+)" \/>/),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const app = realpathSync(fileURLToPath(new URL("../../app", import.meta.url)));
const components = realpathSync(fileURLToPath(new URL("../../components", import.meta.url)));
const globalsCss = globals.build(
  new Scanner({
    sources: [
      { base: app, pattern: "settings/page.tsx", negated: false },
      { base: components, pattern: "settings/*.tsx", negated: false },
    ],
  }).scan(),
);
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES =
  [["Regular", 400], ["Medium", 500]]
    .map(([name, weight]) => `@font-face { font-family: "Geist"; src: url("${fonts}Geist-${name}.ttf"); font-weight: ${weight}; }`)
    .join("\n") + `\n@font-face { font-family: "Geist Mono"; src: url("${fonts}GeistMono-Regular.ttf"); font-weight: 400; }`;
// next/font/google's `.variable` classes on <html> (app/layout.tsx).
const NEXT_FONTS = `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

// A Section (page.tsx's `Section`), its body holding `inner`.
const section = (inner) => `<section class="${C.section}"><h2 class="text-sm font-medium">T</h2><div class="${C.sectionBody}">${inner}</div></section>`;
// A `Field`: its caps label, then the control.
const field = (inner) => `<label class="${C.fieldLabel}"><div class="mb-1 text-[10px] uppercase tracking-wide">L</div>${inner}</label>`;
const input = (name, cls, value = "x") => `<input data-m="${name}" value="${value}" class="${cls}">`;
// A lucide-react icon's <svg> (its 24 px attributes, sized by the class).
const icon = (name, cls) =>
  `<svg data-m="${name}" xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" class="lucide ${cls}"></svg>`;
// The header (800 px wide, so `max-w-md` holds the box), "Settings" and the
// search box with its icon and, holding text, its clear button.
const SEARCH =
  `<header data-m="header" class="${C.header}"><span class="font-medium">Settings</span><div class="${C.searchOuter}"><div data-m="searchWrap" class="${C.searchWrap}">` +
  icon("searchIcon", C.searchIcon) +
  `<input data-m="search" value="mod" placeholder="Search settings" class="${C.search}">` +
  `<button data-m="searchClear" class="${C.searchClear}">${icon("searchX", C.searchX)}</button></div></div><button class="rounded-md border px-2 py-0.5">Refresh</button></header>` +
  `<header class="${C.header}"><div class="${C.searchOuter}"><div class="${C.searchWrap}"><input data-m="searchEmpty" value="" placeholder="Search settings" class="${C.search}"></div></div></header>`;

const CASES = section(
  [
    field(input("model", C.model)),
    `<ul class="space-y-1"><li class="${C.envRow}"><code class="flex-1 truncate font-mono text-[11px]">FOO</code>${input("envValue", C.envValue)}<button class="rounded p-0.5">x</button></li></ul>`,
    `<div class="${C.envAddRow}">${input("envKey", C.envKey, "")}${input("envNewValue", C.envNewValue, "")}<button data-m="envAdd" class="${C.envAdd}">Add</button></div>`,
    field(`<div class="${C.otherRow}">${input("otherText", C.otherText)}<button class="shrink-0 rounded p-1">x</button></div>`),
    `<div class="${C.addKeyRow}">${input("addKeyName", C.addKeyName, "")}<select class="rounded-md border px-2 py-1 text-[11px]"><option>string</option></select><button class="rounded-md px-2 py-1 text-[11px]">Add key</button></div>`,
    `<div class="${C.catalogBox}"><div class="mb-1 flex items-center gap-2"><span class="font-mono text-xs">k</span></div><p class="mb-2 text-[11px] leading-4">d</p>${input("catalog", C.catalogInput)}</div>`,
    `<div class="${C.catalogBox}"><ul class="space-y-1.5"><li class="${C.pickerRow}">${input("pickerId", C.pickerId)}${input("pickerLabel", C.pickerLabel)}</li></ul></div>`,
    `<div class="${C.catalogBox}"><div class="${C.pricingCellWrap}"><span>Pricing multiplier:</span><div class="w-20">${input("pricingCell", C.pricingCell)}</div></div>` +
      `<ul class="space-y-2"><li class="rounded border p-2"><div class="mb-1.5 flex items-center gap-1.5">${input("pricingKey", C.pricingKey)}</div></li></ul></div>`,
    `<div class="${C.acwBox}">${input("acwTop", C.acwInput)}<ul class="mt-2 space-y-1.5"><li><div class="${C.acwModelRow}"><span class="min-w-0 flex-1 truncate font-mono text-[11px]">m</span>${input("acwModel", C.acwModel)}` +
      `<button data-m="acwRemove" class="${C.acwRemove}">${icon("acwRemoveIcon", C.acwRemoveIcon)}</button></div></li></ul>` +
      `<div class="${C.acwAddRow}">${input("acwNewModel", C.acwNewModel, "")}${input("acwNewWindow", C.acwNewWindow, "")}` +
      `<button data-m="acwAdd" disabled class="${C.acwAdd}">${icon("acwAddIcon", C.acwAddIcon)}</button></div></div>`,
  ].join(""),
) +
  `<section class="${C.section}"><div class="${C.rateRow}"><label class="text-[11px]">Custom threshold</label>${input("rate", C.rateInput, "80")}</div></section>` +
  `<div class="flex items-center gap-2">${input("rename", C.rename, "")}</div>` +
  SEARCH;

// Each `[data-m]` box: its border box, padding, border, radius, font and
// line, from the page's left and top.
async function measure(pg) {
  await pg.addStyleTag({ content: FACES + "\n" + NEXT_FONTS + "\n" + globalsCss });
  return await pg.evaluate(async (html) => {
    await document.fonts.load("400 16px Geist");
    await document.fonts.load("400 16px 'Geist Mono'");
    document.body.style.cssText = "margin: 0; padding: 0;";
    document.body.innerHTML = `<div style="width: 800px">${html}</div>`;
    const out = {};
    for (const el of document.querySelectorAll("[data-m]")) {
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      out[el.dataset.m] = {
        x: r.left,
        y: r.top,
        width: r.width,
        height: r.height,
        padding: [s.paddingTop, s.paddingRight, s.paddingBottom, s.paddingLeft].map(parseFloat),
        border: parseFloat(s.borderTopWidth),
        radius: parseFloat(s.borderTopLeftRadius),
        family: s.fontFamily.split(",")[0].replace(/"/g, "").trim(),
        size: parseFloat(s.fontSize),
        line: parseFloat(s.lineHeight),
        color: s.color,
        background: s.backgroundColor,
        borderColor: s.borderTopColor,
        placeholder: el.tagName === "INPUT" ? getComputedStyle(el, "::placeholder").color : null,
        // The text's start: where a caret at 0 is drawn.
        textLeft: el.tagName === "INPUT" ? r.left + parseFloat(s.borderLeftWidth) + parseFloat(s.paddingLeft) : null,
      };
    }
    return out;
  }, CASES);
}

const m = await withPage(measure);
if (process.env.SETTINGS_INPUTS_PRINT) console.log(JSON.stringify(m, null, 1));

// What the native boxes pin: (height, padding x, padding y, family, size,
// line), all with a 1 px border and a 6 px radius (`rounded-md`).
const MONO = "Geist Mono";
const SANS = "Geist";
const EXPECT = {
  // `px-2 py-1.5 font-mono text-xs`: 30 px.
  model: [30, 8, 6, MONO, 12, 16],
  otherText: [30, 8, 6, MONO, 12, 16],
  catalog: [30, 8, 6, MONO, 12, 16],
  // `px-2 py-1 font-mono text-[11px]`: 26.5 px.
  envValue: [26.5, 8, 4, MONO, 11, 16.5],
  envKey: [26.5, 8, 4, MONO, 11, 16.5],
  envNewValue: [26.5, 8, 4, MONO, 11, 16.5],
  addKeyName: [26.5, 8, 4, MONO, 11, 16.5],
  pickerId: [26.5, 8, 4, MONO, 11, 16.5],
  pricingKey: [26.5, 8, 4, MONO, 11, 16.5],
  acwTop: [26.5, 8, 4, MONO, 11, 16.5],
  acwModel: [26.5, 8, 4, MONO, 11, 16.5],
  acwNewModel: [26.5, 8, 4, MONO, 11, 16.5],
  acwNewWindow: [26.5, 8, 4, MONO, 11, 16.5],
  // `px-2 py-1 text-[11px]`, the UI face: 26.5 px.
  pickerLabel: [26.5, 8, 4, SANS, 11, 16.5],
  // `px-1.5 py-1 font-mono text-[10px]`: 25 px.
  pricingCell: [25, 6, 4, MONO, 10, 15],
  // `px-2 py-1 font-mono text-xs`: 26 px.
  rate: [26, 8, 4, MONO, 12, 16],
  // `px-2 py-1 text-xs`: 26 px.
  rename: [26, 8, 4, SANS, 12, 16],
};

test("each Settings text box's height, padding, font and line", () => {
  for (const [name, [height, x, y, family, size, line]] of Object.entries(EXPECT)) {
    const b = m[name];
    assert.ok(b, name);
    assert.equal(b.height, height, `${name} height`);
    assert.deepEqual(b.padding, [y, x, y, x], `${name} padding`);
    assert.equal(b.border, 1, `${name} border`);
    assert.equal(b.radius, 6, `${name} radius`);
    assert.equal(b.family, family, `${name} family`);
    assert.equal(b.size, size, `${name} size`);
    assert.equal(b.line, line, `${name} line`);
  }
});

test("the fixed-width boxes", () => {
  // `w-20` (the thresholds, the pricing multiplier's wrapper), `w-28` (the
  // per-model windows), `w-44` (the rename box).
  assert.equal(m.rate.width, 80);
  assert.equal(m.pricingCell.width, 80);
  assert.equal(m.acwModel.width, 112);
  assert.equal(m.acwNewWindow.width, 112);
  assert.equal(m.rename.width, 176);
});

test("the Environment add row stretches Add to its boxes", () => {
  // `mt-2 flex gap-2`, no `items-center`: "Add" is as tall as the boxes.
  assert.equal(m.envAdd.height, 26.5);
  assert.equal(m.envKey.height, 26.5);
});

// U21p13o: the header's search box (page.tsx:296-313) is `py-1 pl-8 pr-7
// text-xs` in the UI face: 26 px, `max-w-md`, the text 33 px in (the border
// and `pl-8`), 29 px clear of the right edge (`pr-7`). The search icon is
// `absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2`: 14 px, 10 px in,
// centred; the clear button `absolute right-1.5 top-1/2 h-5 w-5
// -translate-y-1/2 rounded`: 20 px, 6 px from the right, centred, its X
// 12 px in its middle. Both muted; the placeholder is the text colour at 50%
// (Tailwind v4's preflight, U43a2).
test("the header's search box, its icon and its clear button", () => {
  const s = m.search;
  assert.equal(s.height, 26);
  assert.equal(s.width, 448);
  assert.deepEqual(s.padding, [4, 28, 4, 32]);
  assert.equal(s.border, 1);
  assert.equal(s.radius, 6);
  assert.equal(s.family, "Geist");
  assert.equal(s.size, 12);
  assert.equal(s.line, 16);
  assert.equal(s.textLeft - s.x, 33);
  assert.equal(s.background, m.rename.background, "bg-[var(--panel-2)]");
  assert.equal(s.borderColor, m.rename.borderColor, "border-[var(--border)]");
  assert.equal(m.searchEmpty.height, 26);
  // Centred in the `h-9` header, under its 1 px bottom border.
  assert.equal(m.header.height, 36);
  assert.equal(s.y - m.header.y, 4.5);

  const i = m.searchIcon;
  assert.deepEqual([i.width, i.height], [14, 14]);
  assert.equal(i.x - s.x, 10);
  assert.equal(i.y - s.y, 6);

  const b = m.searchClear;
  assert.deepEqual([b.width, b.height], [20, 20]);
  assert.equal(s.x + s.width - (b.x + b.width), 6);
  assert.equal(b.y - s.y, 3);
  assert.equal(b.radius, 4);
  const x = m.searchX;
  assert.deepEqual([x.width, x.height], [12, 12]);
  assert.deepEqual([x.x - b.x, x.y - b.y], [4, 4]);

  assert.equal(i.color, b.color, "both text-[var(--muted)]");
  assert.notEqual(i.color, s.color);
  assert.match(s.placeholder, /^oklab\(.* \/ 0\.5\)$/, "currentcolor at 50%");
});

// U21p13q: the auto-compact field's add and remove are `p-1` icon buttons
// (page.tsx:2519-2534, :2595-2603): a 1 px border and `p-1` around a 12 px
// lucide icon, 22 px square, `rounded-md`, centred on their row's 26.5 px
// boxes; the add's Plus in the accent, at 40 % while disabled; the remove's
// Trash2 muted.
test("the auto-compact field's icon buttons", () => {
  for (const [b, i, beside] of [["acwAdd", "acwAddIcon", "acwNewWindow"], ["acwRemove", "acwRemoveIcon", "acwModel"]]) {
    const [button, glyph, box] = [m[b], m[i], m[beside]];
    assert.deepEqual([button.width, button.height, button.border, button.radius, button.padding], [22, 22, 1, 6, [4, 4, 4, 4]], b);
    assert.deepEqual([glyph.width, glyph.height, glyph.x - button.x, glyph.y - button.y], [12, 12, 5, 5], i);
    assert.equal(button.y - box.y, (box.height - button.height) / 2, `${b} centred`);
    assert.equal(button.background, m.rename.background, `${b}: bg-[var(--panel-2)]`);
  }
  assert.equal(m.acwRemove.color, m.searchIcon.color, "the remove is text-[var(--muted)]");
  assert.notEqual(m.acwAdd.color, m.acwRemove.color, "the add is text-[var(--accent)]");
});
