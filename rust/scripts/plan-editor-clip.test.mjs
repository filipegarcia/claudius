// U21c2t1. Measure actual glyph pixels, since scrollHeight alone cannot
// distinguish a fixed content clip from padding that scrolls out of view.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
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
