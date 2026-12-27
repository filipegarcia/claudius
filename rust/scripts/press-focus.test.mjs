// Where a mouse press puts the focus, and where it goes back to when the
// pressed control goes away, in headless Chromium on static pages (no dev
// server): `node --test rust/scripts/press-focus.test.mjs`.
//
// - U22j2: Chromium focuses a pressed `<button>`, with any mouse button and
//   out of a text field; a press on text that is no control blurs to the
//   body. The native pages follow it (claudius-a11y `tests/press_focus.rs`,
//   and each page's `tests/a11y.rs`).
// - A focused button that unmounts, or goes `disabled`, drops the focus to
//   the body: a card answered with the mouse leaves it nowhere (U22l3), and
//   the import's "Choose file...", disabled while its request runs, no longer
//   has it when the dialog opens (U22j1a).
// - The TS fixes, bundled by rolldown and mounted with React 19:
//   `useRefocusAfterPromptCards` (U22l3: the composer takes the focus back
//   when the last card closes, only from nowhere) and the real
//   BackupSection (U22j1a: closing the import dialog focuses its opener
//   again, when it is still there).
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
  if (!el || el === document.body) return "body";
  return el.id || el.dataset.testid || el.getAttribute("aria-label") || el.textContent.trim();
}

async function withPage(f) {
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage();
    const settle = () =>
      page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 30)))),
      );
    const p = {
      page,
      settle,
      focused: () => page.evaluate(`(${name})(document.activeElement)`),
    };
    return await f(p, browser.version());
  } finally {
    await browser.close();
  }
}

const CONTROLS = `<!doctype html><body>
<input id=field><button id=save>Save</button><button id=cancel>Cancel</button>
<p id=text>Some text</p><div id=card><button id=allow>Allow once</button></div>
<script>
allow.addEventListener("click", () => card.remove());
</script></body>`;

test("Chromium focuses a pressed control and drops a removed or disabled one's focus", async (t) => {
  await withPage(async (p, version) => {
    t.diagnostic(version);
    for (const button of ["left", "right", "middle"]) {
      await p.page.setContent(CONTROLS);
      await p.page.click("#field");
      assert.equal(await p.focused(), "field");
      await p.page.click("#save", { button });
      assert.equal(await p.focused(), "save", `a ${button} press, out of the field`);
      await p.page.click("#cancel", { button });
      assert.equal(await p.focused(), "cancel", `a ${button} press from a button`);
    }
    // A press on no control blurs to the body.
    await p.page.click("#text");
    assert.equal(await p.focused(), "body");
    // The pressed button goes away with what it closes.
    await p.page.click("#allow");
    assert.equal(await p.page.locator("#allow").count(), 0);
    assert.equal(await p.focused(), "body");
    // The pressed button goes disabled: blurred, and enabled again it
    // doesn't take the focus back.
    await p.page.click("#save");
    await p.page.evaluate(() => { document.getElementById("save").disabled = true; });
    await p.settle();
    assert.equal(await p.focused(), "body");
    await p.page.evaluate(() => { document.getElementById("save").disabled = false; });
    await p.settle();
    assert.equal(await p.focused(), "body");
  });
});

const ENTRY = `
import { createElement as h, Fragment, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { useRefocusAfterPromptCards } from "@/lib/client/focus-return";
import { BackupSection } from "@/components/settings/BackupSection";

// A composer under a queue of cards, each a remount (ChatSurface keys a
// card by its request).
function Chat() {
  const [cards, setCards] = useState([]);
  const [disabled, setDisabled] = useState(false);
  const box = useRef(null);
  const pane = useRef(true);
  window.chat = { setCards, setDisabled, pane };
  useRefocusAfterPromptCards(cards.length > 0, box, pane);
  return h(Fragment, null,
    h("button", { id: "elsewhere" }, "Elsewhere"),
    cards.length > 0 && h("div", { key: cards[0], id: "card" },
      h("button", { id: "allow", onClick: () => setCards((c) => c.slice(1)) }, "Allow once")),
    h("textarea", { id: "box", ref: box, disabled }));
}

window.mountChat = () => {
  const root = createRoot(document.getElementById("root"));
  flushSync(() => root.render(h(Chat)));
};

// The import's requests, answered from window.answer (held until
// window.release() when window.hold is set).
window.mountBackup = () => {
  // \`setContent\` keeps the window: a hold left by the last mount goes.
  window.hold = false;
  window.fetch = async () => {
    if (window.hold) await new Promise((r) => { window.release = r; });
    return new Response(JSON.stringify(window.answer), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };
  const root = createRoot(document.getElementById("root"));
  flushSync(() => root.render(h(BackupSection)));
};`;

const bundle = await rolldown({
  input: "press-focus-entry",
  cwd: repo,
  platform: "browser",
  resolve: { alias: { "@": repo } },
  transform: { define: { "process.env.NODE_ENV": '"production"' }, jsx: "react-jsx" },
  plugins: [{
    name: "entry",
    resolveId: (id) => (id === "press-focus-entry" ? id : null),
    load: (id) => (id === "press-focus-entry" ? ENTRY : null),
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

async function cards(p, list) {
  await p.page.evaluate((l) => window.chat.setCards(l), list);
  await p.settle();
}

test("U22l3: the composer takes the focus back when the last card closes", async () => {
  await withPage(async (p) => {
    // Answered with the mouse: the pressed button goes with the card.
    await mount(p, "mountChat");
    await cards(p, ["a"]);
    await p.page.click("#allow");
    await p.settle();
    assert.equal(await p.focused(), "box");

    // A queue: the next card shows, the focus stays nowhere until the last
    // one closes.
    await mount(p, "mountChat");
    await cards(p, ["a", "b"]);
    await p.page.click("#allow");
    await p.settle();
    assert.equal(await p.page.locator("#allow").count(), 1);
    assert.equal(await p.focused(), "body");
    await p.page.click("#allow");
    await p.settle();
    assert.equal(await p.focused(), "box");

    // Settled elsewhere with the focus on another control: it stays there.
    await mount(p, "mountChat");
    await cards(p, ["a"]);
    await p.page.click("#elsewhere");
    await cards(p, []);
    assert.equal(await p.focused(), "elsewhere");

    // Settled elsewhere with the focus nowhere: the box takes it.
    await mount(p, "mountChat");
    await cards(p, ["a"]);
    await cards(p, []);
    assert.equal(await p.focused(), "box");

    // A disabled box takes none (the browser's rule), nor one in a pane the
    // user isn't working in.
    await mount(p, "mountChat");
    await p.page.evaluate(() => window.chat.setDisabled(true));
    await cards(p, ["a"]);
    await p.page.click("#allow");
    await p.settle();
    assert.equal(await p.focused(), "body");
    await mount(p, "mountChat");
    await p.page.evaluate(() => { window.chat.pane.current = false; });
    await cards(p, ["a"]);
    await p.page.click("#allow");
    await p.settle();
    assert.equal(await p.focused(), "body");
  });
});

const DONE = { state: "done", importId: "imp-1", processed: 1, total: 1, log: [] };

async function chooseFile(p) {
  const chooser = p.page.waitForEvent("filechooser");
  await p.page.click('[data-testid="backup-import-pick"]');
  await (await chooser).setFiles({
    name: "claudius-backup-2026-12-26.json",
    mimeType: "application/json",
    buffer: Buffer.from("{}"),
  });
}

test("U22j1a: closing the import dialog gives the focus back to its opener", async () => {
  await withPage(async (p) => {
    for (const close of ["Close", "Escape", "the header's Close"]) {
      await mount(p, "mountBackup");
      await p.page.evaluate((a) => { window.answer = a; window.hold = true; }, DONE);
      await chooseFile(p);
      await p.settle();
      // While the request runs, "Choose file..." is disabled: its focus fell
      // to the body, so the dialog can't read its opener when it mounts.
      assert.equal(await p.page.locator('[data-testid="backup-import-pick"]').isDisabled(), true);
      assert.equal(await p.focused(), "body");
      await p.page.evaluate(() => window.release());
      await p.page.getByText("Import complete").waitFor();
      await p.settle();
      if (close === "Close") await p.page.click('[data-testid="import-close"]');
      else if (close === "Escape") await p.page.keyboard.press("Escape");
      else await p.page.click('[aria-label="Close"]');
      await p.settle();
      assert.equal(await p.page.getByText("Import complete").count(), 0);
      assert.equal(await p.focused(), "backup-import-pick", close);
    }

    // The paste box's button closes with the box: the focus stays where it
    // fell.
    await mount(p, "mountBackup");
    await p.page.evaluate((a) => { window.answer = a; }, DONE);
    await p.page.click('[data-testid="backup-import-paste-toggle"]');
    await p.page.fill('[data-testid="backup-import-paste-textarea"]', "{}");
    await p.page.click('[data-testid="backup-import-paste-submit"]');
    await p.page.getByText("Import complete").waitFor();
    assert.equal(await p.page.locator('[data-testid="backup-import-paste-submit"]').count(), 0);
    await p.page.click('[data-testid="import-close"]');
    await p.settle();
    assert.equal(await p.focused(), "body");

    // Not from another control: a focus put elsewhere while the dialog
    // closes stays (here, a button outside the page's section).
    await mount(p, "mountBackup");
    await p.page.evaluate((a) => { window.answer = a; }, DONE);
    await chooseFile(p);
    await p.page.getByText("Import complete").waitFor();
    await p.page.evaluate(() => {
      const b = document.createElement("button");
      b.id = "outside";
      document.body.append(b);
      b.focus();
    });
    await p.page.keyboard.press("Escape");
    await p.settle();
    assert.equal(await p.focused(), "outside");
  });
});
