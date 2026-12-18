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
// the query) or a `/wks_<hex>` path. Before that, the page records
// `route` / `unroute` / `unrouteAll` (on the page and the context),
// `addInitScript` and `page.clock.setFixedTime()` (the page's `Date` reads
// that time, its timers still run: recorded as `fixedTime`);
// `page.clock.install()` at the current time, `goto` to any other page,
// `on`, `setViewportSize` and `grantPermissions` are no-ops, and a
// `waitFor*` never settles; anything else (an action, `evaluate`,
// `page.request`, an assertion on the page) ends the test with that call as
// the reason, as does a customization chat (/customize/<id>/chat mounts
// once the page reads its src dir: not modeled). Assertions on plain values
// pass. The body stops at the chat's `goto`: what the spec does on the page
// afterwards is UI.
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
// gives for a session it never created; any other request ends the test
// with the request as the reason.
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
// none for a wait) and what it did (`state` keys that changed, `fetches`,
// `timers`, `streams`, `windowEvents`, `history`, `logs`, `storage`), the
// same encodings. Console output from spec code is left out.
//
// The fixture lists every such spec (`specs`, by file) with each test's
// outcome: the index of its scenario (`scenarios`, deduplicated: tests that
// feed the chat the same way share one), or the reason it can't be
// captured. Written ASCII-only (and through scannerSafeJson) to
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
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-client/tests/fixtures/e2e_streams_golden.json");
const TZ = "America/New_York";
const NOW = 1763300000000;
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
          env: { PATH: process.env.PATH, HOME: root, TZ, E2E_STREAMS_GOLDEN_CHILD: root, CLAUDIUS_E2E_HOME: E2E_HOME },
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
  const steps = fixture.scenarios.reduce((n, s) => n + s.steps.length, 0);
  console.log(
    `wrote ${out.slice(repo.length + 1)}: ${fixture.specs.length} specs (${specsCaptured} captured), ` +
      `${tests.length} tests (${captured} captured), ${fixture.scenarios.length} scenarios, ${steps} steps (stable)`,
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
};
const STUB_SOURCES = {
  test: "const s = globalThis.__e2eStubs; export const test = s.test; export const expect = s.expect; export default s.test;",
  workspace: "export const activateClaudiusWorkspace = globalThis.__e2eStubs.activateClaudiusWorkspace;",
};

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const STUBS = ${JSON.stringify(STUBS)};
const STUB_SOURCES = ${JSON.stringify(STUB_SOURCES)};
function stubbed(url) {
  if (!url.startsWith("file:")) return null;
  const name = STUBS[fileURLToPath(url)];
  return name ? { url: "e2e-stub:" + name, shortCircuit: true } : null;
}
export async function resolve(spec, ctx, next) {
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
// The boot guard stamps its marker with the page load.
Object.defineProperty(globalThis.performance, "timeOrigin", { configurable: true, value: NOW - 5000 });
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
 */
const SERVER = [
  ["GET", /^\/api\/sessions(\?.*)?$/, { status: 200, body: [] }],
  ["GET", /^\/api\/sessions\/all(\?.*)?$/, { status: 200, body: { sessions: [], accountsConfigured: 0 } }],
  ["GET", /^\/api\/sessions\/open-tabs$/, { status: 200, body: { tabs: [], activeId: null } }],
  ["GET", /^\/api\/sessions\/[^/]+\/(advisor|pending-prompts)$/, { status: 404, body: { error: "session not found" } }],
  ["GET", /^\/api\/sessions\/[^/]+\/(suggested-messages|goal-messages)$/, { status: 200, body: { uuids: [] } }],
  ["POST", /^\/api\/sessions\/[^/]+\/recap$/, { status: 404, body: { error: "session not found" } }],
];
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
  return { kind: "fulfill", status: hit[2].status, headers: { "content-type": "application/json" }, body: JSON.stringify(hit[2].body) };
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
const realSetImmediate = globalThis.setImmediate;

// ------------------------------- fake timers ------------------------------

let timers = new Map();
let timerSeq = 0;
function addTimer(kind, fn, ms, args) {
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
function Probe() {
  latest = useSession({ defaultCwd: null });
  return null;
}

/** A scenario's stream connections, at most. */
const MAX_CONNECTIONS = 8;
/** How long after the mount the clock may wait for the hook's own rebuild. */
const HORIZON_MS = 60_000;
/** A scenario's steps, at most (a runaway guard). */
const MAX_STEPS = 2000;

/** Mount the hook on `pageUrl` with the routes the test set up; feed it the stream. */
async function simulate(pageUrl) {
  const page = new URL(pageUrl);
  const href = page.href;
  locationObj = page;
  locationObj.assign = (url) => rec.history.push({ op: "assign", url: String(url) });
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

  const pathname = page.pathname;
  const el = () => React.createElement(PathnameContext.Provider, { value: pathname }, React.createElement(Probe));
  const root = createRoot(container);
  const mounted = { root };
  try {
    await act(async () => {
      root.render(el());
      await drain();
    });
    if (run.abort) throw new Uncapturable(run.abort);
    const first = browserQueue.shift();
    if (!first) throw new Uncapturable("the chat opens no stream");
    if (browserQueue.length > 0) throw new Uncapturable("the boot opens two streams");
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
        if (newest?.readyState === 2 && due.length > 0 && Math.min(...due) <= NOW + HORIZON_MS) {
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
    rec = freshRec();
    await act(async () => {
      root.unmount();
      await drain();
    });
    mounted.root = null;
    if (timers.size !== 0) throw new Error(`${run.name}: timers left after unmount: ${[...timers.keys()]}`);
    rec = null;
    return {
      url: href,
      pathname,
      ...(fixedTime === null ? {} : { fixedTime }),
      ...(Object.keys(storage0).length > 0 ? { storage: storage0 } : {}),
      ...(conn.kind === "events" ? {} : { noOpen: true }),
      prelude,
      steps,
    };
  } finally {
    if (mounted.root) {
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
    // page): the stub lets it pass. The page is the browser's.
    if (subject !== run?.page) {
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

/** A call the stub page can't make before the chat loads. */
function unsupported(path) {
  const f = new Proxy(function () {}, {
    apply() {
      throw new Uncapturable(`the test calls ${path}() ${where()}`);
    },
    get(_t, k) {
      if (typeof k === "symbol" || k === "then") return undefined;
      return unsupported(`${path}.${String(k)}`);
    },
  });
  return f;
}

/** Where the test is when it stops: before any page, or on the one it loaded. */
const where = () => (run?.at ? `on ${run.at}, before any chat loads` : "before the chat loads");

/** The chat page a navigation lands on, or null (another page). */
function chatUrl(url) {
  const u = new URL(url, BASE_URL);
  if (u.origin !== BASE_URL) return null;
  if (u.pathname === "/") return `${BASE_URL}${CHAT_PATH}${u.search}`;
  if (/^\/wks_[a-f0-9]+\/?$/.test(u.pathname)) return u.href;
  if (/^\/customize\/[^/]+\/chat\/?$/.test(u.pathname)) {
    // ChatSurface mounts there once the page has read the customization's
    // src dir (its `defaultCwd`): not modeled.
    throw new Uncapturable("the test loads a customization chat (/customize/<id>/chat)");
  }
  return null;
}

function newRun(name) {
  const r = { name, pageRoutes: [], contextRoutes: [], initScripts: [], abort: null, fixedTime: null, at: null };
  let loadedResolve;
  r.loaded = new Promise((res) => (loadedResolve = res));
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
  const never = () => new Promise(() => {});
  /** A wait the page would end (no page here): the test stalls on it. */
  const waits = (what) => () => {
    r.waiting = what;
    return never();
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
    url: () => "about:blank",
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
        r.at = new URL(url, BASE_URL).pathname;
        return Promise.resolve(null);
      }
      loadedResolve(chat);
      return never();
    },
  };
  r.page = new Proxy(page, {
    get(t, k) {
      if (k in t) return t[k];
      if (typeof k === "symbol" || k === "then") return undefined;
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

/** Run one test up to its chat's load and record what the chat does. */
async function captureTest(file, t) {
  const titles = t.chain.map((s) => s.title).filter((x) => x);
  const name = [file, ...titles, t.title].join(" > ");
  for (const s of t.chain) {
    if (s.skip) return { reason: `test.describe.${s.skip} in Playwright` };
  }
  if (t.skip) return { reason: `test.${t.skip} in Playwright` };
  // A fresh world: the clock, uuids, storage and the browser's queue.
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
    })();
    const outcome = await Promise.race([
      body.then(
        () => ({ done: true }),
        (e) => ({ error: e }),
      ),
      run.loaded.then((url) => ({ url })),
      // A body that awaits a page wait never settles: give it a while.
      ticks(200).then(() => ({ stalled: true })),
    ]);
    if (outcome.stalled) {
      return { reason: `the test waits for ${run.waiting ?? "something"} before the chat loads` };
    }
    if (outcome.error instanceof Skipped) return { reason: outcome.error.message };
    if (outcome.error instanceof Uncapturable) return { reason: outcome.error.message };
    if (outcome.error) return { reason: `the test throws before the chat loads: ${errText(outcome.error)}` };
    if (outcome.done) return { reason: "the test never loads a chat page" };
    running = null;
    try {
      const sc = await simulate(outcome.url);
      return { scenario: { name, ...sc } };
    } catch (e) {
      if (e instanceof Uncapturable) return { reason: e.message };
      throw e;
    }
  } finally {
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
    const { name, ...body } = r.scenario;
    const key = JSON.stringify(body);
    let index = byKey.get(key);
    if (index === undefined) {
      index = scenarios.length;
      byKey.set(key, index);
      scenarios.push({ name, ...body });
    }
    tests.push({ title: titles.join(" > "), scenario: index });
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
