// The pages' single-line text boxes in headless Chromium, on a static page
// (no dev server): `node --test rust/scripts/text-inputs-chromium.test.mjs`.
// The Settings page's are settings-inputs-chromium.test.mjs's; these are the
// other pages' (U21p13n). Each box is the TS's markup, class for class from
// the page or component (picked from the source, so a change there shows
// here), inside the ancestors that set its inherited size, face or line,
// over the compiled globals.css and the bundled Geist / Geist Mono. The
// numbers are the ones the native pages' tests pin (each crate's
// `text_boxes` test).
//
// A box's height is its border, its padding and its line: `text-xs` sets a
// 16 px line and `text-sm` a 20 px one (Tailwind v4's unitless
// `calc(1 / 0.75)`, `calc(1.25 / 0.875)`), while `text-[11px]` sets only the
// size and inherits the page's 1.5 (preflight's `html { line-height: 1.5 }`;
// no ancestor of these boxes sets another), so `px-2 py-1 text-[11px]` is
// 1 + 4 + 16.5 + 4 + 1 = 26.5 px. A bare `<input>` in a box of its own (the
// Assets search, the branch filter, the console prompt, the model search) is
// one line tall; the box around it is measured instead.
import assert from "node:assert/strict";
import { readFileSync, realpathSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withPage } from "./clamp-chromium.mjs";

const SOURCES = {
  agents: "app/[workspaceId]/agents/page.tsx",
  memory: "app/[workspaceId]/memory/page.tsx",
  skills: "app/[workspaceId]/skills/page.tsx",
  hooks: "app/[workspaceId]/hooks/page.tsx",
  limits: "components/cost/LimitsPanel.tsx",
  usage: "app/usage/page.tsx",
  sessions: "app/[workspaceId]/sessions/page.tsx",
  session: "app/[workspaceId]/sessions/[id]/page.tsx",
  assets: "app/[workspaceId]/assets/page.tsx",
  files: "app/[workspaceId]/files/page.tsx",
  findFile: "components/files/FindInFile.tsx",
  findFolder: "components/files/FindInFolder.tsx",
  branches: "components/git/BranchSwitcher.tsx",
  console: "components/git/GitConsole.tsx",
  keybindings: "app/[workspaceId]/keybindings/page.tsx",
  mcp: "app/[workspaceId]/mcp/page.tsx",
  todos: "components/panels/widgets/AddTodosForm.tsx",
  permissions: "app/[workspaceId]/permissions/page.tsx",
  plugins: "app/plugins/page.tsx",
  releaseNotes: "app/release-notes/page.tsx",
  schedule: "app/[workspaceId]/schedule/page.tsx",
  cron: "components/schedule/CronEditor.tsx",
  models: "components/panels/widgets/ModelPicker.tsx",
  workspace: "app/[workspaceId]/workspace/page.tsx",
  wsForm: "components/workspaces/WorkspaceForm.tsx",
  dirPicker: "components/workspaces/DirectoryPicker.tsx",
  welcome: "components/welcome/WelcomeSplash.tsx",
};
const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const S = Object.fromEntries(Object.entries(SOURCES).map(([k, p]) => [k, read(p)]));
const pick = (source, re) => {
  const m = source.match(re);
  if (!m) throw new Error(`no match for ${re}`);
  return m[1];
};
const after = (source, from) => {
  const a = source.indexOf(from);
  if (a < 0) throw new Error(`no ${from}`);
  return source.slice(a);
};

const searchBox = (aria) => new RegExp(`aria-label="${aria}"\\s+className="([^"]+)"`);
const placeholder = (text) => new RegExp(`placeholder="${text}"[\\s\\S]*?className="([^"]+)"`);
const mcpForm = after(S.mcp, "function AddServerForm(");

// A page's search icon and clear button (U21p13n3).
const searchIcon = (source) => pick(source, /<Search className="(pointer-events-none absolute left-2\.5 [^"]+)"/);
const clearButton = (source) => pick(source, /aria-label="Clear search"\s+className="([^"]+)"/);

const C = {
  agents: pick(S.agents, searchBox("Search agents")),
  skills: pick(S.skills, searchBox("Search skills")),
  hooksSearch: pick(S.hooks, searchBox("Search hooks")),
  // page.tsx:612 (the matcher) and :776 (the timeout).
  hooksMono: pick(S.hooks, /placeholder=\{HOOK_EVENTS\.find[^\n]*\n\s*className="([^"]+)"/),
  hooksSans: pick(after(S.hooks, '<Field label="Timeout (seconds)">'), /className="([^"]+)"/),
  // page.tsx:588-619, :658-677: the form's Event, Handler type and Method
  // selects, the URL beside the Method.
  hooksEvent: pick(after(S.hooks, '<Field label="Event">'), /className="([^"]+)"/),
  hooksType: pick(after(S.hooks, '<Field label="Handler type">'), /className="([^"]+)"/),
  hooksUrl: pick(after(S.hooks, '<Field label="URL">'), /className="([^"]+)"/),
  hooksMethod: pick(after(S.hooks, '<Field label="Method">'), /className="([^"]+)"/),
  limits: pick(S.limits, placeholder("0 \\(disabled\\)")),
  // usage page.tsx:946 (a label) and :1023 (a mono field).
  usageSans: pick(S.usage, /className="(w-full rounded-md border border-\[var\(--border\)\] bg-\[var\(--panel\)\] px-2 py-1 text-xs [^"]+)"/),
  usageKind: pick(after(S.usage, "value={addKind}"), /className="([^"]+)"/),
  usageMono: pick(S.usage, /className="(w-full rounded-md border border-\[var\(--border\)\] bg-\[var\(--panel\)\] px-2 py-1 font-mono text-xs [^"]+)"/),
  sessions: pick(S.sessions, searchBox("Search sessions")),
  rename: pick(S.session, /setRenaming\(false\);\s*\}\}\s*className="([^"]+)"/),
  assetsBar: pick(S.assets, /<div className="([^"]+)">\s*\{\(\["all", "image", "file"\]/),
  assetsBox: pick(S.assets, /<div className="(ml-auto flex items-center gap-1\.5 [^"]+)">\s*<Search/),
  assetsInput: pick(S.assets, placeholder("hash prefix or session id")),
  files: pick(S.files, searchBox("Search files")),
  findFile: pick(S.findFile, searchBox("Find in file")),
  findFolder: pick(S.findFolder, searchBox("Find in folder")),
  branchRow: pick(S.branches, /<div className="([^"]+)">\s*<GitBranch className/),
  branchInput: pick(S.branches, placeholder("Search branches\u2026")),
  branchButton: pick(after(S.branches, 'placeholder="Search branches'), /<button[\s\S]*?className="([^"]+)"/),
  consoleForm: pick(S.console, /data-testid="git-console-prompt"\s+className="([^"]+)"/),
  consoleDollar: pick(S.console, /aria-hidden\s+className="([^"]+)"/),
  consoleInput: pick(S.console, /data-testid="git-console-prompt-input"\s+className="([^"]+)"/),
  consoleSubmit: pick(S.console, /data-testid="git-console-prompt-submit"\s+className="([^"]+)"/),
  keybinding: pick(S.keybindings, /<input[\s\S]*?className="([^"]+)"/),
  mcp: pick(mcpForm, /<input[\s\S]*?className="([^"]+)"/),
  mcpScope: pick(mcpForm, /<select[\s\S]*?className="([^"]+)"/),
  todos: pick(S.todos, /className=\{cn\(\s*"([^"]+)"/),
  permissions: pick(S.permissions, placeholder("add rule")),
  pluginOption: pick(S.plugins, /type="number"[\s\S]*?className="([^"]+)"/),
  pluginInstall: pick(S.plugins, placeholder("frontend-design@claude-plugins-official")),
  pluginMarketplace: pick(S.plugins, /data-testid="marketplace-name-input"[\s\S]*?className="([^"]+)"/),
  // page.tsx:1366-1408: the marketplace add form, its kind select, its
  // source and Add.
  marketForm: pick(after(S.plugins, "if (!name.trim() || !ref.trim() || refLint || nameLint) return;"), /className="([^"]+)"/),
  marketKind: pick(S.plugins, /data-testid="marketplace-kind-select"\s+className="([^"]+)"/),
  marketSource: pick(S.plugins, /data-testid="marketplace-source-input"\s+className="([^"]+)"/),
  marketAdd: pick(S.plugins, /data-testid="marketplace-add-button"\s+className="([^"]+)"/),
  // page.tsx:1095-1100: an enum option's select.
  pluginEnum: pick(after(S.plugins, '} else if (o.type === "enum") {'), /className="([^"]+)"/),
  pluginCatalog: pick(S.plugins, placeholder("Search by name, description, marketplace\u2026")),
  releaseNotes: pick(S.releaseNotes, /data-testid="release-notes-search"\s+className="([^"]+)"/),
  scheduleName: pick(S.schedule, placeholder("Daily build status")),
  scheduleCwd: pick(S.schedule, placeholder("\\(default: server cwd\\)")),
  scheduleEffort: pick(after(S.schedule, 'data-testid="schedule-effort-select"'), /className="([^"]+)"/),
  cron: pick(S.cron, /"(w-full rounded-md border bg-\[var\(--panel-2\)\][^"]+)"/),
  modelsPanel: pick(S.models, /className="(fixed z-50 [^"]+)"/),
  modelsWrap: pick(S.models, /<div className="([^"]+)">\s*<label className="[^"]+">\s*<Search/),
  modelsLabel: pick(S.models, /<label className="([^"]+)">\s*<Search className="h-3 w-3 shrink-0/),
  modelsInput: pick(S.models, /data-testid="model-picker-search"[\s\S]*?className="([^"]+)"/),
  wsName: pick(S.workspace, placeholder("Claudius")),
  wsRoot: pick(S.workspace, placeholder("/Users/you/projects/claudius")),
  wsSearch: pick(S.workspace, searchBox("Search settings")),
  formName: pick(S.wsForm, placeholder("Claudius")),
  formRoot: pick(S.wsForm, placeholder("/Users/you/projects/claudius")),
  // WorkspaceForm.tsx:510, :532-535, :551-554: the Model button and the
  // mode and agent selects.
  formModel: pick(S.wsForm, /aria-expanded=\{showModelPicker\}\s+className="([^"]+)"/),
  formMode: pick(after(S.wsForm, '<Field label="Permission mode">'), /className="([^"]+)"/),
  formAgent: pick(after(S.wsForm, '<Field label="Agent">'), /className="([^"]+)"/),
  formBudget: pick(S.wsForm, placeholder("no cap")),
  formFallback: pick(S.wsForm, placeholder("none \\(e\\.g\\. claude-haiku-4-5\\)")),
  letter: pick(S.wsForm, /setLetter\(e\.target\.value\.slice\(0, 2\)\)\}\s*className="([^"]+)"/),
  newFolder: pick(S.dirPicker, /data-testid="directory-picker-new-folder-name"[\s\S]*?className="([^"]+)"/),
  welcome: pick(S.welcome, placeholder("Paste code here\u2026")),
};

const { compile: compileGlobals } = await import(import.meta.resolve("@tailwindcss/node"));
const { Scanner } = await import(import.meta.resolve("@tailwindcss/oxide"));
const globalsPath = fileURLToPath(new URL("../../app/globals.css", import.meta.url));
const globals = await compileGlobals(readFileSync(globalsPath, "utf8"), {
  base: dirname(globalsPath),
  onDependency: () => {},
});
const repo = realpathSync(fileURLToPath(new URL("../..", import.meta.url)));
const sources = Object.values(SOURCES).map((p) => {
  const [top, ...rest] = p.split("/");
  return { base: realpathSync(`${repo}/${top}`), pattern: rest.join("/").replace(/[[\]]/g, "\\$&"), negated: false };
});
const globalsCss = globals.build(new Scanner({ sources }).scan());
const fonts = new URL("../app/crates/claudius-gpui-theme/assets/fonts/", import.meta.url).href;
const FACES =
  [["Regular", 400], ["Medium", 500]]
    .map(([name, weight]) => `@font-face { font-family: "Geist"; src: url("${fonts}Geist-${name}.ttf"); font-weight: ${weight}; }`)
    .join("\n") + `\n@font-face { font-family: "Geist Mono"; src: url("${fonts}GeistMono-Regular.ttf"); font-weight: 400; }`;
// next/font/google's `.variable` classes on <html> (app/layout.tsx).
const NEXT_FONTS = `:root { --font-geist-sans: "Geist"; --font-geist-mono: "Geist Mono"; }`;

const input = (name, cls, value = "x") => `<input data-m="${name}" value="${value}" class="${cls}">`;
// A page header's search (agents, skills, hooks, sessions, files, the
// workspace page): `header ... text-xs` > `flex-1 px-3` > `relative mx-auto
// max-w-md` > the icon and the box.
const header = (name, cls) =>
  `<header class="flex h-9 items-center gap-3 px-4 text-xs"><div class="flex-1 px-3"><div class="relative mx-auto max-w-md">` +
  `<svg class="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2"></svg>${input(name, cls)}</div></div></header>`;
const svg = (cls) => `<svg class="${cls}"></svg>`;
const select = (name, cls, option, ...more) =>
  `<select data-m="${name}" class="${cls}">${[option, ...more].map((o) => `<option>${o}</option>`).join("")}</select>`;
const field = (child) => `<label class="block"><div class="mb-1 text-[10px] uppercase tracking-wide">L</div>${child}</label>`;

const CASES = [
  header("agents", C.agents),
  header("skills", C.skills),
  header("hooksSearch", C.hooksSearch),
  header("sessions", C.sessions),
  header("files", C.files),
  header("wsSearch", C.wsSearch),
  `<div class="grid grid-cols-3 gap-2"><label class="block">${input("hooksMono", C.hooksMono)}</label><label class="block">${input("hooksSans", C.hooksSans)}</label></div>`,
  `<label class="block"><div class="mb-1 text-[11px] font-medium">L</div>${input("limits", C.limits)}</label>`,
  `<div class="grid gap-2">${input("usageSans", C.usageSans)}${input("usageMono", C.usageMono)}</div>`,
  `<div class="flex items-center gap-3 text-xs"><span>t</span>${input("rename", C.rename)}<button>Save</button></div>`,
  `<div class="${C.assetsBar}"><button class="rounded-md border px-2 py-1">all</button><div data-m="assetsBox" class="${C.assetsBox}">${svg("h-3 w-3")}${input("assetsInput", C.assetsInput)}</div></div>`,
  `<div class="flex h-9 items-center gap-2 px-3 text-xs">${input("findFile", C.findFile)}</div>`,
  `<div class="flex h-9 items-center gap-2 px-3 text-xs"><div class="relative flex-1">${svg("absolute left-2.5 top-1/2 h-3.5 w-3.5")}${input("findFolder", C.findFolder)}</div></div>`,
  `<div class="w-80 rounded-lg border"><div data-m="branchRow" class="${C.branchRow}">${svg("h-3 w-3")}${input("branchInput", C.branchInput)}<button data-m="branchButton" class="${C.branchButton}">${svg("h-3 w-3")}</button></div></div>`,
  `<div class="flex flex-col border-t"><form data-m="consoleForm" class="${C.consoleForm}"><span data-m="consoleDollar" class="${C.consoleDollar}">$</span>${input("consoleInput", C.consoleInput)}<button data-m="consoleSubmit" class="${C.consoleSubmit}">${svg("h-3 w-3")}</button></form></div>`,
  `<div class="grid grid-cols-[180px_180px_1fr_auto] gap-2">${input("keybinding", C.keybinding)}</div>`,
  `<label class="block"><div class="mb-1 text-[10px] uppercase tracking-wide">L</div>${input("mcp", C.mcp)}</label>`,
  // A form's selects beside its fields: the MCP scope and name, the Usage
  // label and kind (each in a `<div>` with its label), the schedule's model
  // and effort.
  `<div class="grid grid-cols-1 gap-2 sm:grid-cols-3">${field(select("mcpScope", C.mcpScope, "project (.mcp.json)"))}${field(input("mcpName", C.mcp))}</div>`,
  `<div class="grid gap-2"><div>${input("usageLabel", C.usageSans)}</div><div>${select("usageKind", C.usageKind, "API key (pay-per-token)")}</div></div>`,
  `<div class="grid grid-cols-[minmax(0,1fr)_10rem] gap-3">${field(input("scheduleModel", C.scheduleCwd))}${field(select("scheduleEffort", C.scheduleEffort, "Default"))}</div>`,
  `<div class="mb-1 flex flex-col gap-1 rounded-md border p-2"><ul class="space-y-1"><li class="flex items-center gap-1"><span class="text-[10px]">1.</span>${input("todos", C.todos)}</li></ul></div>`,
  `<form class="flex items-center gap-1 pt-1">${input("permissions", C.permissions)}<button class="rounded-md p-1">${svg("h-3.5 w-3.5")}</button></form>`,
  `<div class="border-t px-3 py-2 text-[11px]"><div class="space-y-2"><div class="flex items-start justify-between gap-2"><div class="min-w-0">o</div>${input("pluginOption", C.pluginOption)}</div></div></div>`,
  `<div class="flex flex-wrap items-center gap-2">${input("pluginInstall", C.pluginInstall)}</div>`,
  // The marketplace add form: the name, the kind, the source and Add
  // (U21p13n1).
  `<div class="w-[600px]"><form class="${C.marketForm}">${input("pluginMarketplace", C.pluginMarketplace)}${select("marketKind", C.marketKind, "github", "url")}` +
    `${input("marketSource", C.marketSource)}<button data-m="marketAdd" class="${C.marketAdd}">${svg("h-3 w-3")}</button></form></div>`,
  `<div class="border-t px-3 py-2 text-[11px]"><div class="space-y-2"><div class="flex items-start justify-between gap-2"><div class="min-w-0">o</div>${select("pluginEnum", C.pluginEnum, "(default)", "fast", "safe")}</div></div></div>`,
  // The hooks form's selects beside its fields (U21p13n1).
  `<div class="grid grid-cols-1 gap-2 sm:grid-cols-3">${field(select("hooksEvent", C.hooksEvent, "PreToolUse", "UserPromptSubmit"))}${field(input("hooksMatcher", C.hooksMono))}` +
    `${field(select("hooksType", C.hooksType, "command", "http", "mcp_tool"))}</div>`,
  `<div class="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-[1fr_auto]">${field(input("hooksUrl", C.hooksUrl))}${field(select("hooksMethod", C.hooksMethod, "POST", "GET"))}</div>`,
  // The workspace form's mode and agent selects (U21p13n1).
  `<div class="grid grid-cols-1 gap-2 sm:grid-cols-2">${field(`<button data-m="formModel" class="${C.formModel}">${svg("h-3 w-3 shrink-0")}<span class="truncate">m</span></button>`)}` +
    `${field(select("formMode", C.formMode, "(auto \u2014 Claudius default)", "default", "acceptEdits", "plan", "bypassPermissions"))}</div>${field(select("formAgent", C.formAgent, "(default agent)"))}`,
  `<div class="relative min-w-[220px] flex-1">${svg("absolute left-2 top-1/2 h-3 w-3")}${input("pluginCatalog", C.pluginCatalog)}</div>`,
  `<div class="flex flex-col gap-4"><div class="relative">${svg("absolute left-2.5 top-1/2 h-3.5 w-3.5")}<input data-m="releaseNotes" type="search" value="x" class="${C.releaseNotes}"></div></div>`,
  `<label class="block">${input("scheduleName", C.scheduleName)}</label><label class="block">${input("scheduleCwd", C.scheduleCwd)}</label>`,
  `<div class="space-y-2">${input("cron", C.cron)}</div>`,
  `<div class="${C.modelsPanel}" style="position: static"><div class="${C.modelsWrap}"><label data-m="modelsLabel" class="${C.modelsLabel}">${svg("h-3 w-3 shrink-0")}${input("modelsInput", C.modelsInput)}</label></div></div>`,
  `<label class="block">${input("wsName", C.wsName)}</label><div class="flex gap-2">${input("wsRoot", C.wsRoot)}</div>`,
  `<label class="block">${input("formName", C.formName)}</label><div class="flex gap-2">${input("formRoot", C.formRoot)}</div>` +
    `<div class="grid grid-cols-2 gap-2">${input("formBudget", C.formBudget)}${input("formFallback", C.formFallback)}</div>` +
    `<div class="flex items-center gap-3"><div class="flex flex-col gap-1">${input("letter", C.letter)}</div></div>`,
  `<div class="flex items-center gap-2">${input("newFolder", C.newFolder)}<button class="rounded-md px-2.5 py-1 text-[11px]">Create</button></div>`,
  `<div class="flex gap-2">${input("welcome", C.welcome)}</div>`,
  // The searches' icons and clear buttons, class for class (U21p13n3):
  // the header's (a `relative mx-auto max-w-md` wrapper), find in folder's
  // (`relative flex-1`) and release notes' icon (`relative`).
  ...[
    ["agents", S.agents, "Search agents"],
    ["skills", S.skills, "Search skills"],
    ["hooks", S.hooks, "Search hooks"],
    ["memory", S.memory, "Search memory files"],
    ["sessions", S.sessions, "Search sessions"],
    ["files", S.files, "Search files"],
    ["ws", S.workspace, "Search settings"],
  ].map(
    ([name, source, aria]) =>
      `<header class="flex h-9 items-center gap-3 px-4 text-xs"><div class="flex-1 px-3"><div class="relative mx-auto max-w-md">` +
      `<svg data-m="${name}Icon" class="${searchIcon(source)}"></svg>${input(`${name}Box`, pick(source, searchBox(aria)))}` +
      `<button data-m="${name}Clear" class="${clearButton(source)}"><svg class="h-3 w-3"></svg></button></div></div></header>`,
  ),
  `<div class="flex h-9 items-center gap-2 px-3 text-xs"><div class="relative flex-1"><svg data-m="findFolderIcon" class="${searchIcon(S.findFolder)}"></svg>` +
    `${input("findFolderBox", C.findFolder)}<button data-m="findFolderClear" class="${clearButton(S.findFolder)}"><svg class="h-3 w-3"></svg></button></div></div>`,
  `<div class="flex flex-col gap-4"><div class="relative"><svg data-m="releaseNotesIcon" class="${searchIcon(S.releaseNotes)}"></svg>` +
    `<input data-m="releaseNotesBox" type="search" value="x" class="${C.releaseNotes}"></div></div>`,
].join("");

// Each `[data-m]` box: its border box, padding, border, radius, face, size,
// line and background (the token it resolves to).
async function measure(pg) {
  await pg.addStyleTag({ content: FACES + "\n" + NEXT_FONTS + "\n" + globalsCss });
  return await pg.evaluate(async (html) => {
    await document.fonts.load("400 16px Geist");
    await document.fonts.load("400 16px 'Geist Mono'");
    document.body.style.cssText = "margin: 0; padding: 0;";
    document.body.innerHTML = `<div style="width: 800px">${html}</div>`;
    const token = {};
    for (const v of ["--panel", "--panel-2", "--background"]) {
      const probe = document.createElement("div");
      probe.style.backgroundColor = `var(${v})`;
      document.body.appendChild(probe);
      token[getComputedStyle(probe).backgroundColor] = v.slice(2);
      probe.remove();
    }
    const out = {};
    for (const el of document.querySelectorAll("[data-m]")) {
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      const bg = s.backgroundColor;
      out[el.dataset.m] = {
        left: r.left,
        top: r.top,
        width: r.width,
        height: r.height,
        padding: [s.paddingTop, s.paddingRight, s.paddingBottom, s.paddingLeft].map(parseFloat),
        border: parseFloat(s.borderTopWidth),
        radius: parseFloat(s.borderTopLeftRadius),
        family: s.fontFamily.split(",")[0].replace(/"/g, "").trim(),
        size: parseFloat(s.fontSize),
        line: parseFloat(s.lineHeight),
        bg: token[bg] ?? (bg === "rgba(0, 0, 0, 0)" ? "transparent" : bg),
      };
    }
    return out;
  }, CASES);
}

const m = await withPage(measure);
if (process.env.TEXT_INPUTS_PRINT) console.log(JSON.stringify(m, null, 1));

// The boxes the native pages pin: (height, padding [top, right, bottom,
// left], radius, face, size, line, background), all with a 1 px border.
const MONO = "Geist Mono";
const SANS = "Geist";
const box = (height, padding, radius, family, size, line, bg) => ({ height, padding, radius, family, size, line, bg });
// `py-1 pl-8 pr-7 text-xs` on panel-2: 26 px, the text 33 px in.
const SEARCH = box(26, [4, 28, 4, 32], 6, SANS, 12, 16, "panel-2");
const EXPECT = {
  agents: SEARCH,
  skills: SEARCH,
  hooksSearch: SEARCH,
  sessions: SEARCH,
  files: SEARCH,
  wsSearch: SEARCH,
  // `px-2 py-1.5 [font-mono] text-xs`: 30 px.
  hooksMono: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  hooksSans: box(30, [6, 8, 6, 8], 6, SANS, 12, 16, "panel-2"),
  keybinding: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  mcp: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  scheduleCwd: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  wsRoot: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  formRoot: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  formBudget: box(30, [6, 8, 6, 8], 6, SANS, 12, 16, "panel-2"),
  formFallback: box(30, [6, 8, 6, 8], 6, MONO, 12, 16, "panel-2"),
  // `px-2 py-1.5 [font-mono] text-sm`: 34 px.
  scheduleName: box(34, [6, 8, 6, 8], 6, SANS, 14, 20, "panel-2"),
  cron: box(34, [6, 8, 6, 8], 6, MONO, 14, 20, "panel-2"),
  wsName: box(34, [6, 8, 6, 8], 6, SANS, 14, 20, "panel-2"),
  formName: box(34, [6, 8, 6, 8], 6, SANS, 14, 20, "panel-2"),
  // `px-3 py-1.5 text-sm`: 34 px (gpui-component's 32 px box and a border).
  welcome: box(34, [6, 12, 6, 12], 6, SANS, 14, 20, "panel-2"),
  // `px-2 py-1 font-mono text-sm`: 30 px.
  limits: box(30, [4, 8, 4, 8], 6, MONO, 14, 20, "panel-2"),
  // `px-2 py-1 [font-mono] text-xs`: 26 px.
  usageSans: box(26, [4, 8, 4, 8], 6, SANS, 12, 16, "panel"),
  usageMono: box(26, [4, 8, 4, 8], 6, MONO, 12, 16, "panel"),
  permissions: box(26, [4, 8, 4, 8], 6, MONO, 12, 16, "panel-2"),
  pluginInstall: box(26, [4, 8, 4, 8], 6, MONO, 12, 16, "panel-2"),
  // The marketplace name: `px-2 py-1 font-mono text-xs`, stretched by its
  // row (no `items-*`) to the kind select's 28 px (U21p13n1).
  pluginMarketplace: box(28, [4, 8, 4, 8], 6, MONO, 12, 16, "panel-2"),
  marketSource: box(28, [4, 8, 4, 8], 6, MONO, 12, 16, "panel-2"),
  letter: box(26, [4, 8, 4, 8], 6, MONO, 12, 16, "panel-2"),
  // `rounded-sm ... px-2 py-1 font-mono text-xs` on panel: 26 px.
  newFolder: box(26, [4, 8, 4, 8], 4, MONO, 12, 16, "panel"),
  // `py-1 pl-7 pr-2 text-xs`: 26 px.
  pluginCatalog: box(26, [4, 8, 4, 28], 6, SANS, 12, 16, "panel-2"),
  // `py-1 pl-8 pr-7 font-mono text-xs` on the background: 26 px.
  findFolder: box(26, [4, 28, 4, 32], 6, MONO, 12, 16, "background"),
  // `px-2 py-0.5 font-mono text-xs` on the background: 22 px.
  findFile: box(22, [2, 8, 2, 8], 6, MONO, 12, 16, "background"),
  // `px-2 py-0.5 text-xs`: 22 px.
  rename: box(22, [2, 8, 2, 8], 6, SANS, 12, 16, "panel-2"),
  // `py-1.5 pl-8 pr-3 text-sm` on panel: 34 px.
  releaseNotes: box(34, [6, 12, 6, 32], 6, SANS, 14, 20, "panel"),
  // `rounded px-2 py-1 font-mono text-[11px]`, the page's 1.5: 26.5 px.
  pluginOption: box(26.5, [4, 8, 4, 8], 6, MONO, 11, 16.5, "panel-2"),
  // `rounded border-transparent bg-[var(--panel)] px-2 py-1 text-[11px]`.
  todos: box(26.5, [4, 8, 4, 8], 4, SANS, 11, 16.5, "panel"),
};

test("each text box's height, padding, radius, face, size, line and fill", () => {
  for (const [name, want] of Object.entries(EXPECT)) {
    const b = m[name];
    assert.ok(b, name);
    assert.equal(b.height, want.height, `${name} height`);
    assert.deepEqual(b.padding, want.padding, `${name} padding`);
    assert.equal(b.border, 1, `${name} border`);
    assert.equal(b.radius, want.radius, `${name} radius`);
    assert.equal(b.family, want.family, `${name} family`);
    assert.equal(b.size, want.size, `${name} size`);
    assert.equal(b.line, want.line, `${name} line`);
    assert.equal(b.bg, want.bg, `${name} background`);
  }
});

test("the boxes drawn around a bare input", () => {
  // The Assets search: `px-2 py-0.5` around a 16 px line (the bar's
  // `text-xs`), 22 px; the input is `w-56`.
  assert.deepEqual([m.assetsBox.height, m.assetsBox.padding, m.assetsBox.radius], [22, [2, 8, 2, 8], 6]);
  assert.deepEqual([m.assetsInput.height, m.assetsInput.width, m.assetsInput.size, m.assetsInput.family], [16, 224, 12, SANS]);
  // The branch filter: `px-2 py-1.5` around the 20 px refresh button and
  // its bottom border, 33 px; the input is one `text-xs` line.
  assert.deepEqual([m.branchRow.height, m.branchButton.height], [33, 20]);
  assert.deepEqual([m.branchInput.height, m.branchInput.line, m.branchInput.size], [16, 16, 12]);
  // The console prompt: `px-3 py-1.5` around the 20 px Run button and its
  // top border, 33 px; the input inherits the form's `font-mono
  // text-[11px]` and the page's 1.5 line.
  assert.deepEqual([m.consoleForm.height, m.consoleSubmit.height], [33, 20]);
  assert.deepEqual([m.consoleInput.height, m.consoleInput.line, m.consoleInput.size, m.consoleInput.family], [16.5, 16.5, 11, MONO]);
  // Its `$` is a span on the same 16.5 px line, beside the input (U21p13n3).
  assert.deepEqual([m.consoleDollar.height, m.consoleDollar.top], [16.5, m.consoleInput.top]);
  // The model search: a `rounded px-2 py-1` label around a `text-[11px]`
  // line on the panel's `text-[12px]` (no line of its own): 26.5 px.
  assert.deepEqual([m.modelsLabel.height, m.modelsLabel.padding, m.modelsLabel.radius], [26.5, [4, 8, 4, 8], 4]);
  assert.deepEqual([m.modelsInput.height, m.modelsInput.line, m.modelsInput.size], [16.5, 16.5, 11]);
});

test("a form's selects are 2 px taller than its fields", () => {
  // Chromium adds a pixel above and below a `<select>`'s line (U13f5,
  // claudius-memory's `SELECT_INNER_Y`): `px-2 py-1.5 text-xs` is 32 px
  // where the field beside it is 30, `px-2 py-1 text-xs` 28 where it is
  // 26. Both start on the same line.
  for (const [sel, beside, h] of [["mcpScope", "mcpName", 32], ["scheduleEffort", "scheduleModel", 32]]) {
    assert.deepEqual([m[sel].height, m[beside].height, m[sel].top], [h, h - 2, m[beside].top], sel);
  }
  assert.deepEqual([m.usageKind.height, m.usageLabel.height, m.usageKind.padding], [28, 26, [4, 8, 4, 8]]);
});

test("the other selects: 2 px over their fields, on Geist's normal line", () => {
  // U21p13n1. A `<select>`'s line is the face's `normal` whatever
  // `line-height` says (computed `normal`: no px), and Chromium adds a
  // pixel above and below it: `px-2 py-1.5 text-xs` is 32 px (16 px line),
  // `px-1.5 py-1 text-xs` 28, `px-1.5 py-1 text-[11px]` 26 (Geist's 14 px
  // line at 11 px, not the page's 16.5). The native pages' tests pin these
  // with `TextBox::select_height()` / `select_line()`.
  for (const name of ["hooksEvent", "hooksType", "hooksMethod", "formMode", "formAgent", "marketKind", "pluginEnum"]) {
    assert.ok(Number.isNaN(m[name].line), `${name}: line-height normal`);
  }
  for (const [sel, beside] of [["hooksEvent", "hooksMatcher"], ["hooksType", "hooksMatcher"], ["hooksMethod", "hooksUrl"], ["formMode", "formModel"]]) {
    assert.deepEqual([m[sel].height, m[beside].height, m[sel].top, m[sel].padding], [32, 30, m[beside].top, [6, 8, 6, 8]], sel);
  }
  assert.deepEqual([m.formAgent.height, m.formAgent.padding], [32, [6, 8, 6, 8]]);
  assert.deepEqual([m.pluginEnum.height, m.pluginEnum.width, m.pluginEnum.size, m.pluginEnum.padding], [26, 160, 11, [4, 6, 4, 6]]);
  // The marketplace row stretches to its select: the name, the source and
  // Add are all 28 px on one line; Add is `p-1` around its 12 px icon.
  assert.deepEqual([m.marketKind.height, m.marketKind.padding], [28, [4, 6, 4, 6]]);
  for (const name of ["pluginMarketplace", "marketSource", "marketAdd"]) {
    assert.deepEqual([m[name].height, m[name].top], [28, m.marketKind.top], name);
  }
  assert.equal(m.marketAdd.width, 20);
  // Without `w-full` a select is as wide as its widest option, 4 px before
  // its text and 16 px for the arrow, and the padding: "github" at `px-1.5`
  // and "POST" at `px-2` are both 69 px.
  assert.deepEqual([m.marketKind.width, m.hooksMethod.width], [69, 69]);
});

test("the searches' icons and clear buttons", () => {
  // U21p13n3. The icon is `absolute left-2.5 top-1/2 h-3.5 w-3.5
  // -translate-y-1/2` and the clear button `absolute right-1.5 top-1/2 h-5
  // w-5 -translate-y-1/2`, both on the box's wrapper, not inside its
  // border: in a 26 px box the icon is 10 px in and 6 down, the button 6 px
  // from the right edge and 3 down. The native pages pin these.
  for (const name of ["agents", "skills", "hooks", "memory", "sessions", "files", "ws", "findFolder"]) {
    const [box, icon, clear] = [m[`${name}Box`], m[`${name}Icon`], m[`${name}Clear`]];
    assert.equal(box.height, 26, `${name} box`);
    assert.deepEqual([icon.left - box.left, icon.top - box.top, icon.width, icon.height], [10, 6, 14, 14], `${name} icon`);
    assert.deepEqual(
      [box.left + box.width - (clear.left + clear.width), clear.top - box.top, clear.width, clear.height],
      [6, 3, 20, 20],
      `${name} clear`,
    );
  }
  // Release notes: a 34 px box, its icon 10 px in and 10 down.
  const [box, icon] = [m.releaseNotesBox, m.releaseNotesIcon];
  assert.deepEqual([box.height, icon.left - box.left, icon.top - box.top], [34, 10, 10]);
});

test("the fixed-width boxes", () => {
  // `w-32` (the limits), `w-64` (find in file), `w-16` (the icon letter),
  // `w-40` (a plugin option), `w-28` (the marketplace name).
  assert.equal(m.limits.width, 128);
  assert.equal(m.findFile.width, 256);
  assert.equal(m.letter.width, 64);
  assert.equal(m.pluginOption.width, 160);
  assert.equal(m.pluginMarketplace.width, 112);
});
