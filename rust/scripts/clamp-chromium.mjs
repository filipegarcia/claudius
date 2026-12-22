// Headless Chromium for the clamp goldens' recorders (clamp-golden.mjs and
// clamp-text-golden.mjs): playwright's headless shell on static file://
// pages written to a temp dir (no dev server, no port), with the fonts the
// native app bundles (rust/app/crates/claudius-gpui-theme/assets/fonts:
// Geist and Geist Mono, as next/font serves them to the React UI).
//
// - `measure(cases)` and `read(case, m)`: -webkit-line-clamp boxes and their
//   unclamped twins (clamp-golden.mjs);
// - `withPage(f)` and `lay(pg, cases)`: boxes whose text is set through the
//   DOM (`textContent`, as React sets a text node), every UTF-16 unit's
//   first client rect;
// - `pairTable(pg, ctx)` and `sweep(pg, texts)`: Blink's line-break
//   opportunities;
// - `highlightRuns(pg, cases)`: where a `::highlight()` paints its
//   background, read from a screenshot (clamp-text-golden.mjs, U36c2i);
// - `byteOffsets(s)`: UTF-16 index -> UTF-8 byte offset.
//
// Moved here from the par scratch dirs where U36c2, U36c2a/U36c2b and
// U36c2e/U36c2f/U36c2h wrote them (U36c2m): measure.mjs, dom.mjs and
// breaks.mjs, unchanged but for the paths.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const theme = join(rustDir, "app", "crates", "claudius-gpui-theme");
/** Where the recorders write their goldens by default. */
export const FIXTURES = join(theme, "tests", "fixtures");
const FONTS = join(theme, "assets", "fonts");
const require_ = createRequire(join(repo, "package.json"));
const pw = await import(pathToFileURL(require_.resolve("playwright")).href);
const chromium = pw.chromium ?? pw.default.chromium;
/** The playwright that launches the browser (the goldens name it). */
export const PLAYWRIGHT = JSON.parse(readFileSync(require_.resolve("playwright/package.json"), "utf8")).version;

// The static pages, in a temp dir removed on exit. CLAMP_GOLDEN_SHOTS=<dir>
// also keeps a full-page PNG of each clamp page there.
const DIR = mkdtempSync(join(tmpdir(), "clamp-golden-"));
process.on("exit", () => rmSync(DIR, { recursive: true, force: true }));
const SHOTS = process.env.CLAMP_GOLDEN_SHOTS || null;
const DSF = 2;

const FONT_FACES =
  `@font-face { font-family: "Geist"; src: url("file://${FONTS}/Geist-Regular.ttf"); font-weight: 400; }\n` +
  `@font-face { font-family: "Geist Mono"; src: url("file://${FONTS}/GeistMono-Regular.ttf"); font-weight: 400; }`;

// ------------------------------ clamp boxes -------------------------------
//
// Lays out -webkit-line-clamp boxes and reads, per case:
// - the unclamped twin's lines (UTF-16 ranges, each char's x on its line);
// - the clamped box's last line: which chars Chromium kept before the
//   "\u2026" (a truncated text item is painted from a copy, so a kept char
//   reports its rect twice at the same place; a dropped char once);
// - where the "\u2026" was painted: an "ink" copy of the clamped box whose
//   text is transparent (the ellipsis takes the block's black), with
//   `overflow: visible` so an ellipsis placed past the box still shows;
//   its leftmost ink on the last line, less the "\u2026" glyph's own left
//   bearing (from a reference "\u2026"), is the ellipsis's x.
// A case with `dom: true` gets its text through `textContent` after load,
// as React sets it (U36c2h: a static page's parser would turn a lone "\r"
// into "\n").

function esc(s) {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

// A case: { text, width, lines, whiteSpace, family ("Geist" | "Geist Mono"),
// fontPx, lineHeight }.
function style(c) {
  return (
    `width:${c.width}px; font-family:'${c.family}'; font-size:${c.fontPx}px; ` +
    `line-height:${c.lineHeight}px; white-space:${c.whiteSpace};`
  );
}

function page(cases) {
  let body = "";
  cases.forEach((c, i) => {
    const s = style(c);
    // One row per case, in flow, so a tall twin never reaches the next
    // case's ink strip.
    body += `<div class="row">`;
    const m = c.family === "Geist Mono" ? " mono" : "";
    const t = c.dom ? "" : esc(c.text);
    body += `<div class="box${m}" style="${s}"><div class="c" id="c${i}">${t}</div></div>`;
    body += `<div class="box ink${m}" style="${s}"><div class="c vis" id="k${i}"><span class="t">${t}</span></div></div>`;
    body += `<div class="box twin${m}" style="${s}"><div id="u${i}">${t}</div></div>`;
    body += `</div>\n`;
  });
  return `<!doctype html><html><head><meta charset="utf-8"><style>
${FONT_FACES}
html, body { margin: 0; padding: 0; background: #fff; color: #000; }
body { padding-top: 40px; }
.row { display: flex; align-items: flex-start; gap: 64px; margin: 12px 12px 24px; }
.box { flex: none; outline: 1px solid #f0c0c0; }
/* globals.css:289-297: .font-mono turns ligatures off; the sans keeps them. */
.mono { font-variant-ligatures: none; font-feature-settings: "liga" 0, "calt" 0; }
.twin { outline-color: #c0c0f0; }
.ink { outline: none; }
.c { overflow: hidden; display: -webkit-box; -webkit-box-orient: vertical; }
.c.vis { overflow: visible; }
.t { color: transparent; }
.ref { position: absolute; top: 0; white-space: pre; font-variant-ligatures: none; }
</style></head><body>
<span class="ref" id="refsans" style="left: 1450px; font-family: 'Geist'; font-size: 10px; line-height: 14px;">\u2026</span>
<span class="ref" id="refmono" style="left: 1520px; font-family: 'Geist Mono'; font-size: 10.5px; line-height: 20px;">\u2026</span>
${body}
</body></html>`;
}

// Leftmost and rightmost dark column (CSS px from the element's left) in
// rows [y0, y1) (CSS px from its top) of a PNG of an element.
async function inkSpan(pg, png, y0, y1) {
  const b64 = png.toString("base64");
  return await pg.evaluate(
    async ({ b64, y0, y1, dsf }) => {
      const img = new Image();
      img.src = "data:image/png;base64," + b64;
      await img.decode();
      const cv = document.createElement("canvas");
      cv.width = img.width;
      cv.height = img.height;
      const g = cv.getContext("2d");
      g.drawImage(img, 0, 0);
      const d = g.getImageData(0, 0, cv.width, cv.height).data;
      let lo = null;
      let hi = null;
      const r0 = Math.max(0, Math.round(y0 * dsf));
      const r1 = Math.min(cv.height, Math.round(y1 * dsf));
      for (let y = r0; y < r1; y++) {
        for (let x = 0; x < cv.width; x++) {
          const p = (y * cv.width + x) * 4;
          if (d[p] < 160 && d[p + 1] < 160 && d[p + 2] < 160) {
            if (lo === null || x < lo) lo = x;
            if (hi === null || x > hi) hi = x;
          }
        }
      }
      return { lo: lo === null ? null : lo / dsf, hi: hi === null ? null : (hi + 1) / dsf };
    },
    { b64, y0, y1, dsf: DSF },
  );
}

export async function measure(cases, opts = {}) {
  const html = page(cases);
  const name = opts.name || "measure";
  const file = join(DIR, name + ".html");
  writeFileSync(file, html);
  const browser = await chromium.launch({ headless: true });
  try {
    const pg = await browser.newPage({ deviceScaleFactor: DSF, viewport: { width: 1600, height: 8000 } });
    await pg.goto("file://" + file);
    await pg.evaluate(() => document.fonts.ready);
    await pg.evaluate((cs) => {
      cs.forEach((c, i) => {
        if (!c.dom) return;
        document.getElementById("c" + i).textContent = c.text;
        document.querySelector("#k" + i + " .t").textContent = c.text;
        document.getElementById("u" + i).textContent = c.text;
      });
    }, cases);
    const out = await pg.evaluate((cs) => {
      const rectsOf = (el) => {
        const n = el.firstChild;
        const res = [];
        if (!n) return res;
        for (let i = 0; i < n.length; i++) {
          const r = document.createRange();
          r.setStart(n, i);
          r.setEnd(n, i + 1);
          res.push(Array.from(r.getClientRects()).map((q) => ({ x: q.x, y: q.y, w: q.width })));
        }
        return res;
      };
      const ellW = {
        Geist: document.getElementById("refsans").getBoundingClientRect().width,
        "Geist Mono": document.getElementById("refmono").getBoundingClientRect().width,
      };
      return cs.map((c, i) => {
        const cEl = document.getElementById("c" + i);
        cEl.style.webkitLineClamp = String(c.lines);
        const kEl = document.getElementById("k" + i);
        kEl.style.webkitLineClamp = String(c.lines);
        const uEl = document.getElementById("u" + i);
        const left = uEl.getBoundingClientRect().left;
        return {
          ellW: ellW[c.family],
          left,
          cLeft: cEl.getBoundingClientRect().left,
          twin: rectsOf(uEl),
          clamped: rectsOf(cEl),
          boxHeight: cEl.getBoundingClientRect().height,
          twinHeight: uEl.getBoundingClientRect().height,
        };
      });
    }, cases);
    // The reference ellipses' bearing (ink left - box left).
    const bearing = {};
    for (const [fam, id] of [
      ["Geist", "refsans"],
      ["Geist Mono", "refmono"],
    ]) {
      const el = await pg.$("#" + id);
      const bb = await el.boundingBox();
      const png = await pg.screenshot({ clip: { x: bb.x, y: bb.y, width: 40, height: bb.height } });
      const s = await inkSpan(pg, png, 0, bb.height);
      bearing[fam] = { lo: s.lo, hi: s.hi, w: bb.width };
    }
    for (let i = 0; i < cases.length; i++) {
      const c = cases[i];
      const el = await pg.$("#k" + i);
      const bb = await el.boundingBox();
      // The ink copy's last allowed line, wide enough for a hanging "...".
      const png = await pg.screenshot({
        clip: { x: bb.x - 4, y: bb.y, width: c.width + 56, height: c.lineHeight * c.lines },
      });
      const s = await inkSpan(pg, png, c.lineHeight * (c.lines - 1), c.lineHeight * c.lines);
      out[i].ink = s.lo === null ? null : { lo: s.lo - 4, hi: s.hi - 4 };
      out[i].ellX = s.lo === null ? null : s.lo - 4 - bearing[c.family].lo;
    }
    out.bearing = bearing;
    if (SHOTS) {
      await pg.screenshot({ path: join(SHOTS, name + ".png"), fullPage: true });
    }
    return out;
  } finally {
    await browser.close();
  }
}

// UTF-16 index -> UTF-8 byte offset, for a string.
export function byteOffsets(s) {
  const map = [0];
  let b = 0;
  for (let i = 0; i < s.length; i++) {
    const cu = s.charCodeAt(i);
    if (cu >= 0xd800 && cu <= 0xdbff) {
      map.push(b);
      b += 4;
      i++;
      map.push(b);
      continue;
    }
    b += cu < 0x80 ? 1 : cu < 0x800 ? 2 : 3;
    map.push(b);
  }
  return map;
}

// One case's raw measurement: the twin's lines (by each char's first
// rect's y) and Chromium's cut.
export function read(c, m) {
  const ys = [];
  const firstY = (rs) => (rs.length ? rs[0].y : null);
  m.twin.forEach((rs) => {
    const y = firstY(rs);
    if (y !== null && !ys.some((v) => Math.abs(v - y) < 0.5)) ys.push(y);
  });
  ys.sort((a, b) => a - b);
  const lineOf = (y) => ys.findIndex((v) => Math.abs(v - y) < 0.5);
  const lines = ys.map(() => ({ start: null, end: null, xs: [], right: 0 }));
  m.twin.forEach((rs, i) => {
    if (!rs.length) return;
    const li = lineOf(rs[0].y);
    const L = lines[li];
    if (L.start === null) L.start = i;
    L.end = i + 1;
    L.xs.push([i, rs[0].x - m.left]);
    L.right = Math.max(L.right, rs[0].x - m.left + rs[0].w);
  });
  const n = c.lines;
  let dup = null;
  if (lines.length >= n) {
    const last = lines[n - 1];
    let lastDup = -1;
    for (let i = last.start; i < last.end; i++) {
      const rs = m.clamped[i] || [];
      const same = rs.filter((r) => Math.abs(r.y - rs[0].y) < 0.5 && Math.abs(r.x - rs[0].x) < 0.01);
      if (rs.length >= 2 && same.length >= 2) lastDup = i;
    }
    dup = lastDup >= 0 ? lastDup + 1 : null;
  }
  return { lines, dup, ellW: m.ellW, ellX: m.ellX, ink: m.ink, boxHeight: m.boxHeight, twinHeight: m.twinHeight };
}

// ------------------------------- DOM boxes --------------------------------

const DOM_HTML = `<!doctype html><html><head><meta charset="utf-8"><style>
${FONT_FACES}
html, body { margin: 0; padding: 0; background: #fff; color: #000; }
body { padding: 40px 12px; }
.mono { font-variant-ligatures: none; font-feature-settings: "liga" 0, "calt" 0; }
.c { overflow: hidden; display: -webkit-box; -webkit-box-orient: vertical; }
</style></head><body>
<span id="warm1" style="font-family: 'Geist'">warm</span><span id="warm2" class="mono" style="font-family: 'Geist Mono'">warm</span>
<div id="host"></div>
</body></html>`;

// Runs `f(page, chromiumVersion)` on a page with the fonts loaded and an
// empty `#host`. `launch` adds to the browser's launch options (U43a:
// `{ ignoreDefaultArgs: ["--hide-scrollbars"] }` draws the scrollbars).
export async function withPage(f, launch = {}) {
  const file = join(DIR, "dom.html");
  writeFileSync(file, DOM_HTML);
  const browser = await chromium.launch({ headless: true, ...launch });
  try {
    const pg = await browser.newPage({ deviceScaleFactor: 2, viewport: { width: 1600, height: 2000 } });
    await pg.goto("file://" + file);
    await pg.evaluate(() => document.fonts.ready);
    const version = browser.version();
    return await f(pg, version);
  } finally {
    await browser.close();
  }
}

// Lays out the cases in the page, one box at a time: { text, width, family,
// fontPx, lineHeight, whiteSpace, overflowWrap? } -> { rects: [[x, y, w] |
// null], height }. `overflowWrap` (U36c2n: "break-word", Tailwind's
// `break-words`) is set only when given, so a case without it gets the
// box it always got.
export async function lay(pg, cases) {
  return await pg.evaluate((cs) => {
    const host = document.getElementById("host");
    const box = document.createElement("div");
    host.appendChild(box);
    const out = [];
    for (const c of cs) {
      box.className = c.family === "Geist Mono" ? "mono" : "";
      box.style.cssText =
        `width:${c.width}px; font-family:'${c.family}'; font-size:${c.fontPx}px; ` +
        `line-height:${c.lineHeight}px; white-space:${c.whiteSpace};` +
        (c.overflowWrap ? ` overflow-wrap:${c.overflowWrap};` : "");
      box.textContent = c.text;
      const left = box.getBoundingClientRect().left;
      const top = box.getBoundingClientRect().top;
      const n = box.firstChild;
      const rects = [];
      for (let i = 0; i < c.text.length; i++) {
        const r = document.createRange();
        r.setStart(n, i);
        r.setEnd(n, i + 1);
        const q = r.getClientRects()[0];
        rects.push(q ? [q.x - left, q.y - top, q.width] : null);
      }
      out.push({ rects, height: box.getBoundingClientRect().height });
    }
    box.remove();
    return out;
  }, cases);
}

// The find highlights (U36c2i): each case's text in its box with `ranges`
// (UTF-16 [start, end)) set as a CSS custom highlight painted #ffe14d, as
// TranscriptSearch.tsx and app/globals.css set it, and the page shot at 2x
// (`overflowWrap` as in `lay`).
// Per line, the runs of yellow device pixels (each channel's distance to
// #ffe14d summed, at most 40: an anti-aliased edge pixel is not yellow)
// one px below the line's top (`probeY` px, if the case gives it: U36c2n,
// Chromium paints a `::highlight()` over the text's own height, not the
// line box's, so on 28 px lines of 14 px text that row is above it), in
// px from the box's left.
export async function highlightRuns(pg, cases) {
  const out = [];
  for (const c of cases) {
    const box = await pg.evaluate((c) => {
      let style = document.getElementById("find-style");
      if (!style) {
        style = document.createElement("style");
        style.id = "find-style";
        style.textContent = "::highlight(find) { background-color: #ffe14d; color: #111; }";
        document.head.appendChild(style);
      }
      const host = document.getElementById("host");
      const box = document.createElement("div");
      box.id = "find-box";
      host.appendChild(box);
      box.className = c.family === "Geist Mono" ? "mono" : "";
      box.style.cssText =
        `width:${c.width}px; font-family:'${c.family}'; font-size:${c.fontPx}px; ` +
        `line-height:${c.lineHeight}px; white-space:${c.whiteSpace};` +
        (c.overflowWrap ? ` overflow-wrap:${c.overflowWrap};` : "");
      box.textContent = c.text;
      const n = box.firstChild;
      const ranges = c.ranges.map(([s, e]) => {
        const r = new Range();
        r.setStart(n, s);
        r.setEnd(n, e);
        return r;
      });
      CSS.highlights.set("find", new Highlight(...ranges));
      const b = box.getBoundingClientRect();
      return { left: b.left, top: b.top, width: b.width, height: b.height };
    }, c);
    const clip = {
      x: Math.floor(box.left),
      y: Math.floor(box.top),
      width: Math.ceil(box.width) + 1,
      height: Math.ceil(box.height) + 1,
    };
    const png = await pg.screenshot({ clip });
    const runs = await pg.evaluate(
      async ({ b64, dx, dy, lines, lineHeight, probe }) => {
        const img = new Image();
        img.src = "data:image/png;base64," + b64;
        await img.decode();
        const cv = document.createElement("canvas");
        cv.width = img.width;
        cv.height = img.height;
        const g = cv.getContext("2d");
        g.drawImage(img, 0, 0);
        const all = [];
        for (let k = 0; k < lines; k++) {
          const y = Math.round((dy + k * lineHeight + probe) * 2);
          const d = g.getImageData(0, y, cv.width, 1).data;
          const runs = [];
          let s = -1;
          for (let x = 0; x <= cv.width; x++) {
            const yellow =
              x < cv.width &&
              Math.abs(d[4 * x] - 0xff) + Math.abs(d[4 * x + 1] - 0xe1) + Math.abs(d[4 * x + 2] - 0x4d) <= 40;
            if (yellow && s < 0) s = x;
            if (!yellow && s >= 0) {
              runs.push([s / 2 - dx, x / 2 - dx]);
              s = -1;
            }
          }
          all.push(runs);
        }
        return all;
      },
      {
        b64: png.toString("base64"),
        dx: box.left - clip.x,
        dy: box.top - clip.y,
        lines: Math.round(box.height / c.lineHeight),
        lineHeight: c.lineHeight,
        probe: c.probeY ?? 1,
      },
    );
    await pg.evaluate(() => {
      CSS.highlights.delete("find");
      document.getElementById("find-box").remove();
    });
    out.push(runs);
  }
  return out;
}

// ------------------------- line-break opportunities -------------------------
//
// - `pairTable(pg, opts)`: for every pair (a, b) of printable ASCII
//   characters ("!" to "~"), whether Chromium may break between them, with
//   `pre` + a + b + `post` laid out in a box one column wider than `pre` + a
//   (Geist Mono 10.5px): a and b land on two lines only at a break
//   opportunity between them (the box is too narrow for both, and with no
//   opportunity the line breaker overflows rather than split a word).
// - `sweep(pg, texts, opts)`: every opportunity in each text, by UTF-16
//   index: a box exactly as wide as the text before index i (plus 1 px)
//   ends its first line at i only if Chromium may break there.
const FIRST = 0x21;
const LAST = 0x7e;

export async function pairTable(pg, { pre = "", post = "", whiteSpace = "pre-wrap" } = {}) {
  return await pg.evaluate(
    ({ pre, post, whiteSpace, FIRST, LAST }) => {
      const host = document.getElementById("host");
      const box = document.createElement("div");
      box.className = "mono";
      const col = 6.3;
      box.style.cssText =
        `width:${col * (pre.length + 1) + 0.5}px; font-family:'Geist Mono'; font-size:10.5px; ` +
        `line-height:20px; white-space:${whiteSpace};`;
      host.appendChild(box);
      const yOf = (n, i) => {
        const r = document.createRange();
        r.setStart(n, i);
        r.setEnd(n, i + 1);
        return r.getClientRects()[0].y;
      };
      const rows = {};
      for (let a = FIRST; a <= LAST; a++) {
        let row = "";
        for (let b = FIRST; b <= LAST; b++) {
          box.textContent = pre + String.fromCharCode(a) + String.fromCharCode(b) + post;
          const n = box.firstChild;
          const ya = yOf(n, pre.length);
          const yb = yOf(n, pre.length + 1);
          if (Math.abs(ya - yb) > 0.5) row += String.fromCharCode(b);
        }
        rows[String.fromCharCode(a)] = row;
      }
      box.remove();
      return rows;
    },
    { pre, post, whiteSpace, FIRST, LAST },
  );
}

// Each text's break opportunities (UTF-16 indices, 0 < i < length), in a
// box of `family` at `fontPx`.
export async function sweep(pg, texts, { family = "Geist Mono", fontPx = 10.5, whiteSpace = "pre-wrap", tol = 1 } = {}) {
  return await pg.evaluate(
    ({ texts, family, fontPx, whiteSpace, TOL }) => {
      const host = document.getElementById("host");
      const box = document.createElement("div");
      box.className = family === "Geist Mono" ? "mono" : "";
      host.appendChild(box);
      const style = (w) =>
        `width:${w}px; font-family:'${family}'; font-size:${fontPx}px; line-height:20px; white-space:${whiteSpace};`;
      const rectOf = (n, i) => {
        const r = document.createRange();
        r.setStart(n, i);
        r.setEnd(n, i + 1);
        return r.getClientRects()[0];
      };
      const out = [];
      for (const t of texts) {
        box.style.cssText = style(100000);
        box.textContent = t;
        let n = box.firstChild;
        const left = box.getBoundingClientRect().left;
        // The x of each UTF-16 index on the one long line (the end too).
        const xs = [];
        for (let i = 0; i < t.length; i++) {
          const q = rectOf(n, i);
          xs.push(q ? q.x - left : null);
        }
        const last = rectOf(n, t.length - 1);
        xs.push(last.x - left + last.width);
        const opps = [];
        for (let i = 1; i < t.length; i++) {
          // A low surrogate's index is no boundary.
          const cu = t.charCodeAt(i);
          if (cu >= 0xdc00 && cu <= 0xdfff) continue;
          if (xs[i] === null) continue;
          box.style.cssText = style(xs[i] + TOL);
          box.textContent = t;
          n = box.firstChild;
          const y0 = rectOf(n, 0).y;
          // The first line's end: the first index whose rect is lower.
          let end = t.length;
          for (let j = 1; j < t.length; j++) {
            const cj = t.charCodeAt(j);
            if (cj >= 0xdc00 && cj <= 0xdfff) continue;
            const q = rectOf(n, j);
            if (q && q.y > y0 + 0.5) {
              end = j;
              break;
            }
          }
          if (end === i) opps.push(i);
        }
        out.push(opps);
      }
      box.remove();
      return out;
    },
    { texts, family, fontPx, whiteSpace, TOL: tol },
  );
}
