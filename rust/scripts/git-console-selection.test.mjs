// U36c2y3, U36c2y3a. What Chromium selects in the Git console's output on
// a triple click (the paragraph) and a double click (the word), for
// claudius-git's `SelectableTabText` to match
// (crates/claudius-git/tests/tab_text_selection.rs). GitConsole.tsx renders
// each entry's output as one text node in `<pre className="mt-0.5
// whitespace-pre-wrap break-words text-[11px]">`.
//
// Headless Chromium on static pages (no dev server, no window):
// `node --test rust/scripts/git-console-selection.test.mjs`. The first test
// is a bare `pre` with nothing after it (its answers are the ones this test
// asserted when Codex ran it in headed Chromium 147); the second lays out the
// console's own markup and Tailwind classes, read from GitConsole.tsx, with
// two entries and the prompt under them. A triple click selects the line and
// runs on to the next paragraph's start, so it copies the line's `\n`, and
// at the output's end, the block break before whatever follows: the next
// entry, or the prompt; only with nothing after it does it stop at the text.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { compile } from "tailwindcss";
import { withPage } from "./clamp-chromium.mjs";

// `getSelection().toString()` after `clickCount` clicks at the middle of
// the UTF-16 unit `offset` of the text node `node` (a function of the page).
// `along` is where across the unit's width (0.5 its middle), `dx` px more.
async function selectAt(page, node, offset, clickCount, { along = 0.5, dx = 0 } = {}) {
  const { x, y } = await page.evaluate(
    ({ node, offset, along }) => {
      const text = new Function(`return ${node}`)();
      const range = document.createRange();
      range.setStart(text, offset);
      range.setEnd(text, offset + 1);
      const rect = range.getClientRects()[0];
      return { x: rect.x + rect.width * along, y: rect.y + rect.height / 2 };
    },
    { node, offset, along },
  );
  await page.evaluate(() => getSelection().removeAllRanges());
  await page.mouse.click(x + dx, y, { clickCount });
  return page.evaluate(() => getSelection().toString());
}

test("Git console paragraph and word selection across visual lines", async (t) => {
  await withPage(async (page, version) => {
    t.diagnostic(version);
    const word = "abcdefghijklmnopqrstuvwxyz".repeat(2);
    const wrapped = "start " + word + " end";
    const output = ["short", wrapped, "last"].join("\n");
    await page.evaluate((text) => {
      const pre = document.createElement("pre");
      pre.style.cssText = "font:11px monospace;width:18ch;white-space:pre-wrap;overflow-wrap:break-word";
      pre.textContent = text;
      document.getElementById("host").replaceChildren(pre);
    }, output);
    const node = "document.querySelector('#host pre').firstChild";
    const rowOf = (i) =>
      page.evaluate(
        ({ node, i }) => {
          const range = document.createRange();
          range.setStart(new Function(`return ${node}`)(), i);
          range.setEnd(new Function(`return ${node}`)(), i + 1);
          return range.getClientRects()[0].y;
        },
        { node, i },
      );
    const first = output.indexOf(word) + 2;
    const middle = output.indexOf(word) + 25;
    assert.ok((await rowOf(first)) < (await rowOf(middle)));
    const results = [
      await selectAt(page, node, 2, 3),
      await selectAt(page, node, middle, 3),
      await selectAt(page, node, output.length - 2, 3),
      await selectAt(page, node, first, 2),
      await selectAt(page, node, middle, 2),
    ];
    t.diagnostic(JSON.stringify(results));
    assert.deepEqual(results, ["short\n", wrapped + "\n", "last", word, word]);
    // A trailing `\n` draws no line, and with nothing after the `pre` the
    // last line's triple click still stops before it.
    await page.evaluate((node) => {
      new Function(`return ${node}`)().textContent += "\n";
    }, node);
    assert.equal(await selectAt(page, node, output.length - 2, 3), "last");
  });
});

// The console's markup (GitConsole.tsx): the body's font and leading, the
// entries' list, each entry's header row and output `pre`, and the shell
// prompt under the body (the Git page always wires `onRunCommand` in a
// workspace): a `select-none` "$", the input and the submit button.
const source = readFileSync(new URL("../../components/git/GitConsole.tsx", import.meta.url), "utf8");
const pick = (re) => {
  const m = source.match(re);
  assert.ok(m, `GitConsole.tsx: ${re}`);
  return m[1];
};
const CLASSES = {
  root: pick(/data-open="true"\s+className="([^"]+)"/),
  body: pick(/data-testid="git-console-body"\s+className="([^"]+)"/),
  list: pick(/<div className="(space-y-2[^"]*)"/),
  header: pick(/<div className="(flex flex-wrap items-baseline[^"]*)"/),
  pre: pick(/<pre\s+className=\{cn\(\s+"([^"]+)"/),
  ok: "text-[var(--foreground)]",
  prompt: pick(/data-testid="git-console-prompt"\s+className="([^"]+)"/),
  dollar: pick(/aria-hidden\s+className="([^"]+)"\s+title="Runs in the workspace root/),
  input: pick(/data-testid="git-console-prompt-input"\s+className="([^"]+)"/),
  submit: pick(/data-testid="git-console-prompt-submit"\s+className="([^"]+)"/),
};
const tailwind = (name) => readFileSync(new URL(import.meta.resolve(`tailwindcss/${name}`)), "utf8");
const compiler = await compile(tailwind("theme.css") + "\n" + tailwind("preflight.css") + "\n@tailwind utilities;");
const CSS =
  compiler.build(Object.values(CLASSES).flatMap((c) => c.split(/\s+/))) +
  `
  :root { --font-mono: "Geist Mono"; --default-mono-font-family: "Geist Mono"; --foreground: black; --muted: gray; }
  pre, .font-mono { font-variant-ligatures: none; font-feature-settings: "liga" 0, "calt" 0; }
`;

// Lays out the console's `entries` ([command, output]) in a 300 px body
// (the `pre` is 276 px, 41 columns of Geist Mono 11px), with the prompt
// under it if `prompt`.
async function layConsole(page, entries, prompt) {
  await page.evaluate(
    ({ classes, entries, prompt }) => {
      const el = (tag, className, ...children) => {
        const e = document.createElement(tag);
        if (className) e.className = className;
        e.append(...children);
        return e;
      };
      const body = el(
        "div",
        classes.body,
        el(
          "div",
          classes.list,
          ...entries.map(([command, output], i) =>
            el(
              "div",
              "",
              el("div", classes.header, el("span", "", `12:00:0${i}`, ":"), el("span", "", "[/repo]"), el("span", "font-medium", command)),
              el("pre", `${classes.pre} ${classes.ok}`, output),
            ),
          ),
        ),
      );
      const root = el("div", classes.root, body);
      root.style.width = "300px";
      root.style.height = "600px";
      if (prompt) {
        const input = el("input", classes.input);
        input.type = "text";
        input.placeholder = "git status -sb";
        const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
        svg.setAttribute("class", "h-3 w-3");
        const dollar = el("span", classes.dollar, "$");
        dollar.setAttribute("aria-hidden", "true");
        root.append(el("form", classes.prompt, dollar, input, el("button", classes.submit, svg)));
      }
      document.getElementById("host").replaceChildren(root);
    },
    { classes: CLASSES, entries, prompt },
  );
}

test("Git console output: triple and double clicks in the console's markup", async (t) => {
  await withPage(async (page, version) => {
    t.diagnostic(version);
    await page.addStyleTag({ content: CSS });
    const word = "abcdefghijklmnopqrstuvwxyz".repeat(2);
    const wrapped = "start " + word + " end";
    const entries = [
      ["git push", ["short", wrapped, "", "\tlead tab\tmid", "end of first"].join("\n")],
      ["git status", ["one", "two"].join("\n")],
    ];
    await layConsole(page, entries, true);
    const pre = (i) => `document.querySelectorAll('#host pre')[${i}].firstChild`;
    const [first, second] = entries.map(([, output]) => output);
    // Where the break-words split fell: the word starts the second visual
    // line of its hard line and ends on the third.
    const rows = await page.evaluate((node) => {
      const text = new Function(`return ${node}`)();
      const ys = [];
      for (let i = 0; i < text.length; i++) {
        const range = document.createRange();
        range.setStart(text, i);
        range.setEnd(text, i + 1);
        const r = range.getClientRects()[0];
        ys.push(r ? Math.round(r.y) : null);
      }
      return ys;
    }, pre(0));
    const at = first.indexOf(word);
    assert.ok(rows[at] > rows[at - 1], "the word wraps to its own line");
    assert.ok(rows[at + word.length - 1] > rows[at], "break-words splits it");
    const tail = rows.indexOf(rows[at + word.length - 1]);
    assert.equal(tail - at, 41);

    const tabLine = first.indexOf("\tlead");
    const left = { along: 0.25 };
    const right = { along: 0.75 };
    const results = {
      // Triple clicks: the hard line, with its `\n` if the text goes on.
      short: await selectAt(page, pre(0), 1, 3),
      wrappedFirstRow: await selectAt(page, pre(0), first.indexOf("start") + 1, 3),
      wrappedWordRow: await selectAt(page, pre(0), at + 5, 3),
      wrappedLastRow: await selectAt(page, pre(0), first.indexOf(" end") + 2, 3),
      pastShortLineEnd: await selectAt(page, pre(0), 4, 3, { dx: 60 }),
      blank: await selectAt(page, pre(0), first.indexOf("\n\n") + 1, 3),
      tabLine: await selectAt(page, pre(0), tabLine + 3, 3),
      // The output's last line, with another entry after it: the selection
      // runs on to the next entry's start.
      endOfFirst: await selectAt(page, pre(0), first.length - 2, 3),
      one: await selectAt(page, pre(1), 1, 3),
      // The last entry's last line, with the prompt after it.
      two: await selectAt(page, pre(1), second.length - 1, 3),
      // Double clicks: the word, across the break-words split, from either
      // part, on either side of it.
      wordHead: await selectAt(page, pre(0), at + 2, 2),
      wordRowEnd: await selectAt(page, pre(0), tail - 1, 2, right),
      wordTail: await selectAt(page, pre(0), tail, 2, left),
      wordLastChar: await selectAt(page, pre(0), at + word.length - 1, 2),
      end: await selectAt(page, pre(0), first.indexOf(" end") + 2, 2),
      lead: await selectAt(page, pre(0), tabLine + 2, 2),
      // On a blank: the blank from its left half; Chromium hit-tests a
      // click to the nearest caret, so from its right half, the word after.
      spaceLeft: await selectAt(page, pre(0), first.indexOf(" tab"), 2, left),
      spaceRight: await selectAt(page, pre(0), first.indexOf(" tab"), 2, right),
      tabLeft: await selectAt(page, pre(0), first.indexOf("\tmid"), 2, left),
      tabRight: await selectAt(page, pre(0), first.indexOf("\tmid"), 2, right),
      leadingTab: await selectAt(page, pre(0), tabLine, 2, left),
    };
    t.diagnostic(JSON.stringify(results));
    // Without the prompt (a console with no `onRunCommand`), nothing
    // follows the last entry.
    await layConsole(page, entries, false);
    const twoAlone = await selectAt(page, pre(1), second.length - 1, 3);
    t.diagnostic(JSON.stringify({ twoAlone }));
    assert.deepEqual(results, {
      short: "short\n",
      wrappedFirstRow: wrapped + "\n",
      wrappedWordRow: wrapped + "\n",
      wrappedLastRow: wrapped + "\n",
      pastShortLineEnd: "short\n",
      blank: "\n",
      tabLine: "\tlead tab\tmid\n",
      endOfFirst: "end of first\n",
      one: "one\n",
      two: "two\n",
      wordHead: word,
      wordRowEnd: word,
      wordTail: word,
      wordLastChar: word,
      end: "end",
      lead: "lead",
      spaceLeft: " ",
      spaceRight: "tab",
      tabLeft: "\t",
      tabRight: "mid",
      leadingTab: "\t",
    });
    assert.equal(twoAlone, "two");
  });
});
