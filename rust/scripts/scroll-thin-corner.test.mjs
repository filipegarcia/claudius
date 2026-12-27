// The `.scroll-thin` corner in headless Chromium, on a static page (no dev
// server): `node --test rust/scripts/scroll-thin-corner.test.mjs`.
//
// U21c2z1a. With both thin bars showing, the 8 x 8 square where they meet is
// `::-webkit-scrollbar-corner`. Unstyled, Chromium paints it white (the app
// sets no `color-scheme`), a bright block in every theme's `!` output box and
// card `<pre>`. globals.css now makes it transparent, so the box's own
// background shows there, as in the native `ThinScroll` (which leaves the
// corner empty). The box is a `!` command's output (UserMessage.tsx: the
// `overflow-hidden rounded-lg border` frame around the `max-h-80 overflow-auto
// scroll-thin` body), class for class from the source, over the compiled
// globals.css, with Chromium's scrollbars drawn (`--hide-scrollbars` off).
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const source = readFileSync(new URL("../../components/chat/UserMessage.tsx", import.meta.url), "utf8");
const pick = (re) => {
  const m = source.match(re);
  assert.ok(m, `UserMessage.tsx no longer matches ${re}`);
  return m[1];
};
const C = {
  frame: pick(/data-testid="user-bash-io"\s+className="([^"]+)"/),
  body: pick(/\{open && hasOutput && \(\s*<div className="([^"]+)"/),
  pre: pick(/\{stdout && \(\s*<pre className="([^"]+)"/),
};
assert.match(C.body, /\bscroll-thin\b/);

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const components = realpathSync(fileURLToPath(new URL("../../components", import.meta.url)));
const globalsCss = globals.build(
  new Scanner({ sources: [{ base: components, pattern: "chat/UserMessage.tsx", negated: false }] }).scan(),
);

// Both bars: lines longer than the box is wide (the `<pre>` is
// `whitespace-pre-wrap`, so one unbreakable word) and more of them than
// `max-h-80` (320 px) holds.
const STDOUT = Array.from({ length: 40 }, (_, i) => `${i}:` + "x".repeat(120)).join("\n");

async function corner(page, theme) {
  await page.setViewportSize({ width: 480, height: 480 });
  await page.evaluate(
    ({ css, theme, C, text }) => {
      document.documentElement.dataset.theme = theme;
      const style = document.createElement("style");
      style.textContent = css + "\nbody { margin: 0; padding: 24px; background: var(--background); }";
      document.head.append(style);
      const host = document.getElementById("host");
      host.innerHTML =
        `<div data-m="frame" class="${C.frame}" style="width: 320px">` +
        `<div data-m="body" class="${C.body}"><pre class="${C.pre}"></pre></div></div>`;
      host.querySelector("pre").textContent = text;
    },
    { css: globalsCss, theme, C, text: STDOUT },
  );
  const body = page.locator('[data-m="body"]');
  const box = await body.evaluate((el) => ({
    clientW: el.clientWidth,
    clientH: el.clientHeight,
    offsetW: el.offsetWidth,
    offsetH: el.offsetHeight,
    scrollW: el.scrollWidth,
    scrollH: el.scrollHeight,
  }));
  const png = await body.screenshot({ scale: "css" });
  // The corner's middle pixel, and one in the body's left padding (no text
  // there: `px-2`) just above the horizontal bar (whose thumb starts at the
  // left), the box's own background.
  const [inCorner, inPadding] = await page.evaluate(
    async ({ data, box }) => {
      const image = new Image();
      image.src = "data:image/png;base64," + data;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, 0, 0);
      const px = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data.slice(0, 3));
      return [px(box.clientW + 4, box.clientH + 4), px(3, box.clientH - 4)];
    },
    { data: png.toString("base64"), box },
  );
  return { box, inCorner, inPadding };
}

for (const theme of ["dark", "light"]) {
  test(`the two-bar corner of a ${theme} \`!\` output box shows the box's background`, async (t) => {
    const result = await withPage((page) => corner(page, theme), { ignoreDefaultArgs: ["--hide-scrollbars"] });
    t.diagnostic(JSON.stringify(result));
    const { box } = result;
    // Both bars show, 8 px each (`.scroll-thin::-webkit-scrollbar`).
    assert.ok(box.scrollW > box.clientW && box.scrollH > box.clientH, "both bars");
    assert.equal(box.offsetW - box.clientW, 8);
    assert.equal(box.offsetH - box.clientH, 8);
    // Before U21c2z1a the corner was rgb(255, 255, 255) in both themes.
    assert.notDeepEqual(result.inCorner, [255, 255, 255]);
    assert.deepEqual(result.inCorner, result.inPadding);
  });
}
