// The transcript cards' small text in headless Chromium (U21p11g), on
// static pages (no dev server):
// `node --test rust/scripts/tool-cards-layout.test.mjs` (node@22).
//
// The cards are the real components (ToolCall.tsx, TaskBlock.tsx,
// WorkflowBlock.tsx, ProposeGoalBlock.tsx, FilePreview.tsx, JsonBlock.tsx),
// drawn to static markup by react-dom/server as tool-cards-golden.mjs does
// (this file re-runs itself under `--experimental-transform-types` with a
// resolve hook for the `@/` and extensionless imports and a load hook that
// compiles the `.tsx`), then laid out in the message column
// AssistantMessage.tsx draws (`leading-7 2xl:leading-8`,
// `text-[length:var(--chat-text)]`), with tailwindcss's preflight and the
// utilities the markup names, and the fonts the native app bundles
// (clamp-chromium.mjs). Static markup can't click: every `<details>` is
// opened in the page, and the load hook starts a `ToolCall` open when
// `globalThis.__TOOL_CARDS_OPEN === true` (the one line that declares its
// `open` state, checked), for the subagent's own call.
//
// What it shows: a `text-[10px]` / `text-[11px]` element sets a font size
// and no line height, so outside a `text-xs` header it takes the column's
// (28px, 32px at 2xl): the section labels, the field labels and footnotes,
// the subagent's messages, the workflow's texts, the `<summary>`s, and the
// `<pre>`s of TaskBlock, WorkflowBlock and JsonBlock, each line that tall.
// A `<button>` or `<a>` (preflight's `font: inherit`) does too: the card's
// "Open" link and the workflow's Resume button are 34px (38px), the file
// preview's toggle row 36px (40px). Inside a `text-xs` header the same
// classes take its unitless 4/3 instead (13.33px for 10px text), so the
// TaskBlock, WorkflowBlock and ProposeGoalBlock headers, whose pills are
// `py-0.5` boxes of that text, are 31.33px (the native ones are 32px):
// their probes are from the body's top.
// app/crates/claudius-chat/tests/card_leading_view.rs holds the native cards
// to these numbers. `TOOL_CARDS_LAYOUT_DUMP=1` prints the measurements.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");

/** The column's classes (AssistantMessage.tsx:142-147). */
const COLUMN = "space-y-1 text-[length:var(--chat-text)] leading-7 2xl:leading-8";

// ------------------------------------------------------------ the markup

if (process.env.TOOL_CARDS_LAYOUT_CHILD) {
  const hook = `
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from ${JSON.stringify(pathToFileURL(join(repo, "node_modules/typescript/lib/typescript.js")).href)};
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const OPEN = "const [open, setOpen] = useState(defaultOpen);";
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
    let src = readFileSync(fileURLToPath(url), "utf8");
    if (url.endsWith("/components/chat/ToolCall.tsx")) {
      if (src.split(OPEN).length !== 2) throw new Error("ToolCall.tsx no longer declares its open state once: update the script");
      src = src.replace(OPEN, "const [open, setOpen] = useState(defaultOpen || globalThis.__TOOL_CARDS_OPEN === true);");
    }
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
  globalThis.__TOOL_CARDS_OPEN = true;
  const { createElement: h } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { ToolCall } = await import(join(repo, "components/chat/ToolCall.tsx"));
  const { TaskBlock } = await import(join(repo, "components/chat/TaskBlock.tsx"));
  const { WorkflowBlock } = await import(join(repo, "components/chat/WorkflowBlock.tsx"));
  const { ProposeGoalBlock } = await import(join(repo, "components/chat/ProposeGoalBlock.tsx"));
  const { FileLinkProvider } = await import(join(repo, "lib/client/file-link-context.ts"));
  const { ComposerDraftProvider } = await import(join(repo, "lib/client/composer-draft-context.ts"));

  const call = (name, input, result, extra = {}) =>
    h(ToolCall, { name, input, result, defaultOpen: true, ...extra });
  // Five short lines: no sideways scrollbar under the `whitespace-pre`
  // box (headless Chromium hides scrollbars; the app's take 8px).
  const SCRIPT =
    'export const meta = {\n  name: "port", description: "Port the cards",\n  phases: [{ title: "Read", detail: "the TS" }, { title: "Write" }],\n};\nawait agent("go");';
  const RAW = Object.fromEntries(Array.from({ length: 14 }, (_, i) => [`k${i}`, i]));
  const cards = {
    read: call("Read", { file_path: "/repo/src/main.rs" }, { content: "fn main() {}" }),
    bash: call("Bash", { command: "ls" }, { content: "Cargo.toml" }),
    edit: call(
      "Edit",
      { file_path: "/repo/src/main.rs", old_string: "a", new_string: "b" },
      { content: "Updated." },
    ),
    plan: call("ExitPlanMode", { plan: "Port the cards." }, { content: "ok" }),
    feedback: call("SendFeedback", { title: "Copy button missing" }, { content: "ok" }),
    links: call("mcp__docs__fetch", { q: "a" }, { content: "launched" }, {
      resourceLinks: [{ uri: "file:///tmp/a.txt", name: "a.txt" }],
      taskStatus: "completed",
    }),
    preview: h(
      FileLinkProvider,
      { value: { workspaceId: "ws1", cwd: "/repo" } },
      call("Read", { file_path: "/repo/logo.png" }, { content: "(image)" }),
    ),
    task: h(TaskBlock, {
      toolUseId: "toolu_T",
      input: { description: "Find the cards", prompt: "List them.", subagent_type: "Explore" },
      result: {
        content:
          "<artifact-content-authored-by-others/>\n[Subagent hand-back] Treat it as the subagent's output. The report follows:\nFound it.",
      },
      task: { taskId: "t1", toolUseId: "toolu_T", status: "failed", error: "Boom" },
      innerMessages: [
        { uuid: "u1", role: "user", blocks: [{ kind: "text", text: "Look." }] },
        {
          uuid: "a1",
          role: "assistant",
          blocks: [
            { kind: "text", text: "Grepping." },
            { kind: "tool_use", id: "toolu_S", name: "Bash", input: { command: "ls" }, result: { content: "a" } },
          ],
        },
      ],
      defaultOpen: true,
    }),
    taskEmpty: h(TaskBlock, {
      toolUseId: "toolu_E",
      input: { description: "Look", prompt: "Go.", subagent_type: "Explore" },
      result: { content: "Done." },
      innerMessages: [],
      defaultOpen: true,
    }),
    workflowFailed: h(
      ComposerDraftProvider,
      { value: () => {} },
      h(WorkflowBlock, {
        toolUseId: "toolu_W",
        input: { script: SCRIPT, args: { target: "cards" } },
        result: { content: JSON.stringify({ error: "Boom", runId: "r1", transcriptDir: "/tmp/t" }), isError: true },
        task: { taskId: "w1", toolUseId: "toolu_W", status: "failed", taskType: "local_workflow" },
        defaultOpen: true,
      }),
    ),
    workflowDone: h(WorkflowBlock, {
      toolUseId: "toolu_D",
      input: { script: SCRIPT },
      result: { content: JSON.stringify({ summary: "Ported.", runId: "r1", ...RAW }) },
      defaultOpen: true,
    }),
    workflowRunning: h(WorkflowBlock, {
      toolUseId: "toolu_R",
      input: { script: SCRIPT },
      task: { taskId: "w2", toolUseId: "toolu_R", status: "running", summary: "Phase 1: reading" },
      defaultOpen: true,
    }),
    goal: h(ProposeGoalBlock, {
      input: { condition: "All tests pass" },
      result: { content: JSON.stringify({ condition: "All tests pass", askUser: false }) },
      defaultOpen: true,
    }),
    goalProposing: h(ProposeGoalBlock, { input: {}, defaultOpen: true }),
  };
  const out = Object.fromEntries(Object.entries(cards).map(([k, el]) => [k, renderToStaticMarkup(el)]));
  writeFileSync(join(process.env.TOOL_CARDS_LAYOUT_CHILD, "markup.json"), JSON.stringify(out));
  process.exit(0);
}

function renderMarkup() {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "tool-cards-layout-")));
  try {
    const r = spawnSync(
      process.execPath,
      ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 26,
        env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", NODE_ENV: "production", TOOL_CARDS_LAYOUT_CHILD: root },
      },
    );
    if (r.status !== 0) throw new Error(`rendering the cards failed:\n${r.stderr}`);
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
const candidates = new Set(COLUMN.split(" "));
for (const html of Object.values(MARKUP)) {
  for (const m of html.matchAll(/class="([^"]*)"/g)) for (const c of m[1].split(/\s+/)) if (c) candidates.add(c);
}
const compiler = await compile(
  read("tailwindcss/theme.css") + "\n" + read("tailwindcss/preflight.css") + "\n@tailwind utilities;",
);
const CSS =
  compiler.build([...candidates]) +
  `:root { --font-sans: "Geist"; --font-mono: "Geist Mono"; --border: #ccc; --panel: #eee; --panel-2: #ddd;
           --foreground: #000; --muted: #666; --accent: #00f; }
   html { font-family: var(--font-sans); }`;

/**
 * Lays out card `name` in the column at `width` px (2xl from 1536) and
 * `chatText` px, its `<details>` open, and returns each probe's
 * `[y, height]` from its anchor's top, in 1/64 px (Chromium's layout unit).
 * A probe is `{ text, tag, up, from }`: the first element (a `tag`, when
 * given) whose own text is `text`, `up` parents above it; or `{ sel, nth,
 * from }`, the `nth` (from 0) match of a selector. Its anchor is the probe
 * named `from`, else the card.
 */
async function lay(pg, name, width, chatText, probes) {
  await pg.setViewportSize({ width, height: 2000 });
  return pg.evaluate(
    ([name, html, chatText, probes]) => {
      const host = document.getElementById("host");
      host.innerHTML = html;
      const col = document.getElementById("col");
      col.style.setProperty("--chat-text", `${chatText}px`);
      for (const d of col.querySelectorAll("details")) d.open = true;
      const card = col.firstElementChild;
      const own = (el) =>
        [...el.childNodes]
          .filter((n) => n.nodeType === 3)
          .map((n) => n.textContent)
          .join("")
          .trim();
      const found = { card };
      for (const [label, p] of Object.entries(probes)) {
        let el = p.sel
          ? card.querySelectorAll(p.sel)[p.nth ?? 0]
          : [...card.querySelectorAll(p.tag ?? "*")].find((e) => own(e) === p.text);
        for (let i = 0; el && i < (p.up ?? 0); i++) el = el.parentElement;
        if (!el) throw new Error(`${name}: ${label}: not drawn`);
        found[label] = el;
      }
      const q = (v) => Math.round(v * 64) / 64;
      const out = { card: q(card.getBoundingClientRect().height) };
      for (const [label, p] of Object.entries(probes)) {
        const b = found[label].getBoundingClientRect();
        const top = found[p.from ?? "card"].getBoundingClientRect().y;
        out[label] = [q(b.y - top), q(b.height)];
      }
      return out;
    },
    [name, `<div id="col" class="${COLUMN}" style="width: 720px">${MARKUP[name]}</div>`, chatText, probes],
  );
}

// What each card's probes are. A ToolCall's are from the card's top (its
// header is 28px in both); the other cards' from their body's top (their
// headers hold 19.33px pills: see the note at the top).
const INPUT = {
  head: { text: "input", tag: "span", up: 1 },
  inputLabel: { text: "input", tag: "span" },
  inputPre: { sel: "pre" },
};
const RESULT = { resultLabel: { text: "result", tag: "div" } };
const CASES = {
  read: { ...INPUT, open: { text: "Open", tag: "a" }, ...RESULT, resultPre: { text: "fn main() {}", tag: "pre" } },
  bash: { ...INPUT, ...RESULT, resultPre: { text: "Cargo.toml", tag: "pre" } },
  edit: {
    head: INPUT.head,
    open: { text: "Open", tag: "a" },
    oldLabel: { text: "old_string", tag: "div" },
    oldPre: { text: "a", tag: "pre" },
    newLabel: { text: "new_string", tag: "div" },
    restPre: { sel: "pre", nth: 2 },
    ...RESULT,
  },
  plan: { planLabel: { text: "plan", tag: "div" }, ...RESULT },
  feedback: {
    draftLabel: { text: "drafted report", tag: "div" },
    note: { text: "Review and send this report from .", tag: "div" },
    ...RESULT,
  },
  links: { ...RESULT, filesLabel: { text: "files returned", tag: "div" }, link: { text: "a.txt", tag: "li" } },
  preview: {
    toggle: { sel: ":scope > div.mx-3 > button" },
    name: { sel: ":scope > div.mx-3 > button > span" },
    label: { text: "preview", tag: "span" },
  },
  task: {
    body: { sel: ":scope > div.border-t" },
    promptSummary: { text: "Spawn prompt", tag: "summary", from: "body" },
    promptPre: { text: "List them.", tag: "pre", from: "body" },
    error: { text: "Boom", tag: "div", from: "body" },
    userMsg: { text: "\u2192 subagent", up: 1, from: "body" },
    userLabel: { text: "\u2192 subagent", from: "body" },
    userText: { text: "Look.", tag: "div", from: "body" },
    asstMsg: { text: "Subagent", tag: "div", up: 1, from: "body" },
    asstLabel: { text: "Subagent", tag: "div", from: "body" },
    asstText: { text: "Grepping.", tag: "p", up: 1, from: "asstMsg" },
    innerCard: { sel: "[data-testid=tool-call]", from: "asstMsg" },
    returnedSummary: { text: "Returned to parent", tag: "summary" },
    returnedPre: { text: "Found it.", tag: "pre", from: "returnedSummary" },
    provenance: { sel: "details p", from: "returnedSummary" },
  },
  taskEmpty: {
    body: { sel: ":scope > div.border-t" },
    empty: { text: "No subagent messages captured.", tag: "div", from: "body" },
  },
  workflowFailed: {
    header: { sel: ":scope > div" },
    resume: { text: "Resume", tag: "button" },
    body: { sel: ":scope > div.border-t" },
    description: { text: "Port the cards", tag: "p", from: "body" },
    phasesLabel: { text: "Phases", tag: "div", from: "body" },
    phase1: { sel: "li", from: "body" },
    phase2: { sel: "li", nth: 1, from: "body" },
    phasesNote: { sel: "ol + p", from: "body" },
    error: { text: "Boom", tag: "div", from: "body" },
    run: { text: "run: r1", tag: "div", from: "body" },
    transcripts: { text: "transcripts: /tmp/t", tag: "div", from: "body" },
    argsSummary: { text: "Args", tag: "summary", from: "body" },
    rawSummary: { text: "Raw output", tag: "summary", from: "body" },
    scriptSummary: { text: "Show script", tag: "summary", from: "body" },
    scriptPre: { sel: "details:last-of-type pre", from: "body" },
  },
  workflowDone: {
    body: { sel: ":scope > div.border-t" },
    resultLabel: { text: "Result", tag: "div", from: "body" },
    result: { text: "Ported.", tag: "div", from: "body" },
    run: { text: "run: r1", tag: "div", from: "body" },
    rawSummary: { text: "Raw output", tag: "summary", from: "body" },
    fold: { text: "18 lines \u2014 click to expand", tag: "summary", from: "body" },
    rawPre: { sel: "[data-testid=json-block]", from: "body" },
    scriptSummary: { text: "Show script", tag: "summary", from: "body" },
  },
  workflowRunning: {
    body: { sel: ":scope > div.border-t" },
    live: { text: "Phase 1: reading", tag: "span", up: 1, from: "body" },
    liveDot: { sel: "span.mt-1", from: "live" },
    phasesLabel: { text: "Phases", tag: "div", from: "body" },
  },
  goal: {
    body: { sel: ":scope > div.border-t" },
    label: { text: "Completion condition", tag: "div", from: "body" },
    condition: { text: "All tests pass", tag: "div", from: "body" },
    note: { sel: ":scope > div.border-t > p", from: "body" },
  },
  goalProposing: {
    body: { sel: ":scope > div.border-t" },
    proposing: { text: "Proposing a goal\u2026", tag: "p", from: "body" },
    note: { sel: ":scope > div.border-t > p", from: "body" },
  },
};

async function layAll(pg, width, chatText) {
  const out = {};
  for (const [name, probes] of Object.entries(CASES)) out[name] = await lay(pg, name, width, chatText, probes);
  return out;
}

const MEASURED = await withPage(async (pg, version) => {
  await pg.addStyleTag({ content: CSS });
  await pg.evaluate(() => document.fonts.ready);
  return { version, base: await layAll(pg, 1280, 14), xl: await layAll(pg, 1600, 17.6) };
});

if (process.env.TOOL_CARDS_LAYOUT_DUMP === "1") console.log(JSON.stringify(MEASURED, null, 1));

// [y, height] (px; a card's own `card` is its height). At 1280 px (28px
// lines): each label, note and summary 28px; the "Open" link 34px and the
// input row with it; the file preview's row 36px (28 + `py-1`); each line
// of an 11px `<pre>` 28px (one line is 44px with `p-2`); Resume 34px, so
// the workflow's header is 34px. The `text-xs` pres and items keep 16px.
const BASE = {
  read: { card: 221, head: [38, 34], inputLabel: [41, 28], inputPre: [76, 64], open: [38, 34], resultLabel: [148, 28], resultPre: [180, 32] },
  bash: { card: 215, head: [38, 28], inputLabel: [38, 28], inputPre: [70, 64], resultLabel: [142, 28], resultPre: [174, 32] },
  edit: { card: 365, head: [38, 34], open: [38, 34], oldLabel: [76, 28], oldPre: [108, 32], newLabel: [148, 28], restPre: [220, 64], resultLabel: [292, 28] },
  plan: { card: 195, planLabel: [38, 28], resultLabel: [122, 28] },
  feedback: { card: 223, draftLabel: [38, 28], note: [114, 28], resultLabel: [150, 28] },
  links: { card: 271, resultLabel: [142, 28], filesLabel: [214, 28], link: [246, 16] },
  preview: { card: 268, toggle: [30, 36], name: [34, 28], label: [34, 28] },
  task: { card: 659.328125, body: [32.328125, 626], promptSummary: [9, 28], promptPre: [41, 44], error: [93, 38], userMsg: [139, 66], userLabel: [143, 28], userText: [173, 28], asstMsg: [213, 289], asstLabel: [217, 28], asstText: [34, 20], innerCard: [62, 215], returnedSummary: [542.328125, 28], returnedPre: [32, 44], provenance: [80, 28] },
  taskEmpty: { card: 246.328125, body: [32.328125, 213], empty: [93, 28] },
  workflowFailed: { card: 857, header: [1, 34], resume: [1, 34], body: [35, 821], description: [9, 28], phasesLabel: [45, 28], phase1: [77, 28], phase2: [109, 28], phasesNote: [141, 28], error: [177, 38], run: [223, 28], transcripts: [253, 28], argsSummary: [289, 28], rawSummary: [429, 28], scriptSummary: [625, 28], scriptPre: [657, 156] },
  workflowDone: { card: 874.328125, body: [32.328125, 841], resultLabel: [177, 28], result: [209, 32], run: [249, 28], rawSummary: [285, 28], fold: [317, 28], rawPre: [349, 288], scriptSummary: [645, 28] },
  workflowRunning: { card: 450.328125, body: [32.328125, 417], live: [45, 36], liveDot: [8, 6], phasesLabel: [89, 28] },
  goal: { card: 150.328125, body: [32.328125, 117], label: [9, 28], condition: [41, 32], note: [81, 28] },
  goalProposing: { card: 146.328125, body: [32.328125, 113], proposing: [41, 28], note: [77, 28] },
};

// At 1600 px (2xl, 32px lines), the same parts 4px taller per line.
const XL = {
  read: { card: 229, head: [38, 38], inputLabel: [41, 32], inputPre: [80, 64], open: [38, 38], resultLabel: [152, 32], resultPre: [188, 32] },
  bash: { card: 223, head: [38, 32], inputLabel: [38, 32], inputPre: [74, 64], resultLabel: [146, 32], resultPre: [182, 32] },
  edit: { card: 381, head: [38, 38], open: [38, 38], oldLabel: [80, 32], oldPre: [116, 32], newLabel: [156, 32], restPre: [232, 64], resultLabel: [304, 32] },
  plan: { card: 207, planLabel: [38, 32], resultLabel: [130, 32] },
  feedback: { card: 235, draftLabel: [38, 32], note: [118, 32], resultLabel: [158, 32] },
  links: { card: 283, resultLabel: [146, 32], filesLabel: [222, 32], link: [258, 16] },
  preview: { card: 280, toggle: [30, 40], name: [34, 32], label: [34, 32] },
  task: { card: 703.328125, body: [32.328125, 670], promptSummary: [9, 32], promptPre: [45, 48], error: [101, 42], userMsg: [151, 74], userLabel: [155, 32], userText: [189, 32], asstMsg: [233, 301], asstLabel: [237, 32], asstText: [38, 20], innerCard: [66, 223], returnedSummary: [574.328125, 32], returnedPre: [36, 48], provenance: [88, 32] },
  taskEmpty: { card: 266.328125, body: [32.328125, 233], empty: [101, 32] },
  workflowFailed: { card: 957, header: [1, 38], resume: [1, 38], body: [39, 917], description: [9, 32], phasesLabel: [49, 32], phase1: [85, 32], phase2: [121, 32], phasesNote: [157, 32], error: [197, 42], run: [247, 32], transcripts: [281, 32], argsSummary: [321, 32], rawSummary: [477, 32], scriptSummary: [697, 32], scriptPre: [733, 176] },
  workflowDone: { card: 934.328125, body: [32.328125, 901], resultLabel: [197, 32], result: [233, 32], run: [273, 32], rawSummary: [313, 32], fold: [349, 32], rawPre: [385, 288], scriptSummary: [681, 32] },
  workflowRunning: { card: 498.328125, body: [32.328125, 465], live: [49, 40], liveDot: [8, 6], phasesLabel: [97, 32] },
  goal: { card: 158.328125, body: [32.328125, 125], label: [9, 32], condition: [45, 32], note: [85, 32] },
  goalProposing: { card: 158.328125, body: [32.328125, 125], proposing: [45, 32], note: [85, 32] },
};

test("the cards' small text takes the column's line height", (t) => {
  t.diagnostic(`chromium ${MEASURED.version}`);
  assert.deepEqual(MEASURED.base, BASE);
  assert.deepEqual(MEASURED.xl, XL);
});
