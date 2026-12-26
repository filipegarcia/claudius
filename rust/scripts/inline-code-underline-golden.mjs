#!/usr/bin/env node
// Golden fixture for where headless Chromium draws the reply's inline-code
// link's underline (U21p11b): components/chat/Markdown.tsx's `InlineCode`
// `<Link>` is `font-mono text-[0.85em] underline-offset-2 hover:underline`,
// so on hover its text is underlined with `text-underline-offset: 2px` and
// the auto thickness. GPUI's text underline takes no offset, so the native
// chip draws the line itself (claudius-chat `view::inline_code_view`'s
// `underline`), and this records the rule it follows.
//
//   node rust/scripts/inline-code-underline-golden.mjs     (macOS; node@22)
//
// node 22 (PATH=/opt/homebrew/opt/node@22/bin:$PATH) and playwright's
// headless shell, on a static file:// page only (clamp-chromium.mjs's
// `withPage`, with the Geist Mono the native app bundles): never the
// Playwright test runner, never `next dev`. It records twice (two browser
// launches) and fails unless both recordings are byte-identical, then writes
// rust/app/crates/claudius-chat/tests/fixtures/inline_code_underline_golden.json,
// replayed by app/crates/claudius-chat/tests/inline_code_link_golden.rs.
//
// Each case is a line of Geist Mono `size` px tall whose box starts at `top`
// (CSS px), drawn twice at 2x, plain and underlined: the rows where the two
// differ are the underline. `baseline` is the line's alphabetic baseline (an
// empty inline-block's top), `underline` the line's top and thickness, all
// CSS px. The file is ASCII.
import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { PLAYWRIGHT, withPage } from "./clamp-chromium.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/inline_code_underline_golden.json");

// The TS link at the chat's text sizes (0.85 of 12-20 px: 10.2-17), at the
// native chip's (0.875 of 14 px), and past the thickness steps (20, 30 px).
const SIZES = [8, 10.2, 11.05, 11.9, 12.25, 12.75, 13.6, 14, 15.3, 17, 19.9, 20, 25, 29.9, 30];
// Below the page's warm-up text, at each quarter of a px.
const TOPS = [300, 300.25, 300.5, 300.75];

async function record() {
  return await withPage(async (pg, version) => {
    const cases = [];
    for (const size of SIZES) {
      for (const top of TOPS) {
        const geo = await pg.evaluate(
          ({ size, top }) => {
            const host = document.getElementById("host");
            host.innerHTML = "";
            const line = (left, underline) => {
              const p = document.createElement("div");
              p.className = "mono";
              p.style.cssText =
                `position:absolute; left:${left}px; top:${top}px; font-family:'Geist Mono'; ` +
                `font-size:${size}px; color:#000; white-space:nowrap;`;
              const s = document.createElement("span");
              s.textContent = "README.md:84";
              if (underline) {
                s.style.textDecorationLine = "underline";
                s.style.textUnderlineOffset = "2px";
              }
              const mark = document.createElement("span");
              mark.style.cssText = "display:inline-block; width:0; height:0; vertical-align:baseline;";
              p.append(s, mark);
              host.append(p);
              return p;
            };
            line(20, false);
            const u = line(320, true);
            const span = u.firstChild.getBoundingClientRect();
            return { baseline: u.lastChild.getBoundingClientRect().top, top: span.top, height: span.height, width: span.width };
          },
          { size, top },
        );
        const clip = { x: 0, y: Math.floor(geo.top) - 4, width: 640, height: Math.ceil(geo.height) + 16 };
        const png = await pg.screenshot({ clip, scale: "device" });
        const rows = await pg.evaluate(
          async ({ data, width }) => {
            const image = new Image();
            image.src = "data:image/png;base64," + data;
            await image.decode();
            const c = document.createElement("canvas");
            c.width = image.width;
            c.height = image.height;
            const ctx = c.getContext("2d");
            ctx.drawImage(image, 0, 0);
            const px = ctx.getImageData(0, 0, c.width, c.height).data;
            const dsf = image.width / 640;
            // The rows the underlined copy darkens across its text (red
            // channel, plain minus underlined, over the span's width).
            const hit = [];
            for (let y = 0; y < c.height; y++) {
              let d = 0;
              for (let x = 0; x < Math.floor(width * dsf); x++) {
                const a = (y * c.width + 20 * dsf + x) * 4;
                const b = (y * c.width + 320 * dsf + x) * 4;
                d += (px[a] - px[b]) / 255;
              }
              if (d / (width * dsf) > 0.5) hit.push(y);
            }
            return { hit, dsf };
          },
          { data: png.toString("base64"), width: geo.width },
        );
        const { hit, dsf } = rows;
        if (hit.length === 0) throw new Error(`no underline at ${size}px, top ${top}`);
        for (let i = 1; i < hit.length; i++) {
          if (hit[i] !== hit[i - 1] + 1) throw new Error(`a broken underline at ${size}px, top ${top}`);
        }
        cases.push({
          size,
          top,
          baseline: geo.baseline,
          underline: { top: clip.y + hit[0] / dsf, thickness: hit.length / dsf },
        });
      }
    }
    return { chromium: `headless shell ${version} (playwright ${PLAYWRIGHT})`, cases };
  });
}

const render = (r) => JSON.stringify(r, null, 1) + "\n";
const first = render(await record());
const second = render(await record());
if (first !== second) throw new Error("the two recordings differ");
if (/[^\x00-\x7f]/.test(first)) throw new Error("the fixture is not ASCII");
writeFileSync(out, first);
const fixture = JSON.parse(first);
console.log(`wrote rust/${out.slice(rustDir.length + 1)}: ${fixture.cases.length} cases (stable), ${fixture.chromium}`);
for (const c of fixture.cases) {
  console.log(`  ${c.size}px top ${c.top}: baseline ${c.baseline}, underline ${c.underline.top} +${c.underline.thickness}`);
}
