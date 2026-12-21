#!/usr/bin/env node
// Golden fixture for the canned SSE streams the Playwright specs feed the
// chat (U21e): every spec under tests/e2e that mocks the chat's stream
// (`mockChatBackend`, from ./helpers/mock-chat or a copy of it in the spec,
// or a `text/event-stream` route of its own) is loaded here, and each of its
// tests runs against stub `test` / `page` objects up to the moment it loads
// the chat. Then the REAL `useSession` hook (lib/client/use-session.ts) is
// mounted as client-session-golden.mjs mounts it, and fed what the spec's
// routes answer, one `act()` per server event.
//
//   node rust/scripts/e2e-streams-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME and the
// working directory in a temp dir and `TZ` pinned, twice; both recordings
// must agree byte for byte. Nothing is installed and Playwright never runs:
// react / react-dom / next and Playwright's own URL matcher come from the
// repo's node_modules.
//
// Loading a spec. A resolve / load hook (client-session-golden.mjs's, for
// `@/` and extensionless imports) swaps two helpers for stubs:
// tests/helpers/test.ts (`test`, `expect`) and tests/e2e/helpers/workspace.ts
// (`activateClaudiusWorkspace`, which drives the real server; a no-op here).
// ./helpers/mock-chat loads as it is: the stub page is what captures it, so
// the specs that keep their own copy of `mockChatBackend` (most do) are
// captured the same way. The test process is made machine-independent:
// `process.cwd()` reads as /work/claudius (Playwright runs from the repo
// root; three specs put it in events) and CLAUDIUS_E2E_HOME is
// /work/e2e-home (playwright.config.ts sets it); `fs` reads under the first
// come from the repo, writes under it and anything under the second land in
// the temp dir; node:crypto's `randomBytes` / `randomUUID` are counted per
// test. The test process shares the page's clock (`Date.now()` in a spec's
// events reads the mount time).
//
// Running a test. `test()` / `test.describe()` / the hooks are collected,
// and each test runs its `beforeEach` hooks and body with a stub `page` and
// `context` until it navigates to a chat page: `page.goto("/")` (the root
// redirects to the active workspace's chat, kept as /wks_00000000e2e0, with
// the query), a `/wks_<hex>` path or a customization chat
// (`/customize/<id>/chat`, below). Before that, the page records
// `route` / `unroute` / `unrouteAll` (on the page and the context),
// `addInitScript` and `page.clock.setFixedTime()` (the page's `Date` reads
// that time, its timers still run: recorded as `fixedTime`);
// `page.clock.install()` at the current time, `goto` to any other page,
// `on`, `setViewportSize` and `grantPermissions` are no-ops, and a
// `waitFor*` never settles; anything else (an action, `evaluate`,
// `page.request`, an assertion on the page) ends the test with that call as
// the reason. Assertions on plain values pass. The chat's `goto` settles
// once its scenario (below) is recorded, and the body goes on.
//
// Later loads (U21e3). After a chat load the body runs on, so the streams a
// spec feeds after a reload or a second chat `goto` (with the routes as the
// test has re-mocked them) are captured too. Between loads, what doesn't
// reach the hook is a no-op: an assertion on the page or a locator (the UI
// the spec checks), locators themselves, `screenshot`, `waitForURL`,
// `waitForLoadState`, `waitForTimeout`; `page.url()` is the URL the hook
// left. A load is a new document in the same tab: `page.reload()` loads
// that URL again, it starts 5 s (PAGE_LOAD_MS) after the call, its
// `performance.timeOrigin` is the call's time (the boot guard tells loads
// apart by it), its timers, streams, uuids and init scripts start afresh,
// and `sessionStorage` / `localStorage` carry over as the last step left
// them (a page that unloads runs no React cleanup). The scenario records
// its mount time as `start`. Anything else between loads (an action,
// `evaluate`, a `waitFor*` the test awaits) stops the capture, but for the
// page interactions in BETWEEN_LOADS (below). The body then runs on with
// every page call answered by an inert stand-in, only to learn whether a
// later chat load follows: if one does, the test records why the capture
// stopped (`stop`).
//
// Interactions between loads (U21e4). A chat page stays up, its hook
// mounted, until the test navigates again (or ends), so a click or a key
// press the spec makes on it can be followed. BETWEEN_LOADS lists the ones
// that are: each one either calls a `useSession` action, which is recorded
// as one more step of that page's scenario (`action`, `args`, as
// client-session-golden.mjs drives an action), or reaches no `useSession`
// call at all, which is a no-op here; each holds only while the hook's
// state says it lands where the table cites (else the capture stops). An
// action that calls `location.assign` navigates the tab: the next load is
// that URL, its `performance.timeOrigin` the call's time. An `evaluate`
// that only reads storage runs against the window shim (writes by the
// components the recorder doesn't mount aren't there; the spec only
// asserts on the value). A `goto` to another page unloads the chat.
//
// A customization chat (U21e2). app/customize/[id]/chat/page.tsx is a
// client page: it takes the id from the path (page.tsx:33), asks
// `GET /api/customizations/<id>` (page.tsx:40), sends a 404 to
// `/customize` with `router.replace` (page.tsx:43-45), shows an error on
// any other failure (page.tsx:47, 51-53), and otherwise mounts ChatSurface
// with the record's `srcDir` as its cwd (page.tsx:48-49, 60-61), which
// hands it to `useSession` as `defaultCwd` (ChatSurface.tsx:249). The real
// page runs here (its TSX through TypeScript's `transpileModule`), under an
// app router whose calls are recorded, with ChatSurface stubbed to that one
// `useSession` call; its fetch goes through the spec's routes like the
// hook's. What it did before the chat mounted is the scenario's `page`
// (`fetches`, `history`), apart from the hook's prelude; the hook's
// `defaultCwd` is recorded as `defaultCwd`; a page that mounts no chat
// records `noChat` and nothing else.
//
// The page. The hook mounts on the chat URL (origin http://localhost:3179,
// playwright.config.ts's baseURL) under a `PathnameContext` with its path,
// with `{ defaultCwd: null }` as ChatSurface passes for a workspace. The
// spec's init scripts run first, in node, against the window shim (an
// EventSource the hook builds goes through `window.EventSource`, so a spec
// that wraps it is honored; one that serves the session stream itself is
// listed). Every request the hook makes goes through the spec's routes as
// Playwright matches them (`urlMatches`, the newest route first, page
// routes before context routes, `times`, `fallback()` to the next one):
// `fulfill` answers it (`json` / `body`, `status` 200 by default),
// `abort` fails it (`TypeError: Failed to fetch`), and a handler that
// never decides leaves it pending (recorded `pending: true`). A request no
// route answers goes to the "server" below, the answers the e2e server
// gives for a session it never created, or for a customization the spec
// wrote into the e2e HOME; any other request ends the test with the request
// as the reason. A `POST /api/sessions` no route answers starts a real
// session on the e2e server, whose answer and stream aren't canned: it
// stays pending, and the scenario ends with its prelude (`noStream`).
//
// The stream. The browser's EventSource is emulated: each connection asks
// the routes for `GET <stream url>`; a 200 `text/event-stream` answer is
// the `open`, then each event of its body (WHATWG parsing) as one step,
// then, as the body ends, `error` with readyState CONNECTING, and the
// browser reconnects 3000 ms later (Chromium's default; a `retry:` field
// changes it), asking the routes again. Any other answer fails the
// connection (`error`, CLOSED, no reconnect). The hook's own rebuilds open
// new EventSources, connected at once. A scenario ends when a reconnect
// brings the same events as the connection before it (from there the
// browser would replay them every 3 s) or after 8 connections; while the
// newest stream is CLOSED and nothing is due, the clock moves to the
// hook's next timeout (a step with no input), up to 60 s after the mount.
// Events in one body arrive together (`dt: 0`).
//
// The record is client-session-golden.mjs's: the prelude (mount, boot,
// first connection's `open` unless it failed: `noOpen`) and each step with
// `dt`, its input (`data`, or `es` with `readyState`, on stream `source`;
// `action` with `args`; none for a wait) and what it did (`state` keys that changed, `fetches`,
// `timers`, `streams`, `windowEvents`, `history`, `logs`, `storage`), the
// same encodings. Console output from spec code is left out.
//
// The fixture lists every such spec (`specs`, by file) with each test's
// outcome: the index of its scenario (`scenarios`, deduplicated: tests that
// feed the chat the same way share one) with those of its later loads
// (`later`) and the reason the capture stopped short of a later load
// (`stop`), or the reason it can't be captured. Written ASCII-only (and
// through scannerSafeJson) to
// rust/crates/claudius-client/tests/fixtures/e2e_streams_golden.json and
// replayed by crates/claudius-client/tests/e2e_streams_golden.rs.
import { spawnSync } from "node:child_process";
import nodeCrypto from "node:crypto";
import fs from "node:fs";
import { createRequire, register, syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { scannerSafeJson } from "./scanner-safe-json.mjs";

const { mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } = fs;
const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = process.env.CLAUDIUS_REPO ? resolve(process.env.CLAUDIUS_REPO) : resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-client/tests/fixtures/e2e_streams_golden.json");
const TZ = "America/New_York";
const NOW = 1763300000000;
/** How long a page takes from its navigation (`performance.timeOrigin`) to the chat's mount. */
const PAGE_LOAD_MS = 5000;
const SPEC_DIR = join(repo, "tests/e2e");
/** The repo root and e2e HOME a spec sees, machine-independent. */
const FAKE_CWD = "/work/claudius";
const E2E_HOME = "/work/e2e-home";

/** The specs that mock the chat's stream (the Rust test picks the same). */
function cannedSpecs() {
  return readdirSync(SPEC_DIR)
    .filter((f) => f.endsWith(".spec.ts"))
    .sort()
    .filter((f) => {
      const src = readFileSync(join(SPEC_DIR, f), "utf8");
      return src.includes("mockChatBackend") || src.includes("text/event-stream");
    });
}

if (!process.env.E2E_STREAMS_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "e2e-streams-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: root,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          // playwright.config.ts gives every spec an isolated HOME.
          env: {
            PATH: process.env.PATH,
            HOME: root,
            TZ,
            E2E_STREAMS_GOLDEN_CHILD: root,
            CLAUDIUS_E2E_HOME: E2E_HOME,
            ...(process.env.CLAUDIUS_REPO ? { CLAUDIUS_REPO: repo } : {}),
          },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stdout);
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) {
    const keep = mkdtempSync(join(tmpdir(), "e2e-streams-golden-diff-"));
    runs.forEach((r, i) => writeFileSync(join(keep, `run${i}.json`), r));
    throw new Error(`the two recordings differ (both kept in ${keep})`);
  }
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  const tests = fixture.specs.flatMap((s) => s.tests);
  const captured = tests.filter((t) => t.scenario !== undefined).length;
  const specsCaptured = fixture.specs.filter((s) => s.tests.some((t) => t.scenario !== undefined)).length;
  const later = tests.reduce((n, t) => n + (t.later?.length ?? 0), 0);
  const stops = tests.filter((t) => t.stop !== undefined).length;
  const steps = fixture.scenarios.reduce((n, s) => n + (s.steps?.length ?? 0), 0);
  console.log(
    `wrote ${out.slice(repo.length + 1)}: ${fixture.specs.length} specs (${specsCaptured} captured), ` +
      `${tests.length} tests (${captured} captured; ${later} later loads, ${stops} stopped short of one), ` +
      `${fixture.scenarios.length} scenarios, ${steps} steps (stable)`,
  );
  process.exit(0);
}

const ROOT_DIR = process.env.E2E_STREAMS_GOLDEN_CHILD;
const REAL_NM = realpathSync(join(repo, "node_modules")) + "/";
const BASE_URL = "http://localhost:3179";
const CHAT_PATH = "/wks_00000000e2e0";

// ------------------------------ resolve hook ------------------------------

// By real path: node resolves a module's symlinks before its imports.
const STUBS = {
  [realpathSync(join(repo, "tests/helpers/test.ts"))]: "test",
  [realpathSync(join(repo, "tests/e2e/helpers/workspace.ts"))]: "workspace",
  // The customization chat page's chat: its `useSession` call alone.
  [realpathSync(join(repo, "components/chat/ChatSurface.tsx"))]: "chatSurface",
};
const STUB_SOURCES = {
  test: "const s = globalThis.__e2eStubs; export const test = s.test; export const expect = s.expect; export default s.test;",
  workspace: "export const activateClaudiusWorkspace = globalThis.__e2eStubs.activateClaudiusWorkspace;",
  chatSurface: "export default function ChatSurface(props) { return globalThis.__e2eStubs.ChatSurface(props); }",
  jsx:
    "export function jsx(t, p, k) { return globalThis.__e2eStubs.jsx(t, p, k); } export const jsxs = jsx; " +
    "export const Fragment = Symbol.for('react.fragment');",
};
/** The JSX runtime a `.tsx` module compiles against (STUB_SOURCES.jsx). */
const JSX_SOURCE = "e2e-stub-jsx";

// A `.tsx` module (the customization chat page) through TypeScript's
// `transpileModule`: node strips types but doesn't compile JSX. Its JSX goes
// to the runtime above: there is no DOM here, so a host element (`<div>`)
// renders nothing, and a component is React's own element.
const hook = `
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const STUBS = ${JSON.stringify(STUBS)};
const STUB_SOURCES = ${JSON.stringify(STUB_SOURCES)};
const TS = ${JSON.stringify(REAL_NM + "typescript/lib/typescript.js")};
const JSX_RUNTIME = ${JSON.stringify(JSX_SOURCE + "/jsx-runtime")};
let ts = null;
function stubbed(url) {
  if (!url.startsWith("file:")) return null;
  const p = fileURLToPath(url);
  const name = STUBS[existsSync(p) ? realpathSync(p) : p];
  return name ? { url: "e2e-stub:" + name, shortCircuit: true } : null;
}
export async function resolve(spec, ctx, next) {
  if (spec === JSX_RUNTIME) return { url: "e2e-stub:jsx", shortCircuit: true };
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL && !ctx.parentURL.startsWith("e2e-stub:")) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return stubbed(pathToFileURL(p + ext).href) ?? next(pathToFileURL(p + ext).href, ctx);
      }
    }
    const hit = stubbed(pathToFileURL(p).href);
    if (hit) return hit;
  }
  try {
    return await next(s, ctx);
  } catch (e) {
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.startsWith("e2e-stub:")) {
    return { format: "module", source: STUB_SOURCES[url.slice("e2e-stub:".length)], shortCircuit: true };
  }
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  if (url.startsWith("file:") && url.endsWith(".tsx")) {
    ts ??= createRequire(TS)(TS);
    const fileName = fileURLToPath(url);
    const out = ts.transpileModule(readFileSync(fileName, "utf8"), {
      fileName,
      compilerOptions: {
        jsx: ts.JsxEmit.ReactJSX,
        jsxImportSource: ${JSON.stringify(JSX_SOURCE)},
        module: ts.ModuleKind.ESNext,
        target: ts.ScriptTarget.ES2022,
      },
    });
    return { format: "module", source: out.outputText, shortCircuit: true };
  }
  return next(url, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

// ------------------------------- recording --------------------------------

/** What the current scenario has seen since the last record. */
let rec = null;
function freshRec() {
  return { fetches: [], timers: [], windowEvents: [], history: [], logs: [], streams: [] };
}

function errText(e) {
  return e instanceof Error ? `${e.name}: ${e.message}` : String(e);
}
/** Whether the console call comes from a spec (Playwright prints those in its own process). */
const SPEC_REAL = realpathSync(SPEC_DIR);
const fromSpec = () => (new Error().stack ?? "").includes(`${SPEC_REAL}/`);
for (const level of ["error", "warn", "log", "info", "debug"]) {
  console[level] = (...args) => {
    const text = args.map((a) => (a instanceof Error ? errText(a) : typeof a === "string" ? a : JSON.stringify(a))).join(" ");
    if (fromSpec()) return;
    if (rec) rec.logs.push({ level, text });
    else process.stderr.write(`${level}: ${text}\n`);
  };
}
process.on("unhandledRejection", (e) => {
  if (rec) rec.logs.push({ level: "unhandledRejection", text: errText(e) });
});

// ------------------------------ determinism -------------------------------

const clock = { now: NOW };
/** The page's `Date` under `page.clock.setFixedTime()` (its timers still run on `clock`). */
let fixedTime = null;
const RealDate = Date;
class FakeDate extends RealDate {
  constructor(...a) {
    if (a.length === 0) super(fixedTime ?? clock.now);
    else super(...a);
  }
  static now() {
    return fixedTime ?? clock.now;
  }
}
globalThis.Date = FakeDate;
// The boot guard stamps its marker with the page load (each load's own).
let pageLoad = NOW - PAGE_LOAD_MS;
Object.defineProperty(globalThis.performance, "timeOrigin", { configurable: true, get: () => pageLoad });
let uuidN = 0;
Object.defineProperty(globalThis.crypto, "randomUUID", {
  configurable: true,
  value: () => `00000000-0000-4000-8000-${String(++uuidN).padStart(12, "0")}`,
});
let rndByte = 0;
Object.defineProperty(globalThis.crypto, "getRandomValues", {
  configurable: true,
  value: (arr) => {
    for (let i = 0; i < arr.length; i++) arr[i] = (rndByte++ * 37 + 11) & 0xff;
    return arr;
  },
});
const realRandom = Math.random;

// -------------------------------- DOM shim --------------------------------

class MemStorage {
  #m = new Map();
  get length() {
    return this.#m.size;
  }
  key(i) {
    return [...this.#m.keys()][i] ?? null;
  }
  getItem(k) {
    return this.#m.has(k) ? this.#m.get(k) : null;
  }
  setItem(k, v) {
    this.#m.set(k, String(v));
  }
  removeItem(k) {
    this.#m.delete(k);
  }
  clear() {
    this.#m.clear();
  }
  dump() {
    return Object.fromEntries(this.#m);
  }
}
const sessionStorage = new MemStorage();
const localStorage = new MemStorage();
let locationObj = new URL("about:blank");
const history = {
  state: null,
  replaceState(state, _t, url) {
    rec.history.push({ op: "replaceState", url: String(url) });
    this.state = state;
    locationObj.href = new URL(url, locationObj.href).href;
  },
  pushState(state, _t, url) {
    rec.history.push({ op: "pushState", url: String(url) });
    this.state = state;
    locationObj.href = new URL(url, locationObj.href).href;
  },
};
const docTarget = new EventTarget();
const document = {
  nodeType: 9,
  nodeName: "#document",
  hidden: false,
  visibilityState: "visible",
  activeElement: null,
  body: null,
  ownerDocument: null,
  addEventListener: docTarget.addEventListener.bind(docTarget),
  removeEventListener: docTarget.removeEventListener.bind(docTarget),
  dispatchEvent: docTarget.dispatchEvent.bind(docTarget),
};
const container = {
  nodeType: 1,
  nodeName: "DIV",
  tagName: "DIV",
  namespaceURI: "http://www.w3.org/1999/xhtml",
  ownerDocument: document,
  textContent: "",
  addEventListener() {},
  removeEventListener() {},
};
const winTarget = new EventTarget();
globalThis.window = {
  get location() {
    return locationObj;
  },
  history,
  sessionStorage,
  localStorage,
  document,
  event: undefined,
  EventSource: undefined,
  HTMLIFrameElement: class HTMLIFrameElement {},
  addEventListener: winTarget.addEventListener.bind(winTarget),
  removeEventListener: winTarget.removeEventListener.bind(winTarget),
  dispatchEvent: (e) => {
    rec.windowEvents.push({ type: e.type, detail: enc(e.detail ?? null) });
    return winTarget.dispatchEvent(e);
  },
};
globalThis.document = document;

// ------------------------ the spec's routes (fetch) -----------------------

const { urlMatches } = createRequire(import.meta.url)(REAL_NM + "playwright-core/lib/utils/isomorphic/urlMatch.js");

/** Why the current test can't be captured, once it is known. */
class Uncapturable extends Error {}
/** The page's routes and what the test is up to (see `newRun`). */
let run = null;

/**
 * Answers for requests no route of the spec answers: what the e2e server
 * says about a session it never created. app/api/sessions/route.ts GET: no
 * live session; app/api/sessions/all/route.ts: no JSONL;
 * app/api/sessions/open-tabs/route.ts GET: no saved strip;
 * app/api/sessions/[id]/advisor/route.ts and
 * app/api/sessions/[id]/pending-prompts/route.ts GET: 404 "session not
 * found"; app/api/sessions/[id]/suggested-messages/route.ts and
 * app/api/sessions/[id]/goal-messages/route.ts GET: no cwd, no uuids;
 * app/api/sessions/[id]/recap/route.ts POST: 404. (And
 * app/api/sessions/[id]/stream/route.ts: 404, see `connect`.)
 * app/api/customizations/[id]/route.ts GET (route.ts:22-28): the record
 * the spec wrote, see `customizationAnswer`. app/api/sessions/route.ts
 * POST starts a real session: `REAL`.
 */
const REAL = "real";
const SERVER = [
  ["GET", /^\/api\/sessions(\?.*)?$/, { status: 200, body: [] }],
  ["GET", /^\/api\/sessions\/all(\?.*)?$/, { status: 200, body: { sessions: [], accountsConfigured: 0 } }],
  ["GET", /^\/api\/sessions\/open-tabs(\?.*)?$/, { status: 200, body: { tabs: [], activeId: null } }],
  ["GET", /^\/api\/sessions\/[^/]+\/(advisor|pending-prompts)$/, { status: 404, body: { error: "session not found" } }],
  ["GET", /^\/api\/sessions\/[^/]+\/(suggested-messages|goal-messages)$/, { status: 200, body: { uuids: [] } }],
  ["POST", /^\/api\/sessions\/[^/]+\/recap$/, { status: 404, body: { error: "session not found" } }],
  ["GET", /^\/api\/customizations\/[^/?]+$/, (path) => customizationAnswer(decodeURIComponent(path.split("/")[3]))],
  ["POST", /^\/api\/sessions$/, REAL],
];

/**
 * `GET /api/customizations/<id>` on the e2e server, whose HOME is the e2e
 * HOME (playwright.config.ts:184): the record in
 * `~/.claude/.claudius/customizations/index.json` (customizations-store.ts:
 * 93-94, `readShape` 121-133: a missing file or another shape reads as no
 * records; `getCustomization` 147-150), spread with its `srcDir`
 * (`customizationSrcDir` 113-115) as route.ts:26 builds it; none: 404
 * `{ error: "not found" }` (route.ts:25). The spec writes that index through
 * the test process's `fs`, which keeps it in the temp dir.
 */
function customizationAnswer(id) {
  const root = join(E2E_HOME, ".claude", ".claudius", "customizations");
  let shape = { version: 1, customizations: [], publishes: [] };
  const index = join(root, "index.json");
  if (fs.existsSync(index)) {
    const parsed = JSON.parse(fs.readFileSync(index, "utf8"));
    if (parsed.version === 1 && Array.isArray(parsed.customizations) && Array.isArray(parsed.publishes)) shape = parsed;
  }
  const c = shape.customizations.find((x) => x.id === id);
  if (!c) return { status: 404, body: { error: "not found" } };
  return { status: 200, body: { ...c, srcDir: join(root, id, "src") } };
}
/** The NULL-body statuses `new Response` accepts. */
const NULL_BODY_STATUSES = new Set([204, 205, 304]);

function lowerHeaders(h) {
  const o = {};
  for (const [k, v] of Object.entries(h ?? {})) o[k.toLowerCase()] = String(v);
  return o;
}

/** Playwright's `Request` for a request the page makes. */
function playwrightRequest(req) {
  return {
    method: () => req.method,
    url: () => req.url,
    postData: () => req.body ?? null,
    postDataJSON: () => (req.body === undefined ? null : JSON.parse(req.body)),
    postDataBuffer: () => (req.body === undefined ? null : Buffer.from(req.body)),
    headers: () => lowerHeaders(req.headers),
    allHeaders: async () => lowerHeaders(req.headers),
    headerValue: async (n) => lowerHeaders(req.headers)[n.toLowerCase()] ?? null,
    resourceType: () => req.resourceType,
    isNavigationRequest: () => false,
    frame: () => ({ url: () => locationObj.href }),
  };
}

/** A `route.fulfill` options object as the response the page gets. */
function fulfilled(o = {}) {
  if (o.path !== undefined || o.response !== undefined) throw new Uncapturable("a route fulfills from a file or a fetched response");
  const headers = lowerHeaders(o.headers);
  let body = "";
  if (o.json !== undefined) {
    body = JSON.stringify(o.json);
    headers["content-type"] ??= "application/json";
  } else if (o.body !== undefined) {
    body = typeof o.body === "string" ? o.body : Buffer.from(o.body).toString("utf8");
  }
  if (o.contentType !== undefined) headers["content-type"] = o.contentType;
  return { status: o.status ?? 200, headers, body };
}

/**
 * What the spec's routes do with a request: `{ kind: "fulfill", status,
 * headers, body }`, `{ kind: "abort" }`, `{ kind: "pending" }` (a handler
 * that never decides) or `{ kind: "server" }` (no route answers it).
 */
async function routeRequest(req) {
  const all = [...run.pageRoutes.slice().reverse(), ...run.contextRoutes.slice().reverse()];
  for (const r of all) {
    if (r.times !== undefined && r.times <= 0) continue;
    if (!urlMatches(BASE_URL, req.url, r.url)) continue;
    if (r.times !== undefined) r.times--;
    let decide;
    const decided = new Promise((res) => (decide = res));
    let done = false;
    const once = (d) => {
      if (done) throw new Error("Route is already handled!");
      done = true;
      decide(d);
    };
    const route = {
      request: () => playwrightRequest(req),
      fulfill: async (o) => once({ kind: "fulfill", ...fulfilled(o) }),
      fallback: async () => once({ kind: "fallback" }),
      continue: async () => once({ kind: "server" }),
      abort: async () => once({ kind: "abort" }),
      fetch: async () => {
        throw new Uncapturable("a route handler calls route.fetch()");
      },
    };
    const handler = Promise.resolve()
      .then(() => r.handler(route, route.request()))
      .then(
        () => null,
        (e) => e,
      );
    let d = await Promise.race([decided, handler.then((e) => (e ? { kind: "threw", error: e } : null))]);
    // A handler that returned without deciding: Playwright leaves the
    // request hanging (a later decision would land in a later step, which
    // the record notices).
    d ??= await Promise.race([decided, ticks(2).then(() => ({ kind: "pending" }))]);
    if (d.kind === "threw") {
      throw d.error instanceof Uncapturable ? d.error : new Uncapturable(`a route handler throws: ${errText(d.error)}`);
    }
    if (d.kind === "fallback") continue;
    return d;
  }
  return { kind: "server" };
}

async function ticks(n) {
  for (let i = 0; i < n; i++) await new Promise((r) => realSetImmediate(r));
}

/** The e2e server's answer (see SERVER), or the reason the test stops. */
function serverAnswer(method, url) {
  const path = new URL(url).pathname + new URL(url).search;
  const hit = SERVER.find(([m, re]) => m === method && re.test(path));
  if (!hit) throw new Uncapturable(`the chat's ${method} ${new URL(url).pathname} reaches the real server`);
  if (hit[2] === REAL) return { kind: REAL };
  const a = typeof hit[2] === "function" ? hit[2](new URL(url).pathname) : hit[2];
  return { kind: "fulfill", status: a.status, headers: { "content-type": "application/json" }, body: JSON.stringify(a.body) };
}

globalThis.fetch = async (input, init = {}) => {
  const url = String(input);
  const method = (init.method ?? "GET").toUpperCase();
  const entry = { method, url };
  if (init.headers) entry.headers = { ...init.headers };
  if (init.body !== undefined) entry.body = String(init.body);
  rec.fetches.push(entry);
  const abs = new URL(url, locationObj.href).href;
  let d;
  try {
    d = await routeRequest({ method, url: abs, headers: entry.headers, body: entry.body, resourceType: "fetch" });
    if (d.kind === "server") d = serverAnswer(method, abs);
  } catch (e) {
    run.abort ??= e instanceof Uncapturable ? e.message : `the fetch emulation throws: ${errText(e)}`;
    entry.pending = true;
    return new Promise(() => {});
  }
  if (entry.recorded) {
    // Its step is already recorded without it.
    run.abort ??= `the chat's ${method} ${new URL(abs).pathname} is answered a step late`;
    return new Promise(() => {});
  }
  if (d.kind === "pending") {
    entry.pending = true;
    return new Promise(() => {});
  }
  if (d.kind === REAL) {
    // The real session's answer: past what the capture can see.
    entry.pending = true;
    run.real = true;
    return new Promise(() => {});
  }
  if (d.kind === "abort") {
    entry.reject = "TypeError: Failed to fetch";
    throw new TypeError("Failed to fetch");
  }
  entry.response = { status: d.status, body: d.body };
  const body = NULL_BODY_STATUSES.has(d.status) ? null : d.body;
  return new Response(body, { status: d.status, headers: { "content-type": d.headers["content-type"] ?? "application/json" } });
};

// ---------------------------- fake EventSource ----------------------------

let sources = [];
/** Stream connections due: `{ es, due, seq }`. */
let browserQueue = [];
let browserSeq = 0;
class FakeEventSource {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSED = 2;
  constructor(url) {
    this.url = url;
    this.readyState = 0;
    this.onopen = null;
    this.onmessage = null;
    this.onerror = null;
    this.index = sources.length;
    /** The bodies (message lists, as JSON) its connections delivered. */
    this.delivered = [];
    this.retry = 3000;
    sources.push(this);
    rec.streams.push({ op: "open", es: this.index, url });
    browserQueue.push({ es: this, due: clock.now, seq: ++browserSeq });
  }
  close() {
    this.readyState = 2;
    rec.streams.push({ op: "close", es: this.index });
    browserQueue = browserQueue.filter((q) => q.es !== this);
  }
  addEventListener(type) {
    throw new Error(`unexpected EventSource.addEventListener(${type})`);
  }
}
/**
 * The hook builds its stream with `new EventSource(...)`: the global reads
 * `window.EventSource`, so an init script that wraps it is honored. A
 * stream the wrapper doesn't hand to the emulation is the spec's own.
 */
function GuardedEventSource(url, init) {
  const Ctor = window.EventSource;
  const es = new Ctor(url, init);
  if (!(es instanceof FakeEventSource)) run.abort ??= "an init script serves the session stream itself";
  return es;
}
Object.assign(GuardedEventSource, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
Object.defineProperty(globalThis, "EventSource", {
  configurable: true,
  get: () => (window.EventSource === FakeEventSource ? FakeEventSource : GuardedEventSource),
});

/** The WHATWG event stream parse of a body: its `message` events' data. */
function parseSse(text, es) {
  const messages = [];
  let data = null;
  let type = "";
  for (const line of text.split(/\r\n|\r|\n/)) {
    if (line === "") {
      if (data !== null) {
        if (type !== "" && type !== "message") throw new Uncapturable(`the stream sends a named event (${type})`);
        messages.push(data.join("\n"));
      }
      data = null;
      type = "";
      continue;
    }
    if (line.startsWith(":")) continue;
    const i = line.indexOf(":");
    const field = i < 0 ? line : line.slice(0, i);
    let value = i < 0 ? "" : line.slice(i + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "data") (data ??= []).push(value);
    else if (field === "event") type = value;
    else if (field === "retry" && /^\d+$/.test(value)) es.retry = Number(value);
  }
  return messages;
}

/** One connection of `es`: what the spec's routes answer for it. */
async function connect(es) {
  const abs = new URL(es.url, locationObj.href).href;
  const d = await routeRequest({ method: "GET", url: abs, headers: { accept: "text/event-stream" }, resourceType: "eventsource" });
  // The e2e server's stream for a session it never created is a 404: the
  // first connection's means the spec doesn't can the stream.
  if (d.kind === "server") return { kind: "server" };
  if (d.kind === "pending") return { kind: "pending" };
  if (d.kind === "abort") return { kind: "network" };
  const type = (d.headers["content-type"] ?? "").split(";")[0].trim().toLowerCase();
  if (d.status !== 200 || type !== "text/event-stream") return { kind: "fail", status: d.status };
  return { kind: "events", messages: parseSse(d.body, es) };
}

// --------------------------------- imports --------------------------------

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
const React = (await import(pathToFileURL(REAL_NM + "react/index.js").href)).default;
const { createRoot } = (await import(pathToFileURL(REAL_NM + "react-dom/client.js").href)).default;
const { useSession } = await import(pathToFileURL(join(repo, "lib/client/use-session.ts")).href);
const { act } = React;
if (typeof act !== "function") throw new Error("React.act missing (production build?)");
const { PathnameContext } = (
  await import(pathToFileURL(REAL_NM + "next/dist/shared/lib/hooks-client-context.shared-runtime.js").href)
).default;
const { AppRouterContext } = (
  await import(pathToFileURL(REAL_NM + "next/dist/shared/lib/app-router-context.shared-runtime.js").href)
).default;
const { jsx: reactJsx } = (await import(pathToFileURL(REAL_NM + "react/jsx-runtime.js").href)).default;
const { default: CustomizationChatPage } = await import(
  pathToFileURL(join(repo, "app/customize/[id]/chat/page.tsx")).href
);
const realSetImmediate = globalThis.setImmediate;

// ------------------------------- fake timers ------------------------------

let timers = new Map();
let timerSeq = 0;
function addTimer(kind, fn, ms, args) {
  // No page is up: the test's own timer, which the page's clock doesn't run.
  if (!rec) throw new Uncapturable("the test sets a timer of its own");
  const id = ++timerSeq;
  const delay = Number(ms) > 0 ? Number(ms) : 0;
  timers.set(id, { id, kind, ms: delay, due: clock.now + delay, fn, args });
  rec.timers.push({ op: "set", id, kind, ms: delay });
  return id;
}
function clearTimer(id) {
  if (!timers.has(id)) return;
  timers.delete(id);
  rec.timers.push({ op: "clear", id });
}
globalThis.setTimeout = (fn, ms, ...args) => addTimer("timeout", fn, ms, args);
globalThis.setInterval = (fn, ms, ...args) => addTimer("interval", fn, ms, args);
globalThis.clearTimeout = clearTimer;
globalThis.clearInterval = clearTimer;

async function drain() {
  for (let i = 0; i < 16; i++) await new Promise((r) => realSetImmediate(r));
}

/** Move the clock by `ms`, firing each timer that falls due, in due order. */
async function advance(ms) {
  const target = clock.now + ms;
  for (;;) {
    const next = [...timers.values()]
      .filter((t) => t.due <= target)
      .sort((a, b) => a.due - b.due || a.id - b.id)[0];
    if (!next) break;
    clock.now = next.due;
    if (next.kind === "interval") next.due += Math.max(1, next.ms);
    else timers.delete(next.id);
    rec.timers.push({ op: "fire", id: next.id });
    await act(async () => {
      next.fn(...next.args);
      await drain();
    });
  }
  clock.now = target;
}

// -------------------------------- encoding --------------------------------

const RECORDS = new Set(["toolProgress", "tasks", "subagentMessages", "backgroundBashes", "scheduledLoops"]);
const def = (o, k, v) => Object.defineProperty(o, k, { value: v, enumerable: true, writable: true, configurable: true });

function enc(v) {
  if (v === undefined) return { $undefined: true };
  if (typeof v === "number") {
    if (Number.isNaN(v)) return { $num: "NaN" };
    if (Object.is(v, -0)) return { $num: "-0" };
    if (!Number.isFinite(v)) return { $num: String(v) };
    return v;
  }
  if (typeof v === "function") return { $function: v.name };
  if (v === null || typeof v !== "object") return v;
  if (v instanceof Set) return [...v].map(enc);
  if (Array.isArray(v)) return v.map((x) => (x === undefined ? null : enc(x)));
  const o = {};
  for (const [k, x] of Object.entries(v)) if (x !== undefined) def(o, k, enc(x));
  return o;
}

function snapshot(hookValue) {
  const o = {};
  for (const [k, v] of Object.entries(hookValue)) {
    if (typeof v === "function") continue;
    if (RECORDS.has(k) && v && typeof v === "object") {
      def(o, k, Object.entries(v).map(([rk, rv]) => [rk, enc(rv)]));
    } else {
      def(o, k, enc(v));
    }
  }
  return o;
}

// --------------------------------- driver ---------------------------------

let latest = null;
/** A workspace chat: ChatSurface.tsx:317 with `kind: "workspace"`. */
function Probe({ id }) {
  latest = useSession({
    defaultCwd: null,
    pane: null,
    restoreLastActive: true,
    context: { kind: "workspace", id },
  });
  return null;
}

/** The customization chat page's load: what its ChatSurface got, where its router went. */
let surface = null;
/** ChatSurface on the customization chat page (STUBS): its `useSession` call, ChatSurface.tsx:317. */
function ChatSurfaceStub({ kind, id, cwd, variant = "main", split }) {
  surface.onMount({ kind, id, cwd });
  latest = useSession({
    defaultCwd: kind === "customization" ? cwd : null,
    pane: variant === "split" ? { sessionId: split?.sessionId ?? null } : null,
    restoreLastActive: variant !== "window",
    context: { kind, id },
  });
  return null;
}

/** The app router the customization chat page reads (`useRouter`): its calls are recorded. */
function appRouter() {
  const call = (op) => (url) => {
    rec.history.push({ op: `router.${op}`, url: String(url) });
    surface.routed = String(url);
  };
  return { push: call("push"), replace: call("replace"), back() {}, forward() {}, refresh() {}, hmrRefresh() {}, prefetch() {} };
}

/** A scenario's stream connections, at most. */
const MAX_CONNECTIONS = 8;
/** How long after the mount the clock may wait for the hook's own rebuild. */
const HORIZON_MS = 60_000;
/** A scenario's steps, at most (a runaway guard). */
const MAX_STEPS = 2000;

/**
 * The test's `n`th page load (0: the first) on `load.href` (a customization
 * chat when `load.customization`): mount the hook with the routes the test
 * has set up and feed it the stream. Returns the scenario and the URL the
 * page is on when it ends, and, for a page whose stream played (`live`),
 * the page itself: still mounted, for the hook actions the test calls on it
 * before it closes it.
 */
async function simulate(load, n) {
  const page = new URL(load.href);
  const href = page.href;
  // A new document in the same tab: its clock origin, timers, streams and
  // init scripts start afresh; the tab's storage stays.
  if (n > 0) {
    clock.now += PAGE_LOAD_MS;
    window.EventSource = FakeEventSource;
    Math.random = realRandom;
  }
  const start = clock.now;
  pageLoad = start - PAGE_LOAD_MS;
  timers = new Map();
  timerSeq = 0;
  sources = [];
  browserQueue = [];
  browserSeq = 0;
  latest = null;
  run.real = false;
  run.assigned = null;
  locationObj = page;
  locationObj.assign = (url) => {
    rec.history.push({ op: "assign", url: String(url) });
    // The tab navigates there (followed after a hook action, see `captureTest`).
    run.assigned = new URL(String(url), locationObj.href).href;
  };
  history.state = null;
  document.hidden = false;
  document.visibilityState = "visible";
  rec = freshRec();
  for (const s of run.initScripts) {
    if (typeof s.script !== "function") throw new Uncapturable("an init script is not a function");
    try {
      s.script(s.arg);
    } catch (e) {
      throw new Uncapturable(`an init script throws in node: ${errText(e)}`);
    }
  }
  const storage0 = sessionStorage.dump();
  rec = freshRec();
  fixedTime = run.fixedTime;
  // The page's own crypto: the test process's draws don't reach it.
  uuidN = 0;
  rndByte = 0;

  let prevState = {};
  let prevStorage = JSON.stringify(sessionStorage.dump());
  const record = (extra) => {
    if (run.abort) throw new Uncapturable(run.abort);
    // A request still unanswered here stays so (see `fetch`).
    for (const f of rec.fetches) {
      f.recorded = true;
      if (!f.response && !f.reject) f.pending = true;
    }
    const full = snapshot(latest);
    const state = {};
    for (const [k, v] of Object.entries(full)) {
      if (JSON.stringify(v) !== JSON.stringify(prevState[k])) def(state, k, v);
    }
    prevState = full;
    const r = { ...extra, at: clock.now, state };
    for (const [k, list] of Object.entries(rec)) {
      if (list.length > 0) r[k] = k === "fetches" ? list.map(({ recorded, ...f }) => (void recorded, f)) : list;
    }
    const storage = JSON.stringify(sessionStorage.dump());
    if (storage !== prevStorage) r.storage = sessionStorage.dump();
    prevStorage = storage;
    rec = freshRec();
    return r;
  };

  /** What the customization chat page did before its chat mounted. */
  const cut = () => {
    const r = {};
    for (const f of rec.fetches) {
      f.recorded = true;
      if (!f.response && !f.reject) f.pending = true;
    }
    for (const [k, list] of Object.entries(rec)) {
      if (list.length > 0) r[k] = k === "fetches" ? list.map(({ recorded, ...f }) => (void recorded, f)) : list;
    }
    rec = freshRec();
    return r;
  };
  surface = { mounted: null, routed: null, page: null };
  surface.onMount = (props) => {
    if (surface.mounted) return;
    surface.mounted = props;
    surface.page = cut();
  };

  const pathname = page.pathname;
  const workspaceId = pathname.replace(/^\/|\/$/g, "");
  const router = appRouter();
  const el = load.customization
    ? () =>
        React.createElement(
          PathnameContext.Provider,
          { value: pathname },
          React.createElement(AppRouterContext.Provider, { value: router }, React.createElement(CustomizationChatPage)),
        )
    : () =>
        React.createElement(
          PathnameContext.Provider,
          { value: pathname },
          React.createElement(Probe, { id: workspaceId }),
        );
  const root = createRoot(container);
  const mounted = { root };
  /** The page outlives the call (`live`, below): its unload is the caller's. */
  let handedOver = false;
  /** Unmount the page as it unloads: no React cleanup reaches the tab's storage. */
  const unload = async () => {
    const kept = [sessionStorage.dump(), localStorage.dump()];
    rec = freshRec();
    await act(async () => {
      mounted.root.unmount();
      await drain();
    });
    mounted.root = null;
    rec = null;
    for (const [store, dump] of [
      [sessionStorage, kept[0]],
      [localStorage, kept[1]],
    ]) {
      store.clear();
      for (const [k, v] of Object.entries(dump)) store.setItem(k, v);
    }
  };
  const scenario = (fields) => {
    const context = surface.mounted
      ? { kind: surface.mounted.kind, id: surface.mounted.id }
      : load.customization
        ? null
        : { kind: "workspace", id: workspaceId };
    return {
      url: href,
      pathname,
      ...(n > 0 ? { start } : {}),
      ...(surface.page ? { page: surface.page } : {}),
      ...(surface.mounted?.kind === "customization" && typeof surface.mounted.cwd === "string" ? { defaultCwd: surface.mounted.cwd } : {}),
      ...(context ? { context } : {}),
      ...(fixedTime === null ? {} : { fixedTime }),
      ...(Object.keys(storage0).length > 0 ? { storage: storage0 } : {}),
      ...fields,
    };
  };
  try {
    await act(async () => {
      root.render(el());
      await drain();
      // The customization chat page: its fetch, then its chat.
      for (let i = 0; load.customization && !surface.mounted && i < 4; i++) await drain();
      if (load.customization && surface.mounted) await drain();
    });
    if (run.abort) throw new Uncapturable(run.abort);
    if (load.customization && !surface.mounted) {
      surface.page = cut();
      if (surface.page.fetches?.some((f) => f.pending)) {
        throw new Uncapturable("the customization chat page's fetch is never answered");
      }
      // A 404 sent the router away, another failure shows an error: no chat.
      const left = surface.routed === null ? href : new URL(surface.routed, href).href;
      await unload();
      return { sc: scenario({ noChat: true }), url: left };
    }
    const first = browserQueue.shift();
    if (!first && !run.real) throw new Uncapturable("the chat opens no stream");
    if (browserQueue.length > 0) throw new Uncapturable("the boot opens two streams");
    if (!first) {
      // The boot's session is a real one (see REAL): nothing past its create.
      const prelude = record({ uuids: uuidN });
      const left = locationObj.href;
      await unload();
      if (timers.size !== 0) throw new Error(`${run.name}: timers left after unmount: ${[...timers.keys()]}`);
      return { sc: scenario({ noStream: true, prelude, steps: [] }), url: left };
    }
    const conn = await connect(first.es);
    if (conn.kind === "server") throw new Uncapturable("no route serves the session stream");
    if (conn.kind === "pending") throw new Uncapturable("the stream route waits on the test body");
    let connections = 1;
    const steps = [];
    /** A step: the clock moves by `dt`, then `input` runs in one act(). */
    const step = async (dt, extra, input) => {
      await advance(dt);
      if (input) {
        await act(async () => {
          input();
          await drain();
        });
      }
      steps.push(record({ dt, ...extra }));
      if (steps.length > MAX_STEPS) throw new Error(`${run.name}: more than ${MAX_STEPS} steps`);
    };
    const fail = (es, readyState) => () => {
      es.readyState = readyState;
      es.onerror?.({ type: "error" });
    };
    /** What a connection's answer does to `es`, its first step `dt` after now. */
    let stop = false;
    const deliver = async (es, conn, dt, opened) => {
      const source = es.index;
      if (conn.kind === "events") {
        if (!opened) {
          await step(dt, { es: "open", source }, () => {
            es.readyState = 1;
            es.onopen?.({ type: "open" });
          });
        }
        for (const data of conn.messages) {
          if (es.readyState === 2) break;
          await step(0, { data, source }, () => es.onmessage?.({ type: "message", data }));
        }
        const body = JSON.stringify(conn.messages);
        const repeat = es.delivered.at(-1) === body;
        es.delivered.push(body);
        if (repeat || connections >= MAX_CONNECTIONS) {
          stop = true;
          return;
        }
        if (es.readyState === 2) return;
        await step(0, { es: "error", readyState: 0, source }, fail(es, 0));
        if (es.readyState !== 2) browserQueue.push({ es, due: clock.now + es.retry, seq: ++browserSeq });
      } else if (conn.kind === "network") {
        await step(dt, { es: "error", readyState: 0, source }, fail(es, 0));
        if (es.readyState !== 2) browserQueue.push({ es, due: clock.now + es.retry, seq: ++browserSeq });
      } else {
        // A failed answer, or the e2e server's 404 for a session it never
        // created: the browser gives up on this EventSource.
        await step(dt, { es: "error", readyState: 2, source }, fail(es, 2));
      }
    };

    let prelude;
    if (conn.kind === "events") {
      await act(async () => {
        first.es.readyState = 1;
        first.es.onopen?.({ type: "open" });
        await drain();
      });
      prelude = record({ eventSource: first.es.url, uuids: uuidN });
      await deliver(first.es, conn, 0, true);
    } else {
      prelude = record({ eventSource: first.es.url, uuids: uuidN });
      await deliver(first.es, conn, 0, false);
    }
    while (!stop) {
      browserQueue.sort((a, b) => a.due - b.due || a.seq - b.seq);
      const next = browserQueue.shift();
      if (!next) {
        const newest = sources.at(-1);
        const due = [...timers.values()].filter((t) => t.kind === "timeout").map((t) => t.due);
        if (newest?.readyState === 2 && due.length > 0 && Math.min(...due) <= start + HORIZON_MS) {
          await step(Math.min(...due) - clock.now, {}, null);
          continue;
        }
        break;
      }
      const dt = next.due - clock.now;
      // The browser asks at the due time (a route may read the clock).
      await advance(dt);
      if (next.es.readyState === 2) {
        // The hook closed it on the way.
        steps.push(record({ dt }));
        continue;
      }
      const c = await connect(next.es);
      connections++;
      if (c.kind === "pending") {
        steps.push(record({ dt }));
        continue;
      }
      // `advance` already moved the clock: the step's own move is 0, but the
      // record keeps the whole `dt` (the replay moves it in one go).
      const before = steps.length;
      await deliver(next.es, c.kind === "server" ? { kind: "fail", status: 404 } : c, 0, false);
      if (steps.length > before) steps[before].dt = dt;
      if (connections >= MAX_CONNECTIONS) stop = true;
    }
    const left = locationObj.href;
    // The page stays up until the test leaves it (U21e4): a hook action the
    // spec's click calls on it is one more step of this scenario.
    handedOver = true;
    const live = {
      /** The hook's value now. */
      state: () => latest,
      /** Call the hook's `name` action, as client-session-golden.mjs does: one step. */
      action: (name, args) => step(0, { action: name, args }, () => latest[name](...args)),
      /** The tab leaves the page (a navigation). */
      close: async () => {
        await unload();
        if (timers.size !== 0) throw new Error(`${run.name}: timers left after unmount: ${[...timers.keys()]}`);
      },
    };
    return { sc: scenario({ ...(conn.kind === "events" ? {} : { noOpen: true }), prelude, steps }), url: left, live };
  } finally {
    if (mounted.root && !handedOver) {
      rec = freshRec();
      await act(async () => {
        mounted.root.unmount();
        await drain();
      });
      rec = null;
    }
  }
}

// ----------------------------- Playwright stubs ---------------------------

class Skipped extends Error {}

function newSuite(title, parent) {
  return { title, parent, items: [], beforeEach: [], beforeAll: [], conds: [], skip: null };
}
let collecting = null;
let running = null;

const expectStub = new Proxy(
  function expect(subject) {
    // A plain value is checked by the test process (and doesn't reach the
    // page): the stub lets it pass, as it does a locator (only built after a
    // chat load). The page is the browser's: after a chat load, what the
    // spec asserts about it is the UI's (it passes).
    if (subject !== run?.page || run.loads > 0) {
      return new Proxy({}, { get: (_t, k) => (typeof k === "symbol" || k === "then" ? undefined : k === "not" || k === "resolves" || k === "rejects" ? expectStub(subject) : () => undefined) });
    }
    return new Proxy(
      {},
      {
        get(_t, k) {
          if (typeof k === "symbol" || k === "then") return undefined;
          if (k === "not" || k === "resolves" || k === "rejects" || k === "soft") return expectStub();
          return () => {
            throw new Uncapturable(`an assertion on the page (${String(k)}) runs ${where()}`);
          };
        },
      },
    );
  },
  {
    get(t, k) {
      if (k === "extend" || k === "configure") return () => expectStub;
      if (k === "soft" || k === "poll") return t;
      return t[k];
    },
  },
);

const testStub = (() => {
  const add = (title, a, b, flags = {}) => {
    const fn = typeof a === "function" ? a : b;
    collecting.suite.items.push({ kind: "test", title, fn, suite: collecting.suite, ...flags });
  };
  const t = (title, a, b) => add(title, a, b);
  t.only = t;
  const skipLike = (kind) => (...args) => {
    if (typeof args[0] === "string" && typeof args.at(-1) === "function") {
      add(args[0], args[1], args[2], { skip: kind });
      return;
    }
    if (running) {
      const cond = args.length === 0 ? true : typeof args[0] === "function" ? args[0](running.fixtures) : args[0];
      if (cond) throw new Skipped(`test.${kind}(${args[1] ? JSON.stringify(args[1]) : ""}) in Playwright`);
      return;
    }
    collecting.suite.conds.push({ kind, cond: args.length === 0 ? true : args[0], reason: args[1] });
  };
  t.skip = skipLike("skip");
  t.fixme = skipLike("fixme");
  t.fail = (...args) => {
    if (typeof args[0] === "string" && typeof args.at(-1) === "function") add(args[0], args[1], args[2]);
  };
  t.slow = () => {};
  t.setTimeout = () => {};
  const describe = (title, a, b, skip = null) => {
    const fn = typeof a === "function" ? a : b;
    const s = newSuite(title, collecting.suite);
    s.skip = skip;
    collecting.suite.items.push({ kind: "suite", suite: s });
    const prev = collecting.suite;
    collecting.suite = s;
    try {
      fn();
    } finally {
      collecting.suite = prev;
    }
  };
  describe.only = describe;
  describe.serial = describe;
  describe.parallel = describe;
  describe.skip = (title, a, b) => describe(title, a, b, "skip");
  describe.fixme = (title, a, b) => describe(title, a, b, "fixme");
  describe.configure = () => {};
  t.describe = describe;
  t.beforeEach = (a, b) => collecting.suite.beforeEach.push(typeof a === "function" ? a : b);
  t.beforeAll = (a, b) => collecting.suite.beforeAll.push(typeof a === "function" ? a : b);
  t.afterEach = () => {};
  t.afterAll = () => {};
  t.use = () => {};
  t.step = async (_title, fn) => fn();
  t.info = () => running?.info;
  t.extend = () => t;
  t.expect = expectStub;
  return t;
})();

/**
 * A call the stub page can't make: before the first chat load it ends the
 * test with the call as the reason; after one it stops the capture there
 * (`stop`) and the body runs on against inert stand-ins (`inert`).
 */
function unsupported(path) {
  const f = new Proxy(function () {}, {
    apply() {
      const reason = `the test calls ${path}() ${where()}`;
      if (!(run?.loads > 0)) throw new Uncapturable(reason);
      run.stop ??= reason;
      goInert(run);
      return inert();
    },
    get(_t, k) {
      if (typeof k === "symbol" || k === "then") return undefined;
      return unsupported(`${path}.${String(k)}`);
    },
  });
  return f;
}

/** Where the test is when it stops: before any page, on the one it loaded, or after a chat load. */
const where = () =>
  run?.loads > 0
    ? `after its ${ordinal(run.loads)} chat load`
    : run?.at
      ? `on ${run.at}, before any chat loads`
      : "before the chat loads";
const ordinal = (n) => `${n}${["th", "st", "nd", "rd"][n % 100 > 10 && n % 100 < 14 ? 0 : Math.min(n % 10, 4) % 4]}`;

/** The calls that build a locator (after a chat load: a stand-in the spec asserts on). */
const LOCATOR_CALLS = new Set([
  "locator",
  "getByTestId",
  "getByText",
  "getByRole",
  "getByLabel",
  "getByPlaceholder",
  "getByTitle",
  "getByAltText",
  "frameLocator",
  "contentFrame",
  "first",
  "last",
  "nth",
  "filter",
  "and",
  "or",
]);
/** The locator calls that keep its target (a test id stays the one it names). */
const SAME_TARGET = new Set(["first", "last", "nth"]);
/**
 * A locator after a chat load: more locators, a picture, a click
 * BETWEEN_LOADS follows (on the test id it names, `testId`), or (any other
 * call) a stop.
 */
function locator(path, testId = null) {
  return new Proxy(
    {},
    {
      get(_t, k) {
        if (typeof k === "symbol" || k === "then") return undefined;
        if (LOCATOR_CALLS.has(k)) {
          return (...a) => locator(`${path}.${k}()`, k === "getByTestId" ? String(a[0]) : SAME_TARGET.has(k) ? testId : null);
        }
        if (k === "screenshot") return async () => undefined;
        if (k === "click" && testId !== null && Object.hasOwn(BETWEEN_LOADS.click, testId)) {
          return (...a) => between(`${path}.click`, BETWEEN_LOADS.click[testId], a);
        }
        return unsupported(`${path}.${k}`);
      },
    },
  );
}
/** `page.keyboard` after a chat load: a press BETWEEN_LOADS follows, or a stop. */
const keyboard = new Proxy(
  {},
  {
    get(_t, k) {
      if (typeof k === "symbol" || k === "then") return undefined;
      if (k === "press") {
        return (key, ...a) => {
          const hit = typeof key === "string" && Object.hasOwn(BETWEEN_LOADS.press, key) ? BETWEEN_LOADS.press[key] : null;
          return between("page.keyboard.press", hit, a);
        };
      }
      return unsupported(`page.keyboard.${String(k)}`);
    },
  },
);
/** `page.evaluate` after a chat load: a storage read runs against the window shim, anything else stops. */
function evaluate(fn, ...a) {
  if (run.inert) return inert();
  if (typeof fn !== "function" || a.length > 0 || !run.live || !STORAGE_READ.test(fn.toString())) {
    return unsupported("page.evaluate")();
  }
  return Promise.resolve(fn());
}
/** The page calls after a chat load that don't reach the hook. */
const AFTER_LOAD_NOOPS = new Set(["screenshot", "waitForURL", "waitForLoadState", "waitForTimeout", "bringToFront"]);

/**
 * The interactions with a chat page the capture follows (U21e4): a click on
 * a test id (`click`, no options) and a key press (`press`, no options).
 * `action`: the `useSession` action it calls, recorded as a step; none: it
 * reaches no `useSession` call. `when(hook)`: the hook state under which
 * that holds (else the capture stops there). Paths are the repo's, lines
 * at HEAD.
 *
 * Where a click lands besides its own handler: the hook's capture-phase
 * document click listener returns at once for a target outside an
 * `a[href]` (lib/client/use-session.ts:1547-1550; none of these is in
 * one); the window / document `mousedown` listeners are registered only
 * while a menu is open, and close it (e.g. components/chat/StatusLine.tsx:
 * 738-747, SessionPicker.tsx:42-52, ModeSelector.tsx:99-108).
 *
 * Where a key press lands besides the composer (it doesn't stop the
 * event): ChatSurface's window `keydown` listeners match Ctrl/Cmd+F and
 * Escape with the find bar open (components/chat/ChatSurface.tsx:979-992,
 * component state only), the `session.focusTitle` / `view.focusMode`
 * bindings (:1000-1008, :1017-1024; defaults Cmd+Alt+T and Cmd+.,
 * lib/client/shortcuts.ts) and Shift+Tab (:1200-1215, the one that calls
 * `session.setPermissionMode`); no default binding in lib/client/shortcuts.ts
 * is Ctrl+C or Escape. Escape also reaches the permission prompt, which
 * denies (components/chat/PermissionPrompt.tsx:113-120, mounted while
 * `session.pendingPermission`, ChatSurface.tsx:3116-3123:
 * `session.resolvePermission`) and the MCP elicitation, which cancels
 * (McpElicitationPrompt.tsx:65-68; ChatSurface.tsx:3132-3137:
 * `session.resolveElicitation`); the resurrected-ask modal's Escape only
 * clears ChatSurface state (AskUserQuestionPrompt.tsx:263-270, :73;
 * ChatSurface.tsx:3168). The other window `keydown` listeners close a
 * menu, picker or overlay while it is open, or match their own bindings.
 */
const BETWEEN_LOADS = {
  click: {
    // "Open anyway" (components/chat/SkippedSessionNotice.tsx:36-37,
    // `onClick={onOpenAnyway}`; ChatSurface.tsx:2660-2664 passes
    // `session.openSkippedBootSession`), shown only with a skipped session
    // (SkippedSessionNotice.tsx:21). use-session.ts:5639-5651: the force
    // key, then `location.assign` to `?session=<id>`.
    "skipped-session-open-anyway": { action: "openSkippedBootSession", when: (s) => s.skippedBootSession !== null },
    // The composer (PromptInput.tsx:2117-2119): its handlers are composition,
    // change, keydown and paste (:2125-2220), none for a click or focus; its
    // ancestors up to ChatSurface's `<main>` have none either (PromptInput.tsx:
    // 1936, 2060-2065 (drag only); ChatSurface.tsx:2325-2329, 2907).
    "prompt-input": { when: () => true },
    // "Don't ask me again" (ResumeFromSummaryPanel.tsx:72-75, `onNever`):
    // ChatSurface.tsx:2888-2892 sets its own state, the per-browser pref
    // (useResumeFromSummary.ts:39-46: localStorage and an event only that
    // hook's subscription hears, :26-33) and a toast (ChatSurface.tsx:
    // 1156-1165).
    "resume-summary-never": { when: () => true },
  },
  press: {
    // The composer's Ctrl+C (PromptInput.tsx:1416-1428): with no selection,
    // `pending` (ChatSurface.tsx:2910) interrupts through `onInterrupt` =
    // `session.interrupt` (:2919); idle, `clearInput()` (PromptInput.tsx:
    // 991-1027) resets the composer's state and sends the composer's own
    // `DELETE /prompt-draft`.
    "Control+c": { when: (s) => !s.pending },
    // The composer's Escape (PromptInput.tsx:1447-1457): a second one within
    // 500 ms is `clearInput()`; the prompts above take it while pending.
    Escape: { when: (s) => !s.pendingPermission && !s.pendingElicitation },
  },
};
/** An `evaluate` that only reads storage (it calls nothing on the page). */
const STORAGE_READ = /^\(\)\s*=>\s*window\.(localStorage|sessionStorage)\.getItem\((?:"[^"\\]*"|'[^'\\]*')\)$/;

/**
 * A BETWEEN_LOADS interaction (`hit`, `path` its call) on the chat page:
 * a hook action runs as a step (the loop in `captureTest` does it), a
 * no-op settles; one not in the table, or off the page, stops the capture.
 */
function between(path, hit, args) {
  if (run.inert) return inert();
  if (!hit || args.length > 0 || !run.live) return unsupported(path)();
  if (!hit.when(run.live.state())) {
    run.stop ??= `the test calls ${path}() ${where()}, where it reaches the hook`;
    goInert(run);
    return inert();
  }
  if (!hit.action) return Promise.resolve(undefined);
  return new Promise((resume) => run.onLoad({ action: { name: hit.action, args: [], resume } }));
}

const never = () => new Promise(() => {});

/** How many inert calls a body may make before the run gives up on it. */
const INERT_BUDGET = 20_000;
/**
 * An inert stand-in for whatever a page call returns once the capture has
 * stopped: callable, awaitable (to itself), empty when iterated, "" as a
 * primitive. The body only runs on to learn whether a later chat load
 * follows.
 */
function inert() {
  return new Proxy(function () {}, {
    apply() {
      if (++run.inertCalls > INERT_BUDGET) throw new Error("the inert run is past its budget");
      return inert();
    },
    get(_t, k) {
      if (k === Symbol.toPrimitive) return () => "";
      if (k === Symbol.iterator) return function* () {};
      if (k === Symbol.asyncIterator) return async function* () {};
      if (typeof k === "symbol" || k === "then") return undefined;
      return inert();
    },
  });
}
/** The tab leaves the chat page that is up, if one is: it unloads. */
async function closeLive() {
  if (!run.live) return;
  const live = run.live;
  run.live = null;
  run.current = locationObj.href;
  await live.close();
}

/** Stop the capture of `r`: its pending waits answer with stand-ins. */
function goInert(r) {
  if (r.inert) return;
  r.inert = true;
  for (const w of r.waiters.splice(0)) w(inert());
}

/**
 * The chat page a navigation lands on (`{ href, customization }`), or null
 * (another page).
 */
function chatUrl(url) {
  const u = new URL(url, BASE_URL);
  if (u.origin !== BASE_URL) return null;
  if (u.pathname === "/") return { href: `${BASE_URL}${CHAT_PATH}${u.search}`, customization: false };
  if (/^\/wks_[a-f0-9]+\/?$/.test(u.pathname)) return { href: u.href, customization: false };
  if (/^\/customize\/[^/]+\/chat\/?$/.test(u.pathname)) return { href: u.href, customization: true };
  return null;
}

function newRun(name) {
  const r = {
    name,
    pageRoutes: [],
    contextRoutes: [],
    initScripts: [],
    abort: null,
    fixedTime: null,
    at: null,
    /** The page's URL (null: none yet). */
    current: null,
    /** The chat loads captured so far. */
    loads: 0,
    /** Why the capture stopped after a chat load, and whether a later one follows. */
    stop: null,
    later: false,
    inert: false,
    inertCalls: 0,
    /** The page waits the body has asked for: they answer once the capture stops. */
    waiters: [],
    /** A `POST /api/sessions` went to the real server (see REAL). */
    real: false,
    /** The chat page that is up (`simulate`'s `live`), until the tab leaves it. */
    live: null,
    /** Where the page's `location.assign` sent the tab (see `simulate`). */
    assigned: null,
  };
  /**
   * The next thing the body asks of the page: a chat load (`{ load: { href,
   * customization, resume } }`), a hook action on the chat page that is up
   * (`{ action: { name, args, resume } }`, see `between`), or leaving it for
   * another page (`{ leave: { href, resume } }`).
   */
  r.armLoad = () => {
    r.nextLoad = new Promise((res) => (r.onLoad = res));
  };
  r.armLoad();
  /** Load a chat page: settles once its scenario is recorded. */
  r.navigate = (chat) => {
    if (r.inert) {
      r.later = true;
      r.onLoad({ load: null });
      return never();
    }
    return new Promise((resume) => r.onLoad({ load: { ...chat, resume } }));
  };
  const routeApi = (list) => ({
    route: async (url, handler, opts) => {
      list.push({ url, handler, times: opts?.times });
    },
    unroute: async (url, handler) => {
      for (let i = list.length - 1; i >= 0; i--) {
        const same = typeof url === "string" || url instanceof RegExp ? String(list[i].url) === String(url) : list[i].url === url;
        if (same && (!handler || list[i].handler === handler)) list.splice(i, 1);
      }
    },
    unrouteAll: async () => {
      list.length = 0;
    },
  });
  const noop = async () => {};
  /** A wait the page would end (no page here): the test stalls on it. */
  const waits = (what) => () => {
    if (r.inert) return Promise.resolve(inert());
    r.waiting = what;
    return new Promise((res) => r.waiters.push(res));
  };
  const context = {
    ...routeApi(r.contextRoutes),
    addInitScript: async (script, arg) => {
      r.initScripts.push({ script, arg });
    },
    grantPermissions: noop,
    clearPermissions: noop,
    addCookies: noop,
    clearCookies: noop,
    setGeolocation: noop,
    on() {},
    off() {},
  };
  const page = {
    ...routeApi(r.pageRoutes),
    addInitScript: async (script, arg) => {
      r.initScripts.push({ script, arg });
    },
    on() {},
    once() {},
    off() {},
    removeListener() {},
    setViewportSize: noop,
    emulateMedia: noop,
    setDefaultTimeout() {},
    setDefaultNavigationTimeout() {},
    waitForRequest: waits("page.waitForRequest()"),
    waitForResponse: waits("page.waitForResponse()"),
    waitForEvent: waits("page.waitForEvent()"),
    context: () => context,
    url: () => (r.live ? locationObj.href : (r.current ?? "about:blank")),
    viewportSize: () => ({ width: 1280, height: 720 }),
    // Playwright's page clock: `install` at the current time is the clock
    // the scenario runs on anyway; `setFixedTime` pins the page's `Date`.
    clock: new Proxy(
      {
        install: async (o = {}) => {
          if (o.time !== undefined && +new Date(o.time) !== clock.now) {
            throw new Uncapturable("page.clock.install() at another time");
          }
        },
        setFixedTime: async (t) => {
          r.fixedTime = +new Date(t);
        },
      },
      {
        get(t, k) {
          if (k in t) return t[k];
          if (typeof k === "symbol" || k === "then") return undefined;
          return unsupported(`page.clock.${String(k)}`);
        },
      },
    ),
    goto: (url) => {
      const chat = chatUrl(url);
      if (!chat) {
        const href = new URL(url, BASE_URL).href;
        // The chat page that is up unloads.
        if (r.live) return new Promise((resume) => r.onLoad({ leave: { href, resume } }));
        r.at = new URL(href).pathname;
        r.current = href;
        return Promise.resolve(null);
      }
      return r.navigate(chat);
    },
    // The page's URL again: a chat load if it is a chat.
    reload: () => {
      const current = r.live ? locationObj.href : r.current;
      if (current === null) return unsupported("page.reload")();
      const chat = chatUrl(current);
      return chat ? r.navigate(chat) : Promise.resolve(null);
    },
  };
  r.page = new Proxy(page, {
    get(t, k) {
      if (k in t) return t[k];
      if (typeof k === "symbol" || k === "then") return undefined;
      if (r.loads > 0 && LOCATOR_CALLS.has(k)) {
        return (...a) => locator(`page.${k}()`, k === "getByTestId" ? String(a[0]) : null);
      }
      if (r.loads > 0 && AFTER_LOAD_NOOPS.has(k)) return async () => null;
      if (r.loads > 0 && k === "keyboard") return keyboard;
      if (r.loads > 0 && k === "evaluate") return evaluate;
      return unsupported(`page.${String(k)}`);
    },
  });
  r.context = new Proxy(context, {
    get(t, k) {
      if (k in t) return t[k];
      if (typeof k === "symbol" || k === "then") return undefined;
      return unsupported(`context.${String(k)}`);
    },
  });
  return r;
}

globalThis.__e2eStubs = {
  test: testStub,
  expect: expectStub,
  activateClaudiusWorkspace: async () => {},
  ChatSurface: ChatSurfaceStub,
  jsx: (type, props, key) => (typeof type === "string" ? null : reactJsx(type, props, key)),
};

/** The tests of a suite tree, in file order, with their suite chain. */
function flatten(suite, chain = []) {
  const outList = [];
  for (const item of suite.items) {
    if (item.kind === "suite") outList.push(...flatten(item.suite, [...chain, suite]));
    else outList.push({ ...item, chain: [...chain, suite] });
  }
  return outList;
}

/**
 * Run one test, recording what the chat does on each chat page it loads:
 * `{ scenarios, stop }` (the first load's scenario, then the later ones;
 * why the capture stopped short of a later load), or `{ reason }`.
 */
async function captureTest(file, t) {
  const titles = t.chain.map((s) => s.title).filter((x) => x);
  const name = [file, ...titles, t.title].join(" > ");
  for (const s of t.chain) {
    if (s.skip) return { reason: `test.describe.${s.skip} in Playwright` };
  }
  if (t.skip) return { reason: `test.${t.skip} in Playwright` };
  // A fresh world: the clock, uuids, storage, the e2e HOME and the browser's queue.
  clock.now = NOW;
  fixedTime = null;
  specRandom = 0;
  uuidN = 0;
  rndByte = 0;
  timers = new Map();
  timerSeq = 0;
  sources = [];
  browserQueue = [];
  browserSeq = 0;
  sessionStorage.clear();
  localStorage.clear();
  rmSync(join(ROOT_DIR, "e2e-home"), { recursive: true, force: true });
  window.EventSource = FakeEventSource;
  Math.random = realRandom;
  locationObj = new URL("about:blank");
  rec = null;
  run = newRun(name);
  const fixtures = {
    page: run.page,
    context: run.context,
    request: unsupported("request"),
    baseURL: BASE_URL,
    browserName: "chromium",
    isElectron: false,
  };
  const info = {
    title: t.title,
    titlePath: [...titles, t.title],
    project: { name: "chromium" },
    annotations: [],
    retry: 0,
    timeout: 30_000,
    outputDir: join(ROOT_DIR, "out"),
    outputPath: (...p) => join(ROOT_DIR, "out", ...p),
    attach: async () => {},
    skip: (...a) => testStub.skip(...a),
    fixme: (...a) => testStub.fixme(...a),
    fail: () => {},
    slow: () => {},
    setTimeout: () => {},
  };
  running = { fixtures, info };
  try {
    for (const s of t.chain) {
      for (const c of s.conds) {
        const v = typeof c.cond === "function" ? c.cond(fixtures) : c.cond;
        if (v) return { reason: `test.${c.kind}(${c.reason ? JSON.stringify(c.reason) : ""}) in Playwright` };
      }
      if (s.beforeAll.length > 0) return { reason: "a beforeAll hook (not stubbed)" };
    }
    const body = (async () => {
      for (const s of t.chain) for (const h of s.beforeEach) await h(fixtures, info);
      await t.fn(fixtures, info);
    })().then(
      () => ({ done: true }),
      (e) => ({ error: e }),
    );
    const scenarios = [];
    for (;;) {
      const ev = await Promise.race([
        body,
        run.nextLoad,
        // A body that awaits a page wait never settles: give it a while.
        ticks(200).then(() => ({ stalled: true })),
      ]);
      if (run.later) break;
      if (ev.leave) {
        // A `goto` to another page: the chat page unloads.
        run.armLoad();
        await closeLive();
        run.at = new URL(ev.leave.href).pathname;
        run.current = ev.leave.href;
        ev.leave.resume(null);
        continue;
      }
      let next = ev.load;
      if (ev.action) {
        // A click that calls a hook action (BETWEEN_LOADS): one more step of
        // the page's scenario.
        run.armLoad();
        run.assigned = null;
        try {
          await run.live.action(ev.action.name, ev.action.args);
        } catch (e) {
          if (!(e instanceof Uncapturable)) throw e;
          run.stop ??= `${e.message} (the ${ev.action.name} action ${where()})`;
          goInert(run);
          ev.action.resume(inert());
          continue;
        }
        const to = run.assigned;
        run.assigned = null;
        const chat = to === null ? null : chatUrl(to);
        if (!chat) {
          if (to !== null) {
            // The tab navigates to another page.
            await closeLive();
            run.at = new URL(to).pathname;
            run.current = to;
          }
          ev.action.resume(undefined);
          continue;
        }
        // `location.assign` to a chat page: the tab loads it, from the
        // call's time on (its `performance.timeOrigin`).
        next = { ...chat, resume: ev.action.resume };
      }
      if (next) {
        run.armLoad();
        await closeLive();
        let out;
        try {
          out = await simulate(next, scenarios.length);
        } catch (e) {
          if (!(e instanceof Uncapturable)) throw e;
          if (scenarios.length === 0) return { reason: e.message };
          // A later chat load the capture can't follow.
          run.stop ??= `${e.message} (its ${ordinal(scenarios.length + 1)} chat load)`;
          run.later = true;
          break;
        }
        const n = scenarios.length;
        scenarios.push({ name: n === 0 ? name : `${name} (load ${n + 1})`, ...out.sc });
        run.loads = scenarios.length;
        run.current = out.url;
        run.at = null;
        run.live = out.live ?? null;
        next.resume(null);
        continue;
      }
      if (scenarios.length === 0) {
        if (ev.stalled) return { reason: `the test waits for ${run.waiting ?? "something"} before the chat loads` };
        if (ev.error instanceof Skipped) return { reason: ev.error.message };
        if (ev.error instanceof Uncapturable) return { reason: ev.error.message };
        if (ev.error) return { reason: `the test throws before the chat loads: ${errText(ev.error)}` };
        return { reason: "the test never loads a chat page" };
      }
      // After a chat load: the body ended, or the inert run found no later load.
      if (ev.done || ev.error instanceof Skipped || run.inert) break;
      if (ev.stalled) {
        run.stop ??= `the test waits for ${run.waiting ?? "something"} ${where()}`;
        goInert(run);
        continue;
      }
      run.stop ??= ev.error instanceof Uncapturable ? `${ev.error.message} ${where()}` : `the test throws ${where()}: ${errText(ev.error)}`;
      break;
    }
    await closeLive();
    return { scenarios, stop: run.later ? run.stop : null };
  } finally {
    // A recorder error left a chat page up: take it down without the checks.
    if (run.live) {
      const live = run.live;
      run.live = null;
      await live.close().catch(() => {});
    }
    running = null;
    rec = null;
    fixedTime = null;
    Math.random = realRandom;
  }
}

// ------------------------- process.cwd() and writes -----------------------

// Reads under the fake cwd come from the repo, writes go to the temp dir;
// the fake e2e HOME is a temp dir.
process.cwd = () => FAKE_CWD;
const under = (p, dir) => typeof p === "string" && (p === dir || p.startsWith(`${dir}/`));
const home = (p) => (under(p, E2E_HOME) ? join(ROOT_DIR, "e2e-home", p.slice(E2E_HOME.length)) : p);
const toRepo = (p) => (under(p, FAKE_CWD) ? repo + p.slice(FAKE_CWD.length) : home(p));
const toTemp = (p) => (under(p, FAKE_CWD) ? join(ROOT_DIR, "cwd", p.slice(FAKE_CWD.length)) : home(p));
for (const [names, map] of [
  [["readFileSync", "existsSync", "statSync", "lstatSync", "readdirSync"], toRepo],
  [["mkdirSync", "writeFileSync", "appendFileSync", "rmSync", "unlinkSync", "renameSync", "copyFileSync"], toTemp],
]) {
  for (const name of names) {
    const real = fs[name];
    fs[name] = (...args) => real(...args.map((a) => map(a)));
  }
}
// The specs' own randomness (a customization id), counted per test.
let specRandom = 0;
nodeCrypto.randomBytes = (n, cb) => {
  const b = Buffer.alloc(n);
  for (let i = 0; i < n; i++) b[i] = (specRandom++ * 53 + 7) & 0xff;
  if (cb) {
    cb(null, b);
    return undefined;
  }
  return b;
};
nodeCrypto.randomUUID = () => `00000000-0000-4000-9000-${String(++specRandom).padStart(12, "0")}`;
syncBuiltinESMExports();

// ---------------------------------- run -----------------------------------

const specs = [];
const scenarios = [];
const byKey = new Map();
for (const file of cannedSpecs()) {
  const rel = `tests/e2e/${file}`;
  const root = newSuite("", null);
  collecting = { suite: root };
  // The spec loads at the mount time (a `Date.now()` at its top level reads
  // it), however far the spec before it ran the clock.
  clock.now = NOW;
  fixedTime = null;
  try {
    await import(pathToFileURL(join(SPEC_DIR, file)).href);
  } catch (e) {
    specs.push({ file: rel, tests: [], reason: `the spec doesn't load in node: ${errText(e)}` });
    continue;
  }
  collecting = null;
  const tests = [];
  for (const t of flatten(root)) {
    const titles = [...t.chain.map((s) => s.title).filter((x) => x), t.title];
    const r = await captureTest(rel, t);
    if (r.reason) {
      tests.push({ title: titles.join(" > "), reason: r.reason });
      continue;
    }
    const indices = r.scenarios.map(({ name, ...body }) => {
      const key = JSON.stringify(body);
      let index = byKey.get(key);
      if (index === undefined) {
        index = scenarios.length;
        byKey.set(key, index);
        scenarios.push({ name, ...body });
      }
      return index;
    });
    tests.push({
      title: titles.join(" > "),
      scenario: indices[0],
      ...(indices.length > 1 ? { later: indices.slice(1) } : {}),
      ...(r.stop ? { stop: r.stop } : {}),
    });
  }
  specs.push({ file: rel, tests });
}

/** JSON text with every non-ASCII UTF-16 unit as a JSON backslash-u escape. */
function asciiOnly(text) {
  let o = "";
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    o += c < 0x80 ? text[i] : `\\u${c.toString(16).padStart(4, "0")}`;
  }
  return o;
}

const text = `${JSON.stringify(
  { node: process.version, react: React.version, tz: process.env.TZ, now: NOW, baseURL: BASE_URL, specs, scenarios },
  null,
  1,
)}\n`;
writeFileSync(join(ROOT_DIR, "out.json"), asciiOnly(scannerSafeJson(text)));
process.exit(0);
