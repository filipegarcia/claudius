#!/usr/bin/env node
// Golden fixture for the reply's inline-code file links (U21p11, CC 2.1.335):
// which single-backtick spans components/chat/Markdown.tsx's `InlineCode`
// (:40-68) turns into a link to the Files page, and the link it draws.
//
//   lib/client/file-paths.ts   looksLikeFilePath, parseLineSuffix
//   components/chat/Markdown.tsx `Markdown` inside lib/client/
//     file-link-context.ts's `FileLinkProvider`, drawn by react-dom/server's
//     `renderToStaticMarkup` (a load hook compiles the `.tsx` with the repo's
//     `typescript`, `jsx: react-jsx`, as tool-cards-golden.mjs does)
//
//   node rust/scripts/inline-code-link-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` and extensionless imports, twice; both
// recordings must agree byte for byte.
//
// Sections (each a list of `{ args, out }`):
//   looksLikeFilePath: args `[s]`, out the boolean.
//   parseLineSuffix:   args `[s]`, out `{ path, line?, col? }` (a missing
//                      line or column is left out, as the TS leaves it).
//   inlineCode:        args `[text, cwd, agentCwd]`: the reply "`text`" drawn
//                      under `FileLinkProvider value={{ workspaceId: "ws1",
//                      cwd, agentCwd }}`. out is null when the span is plain
//                      `<code>`, else the `<a>`'s `{ href, title, text }`
//                      (`text` is what the link shows).
//   styles:            the classes of the drawn link and of a plain code span,
//                      and whether the link opens in another window (`target`).
//   linkCwdByMessage:  args `[uuids, markers]` (U21p11a): lib/client/
//                      link-cwd.ts's `linkCwdByMessage`; a marker is
//                      `[afterUuid, cwd]`, or `[afterUuid]` for one with no
//                      `cwd` (`undefined`). out is what MessageList reads for
//                      each uuid, in order: `linkCwds.get(uuid) ?? null`.
//   rows:              args `[rows, markers, cwd]` (U21p11a): a transcript's
//                      rows `[uuid, snippets]`, each row's markdown snippets
//                      drawn under the `FileLinkProvider` MessageList gives
//                      that row (:243-252, :704-705, copied below: the
//                      folder `linkCwdByMessage` gives it, as `agentCwd`).
//                      out is each row's `{ uuid, agentCwd, spans }`, a span
//                      null unless it draws a same-window link, else that
//                      `<a>`'s `{ href, title }`.
// The file is ASCII, every other code unit written as a `\u` escape.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/inline_code_link_golden.json
// and replayed by app/crates/claudius-chat/tests/inline_code_link_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/inline_code_link_golden.json");

if (!process.env.INLINE_CODE_LINK_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "inline-code-link-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: root,
            TZ: "UTC",
            NODE_ENV: "production",
            INLINE_CODE_LINK_GOLDEN_CHILD: root,
          },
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

const ROOT_DIR = process.env.INLINE_CODE_LINK_GOLDEN_CHILD;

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
    const js = ts.transpileModule(readFileSync(fileURLToPath(url), "utf8"), {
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

const { looksLikeFilePath, parseLineSuffix } = await import(join(repo, "lib/client/file-paths.ts"));
const { FileLinkProvider } = await import(join(repo, "lib/client/file-link-context.ts"));
const { linkCwdByMessage } = await import(join(repo, "lib/client/link-cwd.ts"));
const { Markdown } = await import(join(repo, "components/chat/Markdown.tsx"));
const { createElement } = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");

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

/** The reply "`text`" drawn under the provider: its one `<a>` or `<code>`. */
function draw(text, cwd, agentCwd) {
  if (text.includes("`")) throw new Error(`a case holds a backtick: ${text}`);
  const value = { workspaceId: "ws1", cwd, agentCwd };
  const html = renderToStaticMarkup(createElement(FileLinkProvider, { value }, createElement(Markdown, null, `\`${text}\``)));
  const root = parse(html);
  const links = all(root, (n) => n.tag === "a");
  const codes = all(root, (n) => n.tag === "code");
  if (links.length + codes.length !== 1) throw new Error(`${JSON.stringify(text)}: ${html}`);
  return links[0] ?? codes[0];
}

// ------------------------------------------------------------------- cases

const sections = {};
function section(name, fn, cases) {
  sections[name] = cases.map((args) => {
    const r = fn(...JSON.parse(JSON.stringify(args)));
    return { args, out: r === undefined ? null : r };
  });
}

const LONG = "x".repeat(197);
const PATHS = [
  // The spec's case and its neighbours.
  "README.md",
  "README.md:84",
  "src/a.ts",
  "src/a.ts:42",
  "src/a.ts:42:7",
  "src/a.ts:42:7:9",
  "src/a.ts:10-20",
  "src/a.ts#L42",
  "src/a.ts#L42C7",
  "src/a.ts#L10-L20",
  "src/a.ts#L10C2-L20C9",
  "src/a.ts#L42-",
  "src/a.ts#L",
  "src/a.ts#Lx",
  "src/a.ts:0",
  "src/a.ts:10000000",
  "src/a.ts:10000001",
  "src/a.ts:99999999",
  "src/a.ts:123456789012",
  "src/a.ts:42:0",
  "a.ts:1:2",
  // Absolute, Windows and file:// spellings.
  "/repo/src/a.ts",
  "/repo/src/a.ts:5",
  "/elsewhere/a.ts",
  "/repo",
  "C:\\repo\\a.ts",
  "C:\\Repo\\src\\a.ts:3",
  "C:/repo/a.ts",
  "c:/REPO/a.ts#L9",
  "C:a.ts",
  "file:///repo/a.ts",
  "file:///repo/a.ts:12",
  "file:///C:/repo/a.ts",
  "file://host/share/a.ts",
  "file:///repo/caf%C3%A9.ts",
  // Relative spellings.
  "./a.ts",
  ".//a.ts",
  "../a.ts",
  "../shared/x.ts",
  "../../../etc/hosts.sh",
  "index.ts",
  "a..ts",
  "a.ts/",
  "x.d.ts",
  ".env",
  "a.",
  "Makefile",
  ".gitignore",
  "my%20file.ts",
  "src/__init__.py",
  "src/__tests__/a.test.ts",
  // Extensions, any case.
  "a.TS",
  "a.Ts",
  "page.mdx",
  "docs/README.markdown",
  "notes.txt",
  "tsconfig.jsonc",
  "ci.yml",
  "ci.yaml",
  "Cargo.toml",
  "setup.ini",
  "Cargo.lock",
  "a.tsx",
  "a.jsx",
  "a.mjs",
  "a.cjs",
  "a.scss",
  "a.sass",
  "a.less",
  "a.htm",
  "a.html",
  "a.xml",
  "a.svg",
  "a.png",
  "a.jpg",
  "a.jpeg",
  "a.gif",
  "a.webp",
  "a.avif",
  "a.ico",
  "a.bmp",
  "a.pdf",
  "a.py",
  "a.rb",
  "a.go",
  "a.rs",
  "A.java",
  "a.kt",
  "a.swift",
  "a.c",
  "a.h",
  "a.cc",
  "a.cpp",
  "a.hpp",
  "a.cs",
  "a.php",
  "a.sh",
  "a.bash",
  "a.zsh",
  "a.sql",
  "schema.prisma",
  "a.graphql",
  "a.gql",
  "a.vue",
  "a.svelte",
  "a.astro",
  "a.wasm",
  "a.tsv",
  "a.json5",
  "a.mdxx",
  // What sits in backticks and is not a path.
  "https://example.com/a.ts",
  "vscode://file/a.ts",
  "mailto:a.ts",
  "@scope/pkg.js",
  "~/notes.md",
  "{{VERSION}}.md",
  "npm run build.sh",
  "foo().ts",
  "a b.ts",
  "a\tb.ts",
  "a\u00a0b.ts",
  "a\u3000b.ts",
  "a\u2028b.ts",
  "a\ufeffb.ts",
  "a,b.ts",
  "a;b.sh",
  "a|b.ts",
  "a*b.ts",
  "a?.ts",
  "a'b.ts",
  'a"b.ts',
  "$HOME/a.sh",
  "!a.sh",
  "[a].ts",
  "<a>.ts",
  "a:b.ts",
  "a#b.ts",
  "a&b.ts",
  ":42",
  "#L5",
  "",
  // Length: at most 200 UTF-16 code units once the suffix is off.
  `${LONG}.ts`,
  `${LONG}x.ts`,
  `${LONG}.ts:42`,
  `${"x".repeat(195)}\ud83d\ude00.ts`,
  `${"x".repeat(196)}\ud83d\ude00.ts`,
  // Non-ASCII.
  "caf\u00e9.ts",
  "\u65e5\u672c/\u30d5\u30a1\u30a4\u30eb.md:3",
  "\ud83d\ude00.ts",
  "a.\u017fh",
];

section("looksLikeFilePath", (s) => looksLikeFilePath(s), PATHS.map((s) => [s]));

section(
  "parseLineSuffix",
  (s) => parseLineSuffix(s),
  [
    ...PATHS,
    ":1:2",
    ":1-2",
    "::1:2",
    "1:2",
    "a1:2",
    "a:1:2:3",
    "a:1-2:3",
    "a:1:2-3",
    "a.ts#L10:5",
    "a.ts:10#L5",
    "x#L1-L2:3",
    "#L5:3",
    "a#L1#L2",
    "a#L1-#L2",
    "#L1-5",
    "a:007",
    "a#L007C08",
  ].map((s) => [s]),
);

const REPO = "/repo";
const WEB = "/repo/packages/web";
section(
  "inlineCode",
  (text, cwd, agentCwd) => {
    const el = draw(text, cwd, agentCwd);
    if (el.tag === "code") return null;
    return { href: el.attrs.href ?? null, title: el.attrs.title ?? null, text: textOf(el) };
  },
  [
    ...PATHS.filter((s) => s !== "").map((s) => [s, REPO, null]),
    ["README.md:84", REPO, REPO],
    ["README.md:84", "/repo/", null],
    ["README.md:84", "", null],
    ["/repo/README.md:84", "", null],
    ["index.ts", REPO, WEB],
    ["index.ts:42", REPO, WEB],
    ["../shared/x.ts#L3", REPO, WEB],
    ["../../../etc/hosts.sh", REPO, WEB],
    ["/repo/a.ts", REPO, WEB],
    ["./a.ts", REPO, `${WEB}/`],
    ["C:\\Repo\\src\\a.ts:3", "C:\\repo", null],
    ["c:/REPO/a.ts#L9", "C:\\repo", null],
    ["file:///C:/repo/a.ts", "C:/repo", null],
    ["a.ts", "C:\\repo", "C:\\repo\\sub"],
    ["\u65e5\u672c/\u30d5\u30a1\u30a4\u30eb.md:3", "/\u30ea\u30dd", null],
  ],
);

section(
  "styles",
  (which) => {
    const el = draw(which === "link" ? "README.md:84" : "npm run build", REPO, null);
    return { tag: el.tag, class: el.attrs.class ?? null, dir: el.attrs.dir ?? null, target: el.attrs.target ?? null };
  },
  [["link"], ["code"]],
);

// U21p11a: the folder each row's links resolve against.
const toMarkers = (markers) =>
  markers.map(([afterUuid, ...cwd]) => (cwd.length === 0 ? { afterUuid } : { afterUuid, cwd: cwd[0] }));

section(
  "linkCwdByMessage",
  (uuids, markers) => {
    const linkCwds = linkCwdByMessage(uuids, toMarkers(markers));
    return uuids.map((id) => linkCwds.get(id) ?? null);
  },
  [
    [["u1", "a1", "u2", "a2"], []],
    [["u1", "a1", "u2", "a2"], [["a1", WEB]]],
    [["u1", "a1", "u2", "a2"], [[null, WEB]]],
    [["u1", "a1", "u2", "a2"], [["older", WEB]]],
    [["u1", "a1", "u2", "a2"], [[null, WEB], ["older", "/repo/docs"]]],
    [["u1", "a1", "u2", "a2"], [["older", "/repo/docs"], ["a1", WEB]]],
    [["u1", "a1", "u2", "a2", "u3", "a3"], [["a1", WEB], ["a2", "/repo/docs"]]],
    [["u1", "a1", "u2", "a2", "u3", "a3"], [["a2", "/repo/docs"], ["a1", WEB]]],
    [["u1", "a1", "u2", "a2"], [["a1", WEB], ["a1", "/repo/docs"]]],
    [["u1", "a1", "u2", "a2"], [["a1", WEB], ["a1"]]],
    [["u1", "a1", "u2", "a2"], [["a1"], ["a1", WEB]]],
    [["u1", "a1", "u2", "a2"], [["a1"]]],
    [["u1", "a1", "u2", "a2"], [["a1", WEB], ["a2", null]]],
    [["u1", "a1", "u2", "a2"], [["older", WEB], ["older2"]]],
    [["u1", "a1", "u2", "a2"], [["older", WEB], [null, null]]],
    [["u1", "a1", "u2", "a2"], [["a2", WEB]]],
    [["u1", "a1", "u2", "a2"], [["a1", REPO]]],
    [["u1", "a1", "u2", "a2"], [["a1", `${WEB}/`]]],
    [["u1", "a1", "u1", "a2"], [["a1", WEB]]],
    [["a1", "u1", "a1", "u2"], [["u1", WEB]]],
    [[], [["a1", WEB]]],
    [["", "a1", "u2"], [["", WEB]]],
    [["u1", "a1", "u2", "a2"], [["a1", "/repo/caf\u00e9"]]],
  ],
);

const SPANS = [
  "`index.ts:3`",
  "`../shared/x.ts#L2`",
  "`/repo/README.md`",
  "`npm run build`",
  "[guide](guide.md#L4)",
  "[up](../../../etc/hosts.sh)",
];
/** A row's snippet drawn under `value`: its same-window `<a>`, if any. */
function drawSpan(snippet, value) {
  const html = renderToStaticMarkup(createElement(FileLinkProvider, { value }, createElement(Markdown, null, snippet)));
  const a = all(parse(html), (n) => n.tag === "a")[0];
  if (!a || a.attrs.target !== undefined) return null;
  return { href: a.attrs.href ?? null, title: a.attrs.title ?? null };
}
section(
  "rows",
  (rows, markers, cwd) => {
    const cwdMarkers = toMarkers(markers);
    // MessageList.tsx:237-252, the workspace's link and one per marker's folder.
    const fileLink = { workspaceId: "ws1", cwd };
    const linkCwds = linkCwdByMessage(
      rows.map(([uuid]) => uuid),
      cwdMarkers,
    );
    const fileLinkByCwd = new Map();
    for (const c of cwdMarkers) fileLinkByCwd.set(c.cwd, { ...fileLink, agentCwd: c.cwd });
    return rows.map(([uuid, snippets]) => {
      // MessageList.tsx:704-705.
      const rowCwd = linkCwds.get(uuid) ?? null;
      const rowFileLink = (rowCwd !== null ? fileLinkByCwd.get(rowCwd) : undefined) ?? fileLink;
      return { uuid, agentCwd: rowCwd, spans: snippets.map((s) => drawSpan(s, rowFileLink)) };
    });
  },
  [
    [
      [["u1", SPANS], ["a1", SPANS], ["u2", SPANS], ["a2", SPANS], ["u3", SPANS], ["a3", SPANS]],
      [["a1", WEB], ["a2", "/repo/docs"]],
      REPO,
    ],
    [[["u1", SPANS], ["a1", SPANS]], [], REPO],
    [[["u1", SPANS], ["a1", SPANS], ["u2", SPANS]], [["older", WEB]], REPO],
    [[["u1", SPANS], ["a1", SPANS], ["u2", SPANS], ["a2", SPANS]], [["a1", WEB], ["a2", REPO]], REPO],
    [
      [["u1", SPANS], ["a1", SPANS], ["u2", SPANS], ["a2", SPANS], ["u3", SPANS]],
      [["a1", WEB], ["a2", null], ["u3"]],
      REPO,
    ],
    [[["u1", SPANS], ["a1", SPANS], ["u2", SPANS]], [["u1", `${WEB}/`]], "/repo/"],
    [[["u1", SPANS], ["a1", SPANS], ["u2", SPANS]], [["u1", "/elsewhere"]], REPO],
  ],
);

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
