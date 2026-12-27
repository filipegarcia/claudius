#!/usr/bin/env node
// Golden fixture for the native composer's slash dispatch (U07d, U10c):
// ChatSurface.tsx's `handleSend` and the `runNative` it calls, cut out of
// the component's source with the TypeScript parser (with the
// `openSessionHere` / `openRailModelPicker` / `startGoal` callbacks and the private
// `WARNING_TOAST_MS`, `EXTERNAL_SLASH_MESSAGE`, `SLASH_LINKS` and
// `openExternalUrl` they read) and run, as the window's main chat (no split
// pane), over recording stubs for the session, the router, the toast and the
// page (window, fetch, clipboard). The helpers they call come through the
// component's own `@/lib/shared/*` imports: the real modules
// (slash-commands.ts, slash-help.ts, slash-path-arg.ts, effort-flags.ts,
// advisor.ts, prompt-colors.ts, ...).
//
//   node rust/scripts/composer-dispatch-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` and extensionless imports, twice; both
// recordings must agree byte for byte.
//
// Each case is `{ name, text, images, fromSuggestion, facts, reply, out,
// sync, ret }`: `out` is every stub call in order, `out[0..sync]` the ones
// made before `handleSend` returned (the rest ran once its promises
// settled), `ret` whether `handleSend` returned a promise and `resolved`
// what that promise settled to (null without one). `reply` is
// what the one awaited call (`call`) or request (`fetch`: `{status, body}`
// or `"reject"`) answers. The file is ASCII: every other character is a
// \u escape.
//
// Written to rust/app/crates/claudius-composer/tests/fixtures/composer_dispatch_golden.json
// and replayed by app/crates/claudius-composer/tests/composer_dispatch_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-composer/tests/fixtures/composer_dispatch_golden.json");

if (!process.env.COMPOSER_DISPATCH_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "composer-dispatch-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", COMPOSER_DISPATCH_GOLDEN_CHILD: root },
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
  console.log(`wrote ${out.slice(repo.length + 1)} (stable)\n  cases ${fixture.cases.length}`);
  process.exit(0);
}

const ROOT_DIR = process.env.COMPOSER_DISPATCH_GOLDEN_CHILD;

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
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
  return next(s, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

// A stub's promise that nobody awaits may reject; the TS leaves it unhandled.
process.on("unhandledRejection", () => {});

const ts = (await import(join(repo, "node_modules/typescript/lib/typescript.js"))).default;
const src = readFileSync(join(repo, "components/chat/ChatSurface.tsx"), "utf8");

/** `src.slice(from, to)` where both markers occur exactly once. */
function between(startMarker, endMarker) {
  const at = src.indexOf(startMarker);
  if (at < 0 || src.indexOf(startMarker, at + 1) >= 0) {
    throw new Error(`ChatSurface.tsx no longer has ${JSON.stringify(startMarker)} exactly once: update the recorder`);
  }
  const end = src.indexOf(endMarker, at);
  if (end < 0) throw new Error(`no ${JSON.stringify(endMarker)} after ${JSON.stringify(startMarker)}`);
  return src.slice(at, end + endMarker.length);
}

const sf = ts.createSourceFile("ChatSurface.tsx", src, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);

/** The arrow a `const name = useCallback(<arrow>, [deps]);` wraps (declared once). */
function callbackArrow(name) {
  const hits = [];
  const visit = (n) => {
    if (
      ts.isVariableDeclaration(n) &&
      ts.isIdentifier(n.name) &&
      n.name.text === name &&
      n.initializer &&
      ts.isCallExpression(n.initializer) &&
      n.initializer.expression.getText(sf) === "useCallback"
    ) {
      hits.push(n.initializer.arguments[0]);
    }
    ts.forEachChild(n, visit);
  };
  visit(sf);
  if (hits.length !== 1) throw new Error(`ChatSurface.tsx declares ${hits.length} \`const ${name} = useCallback(...)\`: update the recorder`);
  return hits[0].getText(sf);
}

/**
 * ChatSurface.tsx's own imports of the helpers the cut code calls (every
 * `@/lib/shared/*` module, and the model picker's events), as written. The
 * transpile drops the ones the cut code doesn't use.
 */
const helperImports = sf.statements
  .filter((st) => ts.isImportDeclaration(st))
  .filter((st) => {
    const from = st.moduleSpecifier.text;
    return from.startsWith("@/lib/shared/") || from === "@/lib/client/model-picker-events";
  })
  .map((st) => st.getText(sf))
  .join("\n");

const consts = [
  between("\nconst WARNING_TOAST_MS = ", ";\n"),
  between("\nconst EXTERNAL_SLASH_MESSAGE: Record<string, string> = {", "\n};\n"),
  between("\nconst SLASH_LINKS = {", "\n} as const;\n"),
].join("\n");
const openExternal = between("\nfunction openExternalUrl(url: string): void {", "\n}\n");

const moduleSrc = `
${helperImports}
${consts}
export function make(env: any) {
  const {
    session, router, showToast, setFocusLevel, cycleFocus, isZen, setClearedFromSessionId,
    setOverlay, setHelpTopicName, setGoalEditNonce, setPromptColor, activePromptColor,
    requestOpenModelPicker, activeWorkspaceId, claudiusBridge, clearedFromSessionId,
    sdkCommands, announce, fetch, window, document, navigator, Math,
    isMain, isSplitPane, switchSessionAction,
  } = env;
  ${openExternal}
  const openSessionHere = ${callbackArrow("openSessionHere")};
  const openRailModelPicker = ${callbackArrow("openRailModelPicker")};
  const startGoal = ${callbackArrow("startGoal")};
  const runNative = ${callbackArrow("runNative")};
  const handleSend = ${callbackArrow("handleSend")};
  return handleSend;
}
`;
const js = ts.transpileModule(moduleSrc, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const modPath = join(ROOT_DIR, "dispatch.mjs");
writeFileSync(modPath, js);
const { make } = await import(pathToFileURL(modPath).href);

// ------------------------------------------------------------- the stubs

const BASE = {
  sessionId: "s-1",
  pending: false,
  pendingAsk: null,
  slashCommands: ["compact", "clear", "deploy", "lint:fix"],
  sdkCommands: null,
  cwd: "/w/proj",
  hasGoal: false,
  hasUserMessages: false,
  assistantTexts: null,
  effort: "auto",
  appliedEffort: null,
  ultracode: false,
  effortWaits: [],
  promptColor: null,
  clearedFrom: null,
  claimOpen: false,
  claimFast: false,
  isZen: false,
  isElectron: true,
  workspaceId: "ws-1",
  random: 0,
};

async function run(c) {
  const f = { ...BASE, ...(c.facts ?? {}) };
  const rec = [];
  const r = (...a) => rec.push(a);
  const reply = c.reply ?? {};
  const callReply = () => Promise.resolve(reply.call);
  const messages = [];
  if (f.hasUserMessages) messages.push({ role: "user", blocks: [{ kind: "text", text: "earlier" }] });
  if (f.assistantTexts) {
    messages.push({
      role: "assistant",
      blocks: [{ kind: "tool", id: "t1" }, ...f.assistantTexts.map((text) => ({ kind: "text", text }))],
    });
  }
  const session = {
    sessionId: f.sessionId,
    pending: f.pending,
    pendingAsk: f.pendingAsk ? { requestId: f.pendingAsk, toolUseId: "tu-1" } : null,
    slashCommands: f.slashCommands,
    cwd: f.cwd,
    goal: f.hasGoal ? { text: "the goal", achieved: false } : null,
    messages,
    effort: f.effort,
    appliedEffort: f.appliedEffort ?? undefined,
    ultracode: f.ultracode,
    effortChangeWouldWait: (level) => f.effortWaits.includes(level),
    submitAskAnswer: (id, answers) => (r("submitAskAnswer", id, answers), Promise.resolve()),
    send: (text, images, opts) => (r("send", text, images ?? null, opts ?? null), Promise.resolve({ ok: true })),
    createNewSession: () => (r("createNewSession"), callReply()),
    renameTitle: (t) => (r("renameTitle", t), callReply()),
    setGoal: (t) => (r("setGoal", t), callReply()),
    clearGoal: () => (r("clearGoal"), callReply()),
    setModel: (m, src) => r("setModel", m, src ?? null),
    setPermissionMode: (m) => r("setPermissionMode", m),
    setEffort: (l, o) => r("setEffort", l, o ?? null),
    setUltracode: (on) => r("setUltracode", on),
    setAdvisorModel: (m) => r("setAdvisorModel", m),
    requestRecap: (o) => r("requestRecap", o ?? null),
  };
  const fetchStub = (url, init) => {
    r("fetch", url, init ?? null);
    const fr = reply.fetch;
    if (fr === "reject" || fr === undefined) return Promise.reject(new TypeError("Failed to fetch"));
    return Promise.resolve({
      ok: fr.status >= 200 && fr.status < 300,
      status: fr.status,
      json: () => Promise.resolve().then(() => JSON.parse(fr.body)),
    });
  };
  const M = Object.create(Math);
  M.random = () => f.random;
  const dataset = new Proxy({}, { set: (_, k, v) => (r("dataset", k, v), true) });
  const handleSend = make({
    session,
    router: { push: (u) => r("push", u) },
    showToast: (t, ms) => r("toast", t, ms ?? null),
    setFocusLevel: (l) => r("setFocusLevel", l),
    cycleFocus: () => r("cycleFocus"),
    isZen: f.isZen,
    setClearedFromSessionId: (v) => r("setClearedFromSessionId", v),
    setOverlay: (o) => r("setOverlay", o),
    setHelpTopicName: (t) => r("setHelpTopicName", t),
    setGoalEditNonce: () => r("setGoalEditNonce"),
    setPromptColor: (v) => r("setPromptColor", v),
    activePromptColor: f.promptColor,
    requestOpenModelPicker: (detail) => {
      const claimed = detail?.focus === "fast" ? f.claimFast : f.claimOpen;
      if (claimed) r("requestOpenModelPicker", detail ?? null);
      return claimed;
    },
    activeWorkspaceId: f.workspaceId,
    claudiusBridge: f.isElectron ? { isElectron: true } : null,
    clearedFromSessionId: f.clearedFrom,
    sdkCommands: f.sdkCommands ?? undefined,
    announce: (m) => r("announce", m),
    // The window's main chat (not a split pane or a detached window).
    isMain: true,
    isSplitPane: false,
    switchSessionAction: (id) => r("switchSession", id),
    fetch: fetchStub,
    window: {
      sessionStorage: {
        setItem: (k, v) => r("sessionStorage.setItem", k, v),
        removeItem: (k) => r("sessionStorage.removeItem", k),
      },
      localStorage: { setItem: (k, v) => r("localStorage.setItem", k, v) },
      open: (u, target, features) => r("window.open", u, target ?? null, features ?? null),
      dispatchEvent: (ev) => (r("dispatchEvent", ev.type), true),
    },
    document: { documentElement: { dataset } },
    navigator: { clipboard: { writeText: (t) => (r("clipboard.writeText", t), Promise.resolve()) } },
    Math: M,
  });
  const sendOpts =
    c.fromSuggestion || c.inlinePastes
      ? { ...(c.fromSuggestion ? { fromSuggestion: true } : {}), ...(c.inlinePastes ? { inlinePastes: c.inlinePastes } : {}) }
      : undefined;
  const ret = handleSend(c.text, c.images ?? undefined, sendOpts);
  const sync = rec.length;
  let resolved = null;
  if (ret !== undefined) ret.then((v) => (resolved = v));
  for (let i = 0; i < 30; i++) await new Promise((res) => setImmediate(res));
  return {
    name: c.name ?? c.text,
    text: c.text,
    images: c.images ?? null,
    fromSuggestion: !!c.fromSuggestion,
    inlinePastes: c.inlinePastes ?? null,
    facts: f,
    reply: c.reply ?? null,
    out: rec,
    sync,
    ret: ret === undefined ? "undefined" : "promise",
    resolved,
  };
}

// ------------------------------------------------------------- the cases

const IMG = [{ id: "i1", ordinal: 1, data: "AAAA", mediaType: "image/png" }];
const ok = (body) => ({ fetch: { status: 200, body: JSON.stringify(body) } });
const fail = (status, body) => ({ fetch: { status, body: typeof body === "string" ? body : JSON.stringify(body) } });
const noSession = { sessionId: null };

const cases = [
  // the plain send, and the branches around it
  { text: "hello" },
  { text: "  hello  ", name: "untrimmed" },
  { text: "hello", facts: { pending: true }, name: "mid-turn: Message queued." },
  { text: "hello", facts: { pendingAsk: "ask-1" }, name: "a pending ask is declined" },
  { text: "hello", facts: { pendingAsk: "ask-1", pending: true }, name: "declined and queued" },
  { text: "hello", images: IMG, name: "with an image" },
  { text: "Run the tests", fromSuggestion: true, name: "a suggestion" },
  { text: "/compact", images: IMG, name: "a slash with an image is text" },
  { text: "/compact", fromSuggestion: true, name: "a slash suggestion" },
  // `/`-prefixed prose (CC 2.1.246)
  { text: "/usr/bin/x ls" },
  { text: "/ leading space" },
  { text: "//double" },
  { text: "/--flag" },
  { text: "/" },
  { text: "/-x" },
  { text: "/.hidden" },
  { text: "/caf\u00e9" },
  { text: "/a/b" },
  // CC 2.1.352: a command name in any script (letters, digits, combining
  // marks), and the SDK's own spelling of a name listed in another form
  { text: "/\u043e\u0431\u0437\u043e\u0440" },
  { text: "/\u30ec\u30d3\u30e5\u30fc x", facts: { slashCommands: ["\u30ec\u30d3\u30e5\u30fc"] }, name: "a listed Japanese command" },
  { text: "/cafe\u0301 now", facts: { slashCommands: ["caf\u00e9"] }, name: "typed NFD, listed NFC" },
  { text: "/caf\u00e9  now ", facts: { slashCommands: ["cafe\u0301"] }, name: "typed NFC, listed NFD" },
  { text: "/Caf\u00e9", facts: { slashCommands: ["cafe\u0301"] }, name: "listed in another form and case" },
  { text: "/caf\u00e9", facts: { slashCommands: ["caf\u00e9"] }, name: "listed as typed" },
  { text: "/\u0301x" },
  { text: "/x\u0301y:z_1-2" },
  { text: "/\u0663\u0664" },
  { text: "/\u00b2x" },
  { text: "/\u{1d400}b" },
  { text: "/a\u200bb" },
  // CC 2.1.336: an MCP prompt whose server hasn't connected yet
  { text: "/mcp__srv__prompt some args" },
  { text: "/mcp__srv__" },
  { text: "/mcp____p" },
  { text: "/mcp__srv" },
  { text: "/mcp__a__b" },
  { text: "/mcp__a__b__c" },
  { text: "/MCP__a__b" },
  { text: "/mcp__a__b", facts: { slashCommands: ["mcp__a__b"] }, name: "a listed MCP prompt" },
  // unknown, and the init's plugin commands
  { text: "/foo" },
  { text: "/foo bar baz" },
  { text: "/Compact" },
  { text: "/deploy staging" },
  { text: "/lint:fix now" },
  { text: "/reload-plugins" },
  { text: "/foo", facts: { pending: true, pendingAsk: "ask-2" }, name: "unknown while asked" },
  // SDK commands
  { text: "/compact" },
  { text: "/compact focus on the tests" },
  { text: "/compact --help" },
  { text: "/compact", facts: { pending: true }, name: "compact mid-turn" },
  { text: "/init" },
  { text: "/loop 5m /foo" },
  { text: "/code-review" },
  { text: "/heapdump" },
  { text: "/compact\tnow" },
  // help (U10c)
  { text: "/help" },
  { text: "/help compact" },
  { text: "/help /Clear" },
  { text: "/help  CLEAR extra words" },
  { text: "/help //" },
  { text: "/clear --help" },
  { text: "/rename -h" },
  { text: "/color --HELP" },
  { text: "/tui --help" },
  { text: "/fast --help" },
  { text: "/reset --help" },
  // /fast
  { text: "/fast" },
  { text: "/fast", facts: { claimFast: true }, name: "fast: the picker claims it" },
  { text: "/fast", facts: { claimOpen: true }, name: "fast: only the plain picker" },
  { text: "/fast on" },
  // a user command shadowing a built-in dialog (CC 2.1.287)
  { text: "/usage", facts: { sdkCommands: [{ name: "usage" }] }, name: "usage shadowed" },
  { text: "/usage", facts: { sdkCommands: [{ name: "usage", builtin: true }, { name: "usage" }] }, name: "usage both" },
  { text: "/usage", facts: { sdkCommands: [{ name: "usage", builtin: true }] }, name: "usage builtin" },
  { text: "/context", facts: { sdkCommands: [{ name: "context", builtin: false }] }, name: "context shadowed" },
  { text: "/stats", facts: { sdkCommands: [{ name: "stats" }] }, name: "stats shadowed" },
  { text: "/schedule", facts: { sdkCommands: [{ name: "schedule" }] }, name: "schedule isn't a dialog" },
  { text: "/cost", facts: { sdkCommands: [] }, name: "cost, no rows" },
  // a user command named like a built-in's alias (CC 2.1.346)
  { text: "/new", facts: { sdkCommands: [{ name: "new" }] }, name: "new owned" },
  { text: "/new", facts: { sdkCommands: [{ name: "new" }, { name: "new", builtin: true }] }, reply: { call: "s-5" }, name: "new, both rows" },
  { text: "/new", facts: { sdkCommands: [{ name: "new", builtin: true }] }, reply: { call: "s-6" }, name: "new, builtin row" },
  { text: "/new", facts: { sdkCommands: [{ name: "new", builtin: false }] }, name: "new, builtin false" },
  { text: "/new", facts: { sdkCommands: [{ name: "clear" }] }, reply: { call: "s-7" }, name: "new, a clear row" },
  { text: "/bug it broke", facts: { sdkCommands: [{ name: "bug" }] }, name: "bug owned" },
  { text: "/reset", facts: { sdkCommands: [{ name: "reset" }] }, name: "reset owned" },
  { text: "/checkup", facts: { sdkCommands: [{ name: "checkup" }] }, name: "checkup owned" },
  { text: "/routines", facts: { sdkCommands: [{ name: "routines" }] }, name: "routines owned" },
  { text: "/release-notes", facts: { sdkCommands: [{ name: "release-notes" }] }, name: "release-notes owned" },
  { text: "/code-review", facts: { sdkCommands: [{ name: "code-review" }] }, name: "code-review owned" },
  { text: "/clear", facts: { sdkCommands: [{ name: "clear" }] }, reply: { call: "s-8" }, name: "a primary name isn't owned" },
  { text: "/New", facts: { sdkCommands: [{ name: "New" }] }, name: "an alias, other case" },
  // /clear
  { text: "/clear", reply: { call: "s-2" }, name: "clear" },
  { text: "/clear", reply: { call: null }, name: "clear, no new session" },
  { text: "/new", facts: noSession, reply: { call: "s-3" }, name: "clear with no session" },
  { text: "/reset" },
  // focus / zen
  { text: "/focus" },
  { text: "/focus zen" },
  { text: "/focus OFF" },
  { text: "/focus focus" },
  { text: "/focus other" },
  { text: "/zen" },
  { text: "/zen", facts: { isZen: true }, name: "zen from zen" },
  // navigation
  { text: "/resume" },
  { text: "/resume abc 123" },
  { text: "/resume a/b?c#d&e=f%" },
  { text: "/resume caf\u00e9" },
  { text: "/continue" },
  { text: "/exit" },
  { text: "/quit" },
  { text: "/permissions" },
  { text: "/allowed-tools" },
  { text: "/mcp" },
  { text: "/hooks" },
  { text: "/agents" },
  { text: "/plugin" },
  { text: "/settings" },
  { text: "/config" },
  { text: "/keybindings" },
  { text: "/statusline" },
  { text: "/files" },
  { text: "/memory" },
  { text: "/usage" },
  { text: "/stats" },
  { text: "/release-notes" },
  { text: "/doctor" },
  { text: "/doctor Prompt-Audit" },
  { text: "/checkup prompt-audit" },
  { text: "/schedule" },
  { text: "/routines" },
  { text: "/ide" },
  { text: "/powerup" },
  { text: "/rate-limit-options" },
  { text: "/login" },
  { text: "/logout" },
  { text: "/setup-bedrock" },
  { text: "/setup-vertex" },
  // overlays
  { text: "/worktrees" },
  { text: "/worktree" },
  { text: "/skills" },
  { text: "/context" },
  { text: "/skill-doctor" },
  { text: "/cost" },
  { text: "/diff" },
  { text: "/status" },
  { text: "/mobile" },
  { text: "/android" },
  // toasts and links
  { text: "/tasks" },
  { text: "/bashes" },
  { text: "/chrome" },
  { text: "/passes" },
  { text: "/teleport" },
  { text: "/tp" },
  { text: "/remote-control" },
  { text: "/rc" },
  { text: "/remote-env" },
  { text: "/install-slack-app" },
  { text: "/web-setup" },
  { text: "/stickers" },
  { text: "/upgrade" },
  { text: "/feedback" },
  { text: "/bug" },
  { text: "/desktop" },
  { text: "/app", facts: { isElectron: false }, name: "desktop in a browser" },
  { text: "/tui" },
  { text: "/voice" },
  // /fork
  { text: "/fork", reply: ok({ sessionId: "abcd-1234-ef56", worktree: { path: "/w/fork", branch: "claudius/fork-abcd1234", dirty: false } }), name: "fork" },
  { text: "/fork My title", reply: ok({ sessionId: "abcd-1234", worktree: { path: "/w/f", branch: "claudius/fork-abcd1234", dirty: true } }), name: "fork, dirty" },
  { text: "/branch", reply: ok({ sessionId: "abcd", worktree: { path: "/w/f", branch: "b", dirty: null } }), name: "fork, unknown dirty" },
  { text: "/fork", reply: ok({ sessionId: "--", worktree: null, worktreeError: "not a git repository" }), name: "fork, no worktree" },
  { text: "/fork", reply: ok({ sessionId: "abc", worktreeError: "  " }), name: "fork, blank error" },
  { text: "/fork", reply: ok({ error: "nope" }), name: "fork, no id" },
  { text: "/fork", reply: fail(500, "<html>"), name: "fork, not JSON" },
  { text: "/fork", reply: { fetch: "reject" }, name: "fork, network" },
  { text: "/fork x", facts: noSession, name: "fork, no session" },
  // /rename
  { text: "/rename" },
  { text: "/rename New name", reply: { call: { ok: true } }, name: "rename" },
  { text: "/rename New name", reply: { call: { ok: true, warning: "The new name may not last: the session transcript could not be updated" } }, name: "rename, warning" },
  { text: "/rename x", reply: { call: { ok: false, error: "http 500" } }, name: "rename, failed" },
  { text: "/rename x", facts: noSession, name: "rename, no session" },
  // /export
  { text: "/export" },
  { text: "/export", facts: noSession, name: "export, no session" },
  // /goal
  { text: "/goal" },
  { text: "/goal clear", name: "goal clear, none" },
  { text: "/goal Clear", facts: { hasGoal: true }, reply: { call: { ok: true } }, name: "goal clear" },
  { text: "/goal clear", facts: { hasGoal: true }, reply: { call: { ok: false, error: "http 409" } }, name: "goal clear, failed" },
  { text: "/goal Ship the release", reply: { call: { ok: true } }, name: "goal set" },
  { text: "/objective Ship it", reply: { call: { ok: false, error: "no active session" } }, name: "goal set, failed" },
  { text: "/goal x", facts: noSession, name: "goal, no session" },
  // /goal with an image attached (CC 2.1.354): the goal is set and Claude
  // starts WITH the image; the attachment tokens stay in the sent text only
  { text: "/goal match the mockup", images: IMG, reply: { call: { ok: true } }, name: "goal + image" },
  { text: "/goal match the mockup [Image #1]", images: IMG, reply: { call: { ok: true } }, name: "goal + image token" },
  { text: "[Image #1] /goal match it", images: IMG, reply: { call: { ok: true } }, name: "image pasted first" },
  { text: "[Image #1]  [Image #2]\t/objective  a\n  b [Image #2]", images: IMG, reply: { call: { ok: true } }, name: "alias, tokens, indent" },
  { text: "/goal match it", images: IMG, reply: { call: { ok: false, error: "http 500" } }, name: "goal + image, failed" },
  { text: "/goal match it", images: IMG, facts: noSession, name: "goal + image, no session" },
  { text: "/goal match it", images: IMG, facts: { pending: true }, reply: { call: { ok: true } }, name: "goal + image mid-turn" },
  { text: "/goal match it", images: IMG, facts: { pendingAsk: "ask-3" }, reply: { call: { ok: true } }, name: "goal + image declines the ask" },
  { text: "/goal match it", images: IMG, inlinePastes: ["a long paste"], reply: { call: { ok: true } }, name: "goal + image + paste" },
  { text: "/goal clear", images: IMG, name: "goal clear + image is a send" },
  { text: "/goal --help", images: IMG, name: "goal help + image is a send" },
  { text: "/goal [Image #1]", images: IMG, name: "goal, only a token, is a send" },
  { text: "/goal", images: IMG, name: "bare goal + image is a send" },
  // (`goal` is no built-in dialog and no alias: a user `/goal` doesn't take it)
  { text: "/goal x", images: IMG, facts: { sdkCommands: [{ name: "goal" }] }, reply: { call: { ok: true } }, name: "user goal + image" },
  { text: "/objective x", images: IMG, facts: { sdkCommands: [{ name: "objective" }] }, name: "user objective + image" },
  { text: "/goals x", images: IMG, name: "not the goal command" },
  { text: "x /goal y", images: IMG, name: "goal not at the start" },
  { text: "[Image #1]x /goal y", images: IMG, name: "a token glued to text" },
  { text: "/ goal x", images: IMG, name: "a space after the slash" },
  { text: "/goal [Image #12]x y", images: IMG, reply: { call: { ok: true } }, name: "a token glued to the goal" },
  // /advisor
  { text: "/advisor" },
  { text: "/advisor OFF" },
  { text: "/advisor opus" },
  { text: "/advisor claude-opus-4-7" },
  { text: "/advisor opus-x" },
  { text: "/advisor claude-opus-5-5" },
  { text: "/advisor sonnet" },
  { text: "/advisor Claude-Sonnet-5" },
  { text: "/advisor fable-5" },
  { text: "/advisor haiku" },
  { text: "/advisor (active)" },
  // /recap
  { text: "/recap" },
  { text: "/recap", facts: noSession, name: "recap, no session" },
  // /theme
  { text: "/theme" },
  { text: "/theme Light" },
  { text: "/theme synthwave" },
  // /color
  { text: "/color", name: "color: random, none set" },
  { text: "/color", facts: { promptColor: "red" }, name: "color: random, red set" },
  { text: "/color", facts: { random: 0.99 }, name: "color: random, high" },
  { text: "/color red" },
  { text: "/color RED" },
  { text: "/color nope" },
  { text: "/color default" },
  { text: "/color reset" },
  { text: "/color red", facts: noSession, name: "color, no session" },
  // /output-style
  { text: "/output-style" },
  { text: "/output-style Explanatory", reply: ok({ ok: true }), name: "output style" },
  { text: "/output-style Nope", reply: fail(400, { error: "Unknown output style: Nope" }), name: "output style, 400" },
  { text: "/output-style Nope", reply: fail(500, "oops"), name: "output style, not JSON" },
  { text: "/output-style Nope", reply: fail(404, { error: null }), name: "output style, null error" },
  { text: "/output-style Nope", reply: { fetch: "reject" }, name: "output style, network" },
  { text: "/output-style x", facts: noSession, name: "output style, no session" },
  // /plan
  { text: "/plan" },
  { text: "/plan write the tests first" },
  // /add-dir
  { text: "/add-dir" },
  { text: "/add-dir /tmp/extra", reply: ok({ ok: true }), name: "add-dir" },
  { text: "/add-dir //host/share", reply: fail(400, { error: "Network paths aren't supported" }), name: "add-dir, 400" },
  { text: "/add-dir /x", reply: fail(500, "<html>"), name: "add-dir, not JSON" },
  { text: "/add-dir /x", reply: { fetch: "reject" }, name: "add-dir, network" },
  { text: "/add-dir /x", facts: { cwd: null }, reply: ok({}), name: "add-dir, no cwd" },
  // the path argument's shapes (CC 2.1.339)
  ...[
    '"/tmp/My Dir"', "'/tmp/My Dir'", "/tmp/My\\ Dir", "'/tmp/a\\ b'", "\"/tmp/a\\ b\"", "@/tmp/dropped", '@"/tmp/a b"',
    "@'/tmp/c d'", "@", '""', "''", '"', "file:///tmp/a%20b", "FILE:///tmp/x", "file:///C:/Users/x", "file://host/share/x",
    "file:///tmp/%E0%A4%A", "file:///tmp/%ZZ", "file://exa mple/x", "file:///tmp/caf%C3%A9/../y", "file:", "file://",
    "C:\\Users\\x", "c:/Users/x", "\\\\server\\share", "/a\\\\b", "/a\\", "\\(x\\)", '"/q"x"', "@@/x",
  ].map((arg) => ({ text: `/add-dir ${arg}`, reply: ok({ ok: true }), name: `add-dir ${arg}` })),
  // /effort
  { text: "/effort", facts: { appliedEffort: "high" }, name: "effort: applied under auto" },
  { text: "/effort", facts: { claimOpen: true }, name: "effort: the picker" },
  { text: "/effort", facts: { effort: "medium", ultracode: true }, name: "effort: medium, ultracode" },
  { text: "/effort", facts: { effort: null }, name: "effort: none" },
  { text: "/effort high" },
  { text: "/effort HIGH s" },
  { text: "/effort max session", facts: { effortWaits: ["max"], pending: true }, name: "effort: waits" },
  { text: "/effort auto" },
  { text: "/effort ultracode on" },
  { text: "/effort ultracode OFF" },
  { text: "/effort ultracode" },
  { text: "/effort bogus" },
  { text: "/effort high extra" },
  // /model
  { text: "/model" },
  { text: "/model", facts: { claimOpen: true }, name: "model: the picker" },
  { text: "/model claude-opus-4-8" },
  // /install-github-app
  { text: "/install-github-app", reply: ok({ host: "gitlab" }), name: "github app, gitlab" },
  { text: "/install-github-app", reply: ok({ host: "github" }), name: "github app, github" },
  { text: "/install-github-app", reply: fail(404, { error: "x" }), name: "github app, 404" },
  { text: "/install-github-app", reply: fail(200, "nope"), name: "github app, not JSON" },
  { text: "/install-github-app", reply: { fetch: "reject" }, name: "github app, network" },
  { text: "/install-github-app", facts: { workspaceId: "ws/1 x" }, reply: ok({ host: null }), name: "github app, encoded id" },
  { text: "/install-github-app", facts: { workspaceId: null }, name: "github app, no workspace" },
  // /copy
  { text: "/copy" },
  { text: "/copy", facts: { assistantTexts: ["Hello", "World"] }, name: "copy" },
  { text: "/copy", facts: { assistantTexts: [] }, name: "copy, tools only" },
  { text: "/copy", facts: { assistantTexts: [" ", "\n"] }, name: "copy, blank" },
  // /rewind
  { text: "/rewind", facts: { clearedFrom: "old-1" }, name: "rewind after clear" },
  { text: "/undo", facts: { clearedFrom: "old 1/x", sessionId: null }, name: "rewind, no session" },
  { text: "/checkpoint", facts: { clearedFrom: "old-1", hasUserMessages: true }, name: "rewind, typed since" },
  { text: "/rewind" },
];

const recorded = [];
for (const c of cases) recorded.push(await run(c));

const ascii = (s) => s.replace(/[^ -~\n]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
writeFileSync(join(ROOT_DIR, "out.json"), ascii(JSON.stringify({ cases: recorded }, null, 1)) + "\n");
