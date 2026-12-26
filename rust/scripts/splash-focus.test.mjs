// The splash toolbar's focus (SplashScreen.tsx) in headless Chromium:
// `node --test rust/scripts/splash-focus.test.mjs`. The real component,
// with the real `useSplashExamples`, bundled by rolldown (vite's bundler,
// already installed with vitest) and mounted with React 19 on a static page
// (no dev server); `fetch` is stubbed in the page, so the test answers each
// PUT / DELETE when it chooses. The numbers are the ones
// claudius-chat/tests/splash_edit.rs pins.
//
// - T07b2d4: Save, Cancel and Reset are `disabled={saving}`. Chromium blurs
//   the focused one when it goes disabled (and one a mouse press lands on):
//   the body has the focus and the sequential focus navigation starting
//   point is the button, so Tab goes on after it and Shift-Tab before it,
//   skipping disabled buttons, and still so once they're enabled again
//   (a failed save); nothing gives the focus back.
// - The toolbar is `{editing ? <>Save Cancel Reset? count</> : <pencil/>}`.
//   React reconciles the fragment's children against the lone button by
//   position, so it keeps the pencil's `<button>` for Save when the editor
//   opens (a focus on the pencil stays on Save, ring and all) and Save's
//   for the pencil when it closes: a Cancel that goes with the focus on it,
//   or a Save whose answer lands, leaves the starting point after the
//   pencil.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..", "..");
const require_ = createRequire(resolve(repo, "package.json"));
const pw = await import(pathToFileURL(require_.resolve("playwright")).href);
const chromium = pw.chromium ?? pw.default.chromium;
const { rolldown } = await import(pathToFileURL(require_.resolve("rolldown")).href);

// A page: a button before the splash, the splash, a button after it (where
// the app's composer would be).
const ENTRY = `
import { createElement as h, Fragment } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { SplashScreen } from "@/components/chat/SplashScreen";
window.mount = () => {
  const root = createRoot(document.getElementById("root"));
  flushSync(() => root.render(h(Fragment, null,
    h("button", { id: "before" }, "Before"),
    h(SplashScreen, { onPickExample: () => {}, activeWorkspaceId: "w" }),
    h("button", { id: "after" }, "After"))));
};`;
const bundle = await rolldown({
  input: "splash-focus-entry",
  cwd: repo,
  platform: "browser",
  resolve: { alias: { "@": repo } },
  transform: { define: { "process.env.NODE_ENV": '"production"' }, jsx: "react-jsx" },
  plugins: [{
    name: "entry",
    resolveId: (id) => (id === "splash-focus-entry" ? id : null),
    load: (id) => (id === "splash-focus-entry" ? ENTRY : null),
  }],
});
const { output } = await bundle.generate({ format: "iife" });
const SCRIPT = output[0].code.replace(/<\/script/g, "<\\/script");

const limits = { maxLen: 240, maxCount: 12, nameMaxLen: 60 };
const chips = ["A one", "B two", "C three", "D four"];
// Customized, so "Reset to defaults" shows.
const GET = JSON.stringify({ examples: chips, customized: true, defaults: chips, limits, displayName: { override: null, fallback: "Ada" } });
const SAVED = JSON.stringify({ examples: ["A one"], customized: true, displayName: { override: null, fallback: "Ada" } });
const RESET = JSON.stringify({ examples: chips, customized: false, displayName: { override: null, fallback: "Ada" } });
const PAGE = `<!doctype html><html><body><div id="root"></div><script>
window.held = [];
window.fetch = (url, opts = {}) => {
  const method = opts.method || "GET";
  if (method === "GET") return Promise.resolve(new Response(${JSON.stringify(GET)}, { status: 200 }));
  return new Promise((resolve) => held.push({ method, resolve }));
};
window.answer = (status, body) => held.shift().resolve(new Response(body, { status }));
// A failed save is commitEdit's unhandled rejection.
window.addEventListener("unhandledrejection", (e) => e.preventDefault());
</script><script>${SCRIPT}</script></body></html>`;

const PENCIL = '[data-testid="splash-edit"]';
const SAVE = '[data-testid="splash-save"]';
const CANCEL = '[data-testid="splash-save"] + button';
const RESET_BUTTON = 'button[title^="Restore"]';

// The focused element, named for the asserts: "body", an id, a test id, or
// the button's text.
function name(el) {
  if (el === document.body) return "body";
  return el.id || el.dataset.testid || el.textContent.trim();
}

async function withSplash(f) {
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage();
    const settle = () => page.evaluate(() => new Promise((r) => setTimeout(r, 30)));
    const s = {
      page,
      settle,
      async open() {
        await page.setContent(PAGE);
        await page.evaluate(() => window.mount());
        await settle();
      },
      focused: () => page.evaluate(`(${name})(document.activeElement)`),
      ring: () => page.evaluate(() => document.activeElement.matches(":focus-visible")),
      disabled: () => page.evaluate(() => [...document.querySelectorAll("button:disabled")].map((b) => b.textContent.trim())),
      async key(k) {
        await page.keyboard.press(k);
        await settle();
        return s.focused();
      },
      // Tab from the button before the splash to `selector`.
      async tabTo(selector) {
        await page.focus("#before");
        for (let i = 0; i < 40; i++) {
          await page.keyboard.press("Tab");
          if (await page.evaluate((q) => document.activeElement.matches(q), selector)) return;
        }
        throw new Error(`Tab never reached ${selector}`);
      },
      async answer(status, body) {
        await page.evaluate(([st, b]) => window.answer(st, b), [status, body]);
        await settle();
      },
    };
    return await f(s, browser.version());
  } finally {
    await browser.close();
  }
}

test("the pencil's button is Save's once the editor opens", async (t) => {
  await withSplash(async (s, version) => {
    t.diagnostic(version);
    for (const [step, lands] of [["Tab", "Cancel"], ["Shift+Tab", "Add suggestion"]]) {
      await s.open();
      await s.tabTo(PENCIL);
      await s.page.evaluate((q) => { window.pencil = document.querySelector(q); }, PENCIL);
      assert.equal(await s.key("Enter"), "splash-save");
      assert.equal(await s.page.evaluate((q) => window.pencil === document.querySelector(q), SAVE), true);
      assert.equal(await s.ring(), true);
      assert.equal(await s.key(step), lands);
    }
    // A mouse press on the pencil: the same, without the ring.
    await s.open();
    await s.page.click(PENCIL);
    await s.settle();
    assert.equal(await s.focused(), "splash-save");
    assert.equal(await s.ring(), false);
  });
});

test("a save blurs the focused Save and Tab starts from it", async () => {
  await withSplash(async (s) => {
    // [answer, Tab lands, Shift-Tab lands]: still out, failed, landed.
    for (const [answer, forward, back] of [
      [null, "after", "Add suggestion"],
      [[500, ""], "Cancel", "Add suggestion"],
      [[200, SAVED], "after", "splash-edit"],
    ]) {
      for (const [step, lands] of [["Tab", forward], ["Shift+Tab", back]]) {
        await s.open();
        await s.page.click(PENCIL);
        await s.settle();
        await s.tabTo(SAVE);
        assert.equal(await s.key("Enter"), "body");
        assert.deepEqual(await s.disabled(), ["Saving\u2026", "Cancel", "Reset to defaults"]);
        if (answer) {
          await s.answer(...answer);
          assert.deepEqual(await s.disabled(), []);
        }
        assert.equal(await s.focused(), "body", `${answer} ${step}`);
        assert.equal(await s.key(step), lands, `${answer} ${step}`);
      }
    }
  });
});

test("a reset blurs the focused Reset and Tab starts from where it is or was", async () => {
  await withSplash(async (s) => {
    for (const [answer, stays, forward, back] of [
      [null, true, "after", "Add suggestion"],
      [[500, ""], true, "after", "Cancel"],
      [[200, RESET], false, "after", "Cancel"],
    ]) {
      for (const [step, lands] of [["Tab", forward], ["Shift+Tab", back]]) {
        await s.open();
        await s.page.click(PENCIL);
        await s.settle();
        await s.tabTo(RESET_BUTTON);
        assert.equal(await s.key("Enter"), "body");
        if (answer) await s.answer(...answer);
        assert.equal(await s.page.locator(RESET_BUTTON).count(), stays ? 1 : 0);
        assert.equal(await s.key(step), lands, `${answer} ${step}`);
      }
    }
  });
});

test("a Cancel that goes with the focus leaves it after the pencil", async () => {
  await withSplash(async (s) => {
    for (const [step, lands] of [["Tab", "after"], ["Shift+Tab", "splash-edit"]]) {
      await s.open();
      await s.page.click(PENCIL);
      await s.settle();
      await s.tabTo(CANCEL);
      assert.equal(await s.key("Enter"), "body");
      assert.equal(await s.page.locator(SAVE).count(), 0);
      assert.equal(await s.key(step), lands);
    }
  });
});

test("a press on a disabled Save takes the focus off a field, Tab starting from Save", async () => {
  await withSplash(async (s) => {
    for (const [step, lands] of [["Tab", "after"], ["Shift+Tab", "Add suggestion"]]) {
      await s.open();
      await s.page.click(PENCIL);
      await s.page.click(SAVE);
      await s.page.click('[data-testid="splash-input-1"]');
      await s.settle();
      assert.equal(await s.focused(), "splash-input-1");
      await s.page.click(SAVE, { force: true });
      await s.settle();
      assert.equal(await s.focused(), "body");
      assert.equal(await s.key(step), lands);
    }
  });
});

// T07b2d6b: a field with the focus when the save lands goes with the
// editor. The starting point stays where it was, which is before the chips
// that replace the rows (React removes the editor's nodes, then inserts the
// chips): Tab goes to the first chip, Shift-Tab to the button before the
// splash.
test("a field that goes when the save lands leaves the focus before the chips", async () => {
  await withSplash(async (s) => {
    for (const field of ['[data-testid="splash-name-field"]', '[data-testid="splash-input-1"]']) {
      for (const [step, lands] of [["Tab", "A one"], ["Shift+Tab", "before"]]) {
        await s.open();
        await s.page.click(PENCIL);
        await s.settle();
        assert.equal(await s.key("Enter"), "body");
        await s.page.click(field);
        await s.settle();
        await s.answer(200, SAVED);
        assert.equal(await s.page.locator(field).count(), 0);
        assert.equal(await s.focused(), "body");
        assert.equal(await s.key(step), lands, `${field} ${step}`);
      }
    }
  });
});
