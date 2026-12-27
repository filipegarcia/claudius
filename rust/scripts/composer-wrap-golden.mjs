#!/usr/bin/env node
// Golden fixture for where the chat composer's `<textarea>` soft-wraps a
// line (U36c2k2), measured in headless Chromium: the text area as
// PromptInput.tsx draws it (its classes are read from the source below, so
// a change there shows here), filled with a path, a URL or words, at a
// width that ends inside a word.
//
//   node rust/scripts/composer-wrap-golden.mjs [out-dir]     (macOS; node@22)
//
// node 22 (PATH=/opt/homebrew/opt/node@22/bin:$PATH) and playwright's
// headless shell (`npx playwright install chromium-headless-shell` once);
// it loads a static file:// page only (clamp-chromium.mjs's `withPage`):
// never the Playwright test runner, never `next dev`. It records everything
// twice (two browser launches) and fails unless both recordings are
// byte-identical, then writes
// rust/app/crates/claudius-composer/tests/fixtures/composer_wrap_golden.json
// (or into out-dir), replayed by
// rust/app/crates/claudius-composer/tests/wrap_view.rs.
//
// A `<textarea>` keeps its text in a user-agent shadow root that page
// scripts can't reach, so each line is read through CDP: `DOM.getDocument`
// with `pierce` finds the text node inside the text area's shadow root and
// `Runtime.callFunctionOn` reads every UTF-16 unit's first client rect, as
// `lay` reads a `<div>`'s. A line starts where a character's rect drops
// below the one before it.
//
// The text area: PromptInput.tsx's `leading-[1.7]` and
// `text-[length:var(--chat-text)]` (14 px, `--chat-text`'s default) in the
// page's Geist, or `font-mono text-[length:calc(var(--chat-text)*0.93)]`
// in bash mode (Geist Mono, 13.02 px, ligatures off as `.font-mono` turns
// them off); preflight's `padding: 0` and `border: 0`; the UA's
// `white-space: pre-wrap` and `overflow-wrap: break-word`; `rows={1}`,
// `dir="auto"`, and `overflow: hidden` for a box sized to its rows, as the
// composer's `autosize` grows it (no scrollbar). Its `width` is the width
// the text wraps at.
//
// A case either names its width or gives `at`, a prefix of its text: the
// width is then the middle of the character after that prefix (on one
// unwrapped line, rounded to a whole px), so the first line has to end at
// or before it. Every case is also laid out 1 px narrower and 1 px wider,
// and the recorder fails unless all three wrap the same: a native layout
// whose glyph advances differ from Chromium's by less than that wraps the
// same. The texts are ASCII, so a UTF-16 index is also a UTF-8 offset.
//
// Output: `{ chromium, font_px, line_height, cases: [{ name, mono, text,
// width, starts }] }`, `starts` each visual line's first offset (0 first).
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { PLAYWRIGHT, withPage } from "./clamp-chromium.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const OUT = process.argv[2] || join(rustDir, "app", "crates", "claudius-composer", "tests", "fixtures");

// The text area's classes in components/chat/PromptInput.tsx: the line box
// and the two fonts.
const SOURCE = readFileSync(resolve(rustDir, "..", "components", "chat", "PromptInput.tsx"), "utf8");
for (const cls of [
  "leading-[1.7]",
  '"font-mono text-[length:calc(var(--chat-text)*0.93)]"',
  '"text-[length:var(--chat-text)]"',
]) {
  if (!SOURCE.includes(cls)) throw Error("PromptInput.tsx's text area no longer has " + cls);
}
const FONT_PX = 14;
const LEADING = 1.7;

const CASES = [
  // A path: Blink has no break after a "/" before a letter, so the path
  // goes to the next line whole; UAX #14 alone breaks after "src/".
  { name: "a_path_moves_whole", text: "Please read src/view.rs", at: "Please read src/v" },
  // A URL: no break after "/", ":" or "." either.
  { name: "a_url_moves_whole", text: "Open https://example.com/docs", at: "Open https://example.com/d" },
  // Both break after a hyphen before a letter, inside the path.
  { name: "a_path_breaks_after_a_hyphen", text: "Edit crates/claudius-composer", at: "Edit crates/claudius-com" },
  // Both break after a space.
  { name: "words_break_after_a_space", text: "cd src/app && ls -la", at: "cd src/app && l" },
  // A path too long for a line: after the space, then where the line is
  // full (`overflow-wrap: break-word`), then after the space again.
  {
    name: "a_long_path_breaks_where_the_line_is_full",
    text: "Open /Users/me/Projects/claudius/rust/app/crates/claudius-composer/src/view.rs and fix it",
    width: 300,
  },
  // Bash mode (a leading "!"): Geist Mono at 0.93 of the size.
  { name: "a_bash_path_moves_whole", text: "!cat /usr/local/etc/hosts", at: "!cat /usr/local/etc/h", mono: true },
];

function style(c, width) {
  const family = c.mono ? "'Geist Mono'" : "'Geist'";
  const size = c.mono ? FONT_PX * 0.93 : FONT_PX;
  const mono = c.mono ? ' font-variant-ligatures: none; font-feature-settings: "liga" 0, "calt" 0;' : "";
  return (
    `width:${width}px; font-family:${family}; font-size:${size}px; line-height:${LEADING};` +
    ` padding:0; border:0; margin:0; resize:none; overflow:hidden; display:block; height:400px;` +
    ` white-space:pre-wrap; overflow-wrap:break-word;` +
    mono
  );
}

// Every UTF-16 unit's first client rect ([x, y, w] from the text area's
// top left) in a fresh text area of `width`.
async function rects(pg, cdp, c, width) {
  await pg.evaluate(
    ({ css, text }) => {
      const host = document.getElementById("host");
      host.textContent = "";
      const ta = document.createElement("textarea");
      ta.rows = 1;
      ta.dir = "auto";
      ta.spellcheck = false;
      ta.style.cssText = css;
      host.appendChild(ta);
      ta.value = text;
    },
    { css: style(c, width), text: c.text },
  );
  const { root } = await cdp.send("DOM.getDocument", { depth: -1, pierce: true });
  let node = null;
  const inShadow = (n) => {
    if (node) return;
    if (n.nodeType === 3 && n.nodeValue === c.text) node = n;
    (n.children || []).forEach(inShadow);
  };
  const walk = (n) => {
    if (node) return;
    if (n.nodeName === "TEXTAREA") (n.shadowRoots || []).forEach(inShadow);
    (n.children || []).forEach(walk);
    (n.shadowRoots || []).forEach(walk);
  };
  walk(root);
  if (!node) throw Error("No text node in the text area for " + c.name);
  const { object } = await cdp.send("DOM.resolveNode", { backendNodeId: node.backendNodeId });
  const { result } = await cdp.send("Runtime.callFunctionOn", {
    objectId: object.objectId,
    returnByValue: true,
    functionDeclaration: `function () {
      const ta = document.querySelector("#host textarea");
      const box = ta.getBoundingClientRect();
      const out = [];
      for (let i = 0; i < this.length; i++) {
        const r = document.createRange();
        r.setStart(this, i);
        r.setEnd(this, i + 1);
        const q = r.getClientRects()[0];
        out.push(q ? [q.x - box.left, q.y - box.top, q.width] : null);
      }
      return out;
    }`,
  });
  await cdp.send("Runtime.releaseObject", { objectId: object.objectId });
  return result.value;
}

function starts(c, rs) {
  const out = [0];
  for (let i = 1; i < rs.length; i++) {
    if (!rs[i] || !rs[i - 1]) throw Error("No rect at " + i + " in " + c.name);
    if (rs[i][1] > rs[i - 1][1] + 0.5) out.push(i);
  }
  return out;
}

async function record(pg, version) {
  const cdp = await pg.context().newCDPSession(pg);
  const cases = [];
  for (const c of CASES) {
    if (!/^[\x20-\x7e]*$/.test(c.text)) throw Error("Not printable ASCII: " + c.name);
    let width = c.width;
    if (width === undefined) {
      if (!c.text.startsWith(c.at)) throw Error("Not a prefix: " + c.name);
      const one = await rects(pg, cdp, c, 100000);
      const [x, , w] = one[c.at.length];
      width = Math.round(x + w / 2);
    }
    const at = starts(c, await rects(pg, cdp, c, width));
    for (const w of [width - 1, width + 1]) {
      const near = starts(c, await rects(pg, cdp, c, w));
      if (JSON.stringify(near) !== JSON.stringify(at)) {
        throw Error(`${c.name} wraps otherwise at ${w} px: ${near} for ${at}`);
      }
    }
    if (at.length < 2) throw Error("No wrap in " + c.name);
    cases.push({ name: c.name, mono: !!c.mono, text: c.text, width, starts: at });
  }
  await cdp.detach();
  const data = {
    chromium: `headless shell ${version} (playwright ${PLAYWRIGHT})`,
    font_px: FONT_PX,
    line_height: LEADING,
    cases,
  };
  return JSON.stringify(data, null, 1) + "\n";
}

const first = await withPage(record);
const second = await withPage(record);
if (first !== second) throw Error("The two recordings differ");
writeFileSync(join(OUT, "composer_wrap_golden.json"), first);
console.log("wrote " + join(OUT, "composer_wrap_golden.json"));
