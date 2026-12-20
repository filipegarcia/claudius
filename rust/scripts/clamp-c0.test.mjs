// U36c2l1. Run with Node 22 on macOS and Playwright's headless Chromium.
// Match ScheduledLoops.tsx and SystemPill.tsx. Measure between visible
// digits so white-space: normal won't trim the control at either edge.
import assert from "node:assert/strict";
import { test } from "node:test";
import { lay, withPage } from "./clamp-chromium.mjs";

const styles = [
  { family: "Geist", fontPx: 10, lineHeight: 14, whiteSpace: "normal" },
  { family: "Geist Mono", fontPx: 10.5, lineHeight: 20, whiteSpace: "pre-wrap" },
];

async function measure(page, version) {
  const results = { version };
  for (const style of styles) {
    const cases = Array.from({ length: 32 }, (_, code) => ({
      ...style,
      width: 200,
      text: `0${String.fromCharCode(code)}0`,
    }));
    const rows = await lay(page, cases);
    // DOM Range widths are rounded at both edges. They describe the
    // selected rectangle in this context, not a font advance to hardcode.
    results[style.whiteSpace] = rows.map(({ rects: [first, control, last] }) =>
      last[1] === first[1] ? control[2] : "break"
    );
  }
  return results;
}

test("C0 range widths in both clamp styles", { skip: process.platform !== "darwin" }, async (t) => {
  const results = await withPage(measure);
  t.diagnostic(JSON.stringify(results));
  assert.deepEqual(await withPage(measure), results);

  const normal = Array(32).fill(3.34375);
  const preWrap = Array(32).fill(3.5);
  for (const code of [0, 8, 29]) { // NUL, BS, GS
    normal[code] = 0;
    preWrap[code] = 0;
  }
  for (const code of [9, 10, 13]) normal[code] = 2.515625; // collapsed space
  preWrap[9] = 44.09375; // next tab stop after one digit
  preWrap[10] = "break";
  preWrap[12] = 0; // FF
  preWrap[13] = 0; // CR
  assert.deepEqual(results.normal, normal);
  assert.deepEqual(results["pre-wrap"], preWrap);
});
