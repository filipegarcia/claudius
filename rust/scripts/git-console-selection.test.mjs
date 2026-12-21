// U36c2y3. GitConsole.tsx renders entry.output as a single text node.
import assert from "node:assert/strict";
import { test } from "node:test";
import { chromium } from "playwright";

test("Git console paragraph and word selection across visual lines", async (t) => {
  const browser = await chromium.launch({ headless: false });
  t.after(() => browser.close());
  t.diagnostic(browser.version());
  const page = await browser.newPage();
  const word = "abcdefghijklmnopqrstuvwxyz".repeat(2);
  const wrapped = "start " + word + " end";
  const output = ["short", wrapped, "last"].join("\n");
  await page.setContent('<pre style="font:11px monospace;width:18ch;white-space:pre-wrap;overflow-wrap:break-word"></pre>');
  const pre = page.locator("pre");
  await pre.evaluate((el, text) => { el.textContent = text; }, output);
  async function position(offset) {
    return pre.evaluate((el, i) => {
      const range = document.createRange();
      range.setStart(el.firstChild, i);
      range.setEnd(el.firstChild, i + 1);
      const rect = range.getBoundingClientRect();
      return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
    }, offset);
  }
  const first = await position(output.indexOf(word) + 2);
  const middle = await position(output.indexOf(word) + 25);
  assert.ok(first.y < middle.y);
  async function select({ x, y }, clickCount) {
    await page.mouse.click(x, y, { clickCount });
    return page.evaluate(() => getSelection().toString());
  }
  const results = [
    await select(await position(2), 3),
    await select(middle, 3),
    await select(await position(output.length - 2), 3),
    await select(first, 2),
    await select(middle, 2),
  ];
  t.diagnostic(JSON.stringify(results));
  await pre.evaluate((el) => { el.textContent += "\n"; });
  const trailing = await select(await position(output.length - 2), 3);
  t.diagnostic(JSON.stringify(trailing));
  assert.equal(trailing, "last");
  assert.deepEqual(results, ["short\n", wrapped + "\n", "last", word, word]);
});
