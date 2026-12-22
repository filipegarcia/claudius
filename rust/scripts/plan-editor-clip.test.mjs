// The plan card (PlanOverlay.tsx) in headless Chromium, on static pages
// (no dev server): `node --test rust/scripts/plan-editor-clip.test.mjs`.
//
// U21c2t1. Measure actual glyph pixels, since scrollHeight alone cannot
// distinguish a fixed content clip from padding that scrolls out of view.
// U43a (below). The feedback row's geometry and the body it shares.
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { compile } from "tailwindcss";
import { withPage } from "./clamp-chromium.mjs";

const source = readFileSync(new URL("../../components/overlays/PlanOverlay.tsx", import.meta.url), "utf8");
const [, classes] = source.match(/<textarea\s+autoFocus\s+value=\{draft\}[^]*?className="([^"]+)"/);
const theme = readFileSync(new URL(import.meta.resolve("tailwindcss/theme.css")), "utf8");
const compiler = await compile(theme + "\n@tailwind utilities;");
const css = compiler.build(classes.split(/\s+/));

async function measure(page, version) {
  await page.setViewportSize({ width: 480, height: 400 });
  await page.addStyleTag({ content: css + `
    :root { --font-mono: "Geist Mono"; --foreground: black; --panel-2: white; }
    textarea { box-sizing: border-box; border: 0; margin: 0; }
  ` });
  const editor = page.locator("textarea");
  await page.evaluate((className) => {
    const box = document.createElement("textarea");
    box.className = className;
    box.spellcheck = false;
    box.value = Array(80).fill("MMMMMMMM").join("\n");
    document.body.replaceChildren(box);
    box.focus();
  }, classes);

  const geometry = await editor.evaluate((box) => ({
    height: box.clientHeight,
    line: getComputedStyle(box).lineHeight,
    scroll: box.scrollHeight,
  }));
  const edges = [];
  // Two lines span 39 CSS pixels. Sweep both phases of the half-pixel
  // pitch, excluding the caret, scrollbar and resize grip from the sample.
  for (const offset of [0, ...Array.from({ length: 39 }, (_, i) => 390 + i), geometry.scroll - geometry.height]) {
    const top = await editor.evaluate((box, y) => (box.scrollTop = y, box.scrollTop), offset);
    assert.equal(top, offset);
    const png = await editor.screenshot({ caret: "hide", scale: "css" });
    edges.push(await page.evaluate(async (data) => {
      const image = new Image();
      image.src = "data:image/png;base64," + data;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = 32;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, -24, 0);
      const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
      const ink = [];
      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i] < 128) ink.push(Math.floor(i / (4 * canvas.width)));
      }
      if (!ink.length) throw new Error("No plan text painted");
      return [ink[0], image.height - 1 - ink.at(-1)];
    }, png.toString("base64")));
  }
  const middle = edges.slice(1, -1);
  return { version, geometry, start: edges[0][0], end: edges.at(-1)[1],
    clip: [0, 1].map((side) => Math.min(...middle.map((pair) => pair[side]))) };
}

test("long plan text scrolls through both padding areas to the textarea edges", async (t) => {
  const result = await withPage(measure);
  t.diagnostic(JSON.stringify(result));
  assert.deepEqual(result.geometry, { height: 220, line: "19.5px", scroll: 1592 });
  assert.ok(result.start >= 16 && result.end >= 16);
  assert.deepEqual(result.clip, [0, 0]);
  assert.deepEqual(await withPage(measure), result);
});

// ---- U43a: the plan card's inline feedback row (CC 2.1.341) ---------------
//
// The card on a static page, class for class: Overlay.tsx's layer, panel,
// header and body around PlanOverlay.tsx's note, the long plan's preview
// (over its 70vh in every window tried), the `plan-feedback-row` and the
// footer, each element's classes read from the two sources, their CSS
// compiled from app/globals.css (preflight, the theme, `scroll-thin`) for
// the classes the two files use, the bundled Geist fonts under
// next/font's variables. Scrollbars are drawn (`--hide-scrollbars`
// dropped), so the body's 8 px `scroll-thin` bar takes its width when it
// scrolls, as in the desktop app.

const overlaySource = readFileSync(new URL("../../components/overlays/Overlay.tsx", import.meta.url), "utf8");
const pick = (src, re) => {
  const m = src.match(re);
  if (!m) throw new Error(`no ${re} in the source`);
  return m[1];
};
const CARD = {
  layer: pick(overlaySource, /"(fixed inset-0 [^"]+?) ?"/) + " " + pick(overlaySource, /\? "(bg-black\/60[^"]*)"/),
  panel: pick(overlaySource, /className="(pointer-events-auto flex flex-col[^"]+)"/),
  header: pick(overlaySource, /"(flex items-start gap-3[^"]+)"/),
  heading: pick(overlaySource, /<div className="(min-w-0 flex-1)">/),
  subtitle: pick(overlaySource, /<div className="([^"]+)">\{subtitle/),
  title: pick(overlaySource, /<div className="([^"]+)">\{title\}/),
  headerButton: pick(overlaySource, /onClick=\{onMinimize\}\s+className="([^"]+)"/),
  headerIcon: pick(overlaySource, /<Minus className="([^"]+)"/),
  body: pick(overlaySource, /<div className="([^"]+)">\{children\}/),
  note: pick(source, /<div className="([^"]*border-violet-500\/30[^"]*)">/),
  noteIcon: pick(source, /<ListChecks className="(mr-1[^"]+)"/),
  code: pick(source, /<code className="([^"]+)">acceptEdits/),
  preview: pick(source, /data-testid="plan-overlay-preview"\s+className="([^"]+)"/),
  row: pick(source, /className="([^"]+)" data-testid="plan-feedback-row"/),
  label: pick(source, /<label[^>]*?className="([^"]+)"/),
  textarea: pick(source, /data-testid="plan-feedback"[^]*?className="([^"]+)"/),
  rows: Number(pick(source, /data-testid="plan-feedback"[^]*?rows=\{(\d+)\}/)),
  hint: pick(source, /<p className="([^"]+)" data-testid="plan-feedback-accept-hint"/),
  footer: pick(source, /className="(flex flex-wrap[^"]+)"\s+onKeyDown=\{routeTypingToFeedback\}/),
  acceptAuto: pick(source, /data-testid="plan-accept-auto"[^]*?className="([^"]+)"/),
  accept: [...pick(source, /data-testid="plan-accept"\s[^]*?\?\s*("[^"]+"\s*:\s*"[^"]+")/).matchAll(/"([^"]+)"/g)].map((m) => m[1]),
  edit: pick(source, /setEditing\(true\)\}\s+className="([^"]+)"/),
  reject: [...pick(source, /data-testid="plan-reject"[^]*?\?\s*("[^"]+"\s*:\s*"[^"]+")/).matchAll(/"([^"]+)"/g)].map((m) => m[1]),
  buttonIcon: pick(source, /<Check className="([^"]+)"/),
  toolUseId: pick(source, /<span className="([^"]+)">tool_use_id=/),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const overlays = realpathSync(fileURLToPath(new URL("../../components/overlays", import.meta.url)));
const globalsCss = globals.build(
  new Scanner({ sources: [{ base: overlays, pattern: "{Overlay,PlanOverlay}.tsx", negated: false }] }).scan(),
);
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES = [["Geist", "Geist"], ["Geist Mono", "GeistMono"]]
  .flatMap(([family, file]) =>
    [["Regular", 400], ["Medium", 500], ["SemiBold", 600], ["Bold", 700]].map(
      ([name, weight]) => `@font-face { font-family: "${family}"; src: url("${fonts}${file}-${name}.ttf"); font-weight: ${weight}; }`,
    ),
  )
  .join("\n");
// next/font/google's `.variable` classes on <html> (app/layout.tsx).
const NEXT_FONTS = `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

// The long plan of claudius-app's prompt_layer.rs: nine paragraphs of the
// same sentence.
const PARAGRAPH = "Move the settings reader into its own module and keep the old export for one release. ".repeat(30).trimEnd();

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const svg = (cls) => `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" class="${cls}"></svg>`;

function cardHtml({ auto, feedback }) {
  const C = CARD;
  const button = (cls, label) => `<button class="${cls}">${svg(C.buttonIcon)} ${esc(label)}</button>`;
  return `<div class="${C.layer}">
  <div class="${C.panel}" style="width: min(1024px, 92vw); max-height: 88vh;">
    <header class="${C.header}">
      <div class="${C.heading}"><div class="${C.subtitle}">ExitPlanMode</div><div class="${C.title}">Plan ready for review</div></div>
      <button class="${C.headerButton}" aria-label="Minimize">${svg(C.headerIcon)}</button>
      <button class="${C.headerButton}" aria-label="Close">${svg(C.headerIcon)}</button>
    </header>
    <div class="${C.body}" id="plan-body">
      <div class="${C.note}" id="plan-note">${svg(C.noteIcon)}Claude has produced a plan. Accepting will switch this session to <code class="${C.code}">acceptEdits</code>${
        auto ? ` (or <code class="${C.code}">auto</code>, with Accept &amp; use auto mode)` : ""
      } so the agent can execute it.</div>
      <div data-testid="plan-overlay-preview" class="${C.preview}">${Array(9).fill(`<p dir="auto">${PARAGRAPH}</p>`).join("")}</div>
      <div class="${C.row}" data-testid="plan-feedback-row">
        <label for="plan-feedback-t" class="${C.label}">Tell Claude what to change (optional)</label>
        <textarea id="plan-feedback-t" data-testid="plan-feedback" rows="${C.rows}" class="${C.textarea}" placeholder="e.g. Keep the old API as a deprecated alias \u2014 sent to Claude, which keeps planning">${esc(feedback)}</textarea>${
          feedback.trim()
            ? `\n        <p class="${C.hint}" data-testid="plan-feedback-accept-hint">Accepting runs the plan as is and doesn&apos;t send this \u2014 use Send feedback &amp; keep planning.</p>`
            : ""
        }
      </div>
      <div class="${C.footer}" id="plan-footer">${
        auto ? button(C.acceptAuto, "Accept & use auto mode") : ""
      }${button(auto ? C.accept[0] : C.accept[1], "Accept & execute")}${button(C.edit, "Edit")}${
        feedback.trim() ? button(C.reject[0], "Send feedback & keep planning") : button(C.reject[1], "Reject & iterate")
      }<span class="${C.toolUseId}">tool_use_id=toolu_plan_300</span></div>
    </div>
  </div>
</div>`;
}

async function card(page, { width, height, auto = false, feedback = "" }) {
  await page.setViewportSize({ width, height });
  await page.evaluate((html) => {
    document.body.innerHTML = html;
  }, cardHtml({ auto, feedback }));
  await page.evaluate(() => document.fonts.ready);
  return page.evaluate(() => {
    const q = (s) => document.querySelector(s);
    const rect = (s) => q(s).getBoundingClientRect();
    const row = rect('[data-testid="plan-feedback-row"]');
    const inRow = (s) => {
      const el = q(s);
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.top - row.top, r.height];
    };
    const body = q("#plan-body");
    const panel = q("header").parentElement.getBoundingClientRect();
    // The row with its textarea a block: no line box under it.
    const textarea = q('[data-testid="plan-feedback"]');
    textarea.style.display = "block";
    const rowIfBlock = q('[data-testid="plan-feedback-row"]').getBoundingClientRect().height;
    textarea.style.display = "";
    const line = getComputedStyle(q('[data-testid="plan-feedback-row"]'));
    return {
      panel: [panel.left, panel.top, panel.width, panel.height],
      header: rect("header").height,
      note: rect("#plan-note").height,
      preview: rect('[data-testid="plan-overlay-preview"]').height,
      row: row.height,
      footer: rect("#plan-footer").height,
      label: inRow("label"),
      textarea: inRow("textarea"),
      hint: inRow('[data-testid="plan-feedback-accept-hint"]'),
      rowWidth: row.width,
      rowIfBlock,
      rowFont: [line.fontSize, line.lineHeight],
      textareaDisplay: getComputedStyle(textarea).display,
      scroll: body.scrollHeight - body.clientHeight,
      bar: body.offsetWidth - body.clientWidth,
    };
  });
}

async function measureCard(page, version) {
  await page.addStyleTag({ content: `${FACES}\n${globalsCss}\n${NEXT_FONTS}` });
  const out = { version, rows: CARD.rows, windows: [] };
  for (const [width, height] of [[1280, 800], [1000, 700], [1440, 900], [1440, 1500]]) {
    for (const auto of [false, true]) {
      for (const feedback of ["", "Keep the old API"]) {
        out.windows.push({ width, height, auto, feedback: !!feedback, ...(await card(page, { width, height, auto, feedback })) });
      }
    }
  }
  // The window height from which the 1280 px card's body no longer scrolls.
  let from = null;
  for (let height = 1300; height <= 1500 && from === null; height++) {
    if ((await card(page, { width: 1280, height })).bar === 0) from = height;
  }
  out.scrollsBelow = from;
  return out;
}

// The numbers claudius-prompts' plan_chat_size.rs and claudius-app's
// prompt_layer.rs hold the native card to.
test("the plan card's feedback row and the body it shares (U43a)", async (t) => {
  const launch = { ignoreDefaultArgs: ["--hide-scrollbars"] };
  const result = await withPage(measureCard, launch);
  t.diagnostic(JSON.stringify(result));
  assert.equal(result.rows, 2);
  for (const w of result.windows) {
    const at = `${w.width}x${w.height} auto=${w.auto} feedback=${w.feedback}`;
    // The parts U21c2m measured, and the row: `pt-3` under its 1 px
    // border, the label's 15 px line and `mb-1`, the 50 px textarea, and
    // the 7 px the row's line (16 px Geist at 1.5) descends below the
    // inline-block textarea, whose baseline is its bottom edge (as a block
    // it would end the row at 82); the hint's 15 + `pb-1`.
    assert.deepEqual([w.header, w.note, w.footer], [63.5, 33.5, 59], at);
    assert.equal(w.preview, (7 * w.height) / 10, at);
    assert.deepEqual(w.label, [13, 15], at);
    assert.deepEqual(w.textarea, [32, 50], at);
    assert.deepEqual(w.hint, w.feedback ? [89, 19] : null, at);
    assert.equal(w.row, w.feedback ? 108 : 89, at);
    assert.equal(w.textareaDisplay, "inline-block", at);
    assert.deepEqual(w.rowFont, ["16px", "24px"], at);
    assert.equal(w.rowIfBlock, w.row - 7, at);
    const [panel, scroll] = {
      "1280x800": [[128, 64, 1024, 704], 103],
      "1000x700": [[40, 56, 920, 616], 121],
      "1440x900": [[208, 72, 1024, 792], 85],
      "1440x1500": [[208, 120, 1024, 1297], 0],
    }[`${w.width}x${w.height}`];
    const hint = w.feedback ? 19 : 0;
    assert.deepEqual(w.panel, scroll ? panel : [...panel.slice(0, 3), panel[3] + hint], at);
    assert.equal(w.scroll, scroll ? scroll + hint : 0, at);
    // The body's 8 px `scroll-thin` bar, drawn while it scrolls.
    assert.equal(w.bar, scroll ? 8 : 0, at);
  }
  // Without the hint, the 1280 px card's body scrolls in windows under
  // 1371 px.
  assert.equal(result.scrollsBelow, 1371);
  assert.deepEqual(await withPage(measureCard, launch), result);
});
