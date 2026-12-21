// U22k2d1m11. Memory's resolved CLAUDE.md segments are overflow-x-auto
// pre elements. Compare the sibling steps with claudius-memory/tests/a11y.rs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { chromium } from "playwright";

test("ArrowRight follows the last click until keyboard focus moves", async (t) => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  t.diagnostic(browser.version());
  const page = await browser.newPage();
  await page.setContent(`<!doctype html>
    <style>
      pre { width: 200px; padding: 8px 12px; white-space: pre-wrap; overflow-x: auto }
      main { width: 300px; overflow-x: auto }
      #outside { width: 900px; height: 40px }
    </style>
    <button>Resolved</button>
    <main>
      <pre id="user">${"a".repeat(200)}</pre>
      <pre id="project">${"b".repeat(200)}</pre>
      <div id="outside"></div>
    </main>`);
  const active = () => page.evaluate(() => document.activeElement.id || document.activeElement.tagName);
  const step = async (target, offsets) => {
    // Wait for Chromium's animation to finish, including on slow hosts.
    await page.evaluate(() => {
      window.scrolled = null;
      document.addEventListener("scrollend", (event) => {
        window.scrolled = event.target.id || event.target.tagName;
      }, { capture: true, once: true });
    });
    await page.keyboard.press("ArrowRight");
    await page.waitForFunction(() => window.scrolled, null, { timeout: 5000 });
    assert.equal(await page.evaluate(() => window.scrolled), target);
    assert.deepEqual(await page.evaluate(() =>
      ["#user", "#project", "main"].map((s) => document.querySelector(s).scrollLeft)
    ), offsets);
  };

  await page.focus("button");
  await page.click("#user");
  assert.equal(await active(), "BODY");
  await step("user", [40, 0, 0]);
  await page.click("#project");
  assert.equal(await active(), "BODY");
  await step("project", [40, 40, 0]);
  await page.keyboard.press("Shift+Tab");
  assert.equal(await active(), "project");
  await page.keyboard.press("Shift+Tab");
  assert.equal(await active(), "user");
  await step("user", [80, 40, 0]);
  await page.click("#outside", { position: { x: 10, y: 10 } });
  assert.equal(await active(), "BODY");
  await step("MAIN", [80, 40, 40]);
});
