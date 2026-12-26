// Where Tab and Shift-Tab go after the focused node is removed, in headless
// Chromium on static pages (no dev server):
// `node --test rust/scripts/removed-focus.test.mjs`. T07b2d6b: the numbers
// the native tests pin (claudius-a11y `tests/disabled.rs`, claudius-prompts
// `tests/a11y.rs`, claudius-app `tests/chat_surface_banners.rs`; the
// splash's are in splash-focus.test.mjs).
//
// - Plain DOM. Chromium blurs a removed focused node to the body and keeps
//   its sequential focus navigation starting point where the node was (a
//   range that DOM mutations move): Tab goes to the first focusable element
//   after that place, Shift-Tab to the last one before it. Past the last
//   control Tab leaves the page (the body) before it comes round to the
//   first; GPUI wraps at once. A node inserted at the place after the
//   removal (React's order: deletions, then placements) comes after it, so
//   Tab goes into a replaced container's new controls.
// - The real AskUserQuestionPrompt (inline, as MessageList mounts it) and
//   FeedbackBanner, bundled by rolldown and mounted with React 19: React
//   reuses a `<button>` that keeps its type and position, so Next is
//   Submit's node (`{!isLast ? <button/> : <button/>}`) and the thumbs-down
//   is the result rows' Dismiss (both the 4th child of the row's `<div>`).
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

// The focused element, named for the asserts: "body", an id, a test id, an
// aria-label, or the text.
function name(el) {
  if (el === document.body) return "body";
  return el.id || el.dataset.testid || el.getAttribute("aria-label") || el.textContent.trim();
}

async function withPage(f) {
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage();
    const settle = () => page.evaluate(() => new Promise((r) => setTimeout(r, 30)));
    const p = {
      page,
      settle,
      focused: () => page.evaluate(`(${name})(document.activeElement)`),
      async key(k) {
        await page.keyboard.press(k);
        await settle();
        return p.focused();
      },
    };
    return await f(p, browser.version());
  } finally {
    await browser.close();
  }
}

// [html, the focused id, the mutation, Tab lands, Shift-Tab lands].
const ABC = "<button id=first>First</button><button id=middle>Middle</button><button id=last>Last</button>";
const GROUP = "<div id=row><button id=first>First</button><div id=old><button id=a>A</button><button id=b>B</button></div><button id=last>Last</button></div>";
const DOM_CASES = {
  middle: [ABC, "middle", "middle.remove()", "last", "first"],
  last: [ABC, "last", "last.remove()", "first", "middle"],
  // Shift-Tab leaves the page first, then comes round to the last.
  first: [ABC, "first", "first.remove()", "middle", "body"],
  // The place moves back when the node before it goes.
  "last, then middle": [ABC, "last", "last.remove(); middle.remove()", "first", "first"],
  "container replaced": [GROUP, "b",
    "const d = document.createElement('div'); d.innerHTML = '<button id=n1>N1</button><button id=n2>N2</button>'; old.remove(); row.insertBefore(d, last)",
    "n1", "first"],
  "container replaced by no stops": [GROUP, "b",
    "const d = document.createElement('div'); d.textContent = 'Thanks'; old.remove(); row.insertBefore(d, last)",
    "last", "first"],
  "container removed": [GROUP, "b", "old.remove()", "last", "first"],
  // Inserted before the removal, the new controls come before the place
  // (React doesn't do this; GPUI can't tell the order within a frame).
  "container inserted, then removed": [GROUP, "b",
    "const d = document.createElement('div'); d.innerHTML = '<button id=n1>N1</button><button id=n2>N2</button>'; row.insertBefore(d, old); old.remove()",
    "last", "n2"],
};

test("a removed focus leaves its place for Tab and Shift-Tab", async (t) => {
  await withPage(async (p, version) => {
    t.diagnostic(version);
    for (const [label, [html, focus, act, forward, back]] of Object.entries(DOM_CASES)) {
      for (const [step, lands] of [["Tab", forward], ["Shift+Tab", back]]) {
        await p.page.setContent(`<!doctype html><body>${html}</body>`);
        await p.page.focus("#" + focus);
        await p.page.evaluate(act);
        assert.equal(await p.focused(), "body", label);
        assert.equal(await p.key(step), lands, `${label}: ${step}`);
      }
    }
    // Tab past the last control: the body, then the first.
    await p.page.setContent(`<!doctype html><body>${ABC}</body>`);
    await p.page.focus("#last");
    assert.equal(await p.key("Tab"), "body");
    assert.equal(await p.key("Tab"), "first");
  });
});

// The real components between a button before and one after (the app's
// transcript and composer).
const ENTRY = `
import { createElement as h, Fragment, useState } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { AskUserQuestionPrompt } from "@/components/chat/AskUserQuestionPrompt";
import { FeedbackBanner } from "@/components/chat/FeedbackBanner";
const ask = {
  type: "ask_user_question", requestId: "a1", toolUseId: "toolu_a1",
  questions: [
    { question: "Which storage should the cache use?", header: "Storage", multiSelect: false,
      options: [{ label: "SQLite", description: "One file per project, as today" },
                { label: "In memory", description: "Fast, gone on restart" }] },
    { question: "Which screens should land first?", header: "Screens", multiSelect: true,
      options: [{ label: "Chat", description: "Transcript and composer" },
                { label: "Git", description: "Status and diffs" },
                { label: "Files", description: "The tree and preview" }] },
  ],
};
const survey = { type: "feedback_survey" };
window.mountAsk = () => {
  const root = createRoot(document.getElementById("root"));
  flushSync(() => root.render(h(Fragment, null,
    h("button", { id: "before" }, "Before"),
    h(AskUserQuestionPrompt, { inline: true, request: ask, onSubmit: () => {}, onCancel: () => {} }),
    h("button", { id: "after" }, "After"))));
};
window.mountFeedback = () => {
  const root = createRoot(document.getElementById("root"));
  flushSync(() => root.render(h(Fragment, null,
    h("button", { id: "before" }, "Before"),
    h(FeedbackBanner, { survey, onDismiss: () => {},
      onSubmit: () => new Promise((resolve) => { window.held = resolve; }) }),
    h("button", { id: "after" }, "After"))));
};`;
const bundle = await rolldown({
  input: "removed-focus-entry",
  cwd: repo,
  platform: "browser",
  resolve: { alias: { "@": repo } },
  transform: { define: { "process.env.NODE_ENV": '"production"' }, jsx: "react-jsx" },
  plugins: [{
    name: "entry",
    resolveId: (id) => (id === "removed-focus-entry" ? id : null),
    load: (id) => (id === "removed-focus-entry" ? ENTRY : null),
  }],
});
const { output } = await bundle.generate({ format: "iife" });
const SCRIPT = output[0].code.replace(/<\/script/g, "<\\/script");
const PAGE = `<!doctype html><html><body><div id="root"></div><script>${SCRIPT}</script></body></html>`;

async function mount(p, which) {
  await p.page.setContent(PAGE);
  await p.page.evaluate((w) => window[w](), which);
  await p.settle();
}

const NEXT = '[data-testid="ask-next"]';
const SUBMIT = '[data-testid="ask-submit"]';
const BACK = '[data-testid="ask-prev"]';

test("AskUserQuestion's Next is Submit's button, and Back leaves its place", async () => {
  await withPage(async (p) => {
    // Next on the first question: React keeps the `<button>` for Submit,
    // disabled until the second is answered, so Chromium blurs it with the
    // starting point on it: Tab goes on after it, Shift-Tab to Back.
    for (const [step, lands] of [["Tab", "after"], ["Shift+Tab", "ask-prev"]]) {
      await mount(p, "mountAsk");
      await p.page.click("text=SQLite");
      await p.page.focus(NEXT);
      await p.page.evaluate((q) => { window.button = document.querySelector(q); }, NEXT);
      assert.equal(await p.key("Enter"), "body");
      assert.equal(await p.page.evaluate((q) => window.button === document.querySelector(q), SUBMIT), true);
      assert.equal(await p.page.evaluate((q) => document.querySelector(q).disabled, SUBMIT), true);
      assert.equal(await p.key(step), lands, step);
    }
    // The second answered first: Submit is enabled and keeps the focus.
    await mount(p, "mountAsk");
    await p.page.click("text=Screens");
    await p.page.click("text=Git");
    await p.page.click(BACK);
    await p.page.click("text=SQLite");
    await p.page.focus(NEXT);
    assert.equal(await p.key("Enter"), "ask-submit");
    assert.equal(await p.key("Tab"), "after");
    assert.equal(await p.key("Shift+Tab"), "ask-submit");
    assert.equal(await p.key("Shift+Tab"), "ask-prev");
    // Back on the last question goes with the focus: Tab goes to the
    // button after its place (Submit's, Next now), Shift-Tab before it.
    for (const [step, lands] of [["Tab", "ask-next"], ["Shift+Tab", "ask-option-other"]]) {
      await mount(p, "mountAsk");
      await p.page.click("text=SQLite");
      await p.page.click(NEXT);
      await p.page.focus(BACK);
      assert.equal(await p.key("Enter"), "body");
      assert.equal(await p.page.locator(BACK).count(), 0);
      assert.equal(await p.key(step), lands, step);
    }
  });
});

test("the feedback row's thumbs-down is the result rows' Dismiss", async () => {
  await withPage(async (p) => {
    // [how it's sent, the answer, Tab lands, Shift-Tab lands].
    const ok = { ok: true, stored: true, forwarded: true };
    const fail = { ok: false, stored: true, forwarded: false };
    for (const [send, answer] of [["send", ok], ["comment", ok], ["send", fail]]) {
      for (const [step, lands] of [["Tab", "after"], ["Shift+Tab", "Dismiss"]]) {
        await mount(p, "mountFeedback");
        await p.page.evaluate(() => {
          window.down = document.querySelector('[aria-label="Thumbs down"]');
        });
        await p.page.click('[aria-label="Thumbs up"]');
        if (send === "send") {
          await p.page.focus("text=Send");
        } else {
          await p.page.focus("input");
          await p.page.keyboard.type("x");
        }
        assert.equal(await p.key("Enter"), "body", `${send}: disabled while it sends`);
        await p.page.evaluate((a) => window.held(a), answer);
        await p.settle();
        assert.equal(await p.page.evaluate(() => window.down.isConnected && window.down.getAttribute("aria-label")), "Dismiss");
        assert.equal(await p.focused(), "body");
        assert.equal(await p.key(step), lands, `${send} ${answer.ok}: ${step}`);
      }
    }
  });
});
