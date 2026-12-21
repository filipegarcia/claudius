#!/usr/bin/env node
// Golden fixture for control requests at and after the SDK's cleanup: what
// the REAL TypeScript SDK's `Query.request` (here `backgroundTasks()`) and
// `initializationResult()` settle with once the CLI is gone, dying, or the
// host aborted.
//
//   node rust/scripts/cleanup-golden.mjs     (builds claudius-fake-claude)
//
// The SDK pieces in play (sdk.mjs):
//   - `Query.request` rejects up front with "Query closed before response
//     received" once `cleanupPerformed` is set (the reader ended);
//   - `performCleanup(cause)` rejects every pending control response,
//     `initialize` included, with the cause (the exit / error-result error)
//     or that same "Query closed..." error;
//   - `ProcessTransport.write` throws "Operation aborted" once the abort
//     signal fired, and silently drops a write to an ended stdin.
//
// Each case runs `query()` against `claudius-fake-claude` and walks a list of
// steps (replayed step for step by
// crates/claudius-agent/tests/cleanup_golden.rs against the Rust `Query`):
//   ["request", label]  start `backgroundTasks()`; its outcome goes to label
//   ["settle", label]   wait for it (<= SETTLE_MS, else "pending")
//   ["init"]            record `initializationResult()` under "init"
//   ["drain"]           read messages to the end; the end goes to "stream"
//   ["drain_within", ms] the same, and "drainedWithin": whether it took at
//                       most ms (a CLI ended at once vs after the 2 s grace)
//   ["until_result"]    read messages up to the first `result`
//   ["next"]            read one message (or the end)
//   ["abort"]           `abortController.abort()` (the Rust `close()`)
//   ["sleep", ms]
//   ["call", label, method, arg?]  start `q[method](arg)` (SDK 0.3.352:
//                       `setPermissionMode` resolving `{mode}`, `interrupt`
//                       with its options and receipt); its outcome, value
//                       included, goes to label for `settle`
//   ["prompt", text]    hand the prompt stream a user message (and let the
//                       SDK pick it up)
//   ["tap"]             what the CLI read off its stdin, by then, summarised
//                       (`FAKE_CLAUDE_STDIN_TAP`): `initialize` by name, other
//                       control requests whole with their envelope's extra
//                       keys, prompts by text. Only after `drain`.
// An outcome is {ok: value} or {error: message}; an error also records its
// `refusalCause` / `errorCode` (0.3.352) when it has them. `mode` is
// "stream" (an AsyncIterable prompt that yields only what `prompt` steps
// give it, like the session's queue) or "single" (a string prompt: the SDK
// closes stdin when the run ends). A case with `exe` runs that shell script
// as the CLI instead of the fake; one with `mcp` passes an external MCP
// server, which 0.3.352 sends in `initialize` and holds prompts and host
// requests behind its reply (`promptHold`).
//
// Every case runs RUNS times and must record the same outcomes each time;
// a race shows up as a failure here rather than as a flaky Rust test.
//
// Written to rust/crates/claudius-agent/tests/fixtures/cleanup_golden.json.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const { query } = await import(pathToFileURL(join(sdkPath, "sdk.mjs")).href);
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
const SETTLE_MS = 5000;
const RUNS = 5;

const errorResult = { type: "result", subtype: "error_during_execution", is_error: true, errors: ["  model fell over "], num_turns: 1, duration_ms: 1, duration_api_ms: 1, total_cost_usd: 0, usage: { input_tokens: 1, output_tokens: 1 } };
const okResult = { type: "result", subtype: "success", is_error: false, result: "ok", num_turns: 1, duration_ms: 1, duration_api_ms: 1, total_cost_usd: 0, usage: { input_tokens: 1, output_tokens: 1 } };
const noReply = (...emit) => ({ control: { background_tasks: { $no_reply: true, $emit: emit } } });
const boom = [{ $stderr: "boom" }, { $exit: 3 }];

// A CLI that takes `initialize`, closes its stdin and stays up: the next
// write hits a dead pipe, which Node reports later as a stdin `error`. It
// prints a line once stdin is closed, so a `next` step can wait for that
// instead of guessing how long the shell takes to start.
const CLOSES_STDIN =
  "#!/bin/sh\nread -r line\nexec 0<&-\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"stdin_closed\"}'\nsleep 1.5\nexit 3\n";

const EXT_MCP = { ext: { type: "stdio", command: "nope-mcp", args: ["--x"] } };
// An initialize reply delayed past the steps before `init`, so whatever the
// host writes meanwhile is read (and tapped) before the reply goes out.
const slowInit = (extra = {}) => ({ $before: [{ $delay_ms: 400 }], ...extra });
const okInit = { commands: [], models: [], agents: [], account: {} };
const TOO_LONG = "a".repeat(65);

// [name, mode, fake script, steps, exe?, opts?]
const CASES = [
  // After the reader ended: `cleanupPerformed` -> "Query closed...", whatever the cause was.
  ["after_clean_exit", "stream", { on_init: [{ $exit: 0 }] }, [["drain"], ["request", "r"], ["settle", "r"]]],
  ["after_exit_3", "stream", { on_init: boom }, [["drain"], ["request", "r"], ["settle", "r"]]],
  ["after_error_result_exit", "stream", { on_init: [errorResult, { $exit: 1 }] }, [["drain"], ["request", "r"], ["settle", "r"]]],
  ["after_signal", "stream", { on_init: [{ $kill: "SIGTERM" }] }, [["drain"], ["request", "r"], ["settle", "r"]]],
  // In flight when the CLI goes: rejected with the cleanup cause, or "Query closed...".
  ["inflight_exit_0", "stream", noReply({ $exit: 0 }), [["request", "r"], ["settle", "r"], ["drain"]]],
  ["inflight_exit_3", "stream", noReply(...boom), [["request", "r"], ["settle", "r"], ["drain"]]],
  ["inflight_error_result", "stream", noReply(errorResult, { $exit: 1 }), [["request", "r"], ["settle", "r"], ["drain"]]],
  ["inflight_error_result_exit_0", "stream", noReply(errorResult, { $exit: 0 }), [["request", "r"], ["settle", "r"], ["drain"]]],
  ["inflight_signal", "stream", noReply({ $kill: "SIGTERM" }), [["request", "r"], ["settle", "r"], ["drain"]]],
  ["two_inflight_exit_3", "stream", noReply(...boom), [["request", "a"], ["request", "b"], ["settle", "a"], ["settle", "b"], ["drain"]]],
  // The host aborts.
  ["inflight_abort", "stream", noReply(), [["request", "r"], ["sleep", 300], ["abort"], ["settle", "r"], ["drain"]]],
  ["request_right_after_abort", "stream", {}, [["sleep", 300], ["abort"], ["request", "r"], ["settle", "r"], ["drain"]]],
  ["request_after_abort_drained", "stream", {}, [["sleep", 300], ["abort"], ["drain"], ["request", "r"], ["settle", "r"]]],
  // `initialize` never answered.
  ["init_unanswered_exit_0", "stream", { control: { initialize: { $no_reply: true, $emit: [{ $exit: 0 }] } } }, [["init"], ["drain"], ["request", "r"], ["settle", "r"]]],
  ["init_unanswered_exit_3", "stream", { control: { initialize: { $no_reply: true, $emit: boom } } }, [["init"], ["drain"], ["request", "r"], ["settle", "r"]]],
  ["init_unanswered_abort", "stream", { control: { initialize: { $no_reply: true } } }, [["sleep", 300], ["abort"], ["init"], ["drain"]]],
  // Stdin already ended (single-turn run over), process still alive: the
  // write is dropped and the request waits for the cleanup.
  ["after_run_end_exit_0", "single", { turns: [{ steps: [{ $text: "hi" }, okResult, { $delay_ms: 600 }, { $exit: 0 }], result: false }] }, [["until_result"], ["request", "r"], ["settle", "r"], ["drain"]]],
  ["after_run_end_exit_3", "single", { turns: [{ steps: [{ $text: "hi" }, okResult, { $delay_ms: 600 }, ...boom], result: false }] }, [["until_result"], ["request", "r"], ["settle", "r"], ["drain"]]],
  // Exited, but a grandchild holds stdout open so the reader hasn't ended:
  // the transport isn't `ready`, and waiters wait for the reader.
  ["exited_reader_open", "stream", { on_init: [{ $hold_stdout_ms: 1500 }, { $exit: 0 }] }, [["sleep", 500], ["request", "r"], ["settle", "r"], ["drain"]]],
  ["inflight_exit_3_reader_open", "stream", noReply({ $hold_stdout_ms: 1500 }, ...boom), [["request", "a"], ["sleep", 500], ["request", "b"], ["settle", "b"], ["settle", "a"], ["drain"]]],
  // A write into the dead pipe doesn't fail its request; the next write does.
  ["cli_closed_stdin", "stream", {}, [["next"], ["request", "a"], ["sleep", 200], ["request", "b"], ["settle", "b"], ["settle", "a"], ["init"], ["drain"]], CLOSES_STDIN],
  // SDK 0.3.352, MCP servers in `initialize` (R14z2b2). A reply without a
  // boolean `mcp_servers_applied` is refused: the held prompt and request
  // are never written, everything ends with the refusal, and the CLI is
  // ended at once (`closeNow`), so its stdout stays open no longer.
  ["mcp_applied_missing", "stream", { control: { initialize: slowInit({ $response: { ...okInit, claude_code_version: "2.1.300" } }) } },
    [["prompt", "hi"], ["request", "r"], ["init"], ["settle", "r"], ["drain"], ["request", "late"], ["settle", "late"], ["tap"]], undefined, { mcp: true }],
  ["mcp_applied_not_boolean", "stream", { control: { initialize: { $response: { ...okInit, mcp_servers_applied: "yes", claude_code_version: 2 } } }, on_init: [{ $delay_ms: 60000 }] },
    [["init"], ["drain_within", 1500], ["tap"]], undefined, { mcp: true }],
  // `false` only warns: the held writes go out in order once accepted.
  ["mcp_applied_false", "stream", { control: { initialize: slowInit({ $response: { ...okInit, mcp_servers_applied: false } }) } },
    [["prompt", "hi"], ["request", "r"], ["call", "m", "setPermissionMode", "plan"], ["init"], ["settle", "r"], ["settle", "m"], ["until_result"], ["abort"], ["drain"], ["tap"]], undefined, { mcp: true }],
  ["mcp_applied", "stream", { control: { initialize: slowInit(), set_permission_mode: { mode: "manual" } } },
    [["prompt", "one"], ["call", "i", "interrupt", { interruptedBy: { source: "user" } }], ["prompt", "two"], ["init"], ["settle", "i"], ["until_result"], ["until_result"], ["call", "m", "setPermissionMode", "plan"], ["settle", "m"], ["abort"], ["drain"], ["tap"]], undefined, { mcp: true }],
  // An initialize error reply ends a held query with that error; without
  // the hold the query goes on.
  ["mcp_init_error", "stream", { control: { initialize: slowInit({ $error: "init exploded", $envelope: { error_code: "init_failed", refusal_cause: "too_old" } }) } },
    [["prompt", "hi"], ["request", "r"], ["init"], ["settle", "r"], ["drain"], ["tap"]], undefined, { mcp: true }],
  ["init_error_no_hold", "stream", { control: { initialize: { $error: "init exploded", $envelope: { error_code: "init_failed", refusal_cause: "too_old" } } } },
    [["init"], ["request", "r"], ["settle", "r"], ["abort"], ["drain"], ["tap"]]],
  // Aborted before the reply: nothing held is written.
  ["mcp_abort_while_held", "stream", { control: { initialize: { $before: [{ $delay_ms: 600 }] } } },
    [["prompt", "hi"], ["request", "r"], ["sleep", 200], ["abort"], ["settle", "r"], ["init"], ["drain"], ["tap"]], undefined, { mcp: true }],
  // A CLI too old for `--await-initialize` exits on it; the exit error says
  // why, and `cli_exit_cause=` lines leave the stderr tail.
  ["mcp_await_initialize_unknown", "stream", { control: { initialize: { $no_reply: true, $emit: [{ $stderr: "error: unknown option '--await-initialize'\ncli_exit_cause=bad_flag\n" }, { $exit: 1 }] } } },
    [["init"], ["drain"]], undefined, { mcp: true }],
  ["await_initialize_unknown_no_mcp", "stream", { control: { initialize: { $no_reply: true, $emit: [{ $stderr: "error: unknown option '--await-initialize'\ncli_exit_cause=bad_flag\n" }, { $exit: 1 }] } } },
    [["init"], ["drain"]]],
  // `setPermissionMode()` resolves `{mode}` for a mode the SDK knows
  // ("manual" is "default"), else `undefined`; a refusal's `refusalCause`.
  ["set_permission_mode_answers", "stream", {
    control: {
      set_permission_mode: {
        $sequence: [
          { mode: "manual" }, { mode: "acceptEdits" }, { mode: "auto" }, { mode: "weird" }, { mode: 5 }, {}, "x",
          { $error: "refused", $envelope: { refusal_cause: "managed_policy", error_code: "Bad-Code" } },
          { $error: "refused", $envelope: { refusal_cause: "a".repeat(64), error_code: "ok_code" } },
          { $error: "refused", $envelope: { refusal_cause: TOO_LONG, error_code: 7 } },
          { $error: "refused", $envelope: { refusal_cause: "9lives" } },
        ],
      },
    },
  }, [
    ["call", "a", "setPermissionMode", "default"], ["settle", "a"], ["call", "b", "setPermissionMode", "acceptEdits"], ["settle", "b"],
    ["call", "c", "setPermissionMode", "auto"], ["settle", "c"], ["call", "d", "setPermissionMode", "plan"], ["settle", "d"],
    ["call", "e", "setPermissionMode", "plan"], ["settle", "e"], ["call", "f", "setPermissionMode", "plan"], ["settle", "f"],
    ["call", "g", "setPermissionMode", "plan"], ["settle", "g"], ["call", "h", "setPermissionMode", "bypassPermissions"], ["settle", "h"],
    ["call", "i", "setPermissionMode", "plan"], ["settle", "i"], ["call", "j", "setPermissionMode", "plan"], ["settle", "j"],
    ["call", "k", "setPermissionMode", "plan"], ["settle", "k"], ["abort"], ["drain"],
  ]],
  // `interrupt(opts)`: the receipt only with an array `still_queued`;
  // `interrupted_by` on the envelope.
  ["interrupt_receipts", "stream", {
    control: {
      interrupt: {
        $sequence: [
          { still_queued: ["a", 1, "b"], cancelled: ["c", null], cancelled_loop_wakeups: 2 },
          { cancelled_loop_wakeups: 3 },
          { still_queued: "x", cancelled_loop_wakeups: 4 },
          { still_queued: [], cancelled: "no", cancelled_loop_wakeups: "4" },
          { still_queued: [null], cancelled_loop_wakeups: 1.5 },
        ],
      },
    },
  }, [
    ["call", "a", "interrupt", { cancelLoopWakeups: true, interruptedBy: { source: "session", session_id: "s1" } }], ["settle", "a"],
    ["call", "b", "interrupt", { cancelQueued: true, cancelLoopWakeups: false }], ["settle", "b"],
    ["call", "c", "interrupt"], ["settle", "c"],
    ["call", "d", "interrupt", { interruptedBy: "user" }], ["settle", "d"],
    ["call", "e", "interrupt", { cancelQueued: true, cancelLoopWakeups: true, interruptedBy: null }], ["settle", "e"],
    ["abort"], ["drain"], ["tap"],
  ]],
];

function buildFake() {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  return join(rustDir, "target/debug/claudius-fake-claude");
}

// An error's text, and the codes a control error reply carries (0.3.352).
const failure = (e) => ({
  error: e instanceof Error ? e.message : String(e),
  ...(typeof e?.refusalCause === "string" && { refusalCause: e.refusalCause }),
  ...(typeof e?.errorCode === "string" && { errorCode: e.errorCode }),
});
const outcome = (p) => p.then((ok) => ({ ok }), failure);
// `call`: `undefined` as null.
const callOutcome = (p) => p.then((ok) => ({ ok: ok ?? null }), failure);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// One stdin line the CLI read, summarised for `tap`.
function tapped(line) {
  const m = JSON.parse(line);
  if (m.type === "control_request") {
    const { type, request_id, request, ...envelope } = m;
    void type, request_id;
    return { control_request: request?.subtype === "initialize" ? "initialize" : request, ...envelope };
  }
  if (m.type === "user") return { user: m.message.content.map((p) => p.text).join("") };
  return { [m.type]: m.response?.subtype ?? true };
}

async function run(fake, [, mode, script, steps, exe, opts = {}]) {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "cleanup-golden-")));
  const tap = join(tmp, "stdin.tap");
  let cli = fake;
  if (exe) {
    cli = join(tmp, "cli");
    writeFileSync(cli, exe, { mode: 0o755 });
  }
  // The session's queue: yields what `prompt` steps push, until the run ends.
  let finished = false;
  const queue = [];
  let wake = () => {};
  const finish = () => {
    finished = true;
    wake();
  };
  async function* prompt() {
    for (;;) {
      while (queue.length) yield queue.shift();
      if (finished) return;
      await new Promise((r) => (wake = r));
    }
  }
  const abortController = new AbortController();
  const q = query({
    prompt: mode === "single" ? "hi" : prompt(),
    options: {
      pathToClaudeCodeExecutable: cli,
      cwd: tmp,
      abortController,
      env: { PATH: "/usr/bin:/bin", HOME: tmp, FAKE_CLAUDE_SCRIPT: JSON.stringify(script), FAKE_CLAUDE_STDIN_TAP: tap },
      ...(opts.mcp && { mcpServers: EXT_MCP }),
    },
  });
  const it = q[Symbol.asyncIterator]();
  const out = {};
  const started = {};
  let ended = false;
  const next = async () => {
    try {
      const r = await it.next();
      if (r.done) {
        ended = true;
        out.stream = { ok: null };
      }
      return r;
    } catch (e) {
      ended = true;
      out.stream = failure(e);
      return { done: true };
    }
  };
  try {
    for (const step of steps) {
      const [op, arg] = step;
      if (op === "request") started[arg] = outcome(q.backgroundTasks());
      else if (op === "call") started[arg] = callOutcome(q[step[2]](step[3]));
      else if (op === "prompt") {
        queue.push({ type: "user", message: { role: "user", content: [{ type: "text", text: arg }] }, parent_tool_use_id: null, session_id: "" });
        wake();
        // Let `streamInput` take it before the next step.
        await sleep(50);
      } else if (op === "tap") out.tap = (existsSync(tap) ? readFileSync(tap, "utf8") : "").split("\n").filter(Boolean).map(tapped);
      else if (op === "settle") out[arg] = await Promise.race([started[arg], sleep(SETTLE_MS).then(() => "pending")]);
      else if (op === "init") out.init = await Promise.race([outcome(q.initializationResult()).then((o) => ("ok" in o ? { ok: "initialized" } : o)), sleep(SETTLE_MS).then(() => "pending")]);
      else if (op === "drain") while (!ended && !(await next()).done);
      else if (op === "drain_within") {
        const t0 = Date.now();
        while (!ended && !(await next()).done);
        out.drainedWithin = Date.now() - t0 <= arg;
      }
      else if (op === "next") {
        if (!ended) await next();
      }
      else if (op === "until_result") {
        for (;;) {
          const r = await next();
          if (r.done || r.value?.type === "result") break;
        }
      } else if (op === "abort") abortController.abort();
      else if (op === "sleep") await sleep(arg);
      else throw new Error(`unknown step ${op}`);
    }
  } finally {
    finish();
    abortController.abort();
    rmSync(tmp, { recursive: true, force: true });
  }
  return out;
}

const fake = buildFake();
const cases = [];
for (const c of CASES) {
  const [name, mode, script, steps, exe, opts] = c;
  let first;
  for (let i = 0; i < RUNS; i++) {
    const out = await run(fake, c);
    if (i === 0) first = out;
    else if (!isDeepStrictEqual(out, first)) {
      console.error(`${name}: run ${i} differs\n  ${JSON.stringify(first)}\n  ${JSON.stringify(out)}`);
      process.exitCode = 1;
    }
  }
  console.log(`${name}: ${JSON.stringify(first)}`);
  cases.push({ name, mode, script, steps, ...(exe && { exe }), ...(opts?.mcp && { mcp: true }), want: first });
}
if (process.exitCode) throw new Error("racy cases: not writing the fixture");
const file = join(rustDir, "crates/claudius-agent/tests/fixtures/cleanup_golden.json");
writeFileSync(file, `${JSON.stringify({ sdkVersion, settleMs: SETTLE_MS, runs: RUNS, cases }, null, 2)}\n`);
console.log(`wrote ${file.slice(repo.length + 1)}`);
