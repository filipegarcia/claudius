#!/usr/bin/env node
// Golden fixture for `POST /api/sessions/:id/model`'s body handling (U21c1a),
// recorded from the TS sources:
//
//   node rust/scripts/session-model-golden.mjs    (node@22: session.ts needs
//                                                  better-sqlite3, which bun
//                                                  can't load; builds
//                                                  claudius-fake-claude)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp dir, no other env but PATH and the fake CLI's,
// and a resolve hook for the extensionless / `@/` imports, twice (two temp
// roots); both recordings must agree byte for byte. The hook maps
// session.ts's SDK import to a shim that calls the real `query()` with
// `pathToClaudeCodeExecutable` set to the fake CLI, so the control requests
// are the SDK's own. The child runs in `$ROOT/proc` (a `lib` symlink to the
// repo, for db.ts's migrations dir).
//
// The route hands `body?.model ?? undefined` to `Session.setModel` as it
// came (app/api/sessions/[id]/model/route.ts): a non-string or an empty
// string goes to the engine, the sessions row, the sticky user settings,
// the `model_changed` broadcast and the reply as it is. Each case creates a
// session through the real `app/api/sessions/route.ts` (`model:
// "start-model"`, `permissionMode` when the case gives one) in its own
// registered workspace dir, over the fake CLI with SCRIPT (its catalog, the
// model its `system/init` resolves, and a refusal of each session's second
// `set_model`), waits for the init, POSTs each of the case's `primes` and
// then its `body` (raw text) to the real model route, and records:
// - `primes`: each prime's status and reply;
// - `settingsBefore` / `settingsAfter`: the user settings.json text right
//   before the POST (the case's `settings`) and after it (null: no file);
// - `modeBefore` / `modeAfter`: the session's permission mode;
// - `dbBefore` / `dbAfter`: the sessions row's `model` and `typeof(model)`;
// - `status`, `contentType`, `reply` (the body text) and `thrown` (the
//   error's name when the route threw: Next answers an empty 500, V8's
//   message isn't compared);
// - `requests`: the `request` of each `set_model`, `set_permission_mode`
//   and `apply_flag_settings` control request the CLI got during the POST;
// - `events`: the `JSON.stringify` text (what the stream route sends) of each
//   `model_changed`, `mode_changed` and `advisor_disabled_on_model_change`
//   broadcast during the POST;
// - `resubscribe`: the `model_changed` (`source: "sdk"`) a new subscriber
//   gets afterwards (`this.model ?? this.sdkModel`, when truthy), or null;
// - `then` (a case with `then: "auto"`): the status, reply and mode after
//   POSTing `{"mode":"auto"}` to the real mode route, whose auto check reads
//   the model the switch stored (`this.model ?? this.sdkModel`, looked up
//   in the catalog by `===`).
// A warning's `randomUUID()` reads `$UUID` (checked to be a v4 id first).
// The settings file a case writes before the create is `createSettings`
// (BASE unless given), so a `null` file only meets the switch.
//
// Written to rust/crates/claudius-server/tests/fixtures/session_model_golden.json
// and replayed on the real binary by crates/claudius-server/tests/session_model.rs.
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
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-server/tests/fixtures/session_model_golden.json");

// The fake CLI's script for every session: a catalog with a fast-mode
// difference and a model without auto mode, `system/init` resolving to that
// model (the reset target in auto), and the second `set_model` of each
// session refused (the 409 cases prime one switch first).
const SCRIPT = {
  init: { model: "no-auto" },
  initialize: {
    models: [
      { value: "start-model", displayName: "Start", supportsFastMode: true },
      { value: "no-fast", displayName: "No Fast", supportsFastMode: false },
      { value: "no-auto", displayName: "No Auto", supportsAutoMode: false },
    ],
  },
  control: {
    set_model: { $sequence: [{ $response: {} }, { $error: "Model refused by the fake CLI" }] },
  },
};

// ------------------------------- recording -------------------------------

if (!process.env.SESSION_MODEL_GOLDEN_CHILD) {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  const fake = join(rustDir, "target/debug/claudius-fake-claude");
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "session-model-golden-")));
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
            SESSION_MODEL_GOLDEN_CHILD: root,
            SESSION_MODEL_GOLDEN_FAKE: fake,
            FAKE_CLAUDE_SCRIPT: JSON.stringify(SCRIPT),
            FAKE_CLAUDE_CONTROL_LOG: "control.log",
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
    writeFileSync(join(tmpdir(), "session-model-golden-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "session-model-golden-run1.json"), runs[1]);
    throw new Error("the two recordings differ (both written to the temp dir)");
  }
  const fixture = JSON.parse(runs[0]);
  const text = `${JSON.stringify(fixture, null, 1)}\n`;
  if (/[^\x00-\x7f]/.test(text)) throw new Error("the fixture isn't ASCII");
  writeFileSync(out, text);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases (SDK ${fixture.sdkVersion})`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT_DIR = process.env.SESSION_MODEL_GOLDEN_CHILD;
const SDK = "@anthropic-ai/claude-agent-sdk";
const realSdk = import.meta.resolve(SDK);
const shim = join(ROOT_DIR, "sdk-shim.mjs");
writeFileSync(
  shim,
  `import * as real from ${JSON.stringify(realSdk)};
export * from ${JSON.stringify(realSdk)};
export function query(args) {
  return real.query({ ...args, options: { ...args.options, pathToClaudeCodeExecutable: process.env.SESSION_MODEL_GOLDEN_FAKE } });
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

const createRoute = await import(join(repo, "app/api/sessions/route.ts"));
const modelRoute = await import(join(repo, "app/api/sessions/[id]/model/route.ts"));
const modeRoute = await import(join(repo, "app/api/sessions/[id]/mode/route.ts"));
const { sessionManager } = await import(join(repo, "lib/server/session-manager.ts"));
const { openDb } = await import(join(repo, "lib/server/db.ts"));
const sdkVersion = JSON.parse(readFileSync(join(dirname(fileURLToPath(realSdk)), "package.json"), "utf8")).version;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const readText = (f) => {
  try {
    return readFileSync(f, "utf8");
  } catch {
    return null;
  }
};

async function waitFor(pred, ms) {
  for (let t = 0; t < ms; t += 10) {
    if (pred()) return true;
    await sleep(10);
  }
  return pred();
}

/** Waits until `read()` stops changing for `quietMs`. */
async function settle(read, quietMs = 300, maxMs = 5000) {
  let last = read();
  let since = Date.now();
  const start = Date.now();
  while (Date.now() - start < maxMs) {
    await sleep(20);
    const now = read();
    if (now !== last) {
      last = now;
      since = Date.now();
    } else if (Date.now() - since >= quietMs) {
      return;
    }
  }
}

const HOME = process.env.HOME;
const settingsFile = join(HOME, ".claude", "settings.json");
mkdirSync(dirname(settingsFile), { recursive: true });

/** The control requests of these subtypes the CLI read, in order. */
const SUBTYPES = ["set_model", "set_permission_mode", "apply_flag_settings"];
function controlRequests(log) {
  const lines = (readText(log) ?? "").split("\n").filter((l) => l.trim());
  const outReqs = [];
  for (const line of lines) {
    const m = JSON.parse(line);
    if (m.type === "control_request" && SUBTYPES.includes(m.request?.subtype)) outReqs.push(m.request);
  }
  return outReqs;
}

/** The broadcasts a case records. */
const EVENT_TYPES = ["model_changed", "mode_changed", "advisor_disabled_on_model_change"];

const UUID_V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

// ------------------------------- the cases -------------------------------

const BASE = '{\n  "model": "start-model"\n}\n';
const ADVISOR = '{\n  "model": "start-model",\n  "advisorModel": "opus"\n}\n';

// `body` is the raw request text; `settings` the user settings.json text
// right before the POST (BASE unless given); `mode` the create's
// `permissionMode`; `primes` bodies POSTed first; `then: "auto"` a switch to
// auto afterwards.
const CASES = [
  { name: "no model key", body: "{}", then: "auto" },
  { name: "null model", body: '{"model":null}' },
  { name: "empty model", body: '{"model":""}', then: "auto" },
  { name: "number model", body: '{"model":5}', then: "auto" },
  { name: "number model written with a fraction", body: '{"model":5.0}' },
  { name: "zero model", body: '{"model":0}', then: "auto" },
  { name: "true model", body: '{"model":true}', then: "auto" },
  { name: "false model", body: '{"model":false}' },
  { name: "object model", body: '{"model":{}}', then: "auto" },
  { name: "empty array model", body: '{"model":[]}', then: "auto" },
  { name: "one-id array model", body: '{"model":["no-fast"]}' },
  { name: "array naming a model without auto", body: '{"model":["no-auto"]}', then: "auto" },
  { name: "two-id array model", body: '{"model":["a","b"]}' },
  { name: "catalog id", body: '{"model":"no-fast"}', then: "auto" },
  { name: "catalog id without auto, then auto", body: '{"model":"no-auto"}', then: "auto" },
  { name: "id outside the catalog", body: '{"model":"claude-opus-4-5"}' },
  { name: "padded id", body: '{"model":"  claude-opus-4-5  ","source":"chat_command"}' },
  { name: "1m-tagged id", body: '{"model":"my-gateway-model[1m]","source":"chat_command"}' },
  { name: "unknown id warns", body: '{"model":"my-gateway-model","source":"chat_command"}' },
  { name: "unknown id from the picker", body: '{"model":"my-gateway-model"}' },
  { name: "number model from a chat command", body: '{"model":5,"source":"chat_command"}' },
  { name: "array model from a chat command", body: '{"model":[],"source":"chat_command"}' },
  { name: "empty model from a chat command", body: '{"model":"","source":"chat_command"}' },
  // A `null` user settings file: setModel's settings write fails (logged);
  // a truthy id then reaches the warning's settings merge, which throws.
  { name: "number model from a chat command over a null settings file", settings: "null", body: '{"model":5,"source":"chat_command"}' },
  { name: "empty model from a chat command over a null settings file", settings: "null", body: '{"model":"","source":"chat_command"}' },
  { name: "zero model from a chat command over a null settings file", settings: "null", body: '{"model":0,"source":"chat_command"}' },
  { name: "number model from the picker over a null settings file", settings: "null", body: '{"model":5}' },
  { name: "not JSON", body: "{model:" },
  { name: "empty body", body: "" },
  { name: "array body", body: '["model"]' },
  { name: "string body", body: '"model"' },
  { name: "null body", body: "null" },
  { name: "number model drops the advisor", createSettings: ADVISOR, settings: ADVISOR, body: '{"model":5}' },
  { name: "reset drops the advisor", createSettings: ADVISOR, settings: ADVISOR, body: "{}" },
  { name: "reset in auto checks the model the SDK resolved", mode: "auto", body: "{}" },
  { name: "empty model in auto", mode: "auto", body: '{"model":""}' },
  { name: "number model in auto", mode: "auto", body: '{"model":5}' },
  { name: "catalog id without auto", mode: "auto", body: '{"model":"no-auto"}' },
  { name: "array naming a model without auto, in auto", mode: "auto", body: '{"model":["no-auto"]}' },
  // `current.model === desired` skips the write (the file keeps its own
  // spelling); an object or array is never the same value.
  { name: "the same id already in the settings", settings: '{"model":"no-fast"}', body: '{"model":"no-fast"}' },
  { name: "the same number already in the settings", settings: '{"model":5}', body: '{"model":5.0}' },
  { name: "the same boolean already in the settings", settings: '{"model":true}', body: '{"model":true}' },
  { name: "an equal array is a new value", settings: '{"model":[]}', body: '{"model":[]}' },
  { name: "no model already in the settings", settings: '{"other":1}', body: '{"model":""}' },
  { name: "refused after a number", primes: ['{"model":5}'], body: '{"model":"no-fast"}' },
  { name: "refused after an empty model", primes: ['{"model":""}'], body: '{"model":"no-fast"}' },
  { name: "refused after a reset", primes: ["{}"], body: '{"model":"no-fast"}' },
  { name: "refused after an array", primes: ['{"model":["x"]}'], body: "{}" },
  { name: "refused after a number written with a fraction", primes: ['{"model":5.0}'], body: '{"model":"no-fast"}' },
];

const dirs = CASES.map((_, i) => join(ROOT_DIR, "cases", String(i)));
for (const d of dirs) mkdirSync(d, { recursive: true });
const state = join(HOME, ".claude", ".claudius");
mkdirSync(state, { recursive: true });
writeFileSync(
  join(state, "workspaces.json"),
  `${JSON.stringify(
    {
      version: 1,
      workspaces: dirs.map((rootPath, i) => ({
        id: `wks_case${i}`,
        name: `case ${i}`,
        rootPath,
        icon: { kind: "letter", letter: "C", color: "#d97757" },
        createdAt: 1767225600000,
        updatedAt: 1767225600000,
      })),
    },
    null,
    2,
  )}\n`,
);

async function postModel(id, body) {
  try {
    const res = await modelRoute.POST(
      new Request(`http://localhost/api/sessions/${id}/model`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body,
      }),
      { params: Promise.resolve({ id }) },
    );
    return { status: res.status, contentType: res.headers.get("content-type"), reply: await res.text(), thrown: null };
  } catch (e) {
    // Next turns a handler's throw into an empty 500.
    return { status: 500, contentType: null, reply: "", thrown: e?.name ?? String(e) };
  }
}

/** `POST /:id/mode` with `{mode}`: its status, reply and the mode after. */
async function switchMode(session, id, mode) {
  const res = await modeRoute.POST(
    new Request(`http://localhost/api/sessions/${id}/mode`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ mode }),
    }),
    { params: Promise.resolve({ id }) },
  );
  return { mode, status: res.status, reply: await res.text(), modeAfter: session.getPermissionMode() };
}

async function dbRow(cwd, id) {
  const db = await openDb(cwd);
  return db.prepare("SELECT model, typeof(model) AS type FROM sessions WHERE id = ?").get(id) ?? null;
}

const cases = [];
for (const [i, c] of CASES.entries()) {
  const cwd = dirs[i];
  const log = join(cwd, "control.log");
  writeFileSync(settingsFile, c.createSettings ?? BASE);
  const created = await createRoute.POST(
    new Request("http://localhost/api/sessions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ cwd, model: "start-model", ...(c.mode ? { permissionMode: c.mode } : {}) }),
    }),
  );
  const createdText = await created.text();
  if (created.status !== 200) throw new Error(`${c.name}: create answered ${created.status} ${createdText}`);
  const id = JSON.parse(createdText).id;
  const session = sessionManager.get(id);
  if (!(await waitFor(() => session.sdkModel === "no-auto", 15_000))) throw new Error(`${c.name}: no system/init`);
  await settle(() => readText(log));
  const primes = [];
  for (const p of c.primes ?? []) {
    const r = await postModel(id, p);
    primes.push({ body: p, status: r.status, reply: r.reply });
  }
  writeFileSync(settingsFile, c.settings ?? BASE);
  await settle(() => readText(log));
  const before = controlRequests(log);
  if (!(c.primes ?? []).length && before.some((r) => r.subtype === "set_model")) {
    throw new Error(`${c.name}: a set_model before the switch`);
  }
  const settingsBefore = readText(settingsFile);
  const modeBefore = session.getPermissionMode();
  const dbBefore = await dbRow(cwd, id);

  const events = [];
  let live = false;
  const unsubscribe = session.subscribe((e) => {
    if (live && EVENT_TYPES.includes(e.type)) events.push(JSON.stringify(e));
  });
  live = true;
  const r = await postModel(id, c.body);
  await settle(() => readText(log));
  unsubscribe();
  const requests = controlRequests(log).slice(before.length);

  const snapshot = [];
  session.subscribe((e) => snapshot.push(e))();
  const sdkModel = snapshot.filter((e) => e.type === "model_changed" && e.source === "sdk").at(-1);

  // One `randomUUID()` per warning, on the reply and the broadcast.
  let reply = r.reply;
  let texts = events;
  const warningId = reply ? JSON.parse(reply).unrecognizedModelWarningId : undefined;
  if (warningId !== undefined) {
    if (!UUID_V4.test(warningId)) throw new Error(`${c.name}: not a v4 id: ${warningId}`);
    reply = reply.split(warningId).join("$UUID");
    texts = events.map((t) => t.split(warningId).join("$UUID"));
  }
  if (texts.some((t) => UUID_V4.test(t.match(/"unrecognizedModelWarningId":"([^"]*)"/)?.[1] ?? ""))) {
    throw new Error(`${c.name}: the broadcast's warning id isn't the reply's`);
  }
  for (const t of [reply, ...texts]) {
    if (t.includes(ROOT_DIR) || t.includes(id)) throw new Error(`${c.name}: a path or the session id in ${t}`);
  }

  cases.push({
    name: c.name,
    body: c.body,
    mode: c.mode ?? null,
    createSettings: c.createSettings ?? BASE,
    primes,
    settingsBefore,
    modeBefore,
    dbBefore,
    status: r.status,
    contentType: r.contentType,
    reply,
    thrown: r.thrown,
    requests,
    events: texts,
    resubscribe: sdkModel ? JSON.stringify(sdkModel) : null,
    dbAfter: await dbRow(cwd, id),
    settingsAfter: readText(settingsFile),
    modeAfter: session.getPermissionMode(),
    then: c.then ? await switchMode(session, id, c.then) : null,
  });
  await sessionManager.remove(id);
}
rmSync(settingsFile, { force: true });
if (!existsSync(ROOT_DIR)) throw new Error("temp root vanished");

// A file, not stdout: `process.exit` would cut a piped stdout short.
writeFileSync(join(ROOT_DIR, "out.json"), JSON.stringify({ sdkVersion, script: SCRIPT, cases }));
process.exit(0);
