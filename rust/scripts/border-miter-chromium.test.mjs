// Where Chromium cuts a dotted or dashed side beside a transparent one, in
// headless Chromium on a static page (no dev server):
// `node --test rust/scripts/border-miter-chromium.test.mjs`.
//
// U08k20b3. Blink clips a dotted or dashed side to its corner polygon
// (`BoxBorderPainter::ClipBorderSidePolygon`). Where the side's two miters
// differ in kind (one transparent neighbour: soft; the other end uncut),
// it clips once per miter and pushes each clip `kExtensionLength` (0.1 px)
// along the side toward its corner; with alike miters (transparent on both
// sides) the cut stays on the diagonal, and a solid side draws its own
// mitered polygon. Along a left or right side the push is vertical, and
// Skia's analytic antialiasing rounds an edge's ends to a quarter device px
// vertically (`SnapY`): no push at 1x, a quarter device px at 2x and 3x,
// half one at 4x. claudius-prompts' `preview_border::pushed` draws that;
// its tests pin these numbers (`a_clip_beside_one_transparent_side_is_
// pushed_into_it`, and `ask_preview_borders.rs`'s
// `pushed_miters_match_chromium` for 2x pixels).
//
// Each box is drawn with side T transparent, and again with the side
// opposite T transparent too. Per device line along each strip beside T,
// the uninked area within T's width (plus 1 px) of the corner, against the
// diagonal's (against the box with both sides clear for square dots, which
// may leave a gap there), over the scale, is how far the cut moved toward T.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const require_ = createRequire(join(repo, "package.json"));
const pw = await import(pathToFileURL(require_.resolve("playwright")).href);
const chromium = pw.chromium ?? pw.default.chromium;

const NAMES = ["top", "right", "bottom", "left"];
const PITCH = 70;
const BOX = 48;
const COLS = 16;

/** The cases: a side style, its width, the transparent side's width and
 * index (top, right, bottom, left), and whether its opposite is clear. */
function cases() {
  const out = [];
  for (const style of ["dashed", "dotted", "solid"]) {
    for (const w of [2, 3, 4, 6, 8]) {
      // Round dots (over 3 px) aren't strips; their cut moves alike, but
      // the area per line isn't the push.
      if (style === "dotted" && w > 3) continue;
      for (const a of [1, 2, 4]) {
        for (const t of [0, 1, 2, 3]) {
          for (const both of [false, true]) out.push({ style, w, a, t, both });
        }
      }
    }
  }
  return out;
}

function page(list) {
  const css = (c) => {
    let s = `border:${c.w}px ${c.style} black;border-${NAMES[c.t]}:${c.a}px solid transparent;`;
    if (c.both) s += `border-${NAMES[(c.t + 2) % 4]}:${c.a}px solid transparent;`;
    return s;
  };
  const boxes = list.map((c, k) => {
    const x = (k % COLS) * PITCH + 5;
    const y = Math.floor(k / COLS) * PITCH + 5;
    return `<div style="position:absolute;left:${x}px;top:${y}px;width:${BOX}px;height:${BOX}px;box-sizing:border-box;${css(c)}"></div>`;
  });
  return `<!doctype html><html><body style="margin:0;background:white">${boxes.join("")}</body></html>`;
}

/** Per case and per strip beside T (its two neighbours), the uninked area
 * of each device line across the strip, at scale `s`. */
async function measure(browser, file, list, s) {
  const rows = Math.ceil(list.length / COLS);
  const pg = await browser.newPage({
    deviceScaleFactor: s,
    viewport: { width: COLS * PITCH, height: rows * PITCH },
  });
  try {
    await pg.goto(pathToFileURL(file).href);
    const png = await pg.screenshot({ fullPage: true });
    return await pg.evaluate(
      async ({ data, list, COLS, PITCH, BOX, s }) => {
        const img = new Image();
        img.src = "data:image/png;base64," + data;
        await img.decode();
        const canvas = document.createElement("canvas");
        canvas.width = img.width;
        canvas.height = img.height;
        const ctx = canvas.getContext("2d");
        ctx.drawImage(img, 0, 0);
        const d = ctx.getImageData(0, 0, img.width, img.height).data;
        const ink = (x, y) => 1 - d[4 * (y * img.width + x) + 1] / 255;
        const n = BOX * s;
        return list.map((c, k) => {
          const x0 = ((k % COLS) * PITCH + 5) * s;
          const y0 = (Math.floor(k / COLS) * PITCH + 5) * s;
          // u: along the strip from T's corner; v: across the strip, from
          // the box's edge; end: the strip at T's start or end.
          const at = (u, v, end) => {
            let x;
            let y;
            if (c.t === 3) [x, y] = [u, end ? n - 1 - v : v];
            else if (c.t === 1) [x, y] = [n - 1 - u, end ? n - 1 - v : v];
            else if (c.t === 0) [x, y] = [end ? n - 1 - v : v, u];
            else [x, y] = [end ? n - 1 - v : v, n - 1 - u];
            return ink(x0 + x, y0 + y);
          };
          const span = Math.round((c.a + 1) * s);
          return [0, 1].map((end) => {
            const out = [];
            for (let v = 0; v < c.w * s; v++) {
              let blank = 0;
              for (let u = 0; u < span; u++) blank += 1 - at(u, v, end);
              out.push(blank);
            }
            return out;
          });
        });
      },
      { data: png.toString("base64"), list, COLS, PITCH, BOX, s },
    );
  } finally {
    await pg.close();
  }
}

/** The push the native border draws (`preview_border::pushed`), px. */
function model(c, s) {
  if (c.style === "solid" || c.both) return 0;
  // T on top or bottom: the strips beside it run down, the push is vertical.
  if (c.t === 0 || c.t === 2) return Math.floor(0.1 * s * 4 + 0.5) / 4 / s;
  return 0.1;
}

test("a dotted or dashed cut moves 0.1 px toward one transparent side, snapped vertically", async (t) => {
  const list = cases();
  const dir = mkdtempSync(join(tmpdir(), "border-miter-"));
  const file = join(dir, "boxes.html");
  writeFileSync(file, page(list));
  const browser = await chromium.launch({ headless: true });
  t.diagnostic(`chromium ${browser.version()}`);
  try {
    for (const s of [1, 2, 3, 4]) {
      const got = await measure(browser, file, list, s);
      const index = new Map(list.map((c, k) => [JSON.stringify(c), k]));
      for (const [k, c] of list.entries()) {
        const clear = got[index.get(JSON.stringify({ ...c, both: true }))];
        for (const end of [0, 1]) {
          // The first line meets the box's edge, which bounds the push.
          const lines = got[k][end].map((blank, v) => ({ blank, v })).slice(1);
          const mean = (f) => lines.reduce((sum, l) => sum + f(l), 0) / lines.length / s;
          // A dash spans the window: the cut against the diagonal, whose
          // line v leaves (v + 1/2) a / w device px blank. Square dots may
          // leave a gap in it: against the box with both sides clear.
          const push =
            c.style === "dotted"
              ? mean(({ blank, v }) => clear[end][v] - blank)
              : mean(({ blank, v }) => ((v + 0.5) * c.a) / c.w - blank);
          const want = c.style === "dotted" && c.both ? 0 : model(c, s);
          const what = `${s}x ${c.style} ${c.w} px, ${c.a} px clear ${NAMES[c.t]} (both: ${c.both}), strip ${end}`;
          assert.ok(Math.abs(push - want) <= 0.05, `${what}: moved ${push.toFixed(3)} px, not ${want.toFixed(3)}`);
        }
      }
    }
  } finally {
    await browser.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
