#!/usr/bin/env node
// Golden fixture for `claudius_a11y::scroller` (U22k2d1b): Chromium's
// keyboard-focusable scrollers (Chrome 130+; the desktop TS runs in
// Electron 42's Chromium), measured in headless Chromium.
//
//   node rust/scripts/keyboard-scrollers-golden.mjs [out-dir]   (node@22)
//
// node 22 (PATH=/opt/homebrew/opt/node@22/bin:$PATH) and playwright's
// headless shell (`npx playwright install chromium-headless-shell` once);
// it loads static pages through `page.setContent` only: never the
// Playwright test runner, never `next dev`. The keys go through
// playwright's `keyboard.press`, which on macOS sends Cocoa's editing
// commands with each key as Chromium's macOS host does. The boxes are sized
// by blocks of fixed size (no text decides a length), so no font changes a
// number. It records everything twice (two browser launches) and fails
// unless both recordings are byte-identical, then writes
// rust/app/crates/claudius-a11y/tests/fixtures/keyboard_scrollers.tsv (or
// into out-dir), one fact per line, tab-separated:
// - `version <chromium>`;
// - `tab <case> <forward> <back>`: what Tab from the button before the box
//   and Shift-Tab from the button after it focus (`s` the box, `inner` a
//   child, `after` / `before` the buttons);
// - `key <case> <key> <dx> <dy>`: how far a key scrolls the focused box
//   from the middle of its range (`both`: x 200 of 400, y 500 of 1100;
//   `sideways`: x 200 of 400);
// - `page <height> <client height> <step>`: PageDown's step in a box that
//   tall;
// - `chain <name> <focused> <inner dy> <outer dy>`: a key on a box at its
//   edge goes on to the scroller around it;
// - `ring <property> <value>` the focused box's computed outline, and
//   `focus-visible <bool>`;
// - `ax <state> <role> <name>`: the box's accessibility node (CDP's
//   Accessibility domain), unfocused and focused;
// - `name <case> <state> <role> <name>`: contents across Tab and blur;
// - `live <step> <focused element>`: the box stops being a stop when it no
//   longer overflows (the focus leaves it at the next frame), and is one
//   again when it does; a button added to it takes the stop;
// - `click <focused element> <dy after ArrowDown>`: a click in the box
//   doesn't focus it, but the keys then scroll it.
// Replayed by rust/app/crates/claudius-a11y/tests/scroller.rs.
import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const FIXTURES = join(rustDir, "app", "crates", "claudius-a11y", "tests", "fixtures");
const require_ = createRequire(join(repo, "package.json"));
const pw = await import(pathToFileURL(require_.resolve("playwright")).href);
const chromium = pw.chromium ?? pw.default.chromium;

// A block of fixed size: what the boxes hold.
const block = (w, h) => `<div style="width:${w}px;height:${h}px"></div>`;
const BOX = "width:200px;height:100px";
const page = (body) =>
  `<!doctype html><html><head><style>* { box-sizing: border-box; } body { margin: 0; padding: 20px; }</style></head>` +
  `<body><button id="before">before</button>${body}<button id="after">after</button></body></html>`;

// The boxes: `s` is the scroller under test.
const CASES = [
  ["overflow", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 1200)}</div>`],
  ["fits", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 60)}</div>`],
  ["button", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 600)}<button id="inner">in</button>${block(200, 600)}</div>`],
  ["field", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 600)}<input id="inner">${block(200, 600)}</div>`],
  ["disabled", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 600)}<button id="inner" disabled>in</button>${block(200, 600)}</div>`],
  ["minus1", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 600)}<div id="inner" tabindex="-1">in</div>${block(200, 600)}</div>`],
  ["sideways", `<div id="s" style="${BOX};overflow-x:auto">${block(600, 60)}</div>`],
  ["hidden", `<div id="s" style="${BOX};overflow:hidden">${block(200, 1200)}</div>`],
  ["nested", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 20)}<div id="inner" style="height:60px;overflow-y:auto">${block(200, 200)}</div>${block(200, 600)}</div>`],
  ["nestedfit", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 20)}<div id="inner" style="height:60px;overflow-y:auto">${block(200, 40)}</div>${block(200, 600)}</div>`],
  ["both", `<div id="s" style="${BOX};overflow:auto">${block(600, 1200)}</div>`],
  // Overflowing by less than a pixel: by 0.02 px, by 0.4 px.
  ["over002", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 100.02)}</div>`],
  ["over04", `<div id="s" style="${BOX};overflow-y:auto">${block(200, 100.4)}</div>`],
];

// Every key and modifier tried on a focused box, from the middle.
const KEYS = [
  "ArrowDown", "ArrowUp", "ArrowRight", "ArrowLeft", "PageDown", "PageUp", "Space", "Shift+Space",
  "Home", "End", "Meta+ArrowDown", "Meta+ArrowUp", "Meta+ArrowRight", "Meta+ArrowLeft",
  "Alt+ArrowDown", "Alt+ArrowUp", "Alt+ArrowRight", "Alt+ArrowLeft", "Control+ArrowDown",
  "Control+ArrowUp", "Control+ArrowRight", "Shift+ArrowDown", "Shift+ArrowRight", "Shift+PageDown",
  "Shift+Home", "Shift+End", "Alt+PageDown", "Meta+PageDown", "Control+End", "Meta+End", "Alt+Space",
  "Control+Space", "Meta+Space", "Enter",
];

async function record() {
  const out = [];
  const browser = await chromium.launch({ headless: true });
  out.push(["version", browser.version()]);
  const pg = await browser.newPage({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 2 });
  const cdp = await pg.context().newCDPSession(pg);
  await cdp.send("Accessibility.enable");
  await cdp.send("DOM.enable");
  const active = () => pg.evaluate(() => document.activeElement.id || document.activeElement.tagName.toLowerCase());
  const tabFrom = async (id, key) => {
    await pg.focus("#" + id);
    await pg.keyboard.press(key);
    return active();
  };
  // Where a scroller is once its smooth scroll is over.
  const settle = async (sel) => {
    let last = "";
    let same = 0;
    for (let i = 0; i < 200; i++) {
      const v = await pg.evaluate((s) => {
        const e = document.querySelector(s);
        return [e.scrollLeft, e.scrollTop];
      }, sel);
      const k = JSON.stringify(v);
      if (k === last) {
        if (++same >= 6) return v;
      } else {
        same = 0;
        last = k;
      }
      await pg.waitForTimeout(25);
    }
    throw new Error("the scroll did not settle: " + sel);
  };
  const scrollTo = (sel, x, y) =>
    pg.evaluate(([s, x, y]) => {
      const e = document.querySelector(s);
      e.scrollLeft = x;
      e.scrollTop = y;
    }, [sel, x, y]).then(() => settle(sel));
  const frames = () => pg.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const axNode = async (sel) => {
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });
    const q = await cdp.send("DOM.querySelector", { nodeId: doc.root.nodeId, selector: sel });
    const r = await cdp.send("Accessibility.getPartialAXTree", { nodeId: q.nodeId, fetchRelatives: false });
    const n = r.nodes[0];
    return [n.role ? n.role.value : "", n.name && n.name.value ? n.name.value : "-"];
  };

  for (const [name, body] of CASES) {
    await pg.setContent(page(body));
    out.push(["tab", name, await tabFrom("before", "Tab"), await tabFrom("after", "Shift+Tab")]);
  }

  for (const name of ["both", "sideways"]) {
    await pg.setContent(page(CASES.find((c) => c[0] === name)[1]));
    const start = name === "both" ? [200, 500] : [200, 0];
    for (const key of KEYS) {
      await tabFrom("before", "Tab");
      await scrollTo("#s", start[0], start[1]);
      await pg.keyboard.press(key);
      const [x, y] = await settle("#s");
      out.push(["key", name, key, String(x - start[0]), String(y - start[1])]);
    }
  }

  for (const h of [60, 100, 263, 263.4, 263.5, 300, 319, 320, 321, 500, 641]) {
    await pg.setContent(page(`<div id="s" style="width:200px;height:${h}px;overflow-y:auto">${block(200, 5000)}</div>`));
    await tabFrom("before", "Tab");
    await pg.keyboard.press("PageDown");
    const [, y] = await settle("#s");
    const client = await pg.evaluate(() => document.querySelector("#s").clientHeight);
    out.push(["page", String(h), String(client), String(y)]);
  }

  // A focused inner box at its edge, in an outer one that scrolls.
  const CHAIN = `<div id="o" style="width:200px;height:100px;overflow-y:auto">${block(200, 20)}<div id="s" style="height:60px;overflow-y:auto">${block(200, 200)}</div>${block(200, 600)}</div>`;
  for (const [what, key, innerAt] of [
    ["end-down", "ArrowDown", 140],
    ["near-end-down", "ArrowDown", 130],
    ["end-pagedown", "PageDown", 140],
    ["end-end", "End", 140],
    ["top-up", "ArrowUp", 0],
  ]) {
    await pg.setContent(page(CHAIN));
    await tabFrom("before", "Tab");
    const outerAt = what === "top-up" ? 300 : 0;
    await scrollTo("#o", 0, outerAt);
    await scrollTo("#s", 0, innerAt);
    await pg.keyboard.press(key);
    const [, iy] = await settle("#s");
    const [, oy] = await settle("#o");
    out.push(["chain", what, await active(), String(iy - innerAt), String(oy - outerAt)]);
  }

  // The ring and the node.
  await pg.setContent(page(`<div id="s" style="${BOX};overflow-y:auto"><div style="height:1200px">hello world</div></div>`));
  out.push(["ax", "unfocused", ...(await axNode("#s"))]);
  await tabFrom("before", "Tab");
  const ring = await pg.evaluate(() => {
    const e = document.activeElement;
    const s = getComputedStyle(e);
    return [e.matches(":focus-visible"), s.outlineStyle, s.outlineWidth, s.outlineColor, s.outlineOffset];
  });
  out.push(["focus-visible", String(ring[0])]);
  out.push(["ring", "outline-style", ring[1]]);
  out.push(["ring", "outline-width", ring[2]]);
  out.push(["ring", "outline-color", ring[3]]);
  out.push(["ring", "outline-offset", ring[4]]);
  out.push(["ax", "focused", ...(await axNode("#s"))]);

  // The last line is below the fold. Editing it while focused distinguishes
  // a live accessible name from a snapshot taken on focus.
  for (const [kind, attrs] of [["contents", ""], ["label", 'aria-label="Log"']]) {
    await pg.setContent(page(
      `<div id="s" ${attrs} style="${BOX};overflow-y:auto">` +
      '<div>First   <span>line</span></div><div aria-hidden="true">hidden</div>' +
      block(180, 600) + '<div id="last">Last line</div></div>'
    ));
    const sample = async (state, expected) => {
      if (await active() !== expected) throw new Error(`${kind}: unexpected focus at ${state}`);
      out.push(["name", kind, state, ...(await axNode("#s"))]);
    };
    await pg.focus("#before");
    await sample("before", "before");
    await pg.keyboard.press("Tab");
    await sample("focused", "s");
    await pg.locator("#last").evaluate((el) => { el.textContent = "Updated"; });
    await frames();
    await sample("edited", "s");
    await pg.keyboard.press("Tab");
    await sample("blurred", "after");
    await pg.keyboard.press("Shift+Tab");
    await sample("refocused", "s");
  }

  // Overflow comes and goes.
  await pg.setContent(page(`<div id="s" style="${BOX};overflow-y:auto"><div id="c" style="height:1200px"></div></div>`));
  out.push(["live", "overflows", await tabFrom("before", "Tab")]);
  await pg.evaluate(() => { document.querySelector("#c").style.height = "60px"; });
  await frames();
  out.push(["live", "shrunk-while-focused", await active()]);
  out.push(["live", "shrunk", await tabFrom("before", "Tab")]);
  await pg.evaluate(() => { document.querySelector("#c").style.height = "1200px"; });
  await frames();
  out.push(["live", "grown", await tabFrom("before", "Tab")]);
  await pg.evaluate(() => { document.querySelector("#s").style.height = "2000px"; });
  await frames();
  out.push(["live", "box-grown", await tabFrom("before", "Tab")]);
  await pg.evaluate(() => {
    document.querySelector("#s").style.height = "100px";
    const b = document.createElement("button");
    b.id = "inner";
    b.textContent = "in";
    document.querySelector("#s").appendChild(b);
  });
  await frames();
  out.push(["live", "button-added", await tabFrom("before", "Tab")]);

  // A click in the box.
  await pg.setContent(page(`<div id="s" style="${BOX};overflow-y:auto">${block(200, 1200)}</div>`));
  await pg.focus("#before");
  const box = await pg.evaluate(() => {
    const r = document.querySelector("#s").getBoundingClientRect();
    return [r.x + r.width / 2, r.y + r.height / 2];
  });
  await pg.mouse.click(box[0], box[1]);
  const clicked = await active();
  await pg.keyboard.press("ArrowDown");
  const [, cy] = await settle("#s");
  out.push(["click", clicked, String(cy)]);

  await browser.close();
  return out.map((cols) => cols.join("\t")).join("\n") + "\n";
}

const HEAD =
  "# Chromium's keyboard-focusable scrollers (U22k2d1b), recorded by\n" +
  "# rust/scripts/keyboard-scrollers-golden.mjs: see its header for the lines.\n";
const first = HEAD + (await record());
const second = HEAD + (await record());
if (first !== second) {
  process.stderr.write("the two recordings differ\n");
  process.exit(1);
}
if (!/^[\x00-\x7f]*$/.test(first)) {
  process.stderr.write("the fixture is not ASCII\n");
  process.exit(1);
}
const dir = process.argv[2] || FIXTURES;
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "keyboard_scrollers.tsv"), first);
process.stdout.write(first);
