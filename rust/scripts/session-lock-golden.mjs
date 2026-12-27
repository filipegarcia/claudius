#!/usr/bin/env node
// Golden fixture for U23a's per-session owner lock, recorded from the TS
// sources:
//
//   node rust/scripts/session-lock-golden.mjs   (node@22: session.ts needs
//                                                better-sqlite3, which bun
//                                                can't load; builds
//                                                claudius-fake-claude)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp dir and a resolve hook for the extensionless /
// `@/` imports, twice (two temp roots); both recordings must agree byte for
// byte. The hook maps session.ts's SDK import to a shim that calls the real
// `query()` with `pathToClaudeCodeExecutable` set to the fake CLI, as
// session-create-golden.mjs does.
//
// Each case may first write the session's lock file
// (`~/.claude/.claudius/session-locks/<id>.json`): `lock` as the TS writes
// it (`JSON.stringify(lock, null, 2)` and a newline), or `lockText` as is.
// Then it POSTs `body` to the real `app/api/sessions/route.ts` and records:
// - `status` and `response` (the route's JSON);
// - `lockAfter`: the lock file afterwards, parsed (`lock`, null: none), and
//   `pretty`, whether its text is `JSON.stringify(parsed, null, 2)` and a
//   newline;
// - for a case with `after` (`afterTakeover`): the lock is rewritten to
//   `after.lock` (another process taking the session over), then
//   `POST /input` with `after.input` twice: `input*` (the first: the claim is
//   lost) and `inputAgain*` (the session is gone by then), `events`, the
//   `claim_lost` events a subscriber attached before the takeover saw, and
//   `lockAfter` (the taker's lock stays).
//
// Placeholders, in the case inputs and the outputs: `$ID` the case's session
// id, `$HOST` `os.hostname()`, `$LIVE` a live pid that isn't the server (here
// the recorder's parent; in the replay the test process) and `$LIVE_START`
// its `ps` start time, `$PID` / `$START` the server's own pid and start time,
// `$NOW` a `takenAt` the server stamped.
//
// Written to rust/crates/claudius-server/tests/fixtures/session_lock_golden.json
// and replayed on the real binary by crates/claudius-server/tests/session_lock.rs.
import { execFileSync, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { register } from "node:module";
import { hostname, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-server/tests/fixtures/session_lock_golden.json");

// ------------------------------- recording -------------------------------

if (!process.env.SESSION_LOCK_GOLDEN_CHILD) {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  const fake = join(rustDir, "target/debug/claudius-fake-claude");
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "session-lock-golden-")));
    try {
      const home = join(root, "home");
      const proc = join(root, "proc");
      mkdirSync(home);
      mkdirSync(proc);
      // db.ts reads its migrations from `process.cwd()/lib/server/db-migrations`.
      symlinkSync(join(repo, "lib"), join(proc, "lib"));
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: proc,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: home,
            CLAUDE_CONFIG_DIR: join(root, "config"),
            SESSION_LOCK_GOLDEN_CHILD: root,
            SESSION_LOCK_GOLDEN_FAKE: fake,
            FAKE_CLAUDE_SCRIPT: "{}",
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
  if (runs[0] !== runs[1]) {
    writeFileSync(join(tmpdir(), "session-lock-golden-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "session-lock-golden-run1.json"), runs[1]);
    throw new Error("the two recordings differ (both written to the temp dir)");
  }
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT_DIR = process.env.SESSION_LOCK_GOLDEN_CHILD;
const SDK = "@anthropic-ai/claude-agent-sdk";
const realSdk = import.meta.resolve(SDK);
const shim = join(ROOT_DIR, "sdk-shim.mjs");
writeFileSync(
  shim,
  `import * as real from ${JSON.stringify(realSdk)};
export * from ${JSON.stringify(realSdk)};
export function query(args) {
  return real.query({ ...args, options: { ...args.options, pathToClaudeCodeExecutable: process.env.SESSION_LOCK_GOLDEN_FAKE } });
}
`,
);

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const SHIM = ${JSON.stringify(pathToFileURL(shim).href)};
export async function resolve(spec, ctx, next) {
  if (spec === ${JSON.stringify(SDK)} && ctx.parentURL && ctx.parentURL.endsWith("/lib/server/session.ts")) {
    return { url: SHIM, shortCircuit: true };
  }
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
    // A bare CJS subpath without an exports map (\`next/server\`).
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const route = await import(join(repo, "app/api/sessions/route.ts"));
const inputRoute = await import(join(repo, "app/api/sessions/[id]/input/route.ts"));
const { sessionManager } = await import(join(repo, "lib/server/session-manager.ts"));
const locks = await import(join(repo, "lib/server/session-locks.ts"));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(pred, ms) {
  for (let t = 0; t < ms; t += 10) {
    if (pred()) return true;
    await sleep(10);
  }
  return pred();
}

const HOST = hostname();
const LIVE = process.ppid;
const LIVE_START = locks.pidStartTime(LIVE);
const PID = process.pid;
const START = locks.selfIdentity().pidStartedAt;
if (LIVE_START === null || START === null) throw new Error("ps can't read the start times");
const FIXED = 1767225600000;

const lockDir = join(process.env.HOME, ".claude", ".claudius", "session-locks");
const lockFile = (id) => join(lockDir, `${id}.json`);
const readText = (f) => {
  try {
    return readFileSync(f, "utf8");
  } catch {
    return null;
  }
};

/** A case input with its placeholders filled in. */
function fill(v, id) {
  if (v === "$ID") return id;
  if (v === "$HOST") return HOST;
  if (v === "$LIVE") return LIVE;
  if (v === "$LIVE_START") return LIVE_START;
  if (typeof v === "string") return v.split("$HOST").join(HOST).split("$ID").join(id);
  if (Array.isArray(v)) return v.map((x) => fill(x, id));
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fill(x, id)]));
  return v;
}

/** An owner or lock with its run-specific values as placeholders. */
function normLock(o) {
  if (!o || typeof o !== "object") return o;
  const r = {};
  for (const [k, v] of Object.entries(o)) {
    if (k === "pid") r[k] = v === PID ? "$PID" : v === LIVE ? "$LIVE" : v;
    // By the lock's pid: the two can start within the same second.
    else if (k === "pidStartedAt") {
      r[k] = o.pid === PID && v === START ? "$START" : o.pid === LIVE && v === LIVE_START ? "$LIVE_START" : v;
    }
    else if (k === "host") r[k] = v === HOST ? "$HOST" : v;
    else if (k === "takenAt") r[k] = v !== FIXED && v >= 1.5e12 && v <= 2.5e12 ? "$NOW" : v;
    else r[k] = v;
  }
  return r;
}
function normResponse(o, id) {
  if (!o || typeof o !== "object") return o;
  const r = {};
  for (const [k, v] of Object.entries(o)) {
    if (k === "owner") r[k] = normLock(v);
    else if (typeof v === "string") r[k] = id ? v.split(id).join("$ID").split(ROOT_DIR).join("$ROOT") : v.split(ROOT_DIR).join("$ROOT");
    else r[k] = v;
  }
  return r;
}

function writeLockCase(id, c) {
  mkdirSync(lockDir, { recursive: true });
  if (c.lock) writeFileSync(lockFile(id), `${JSON.stringify(fill(c.lock, id), null, 2)}\n`);
  else if (c.lockText !== undefined) writeFileSync(lockFile(id), fill(c.lockText, id));
}

function lockNow(id) {
  const text = readText(lockFile(id));
  if (text === null) return { lock: null, pretty: null };
  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { lock: text, pretty: false };
  }
  return { lock: normLock(parsed), pretty: text === `${JSON.stringify(parsed, null, 2)}\n` };
}

async function post(handler, url, body, params) {
  const res = await handler(
    new Request(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) }),
    params ? { params: Promise.resolve(params) } : undefined,
  );
  const text = await res.text();
  return { status: res.status, body: JSON.parse(text) };
}

// ------------------------------- the cases -------------------------------

const LIVE_LOCK = { pid: "$LIVE", pidStartedAt: null, host: "$HOST", takenAt: FIXED };
const CASES = [
  { name: "a free session", body: { resume: "$ID" } },
  { name: "a fresh session takes its lock too", fresh: true, body: {} },
  { name: "a live owner refuses the resume", lock: LIVE_LOCK, body: { resume: "$ID" } },
  {
    name: "a live owner whose start time matches",
    lock: { ...LIVE_LOCK, pidStartedAt: "$LIVE_START" },
    body: { resume: "$ID" },
  },
  { name: "takeover rewrites a live owner's lock", lock: LIVE_LOCK, body: { resume: "$ID", takeover: true } },
  { name: "takeover 1 is no takeover", lock: LIVE_LOCK, body: { resume: "$ID", takeover: 1 } },
  { name: "takeover \"true\" is no takeover", lock: LIVE_LOCK, body: { resume: "$ID", takeover: "true" } },
  { name: "a dead pid is stale", lock: { ...LIVE_LOCK, pid: 2147483646 }, body: { resume: "$ID" } },
  { name: "a reused pid is stale", lock: { ...LIVE_LOCK, pidStartedAt: 1000 }, body: { resume: "$ID" } },
  {
    name: "another host's lock holds",
    lock: { pid: 2147483646, pidStartedAt: 5, host: "elsewhere.invalid", takenAt: 1.5 },
    body: { resume: "$ID" },
  },
  { name: "a malformed lock is none", lockText: "{nope", body: { resume: "$ID" } },
  {
    name: "a lock with a string pid is none",
    lockText: '{"pid":"1","pidStartedAt":null,"host":"$HOST","takenAt":1}',
    body: { resume: "$ID" },
  },
  {
    name: "a lock without pidStartedAt is none",
    lockText: '{"pid":1,"host":"$HOST","takenAt":1}',
    body: { resume: "$ID" },
  },
  {
    name: "a live session whose lock was taken over refuses input",
    body: { resume: "$ID" },
    after: { lock: LIVE_LOCK, input: { text: "hi" } },
  },
];

const cases = [];
for (const [i, c] of CASES.entries()) {
  // A fixed, valid uuid per case (the route checks the resume id's shape).
  const caseId = `0b9c3a52-6f1e-4c8e-9d6a-${String(i).padStart(12, "0")}`;
  writeLockCase(caseId, c);
  const res = await post(route.POST, "http://localhost/api/sessions", fill(c.body, caseId));
  const id = c.fresh ? (typeof res.body.id === "string" ? res.body.id : null) : caseId;
  const rec = {
    name: c.name,
    ...(c.lock ? { lock: c.lock } : {}),
    ...(c.lockText !== undefined ? { lockText: c.lockText } : {}),
    body: c.body,
    status: res.status,
    response: normResponse(
      Object.fromEntries(Object.entries(res.body).filter(([k]) => k !== "cwd" && k !== "model")),
      id,
    ),
    lockAfter: lockNow(id),
  };
  const session = id ? sessionManager.get(id) : undefined;
  if (c.after && session) {
    const events = [];
    const unsubscribe = session.subscribe((e) => {
      if (e.type === "claim_lost") events.push(e);
    });
    writeFileSync(lockFile(id), `${JSON.stringify(fill(c.after.lock, id), null, 2)}\n`);
    const first = await post(inputRoute.POST, `http://localhost/api/sessions/${id}/input`, c.after.input, { id });
    await waitFor(() => !sessionManager.get(id), 10_000);
    const again = await post(inputRoute.POST, `http://localhost/api/sessions/${id}/input`, c.after.input, { id });
    unsubscribe();
    rec.afterTakeover = {
      lock: c.after.lock,
      input: c.after.input,
      inputStatus: first.status,
      inputResponse: normResponse(first.body, id),
      inputAgainStatus: again.status,
      inputAgainResponse: normResponse(again.body, id),
      events: events.map((e) => ({ type: e.type, owner: normLock(e.owner) })),
      lockAfter: lockNow(id),
    };
  }
  cases.push(rec);
  if (id && sessionManager.get(id)) {
    await sessionManager.remove(id);
    // Closing the session drops the lock it holds.
    if (existsSync(lockFile(id))) {
      const left = JSON.parse(readFileSync(lockFile(id), "utf8"));
      if (left.pid === PID) throw new Error(`${c.name}: remove left this process's lock`);
    }
  }
  rmSync(lockFile(caseId), { force: true });
  if (id) rmSync(lockFile(id), { force: true });
}

// A file, not stdout: `process.exit` would cut a piped stdout short.
writeFileSync(join(ROOT_DIR, "out.json"), JSON.stringify({ cases }));
process.exit(0);
