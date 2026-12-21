// U22k2d1m12. The scroller golden records settled offsets only. Check
// intermediate motion without pinning frame rate, duration or easing.
import assert from "node:assert/strict";
import { test } from "node:test";
import { chromium } from "playwright";

async function measure(browser, key, presses, range) {
  const page = await browser.newPage();
  try {
    await page.setContent(`<!doctype html>
      <div tabindex="0" style="overflow:auto;width:200px;height:200px">
        <div style="width:${200 + range}px;height:${200 + range}px"></div>
      </div>`);
    const horizontal = key === "ArrowRight";
    await page.evaluate((horizontal) => {
      const box = document.querySelector("div");
      box.focus();
      window.samples = [];
      window.keys = [];
      box.onkeydown = (event) => window.keys.push(event.repeat);
      box.onscroll = () => {
        window.samples.push(horizontal ? box.scrollLeft : box.scrollTop);
      };
      box.onscrollend = () => {
        window.ended = window.keys.length;
      };
    }, horizontal);
    for (let i = 0; i < presses; i++) await page.keyboard.down(key);
    await page.keyboard.up(key);
    await page.waitForFunction((n) => window.ended === n, presses, { timeout: 5000 });
    const { samples, keys } = await page.evaluate(() => ({
      samples: window.samples,
      keys: window.keys,
    }));
    assert.deepEqual(keys, Array.from({ length: presses }, (_, i) => i > 0));
    const target = Math.min(range, presses * 40);
    assert.equal(samples.at(-1), target);
    assert.ok(samples.some((v) => v > 0 && v < target), JSON.stringify(samples));
    assert.deepEqual(samples, [...samples].sort((a, b) => a - b));
    return target;
  } finally {
    await page.close();
  }
}

test("keyboard scroll animates, accumulates repeats and stops at the edge", async (t) => {
  for (let run = 0; run < 2; run++) {
    const browser = await chromium.launch();
    try {
      t.diagnostic(browser.version());
      for (const key of ["ArrowDown", "ArrowRight"]) {
        await measure(browser, key, 1, 400);
        await measure(browser, key, 3, 400);
        await measure(browser, key, 3, 95);
      }
    } finally {
      await browser.close();
    }
  }
});
