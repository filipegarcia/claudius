#!/usr/bin/env node
// Golden fixture for `forkSession`: what the REAL TypeScript Agent SDK writes.
//
//   node rust/scripts/fork-golden.mjs
//
// For each case it writes a source transcript (plus an optional
// `custom-title.json` sidecar) under a throwaway CLAUDE_CONFIG_DIR, calls
// `forkSession()` from node_modules/@anthropic-ai/claude-agent-sdk, and records
// the forked JSONL (or the error) into
// rust/crates/claudius-core/tests/fixtures/fork_golden.json.
//
// Forks are random (new uuids, `new Date()`), so the output is normalized:
// the new session id becomes `$FORK`, every other uuid that isn't in the
// source becomes `$U1`, `$U2`, ... by first appearance, and every ISO timestamp
// that isn't in the source becomes `$NOW`. `crates/claudius-core/tests/fork_golden.rs`
// runs `sessions_store::fork_file` on the same inputs, normalizes the same
// way, and compares byte for byte. Re-run after bumping the SDK.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;

const configDir = mkdtempSync(join(tmpdir(), "claudius-fork-golden-"));
process.env.CLAUDE_CONFIG_DIR = configDir;
const { forkSession } = await import(join(sdkPath, "sdk.mjs"));
const projectDir = join(configDir, "projects", "-golden-project");

const SID = "11111111-1111-4111-8111-111111111111";
const OTHER = "22222222-2222-4222-8222-222222222222";
const U = (n) => `00000000-0000-4000-8000-${n.toString(16).padStart(12, "0")}`;
const ts = (n) => `2026-01-01T00:00:${String(n).padStart(2, "0")}.000Z`;
const base = (uuid, parentUuid, n) => ({
  parentUuid,
  isSidechain: false,
  cwd: "/golden/project",
  sessionId: SID,
  version: "2.1.299",
  uuid,
  timestamp: ts(n),
});
const user = (n, parent, text, extra = {}) => ({
  ...base(U(n), parent, n),
  type: "user",
  message: { role: "user", content: text },
  ...extra,
});
const asst = (n, parent, text, extra = {}) => ({
  ...base(U(n), parent, n),
  type: "assistant",
  message: { id: `msg_${n}`, role: "assistant", content: [{ type: "text", text }] },
  ...extra,
});
const progress = (n, parent) => ({ ...base(U(n), parent, n), type: "progress", data: { type: "hook_progress" } });
const system = (n, parent, subtype, extra = {}) => ({ ...base(U(n), parent, n), type: "system", subtype, ...extra });
const attachment = (n, parent, att, extra = {}) => ({ ...base(U(n), parent, n), type: "attachment", attachment: att, ...extra });
const linear = () => [user(1, null, "hello there"), asst(2, U(1), "hi"), user(3, U(2), "next"), asst(4, U(3), "done")];

// SDK 0.3.327's data-flow and derived-from lines (R14l2).
const THIRD = "33333333-3333-4333-8333-333333333333";
const FOURTH = "44444444-4444-4444-8444-444444444444";
const FIFTH = "55555555-5555-4555-8555-555555555555";
const SIXTH = "66666666-6666-4666-8666-666666666666";
const on = { dataFlowOn: true };
const linearOn = () => [user(1, null, "hello there", on), asst(2, U(1), "hi", on), user(3, U(2), "next", on), asst(4, U(3), "done", on)];
const dfr = (sessionId, records, extra = {}) => ({ type: "data-flow-records", v: 1, sessionId, records, ...extra });
const snap = (sessionId, records, extra = {}) => dfr(sessionId, records, { snapshot: true, ...extra });
const dfi = (sessionId, extra = {}) => ({ type: "data-flow-incomplete", v: 1, sessionId, ...extra });
const call = (id, extra = {}) => ({ tool_name: "Bash", tool_use_id: id, ...extra });
const resp = (id, listed, extra = {}) => ({ response_id: `msg_${id}`, ...(listed ? { listed: listed.map((l) => `msg_${l}`) } : {}), ...extra });
const derived = (sessions, extra = {}) => ({ type: "derived-from", v: 1, sessionId: SID, sessions, ...extra });
const ccs = (id, via = "fork", extra = {}) => ({ type: "claude_code_session", id, via, ...extra });

const result = (n, parent, tool, extra = {}) => user(n, parent, [{ type: "tool_result", tool_use_id: tool, content: "ok" }], extra);
const toolUse = (n, parent, tool) => asst(n, parent, "", { message: { id: `msg_${n}`, role: "assistant", content: [{ type: "tool_use", id: tool, name: "Bash", input: {} }] } });
/** A tool call, a compaction, and the call's result (dated before it) after the summary. */
const overtaken = (late = {}, meta = {}) => [
  user(1, null, "a"),
  toolUse(2, U(1), "t1"),
  system(3, null, "compact_boundary", { content: "Conversation compacted", timestamp: ts(4), compactMetadata: { trigger: "auto", ...meta } }),
  user(4, U(3), "summary", { isCompactSummary: true }),
  result(5, U(2), "t1", { sourceToolAssistantUUID: U(2), timestamp: ts(3), ...late }),
  asst(6, U(5), "after"),
];
/** A tool call on one branch, a second branch, then the call's result. */
const rewound = () => [user(1, null, "q"), asst(2, U(1), "r"), user(3, U(2), "a"), toolUse(4, U(3), "t1"), user(5, U(2), "c"), asst(6, U(5), "d"), result(7, U(4), "t1")];
/** One of the CLI's own lines beside the messages. */
const mark = (type, fields = {}, sessionId = SID) => ({ type, ...fields, sessionId });
const sprout = (began, account = "acc", organization = "org") => mark("curious-sprout", { began, account, organization });
const owner = (accountUuid, extra = {}) => mark("session-owner", { accountUuid, restricted: ["ldr"], ...extra });
const slash = (name, args = "") => `<command-name>${name}</command-name>\n            <command-message>${name.slice(1)}</command-message>\n            <command-args>${args}</command-args>`;
const kept = (n, parent, extra = {}) => system(n, parent, "plugin", { content: "", pluginRow: { name: "state:kept" }, ...extra });
/** `/compact` and its output (the cut), then what it carries over. */
const compactedBy = (command, next) => [
  user(1, null, command),
  user(2, U(1), "<local-command-stdout>Compacted</local-command-stdout>"),
  attachment(3, U(2), { type: "invoked_skills", n: 1 }),
  attachment(4, U(3), { type: "something" }),
  kept(5, U(4)),
  attachment(6, U(5), { type: "command_permissions" }),
  attachment(7, U(6), { type: "goal_status" }),
  user(8, U(7), next),
  attachment(9, U(8), { type: "goal_status" }),
];
const ORG = "abcdef00-1111-4111-8111-00000000000a";
const without = (o, key) => Object.fromEntries(Object.entries(o).filter(([k]) => k !== key));

// [name, transcript lines (objects or raw strings), options, sidecar title?]
const cases = [
  ["full_copy_with_title", linear(), { title: "  My fork  " }],
  ["title_from_custom_title", [...linear(), { type: "custom-title", customTitle: "Original", sessionId: SID }], {}],
  ["title_from_ai_title", [...linear(), { type: "ai-title", aiTitle: "AI named", sessionId: SID }], {}],
  ["title_from_first_prompt", linear(), {}],
  [
    "title_empty_custom_falls_to_ai",
    [{ type: "ai-title", aiTitle: "AI wins", sessionId: SID }, ...linear(), { type: "custom-title", customTitle: "", sessionId: SID }],
    {},
    "Sidecar loses",
  ],
  ["title_from_sidecar", linear(), {}, "Sidecar title"],
  [
    "title_fallback_forked_session",
    [
      user(1, null, [{ type: "tool_result", tool_use_id: "t", content: "x" }]),
      asst(2, U(1), "only a reply"),
    ],
    {},
  ],
  ["blank_title_option_derives", linear(), { title: "   " }],
  ["up_to_mid_chain", linear(), { upToMessageId: U(2) }],
  ["up_to_not_found", linear(), { upToMessageId: U(99) }],
  [
    "up_to_queued_command_source_uuid",
    [
      user(1, null, "first"),
      asst(2, U(1), "ok"),
      attachment(3, U(2), { type: "queued_command", prompt: "queued", source_uuid: U(1) }),
      attachment(4, U(3), { type: "queued_command", prompt: "other", source_uuid: U(77) }),
      user(5, U(4), "later"),
    ],
    { upToMessageId: U(77) },
  ],
  [
    "progress_bridged_and_dropped",
    [user(1, null, "go"), asst(2, U(1), "working"), progress(3, U(2)), progress(4, U(3)), user(5, U(4), "after"), asst(6, U(5), "fin")],
    {},
  ],
  [
    "progress_cycle",
    [user(1, null, "go"), progress(2, U(3)), progress(3, U(2)), asst(4, U(2), "loop")],
    {},
  ],
  [
    "sidechain_filtered",
    [user(1, null, "main"), asst(2, U(1), "side", { isSidechain: true }), asst(3, U(1), "zero", { isSidechain: 0 }), user(4, U(3), "end")],
    {},
  ],
  [
    "logical_parent_uuid",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, null, "compact_boundary", { logicalParentUuid: U(2), content: "Conversation compacted" }),
      user(4, U(3), "summary", { isCompactSummary: true, logicalParentUuid: U(88) }),
      asst(5, U(4), "c", { logicalParentUuid: null }),
      user(6, U(5), "d", { logicalParentUuid: 7 }),
    ],
    {},
  ],
  [
    "compact_metadata_remap",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: {
          trigger: "auto",
          preservedMessages: { anchorUuid: U(2), uuids: [U(1), U(2), U(55)], allUuids: [U(1)], keep: 1 },
          runningTurnSends: [U(1)],
          preTokens: 1000,
          preservedSegment: { headUuid: U(1), anchorUuid: U(3), tailUuid: U(2), extra: true },
          after: "x",
        },
      }),
      system(4, U(3), "compact_boundary", { compactMetadata: { preservedMessages: null, trigger: "manual" } }),
      system(5, U(4), "compact_boundary", { compactMetadata: { runningTurnSends: [] } }),
      system(6, U(5), "compact_boundary", { compactMetadata: { trigger: "untouched" } }),
      user(7, U(6), "e"),
    ],
    {},
  ],
  [
    "deferred_tools_and_refusal_fallback",
    [
      user(1, null, "a"),
      progress(2, U(1)),
      attachment(3, U(2), { type: "deferred_tools_record", nameOnlyAnnouncements: [U(1), "unknown", 5, U(2)], tools: ["x"] }),
      system(4, U(3), "model_refusal_fallback", { content: "fell back" }),
      asst(5, U(4), "z"),
    ],
    {},
  ],
  [
    "trailer_entries",
    [
      { type: "history-suppression", sessionId: OTHER, cause: "x" },
      { type: "atis-latch", sessionId: SID, atis: "OK~!" },
      { type: "atis-latch", sessionId: SID, atis: "has space" },
      { type: "atis-latch", sessionId: OTHER, atis: "OTHER" },
      { type: "content-replacement", sessionId: SID, replacements: [{ a: 1 }] },
      { type: "content-replacement", sessionId: OTHER, replacements: [{ ignored: true }] },
      ...linear(),
      { type: "content-replacement", sessionId: SID, replacements: [{ b: 2 }, "c"] },
      { type: "relocated", sessionId: SID, relocatedCwd: "/first" },
      { type: "relocated", sessionId: SID, relocatedCwd: "/second" },
      { type: "relocated", sessionId: SID, relocatedCwd: "" },
      // SDK 0.3.312: the `tools-used` trailer, kept to non-empty strings.
      { type: "tools-used", sessionId: SID, tools: ["Bash", "", "Read", 5, null, "Bash"] },
      { type: "tools-used", sessionId: OTHER, tools: ["Ignored"] },
    ],
    {},
  ],
  [
    // The last trailer for this session wins, a non-array is no trailer at
    // all, and an all-blank array still forks an (empty) list on.
    "tools_used_last_wins",
    [
      ...linear(),
      { type: "tools-used", sessionId: SID, tools: ["First"] },
      { type: "tools-used", sessionId: SID, tools: "Edit" },
      { type: "tools-used", sessionId: SID, tools: ["", ""] },
    ],
    {},
  ],
  [
    "tools_used_only_trailer",
    [...linear(), { type: "tools-used", sessionId: SID, tools: ["Write"] }],
    {},
  ],
  [
    "reset_keys_and_forked_from",
    [
      user(1, null, "a", {
        teamName: "t",
        agentName: "ag",
        sessionKind: "k",
        slug: "s",
        sourceToolAssistantUUID: U(9),
        summarizedTurnPromptUuids: [U(9)],
        droppedPromptUuids: [],
        turnAttributionKey: "turn-1",
        forkedFrom: { sessionId: OTHER, messageUuid: U(9) },
      }),
      asst(2, U(1), "b"),
    ],
    {},
  ],
  [
    "numbers_keys_and_odd_lines",
    [
      user(1, null, "a"),
      `  {"type":"assistant","uuid":"${U(2)}","parentUuid":"${U(1)}","sessionId":"${SID}","timestamp":"${ts(2)}","costUSD":1.0,"big":1e21,"10":1,"2":2,"message":{"id":"m","content":[]}}\r`,
      "not json at all",
      "5",
      "null",
      "[1,2]",
      `{"type":"user","uuid":7,"message":{"content":"bad uuid"}}`,
      "",
      "   ",
      user(3, U(2), "c"),
    ],
    {},
  ],
  [
    "missing_timestamps",
    [
      { type: "user", uuid: U(1), parentUuid: null, sessionId: SID, message: { role: "user", content: "no ts" } },
      { type: "assistant", uuid: U(2), parentUuid: U(1), sessionId: SID, message: { id: "m", content: [] } },
    ],
    {},
  ],
  ["duplicate_uuid", [user(1, null, "a"), asst(2, U(1), "first copy"), asst(2, U(1), "second copy"), user(3, U(2), "c")], {}],
  [
    "no_messages_only_metadata",
    [{ type: "custom-title", customTitle: "x", sessionId: SID }, { type: "summary", summary: "s" }],
    {},
  ],
  ["no_messages_all_progress", [progress(1, null), progress(2, U(1))], {}],
  ["no_messages_all_sidechain", [user(1, null, "x", { isSidechain: true })], {}],
  [
    "up_to_prunes_dead_compaction",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, null, "compact_boundary", { logicalParentUuid: U(2) }),
      user(4, U(3), "summary", { isCompactSummary: true }),
      asst(5, U(4), "after compact"),
      user(6, U(2), "rewound branch"),
    ],
    { upToMessageId: U(6) },
  ],
  [
    "up_to_compact_boundary",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, null, "compact_boundary", { logicalParentUuid: U(2) }),
      user(4, U(3), "summary", { isCompactSummary: true }),
    ],
    { upToMessageId: U(3) },
  ],
  [
    "up_to_progress_in_tail",
    [user(1, null, "a"), asst(2, U(1), "b"), progress(3, U(2)), user(4, U(3), "c")],
    { upToMessageId: U(3) },
  ],
  [
    "up_to_keeps_side_branch",
    [user(1, null, "a"), asst(2, U(1), "b"), user(3, U(2), "x"), asst(4, U(3), "y"), user(5, U(2), "f")],
    { upToMessageId: U(5) },
  ],
  [
    "up_to_with_preserved_messages",
    [
      system(1, null, "compact_boundary", {
        compactMetadata: { preservedMessages: { anchorUuid: U(1), uuids: [U(2), U(3)] } },
      }),
      user(2, U(1), "kept a"),
      asst(3, U(2), "kept b"),
      user(4, U(3), "after"),
      asst(5, U(4), "tail"),
      user(6, U(3), "branch"),
    ],
    { upToMessageId: U(6) },
  ],
  [
    "up_to_parallel_tool_results",
    [
      user(1, null, "run two"),
      { ...asst(2, U(1), ""), message: { id: "msg_p", role: "assistant", content: [{ type: "tool_use", id: "t1", name: "Bash", input: {} }] } },
      { ...asst(3, U(2), ""), message: { id: "msg_p", role: "assistant", content: [{ type: "tool_use", id: "t2", name: "Bash", input: {} }] } },
      user(4, U(2), [{ type: "tool_result", tool_use_id: "t1", content: "r1" }]),
      user(5, U(3), [{ type: "tool_result", tool_use_id: "t2", content: "r2" }]),
      asst(6, U(5), "both done"),
      user(7, U(6), "more"),
    ],
    { upToMessageId: U(6) },
  ],
  // ---- SDK 0.3.327 ----
  [
    // `requestSessionId` on assistant entries (`Ij`): their own string,
    // else `forkedFrom.sessionId` (an object's string), else `sessionId`;
    // every other entry loses it.
    "request_session_id",
    [
      user(1, null, "a", { requestSessionId: "user-has-one" }),
      { ...base(U(2), U(1), 2), requestSessionId: "req-own", type: "assistant", message: { id: "m2", content: [] } },
      asst(3, U(2), "from a fork", { forkedFrom: { sessionId: OTHER, messageUuid: U(90) } }),
      asst(4, U(3), "non-strings", { requestSessionId: 5, forkedFrom: { sessionId: 7 } }),
      asst(5, U(4), "array forkedFrom", { requestSessionId: null, forkedFrom: [OTHER] }),
      asst(6, U(5), "string forkedFrom", { forkedFrom: "x" }),
      asst(7, U(6), "empty string", { requestSessionId: "" }),
      asst(8, U(7), "no session", { sessionId: 42 }),
      system(9, U(8), "informational", { requestSessionId: "sys" }),
      attachment(10, U(9), { type: "x" }, { requestSessionId: "att" }),
      asst(11, U(10), "last"),
    ],
    {},
  ],
  [
    // Its own string wins over `forkedFrom`'s.
    "request_session_id_own_first",
    [
      user(1, null, "a"),
      asst(2, U(1), "both", { requestSessionId: "req-own", forkedFrom: { sessionId: OTHER, messageUuid: U(90) } }),
    ],
    {},
  ],
  [
    "request_session_id_up_to",
    [user(1, null, "a"), asst(2, U(1), "b", { requestSessionId: "req-2" }), user(3, U(2), "c"), asst(4, U(3), "d")],
    { upToMessageId: U(2) },
  ],
  [
    // `sentAsUuid` joined the keys a fork resets.
    "sent_as_uuid_reset",
    [user(1, null, "a", { sentAsUuid: U(9) }), asst(2, U(1), "b", { sentAsUuid: "x", turnAttributionKey: "t" })],
    {},
  ],
  [
    // Only object replacements are forked (`filter(B)`).
    "replacements_filter",
    [
      ...linear(),
      {
        type: "content-replacement",
        sessionId: SID,
        replacements: [{ a: 1 }, null, [1, 2], "s", 5, true, {}, { b: { c: [3] } }, []],
      },
      { type: "content-replacement", sessionId: SID, replacements: [{ d: 4 }] },
    ],
    {},
  ],
  [
    "replacements_all_filtered",
    [...linear(), { type: "content-replacement", sessionId: SID, replacements: ["s", null, [{ a: 1 }], 0] }],
    {},
  ],
  [
    // A voice call's talk carries its queued command in `fold.command`; its
    // `source_uuid` is remapped like a queued_command attachment's.
    "voice_call_talk_source_uuid",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "voice_call_talk", {
        fold: { before: 1, command: { prompt: "spoken", source_uuid: U(1), x: 1 }, after: 2 },
      }),
      system(4, U(3), "voice_call_talk", { fold: { command: { source_uuid: U(77) } } }),
      system(5, U(4), "voice_call_talk", { fold: { command: [U(1)] } }),
      system(6, U(5), "voice_call_talk", { fold: { command: { source_uuid: "" } } }),
      system(7, U(6), "voice_call_talk", { fold: [U(1)] }),
      system(8, U(7), "other_talk", { fold: { command: { source_uuid: U(1) } } }),
      system(9, U(8), "voice_call_talk", { fold: { command: { source_uuid: U(2) } }, attachment: { type: "queued_command", source_uuid: U(1) } }),
      attachment(10, U(9), { type: "queued_command", prompt: "q", source_uuid: U(2) }),
      asst(11, U(10), "c"),
    ],
    {},
  ],
  [
    "up_to_voice_call_talk_source_uuid",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "voice_call_talk", { fold: { command: { source_uuid: U(77) } } }),
      user(4, U(3), "later"),
    ],
    { upToMessageId: U(77) },
  ],
  [
    // A fork across a compaction: nothing trimmed.
    "across_compaction_full",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, null, "compact_boundary", { logicalParentUuid: U(2), compactMetadata: { trigger: "auto", preTokens: 9 } }),
      user(4, U(3), "summary", { isCompactSummary: true }),
      asst(5, U(4), "after"),
      user(6, U(5), "more"),
    ],
    {},
  ],
  [
    "across_compaction_up_to_after",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, null, "compact_boundary", { logicalParentUuid: U(2) }),
      user(4, U(3), "summary", { isCompactSummary: true }),
      asst(5, U(4), "after"),
      user(6, U(5), "more"),
    ],
    { upToMessageId: U(5) },
  ],
  [
    // Up to an entry after a trailing compaction: cut back to the
    // boundary's logical parent.
    "up_to_trailing_compaction",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      user(3, U(2), "c"),
      system(4, null, "compact_boundary", { logicalParentUuid: U(2) }),
      attachment(5, U(4), { type: "plan_mode" }),
    ],
    { upToMessageId: U(5) },
  ],
  [
    // A boundary anchored on itself names nothing: cut just before it.
    "up_to_self_anchored_compaction",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      progress(3, U(2)),
      system(4, U(3), "compact_boundary", {
        logicalParentUuid: U(1),
        compactMetadata: { preservedMessages: { anchorUuid: U(4), uuids: [U(1)] } },
      }),
      attachment(5, U(4), { type: "x" }),
    ],
    { upToMessageId: U(5) },
  ],
  [
    // Preserved messages name the cut point: the last one in the slice.
    "up_to_compaction_preserved",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      user(3, U(2), "c"),
      asst(4, U(3), "d"),
      system(5, U(4), "compact_boundary", {
        compactMetadata: { preservedMessages: { anchorUuid: U(6), uuids: [U(2), 7, U(99)] } },
      }),
      system(6, U(5), "informational"),
    ],
    { upToMessageId: U(6) },
  ],
  [
    // The named entry is one the previous boundary preserved: cut at that
    // boundary's anchor instead, when it comes later.
    "up_to_compaction_previous_anchor",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      user(3, U(2), "c"),
      asst(4, U(3), "d"),
      system(5, U(4), "compact_boundary", {
        compactMetadata: { preservedMessages: { anchorUuid: U(6), uuids: [U(3), U(4)] } },
      }),
      user(6, U(5), "summary", { isCompactSummary: true }),
      asst(7, U(6), "e"),
      system(8, U(7), "compact_boundary", { compactMetadata: { preservedSegment: { headUuid: U(4), anchorUuid: U(9), tailUuid: U(4) } } }),
      attachment(9, U(8), { type: "x" }),
    ],
    { upToMessageId: U(9) },
  ],
  [
    // An instant self-anchored boundary (durationMs 0) is no compaction.
    "up_to_instant_boundary",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: { durationMs: 0, preservedMessages: { anchorUuid: U(3), uuids: [U(1)] } },
      }),
      attachment(4, U(3), { type: "x" }),
    ],
    { upToMessageId: U(4) },
  ],
  [
    // ...nor is it the previous boundary whose anchor wins.
    "up_to_instant_previous_boundary",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: { durationMs: -0, preservedMessages: { anchorUuid: U(3), uuids: [U(2)] } },
      }),
      user(4, U(3), "c"),
      system(5, U(4), "compact_boundary", { logicalParentUuid: U(2) }),
    ],
    { upToMessageId: U(5) },
  ],
  [
    // Only a real boundary anchored at the fork point is unanchored: not an
    // instant self-anchored one, nor another system entry.
    "up_to_instant_boundary_itself",
    [
      user(1, null, "a"),
      system(2, U(1), "informational", {
        compactMetadata: { preservedMessages: { anchorUuid: U(3), uuids: [U(1)] }, postTokens: 3 },
      }),
      system(3, U(2), "compact_boundary", {
        compactMetadata: { durationMs: 0, preservedMessages: { anchorUuid: U(3), uuids: [U(1)] }, postTokens: 5 },
      }),
    ],
    { upToMessageId: U(3) },
  ],
  [
    // A boundary that took no time but anchors elsewhere is a compaction.
    "up_to_instant_not_self_anchored",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: { durationMs: 0, preservedMessages: { anchorUuid: U(4), uuids: [U(1)] } },
      }),
      attachment(4, U(3), { type: "x" }),
    ],
    { upToMessageId: U(4) },
  ],
  [
    // A cut that would leave only progress keeps the slice.
    "up_to_compaction_only_progress",
    [progress(1, null), system(2, U(1), "compact_boundary", { logicalParentUuid: U(1) }), attachment(3, U(2), { type: "x" })],
    { upToMessageId: U(3) },
  ],
  [
    // A boundary anchored at the fork point loses its preserved messages,
    // segment and postTokens.
    "up_to_unanchors_boundary",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: {
          trigger: "auto",
          preservedMessages: { anchorUuid: U(4), uuids: [U(1), U(2)] },
          postTokens: 100,
          preTokens: 900,
          runningTurnSends: [U(1)],
        },
      }),
      user(4, U(3), "summary", { isCompactSummary: true }),
      asst(5, U(4), "c"),
    ],
    { upToMessageId: U(4) },
  ],
  [
    "up_to_unanchors_segment",
    [
      user(1, null, "a"),
      asst(2, U(1), "b"),
      system(3, U(2), "compact_boundary", {
        compactMetadata: { preservedMessages: null, preservedSegment: { headUuid: U(1), anchorUuid: U(4), tailUuid: U(2) }, postTokens: 1 },
      }),
      // A non-nullish `preservedMessages` hides the segment's anchor (`??`);
      // a truthy non-object one would crash the SDK's chain walk.
      system(5, U(3), "compact_boundary", {
        compactMetadata: { preservedMessages: false, preservedSegment: { anchorUuid: U(4) }, postTokens: 2 },
      }),
      user(4, U(5), "summary", { isCompactSummary: true }),
    ],
    { upToMessageId: U(4) },
  ],
  [
    // Titles read typed entries: a `customTitle` on a user entry isn't one.
    "title_typed_custom_title",
    [
      ...linear(),
      { type: "custom-title", customTitle: "Real", sessionId: SID },
      user(5, U(4), "x", { customTitle: "Fake" }),
      `{"type":"user","meta":{"type":"custom-title"},"customTitle":"Nested"}`,
      { type: "custom-title", customTitle: 5, sessionId: SID },
    ],
    {},
  ],
  [
    // Only the two spellings of the type are looked for, though the line
    // parses to a custom-title entry either way.
    "title_type_spelled_otherwise",
    [
      ...linear(),
      { type: "custom-title", customTitle: "Plain", sessionId: SID },
      `{"type" :"custom-title","customTitle":"Space before colon"}`,
      `{"type":"custom\\u002dtitle","customTitle":"Escaped"}`,
    ],
    {},
  ],
  [
    "title_spaced_custom_title",
    [...linear(), `{"type": "custom-title", "customTitle": "Spaced", "sessionId": "${SID}"}`],
    {},
  ],
  [
    // An entry appended onto a torn line is still read.
    "title_torn_line",
    [
      ...linear(),
      `{"type":"user","message":{"content":"tor{"type":"custom-title","customTitle":"Torn","sessionId":"${SID}"}`,
      `{"bad":{"type":"custom-title","customTitle":"After colon"}`,
    ],
    {},
  ],
  [
    "title_torn_after_comma",
    [...linear(), `{"a":1,{"type":"custom-title","customTitle":"Comma"}`, `[{"type":"ai-title","aiTitle":"Bracket"}`],
    {},
  ],
  [
    "title_typed_ai_title",
    [
      { type: "ai-title", aiTitle: "Head AI", sessionId: SID },
      ...linear(),
      asst(5, U(4), "x", { aiTitle: "Not typed" }),
    ],
    {},
  ],
  [
    // The first prompt reads as shown: a plugin's prompt is relabelled.
    "title_plugin_prompt",
    [
      user(1, null, "The demo plugin sent a message:\ndo <command-name>x</command-name> now\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u2014 it starts this turn in the user's place. Address the message above.", {
        pluginPrompt: { text: "do <command-name>x</command-name> now" },
      }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  [
    "title_plugin_prompt_bash",
    [
      user(1, null, "The demo plugin sent a message:\nrun <bash-input>ls</bash-input>\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u2014 it starts this turn in the user's place. Address the message above.", {
        pluginPrompt: { text: "run <bash-input>ls</bash-input>" },
      }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  [
    "title_plugin_prompt_empty_text",
    [
      user(1, null, "The demo plugin sent a message:\n\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u2014 it starts this turn in the user's place. Address the message above.", { pluginPrompt: { text: "" } }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  [
    "title_plugin_prompt_other_tail",
    [
      user(1, null, "The demo plugin sent a message:\ndo it\n\nnot the usual tail", { pluginPrompt: { text: "do it" } }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  [
    "title_plugin_prompt_mismatch",
    [
      user(1, null, "The demo plugin sent a message:\nsomething else\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u2014 it starts this turn in the user's place. Address the message above.", {
        pluginPrompt: { text: "do it" },
      }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  [
    "title_plugin_prompt_empty_label",
    [
      user(1, null, "The  plugin sent a message:\nhi\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns \u2014 it starts this turn in the user's place. Address the message above.", {
        pluginPrompt: { text: "hi" },
      }),
      asst(2, U(1), "ok"),
    ],
    {},
  ],
  // ---- SDK 0.3.327: data-flow records and derived-from (R14l2) ----
  ["df_snapshot", [...linearOn(), snap(SID, [call("t1"), call("t2", { inner_call_index: 0 }), resp("A"), call("t1"), resp("B")])], {}],
  [
    // Each non-snapshot line takes the trailing responses off, merges its
    // tool records in (a known key gains `no_message`), then puts the
    // responses back after them.
    "df_incremental",
    [
      ...linearOn(),
      dfr(SID, [call("t1"), resp("A")]),
      dfr(SID, [resp("B"), call("t2")]),
      dfr(SID, [call("t1", { no_message: true }), resp("C"), resp("A", [], { mark_sent_by: "user" })]),
      dfr(SID, [resp("D")]),
    ],
    {},
  ],
  [
    // A snapshot keeps the first record of each key: a later copy neither
    // replaces a carried one nor adds `no_message`.
    "df_snapshot_keeps_first",
    [
      ...linearOn(),
      snap(SID, [call("t1", { carried: true }), call("t1"), call("t2"), call("t2", { no_message: true }), call("t3", { implicit: true }), call("t3")]),
    ],
    {},
  ],
  // Only `snapshot: true` is a snapshot; a truthy one merges.
  ["df_snapshot_not_true", [...linearOn(), dfr(SID, [call("t1"), resp("A")]), dfr(SID, [call("t2")], { snapshot: 1 }), dfr(SID, [call("t3")], { snapshot: "true" })], {}],
  [
    // A carried record replaces nothing: the kept one stays as it was.
    "df_carried_over_carried",
    [
      ...linearOn(),
      dfr(SID, [call("t7", { carried: true, implicit: true })]),
      dfr(SID, [call("t7", { carried: true, mcp_tool_name: "m2" })]),
      dfr(OTHER, [call("t7", { carried: true, server: { type: "anthropic", id: "a" } })]),
    ],
    {},
  ],
  [
    "df_snapshot_replaces",
    [
      ...linearOn(),
      dfr(SID, [call("t1"), call("t2"), resp("A")]),
      snap(SID, [call("t3"), resp("B")]),
      dfr(SID, [call("t4")]),
    ],
    {},
  ],
  [
    // `listed` drops responses from this line's map and, when the last
    // matching record of a state is a listed response, from every state.
    "df_listed",
    [
      ...linearOn(),
      dfr(SID, [call("t1"), resp("A"), resp("B")]),
      dfr(OTHER, [call("o1"), resp("A"), resp("C")]),
      dfr(THIRD, [resp("A")]),
      dfr(FOURTH, [call("f1"), resp("C")]),
      dfr(SID, [resp("D", ["A", "X"])]),
      dfr(SID, [resp("B", ["B"])]),
    ],
    {},
  ],
  [
    "df_listed_odd_values",
    [
      ...linearOn(),
      dfr(SID, [call("t1"), resp("A"), resp("B"), resp("C")]),
      dfr(SID, [{ response_id: "msg_D", listed: ["msg_A", "bad", 5, null, "msg_staging_B"] }]),
      dfr(SID, [{ response_id: "msg_E", listed: "msg_C" }]),
    ],
    {},
  ],
  [
    "df_snapshot_listed",
    [
      ...linearOn(),
      dfr(OTHER, [call("o1"), resp("A")]),
      dfr(SID, [call("t1"), resp("B")]),
      snap(SID, [call("t2"), resp("C", ["A", "B", "C"])]),
    ],
    {},
  ],
  [
    "df_carried",
    [
      ...linearOn(),
      dfr(SID, [call("t1", { carried: true }), call("t2"), call("t3", { carried: true })]),
      dfr(SID, [call("t1"), call("t2", { carried: true }), call("t3", { carried: true, no_message: true })]),
      dfr(SID, [call("t5", { touched: { kind: "artifact", id: "a", action: "read" } }), call("t6", { carried: true })]),
      dfr(OTHER, [call("t5", { no_message: true, touched: { kind: "artifact", id: "a", action: "read" } }), call("t6"), call("t1", { carried: true })]),
    ],
    {},
  ],
  [
    "df_merge_keys",
    [
      ...linearOn(),
      dfr(SID, [
        call("k", { inner_call_index: 1 }),
        { tool_name: "Other", tool_use_id: "k", inner_call_index: 1 },
        { tool_name: "Other", tool_use_id: "k" },
        call("k"),
        { event_id: "k" },
        { event_id: "k", tool_name: "N" },
        { event_id: "k", inner_call_index: 2 },
        { tool_use_id: "k", event_id: "e" },
        call("k", { source: { type: "s", id: null } }),
        call("k", { source: { type: "s", id: "i" } }),
        call("k", { touched: { kind: "artifact", id: null, action: "copy" } }),
        call("k", { touched: { kind: "artifact", id: null, action: "copy", to: "t" } }),
      ]),
      dfr(SID, [{ tool_name: "Third", tool_use_id: "k", no_message: true }, { event_id: "k", tool_name: "N", carried: true }]),
    ],
    {},
  ],
  [
    "df_record_shapes",
    [
      ...linearOn(),
      snap(SID, [
        { tool_use_id: "t1" },
        { event_id: "e1" },
        {
          extra: 1,
          touched: { to: "z", action: "write", id: "k", kind: "memory", more: 1 },
          source: { id: null, type: "mcp", more: 1 },
          mcp_tool_name: "m",
          carried: true,
          implicit: true,
          no_message: true,
          inner_call_index: 3,
          event_id: "e2",
          tool_use_id: "t2",
          tool_name: "X",
        },
        { tool_name: 5, tool_use_id: "t3" },
        { tool_name: "", event_id: "e3" },
        { no_message: 1, implicit: "true", carried: false, tool_use_id: "t4", mcp_tool_name: "" },
        { tool_use_id: "t5", inner_call_index: 2147483647 },
        { tool_use_id: "a".repeat(256) },
        { tool_use_id: "\ud83d\ude00".repeat(128) },
        { tool_use_id: "t6", touched: { kind: "session", id: null, action: "copy" } },
        { response_id: "msg_R1", listed: "msg_x", mark_sent_by: "u", tool_use_id: "t9" },
        { response_id: "msg_local_R2", mark_sent_by: "" },
        { response_id: "msg_staging_R3", mark_sent_by: "a\u0001" },
      ]),
    ],
    {},
  ],
  [
    "df_invalid_records",
    [
      ...linearOn(),
      dfr(SID, [
        5,
        null,
        "s",
        [1],
        {},
        { tool_name: "x" },
        { tool_use_id: "" },
        { tool_use_id: "a".repeat(257) },
        { tool_use_id: "\ud83d\ude00".repeat(128) + "a" },
        { tool_use_id: "a\u0001" },
        { tool_use_id: "a\u007f" },
        { tool_use_id: 5 },
        call("i1", { inner_call_index: -1 }),
        call("i2", { inner_call_index: 1.5 }),
        call("i3", { inner_call_index: 2147483648 }),
        call("i4", { inner_call_index: "1" }),
        call("i5", { inner_call_index: null }),
        call("s1", { source: null }),
        call("s2", { source: { type: "x" } }),
        call("s3", { source: { type: "", id: null } }),
        call("s4", { source: { type: "x", id: 5 } }),
        call("s5", { source: [1] }),
        call("u1", { touched: { kind: "file", id: null, action: "read" } }),
        call("u2", { touched: { kind: "memory", id: null, action: "read", to: null } }),
        call("u3", { touched: { kind: "memory", action: "read" } }),
        call("u4", { touched: { kind: "memory", id: null, action: "move" } }),
        call("u5", { touched: "x" }),
        { response_id: null },
        { response_id: "msg_" },
        { response_id: 5 },
        { response_id: "msg_a_b" },
        call("ok"),
      ]),
    ],
    {},
  ],
  [
    "df_servers",
    [
      user(1, null, "connector ids: 00000000-0000-0000-0000-000000000001 147d4cd4-e06d-9572-d7a4-52c9b85b5c32 ffffffff-ffff-ffff-ffff-ffffffffffff", on),
      asst(2, U(1), "ok", on),
      snap(SID, [
        call("s1", { server: { type: "anthropic", id: "a", extra: 1 } }),
        call("s2", { server: { type: "anthropic" } }),
        call("s3", { server: null }),
        call("s4", { server: "x" }),
        call("s5", { server: { type: "claude_ai_connector", id: "conn_011111111111111111111112", directory_id: null } }),
        call("s6", { server: { directory_id: "d", id: "c", type: "claude_ai_connector" } }),
        call("s7", { server: { type: "claude_ai_connector", id: "c" } }),
        call("s8", { server: { type: "claude_ai_connector", id: "a_b_013XkLmNpQrStUvWxYz9AbCd", directory_id: "d" } }),
        call("s9", { server: { type: "claude_ai_connector", id: "x_01YcVfxkQb6JRzqk5kF2tNLv", directory_id: null } }),
        call("s10", { server: { type: "claude_ai_connector", id: "x_01YcVfxkQb6JRzqk5kF2tNLw", directory_id: null } }),
        call("s11", { server: { type: "claude_ai_connector", id: "x_0111111111111111111111", directory_id: null } }),
        call("s12", { server: { type: "claude_ai_connector", id: "x_02111111111111111111111", directory_id: null } }),
        call("s13", { server: { type: "claude_ai_connector", id: "x_01111111111111111111110", directory_id: null } }),
        call("s14", { server: { type: "claude_ai_connector", id: "c", directory_id: 5 } }),
        call("s15", { server: { type: "client_configured", transport: "stdio" } }),
        call("s16", { server: { type: "client_configured", transport: "ws" } }),
        call("s17", { server: { plugin_id_hash: "h", transport: "in_process", type: "client_configured", id: "x" } }),
        call("s18", { server: { type: "client_configured", transport: "http", plugin_id_hash: 5 } }),
        call("s19", { server: { type: "unknown", id: "x" } }),
        call("s20", { server: [1] }),
        call("s21", { server: { type: "anthropic", id: "" } }),
      ]),
    ],
    {},
  ],
  // `v` must be 1 (`1.0` parses as 1); anything else leaves the state
  // incomplete and merges nothing.
  ["df_v_mismatch", [...linearOn(), dfr(SID, [call("t1")]), dfr(SID, [call("t2")], { v: 2 })], {}],
  [
    "df_v_float",
    [...linearOn(), `{"type":"data-flow-records","v":1.0,"sessionId":"${SID}","records":[{"tool_use_id":"t1"}]}`],
    {},
  ],
  ["df_v_string", [...linearOn(), dfr(SID, [call("t1")], { v: "1" })], {}],
  ["df_v_missing", [...linearOn(), { type: "data-flow-records", sessionId: SID, records: [call("t1")] }], {}],
  ["df_records_not_array", [...linearOn(), dfr(SID, [call("t1")]), dfr(SID, { 0: call("t2") })], {}],
  // A transcript entry written without data flow on leaves every state so
  // far incomplete; one read before any state is harmless.
  ["df_data_flow_on_missing", [user(1, null, "a", on), dfr(SID, [call("t1")]), asst(2, U(1), "no flag")], {}],
  ["df_data_flow_on_before_state", [...linear(), dfr(SID, [call("t1")])], {}],
  [
    "df_data_flow_on_sidechain",
    [...linearOn(), dfr(SID, [call("t1")]), asst(5, U(4), "side", { isSidechain: true }), asst(6, U(4), "side 1", { isSidechain: 1 })],
    {},
  ],
  ["df_data_flow_on_not_true", [...linearOn(), dfr(SID, [call("t1")]), user(5, U(4), "x", { dataFlowOn: 1 })], {}],
  ["df_data_flow_on_progress", [...linearOn(), dfr(SID, [call("t1")]), progress(5, U(4))], {}],
  [
    "df_data_flow_on_other_state",
    [user(1, null, "a", on), dfr(OTHER, [call("o1")]), asst(2, U(1), "no flag"), dfr(SID, [call("t1")])],
    {},
  ],
  // A compaction leaves its session uncovered until a snapshot.
  [
    "df_uncovered_boundary",
    [...linearOn(), system(5, U(4), "compact_boundary", on), dfr(SID, [call("t1")])],
    {},
  ],
  [
    "df_boundary_then_snapshot",
    [...linearOn(), system(5, U(4), "compact_boundary", on), dfr(SID, [call("t1")]), snap(SID, [call("t2")])],
    {},
  ],
  [
    "df_snapshot_then_boundary",
    [...linearOn(), snap(SID, [call("t1")]), system(5, U(4), "compact_boundary", on)],
    {},
  ],
  [
    "df_boundary_bad_snapshots",
    [
      ...linearOn(),
      system(5, U(4), "compact_boundary", on),
      snap(SID, [call("t1")], { agentId: "a" }),
      dfr(SID, [call("t2")], { snapshot: "true" }),
      dfi(SID, { snapshot: true }),
    ],
    {},
  ],
  [
    "df_boundary_bad_version_snapshot",
    [...linearOn(), system(5, U(4), "compact_boundary", on), snap(SID, [call("t1")], { v: 2 })],
    {},
  ],
  [
    "df_boundary_sidechain",
    [
      system(1, null, "compact_boundary", { isSidechain: true }),
      user(2, null, "a", on),
      dfr(SID, [call("t1")]),
      system(3, U(2), "compact_boundary", { isSidechain: true, dataFlowOn: true }),
    ],
    {},
  ],
  [
    "df_boundary_sidechain_one",
    [system(1, null, "compact_boundary", { isSidechain: 1 }), user(2, null, "a", on), dfr(SID, [call("t1")])],
    {},
  ],
  [
    "df_boundary_other_session",
    [...linearOn(), system(5, U(4), "compact_boundary", { ...on, sessionId: OTHER }), dfr(SID, [call("t1")])],
    {},
  ],
  [
    "df_boundary_other_session_state",
    [...linearOn(), system(5, U(4), "compact_boundary", { ...on, sessionId: OTHER }), dfr(SID, [call("t1")]), dfr(OTHER, [call("o1")])],
    {},
  ],
  [
    "df_boundary_odd_session",
    [...linearOn(), system(5, U(4), "compact_boundary", { ...on, sessionId: 5 }), dfr(SID, [call("t1")]), dfr("5", [call("o1")])],
    {},
  ],
  // Only the forked session's state makes the fork carry records.
  ["df_other_session_only", [...linearOn(), dfr(OTHER, [call("o1")]), dfi(THIRD)], {}],
  ["df_sessions_in_order", [...linearOn(), dfr(OTHER, [call("o1"), resp("A")]), dfr(SID, [call("t1"), resp("B")]), dfr(OTHER, [call("o2")])], {}],
  [
    "df_agent_lines_skipped",
    [
      ...linearOn(),
      dfr(SID, [call("t1")], { agentId: "a1" }),
      dfr(SID, [call("t2")], { agentId: null }),
      dfi(SID, { agentId: "a1" }),
      dfr(5, [call("t3")]),
      dfi(null),
    ],
    {},
  ],
  [
    "df_agent_lines_then_main",
    [...linearOn(), dfr(SID, [call("t1")], { agentId: "a1" }), dfi(SID, { agentId: "a1" }), dfr(SID, [call("t2")])],
    {},
  ],
  ["df_incomplete_line", [...linearOn(), dfi(SID, { v: 7 }), dfr(SID, [call("t1")])], {}],
  ["df_incomplete_only", [...linearOn(), dfi(SID)], {}],
  ["df_incomplete_other", [...linearOn(), dfi(OTHER), dfr(SID, [call("t1")])], {}],
  ["df_empty_records", [...linearOn(), dfr(SID, [])], {}],
  ["df_up_to", [...linearOn(), dfr(SID, [call("t1"), resp("A")])], { upToMessageId: U(2) }],
  // derived-from: the forked session's last good line wins; a lost one adds.
  [
    "derived_from_basic",
    [
      ...linearOn(),
      derived([
        ccs(OTHER, "clear"),
        ccs(OTHER, "clear"),
        { started: "2026-01-01", via: "resume", id: null, type: "unknown", extra: 1 },
        ccs(THIRD, "fork", { started: "s" }),
        ccs(THIRD, "fork"),
      ]),
    ],
    {},
  ],
  ["derived_from_replaced", [...linearOn(), derived([ccs(OTHER)]), derived([ccs(THIRD, "branch")])], {}],
  ["derived_from_lost", [...linearOn(), derived([ccs(OTHER)]), derived([ccs(THIRD), { type: "bogus" }, ccs(OTHER)])], {}],
  [
    "derived_from_lost_then_good",
    [...linearOn(), derived([ccs(OTHER), 5]), derived([ccs(THIRD, "teleport")]), derived([ccs(FOURTH, "cloud"), null])],
    {},
  ],
  ["derived_from_v_mismatch", [...linearOn(), derived([ccs(OTHER)], { v: 2 })], {}],
  ["derived_from_sessions_not_array", [...linearOn(), derived({ 0: ccs(OTHER) })], {}],
  ["derived_from_other_session", [...linearOn(), { ...derived([ccs(OTHER)]), sessionId: OTHER }], {}],
  ["derived_from_empty", [...linearOn(), derived([])], {}],
  [
    "derived_from_shapes",
    [
      ...linearOn(),
      derived([
        ccs(""),
        { type: "unknown", id: "x", via: "fork" },
        { type: "unknown", via: "fork" },
        ccs(OTHER, "nope"),
        ccs(OTHER, 5),
        { type: "Claude_code_session", id: OTHER, via: "fork" },
        null,
        5,
        [ccs(OTHER)],
        ccs("a\u0001"),
        ccs("a".repeat(257)),
        ccs(OTHER, "compact", { started: "" }),
        ccs(OTHER, "compact", { started: 5 }),
        ccs(OTHER, "compact"),
        ccs(OTHER, "subprocess", { started: "x\n" }),
        ccs("a".repeat(256), "import"),
        { type: "unknown", id: null, via: "launch" },
        { type: "unknown", id: null, via: "launch", started: "t" },
        ccs(THIRD, "background"),
        ccs(THIRD, "teammate"),
      ]),
    ],
    {},
  ],
  [
    // The fork names every session its entries were forked from (the whole
    // file: sidechains and progress too), then itself.
    "derived_from_walk",
    [
      user(1, null, "a", { forkedFrom: { sessionId: OTHER, messageUuid: U(90) } }),
      asst(2, U(1), "b", { forkedFrom: { sessionId: OTHER } }),
      asst(3, U(2), "side", { isSidechain: true, forkedFrom: { sessionId: THIRD } }),
      { ...progress(4, U(2)), forkedFrom: { sessionId: FOURTH } },
      user(5, U(2), "c", { forkedFrom: [OTHER] }),
      user(6, U(5), "d", { forkedFrom: { sessionId: 5 } }),
      user(7, U(6), "e", { forkedFrom: { sessionId: "" } }),
      user(8, U(7), "f", { forkedFrom: { sessionId: "x\n" } }),
      user(9, U(8), "g", { forkedFrom: { sessionId: SID } }),
      user(10, U(9), "h", { forkedFrom: { sessionId: FIFTH } }),
      { type: "custom-title", customTitle: "x", sessionId: SID, forkedFrom: { sessionId: SIXTH } },
      derived([ccs(OTHER, "clear"), { type: "unknown", id: null, via: "fork" }]),
    ],
    {},
  ],
  [
    "derived_from_walk_up_to",
    [
      user(1, null, "a", on),
      asst(2, U(1), "b", on),
      user(3, U(2), "c", { ...on, forkedFrom: { sessionId: OTHER } }),
      dfr(SID, [call("t1")]),
    ],
    { upToMessageId: U(2) },
  ],
  [
    "derived_from_walk_without_lines",
    [user(1, null, "a", { forkedFrom: { sessionId: OTHER } }), asst(2, U(1), "b")],
    {},
  ],
  [
    "derived_from_with_data_flow",
    [...linearOn(), dfr(SID, [call("t1")]), derived([ccs(OTHER, "branch", { started: "2026" })]), dfr(OTHER, [call("o1")])],
    {},
  ],
  [
    // The data-flow and derived-from lines come after `tools-used` and
    // before `relocated`.
    "df_trailer_order",
    [
      { type: "history-suppression", sessionId: SID, cause: "x" },
      ...linearOn(),
      { type: "relocated", sessionId: SID, relocatedCwd: "/moved" },
      derived([ccs(OTHER, "clear")]),
      dfi(SID),
      { type: "tools-used", sessionId: SID, tools: ["Bash"] },
      dfr(SID, [call("t1")]),
      { type: "atis-latch", sessionId: SID, atis: "A" },
      { type: "content-replacement", sessionId: SID, replacements: [{ a: 1 }] },
    ],
    { title: "T" },
  ],
  // Lines that don't parse are skipped; `JSON.parse` reads an overflow as
  // Infinity (written `null`) and keeps a lone surrogate.
  [
    "df_malformed_lines",
    [
      ...linearOn(),
      `{"type":"data-flow-records","v":1,"sessionId":"${SID}","records":[{"tool_use_id":"t1"}]`,
      `{"type":"data-flow-records","v":1,"sessionId":5,"records":[{"tool_use_id":"t2"}]}`,
      `{"type":"data-flow-records","v":1,"sessionId":"${SID}","records":[{"tool_use_id":"t3","inner_call_index":1e400}]}`,
      `{"type":"data-flow-records","v":1,"sessionId":"${SID}","records":[{"tool_use_id":"\\ud800x","tool_name":"\\udfff"}]}`,
      `{"type":"derived-from","v":1,"sessionId":"${SID}","sessions":[{"type":"claude_code_session","id":"\\ud800x","via":"fork"}]}`,
      "null",
      "5",
      '"str"',
      "[]",
      "{}",
    ],
    {},
  ],
  [
    "df_overflow_version",
    [...linearOn(), `{"type":"data-flow-records","v":1e400,"sessionId":"${SID}","records":[]}`],
    {},
  ],
  [
    "malformed_overflow_and_lone_surrogate_messages",
    [
      user(1, null, "a"),
      `{"type":"assistant","uuid":"${U(2)}","parentUuid":"${U(1)}","sessionId":"${SID}","n":1e400,"m":-1e400,"message":{"id":"m","content":[{"type":"text","text":"lone \\ud83d here"}]}}`,
      user(3, U(2), "c"),
    ],
    {},
  ],
  // `Gc` in the fork (GF153, 0.3.358): a tool result dated before the
  // compaction it follows is copied under the row before it.
  ["late_result_after_compaction", overtaken(), {}],
  ["late_result_after_compaction_up_to", overtaken(), { upToMessageId: U(6) }],
  ["late_result_after_compaction_up_to_the_result", overtaken(), { upToMessageId: U(5) }],
  ["result_dated_after_compaction", overtaken({ timestamp: ts(5) }), {}],
  ["late_result_after_preserved_segment", overtaken({}, { preservedSegment: { headUuid: U(1), anchorUuid: U(4), tailUuid: U(1) } }), {}],
  [
    // The previous row is any row the fork keeps: a progress one here, and
    // not the sidechain one after it.
    "late_result_after_compaction_and_progress",
    [...overtaken().slice(0, 4), progress(7, U(4)), user(8, U(4), "side", { isSidechain: true }), ...overtaken().slice(4)],
    {},
  ],
  // Every copy of a row gets its last copy's parent.
  ["row_written_twice", [user(1, null, "a"), asst(2, U(1), "b"), user(3, U(1), "c"), asst(4, U(3), "d"), user(3, U(2), "c again")], {}],
  // A row without a `parentUuid` gets the key after its own ones.
  ["no_parent_key", [without(user(1, null, "a"), "parentUuid"), asst(2, U(1), "b")], {}],
  // The chain end a cut keeps (GF151): a late result doesn't, unless cut there.
  ["late_result_up_to_the_new_branch", rewound(), { upToMessageId: U(6) }],
  ["late_result_up_to_the_result", rewound(), { upToMessageId: U(7) }],
  // The marks a chat carries beside its messages (GF20, 0.3.358), in the
  // order the SDK writes them. Left out because a Rust fork keeps the line
  // where the SDK drops it: another `side`, an owner without an account or
  // with another restriction, an organization that isn't a uuid, a latch
  // behind a byte-order mark (`fork/marks.rs`).
  [
    "marks_all",
    [
      mark("memory-mode", { mode: "on", afterUuid: U(2) }),
      { type: "relocated", sessionId: SID, relocatedCwd: "/moved" },
      dfr(SID, [call("t1")]),
      mark("ended-by-model", {}, SID),
      mark("isolation-latch", { side: "connectors" }, OTHER),
      sprout("2026-01-02T00:00:00Z"),
      ...linear(),
      owner("acc-1", { organizationUuid: "org-1", via: "login", workspaceId: "wrkspc_1", profileAccountUuid: "p", other: 1 }),
      { type: "tools-used", sessionId: SID, tools: ["Bash"], stated: ["Read"] },
      { type: "atis-latch", sessionId: SID, atis: "A" },
      mark("hybrid-organization", { organizationUuid: ORG }, OTHER),
      { type: "content-replacement", sessionId: SID, replacements: [{ a: 1 }] },
      { type: "history-suppression", sessionId: SID, cause: "x" },
      { type: "api-request-route", provider: "bedrock", credential: "cloud", sessionId: SID },
    ],
    { title: "T" },
  ],
  ["latch_odd_side", [...linear(), mark("isolation-latch", { side: 5 })], {}],
  ["latch_after_the_cut", [...linear(), mark("isolation-latch", { side: "connectors" })], { upToMessageId: U(2) }],
  [
    "owner_first_restricted_wins",
    [
      ...linear(),
      owner("free", { restricted: undefined }),
      owner("empty", { restricted: [] }),
      owner("first", { via: "sso", workspaceId: "ws_1", profileAccountUuid: "", organizationUuid: 5 }),
      owner("second", { via: "console" }),
    ],
    {},
  ],
  ["owner_behind_bom", ["\uFEFF" + JSON.stringify(owner("acc-1")), ...linear()], {}],
  ["sprout_earliest", [...linear(), sprout("2026-01-02T00:00:00Z"), sprout("2026-01-01T00:00:00.5Z"), sprout("2026-01-03T00:00:00Z")], {}],
  ["sprout_same_instant", [...linear(), sprout("2026-01-02T01:00:00+01:00"), sprout("2026-01-02T00:00:00Z"), sprout("2026-01-02T00:00:00.0Z")], {}],
  ["sprout_other_account", [...linear(), sprout("2026-01-02T00:00:00Z"), sprout("2026-01-02T00:00:00Z", "b")], {}],
  ["sprout_mixed_stays", [...linear(), mark("curious-sprout", { isMixed: null }), sprout("2026-01-02T00:00:00Z")], {}],
  ["sprout_bad_date", [...linear(), sprout("2026-13-02T00:00:00Z")], {}],
  ["sprout_no_zone", [...linear(), sprout("2026-01-02T00:00:00")], {}],
  ["sprout_no_account", [...linear(), sprout("2026-01-02T00:00:00Z", null)], {}],
  ["sprout_without_fields", [...linear(), mark("curious-sprout")], {}],
  [
    "hybrid_organizations",
    [
      ...linear(),
      mark("hybrid-organization", { organizationUuid: ORG.toUpperCase() }),
      mark("hybrid-organization", { organizationUuid: ORG }),
      mark("hybrid-organization", { organizationUuid: U(200) }, OTHER),
    ],
    {},
  ],
  ["ended_in_the_last_part", [...linear(), mark("ended-by-model")], {}],
  ["ended_other_session", [...linear(), mark("ended-by-model", {}, OTHER)], {}],
  [
    "ended_before_the_last_start",
    [user(1, null, "a", { sessionId: OTHER }), asst(2, U(1), "b", { sessionId: OTHER }), user(3, null, "c"), asst(4, U(3), "d"), mark("ended-by-model", {}, OTHER)],
    {},
  ],
  ["ended_after_the_cut", [...linear(), user(5, U(4), "more", { sessionId: OTHER }), mark("ended-by-model", {}, OTHER)], { upToMessageId: U(4) }],
  ["ended_only_progress", [...linear(), { ...progress(5, U(4)), sessionId: OTHER }, mark("ended-by-model", {}, OTHER)], {}],
  ["ended_without_session_ids", [without(user(1, null, "a"), "sessionId"), without(asst(2, U(1), "b"), "sessionId"), { type: "ended-by-model" }], {}],
  [
    "memory_modes",
    [
      ...linear(),
      progress(5, U(4)),
      ...[U(2), U(99), U(4), U(5), null, 5].map((afterUuid, n) => ({ afterUuid, n, type: "memory-mode", sessionId: SID, mode: "on" })),
      mark("memory-mode", { mode: "off" }),
      mark("memory-mode", { mode: "theirs" }, OTHER),
    ],
    { upToMessageId: U(2) },
  ],
  ["memory_mode_after_a_progress_row", [...linear(), progress(5, U(4)), user(6, U(5), "x"), mark("memory-mode", { afterUuid: U(5) })], {}],
  [
    "tools_used_stated",
    [
      ...linear(),
      { type: "tools-used", sessionId: SID, tools: ["a"], stated: ["a", "", 5] },
      { type: "tools-used", sessionId: SID, tools: ["b"], stated: ["b", "a"] },
      { type: "tools-used", sessionId: SID, tools: ["c"] },
      { type: "tools-used", sessionId: SID, stated: ["d"] },
    ],
    {},
  ],
  ["tools_used_stated_empty", [...linear(), { type: "tools-used", sessionId: SID, tools: [], stated: [] }], {}],
  // The rows other rows name (GF155, 0.3.358's `zG` and `jG`).
  [
    "row_ids",
    [
      ...linear(),
      ...[
        { type: "hook_additional_context", answersRow: U(1), last: 1 },
        { type: "attachment_answer", rowUuid: U(1) },
        { type: "blocked_prompts_withdrawn", prompts: [U(1), U(99), 5], rest: [U(2)] },
        { type: "opened_file_in_ide", promptUuid: U(3) },
        { type: "message_sent_at", promptUuid: U(99) },
        { type: "prompt_as_file", promptUuid: 5 },
        { type: "deferred_tools_record", nameOnlyAnnouncements: U(1) },
        { type: "deferred_tools_record", nameOnlyAnnouncements: [U(1), U(99), 5] },
        { type: "something_else", promptUuid: U(1) },
      ].map((att, n) => attachment(5 + n, U(4 + n), att)),
    ],
    {},
  ],
  [
    "voice_ids",
    [
      user(1, null, "a", { origin: { kind: "voice-call", requestUuid: U(1), inReplyToUuid: U(99), n: 1 }, spokenOnCall: { lineUuids: [U(1)] } }),
      asst(2, U(1), "b", { spokenOnCall: { lineUuids: [U(1), "", U(99), 5], n: 1 } }),
      user(3, U(2), "c", { spokenOnCall: { lineUuids: ["", 5] } }),
      user(4, U(3), "d", { origin: { kind: "human", requestUuid: U(1) }, spokenOnCall: { n: 1, lineUuids: [U(2)] } }),
      user(5, U(4), "e", { origin: { kind: "voice-call", requestUuid: 5 }, spokenOnCall: 5 }),
    ],
    {},
  ],
  // Data-flow records as 0.3.358 reads and merges them (GF160).
  ["df_delta_gap", [...linearOn(), dfr(SID, [call("t1")]), dfr(SID, [call("t2")], { delta: { total: 3, after: call("t2") } })], {}],
  ["df_delta_ok", [...linearOn(), dfr(SID, [call("t1"), resp("a")]), dfr(SID, [call("t2")], { delta: { total: 2, after: call("t1") } })], {}],
  [
    "df_delta_counts_all_sessions",
    [...linearOn(), dfr(OTHER, [call("o1")]), dfr(SID, [call("t1")]), dfr(SID, [call("t2")], { delta: { total: 3, after: call("o1") } })],
    {},
  ],
  [
    "df_delta_restores_after_boundary",
    [
      ...linearOn(),
      dfr(SID, [call("t1"), resp("a")]),
      system(5, U(4), "compact_boundary", on),
      dfr(SID, [], { delta: { total: 1, after: call("t1") } }),
    ],
    {},
  ],
  ["df_delta_total_text", [...linearOn(), dfr(SID, [call("t1")], { delta: { total: "1", after: call("t1") } })], {}],
  ["df_delta_without_after", [...linearOn(), dfr(SID, [call("t1")], { delta: { total: 1 } })], {}],
  ["df_delta_not_an_object", [...linearOn(), dfr(SID, [call("t1"), resp("a")], { delta: null }), dfr(SID, [call("t2")], { delta: [1] })], {}],
  ["df_delta_snapshot", [...linearOn(), dfr(SID, [call("t1")]), snap(SID, [call("t2")], { delta: { total: 9 } })], {}],
  [
    "df_record_fields",
    [
      ...linearOn(),
      dfr(SID, [
        {
          web: [[0], [1, 0, 2]],
          touched: { resource_kind: "memory_index", previous_version: "memver_1", version: "memver_2", action: "write", id: "m", kind: "memory", to: "x" },
          file: "transcript",
          source: { id: null, type: "claude_code_session" },
          plugin_id: "a@b",
          mcp_tool_name: "m",
          no_content: true,
          no_edge: true,
          ...call("t1"),
        },
        call("t2", { plugin_id: 5, file: "other", source: { type: "x", id: "y" }, no_edge: 1 }),
        call("t3", { plugin_id: null, file: "else", source: { type: "claude_code_session", id: "y" } }),
        call("t4", { touched: { kind: "memory", id: "m", action: "write", version: "memver_1", created: true } }),
      ]),
    ],
    {},
  ],
  ...[
    { kind: "memory", id: "m", action: "read", version: "memver_" },
    { kind: "memory", id: "m", action: "copy", version: "memver_1" },
    { kind: "memory", id: null, action: "read", version: "memver_1" },
    { kind: "session", id: "m", action: "read", version: "memver_1" },
    { kind: "memory", id: "m", action: "write", previous_version: "memver_1" },
    { kind: "memory", id: "m", action: "write", version: "memver_1", previous_version: "memver_1" },
    { kind: "memory", id: "m", action: "read", version: "memver_2", previous_version: "memver_1" },
    { kind: "memory", id: "m", action: "write", version: "memver_2", previous_version: "memver_1", created: true },
    { kind: "memory", id: "m", action: "write", version: "memver_1", created: false },
    { kind: "memory", id: "m", action: "read", resource_kind: "other" },
    { kind: "artifact", id: "m", action: "read", resource_kind: "memory" },
  ].map((touched, n) => [`df_record_bad_touched_${n + 1}`, [...linearOn(), dfr(SID, [call("t1", { touched }), call("t2")])], {}]),
  [
    "df_web",
    [
      ...linearOn(),
      dfr(SID, [[], [[5]], [[2, 0, 1]], [[0, 1, 1]], [[0, 0]], Array(9).fill([0]), Array(8).fill([4]), [["0"]], 0, null].map((web, n) => call(`t${n}`, { web }))),
    ],
    {},
  ],
  [
    "df_memory_versions",
    [
      ...linearOn(),
      dfr(
        SID,
        [
          { action: "read", version: "memver_1" },
          { action: "read", version: "memver_2" },
          { action: "write", version: "memver_2" },
          { action: "write", version: "memver_2", previous_version: "memver_1" },
          { action: "write", version: "memver_2", created: true },
          { action: "write", version: "memver_2", resource_kind: "memory" },
          { action: "write", version: "memver_2" },
        ].map((t) => call("t1", { touched: { kind: "memory", id: "m", ...t } })),
      ),
    ],
    {},
  ],
  ...[
    ["refused_then_called", { tool_name: "refused.call" }, { carried: true }],
    ["called_then_refused", { carried: true }, { tool_name: "refused.call" }],
    ["web_added", { carried: true }, { carried: true, web: [[1]], no_message: true }],
    ["web_replaced", { web: [[0]], no_message: true }, { web: [[1]] }],
  ].map(([name, a, b]) => [`df_${name}`, [...linearOn(), dfr(SID, [call("t1", a)]), dfr(SID, [call("t1", b)])], {}]),
  // Rows copied from after the cut (GF23, 0.3.358's `W4` and `M4`).
  [
    "kept_state_after_the_cut",
    [...linear(), kept(5, U(4)), progress(6, U(5)), kept(7, U(6)), kept(8, U(7), { content: "x" }), kept(9, U(8), { pluginRow: { name: "x" } }), kept(10, U(9)), user(11, U(10), "no"), kept(12, U(11)), kept(13, U(3))],
    { upToMessageId: U(4) },
  ],
  ["kept_state_cut_earlier", [...linear(), kept(5, U(2)), kept(6, U(4))], { upToMessageId: U(2) }],
  ["kept_state_without_a_cut", [...linear(), kept(5, U(4))], {}],
  ["compact_carries_attachments", compactedBy(slash("/compact"), "go on"), { upToMessageId: U(2) }],
  ["compact_then_goal", compactedBy(slash("/compact"), slash("/goal", "win")), { upToMessageId: U(2) }],
  ["compact_then_goal_without_args", compactedBy(slash("/compact"), slash("/goal")), { upToMessageId: U(2) }],
  ["compact_in_blocks", compactedBy([{ type: "text", text: slash("/compact", "short") }, { type: "text", text: "x" }], "go on"), { upToMessageId: U(2) }],
  ["compact_other_command", compactedBy(slash("/clear"), "go on"), { upToMessageId: U(2) }],
  ["compact_among_words", compactedBy(`please ${slash("/compact")}`, "go on"), { upToMessageId: U(2) }],
  ...[
    ["shown", "SECRET hello", [{ text: "SECRET", shown: "Secret:" }]],
    ["removed", "SECRET hello SECRET", [{ text: "SECRET" }, { text: "" }, { text: 5 }, null]],
    ["tag_first", "SECRET<b>x</b> hello", [{ text: "SECRET" }]],
    ["tag_second", "SECRET one\n<b>x</b>", [{ text: "SECRET" }]],
    ["pasted_first", 'SECRET<pasted_content id="abcd">hello</pasted_content>', [{ text: "SECRET" }]],
    ["not_a_list", "SECRET hello", "SECRET"],
    ["dollar", "SECRET hello", [{ text: "SECRET", shown: "$& $1" }]],
  ].map(([name, text, hostText]) => [`title_host_text_${name}`, [user(1, null, text, { hostText }), asst(2, U(1), "hi")], {}]),
  // GF21: a prompt that starts with a tag, typed into the VS Code extension.
  ...[
    ["human", {}],
    ["other_origin", { origin: { kind: "peer" } }],
    ["other_entrypoint", { entrypoint: "cli" }],
    ["long", { message: { role: "user", content: `<b>${"x".repeat(300)}` } }],
    ["last_text_only", { message: { role: "user", content: [{ type: "text", text: "<b>one</b>" }, { type: "text", text: "<i>two</i>" }] } }],
  ].map(([name, extra]) => [`title_vscode_${name}`, [user(1, null, "<b>bold</b> start", { entrypoint: "claude-vscode", origin: { kind: "human" }, ...extra }), asst(2, U(1), "hi")], {}]),
  ["title_vscode_then_prompt", [user(1, null, "<b>x</b>", { entrypoint: "claude-vscode", origin: { kind: "human" } }), asst(2, U(1), "hi"), user(3, U(2), "plain")], {}],
  ["title_cross_session", [user(1, null, '<cross-session-message from="x">\nhello\n</cross-session-message>'), asst(2, U(1), "hi")], {}],
];

const UUID_G = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
const ISO_G = /\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z/g;
function normalize(text, source, forkId) {
  const seen = new Map();
  return text
    .split(forkId)
    .join("$FORK")
    .replace(UUID_G, (u) => {
      if (source.includes(u)) return u;
      if (!seen.has(u)) seen.set(u, `$U${seen.size + 1}`);
      return seen.get(u);
    })
    .replace(ISO_G, (t) => (source.includes(t) ? t : "$NOW"))
    .split("\n");
}

const out = [];
for (const [name, lines, options, sidecar] of cases) {
  rmSync(projectDir, { recursive: true, force: true });
  mkdirSync(projectDir, { recursive: true });
  const transcript = lines.map((l) => (typeof l === "string" ? l : JSON.stringify(l))).join("\n") + "\n";
  writeFileSync(join(projectDir, `${SID}.jsonl`), transcript);
  if (sidecar !== undefined) {
    mkdirSync(join(projectDir, SID), { recursive: true });
    writeFileSync(join(projectDir, SID, "custom-title.json"), JSON.stringify({ customTitle: sidecar }));
  }
  let result;
  try {
    const { sessionId } = await forkSession(SID, options);
    const forked = readFileSync(join(projectDir, `${sessionId}.jsonl`), "utf8");
    result = { lines: normalize(forked, transcript, sessionId) };
  } catch (e) {
    result = { error: e.message };
  }
  out.push({ name, sessionId: SID, transcript, sidecar: sidecar ?? null, options, result });
}
rmSync(configDir, { recursive: true, force: true });

const file = join(rustDir, "crates/claudius-core/tests/fixtures/fork_golden.json");
mkdirSync(dirname(file), { recursive: true });
writeFileSync(file, JSON.stringify({ sdkVersion, cases: out }, null, 2) + "\n");
console.log(`wrote ${out.length} cases to ${file}`);
