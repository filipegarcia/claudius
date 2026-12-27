#!/usr/bin/env node
// Golden fixture for the host side of CLI-initiated control requests: what
// the REAL TypeScript SDK replies to every `control_request` the CLI can
// send (`Query.handleControlRequest` / `processControlRequest`).
//
//   node rust/scripts/control-golden.mjs     (builds claudius-fake-claude)
//
// The SDK's `query()` runs against `claudius-fake-claude` with a script
// whose `on_init` fires every request below (`$send`, or a raw message for
// malformed ones), then collects replies for a while and exits. Each case
// runs twice:
//   bare   no callbacks, hooks or SDK MCP servers: the error / default replies
//   wired  canUseTool, onElicitation, one PreToolUse hook and an SDK MCP
//          server `srv` (tool `echo`). The callbacks echo what they were
//          given (minus the abort signal), so the replies also pin how the
//          SDK maps a request onto the callback arguments. `silent` inputs
//          make them return null (the request stays unanswered).
// Replies are keyed by request id; `null` means unanswered.
//
// Then prompt redelivery (`redelivery`): the `initialize` reply's
// `pending_permission_requests` / `pending_user_dialog_requests`, which the
// SDK hands to `handleControlRequest` like live requests (0.3.312 clears
// `server_policy_ask_only` first, 0.3.352 also `plan_floor_ask_only`,
// `org_ceiling_ask_only`, `checked_call_ask_only`, `ask_only_false_cause`,
// `no_sandbox`, `turn_in_own_words` and `call_token`; 0.3.327's
// `pending_elicitation_requests` is never redelivered). One fake CLI per case and setup (bare,
// wired, or wired only where a callback must hold a request in flight):
// the reply's lists (well-formed, skipped entries, falsy, malformed shapes
// that make the SDK's reader throw), live requests before the reply (in
// flight, answered, cancelled), an error reply, and a non-initialize reply
// carrying the fields. Each run records `initializationResult()`, an
// optional host request, the messages the stream yielded and the error it
// ended with, the wired `canUseTool` calls (and the aborts of the `hold`
// ones), every reply the fake CLI read (by request id, sorted), and
// whether its stdin was closed while it ran.
//
// Written to rust/crates/claudius-agent/tests/fixtures/control_golden.json
// and replayed against the Rust `Query` by
// crates/claudius-agent/tests/control_golden.rs.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const { query, createSdkMcpServer, tool } = await import(pathToFileURL(join(sdkPath, "sdk.mjs")).href);
const { z } = await import(pathToFileURL(join(repo, "node_modules/zod/index.js")).href);
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
const COLLECT_MS = 1500;

const suggestion = { type: "addRules", rules: [{ toolName: "Bash", ruleContent: "ls:*" }], behavior: "allow", destination: "session" };
const rpc = (message) => ({ subtype: "mcp_message", server_name: "srv", message });
// [name, request body] for `$send`, or [name, {raw: message}] for a raw line.
const REQUESTS = [
  ["can_use_tool", { subtype: "can_use_tool", tool_name: "Bash", input: { command: "ls" }, tool_use_id: "toolu_1", permission_suggestions: [suggestion], blocked_path: "/tmp/x", decision_reason: "rule says ask", title: "Run ls", display_name: "Bash", description: "List files", agent_id: "agent_1" }],
  ["can_use_tool_all_fields", {
    subtype: "can_use_tool", tool_name: "mcp__srv__echo", input: { msg: "hi" }, tool_use_id: "toolu_2",
    mcp_server: { name: "srv", source: "sdk", extra: 1 }, decision_reason_type: "rule", decision_reason_code: "ask_rule",
    server_policy_ask_only: true,
    default_to_no: true, suppress_always_allow_rule: true, plugin: "plug@market", requires_user_interaction: true,
    server_prompt: "why", computer_folder: { path: "/p", computer_name: "mac", extra: 1 },
    matched_ask_rule: { source: "userSettings", tool_name: "Bash", rule_content: "ls:*" },
  }],
  ["can_use_tool_odd_types", {
    subtype: "can_use_tool", tool_name: "Read", input: {}, decision_reason_type: 5, decision_reason_code: null, plugin: 7,
    server_policy_ask_only: "true",
    requires_user_interaction: "yes", server_prompt: false, computer_folder: { path: 1, computer_name: "mac" },
    mcp_server: "named", matched_ask_rule: { source: "projectSettings" },
  }],
  ["can_use_tool_odd_shapes", {
    subtype: "can_use_tool", tool_name: "Read", input: {}, computer_folder: { path: "/p", computer_name: 3 },
    mcp_server: { name: null, other: 1 }, matched_ask_rule: "x", default_to_no: false,
  }],
  ["can_use_tool_null_rule_fields", {
    subtype: "can_use_tool", tool_name: "Read", input: {}, computer_folder: ["/p", "mac"],
    mcp_server: ["srv"], matched_ask_rule: { source: null, tool_name: "T", rule_content: null },
  }],
  // SDK 0.3.352's ctx keys: well-formed, then the shapes each check drops.
  ["can_use_tool_352_fields", {
    subtype: "can_use_tool", tool_name: "Bash", input: { command: "rm x" }, tool_use_id: "toolu_352",
    server_policy_ask_only: true, plan_floor_ask_only: true, checked_call_ask_only: false, ask_only_false_cause: "plan_floor",
    turn_in_own_words: true, non_blocking: true, auto_mode_unchecked: true, managed_rules_only: true, no_sandbox: true,
    protected_file: "/etc/hosts", link_outside: { path: "/w/link", landing: "/outside", extra: 1 },
    command_reason: "deletes files", ask_rule_source: "policySettings", tool_warning: "careful",
    org_ceiling_ask_only: true, call_token: "tok_1",
  }],
  ["can_use_tool_352_odd", {
    subtype: "can_use_tool", tool_name: "Bash", input: {},
    plan_floor_ask_only: "true", checked_call_ask_only: 1, ask_only_false_cause: 5, turn_in_own_words: true,
    non_blocking: "true", auto_mode_unchecked: false, managed_rules_only: 1, no_sandbox: false, protected_file: null,
    link_outside: { path: "/w/link" }, command_reason: ["x"], ask_rule_source: {}, tool_warning: 0,
  }],
  ["can_use_tool_352_odd_2", {
    subtype: "can_use_tool", tool_name: "Bash", input: {},
    server_policy_ask_only: false, turn_in_own_words: true, non_blocking: false, managed_rules_only: "yes", no_sandbox: 1,
    link_outside: { path: 1, landing: "/b" }, protected_file: "", command_reason: "", ask_rule_source: "", tool_warning: "",
    plan_floor_ask_only: false, checked_call_ask_only: true, ask_only_false_cause: "",
  }],
  ["can_use_tool_352_odd_3", {
    subtype: "can_use_tool", tool_name: "Bash", input: {},
    server_policy_ask_only: true, turn_in_own_words: "yes", link_outside: "x",
  }],
  ["can_use_tool_352_odd_4", {
    subtype: "can_use_tool", tool_name: "Bash", input: {},
    server_policy_ask_only: true, turn_in_own_words: 1, link_outside: ["/a", "/b"],
  }],
  // SDK 0.3.358's `promptQuestion` / `promptDetail`: strings only.
  ["can_use_tool_358_prompt", {
    subtype: "can_use_tool", tool_name: "Bash", input: { command: "rm x" }, non_blocking: true,
    prompt_question: "Delete x?", prompt_detail: "rm removes the file for good", auto_mode_unchecked: true,
  }],
  ["can_use_tool_358_prompt_odd", {
    subtype: "can_use_tool", tool_name: "Bash", input: {}, prompt_question: "", prompt_detail: null,
  }],
  ["can_use_tool_358_prompt_odd_2", {
    subtype: "can_use_tool", tool_name: "Bash", input: {}, prompt_question: ["q"], prompt_detail: 7,
  }],
  ["can_use_tool_352_odd_5", { subtype: "can_use_tool", tool_name: "Bash", input: {}, link_outside: null, plan_floor_ask_only: null }],
  ["can_use_tool_minimal", { subtype: "can_use_tool", tool_name: "Read", input: { file_path: "/a" } }],
  ["can_use_tool_deny", { subtype: "can_use_tool", tool_name: "deny", input: {}, tool_use_id: "toolu_3" }],
  ["can_use_tool_always", { subtype: "can_use_tool", tool_name: "always", input: { a: 1 }, tool_use_id: "toolu_4", permission_suggestions: [suggestion] }],
  ["can_use_tool_silent", { subtype: "can_use_tool", tool_name: "silent", input: {} }],
  ["hook_callback", { subtype: "hook_callback", callback_id: "hook_0", input: { hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: { command: "ls" } }, tool_use_id: "toolu_5" }],
  ["hook_callback_no_tool_use_id", { subtype: "hook_callback", callback_id: "hook_0", input: { hook_event_name: "PreToolUse" } }],
  ["hook_callback_unknown_id", { subtype: "hook_callback", callback_id: "hook_99", input: {} }],
  ["hook_callback_numeric_id", { subtype: "hook_callback", callback_id: 0, input: {} }],
  ["hook_callback_missing_id", { subtype: "hook_callback", input: {} }],
  ["mcp_initialize", rpc({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-code", version: "2" } } })],
  ["mcp_tools_list", rpc({ jsonrpc: "2.0", id: 2, method: "tools/list" })],
  ["mcp_tools_call", rpc({ jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "echo", arguments: { msg: "hi" } } })],
  ["mcp_tools_call_string_id", rpc({ jsonrpc: "2.0", id: "call-a", method: "tools/call", params: { name: "echo", arguments: { msg: "a" } } })],
  ["mcp_ping", rpc({ jsonrpc: "2.0", id: 5, method: "ping" })],
  ["mcp_unknown_method", rpc({ jsonrpc: "2.0", id: 6, method: "resources/list" })],
  ["mcp_notification", rpc({ jsonrpc: "2.0", method: "notifications/initialized" })],
  ["mcp_null_id", rpc({ jsonrpc: "2.0", id: null, method: "ping" })],
  ["mcp_response_shaped", rpc({ jsonrpc: "2.0", id: 9, result: {} })],
  ["mcp_numeric_method", rpc({ jsonrpc: "2.0", id: 10, method: 5 })],
  ["mcp_no_jsonrpc", rpc({ id: 11, method: "ping" })],
  ["mcp_tools_call_unknown_tool", rpc({ jsonrpc: "2.0", id: 12, method: "tools/call", params: { name: "nope", arguments: {} } })],
  ["mcp_initialize_old_version", rpc({ jsonrpc: "2.0", id: 13, method: "initialize", params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "c", version: "1" } } })],
  ["mcp_initialize_unsupported_version", rpc({ jsonrpc: "2.0", id: 14, method: "initialize", params: { protocolVersion: "1999-01-01", capabilities: {}, clientInfo: { name: "c", version: "1" } } })],
  ["mcp_initialize_no_params", rpc({ jsonrpc: "2.0", id: 15, method: "initialize" })],
  ["mcp_tools_call_bad_args", rpc({ jsonrpc: "2.0", id: 16, method: "tools/call", params: { name: "echo", arguments: { msg: 5 } } })],
  ["mcp_tools_call_no_args", rpc({ jsonrpc: "2.0", id: 17, method: "tools/call", params: { name: "echo" } })],
  ["mcp_tools_call_no_name", rpc({ jsonrpc: "2.0", id: 18, method: "tools/call", params: {} })],
  ["mcp_float_id", rpc({ jsonrpc: "2.0", id: 1.5, method: "ping" })],
  ["mcp_bool_id", rpc({ jsonrpc: "2.0", id: true, method: "ping" })],
  ["mcp_unsafe_id", rpc({ jsonrpc: "2.0", id: 2 ** 53, method: "ping" })],
  ["mcp_max_safe_id", rpc({ jsonrpc: "2.0", id: 2 ** 53 - 1, method: "ping" })],
  ["mcp_negative_id", rpc({ jsonrpc: "2.0", id: -4, method: "ping" })],
  ["mcp_extra_key", rpc({ jsonrpc: "2.0", id: 21, method: "ping", extra: 1 })],
  ["mcp_null_params", rpc({ jsonrpc: "2.0", id: 22, method: "ping", params: null })],
  ["mcp_string_params", rpc({ jsonrpc: "2.0", id: 23, method: "ping", params: "x" })],
  ["mcp_bad_progress_token", rpc({ jsonrpc: "2.0", id: 24, method: "ping", params: { _meta: { progressToken: 1.5 } } })],
  ["mcp_bad_related_task", rpc({ jsonrpc: "2.0", id: 25, method: "ping", params: { _meta: { "io.modelcontextprotocol/related-task": { taskId: 1 } } } })],
  ["mcp_ping_with_meta", rpc({ jsonrpc: "2.0", id: 26, method: "ping", params: { _meta: { progressToken: "t", other: 1 }, extra: true } })],
  ["mcp_wrong_jsonrpc", rpc({ jsonrpc: "1.0", id: 27, method: "ping" })],
  ["mcp_array_message", { subtype: "mcp_message", server_name: "srv", message: [1] }],
  ["mcp_number_message", { subtype: "mcp_message", server_name: "srv", message: 5 }],
  ["mcp_null_message", { subtype: "mcp_message", server_name: "srv", message: null }],
  ["mcp_number_server_name", { subtype: "mcp_message", server_name: 5, message: { jsonrpc: "2.0", id: 19, method: "ping" } }],
  ["mcp_missing_server_name", { subtype: "mcp_message", message: { jsonrpc: "2.0", id: 20, method: "ping" } }],
  ["mcp_unknown_server", { subtype: "mcp_message", server_name: "nope", message: { jsonrpc: "2.0", id: 1, method: "ping" } }],
  ["mcp_no_message", { subtype: "mcp_message", server_name: "srv" }],
  ["mcp_string_message", { subtype: "mcp_message", server_name: "srv", message: "hello" }],
  ["elicitation_form", { subtype: "elicitation", mcp_server_name: "srv", message: "Need input", mode: "form", requested_schema: { type: "object", properties: { a: { type: "string" } } }, title: "T", display_name: "D", description: "Desc" }],
  ["elicitation_url", { subtype: "elicitation", mcp_server_name: "srv", message: "Sign in", mode: "url", url: "https://example.com/auth", elicitation_id: "el_1" }],
  ["elicitation_minimal", { subtype: "elicitation", message: "?" }],
  ["elicitation_silent", { subtype: "elicitation", mcp_server_name: "srv", message: "silent" }],
  ["request_user_dialog", { subtype: "request_user_dialog", dialog_kind: "confirm", payload: { a: 1 }, tool_use_id: "toolu_6" }],
  ["oauth_token_refresh", { subtype: "oauth_token_refresh" }],
  ["host_auth_token_refresh", { subtype: "host_auth_token_refresh" }],
  ["remote_control_work_secret", { subtype: "remote_control_work_secret", session_id: "session_abcd" }],
  ...["ui_copy", "ui_view", "ui_prompt_read", "ui_prompt_fill", "ui_prompt_paint", "ui_prompt_suggest", "ui_read_selection"].map((s) => [s, { subtype: s, text: "x" }]),
  ...["remote_tool_call", "remote_plumbing_call", "remote_tools_probe", "remote_tools_reannounce"].map((s) => [s, { subtype: s }]),
  ["unknown_subtype", { subtype: "zz_unknown", a: 1 }],
  ["missing_subtype", { a: 1 }],
  ["number_subtype", { subtype: 7 }],
  ["null_subtype", { subtype: null }],
  ["array_subtype", { subtype: ["can_use_tool", 2] }],
  ["nested_array_subtype", { subtype: ["a", null, [1, null], {}, 1.5] }],
  ["bool_subtype", { subtype: false }],
  ["object_subtype", { subtype: { a: 1 } }],
  ["missing_request", { raw: { type: "control_request", request_id: "raw_missing" } }],
  ["null_request", { raw: { type: "control_request", request_id: "raw_null", request: null } }],
];

function buildFake() {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  return join(rustDir, "target/debug/claudius-fake-claude");
}

/** The fake CLI script: fire everything, collect, exit. Returns [script, ids]. */
function script() {
  const steps = [];
  const ids = {};
  for (const [name, body] of REQUESTS) {
    if (body.raw) {
      ids[name] = body.raw.request_id;
      steps.push(body.raw);
    } else {
      ids[name] = `cli_0_s${steps.length}`;
      steps.push({ $send: body });
    }
  }
  steps.push({ $collect_ms: COLLECT_MS }, { $exit: 0 });
  return [{ on_init: steps }, ids];
}

// `calls` gets every canUseTool call and, for `hold`, its abort.
function wiredOptions(calls = []) {
  return {
    canUseTool: async (toolName, input, ctx) => {
      const { signal, ...rest } = ctx;
      calls.push({ requestId: ctx.requestId, toolName, input });
      if (toolName === "hold" || toolName === "hold_slow") {
        // Stays in flight until the CLI cancels it (or the query goes);
        // `hold_slow` then takes another 100 ms to settle.
        await new Promise((r) => (signal.aborted ? r() : signal.addEventListener("abort", r, { once: true })));
        calls.push({ aborted: ctx.requestId });
        if (toolName === "hold_slow") await new Promise((r) => setTimeout(r, 100));
        return { behavior: "allow", updatedInput: { input, ctx: rest, aborted: signal.aborted } };
      }
      if (toolName === "silent") return null;
      if (toolName === "deny") return { behavior: "deny", message: `no ${ctx.toolUseID}`, interrupt: true };
      if (toolName === "always") return { behavior: "allow", updatedInput: input, updatedPermissions: ctx.suggestions };
      return { behavior: "allow", updatedInput: { input, ctx: rest, aborted: signal.aborted } };
    },
    onElicitation: async (req, { signal, requestId }) => {
      if (req.message === "silent") return null;
      return { action: "accept", content: { req, requestId, aborted: signal.aborted } };
    },
    hooks: {
      PreToolUse: [{ hooks: [async (input, toolUseID, { signal }) => ({ continue: true, hookSpecificOutput: { hookEventName: "PreToolUse", echo: { input, toolUseID: toolUseID ?? null, aborted: signal.aborted } } })] }],
    },
    mcpServers: {
      srv: createSdkMcpServer({
        name: "srv",
        version: "1.0.0",
        tools: [tool("echo", "Echo the message", { msg: z.string().describe("text") }, async ({ msg }) => ({ content: [{ type: "text", text: `echo:${msg}` }] }))],
      }),
    },
  };
}

async function record(fake, wired) {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "control-golden-")));
  const log = join(tmp, "stdin.log");
  const [s, ids] = script();
  let finish;
  const done = new Promise((r) => (finish = r));
  async function* prompt() {
    await done; // never sends a message: everything happens in on_init
  }
  const q = query({
    prompt: prompt(),
    options: {
      pathToClaudeCodeExecutable: fake,
      cwd: tmp,
      env: { PATH: "/usr/bin:/bin", HOME: tmp, FAKE_CLAUDE_LOG: log, FAKE_CLAUDE_SCRIPT: JSON.stringify(s) },
      ...(wired ? wiredOptions() : {}),
    },
  });
  try {
    for await (const msg of q) void msg;
  } catch (e) {
    // The fake exits 0 after collecting; anything else is a real failure.
    if (!/exited|closed/i.test(String(e))) throw e;
  } finally {
    finish();
  }
  const responses = new Map();
  for (const line of readFileSync(log, "utf8").split("\n").filter(Boolean)) {
    const m = JSON.parse(line);
    if (m.type === "control_response" && typeof m.response?.request_id === "string") {
      if (responses.has(m.response.request_id)) throw new Error(`two replies to ${m.response.request_id}`);
      responses.set(m.response.request_id, m.response);
    }
  }
  rmSync(tmp, { recursive: true, force: true });
  return Object.fromEntries(REQUESTS.map(([name]) => [name, responses.get(ids[name]) ?? null]));
}

// ---- prompt redelivery ----

const cut = (request_id, request) => ({ type: "control_request", request_id, request });
const perm = (tool_name, input, extra = {}) => ({ subtype: "can_use_tool", tool_name, input, ...extra });
const dialog = (extra = {}) => ({ subtype: "request_user_dialog", dialog_kind: "confirm", payload: { a: 1 }, ...extra });
const cancel = (request_id) => ({ type: "control_cancel_request", request_id });
// Every case ends with a live request both setups answer: replies to the
// requests handled before it are written (and read) first, so one the SDK
// skips shows up if Rust answers it. `expect` lists the ids that should get
// replies some other way (once per reply).
const tail = (expect = [], ms = COLLECT_MS) => [
  { $send: perm("Read", { sentinel: true }), $id: "sentinel" },
  ...(expect.length ? [{ $expect: expect }] : []),
  { $collect_ms: ms },
  { $exit: 0 },
];
// Once the reader throws, the host stops reading and ends the CLI's stdin:
// the fake CLI exits at that EOF, long before this collect would time out.
const deathTail = () => tail([], 60_000);
// An initialize reply carrying `envelope` (plus other directive keys).
const pending = (envelope, extra = {}) => ({ control: { initialize: { $envelope: envelope, ...extra } } });
const P = "pending_permission_requests";
const U = "pending_user_dialog_requests";
const E = "pending_elicitation_requests";
const fullPerm = perm("mcp__srv__echo", { msg: "hi" }, {
  tool_use_id: "toolu_p1", permission_suggestions: [suggestion], blocked_path: "/tmp/x", decision_reason: "rule says ask",
  title: "Run echo", display_name: "Echo", description: "Echo it", agent_id: "agent_p",
  mcp_server: { name: "srv", source: "sdk" }, decision_reason_type: "rule", decision_reason_code: "ask_rule",
  server_policy_ask_only: true, default_to_no: true, suppress_always_allow_rule: true, plugin: "plug@market",
  requires_user_interaction: true, server_prompt: "why", computer_folder: { path: "/p", computer_name: "mac" },
  matched_ask_rule: { source: "userSettings", tool_name: "Bash", rule_content: "ls:*" },
  // 0.3.352: cleared on redelivery (`turn_in_own_words` too, and the two
  // that aren't ctx keys), or kept.
  plan_floor_ask_only: true, org_ceiling_ask_only: true, checked_call_ask_only: true, ask_only_false_cause: "plan_floor",
  no_sandbox: true, turn_in_own_words: true, call_token: "tok_p1",
  non_blocking: true, auto_mode_unchecked: true, managed_rules_only: true, protected_file: "/etc/hosts",
  link_outside: { path: "/w/l", landing: "/o" }, command_reason: "why not", ask_rule_source: "userSettings", tool_warning: "w",
});

// {name, script, setups?, host?}. `host`: `set_permission_mode` once
// initialized, `set_permission_mode_early` right away (still waiting when
// the initialize reply arrives), or `set_permission_mode_after` once the
// stream has ended.
const REDELIVERY = [
  {
    name: "basic",
    script: {
      ...pending({
        [P]: [
          cut("pend_full", fullPerm),
          cut("pend_false", perm("Read", { file_path: "/b" }, { tool_use_id: "toolu_p2", server_policy_ask_only: false })),
          { request_id: "pend_no_type", request: perm("Read", { file_path: "/c" }) },
          cut("pend_odd_ask_only", perm("Read", {}, { server_policy_ask_only: "true" })),
          cut("pend_deny", perm("deny", {}, { tool_use_id: "toolu_p4" })),
          cut("pend_always", perm("always", { a: 1 }, { tool_use_id: "toolu_p5", permission_suggestions: [suggestion] })),
          cut("pend_silent", perm("silent", {})),
        ],
        [U]: [cut("dialog_1", dialog({ tool_use_id: "toolu_p6" }))],
      }),
      on_init: tail(["pend_full", "pend_false", "pend_no_type", "pend_odd_ask_only", "pend_deny", "pend_always", "pend_silent"]),
    },
  },
  {
    name: "skipped_entries",
    script: {
      ...pending({
        [P]: [
          cut("skip_hook", { subtype: "hook_callback", callback_id: "hook_0", input: {} }),
          cut("skip_dialog_in_permissions", dialog()),
          cut("skip_number_subtype", { subtype: 5, tool_name: "Read", input: {} }),
          cut("skip_padded_subtype", perm("Read", {}, { subtype: " can_use_tool" })),
          cut("skip_upper_subtype", perm("Read", {}, { subtype: "CAN_USE_TOOL" })),
          cut("skip_string_request", "can_use_tool"),
          cut("skip_array_request", ["can_use_tool"]),
          cut("skip_zero_request", 0),
          cut("skip_false_request", false),
          cut("kept", perm("Read", { a: 1 })),
        ],
        [U]: [cut("skip_permission_in_dialogs", perm("Read", {})), cut("dialog_kept", dialog()), cut("skip_empty_request", "")],
      }),
      on_init: tail(["kept"]),
    },
  },
  // SDK 0.3.327 knows `pending_elicitation_requests` but redelivers none of
  // them: the reply's other lists still are, and a malformed one is never
  // walked.
  {
    name: "elicitations_not_redelivered",
    script: {
      ...pending({
        [P]: [cut("perm_beside_elicitation", perm("Read", { e: 2 }))],
        [E]: [cut("pend_elicitation", { subtype: "elicitation", mcp_server_name: "srv", message: "Need input", mode: "form", requested_schema: { type: "object" } })],
      }),
      on_init: tail(["perm_beside_elicitation"]),
    },
  },
  { name: "elicitations_malformed", script: { ...pending({ [E]: true }), on_init: tail() } },
  { name: "falsy_null_zero", script: { ...pending({ [P]: null, [U]: 0 }), on_init: tail() } },
  { name: "falsy_false_empty_string", script: { ...pending({ [P]: false, [U]: "" }), on_init: tail() } },
  { name: "empty_lists", script: { ...pending({ [P]: [], [U]: [] }), on_init: tail() } },
  {
    name: "initialize_error_reply",
    script: {
      ...pending({ [P]: [cut("after_error", perm("Read", { e: 1 }, { server_policy_ask_only: true }))] }, { $error: "init exploded" }),
      on_init: tail(["after_error"]),
    },
  },
  {
    name: "non_initialize_reply",
    host: "set_permission_mode",
    script: {
      control: {
        set_permission_mode: { $envelope: { [P]: [cut("not_redelivered", perm("Read", {}))], [U]: 5 }, $emit: tail() },
      },
    },
  },
  {
    // Lines the reader skips after the redelivery: it keeps reading.
    name: "noise_after_reply",
    script: {
      ...pending({ [P]: [cut("before_noise", perm("Read", { n: 1 }))] }),
      on_init: [
        { type: "keep_alive" },
        { type: "control_response", response: { subtype: "success", request_id: "nobody_asked", response: {} } },
        { type: "control_response", response: { subtype: "success", response: {} } },
        ...tail(["before_noise"]),
      ],
    },
  },
  {
    name: "answered_then_redelivered",
    script: {
      ...pending({ [P]: [cut("answered", perm("Read", { copy: true }))] }, { $before: [{ $control: perm("Read", { live: true }), $id: "answered" }] }),
      on_init: tail(["answered"]),
    },
  },
  {
    name: "in_flight_dedupe",
    setups: ["wired"],
    script: {
      ...pending(
        {
          [P]: [
            cut("live_hold", perm("Read", { copy: true })),
            cut("twice", perm("Read", { first: true })),
            cut("twice", perm("Read", { second: true })),
            cut("pend_hold", perm("hold", { n: 2 }, { server_policy_ask_only: true })),
          ],
          [U]: [cut("pend_hold", dialog())],
        },
        { $before: [cut("live_hold", perm("hold", { n: 1 }))] },
      ),
      on_init: [
        { $send: perm("Read", { live_copy: true }, { server_policy_ask_only: true }), $id: "pend_hold" },
        cancel("live_hold"),
        cancel("pend_hold"),
        ...tail(["live_hold", "twice"]),
      ],
    },
  },
  {
    // The first `again` settles 100 ms after its cancel, with the
    // redelivered one in flight under the same id, which it must not
    // unregister: the second cancel reaches it.
    name: "cancelled_then_redelivered",
    setups: ["wired"],
    script: {
      ...pending({ [P]: [cut("again", perm("hold", { n: 2 }))] }, { $before: [cut("again", perm("hold_slow", { n: 1 })), cancel("again")] }),
      on_init: [{ $delay_ms: 300 }, cancel("again"), ...tail(["again", "again"])],
    },
  },
  {
    name: "odd_request_ids",
    script: {
      ...pending({
        [P]: [
          { type: "control_request", request_id: 7, request: perm("Read", { id: 7 }) },
          { type: "control_request", request: perm("Read", { id: "missing" }) },
          cut("string_id", perm("Read", { id: "string" })),
        ],
      }),
      on_init: tail(["string_id"]),
    },
  },
  // The SDK's reader throws walking these, and the query dies.
  {
    name: "throw_stops_reading",
    script: {
      ...pending({ [P]: true }, {
        $same_write: [
          { type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "after" }] }, parent_tool_use_id: null, session_id: "s", uuid: "u" },
          cut("after_throw", perm("Read", {})),
        ],
      }),
      on_init: deathTail(),
    },
  },
  {
    name: "throw_object_list",
    host: "set_permission_mode_after",
    script: { ...pending({ [P]: { 0: cut("object_0", perm("Read", {})) }, [U]: [cut("never", dialog())] }), on_init: deathTail() },
  },
  {
    name: "throw_number_dialogs",
    host: "set_permission_mode_early",
    script: { ...pending({ [P]: [cut("before_throw", perm("Read", { n: 1 }))], [U]: 7 }), on_init: deathTail() },
  },
  { name: "throw_true_dialogs", script: { ...pending({ [P]: [], [U]: true }), on_init: deathTail() } },
  { name: "throw_string_list", script: { ...pending({ [P]: "can_use_tool" }), on_init: deathTail() } },
  {
    name: "throw_null_entry",
    script: { ...pending({ [P]: [cut("null_1", perm("Read", { n: 1 })), null, cut("null_2", perm("Read", { n: 2 }))] }), on_init: deathTail() },
  },
  { name: "throw_null_request", script: { ...pending({ [P]: [cut("skipped", dialog()), { request_id: "null_request", request: null }] }), on_init: deathTail() } },
  { name: "throw_missing_request", script: { ...pending({ [P]: [{ type: "control_request", request_id: "no_request" }] }), on_init: deathTail() } },
  {
    name: "throw_primitive_entry",
    script: { ...pending({ [P]: [cut("primitive_1", perm("Read", {}))], [U]: [cut("primitive_dialog", dialog()), "x"] }), on_init: deathTail() },
  },
  { name: "throw_array_entry", script: { ...pending({ [P]: [[cut("nested", perm("Read", {}))]] }), on_init: deathTail() } },
  {
    name: "throw_aborts_in_flight",
    setups: ["wired"],
    script: { ...pending({ [P]: [null] }, { $before: [cut("held", perm("hold", { n: 1 }))] }), on_init: deathTail() },
  },
  {
    // The fake CLI is asleep when its stdin is ended, so only the SIGTERM
    // after the close grace (2 s) ends it.
    name: "throw_cli_ignores_eof",
    script: { ...pending({ [P]: 5 }), on_init: [{ $delay_ms: 60_000 }, { $exit: 0 }] },
  },
  {
    name: "throw_after_error_result",
    script: {
      ...pending({ [P]: 1 }, {
        $before: [{ type: "result", subtype: "error_during_execution", is_error: true, errors: ["  kaput  ", ""], num_turns: 1 }],
      }),
      on_init: deathTail(),
    },
  },
];

async function waitExit(pidFile) {
  const pid = Number(readFileSync(pidFile, "utf8"));
  for (let i = 0; i < 3000; i++) {
    try {
      process.kill(pid, 0);
    } catch {
      return;
    }
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error(`fake CLI ${pid} never exited`);
}

async function recordRedelivery(fake, c, wired) {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "control-golden-")));
  const log = join(tmp, "stdin.log");
  const pidFile = join(tmp, "pid");
  const events = join(tmp, "events.log");
  const calls = [];
  const messages = [];
  let finish;
  const done = new Promise((r) => (finish = r));
  async function* prompt() {
    await done;
  }
  const q = query({
    prompt: prompt(),
    options: {
      pathToClaudeCodeExecutable: fake,
      cwd: tmp,
      env: {
        PATH: "/usr/bin:/bin",
        HOME: tmp,
        FAKE_CLAUDE_LOG: log,
        FAKE_CLAUDE_PID: pidFile,
        FAKE_CLAUDE_EVENTS: events,
        FAKE_CLAUDE_SCRIPT: JSON.stringify(c.script),
      },
      ...(wired ? wiredOptions(calls) : {}),
    },
  });
  const outcome = (p) => p.then(() => "ok", (e) => ({ error: e.message }));
  // `setPermissionMode()` resolves with `{mode}` (0.3.332+), or `undefined`
  // ("ok") when the answer names no mode.
  const hostOutcome = (p) => p.then((v) => (v === undefined ? "ok" : { ok: v }), (e) => ({ error: e.message }));
  const init = outcome(q.initializationResult());
  const host =
    c.host === "set_permission_mode_early"
      ? hostOutcome(q.setPermissionMode("default"))
      : c.host === "set_permission_mode"
        ? hostOutcome(q.initializationResult().then(() => q.setPermissionMode("default")))
        : undefined;
  let end = null;
  let after;
  try {
    for await (const msg of q) messages.push(msg.subtype === undefined ? msg.type : `${msg.type}/${msg.subtype}`);
  } catch (e) {
    end = e.message;
  } finally {
    finish();
  }
  if (c.host === "set_permission_mode_after") after = hostOutcome(q.setPermissionMode("default"));
  await waitExit(pidFile);
  const eof = existsSync(events) && readFileSync(events, "utf8").includes('"eof"');
  const replies = {};
  for (const line of readFileSync(log, "utf8").split("\n").filter(Boolean)) {
    const m = JSON.parse(line);
    if (m.type !== "control_response") continue;
    const id = m.response?.request_id;
    const key = typeof id === "string" ? id : `#${JSON.stringify(id) ?? "undefined"}`;
    (replies[key] ??= []).push(m.response);
  }
  rmSync(tmp, { recursive: true, force: true });
  const byText = (a, b) => (JSON.stringify(a) < JSON.stringify(b) ? -1 : 1);
  const sorted = Object.fromEntries(Object.keys(replies).sort().map((k) => [k, replies[k].sort(byText)]));
  return { init: await init, ...((host || after) && { host: await (host ?? after) }), messages, ...(wired && { calls }), replies: sorted, end, eof };
}

const fake = buildFake();
const [scriptJson, ids] = script();
const cases = { bare: await record(fake, false), wired: await record(fake, true) };
const redelivery = [];
for (const c of REDELIVERY) {
  const recorded = {};
  for (const setup of c.setups ?? ["bare", "wired"]) recorded[setup] = await recordRedelivery(fake, c, setup === "wired");
  redelivery.push({ name: c.name, ...(c.host && { host: c.host }), script: c.script, recorded });
}
const file = join(rustDir, "crates/claudius-agent/tests/fixtures/control_golden.json");
writeFileSync(file, `${JSON.stringify({ sdkVersion, collectMs: COLLECT_MS, script: scriptJson, ids, cases, redelivery }, null, 2)}\n`);
for (const [name, replies] of Object.entries(cases)) {
  const unanswered = Object.entries(replies).filter(([, r]) => r === null).map(([n]) => n);
  console.log(`${name}: ${Object.keys(replies).length} requests, unanswered: ${unanswered.join(", ")}`);
}
for (const { name, recorded } of redelivery) {
  for (const [setup, r] of Object.entries(recorded)) {
    console.log(`redelivery ${name}/${setup}: replies ${Object.keys(r.replies).join(" ")}${r.end ? `; ended: ${r.end}` : ""}`);
  }
}
console.log(`wrote ${file.slice(repo.length + 1)}`);
