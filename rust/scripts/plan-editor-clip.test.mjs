// The plan card (PlanOverlay.tsx) in headless Chromium, on static pages
// (no dev server): `node --test rust/scripts/plan-editor-clip.test.mjs`.
//
// U21c2t1. Measure actual glyph pixels, since scrollHeight alone cannot
// distinguish a fixed content clip from padding that scrolls out of view.
// U43a (below). The feedback row's geometry and the body it shares.
// U43a1, U43b (third). The feedback boxes' insides, and the permission
// card's deny panel around its box.
// U21c2t (last). Where the editor's and the feedback boxes' text goes:
// their rows, scroll range, clip and wrap width.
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
const components = realpathSync(fileURLToPath(new URL("../../components", import.meta.url)));
// U43b adds the permission card's classes (its deny panel, below).
const globalsCss = globals.build(
  new Scanner({
    sources: [
      { base: components, pattern: "overlays/{Overlay,PlanOverlay}.tsx", negated: false },
      { base: components, pattern: "chat/PermissionPrompt.tsx", negated: false },
    ],
  }).scan(),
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

// ---- U43a1, U43b: the feedback boxes' insides and the deny panel ----------
//
// The plan card's feedback textarea (PlanOverlay.tsx:165-180) and the
// permission card's deny feedback (PermissionPrompt.tsx:670-704) have the
// same classes and `rows={2}`, under the same label classes, so
// claudius-prompts draws both with one helper (`view::feedback`). Read
// here: each box's type, padding, border and colours (blurred and with the
// focus, off a 2x screenshot), its placeholder's colour, the width of a
// sample in its font, the label's tracking; and the deny panel around its
// box, on the permission card's static page (PermissionPrompt.tsx:412-707,
// the modal's classes, the footer's buttons row and the panel), at a
// 1280 px window (the card's 620 px) and a 500 px one (92vw, 460 px).

const permissionSource = readFileSync(new URL("../../components/chat/PermissionPrompt.tsx", import.meta.url), "utf8");
// The modal's footer: the docked card above it has Allow / Deny buttons of
// its own.
const footerSource = permissionSource.slice(permissionSource.indexOf('<div className="shrink-0">'));
const DENY = {
  layer: pick(permissionSource, /className="(fixed inset-0 z-50[^"]+)"\s+data-permission-modal/),
  card: pick(permissionSource, /data-testid="permission-card"\s+className="([^"]+)"/),
  scroll: pick(permissionSource, /data-testid="permission-scroll" className="([^"]+)"/),
  buttons: pick(footerSource, /<div className="shrink-0">\s*<div className="([^"]+)"/),
  allow: pick(footerSource, /kind: "allow_once" \}\)\}\s+className="([^"]+)"/),
  toggleBox: pick(footerSource, /<div className="(ml-auto [^"]+)">\s*<button\s+onClick=\{\(\) => setShowDeny/),
  toggle: pick(footerSource, /setShowDeny\(\(s\) => !s\)\}\s+className="([^"]+)"/),
  panel: pick(footerSource, /\{showDeny && \(\s*<div className="([^"]+)"/),
  label: pick(footerSource, /<label className="([^"]+)">\s*Optional feedback/),
  textarea: pick(footerSource, /placeholder="Why are you denying[^"]*"\s+rows=\{2\}\s+className="([^"]+)"/),
  rows: Number(pick(footerSource, /placeholder="Why are you denying[^"]*"\s+rows=\{(\d+)\}/)),
  row: pick(footerSource, /<div className="(mt-2 [^"]+)">/),
  plain: pick(footerSource, /onClick=\{\(\) => onResolve\(\{ kind: "deny" \}\)\}[^]*?className="([^"]+)"/),
  withFeedback: pick(footerSource, /message: feedback \|\| undefined \}\)\}\s+className="([^"]+)"/),
};

function denyHtml() {
  const D = DENY;
  return `<div class="${D.layer}">
  <div data-testid="permission-card" class="${D.card}">
    <div class="${D.scroll}"><div style="height: 120px"></div></div>
    <div class="shrink-0">
      <div class="${D.buttons}"><button class="${D.allow}">Allow once</button><div class="${D.toggleBox}"><button class="${D.toggle}">Cancel deny</button></div></div>
      <div class="${D.panel}" id="deny-panel">
        <label class="${D.label}">Optional feedback for Claude</label>
        <textarea id="deny-feedback" rows="${D.rows}" class="${D.textarea}" placeholder="Why are you denying this? (sent back to Claude as the deny message)"></textarea>
        <div class="${D.row}" id="deny-row"><button class="${D.plain}" id="deny-plain">Deny without feedback</button><button class="${D.withFeedback}" id="deny-with">Deny with feedback</button></div>
      </div>
    </div>
  </div>
</div>`;
}

// The text the native tests type into the boxes.
const SAMPLE = "Keep the old API";

// A feedback textarea and the label over it, in `box`'s parent.
async function inside(page, box) {
  const read = await page.evaluate(([box, sample]) => {
    const el = document.querySelector(box);
    const cs = getComputedStyle(el);
    const probe = document.createElement("span");
    probe.style.color = `color-mix(in oklab, ${cs.color} 50%, transparent)`;
    document.body.append(probe);
    const half = getComputedStyle(probe).color;
    probe.style.color = "var(--muted)";
    const muted = getComputedStyle(probe).color;
    // The sample's advance in the box's font.
    probe.style.color = "";
    probe.style.font = cs.font;
    probe.style.whiteSpace = "pre";
    probe.textContent = sample;
    const sampleWidth = probe.getBoundingClientRect().width;
    probe.remove();
    const label = el.parentElement.querySelector("label");
    const ls = getComputedStyle(label);
    const range = document.createRange();
    range.selectNodeContents(label);
    const row = el.parentElement.getBoundingClientRect();
    const r = el.getBoundingClientRect();
    return {
      box: [r.left - row.left, r.top - row.top, r.width, r.height],
      parentContent: row.width - parseFloat(getComputedStyle(el.parentElement).paddingLeft) * 2,
      display: cs.display,
      boxSizing: cs.boxSizing,
      padding: [cs.paddingTop, cs.paddingRight, cs.paddingBottom, cs.paddingLeft],
      border: [cs.borderTopWidth, cs.borderTopStyle, cs.borderTopLeftRadius],
      type: [cs.fontFamily.split(",")[0], cs.fontSize, cs.lineHeight, cs.fontWeight, cs.letterSpacing],
      colors: [cs.color, cs.backgroundColor, cs.borderTopColor],
      outline: getComputedStyle(el).outlineStyle,
      placeholderIsHalf: getComputedStyle(el, "::placeholder").color === half,
      placeholderIsMuted: getComputedStyle(el, "::placeholder").color === muted,
      sampleWidth,
      label: [ls.fontSize, ls.lineHeight, ls.letterSpacing, ls.textTransform, ls.color],
      labelWidth: range.getBoundingClientRect().width,
    };
  }, [box, SAMPLE]);
  // The border's and the inside's colours at 2x: the top border's middle,
  // and the padding by the bottom right corner.
  const shot = async () => {
    const png = await page.locator(box).screenshot({ caret: "hide", scale: "device" });
    return page.evaluate(async (data) => {
      const image = new Image();
      image.src = "data:image/png;base64," + data;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, 0, 0);
      const at = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data.slice(0, 3));
      const mid = Math.floor(image.width / 2);
      return { border: [at(mid, 0), at(mid, 1), at(0, 50), at(1, 50)], inside: at(image.width - 6, image.height - 6) };
    }, png.toString("base64"));
  };
  const blurred = await shot();
  await page.focus(box);
  const focused = await shot();
  await page.evaluate(() => document.activeElement.blur());
  return { ...read, blurred, focused };
}

async function measureFeedback(page, version) {
  await page.addStyleTag({ content: `${FACES}\n${globalsCss}\n${NEXT_FONTS}` });
  const out = { version, sameClasses: [CARD.textarea === DENY.textarea, CARD.label === DENY.label], rows: DENY.rows, themes: {} };
  for (const theme of ["dark", "light"]) {
    await page.evaluate((t) => (document.documentElement.dataset.theme = t), theme);
    await card(page, { width: 1280, height: 800 });
    const plan = await inside(page, '[data-testid="plan-feedback"]');
    const deny = [];
    for (const [width, height] of [[1280, 800], [500, 700]]) {
      await page.setViewportSize({ width, height });
      await page.evaluate((html) => {
        document.body.innerHTML = html;
      }, denyHtml());
      await page.evaluate(() => document.fonts.ready);
      const panel = await page.evaluate(() => {
        const q = (s) => document.querySelector(s);
        const p = q("#deny-panel").getBoundingClientRect();
        const at = (s) => {
          const r = q(s).getBoundingClientRect();
          return [r.left - p.left, r.top - p.top, r.width, r.height];
        };
        const textarea = q("#deny-feedback");
        textarea.style.display = "block";
        const ifBlock = q("#deny-panel").getBoundingClientRect().height;
        textarea.style.display = "";
        const line = getComputedStyle(q("#deny-panel"));
        return {
          card: q('[data-testid="permission-card"]').getBoundingClientRect().width,
          panel: [p.width, p.height],
          labelAt: at("#deny-panel label"),
          row: at("#deny-row"),
          plain: at("#deny-plain"),
          with: at("#deny-with"),
          ifBlock,
          font: [line.fontSize, line.lineHeight],
        };
      });
      deny.push({ width, height, ...panel, ...(await inside(page, "#deny-feedback")) });
    }
    out.themes[theme] = { plan, deny };
  }
  return out;
}

// The numbers claudius-prompts' feedback_fields.rs holds the native boxes
// and the deny panel to.
test("the feedback boxes' insides and the deny panel (U43a1, U43b)", async (t) => {
  const launch = { ignoreDefaultArgs: ["--hide-scrollbars"] };
  const result = await withPage(measureFeedback, launch);
  t.diagnostic(JSON.stringify(result));
  // One helper draws both: the same textarea and label classes.
  assert.deepEqual(result.sameClasses, [true, true]);
  assert.equal(result.rows, 2);
  const rgb = ([r, g, b]) => `rgb(${r}, ${g}, ${b})`;
  // --foreground, --panel-2, --border, `--accent` at 60% over --panel-2,
  // --muted.
  const COLORS = {
    dark: { text: [231, 231, 234], panel2: [26, 26, 31], border: [42, 42, 49], focus: [140, 81, 64], muted: [154, 154, 163] },
    light: { text: [26, 26, 31], panel2: [241, 239, 233], border: [216, 212, 204], focus: [211, 146, 109], muted: [107, 107, 113] },
  };
  for (const [theme, { plan, deny }] of Object.entries(result.themes)) {
    const c = COLORS[theme];
    const boxes = [["plan 1280x800", plan, 982], ...deny.map((d) => [`deny ${d.width}x${d.height}`, d, d.card - 2 - 32])];
    for (const [where, box, width] of boxes) {
      const at = `${theme} ${where}`;
      // `w-full rounded-md border p-2 text-xs` with `rows={2}`: 16 px in
      // and 32 down in its row (U43a), the row's content wide, 50 tall:
      // 1 + 8 + 2 x 16 + 8 + 1. Its text starts 9 px in from each edge.
      assert.deepEqual(box.box, [16, 32, width, 50], at);
      assert.equal(box.parentContent, width, at);
      assert.deepEqual([box.display, box.boxSizing], ["inline-block", "border-box"], at);
      assert.deepEqual(box.padding, ["8px", "8px", "8px", "8px"], at);
      assert.deepEqual(box.border, ["1px", "solid", "6px"], at);
      // Preflight's `font: inherit` (the page's Geist) at `text-xs`.
      assert.deepEqual(box.type, ["Geist", "12px", "16px", "400", "normal"], at);
      assert.equal(box.sampleWidth, 90.234375, at);
      // `color: inherit` (--foreground), `bg-[var(--panel-2)]`, `border-[var(--border)]`;
      // `focus:outline-none`, and `focus:border-[var(--accent)]/60` drawn
      // over the box's own background.
      assert.deepEqual(box.colors, [rgb(c.text), rgb(c.panel2), rgb(c.border)], at);
      assert.equal(box.outline, "none", at);
      assert.deepEqual(box.blurred, { border: Array(4).fill(c.border), inside: c.panel2 }, at);
      assert.deepEqual(box.focused, { border: Array(4).fill(c.focus), inside: c.panel2 }, at);
      // Preflight's placeholder: the text colour at 50%, not --muted.
      assert.deepEqual([box.placeholderIsHalf, box.placeholderIsMuted], [true, false], at);
      // `text-[10px] uppercase tracking-wide`: 0.025em is 0.25 px after
      // every character.
      assert.deepEqual(box.label, ["10px", "15px", "0.25px", "uppercase", rgb(c.muted)], at);
    }
    // "TELL CLAUDE WHAT TO CHANGE (OPTIONAL)", 37 characters, and
    // "OPTIONAL FEEDBACK FOR CLAUDE", 28: 9.25 and 7 px of it.
    assert.equal(plan.labelWidth, 218.734375, theme);
    for (const d of deny) {
      const at = `${theme} deny ${d.width}x${d.height}`;
      assert.equal(d.card, d.width === 1280 ? 620 : 460, at);
      assert.equal(d.labelWidth, 173.734375, at);
      // `border-t px-4 py-3`: the label 13 px down, 15 tall, `mb-1`; the
      // box 32 down, 50 tall; the 7 px the panel's line (16 px Geist at
      // 1.5) descends below the inline-block box, as in the plan's row
      // (as a block the panel is 132); the `mt-2` row 97 down, its
      // `px-3 py-1.5 text-xs` buttons 30 tall; `pb-3`: 139.
      assert.deepEqual(d.font, ["16px", "24px"], at);
      assert.deepEqual(d.panel, [d.card - 2, 139], at);
      assert.deepEqual(d.labelAt, [16, 13, d.card - 34, 15], at);
      assert.deepEqual(d.row, [16, 97, d.card - 34, 30], at);
      assert.deepEqual([d.plain[1], d.plain[3], d.with[1], d.with[3]], [97, 30, 97, 30], at);
      assert.deepEqual([d.plain[2], d.with[2]], [153.21875, 133.34375], at);
      assert.equal(d.ifBlock, 132, at);
    }
  }
  assert.deepEqual(await withPage(measureFeedback, launch), result);
});

// ---- U21c2t: where the editor's and the feedback boxes' text goes ---------
//
// The plan editor at its 1280 x 800 place (the 1022 px panel inside the
// card's border, 55vh: 440 px tall; PlanOverlay.tsx:142, U21c2r) and the
// three feedback boxes U43a1 measured (the plan's in the 1280 px card, the
// deny box in the 620 and 460 px permission cards), filled with long text
// and scrolled, on the compiled globals.css and the bundled fonts, in the
// light palette (dark text on a light box: ink is a red channel under 128,
// and the boxes' borders and focus border aren't). Read off 2x screenshots
// (device pixels): each box's ink rows, scrolled through every phase of
// its line pitch, so a fixed clip anywhere inside the box shows as a band
// the text never reaches. And the text's wrap width: how many `M`s fit on
// one row.

// The plan the native tests type: sixty rows of capitals (cap-height ink
// in every row, so its top marks the row).
const EDIT_LINES = 60;
const EDIT_TEXT = Array(EDIT_LINES).fill("MMMMMMMMMMMMMMMMMMMMMMMM").join("\n");
// A feedback box's: twenty short rows.
const FEEDBACK_LINES = 20;
const FEEDBACK_TEXT = Array(FEEDBACK_LINES).fill("MMMMMMMMMMMM").join("\n");

// The ink rows of `selector`'s 2x screenshot between CSS x0 and x1, as
// device rows from the screenshot's top, and the screenshot's height.
async function inkRows(page, selector, [x0, x1]) {
  const png = await page.locator(selector).screenshot({ caret: "hide", scale: "device" });
  return page.evaluate(async ([data, x0, x1]) => {
    const image = new Image();
    image.src = "data:image/png;base64," + data;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const ctx = canvas.getContext("2d");
    ctx.drawImage(image, 0, 0);
    const [l, r] = [x0 * 2, x1 * 2];
    const pixels = ctx.getImageData(l, 0, r - l, image.height).data;
    const rows = [];
    for (let y = 0; y < image.height; y++) {
      for (let x = 0; x < r - l; x++) {
        if (pixels[(y * (r - l) + x) * 4] < 128) {
          rows.push(y);
          break;
        }
      }
    }
    return { rows, height: image.height };
  }, [png.toString("base64"), x0, x1]);
}

// The first device row of each run of ink rows.
const runStarts = (rows) => rows.filter((y, i) => i === 0 || rows[i - 1] !== y - 1);

// How many `ch`s fit on one row of the textarea `selector` (its height
// freed so its scroll height follows its rows).
async function perRow(page, selector, ch) {
  return page.evaluate(([selector, ch]) => {
    const el = document.querySelector(selector);
    const [style, value] = [el.style.cssText, el.value];
    el.style.minHeight = "0";
    el.style.height = "0px";
    el.value = ch;
    const one = el.scrollHeight;
    let n = 1;
    while (n < 1000) {
      el.value = ch.repeat(n + 1);
      if (el.scrollHeight > one) break;
      n++;
    }
    el.style.cssText = style;
    el.value = value;
    return n;
  }, [selector, ch]);
}

// The box `selector` holding `text`, scrolled: its geometry, the rows its
// ink starts on at the top, the ink's distance from the box's inner top
// and bottom edges (inside a border of `border` px) at the bottom of its
// scroll and, least, across the `phases` scroll offsets from `from`, and
// its wrap.
async function scrolled(page, selector, text, { border, phases, from, ink }) {
  await page.evaluate(([selector, text]) => {
    const el = document.querySelector(selector);
    el.value = text;
    el.focus();
    el.setSelectionRange(0, 0);
    el.scrollTop = 0;
  }, [selector, text]);
  const geometry = await page.evaluate((selector) => {
    const el = document.querySelector(selector);
    const cs = getComputedStyle(el);
    return {
      size: [el.offsetWidth, el.offsetHeight],
      client: [el.clientWidth, el.clientHeight],
      padding: [cs.paddingTop, cs.paddingRight, cs.paddingBottom, cs.paddingLeft],
      line: cs.lineHeight,
      scrollRange: el.scrollHeight - el.clientHeight,
    };
  }, selector);
  const edge = 2 * border;
  const distances = async () => {
    const { rows, height } = await inkRows(page, selector, ink);
    if (!rows.length) throw new Error(`no ink in ${selector}`);
    return { rows, gaps: [rows[0] - edge, height - 1 - edge - rows.at(-1)] };
  };
  const top = (await distances()).rows;
  const setTop = (y) => page.evaluate(([s, y]) => (document.querySelector(s).scrollTop = y, document.querySelector(s).scrollTop), [selector, y]);
  const gaps = [];
  for (let i = 0; i < phases; i++) {
    assert.equal(await setTop(from + i), from + i);
    gaps.push((await distances()).gaps);
  }
  assert.equal(await setTop(geometry.scrollRange), geometry.scrollRange);
  const end = (await distances()).gaps[1];
  return {
    ...geometry,
    // The first six rows' ink tops at scroll 0, from the box's inner top.
    rowTops: runStarts(top).slice(0, 6).map((y) => y - edge),
    end,
    clip: [0, 1].map((side) => Math.min(...gaps.map((pair) => pair[side]))),
    perRow: await perRow(page, selector, "M"),
  };
}

async function measureEdges(page, version) {
  await page.addStyleTag({ content: `${FACES}\n${globalsCss}\n${NEXT_FONTS}` });
  await page.evaluate(() => (document.documentElement.dataset.theme = "light"));
  const out = { version };
  // The editor (`autoFocus`, so `--panel-2`): its ink sampled from 16 px
  // in, over its first 8 characters.
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.evaluate((className) => {
    const box = document.createElement("textarea");
    box.id = "plan-editor";
    box.className = className;
    box.spellcheck = false;
    const panel = document.createElement("div");
    panel.style.width = "1022px";
    panel.append(box);
    document.body.replaceChildren(panel);
  }, classes);
  await page.evaluate(() => document.fonts.ready);
  out.editor = await scrolled(page, "#plan-editor", EDIT_TEXT, { border: 0, phases: 39, from: 390, ink: [16, 74] });
  // The feedback boxes, from 9 px in over 8 characters: 16 px lines.
  out.feedback = [];
  // The plan card with a short plan (the native tests' sample), whose body
  // doesn't scroll: no 8 px bar beside it, so the box is 990 px.
  await card(page, { width: 1280, height: 800 });
  await page.evaluate(() => {
    document.querySelector('[data-testid="plan-overlay-preview"]').innerHTML = "<p>Port the prompt cards.</p>";
  });
  out.feedback.push({ where: "plan 1280x800", ...(await scrolled(page, '[data-testid="plan-feedback"]', FEEDBACK_TEXT, { border: 1, phases: 32, from: 96, ink: [9, 89] })) });
  for (const [width, height] of [[1280, 800], [500, 700]]) {
    await page.setViewportSize({ width, height });
    await page.evaluate((html) => (document.body.innerHTML = html), denyHtml());
    await page.evaluate(() => document.fonts.ready);
    out.feedback.push({ where: `deny ${width}x${height}`, ...(await scrolled(page, "#deny-feedback", FEEDBACK_TEXT, { border: 1, phases: 32, from: 96, ink: [9, 89] })) });
  }
  return out;
}

// The numbers claudius-prompts' textarea_edges.rs holds the native editor
// and boxes to.
test("the editor's and the feedback boxes' text scrolls to their edges and wraps at their padding (U21c2t)", async (t) => {
  const launch = { ignoreDefaultArgs: ["--hide-scrollbars"] };
  const result = await withPage(measureEdges, launch);
  t.diagnostic(JSON.stringify(result));
  const e = result.editor;
  // The box, its 16 px padding and 19.5 px lines (`leading-relaxed`): the
  // scroll range is the rows and both paddings less the box, and the
  // scrollbar takes no width (macOS's overlay bar, drawn over the text at
  // the box's right edge), so the text wraps at the box less its padding:
  // 990 px, 137 characters of 7.2 px.
  assert.deepEqual([e.size, e.client], [[1022, 440], [1022, 440]]);
  assert.deepEqual(e.padding, ["16px", "16px", "16px", "16px"]);
  assert.equal(e.line, "19.5px");
  assert.equal(e.scrollRange, EDIT_LINES * 19.5 + 32 - 440);
  assert.equal(e.perRow, 137);
  // Every two rows 78 device pixels (39 px) under the last two: 19.5 px
  // rows, not a rounded 20. Each row's text sits on a whole CSS pixel
  // here (emulated 2x), so the rows step 40 and 38 device pixels.
  assert.deepEqual(e.rowTops.slice(1).map((y, i) => y - e.rowTops[i]), [40, 38, 40, 38, 40]);
  assert.equal(e.rowTops[0], 41);
  // Scrolled through, the text reaches the box's top and bottom edges;
  // scrolled to the end, the 16 px padding shows under the last row (its
  // ink ends 6 px above its line's bottom).
  assert.deepEqual(e.clip, [0, 0]);
  assert.equal(e.end, 44);
  for (const f of result.feedback) {
    // The 1 px border and `p-2`: the text wraps 18 px inside the box (94,
    // 55 and 39 `M`s of 10.286 px in 972, 568 and 408), the overlay bar
    // again taking no width; 16 px rows; scrolled, the text reaches the
    // border's inside edges.
    const at = f.where;
    const width = { "plan 1280x800": 990, "deny 1280x800": 586, "deny 500x700": 426 }[at];
    assert.deepEqual([f.size, f.client], [[width, 50], [width - 2, 48]], at);
    assert.deepEqual(f.padding, ["8px", "8px", "8px", "8px"], at);
    assert.equal(f.line, "16px", at);
    assert.equal(f.scrollRange, FEEDBACK_LINES * 16 + 16 - 48, at);
    assert.equal(f.perRow, { "plan 1280x800": 94, "deny 1280x800": 55, "deny 500x700": 39 }[at], at);
    // Three rows show in the 48 px inside at the top: 8 px of padding,
    // the cap height's ink 3.5 px down each 16 px line.
    assert.deepEqual(f.rowTops, [23, 55, 87], at);
    assert.deepEqual(f.clip, [0, 0], at);
    // At the end, `p-2` under the last row, whose ink ends 4 px above its
    // line's bottom.
    assert.equal(f.end, 24, at);
  }
  assert.deepEqual(await withPage(measureEdges, launch), result);
});
