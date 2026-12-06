#!/usr/bin/env node
// Golden fixture for CC 2.1.323's "Not run * rejected" (R14x): the session
// records the tool-use ids the user denied (`markUserRejected`, from
// `resolvePermission`'s deny and `resolvePlan`'s reject, cleared once it
// holds more than 200) and the consume loop re-stamps their error
// tool_results `user-rejected` (`stampUserRejectedToolResults`) before the
// `sdk` broadcast. Recorded from the TS sources:
//
//   node rust/scripts/user-rejected-golden.mjs   (node@22: session.ts needs
//                                                 better-sqlite3, which bun
//                                                 can't load; builds
//                                                 claudius-fake-claude)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp dir and a resolve hook for the extensionless /
// `@/` imports, twice (two temp roots); both recordings must agree byte for
// byte. The hook maps session.ts's SDK import to a shim that calls the real
// `query()` with one option added, `pathToClaudeCodeExecutable` (the fake
// CLI), as session-callbacks-golden.mjs does.
//
// Each case runs the real `new Session(options).start()` in its own project
// dir against the fake CLI with the case's `script` (FAKE_CLAUDE_SCRIPT),
// then sends one prompt. The turn's `$control` can_use_tool requests raise
// prompts, each answered in order with the case's next entry in `answers`
// through the real `resolvePermission` / `submitAskAnswer` / `resolvePlan`;
// the script's user messages then carry the CLI's tool_results. Records:
// - `live`: the `message` of every `sdk` user event from the script (not
//   the session's echo of the prompt) a subscriber that joined right after
//   `start()` got;
// - `late`: the same, from the replay a subscriber joining after the turn
//   gets (the buffered copy);
// - `tasks`: each `session_tasks` row's task id and the `message` of each
//   of its persisted `inner_messages` (the stored copy of a subagent's
//   messages);
// - `prompts`: how many prompts were answered (each answer must return
//   true).
//
// Written to rust/crates/claudius-core/tests/fixtures/user_rejected_golden.json
// and replayed by crates/claudius-core/tests/user_rejected_golden.rs.
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-core/tests/fixtures/user_rejected_golden.json");

// ------------------------------- recording -------------------------------

if (!process.env.USER_REJECTED_GOLDEN_CHILD) {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  const fake = join(rustDir, "target/debug/claudius-fake-claude");
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "user-rejected-golden-")));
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
            USER_REJECTED_GOLDEN_CHILD: root,
            USER_REJECTED_GOLDEN_FAKE: fake,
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
    writeFileSync(join(tmpdir(), "user-rejected-golden-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "user-rejected-golden-run1.json"), runs[1]);
    throw new Error("the two recordings differ (both written to the temp dir)");
  }
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases (SDK ${fixture.sdkVersion})`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT_DIR = process.env.USER_REJECTED_GOLDEN_CHILD;
const SDK = "@anthropic-ai/claude-agent-sdk";
const realSdk = import.meta.resolve(SDK);
const shim = join(ROOT_DIR, "sdk-shim.mjs");
writeFileSync(
  shim,
  `import * as real from ${JSON.stringify(realSdk)};
export * from ${JSON.stringify(realSdk)};
export function query(args) {
  return real.query({ ...args, options: { ...args.options, pathToClaudeCodeExecutable: process.env.USER_REJECTED_GOLDEN_FAKE } });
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
  for (let t = 0; t < ms; t += 2) {
    if (pred()) return true;
    await sleep(2);
  }
  return pred();
}

// ------------------------------- the world -------------------------------

const HOME = process.env.HOME;
mkdirSync(join(HOME, ".claude"), { recursive: true });
// No feedback nudge (its roll is random).
writeFileSync(join(HOME, ".claude", "settings.json"), `${JSON.stringify({ feedbackSurveyRate: 0 }, null, 2)}\n`);

// -------------------------------- steps ---------------------------------

const scriptText = (steps) => JSON.stringify({ turns: [{ steps, result: "done" }] });

const can = (tool, input, id, extra = {}) => ({
  $control: { subtype: "can_use_tool", tool_name: tool, input, ...(id === undefined ? {} : { tool_use_id: id }), ...extra },
});
const bash = (id, extra) => can("Bash", { command: "ls" }, id, extra);
let uuidN = 0;
// A user message carrying `content`; `extra` keys go after `uuid` unless
// `before` lists them (where `tool_result_meta` sits matters).
const user = (content, extra = {}, before = {}) => ({
  type: "user",
  ...before,
  message: { role: "user", content },
  parent_tool_use_id: null,
  session_id: "sess-r14x",
  uuid: `u-${++uuidN}`,
  ...extra,
});
// `isError` NO_FLAG leaves the key out.
const NO_FLAG = "no-flag";
const result = (id, isError = true, text = "The user doesn't want to proceed with this tool use.") => ({
  type: "tool_result",
  tool_use_id: id,
  content: text,
  ...(isError === NO_FLAG ? {} : { is_error: isError }),
});
const ruleMeta = (id, extra = {}) => ({ id, non_execution_kind: "permission-rule", ...extra });

const DENY = { perm: { kind: "deny" } };
const ALLOW = { perm: { kind: "allow_once" } };
const ids = (prefix, n) => Array.from({ length: n }, (_, i) => `${prefix}${i}`);
const denies = (list) => list.map((id) => bash(id));
const PLAN = "# Plan\n1. Edit the file\n";

// [name, {options, steps, answers}]
const CASES = [
  // ---- the stamp ----
  [
    "deny, then the engine's permission-rule result",
    {
      steps: [bash("tu_d1"), user([result("tu_d1")], { tool_result_meta: [ruleMeta("tu_d1", { built_in_tool: "Bash" })] })],
      answers: [DENY],
    },
  ],
  [
    "deny with a reason, then a result without meta",
    {
      steps: [bash("tu_d2"), user([result("tu_d2", true, "Not now: wrong folder")])],
      answers: [{ perm: { kind: "deny", message: "Not now: wrong folder" } }],
    },
  ],
  [
    "meta sits before the message",
    {
      steps: [bash("tu_d3"), user([result("tu_d3")], {}, { tool_result_meta: [ruleMeta("tu_d3")] })],
      answers: [DENY],
    },
  ],
  [
    "allow, then an error result",
    {
      steps: [bash("tu_a1"), user([result("tu_a1", true, "exit code 1")], { tool_result_meta: [ruleMeta("tu_a1")] })],
      answers: [ALLOW],
    },
  ],
  [
    "allow always, then an error result",
    { steps: [bash("tu_a2"), user([result("tu_a2", true, "boom")])], answers: [{ perm: { kind: "allow_always_session" } }] },
  ],
  [
    "deny, then a successful result, then an error one",
    {
      steps: [
        bash("tu_d4"),
        user([result("tu_d4", false, "ran anyway")]),
        user([result("tu_d4", NO_FLAG, "no is_error")]),
        user([result("tu_d4", "true", "is_error a string")]),
        user([result("tu_d4", 1, "is_error 1")]),
        user([result("tu_d4")]),
      ],
      answers: [DENY],
    },
  ],
  [
    "a second result for the same id is left alone",
    { steps: [bash("tu_d5"), user([result("tu_d5")]), user([result("tu_d5")], { tool_result_meta: [ruleMeta("tu_d5")] })], answers: [DENY] },
  ],
  [
    "two denied results in one message, odd meta entries",
    {
      steps: [
        bash("tu_m1"),
        bash("tu_m2"),
        bash("tu_m3"),
        user(
          [
            { type: "text", text: "between" },
            result("tu_m2"),
            { type: "tool_result", tool_use_id: 5, is_error: true },
            result("tu_m3", false, "fine"),
            result("tu_m1"),
            result("tu_m2", true, "again in the same message"),
          ],
          {
            tool_result_meta: [
              { id: "tu_other", non_execution_kind: "automode-unavailable" },
              ruleMeta("tu_m1", { built_in_tool: "Read" }),
              null,
              "str",
              5,
              true,
              [1, "tu_m1"],
              { id: "tu_m1", x: 1 },
              { non_execution_kind: "permission-rule" },
              { id: 5, non_execution_kind: "permission-rule" },
            ],
          },
        ),
      ],
      answers: [DENY, DENY, DENY],
    },
  ],
  [
    "meta not an array",
    {
      steps: [
        bash("tu_n1"),
        bash("tu_n2"),
        bash("tu_n3"),
        user([result("tu_n1")], {}, { tool_result_meta: { id: "tu_n1", non_execution_kind: "permission-rule" } }),
        user([result("tu_n2")], { tool_result_meta: "permission-rule" }),
        user([result("tu_n3")], { tool_result_meta: null }),
      ],
      answers: [DENY, DENY, DENY],
    },
  ],
  [
    "odd message shapes",
    {
      steps: [
        bash("tu_o1"),
        { type: "user", message: { role: "user", content: "tu_o1" }, parent_tool_use_id: null, session_id: "sess-r14x", uuid: "u-o1" },
        { type: "user", message: [result("tu_o1")], parent_tool_use_id: null, session_id: "sess-r14x", uuid: "u-o2" },
        { type: "user", message: { role: "user", content: { 0: result("tu_o1") } }, parent_tool_use_id: null, session_id: "sess-r14x", uuid: "u-o3" },
        { type: "assistant", message: { role: "assistant", content: [result("tu_o1")] }, parent_tool_use_id: null, session_id: "sess-r14x", uuid: "u-o4" },
        user([{ type: "tool_result", tool_use_id: "tu_o1", is_error: true, content: [{ type: "text", text: "block content" }] }]),
      ],
      answers: [DENY],
    },
  ],
  [
    "a replayed user message is stamped too",
    { steps: [bash("tu_r1"), user([result("tu_r1")], { isReplay: true, tool_result_meta: [ruleMeta("tu_r1")] })], answers: [DENY] },
  ],

  // ---- the deny paths ----
  [
    "plan rejected, then its result",
    {
      options: { permissionMode: "plan" },
      steps: [can("ExitPlanMode", { plan: PLAN }, "tu_p1"), user([result("tu_p1", true, "User rejected the plan")], { tool_result_meta: [ruleMeta("tu_p1")] })],
      answers: [{ plan: { kind: "reject", message: "More detail" } }],
    },
  ],
  [
    "plan accepted, then an error result",
    {
      options: { permissionMode: "plan" },
      steps: [can("ExitPlanMode", { plan: PLAN }, "tu_p2"), user([result("tu_p2", true, "plan mode never reached")])],
      answers: [{ plan: { kind: "accept" } }],
    },
  ],
  [
    "a cancelled question is not a rejection",
    {
      steps: [
        can("AskUserQuestion", { questions: [{ question: "Which?", header: "Pick", options: [{ label: "A" }, { label: "B" }], multiSelect: false }] }, "tu_q1"),
        user([result("tu_q1", true, "User cancelled the question")]),
      ],
      answers: [{ ask: [] }],
    },
  ],
  [
    "a malformed question falls through to a permission deny",
    {
      steps: [can("AskUserQuestion", { questions: [{ question: "Q", options: [{ label: "only" }] }] }, "tu_q2"), user([result("tu_q2")])],
      answers: [DENY],
    },
  ],
  [
    "ids that are missing, falsy or not strings",
    {
      steps: [
        bash(undefined),
        bash(null),
        bash(""),
        bash(7),
        bash(0),
        bash(false),
        bash({ id: "tu_obj" }),
        user([result(""), result("7"), result("0"), result("false"), result("tu_obj"), result("undefined"), result("null")]),
      ],
      answers: [DENY, DENY, DENY, DENY, DENY, DENY, DENY],
    },
  ],
  [
    "a subagent's denied call, stored with its task",
    {
      steps: [
        { type: "system", subtype: "task_started", task_id: "task-1", tool_use_id: "toolu_task", description: "look around", subagent_type: "general-purpose", session_id: "sess-r14x", uuid: "u-ts" },
        bash("tu_sub", { agent_id: "agent-1" }),
        user([result("tu_sub")], { tool_result_meta: [ruleMeta("tu_sub")] }, {}),
        {
          type: "system",
          subtype: "task_notification",
          task_id: "task-1",
          tool_use_id: "toolu_task",
          status: "completed",
          summary: "done",
          output_file: "",
          session_id: "sess-r14x",
          uuid: "u-tn",
        },
      ],
      answers: [DENY],
      // The subagent's message goes under its parent tool_use id.
      parent: { index: 2, id: "toolu_task" },
    },
  ],
  [
    "a deny whose result never comes",
    {
      steps: [bash("tu_lost"), bash("tu_d6"), user([result("tu_other")]), user([result("tu_d6")]), user([result("tu_lost", false, "late but fine")])],
      answers: [DENY, DENY],
    },
  ],

  // ---- the bound: cleared once it holds more than 200 ----
  ["201 denies keep every id", { steps: [...denies(ids("t", 201)), user([result("t0"), result("t200")])], answers: Array(201).fill(DENY) }],
  [
    "the 202nd deny starts over, a non-string id counting",
    {
      steps: [...denies(ids("t", 200)), bash(7), bash("t201"), user([result("t0"), result("t199"), result("t201")])],
      answers: Array(202).fill(DENY),
    },
  ],
  [
    "stamped ids leave the set",
    {
      steps: [...denies(ids("a", 10)), user(ids("a", 10).map((id) => result(id))), ...denies(ids("b", 201)), user([result("b0"), result("b200")])],
      answers: Array(211).fill(DENY),
    },
  ],
  [
    "allowed calls never count",
    {
      steps: [bash("d0"), ...ids("k", 200).map((id) => bash(id)), bash("d1"), user([result("d0"), result("k0"), result("d1")])],
      answers: [DENY, ...Array(200).fill(ALLOW), DENY],
    },
  ],
];

// ------------------------------- recording ------------------------------

const PROMPT_TYPES = new Set(["permission_request", "ask_user_question", "plan_approval_request", "mcp_elicitation_request"]);
// The script's user messages: the session's own echo of the prompt carries
// the session id and a fresh uuid.
const userMessages = (events) =>
  events.filter((e) => e.type === "sdk" && e.message?.type === "user" && e.message.session_id === "sess-r14x").map((e) => e.message);

async function answer(s, ev, a) {
  if (a.perm) return s.resolvePermission(ev.requestId, a.perm);
  if (a.ask) return s.submitAskAnswer(ev.requestId, a.ask);
  if (a.plan) return await s.resolvePlan(ev.requestId, a.plan);
  throw new Error(`unknown answer ${JSON.stringify(a)}`);
}

const cases = [];
for (const [i, [name, spec]] of CASES.entries()) {
  const id = `r14x-case-${i}`;
  const cwd = join(ROOT_DIR, "cases", String(i));
  mkdirSync(cwd, { recursive: true });
  const dir = join(ROOT_DIR, "io", String(i));
  mkdirSync(dir, { recursive: true });
  const log = join(dir, "stdin.log");
  // The subagent's message: `parent_tool_use_id` set.
  const steps = spec.steps.map((st, k) => (spec.parent?.index === k ? { ...st, parent_tool_use_id: spec.parent.id } : st));
  const script = scriptText(steps);
  process.env.FAKE_CLAUDE_SCRIPT = script;
  process.env.FAKE_CLAUDE_LOG = log;

  const s = new Session({ id, cwd, ...(spec.options ?? {}) });
  await s.start();
  const live = [];
  s.subscribe((e) => live.push(e));
  const initialized = () => (readText(log) ?? "").includes('"subtype":"initialize"');
  if (!(await waitFor(initialized, 10_000))) throw new Error(`${name}: no initialize`);
  if (!(await waitFor(() => live.some((e) => e.type === "effort_applied"), 10_000))) throw new Error(`${name}: no effort_applied`);
  s.sendInput("go");

  const prompts = () => live.filter((e) => PROMPT_TYPES.has(e.type));
  const resultIn = () => live.some((e) => e.type === "sdk" && e.message?.type === "result");
  const answers = spec.answers ?? [];
  let k = 0;
  for (; ; k++) {
    if (!(await waitFor(() => prompts().length > k || resultIn(), 15_000))) throw new Error(`${name}: stuck after ${k} prompts`);
    const ev = prompts()[k];
    if (!ev) break;
    if (k >= answers.length) throw new Error(`${name}: prompt ${k} has no answer`);
    if ((await answer(s, ev, answers[k])) !== true) throw new Error(`${name}: answer ${k} was refused`);
  }
  if (k !== answers.length) throw new Error(`${name}: ${k} prompts, ${answers.length} answers`);
  // `persistTask` writes are fire-and-forget.
  await sleep(150);

  const late = [];
  s.subscribe((e) => late.push(e))();
  const rows = (await openDb(cwd))
    .prepare("SELECT task_id, inner_messages FROM session_tasks WHERE session_id = ? ORDER BY task_id")
    .all(id);
  cases.push({
    name,
    id,
    options: spec.options ?? {},
    script,
    answers,
    prompts: k,
    live: userMessages(live),
    late: userMessages(late),
    tasks: rows.map((r) => ({ taskId: r.task_id, messages: JSON.parse(r.inner_messages).map((m) => m.message) })),
  });
  await s.end();
}

// A file, not stdout: `process.exit` would cut a piped stdout short.
writeFileSync(join(ROOT_DIR, "out.json"), JSON.stringify({ sdkVersion, cases }));
process.exit(0);
