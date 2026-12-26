// Where the reply's blocks sit in headless Chromium (U21p11j), on static
// pages (no dev server):
// `node --test rust/scripts/block-margins-layout.test.mjs` (node@22).
//
// The markup is the real AssistantMessage.tsx (its header, the
// `space-y-1` column, the text blocks, ThinkingBlock.tsx and ToolCall.tsx)
// and TaskBlock.tsx's subagent trail (`space-y-1.5` around the same
// blocks), drawn to static markup by react-dom/server as
// tool-cards-layout.test.mjs does (this file re-runs itself under
// `--experimental-transform-types` with the same resolve and load hooks),
// then laid out with tailwindcss's preflight and the utilities the markup
// names, and the fonts the native app bundles (clamp-chromium.mjs).
//
// What it shows: the cards and the thinking block are `my-2`, which wins
// over the column's `space-y-*` margin (a `:where()` rule), and block
// margins collapse. So in both columns a card or a thinking block is 8px
// from whatever is next to it (text, a card, the thinking block), text
// after text keeps the column's gap (4px, 6px in the trail), and a leading
// block's 8px top margin collapses through the column with the header's
// `mb-1` (`mb-0.5` in the trail): 8px below it. A trailing block's 8px
// bottom margin leaves the top-level column (it collapses with the row's
// `space-y-*` gaps, which are at least 8px: no height of its own), and
// in the trail it stays inside the message's `py-1`: 8px + 4px.
// app/crates/claudius-chat/tests/block_margins_view.rs holds the native
// columns to these numbers. `BLOCK_MARGINS_LAYOUT_DUMP=1` prints them.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");

// ------------------------------------------------------------ the markup

if (process.env.BLOCK_MARGINS_LAYOUT_CHILD) {
  const hook = `
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from ${JSON.stringify(pathToFileURL(join(repo, "node_modules/typescript/lib/typescript.js")).href)};
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
export async function resolve(spec, ctx, next) {
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  try {
    return await next(s, ctx);
  } catch (e) {
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.startsWith("file:") && url.endsWith(".tsx") && !url.includes("/node_modules/")) {
    const src = readFileSync(fileURLToPath(url), "utf8");
    const js = ts.transpileModule(src, {
      compilerOptions: { jsx: ts.JsxEmit.ReactJSX, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
      fileName: fileURLToPath(url),
    }).outputText;
    return { format: "module", source: js, shortCircuit: true };
  }
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
  register(`data:text/javascript,${encodeURIComponent(hook)}`);
  const { createElement: h } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { AssistantMessage } = await import(join(repo, "components/chat/AssistantMessage.tsx"));

  const text = (t) => ({ kind: "text", text: t });
  const think = (t) => ({ kind: "thinking", text: t });
  const bash = (id, command) => ({
    kind: "tool_use",
    id,
    name: "Bash",
    input: { command },
    result: { content: "ok" },
  });
  const reply = (uuid, blocks, extra = {}, flags = {}) =>
    h(AssistantMessage, { message: { uuid, role: "assistant", blocks, ...flags }, ...extra });
  // Each block kind next to each other one, and each leading and trailing.
  const MIXED = [
    text("Grepping."),
    bash("toolu_1", "ls"),
    bash("toolu_2", "pwd"),
    text("Found them."),
    text("Reading."),
    think("Which one?"),
    text("Done."),
  ];
  const LEADING = [bash("toolu_3", "ls"), think("Now what?"), bash("toolu_4", "pwd")];
  const THINKING = [think("First."), text("Then this."), bash("toolu_5", "ls")];
  const task = () => ({
    kind: "tool_use",
    id: "toolu_T",
    name: "Agent",
    input: { description: "Find the cards", prompt: "List them.", subagent_type: "Explore" },
    result: { content: "Found it." },
  });
  const trail = (uuid, blocks) =>
    reply("m_task_" + uuid, [task()], {
      verbose: "ultra-verbose",
      subagentMessages: { toolu_T: [{ uuid, role: "assistant", blocks }] },
    });
  const out = {
    mixed: renderToStaticMarkup(reply("m1", MIXED, { verbose: "verbose" })),
    leading: renderToStaticMarkup(reply("m2", LEADING, { verbose: "verbose" })),
    thinking: renderToStaticMarkup(reply("m3", THINKING, { verbose: "verbose" })),
    // The high-demand notice: its panel (`my-1`) under the text.
    panel: renderToStaticMarkup(
      reply("m4", [text("We are experiencing high demand for Opus 4.")], {}, { opusHighDemand: true }),
    ),
    trailMixed: renderToStaticMarkup(trail("s1", MIXED)),
    trailLeading: renderToStaticMarkup(trail("s2", LEADING)),
    trailThinking: renderToStaticMarkup(trail("s3", THINKING)),
  };
  writeFileSync(join(process.env.BLOCK_MARGINS_LAYOUT_CHILD, "markup.json"), JSON.stringify(out));
  process.exit(0);
}

function renderMarkup() {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "block-margins-layout-")));
  try {
    const r = spawnSync(
      process.execPath,
      ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 26,
        env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", NODE_ENV: "production", BLOCK_MARGINS_LAYOUT_CHILD: root },
      },
    );
    if (r.status !== 0) throw new Error(`rendering the replies failed:\n${r.stderr}`);
    return JSON.parse(readFileSync(join(root, "markup.json"), "utf8"));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------- layout

const { test } = await import("node:test");
const assert = (await import("node:assert/strict")).default;
const { compile } = await import("tailwindcss");
const { withPage } = await import("./clamp-chromium.mjs");

const MARKUP = renderMarkup();
const read = (u) => readFileSync(new URL(import.meta.resolve(u)), "utf8");
const candidates = new Set();
for (const html of Object.values(MARKUP)) {
  for (const m of html.matchAll(/class="([^"]*)"/g)) for (const c of m[1].split(/\s+/)) if (c) candidates.add(c);
}
const compiler = await compile(
  read("tailwindcss/theme.css") + "\n" + read("tailwindcss/preflight.css") + "\n@tailwind utilities;",
);
const CSS =
  compiler.build([...candidates]) +
  `:root { --font-sans: "Geist"; --font-mono: "Geist Mono"; --border: #ccc; --panel: #eee; --panel-2: #ddd;
           --foreground: #000; --muted: #666; --accent: #00f; --chat-text: 14px; }
   html { font-family: var(--font-sans); }`;

/**
 * Lays out reply `name` (its row's `space-y-2` div, 720px wide, at 1280px)
 * and returns its blocks' `[y, height]` in 1/64 px, `y` from the bottom of
 * the column's header (the reply's "Claude" row, or the trail message's
 * "Subagent" label), in document order, with the column's own `[y,
 * height]` (`col`) and, in the trail, the message's (`msg`).
 */
async function lay(pg, name, trail) {
  return pg.evaluate(
    ([html, trail]) => {
      const host = document.getElementById("host");
      host.innerHTML = html;
      const q = (v) => Math.round(v * 64) / 64;
      let header, col, msg;
      if (trail) {
        const label = [...host.querySelectorAll("div")].find((d) => d.textContent.trim() === "Subagent" && d.classList.contains("mb-0.5"));
        msg = label.parentElement;
        header = label;
        col = label.nextElementSibling;
      } else {
        const group = host.querySelector(".group");
        header = group.children[0];
        col = group.children[1];
      }
      const top = header.getBoundingClientRect().bottom;
      const box = (el) => {
        const b = el.getBoundingClientRect();
        return [q(b.y - top), q(b.height)];
      };
      const kind = (el) =>
        el.matches("[data-testid=tool-call]")
          ? "card"
          : el.matches("[data-testid=thinking-block]")
            ? "thinking"
            : el.matches(".my-1")
              ? "panel"
              : "text";
      const out = { col: box(col), blocks: [...col.children].map((el) => [kind(el), ...box(el)]) };
      if (msg) out.msg = box(msg);
      return out;
    },
    [`<div class="space-y-2" style="width: 720px">${MARKUP[name]}</div>`, trail],
  );
}

const MEASURED = await withPage(async (pg, version) => {
  await pg.setViewportSize({ width: 1280, height: 2000 });
  await pg.addStyleTag({ content: CSS });
  await pg.evaluate(() => document.fonts.ready);
  const out = { version };
  for (const name of Object.keys(MARKUP)) out[name] = await lay(pg, name, name.startsWith("trail"));
  return out;
});

if (process.env.BLOCK_MARGINS_LAYOUT_DUMP === "1") {
  for (const [k, v] of Object.entries(MEASURED)) console.log(k, JSON.stringify(v));
}

// [kind, y, height] per block, `y` from the header's bottom (px). The
// closed cards and thinking blocks are 30px (a 28px header in a 1px
// border), the reply's text lines 28px, the trail's 20px, the panel 62px.
const WANT = {
  mixed: {
    col: [4, 246],
    blocks: [["text", 4, 28], ["card", 40, 30], ["card", 78, 30], ["text", 116, 28], ["text", 148, 28], ["thinking", 184, 30], ["text", 222, 28]],
  },
  leading: { col: [8, 106], blocks: [["card", 8, 30], ["thinking", 46, 30], ["card", 84, 30]] },
  thinking: { col: [8, 104], blocks: [["thinking", 8, 30], ["text", 46, 28], ["card", 82, 30]] },
  panel: { col: [4, 94], blocks: [["text", 4, 28], ["panel", 36, 62]] },
  trailMixed: {
    col: [2, 216],
    blocks: [["text", 2, 20], ["card", 30, 30], ["card", 68, 30], ["text", 106, 20], ["text", 132, 20], ["thinking", 160, 30], ["text", 198, 20]],
    msg: [-32, 254],
  },
  trailLeading: { col: [8, 106], blocks: [["card", 8, 30], ["thinking", 46, 30], ["card", 84, 30]], msg: [-32, 158] },
  trailThinking: { col: [8, 96], blocks: [["thinking", 8, 30], ["text", 46, 20], ["card", 74, 30]], msg: [-32, 148] },
};

test("the reply's blocks sit on collapsed margins", (t) => {
  t.diagnostic(`chromium ${MEASURED.version}`);
  const got = { ...MEASURED };
  delete got.version;
  assert.deepEqual(got, WANT);
});
