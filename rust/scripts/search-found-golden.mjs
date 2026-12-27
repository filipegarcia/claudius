#!/usr/bin/env node
// Golden fixture for the Grep / Glob rows' found count and found files
// (U21p11e, CC 2.1.336): what components/chat/ToolCall.tsx draws from a
// finished call's `result.found` (:239-244, :454-461, :527-575), and what
// components/chat/TaskBlock.tsx's subagent trail keeps of it (:358,
// `showFoundFiles={false}`).
//
//   node rust/scripts/search-found-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` and extensionless imports, twice; both
// recordings must agree byte for byte. A load hook compiles the `.tsx` with
// the repo's `typescript` (`jsx: react-jsx`) and react-dom/server's
// `renderToStaticMarkup` draws them, as tool-cards-golden.mjs does.
//
// "Show N more" is React state (`showAllFound`, false at first), which static
// markup can't click: the hook starts it at
// `globalThis.__SEARCH_FOUND_SHOW_ALL === true` instead (the one line that
// declares it, checked), so a case drawn with `showAll` is the row after one
// click on the toggle.
//
// Sections (each a list of `{ args, out }`):
//   toolCall:  args `[name, input, result, cwd, agentCwd, showAll]`: `ToolCall`
//              drawn under `FileLinkProvider value={{ workspaceId: "ws1", cwd,
//              agentCwd }}` (no provider when `cwd` is null). out:
//              `{ count, stopped, list }`: `count` the `tool-call-found-count`
//              span's `{ text, title }` (null when not drawn), `stopped` the
//              `tool-call-found-stopped` note's (SDK 0.3.354), `list` the
//              `tool-call-found-files` `<ul>`'s `{ label, items, unlisted,
//              more }` (null when not drawn): `label` its `aria-label`, each
//              item `{ testid, head, tail, title, href }` (`head` / `tail`
//              the `TruncatedPath` spans, `href` null on plain text),
//              `unlisted` the "and N more not listed" text, `more` the
//              toggle's text.
//   taskBlock: args `[innerToolCalls]`: an open `TaskBlock` whose subagent
//              made those calls (`[name, input, result]`); out is, per call,
//              `{ count, stopped, list }` as above.
//   styles:    the classes of each element the row draws (the count, the
//              stopped note, the `<ul>`, a link's `<li>`, the link, a plain
//              path, the unlisted `<li>`, the toggle's `<li>` and the
//              toggle), and of the
//              message column the card sits in (AssistantMessage.tsx), whose
//              line height the 10px items inherit.
// The file is ASCII, every other code unit written as a `\u` escape.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/search_found_golden.json
// and replayed by app/crates/claudius-chat/tests/search_found_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/search_found_golden.json");

if (!process.env.SEARCH_FOUND_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "search-found-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", NODE_ENV: "production", SEARCH_FOUND_GOLDEN_CHILD: root },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  const counts = Object.entries(fixture.sections).map(([k, v]) => `${k} ${v.length}`);
  const total = Object.values(fixture.sections).reduce((n, v) => n + v.length, 0);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${total} cases (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.SEARCH_FOUND_GOLDEN_CHILD;

const SHOW_ALL_DECL = "const [showAllFound, setShowAllFound] = useState(false);";
const SHOW_ALL_SEEDED = "const [showAllFound, setShowAllFound] = useState(globalThis.__SEARCH_FOUND_SHOW_ALL === true);";

const hook = `
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from ${JSON.stringify(pathToFileURL(join(repo, "node_modules/typescript/lib/typescript.js")).href)};
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const DECL = ${JSON.stringify(SHOW_ALL_DECL)};
const SEEDED = ${JSON.stringify(SHOW_ALL_SEEDED)};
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
      if (src.split(DECL).length !== 2) {
        throw new Error("ToolCall.tsx no longer declares showAllFound exactly once: update search-found-golden.mjs");
      }
      src = src.replace(DECL, SEEDED);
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

const { createElement } = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { ToolCall } = await import(join(repo, "components/chat/ToolCall.tsx"));
const { TaskBlock } = await import(join(repo, "components/chat/TaskBlock.tsx"));
const { FileLinkProvider } = await import(join(repo, "lib/client/file-link-context.ts"));

// ------------------------------------------------------------------ markup

const VOID = new Set(["input", "br", "img", "hr", "meta", "link"]);
function decode(t) {
  return t
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}
/** React's static markup as a tree of `{ tag, attrs, children }` / strings. */
function parse(html) {
  const root = { tag: "#root", attrs: {}, children: [] };
  const stack = [root];
  const re = /<(\/?)([a-zA-Z][\w-]*)((?:\s+[\w:-]+(?:="[^"]*")?)*)\s*(\/?)>|([^<]+)/g;
  let m;
  while ((m = re.exec(html))) {
    const top = stack[stack.length - 1];
    if (m[5] !== undefined) {
      top.children.push(decode(m[5]));
      continue;
    }
    const [, close, tag, rawAttrs, selfClose] = m;
    if (close) {
      if (top.tag !== tag) throw new Error(`markup: </${tag}> closes <${top.tag}>`);
      stack.pop();
      continue;
    }
    const attrs = {};
    for (const a of rawAttrs.matchAll(/([\w:-]+)(?:="([^"]*)")?/g)) attrs[a[1]] = a[2] === undefined ? "" : decode(a[2]);
    const node = { tag, attrs, children: [] };
    top.children.push(node);
    if (!selfClose && !VOID.has(tag)) stack.push(node);
  }
  if (stack.length !== 1) throw new Error("markup: unclosed elements");
  return root;
}
const textOf = (n) => (typeof n === "string" ? n : n.children.map(textOf).join(""));
function all(n, pred, outList = []) {
  if (typeof n === "string") return outList;
  if (pred(n)) outList.push(n);
  for (const c of n.children) all(c, pred, outList);
  return outList;
}
const byTestId = (root, id) => all(root, (n) => n.attrs["data-testid"] === id);
const elements = (n) => n.children.filter((c) => typeof c !== "string");

function draw(el, cwd, agentCwd, showAll) {
  globalThis.__SEARCH_FOUND_SHOW_ALL = showAll === true;
  try {
    const tree = cwd === null ? el : createElement(FileLinkProvider, { value: { workspaceId: "ws1", cwd, agentCwd } }, el);
    return parse(renderToStaticMarkup(tree));
  } finally {
    globalThis.__SEARCH_FOUND_SHOW_ALL = false;
  }
}

/** One `tool-call` card's found count and list. */
function found(card) {
  const counts = byTestId(card, "tool-call-found-count");
  const lists = byTestId(card, "tool-call-found-files");
  const stops = byTestId(card, "tool-call-found-stopped");
  if (counts.length > 1 || lists.length > 1 || stops.length > 1) throw new Error("a card draws two found counts, notes or lists");
  const count = counts[0] ? { text: textOf(counts[0]), title: counts[0].attrs.title ?? null } : null;
  const stopped = stops[0] ? { text: textOf(stops[0]), title: stops[0].attrs.title ?? null } : null;
  let list = null;
  if (lists[0]) {
    const ul = lists[0];
    if (ul.tag !== "ul") throw new Error(`the list is a <${ul.tag}>`);
    const items = [];
    let unlisted = null;
    let more = null;
    for (const li of elements(ul)) {
      if (li.tag !== "li") throw new Error(`the list holds a <${li.tag}>`);
      const id = li.attrs["data-testid"];
      if (id === "tool-call-found-unlisted") {
        unlisted = textOf(li);
        continue;
      }
      const [inner, ...rest] = elements(li);
      if (!inner || rest.length) throw new Error("a list item holds more than one element");
      const iid = inner.attrs["data-testid"];
      if (iid === "tool-call-found-more") {
        more = textOf(inner);
        continue;
      }
      if (iid !== "tool-call-found-file" && iid !== "tool-call-found-file-plain") throw new Error(`an item is ${iid}`);
      const spans = elements(inner);
      if (spans.length < 1 || spans.length > 2) throw new Error(`a path has ${spans.length} spans`);
      items.push({
        testid: iid,
        head: spans.length === 2 ? textOf(spans[0]) : "",
        tail: textOf(spans[spans.length - 1]),
        title: inner.attrs.title ?? null,
        href: inner.tag === "a" ? inner.attrs.href : null,
      });
    }
    list = { label: ul.attrs["aria-label"] ?? null, items, unlisted, more };
  }
  return { count, stopped, list };
}

const toolCall = (name, input, result) =>
  createElement(ToolCall, { name, input, result: result ?? undefined, toolUseId: "toolu_F" });

// ------------------------------------------------------------------- cases

const sections = {};
function record(name, fn, argsList) {
  sections[name] = argsList.map((a) => {
    const args = JSON.parse(JSON.stringify(a));
    const r = fn(...args);
    return { args, out: r === undefined ? null : r };
  });
}

// The spec's (tests/e2e/cc-parity-2.1.336-search-found-files.spec.ts).
const GLOB_FILES = [
  "lib/shared/cron.ts",
  "lib/shared/schedule-due.ts",
  "lib/shared/schedule-form.ts",
  "lib/shared/schedule-skip.ts",
  "lib/server/scheduler.ts",
  "lib/server/scheduler-store.ts",
  "components/schedule/ScheduleForm.tsx",
  "app/schedule/page.tsx",
  "tests/unit/cron.test.ts",
  "/etc/cron.d/system-job",
];
const ok = (content, found) => ({ content, isError: false, found });
const glob = { pattern: "**/*{cron,schedul}*" };
const grep = { pattern: "nextFireAfter" };
const ROOT = "/repo";
const WEB = "/repo/packages/web";
const twelve = Array.from({ length: 12 }, (_, i) => `/repo/src/mod${i}/index.ts`);
const eight = twelve.slice(0, 8);

const SPEC_GLOB = ok(GLOB_FILES.join("\n"), { numFiles: GLOB_FILES.length, filenames: GLOB_FILES, truncated: false });
const SPEC_GREP = ok("Found 3 files", {
  mode: "files_with_matches",
  numFiles: 3,
  filenames: ["lib/shared/cron.ts", "lib/server/scheduler.ts", "tests/unit/cron.test.ts"],
});
const SPEC_COUNT = ok("lib/shared/cron.ts:9", { mode: "count", numFiles: 3, filenames: [], numMatches: 15 });

record(
  "toolCall",
  (name, input, result, cwd, agentCwd, showAll) => {
    const root = draw(toolCall(name, input, result), cwd, agentCwd, showAll);
    const cards = byTestId(root, "tool-call");
    if (cards.length !== 1) throw new Error(`${cards.length} cards`);
    return found(cards[0]);
  },
  [
    // The spec's three rows, the Glob's before and after "Show 2 more".
    ["Glob", glob, SPEC_GLOB, ROOT, null, false],
    ["Glob", glob, SPEC_GLOB, ROOT, null, true],
    ["Grep", grep, SPEC_GREP, ROOT, null, false],
    ["Grep", { ...grep, output_mode: "count" }, SPEC_COUNT, ROOT, null, false],
    // No workspace: every path is text.
    ["Glob", glob, SPEC_GLOB, null, null, false],
    // Absolute paths inside and outside the root, a Windows root.
    ["Glob", glob, ok("", { numFiles: 3, filenames: ["/repo/src/a.ts", "/repo", "/repository/b.ts"] }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 2, filenames: ["c:\\repo\\src\\a.ts", "D:\\other\\b.ts"] }), "C:\\Repo", null, false],
    // The row's folder (U21p11a): relative paths resolve against it.
    [
      "Grep",
      grep,
      ok("", { numFiles: 5, filenames: ["src/index.ts", "../shared/x.ts", "/repo/README.md", "/elsewhere/a.ts", "../../../up.ts"] }),
      ROOT,
      WEB,
      false,
    ],
    ["Grep", grep, ok("", { numFiles: 1, filenames: ["src/index.ts"] }), ROOT, ROOT, false],
    // Twelve kept of twenty: "Show 4 more", then every path, "and 8 more
    // not listed" and "Show fewer".
    ["Glob", glob, ok("", { numFiles: 20, filenames: twelve, truncated: true }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 20, filenames: twelve, truncated: true }), ROOT, null, true],
    // Eight kept of nine: no toggle, "and 1 more not listed" at once.
    ["Glob", glob, ok("", { numFiles: 9, filenames: eight }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 8, filenames: eight }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 9, filenames: twelve.slice(0, 9) }), ROOT, null, false],
    // Counted over what was kept, as JS prints the difference.
    ["Grep", grep, ok("", { numFiles: 10.5, filenames: ["a.ts", "b.ts", "c.ts"] }), ROOT, null, false],
    // The label's other wordings.
    ["Glob", glob, ok("", { numFiles: 100, filenames: ["a.ts"], totalMatches: 312, countIsComplete: false }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 1, filenames: ["a.ts"] }), ROOT, null, false],
    ["Glob", glob, ok("No files found", { numFiles: 0, filenames: [] }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 2, filenames: ["a.ts", "b.ts"], timedOut: true }), ROOT, null, false],
    ["Grep", { ...grep, output_mode: "content" }, ok("", { mode: "content", numFiles: 2, filenames: [], numLines: 8 }), ROOT, null, false],
    ["Grep", { ...grep, output_mode: "content" }, ok("", { mode: "content", numFiles: 2, filenames: [], numLines: 40, totalLines: 90 }), ROOT, null, false],
    ["Grep", grep, ok("", { numFiles: 40, filenames: ["a.ts"], totalFiles: 312 }), ROOT, null, false],
    ["Grep", grep, ok("No files found", { numFiles: 0, filenames: [] }), ROOT, null, false],
    // SDK 0.3.354: a new message stopped the search (`stoppedByMessage`, set
    // with `timedOut`; `readSearchFound` keeps it only then), noted next to
    // the count, and not on a failed call.
    ["Grep", grep, ok("", { mode: "files_with_matches", numFiles: 2, filenames: ["a.ts", "b.ts"], timedOut: true, stoppedByMessage: true }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 1, filenames: ["x"], timedOut: true, stoppedByMessage: true }), ROOT, null, false],
    ["Grep", { ...grep, output_mode: "count" }, ok("", { mode: "count", numFiles: 0, filenames: [], numMatches: 0, timedOut: true, stoppedByMessage: true }), ROOT, null, false],
    ["Glob", glob, ok("", { numFiles: 0, filenames: [], stoppedByMessage: true }), ROOT, null, false],
    ["Glob", glob, { content: "boom", isError: true, found: { numFiles: 1, filenames: ["a.ts"], timedOut: true, stoppedByMessage: true } }, ROOT, null, false],
    // Only a finished Grep / Glob: not an error, not running, no other tool.
    ["Glob", glob, { content: "boom", isError: true, found: { numFiles: 1, filenames: ["a.ts"] } }, ROOT, null, false],
    ["Glob", glob, null, ROOT, null, false],
    ["Read", { file_path: "/repo/a.ts" }, ok("x", { numFiles: 1, filenames: ["a.ts"] }), ROOT, null, false],
    ["Grep", grep, ok("Found 0 files"), ROOT, null, false],
  ],
);

record(
  "taskBlock",
  (calls) => {
    const innerMessages = [
      {
        uuid: "sub-1",
        role: "assistant",
        blocks: calls.map(([name, input, result], i) => ({ kind: "tool_use", id: `toolu_S${i}`, name, input, result })),
      },
    ];
    const el = createElement(TaskBlock, {
      toolUseId: "toolu_T",
      input: { description: "Find the scheduler", prompt: "Look", subagent_type: "Explore" },
      result: { content: "Done" },
      innerMessages,
      defaultOpen: true,
    });
    const root = draw(el, ROOT, null, false);
    return byTestId(root, "tool-call").map(found);
  },
  [[[["Grep", grep, SPEC_GREP], ["Glob", glob, SPEC_GLOB], ["Grep", { ...grep, output_mode: "count" }, SPEC_COUNT]]]],
);

record(
  "styles",
  (which) => {
    if (which === "column") {
      const src = readFileSync(join(repo, "components/chat/AssistantMessage.tsx"), "utf8");
      const m = src.match(/"(space-y-1 text-\[length:var\(--chat-text\)\][^"]*)"/);
      if (!m) throw new Error("AssistantMessage.tsx: no message column classes");
      return { tag: "div", class: m[1] };
    }
    const root = draw(toolCall("Glob", glob, ok("", { numFiles: 20, filenames: [...twelve.slice(0, 9), "/etc/x"] })), ROOT, null, false);
    const ul = byTestId(root, "tool-call-found-files")[0];
    const pick = (n) => ({ tag: n.tag, class: n.attrs.class ?? "" });
    const link = byTestId(root, "tool-call-found-file")[0];
    const items = elements(ul);
    switch (which) {
      case "count":
        return pick(byTestId(root, "tool-call-found-count")[0]);
      case "stopped": {
        const r = draw(toolCall("Grep", grep, ok("", { numFiles: 1, filenames: ["a.ts"], timedOut: true, stoppedByMessage: true })), ROOT, null, false);
        return pick(byTestId(r, "tool-call-found-stopped")[0]);
      }
      case "list":
        return pick(ul);
      case "linkItem":
        return pick(items.find((li) => elements(li)[0] === link));
      case "link":
        return pick(link);
      case "linkHead":
        return pick(elements(link)[0]);
      case "linkTail":
        return pick(elements(link)[1]);
      case "plain": {
        const showAll = draw(toolCall("Glob", glob, ok("", { numFiles: 2, filenames: ["/etc/x"] })), ROOT, null, false);
        return pick(byTestId(showAll, "tool-call-found-file-plain")[0]);
      }
      case "unlisted": {
        const r = draw(toolCall("Glob", glob, ok("", { numFiles: 2, filenames: ["a.ts"] })), ROOT, null, false);
        return pick(byTestId(r, "tool-call-found-unlisted")[0]);
      }
      case "moreItem":
        return pick(items.find((li) => elements(li)[0]?.attrs["data-testid"] === "tool-call-found-more"));
      case "more":
        return { ...pick(byTestId(root, "tool-call-found-more")[0]), type: byTestId(root, "tool-call-found-more")[0].attrs.type };
      default:
        throw new Error(`styles: no ${which}`);
    }
  },
  ["count", "stopped", "list", "linkItem", "link", "linkHead", "linkTail", "plain", "unlisted", "moreItem", "more", "column"].map((w) => [w]),
);

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
