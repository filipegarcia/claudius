#!/usr/bin/env node
// Golden fixture for CC 2.1.314's permission-mode switch (R14s): a switch
// the engine refuses (an error `control_response`) rolls back, broadcasts
// `mode_changed` with the mode in use and reports `{mode, refused:
// {requested, reason}}`; switches run one at a time (`permissionModeChain`);
// the plan re-entry / auto-exit reminders are queued only once the engine
// took the switch; a closed transport isn't a refusal; and a host leaving
// auto (`leaveAutoIfModelUnsupported`) raises no notice when the engine
// refused to leave. Recorded from the TS sources:
//
//   node rust/scripts/permission-mode-switch-golden.mjs   (node@22:
//                                                          session.ts needs
//                                                          better-sqlite3;
//                                                          builds
//                                                          claudius-fake-claude)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp dir and a resolve hook for the extensionless /
// `@/` imports, twice (two temp roots); both recordings must agree byte for
// byte. The hook maps session.ts's SDK import to a shim that calls the real
// `query()` with `pathToClaudeCodeExecutable` set to the fake CLI.
//
// Each case runs the real `new Session(options).start()` in its own project
// dir against the fake CLI, with `script` as FAKE_CLAUDE_SCRIPT, the user
// settings.json written as `settings`, and the state bag seeded with
// `priorPlan` when given; once the CLI is up, it runs `ops` in order:
// - ["switch", mode]: `setPermissionMode(mode)`, not awaited (switches in a
//   row are concurrent);
// - ["await"]: await every switch started so far, in call order;
// - ["sent", n]: wait until the CLI has read n `set_permission_mode`
//   requests;
// - ["plan"]: send "plan:go" (the fake's ExitPlanMode round trip) and wait
//   for its `plan_approval_request`; ["acceptPlan"]: `resolvePlan(accept)`;
// - ["model", id]: `await setModel(id, "picker")`;
// - ["prompt", text]: send it and wait for the turn's `result`.
// Records:
// - `results`: what each switch resolved to, in call order;
// - `events`: the `mode_changed` / `model_changed` events buffered from the
//   first op on;
// - `mode`: `getPermissionMode()` afterwards;
// - `requests`: the modes of the `set_permission_mode` requests the CLI
//   read, in order;
// - `prompts`: the `message.content` of each user message the CLI read (the
//   queued reminders ride the next one);
// - `row`: the session row's `state` text (its CC 2.1.317
//   `permissionModeAt`, when taken during the case, reads "$NOW").
//
// Written to rust/crates/claudius-core/tests/fixtures/permission_mode_switch_golden.json
// and replayed by crates/claudius-core/tests/permission_mode_switch_golden.rs.
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-core/tests/fixtures/permission_mode_switch_golden.json");

// ------------------------------- recording -------------------------------

if (!process.env.PERMISSION_MODE_SWITCH_GOLDEN_CHILD) {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  const fake = join(rustDir, "target/debug/claudius-fake-claude");
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "permission-mode-switch-golden-")));
    try {
      const home = join(root, "home");
      mkdirSync(home);
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          // db.ts reads its migrations from `process.cwd()/lib/server/db-migrations`.
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: home,
            CLAUDE_CONFIG_DIR: join(root, "config"),
            NODE_OPTIONS: "--no-warnings",
            PERMISSION_MODE_SWITCH_GOLDEN_CHILD: root,
            PERMISSION_MODE_SWITCH_GOLDEN_FAKE: fake,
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
    writeFileSync(join(tmpdir(), "permission-mode-switch-golden-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "permission-mode-switch-golden-run1.json"), runs[1]);
    throw new Error("the two recordings differ (both written to the temp dir)");
  }
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases (SDK ${fixture.sdkVersion}, stable)`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT_DIR = process.env.PERMISSION_MODE_SWITCH_GOLDEN_CHILD;
const SDK = "@anthropic-ai/claude-agent-sdk";
const realSdk = import.meta.resolve(SDK);
const shim = join(ROOT_DIR, "sdk-shim.mjs");
writeFileSync(
  shim,
  `import * as real from ${JSON.stringify(realSdk)};
export * from ${JSON.stringify(realSdk)};
export function query(args) {
  return real.query({ ...args, options: { ...args.options, pathToClaudeCodeExecutable: process.env.PERMISSION_MODE_SWITCH_GOLDEN_FAKE } });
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

const { Session } = await import(join(repo, "lib/server/session.ts"));
const { openDb } = await import(join(repo, "lib/server/db.ts"));
const { mergeSessionState } = await import(join(repo, "lib/server/sessions-db.ts"));
const sdkVersion = JSON.parse(readFileSync(join(dirname(fileURLToPath(realSdk)), "package.json"), "utf8")).version;

// Non-ASCII without escapes in this file.
const EM_DASH = String.fromCodePoint(0x2014);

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

// --------------------------------- cases ---------------------------------

const REFUSAL = `set_permission_mode:bypassPermissions rejected ${EM_DASH} disabled by settings`;
const REFUSE = { set_permission_mode: { $error: REFUSAL } };
const sequence = (...entries) => ({ set_permission_mode: { $sequence: entries } });
const ACCEPT = { $response: {} };
const ERR = { $error: REFUSAL };
const MODELS = {
  models: [
    { value: "fake-model", displayName: "Fake" },
    { value: "no-auto", displayName: "No Auto", supportsAutoMode: false },
  ],
};
const S = (mode) => ["switch", mode];
const AWAIT = ["await"];
// A scripted turn: the fake would read "plan:" in the re-entry reminder as
// its built-in ExitPlanMode round trip.
const PROMPT = ["prompt", "script:[]"];

// [name, {start, options, settings, priorPlan, control, initialize, ops}]
const CASES = [
  // ---- one switch ----
  ["accepted", { ops: [S("plan"), AWAIT] }],
  ["refused: rolled back and reported", { control: REFUSE, ops: [S("bypassPermissions"), AWAIT] }],
  ["refused from plan", { start: "plan", control: REFUSE, ops: [S("acceptEdits"), AWAIT] }],
  ["refused to the mode in use", { start: "acceptEdits", control: REFUSE, ops: [S("acceptEdits"), AWAIT] }],
  ["refused with an empty reason", { control: { set_permission_mode: { $error: "" } }, ops: [S("plan"), AWAIT] }],
  // ---- reminders only once the engine took it ----
  ["accepted out of auto: the exit reminder", { start: "auto", ops: [S("default"), AWAIT, PROMPT] }],
  ["refused out of auto: no exit reminder", { start: "auto", control: REFUSE, ops: [S("default"), AWAIT, PROMPT] }],
  ["accepted into plan: the re-entry reminder", { priorPlan: "  1. Old plan\n2. Then this  ", ops: [S("plan"), AWAIT, PROMPT] }],
  ["refused into plan: no re-entry reminder", { priorPlan: "1. Old plan", control: REFUSE, ops: [S("plan"), AWAIT, PROMPT] }],
  [
    "refused, then accepted into plan: one re-entry reminder",
    { priorPlan: "1. Old plan", control: sequence(ERR, ACCEPT), ops: [S("plan"), AWAIT, S("plan"), AWAIT, PROMPT] },
  ],
  // ---- one switch at a time ----
  ["a refused switch rolls back before the next applies", { control: sequence(ERR, ACCEPT), ops: [S("bypassPermissions"), S("acceptEdits"), AWAIT] }],
  ["two quick refusals end on the mode in use", { control: REFUSE, ops: [S("auto"), S("bypassPermissions"), AWAIT] }],
  ["accepted switches apply in call order", { ops: [S("plan"), S("acceptEdits"), S("default"), AWAIT] }],
  [
    "refused, accepted, refused",
    { control: sequence(ERR, ACCEPT, ERR), ops: [S("plan"), S("acceptEdits"), S("bypassPermissions"), AWAIT] },
  ],
  [
    "accepted out of auto, then refused back: one exit reminder",
    { start: "auto", control: sequence(ACCEPT, ERR), ops: [S("default"), S("auto"), AWAIT, PROMPT] },
  ],
  // ---- plan acceptance lands during the switch ----
  ["a refusal overtaken by plan acceptance keeps acceptEdits", { start: "plan", control: REFUSE, ops: [["plan"], S("default"), ["sent", 1], ["acceptPlan"], AWAIT] }],
  ["an acceptance overtaken by plan acceptance", { start: "plan", ops: [["plan"], S("default"), ["sent", 1], ["acceptPlan"], AWAIT] }],
  // ---- not a refusal ----
  ["the CLI exits during the switch: the pick is kept", { control: { set_permission_mode: { $no_reply: true, $emit: [{ $exit: 0 }] } }, ops: [S("acceptEdits"), AWAIT] }],
  ["an answered error that reads as a closed transport", { control: { set_permission_mode: { $error: "Query closed before response received" } }, ops: [S("acceptEdits"), AWAIT] }],
  ["an answered error naming a process exit", { control: { set_permission_mode: { $error: "Claude Code process exited with code 1" } }, ops: [S("plan"), AWAIT] }],
  // ---- coercions: the result names the mode applied ----
  ["restricted: bypass applies as default", { start: "acceptEdits", options: { restrictedMode: true }, ops: [S("bypassPermissions"), AWAIT] }],
  ["restricted: a refused bypass reports default", { start: "acceptEdits", options: { restrictedMode: true }, control: REFUSE, ops: [S("bypassPermissions"), AWAIT] }],
  ["auto disabled by settings applies as default", { start: "acceptEdits", settings: { disableAutoMode: "disable" }, ops: [S("auto"), AWAIT] }],
  ["a model without auto: auto applies as default", { start: "acceptEdits", options: { model: "no-auto" }, initialize: MODELS, ops: [S("auto"), AWAIT] }],
  // ---- the host leaving auto ----
  ["a model without auto takes the session out of auto", { start: "auto", initialize: MODELS, ops: [["model", "no-auto"], PROMPT] }],
  ["the engine refuses to leave auto: no notice", { start: "auto", initialize: MODELS, control: REFUSE, ops: [["model", "no-auto"], PROMPT] }],
];

// ------------------------------- recording ------------------------------

function normalize(value) {
  return JSON.parse(JSON.stringify(value).split(ROOT_DIR).join("$ROOT"));
}

// CC 2.1.317: a committed mode switch records when it happened in the state
// bag (`permissionModeAt`, epoch ms). A stamp taken while the case ran
// (`t0`..`t1`) reads "$NOW"; any other value is kept, so a wrong clock still
// shows (the two runs would differ).
function unstampRow(text, t0, t1) {
  if (typeof text !== "string") return text;
  let bag;
  try {
    bag = JSON.parse(text);
  } catch {
    return text;
  }
  if (!bag || typeof bag !== "object" || Array.isArray(bag)) return text;
  const at = bag.permissionModeAt;
  if (typeof at !== "number" || at < t0 || at > t1) return text;
  return JSON.stringify({ ...bag, permissionModeAt: "$NOW" });
}

const lines = (log) =>
  (readText(log) ?? "")
    .split("\n")
    .filter((l) => l.length > 0)
    .map((l) => {
      try {
        return JSON.parse(l);
      } catch {
        return null;
      }
    })
    .filter((m) => m !== null);
const switchRequests = (log) =>
  lines(log)
    .filter((m) => m.type === "control_request" && m.request?.subtype === "set_permission_mode")
    .map((m) => m.request.mode);
const results = (s) => s.buffer.filter((e) => e.type === "sdk" && e.message?.type === "result").length;

const settingsFile = join(process.env.HOME, ".claude", "settings.json");
mkdirSync(dirname(settingsFile), { recursive: true });

const cases = [];
for (const [i, [name, spec]] of CASES.entries()) {
  const id = `r14s-case-${i}`;
  const cwd = join(ROOT_DIR, "cases", String(i));
  mkdirSync(cwd, { recursive: true });
  const dir = join(ROOT_DIR, "io", String(i));
  mkdirSync(dir, { recursive: true });
  const log = join(dir, "stdin.log");
  // No feedback nudge (its roll is random).
  const settings = { feedbackSurveyRate: 0, ...(spec.settings ?? {}) };
  writeFileSync(settingsFile, `${JSON.stringify(settings, null, 2)}\n`);
  const script = JSON.stringify({
    ...(spec.initialize ? { initialize: spec.initialize } : {}),
    ...(spec.control ? { control: spec.control } : {}),
  });
  process.env.FAKE_CLAUDE_SCRIPT = script;
  process.env.FAKE_CLAUDE_LOG = log;
  if (spec.priorPlan !== undefined) await mergeSessionState(cwd, id, { priorPlan: spec.priorPlan });

  const start = spec.start ?? "default";
  const options = { permissionMode: start, ...(spec.options ?? {}) };
  const t0 = Date.now();
  const s = new Session({ id, cwd, ...options });
  await s.start();
  const live = [];
  s.subscribe((e) => {
    if (e.type !== "sdk") live.push(e);
  });
  const initialized = () => (readText(log) ?? "").includes('"subtype":"initialize"');
  if (!(await waitFor(initialized, 10_000))) throw new Error(`${name}: no initialize`);
  // The init's `get_settings` reply lands on its own; let it in first.
  if (!(await waitFor(() => live.some((e) => e.type === "effort_applied"), 10_000))) throw new Error(`${name}: no effort_applied`);
  // A session that starts in auto checks its model on the side; let it.
  await sleep(100);

  const mark = s.buffer.length;
  const pending = [];
  const settled = [];
  let planRequest = null;
  for (const op of spec.ops) {
    if (op[0] === "switch") {
      pending.push(s.setPermissionMode(op[1]));
    } else if (op[0] === "await") {
      for (const p of pending.splice(0)) settled.push(await p);
    } else if (op[0] === "sent") {
      if (!(await waitFor(() => switchRequests(log).length >= op[1], 15_000))) throw new Error(`${name}: switch never sent`);
    } else if (op[0] === "plan") {
      s.sendInput("plan:go");
      const found = () => s.buffer.find((e) => e.type === "plan_approval_request");
      if (!(await waitFor(() => found() !== undefined, 15_000))) throw new Error(`${name}: no plan request`);
      planRequest = found().requestId;
    } else if (op[0] === "acceptPlan") {
      await s.resolvePlan(planRequest, { kind: "accept" });
    } else if (op[0] === "model") {
      await s.setModel(op[1], "picker");
    } else if (op[0] === "prompt") {
      const before = results(s);
      s.sendInput(op[1]);
      if (!(await waitFor(() => results(s) > before, 15_000))) throw new Error(`${name}: no result`);
    } else {
      throw new Error(`unknown op ${op[0]}`);
    }
  }
  if (pending.length > 0) throw new Error(`${name}: a switch was never awaited`);
  // `mergeSessionState` is fire-and-forget.
  await sleep(150);
  const t1 = Date.now();

  const events = s.buffer.slice(mark).filter((e) => e.type === "mode_changed" || e.type === "model_changed");
  const row = (await openDb(cwd)).prepare("SELECT state FROM sessions WHERE id = ?").get(id);
  cases.push(
    normalize({
      name,
      id,
      start,
      options: spec.options ?? {},
      settings,
      priorPlan: spec.priorPlan ?? null,
      script,
      ops: spec.ops,
      results: settled,
      events,
      mode: s.getPermissionMode(),
      requests: switchRequests(log),
      prompts: lines(log)
        .filter((m) => m.type === "user")
        .map((m) => m.message?.content ?? null),
      row: unstampRow(row?.state ?? null, t0, t1),
    }),
  );
  await s.end();
}

// A file, not stdout: `process.exit` would cut a piped stdout short.
writeFileSync(join(ROOT_DIR, "out.json"), JSON.stringify({ sdkVersion, refusal: REFUSAL, cases }));
process.exit(0);
