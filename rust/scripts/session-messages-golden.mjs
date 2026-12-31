#!/usr/bin/env node
// Golden fixture for the parts of the SDK's session readers that SDK 0.3.312
// changed (R09), recorded from the REAL Agent SDK:
//
//   node rust/scripts/session-messages-golden.mjs      (node@22)
//
// - `cases`: `getSessionMessages(id, {includeSystemMessages})` over synthetic
//   transcripts, with the SDK's `JSON.stringify` of the result. They pin the
//   two 0.3.312 changes in the pipeline: a task-notification `origin` keeps
//   `taskKind` only when it's exactly "mcp-task" (`yb`, 0.3.299 `dE`), and
//   "[Request interrupted: the session ended before this agent finished...]"
//   now counts as a reply (`aL`, 0.3.299 `AD`), so a queued command it
//   follows is delivered. Each case's transcript is kept as the exact text
//   written, under `<CLAUDE_CONFIG_DIR>/projects/golden/<id>.jsonl`.
// - `files`: `getSessionMessages(id, {includeSystemMessages})` over the
//   transcript FILE as written (I14b), kept as `hex` bytes (or a `dir`, a
//   `symlink`, a `mode`) under `<CLAUDE_CONFIG_DIR>/projects/golden-files/`:
//   the SDK reads the whole file and decodes each `\n`-split line lossily,
//   so invalid UTF-8 is U+FFFD; a BOM, NUL and control bytes, CRLF,
//   U+2028 / U+2029, blank and torn lines, no trailing newline; and the
//   lookup and read failures (empty, a directory, an unreadable file, a
//   dangling link), each `[]` with no throw.
// - `cases` after the first 13 (R14m2, appended with session ids of their
//   own so the cases and files above keep their bytes): what 0.3.327 reads
//   differently. A voice-call talk line rewritten at parse (`ep`: no `fold`
//   is a user turn, an object `fold.command` a queued_command attachment,
//   else kept); a `fold.command` that `ep` left counting as a queued command
//   for deliveries (`zz`); `voice-call` keeping `isMeta` visible (`NLe`); a
//   queued command on a compaction's anchor trailing the leaf (0.3.323
//   `eNe`); `tool_result_meta` (`WT`); a non-string preserved uuid skipping
//   its boundary (`Bp`); the 0.3.322 / 0.3.327 interrupt texts (`AF`);
//   queued copies compared as `JSON.stringify` prints them; and `Bp`'s
//   relinks with no `anchorUuid` / `tailUuid` (`undefined`, not `null`).
// - `cases` after 1c (R15a, 0.3.358): every field `fE` writes, as listed
//   at section 1d below.
// - `cases` after 1d (GF151, GF153, GF156, 0.3.358): which end of the chain
//   wins after a rewind, a tool result that a compaction overtook, and ids
//   reused across a compaction, as listed at section 1e below.
// - `gitStub`: the SDK's private macOS check that `git` is only the
//   developer-tools stub (0.3.312 `PD`, guarding `git worktree list`), lifted
//   out of sdk.mjs by shape and run with a fake `process.platform`, env and
//   fs over a matrix of PATHs and installs.
//
// Runs twice, each in a fresh child with a temp HOME and CLAUDE_CONFIG_DIR;
// both recordings must agree byte for byte. Written to
// rust/crates/claudius-core/tests/fixtures/session_messages_golden.json and
// replayed by crates/claudius-core/tests/session_messages_golden.rs.
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as nodePath from "node:path";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-core/tests/fixtures/session_messages_golden.json");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");

if (!process.env.SESSION_MESSAGES_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), "smg-rec-")));
    try {
      mkdirSync(join(tmp, "home"));
      mkdirSync(join(tmp, "config"));
      const r = spawnSync(process.execPath, [fileURLToPath(import.meta.url)], {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 26,
        env: {
          PATH: process.env.PATH,
          HOME: join(tmp, "home"),
          CLAUDE_CONFIG_DIR: join(tmp, "config"),
          TZ: "UTC",
          SESSION_MESSAGES_GOLDEN_CHILD: join(tmp, "out.json"),
        },
      });
      if (r.status !== 0) {
        process.stderr.write(r.stdout + r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(tmp, "out.json"), "utf8");
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) {
    writeFileSync(join(tmpdir(), "smg-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "smg-run1.json"), runs[1]);
    throw new Error(`the two recordings differ (see ${tmpdir()}/smg-run{0,1}.json)`);
  }
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  console.log(
    `wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} transcripts, ` +
      `${fixture.gitStub.length} git-stub probes, ${fixture.files.length} transcript files (SDK ${fixture.sdkVersion}, stable)`,
  );
  process.exit(0);
}

// ---- child ------------------------------------------------------------------

const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
const bundle = readFileSync(join(sdkPath, "sdk.mjs"), "utf8");
const { getSessionMessages } = await import(join(sdkPath, "sdk.mjs"));

// ---- 1. getSessionMessages ----

const SESSION_ENDED = "[Request interrupted: the session ended before this agent finished. Nobody asked it to stop.]";
let n = 0;
const sid = () => `00000000-0000-4000-8000-${String(++n).padStart(12, "0")}`;
/** A transcript entry on the main chain (`parent` null for the root). */
function entry(id, parent, type, extra) {
  return {
    parentUuid: parent,
    isSidechain: false,
    cwd: "/golden/project",
    version: "2.1.312",
    uuid: id,
    timestamp: `2026-01-01T00:00:${String(Number(id.slice(1)) % 60).padStart(2, "0")}.000Z`,
    type,
    ...extra,
  };
}
const user = (id, parent, content, extra) => entry(id, parent, "user", { message: { role: "user", content }, ...extra });
const assistant = (id, parent, text) =>
  entry(id, parent, "assistant", { message: { id: `msg_${id}`, role: "assistant", content: [{ type: "text", text }] } });
const queued = (id, parent, attachment) => entry(id, parent, "attachment", { attachment: { type: "queued_command", ...attachment } });
const tn = (extra) => ({ kind: "task-notification", ...extra });

/** A queued command, then `reply` (the entry that may or may not count as a reply). */
const queuedThen = (reply) => [user("u1", null, "go"), assistant("u2", "u1", "on it"), queued("u3", "u2", { prompt: "also this" }), reply];

const CASES = [
  // `taskKind` survives only as exactly "mcp-task".
  [
    "origin_task_kind",
    [
      user("u1", null, "first", { origin: tn({ subkind: "s", fireReason: "f", producer: "p", runId: "run-1", taskKind: "mcp-task", extra: 1 }) }),
      assistant("u2", "u1", "a"),
      user("u3", "u2", "shell", { origin: tn({ taskKind: "shell" }) }),
      assistant("u4", "u3", "b"),
      user("u5", "u4", "upper", { origin: tn({ taskKind: "MCP-TASK", runId: "bad run id" }) }),
      assistant("u6", "u5", "c"),
      user("u7", "u6", "null", { origin: tn({ taskKind: null, subkind: null }) }),
      assistant("u8", "u7", "d"),
      user("u9", "u8", "number", { origin: tn({ taskKind: 7 }) }),
      assistant("u10", "u9", "e"),
      user("u11", "u10", "other kind", { origin: { kind: "human", taskKind: "mcp-task" } }),
      assistant("u12", "u11", "f"),
      user("u13", "u12", "string origin", { origin: "mcp-task" }),
      assistant("u14", "u13", "g"),
    ],
  ],
  // A delivered queued command carries its normalized origin, from the
  // attachment's `origin` or its `commandMode`.
  [
    "queued_origin_task_kind",
    [
      user("u1", null, "go"),
      queued("u2", "u1", { prompt: "from mcp", origin: tn({ taskKind: "mcp-task", runId: "r2" }) }),
      queued("u3", "u2", { prompt: "from shell", origin: tn({ taskKind: "shell" }) }),
      queued("u4", "u3", { prompt: "by mode", commandMode: "task-notification", runId: "r4" }),
      assistant("u5", "u4", "ok"),
    ],
  ],
  // The 0.3.312 interrupt text is a reply in every shape the SDK checks.
  ["session_ended_string_is_a_reply", queuedThen(user("u4", "u3", SESSION_ENDED))],
  ["session_ended_with_more_text_is_a_reply", queuedThen(user("u4", "u3", `${SESSION_ENDED} (and then some)`))],
  ["session_ended_text_block_is_a_reply", queuedThen(user("u4", "u3", [{ type: "text", text: SESSION_ENDED }]))],
  [
    "session_ended_error_tool_result_is_a_reply",
    queuedThen(user("u4", "u3", [{ type: "tool_result", tool_use_id: "toolu_1", is_error: true, content: SESSION_ENDED }])),
  ],
  [
    "session_ended_non_error_tool_result_is_a_tool_reply",
    queuedThen(user("u4", "u3", [{ type: "tool_result", tool_use_id: "toolu_1", content: SESSION_ENDED }])),
  ],
  ["session_ended_mixed_blocks_is_a_prompt", queuedThen(user("u4", "u3", [{ type: "text", text: SESSION_ENDED }, { type: "text", text: "hi" }]))],
  ["session_ended_leading_space_is_a_prompt", queuedThen(user("u4", "u3", ` ${SESSION_ENDED}`))],
  ["other_interrupted_text_is_a_prompt", queuedThen(user("u4", "u3", "[Request interrupted: something else]"))],
  ["user_interrupt_is_a_reply", queuedThen(user("u4", "u3", "[Request interrupted by user]"))],
  ["plain_prompt_after_queued", queuedThen(user("u4", "u3", "a new prompt"))],
  ["assistant_after_queued", queuedThen(assistant("u4", "u3", "done"))],
];

const projects = join(process.env.CLAUDE_CONFIG_DIR, "projects", "golden");
mkdirSync(projects, { recursive: true });
const cases = [];
for (const [name, entries] of CASES) {
  const id = sid();
  const transcript = `${entries.map((e) => JSON.stringify({ ...e, sessionId: id })).join("\n")}\n`;
  writeFileSync(join(projects, `${id}.jsonl`), transcript);
  const results = {};
  for (const includeSystemMessages of [false, true]) {
    results[includeSystemMessages ? "withSystem" : "withoutSystem"] = JSON.stringify(
      await getSessionMessages(id, { includeSystemMessages }),
    );
  }
  cases.push({ name, sessionId: id, transcript, ...results });
}

// ---- 1b. getSessionMessages over transcript files ----

const fileDir = join(process.env.CLAUDE_CONFIG_DIR, "projects", "golden-files");
mkdirSync(fileDir, { recursive: true });
const fsid = () => `00000000-0000-4000-9000-${String(++n).padStart(12, "0")}`;
/** One transcript line for session `id`, as `JSON.stringify` writes it. */
const line = (id, e) => JSON.stringify({ ...e, sessionId: id });
/** A short main chain for `id`: a prompt `text`, a reply, then `more`. */
const chainOf = (id, text, more = "done") => [
  line(id, user("u1", null, text)),
  line(id, assistant("u2", "u1", "ok")),
  line(id, user("u3", "u2", more)),
  line(id, assistant("u4", "u3", "bye")),
];
/** `s` with each `@` replaced by the next of `bytes` (a Buffer each). */
function withBytes(s, ...bytes) {
  const parts = s.split("@");
  if (parts.length !== bytes.length + 1) throw new Error(`withBytes: ${parts.length - 1} marks, ${bytes.length} byte runs`);
  return Buffer.concat(parts.flatMap((p, i) => (i < bytes.length ? [Buffer.from(p), bytes[i]] : [Buffer.from(p)])));
}
const B = (...b) => Buffer.from(b);
const FILES = [
  // Invalid UTF-8 inside strings: each maximal bad run is one U+FFFD.
  ["invalid_utf8_in_strings", (id) => ({ bytes: Buffer.concat([withBytes(`${chainOf(id, "a@b@c@d@e@f@g").join("\n")}\n`,
    B(0xff), B(0xe2, 0x82), B(0xc0, 0xaf), B(0xed, 0xa0, 0x80), B(0xf4, 0x90, 0x80, 0x80), B(0x80))]) })],
  // A bad byte between tokens fails that line's parse: the line is dropped.
  ["invalid_utf8_between_tokens", (id) => {
    const [a, b, c, d] = chainOf(id, "first");
    return { bytes: Buffer.concat([Buffer.from(`${a}\n${b}\n`), withBytes(`${c.slice(0, 1)}@${c.slice(1)}\n${d}\n`, B(0xff))]) };
  }],
  // A character cut by the end of a line, and by the end of the file.
  ["truncated_character_at_line_and_file_end", (id) => {
    const [a, b, c] = chainOf(id, "cut");
    return { bytes: Buffer.concat([Buffer.from(`${a}\n${b}`), B(0xe2, 0x82), Buffer.from(`\n${c}\n`), B(0xf0, 0x9f, 0x98)]) };
  }],
  ["bom_first_line", (id) => ({ bytes: Buffer.from(`\ufeff${chainOf(id, "bom").join("\n")}\n`) })],
  ["crlf", (id) => ({ bytes: Buffer.from(`${chainOf(id, "crlf").join("\r\n")}\r\n`) })],
  ["lone_cr_joins_records", (id) => {
    const [a, b, c, d] = chainOf(id, "cr");
    return { bytes: Buffer.from(`${a}\n${b}\r${c}\n${d}\n`) };
  }],
  // Bytes up to 0x20 (NUL included) before a record are skipped; after one
  // they fail its parse (the would-be leaf `u5` is dropped).
  ["control_bytes_around_records", (id) => {
    const [a, b, c, d] = chainOf(id, "ctl");
    const e = line(id, user("u5", "u4", "nul after"));
    return { bytes: Buffer.concat([B(0x00, 0x01, 0x1f, 0x20, 0x09), Buffer.from(`${a}\n${b}\n${c}\n\x0b\x0c${d}\n${e}`), B(0x00), Buffer.from("\n")]) };
  }],
  ["line_and_paragraph_separators", (id) => ({ bytes: Buffer.from(`${chainOf(id, "one\u2028two\u2029three", "x\u2028").join("\n")}\n`) })],
  ["blank_and_whitespace_lines", (id) => ({ bytes: Buffer.from(`\n\n${chainOf(id, "blank").join("\n \t\n\n")}\n \n`) })],
  ["no_trailing_newline", (id) => ({ bytes: Buffer.from(chainOf(id, "tail").join("\n")) })],
  ["torn_last_line", (id) => {
    const [a, b, c, d] = chainOf(id, "torn");
    return { bytes: Buffer.from(`${a}\n${b}\n${c}\n${d.slice(0, 40)}`) };
  }],
  ["empty_file", () => ({ bytes: Buffer.alloc(0) })],
  ["only_newlines", () => ({ bytes: Buffer.from("\n\n\r\n") })],
  ["unreadable", (id) => ({ bytes: Buffer.from(`${chainOf(id, "secret").join("\n")}\n`), mode: 0 })],
  ["directory", () => ({ dir: true })],
  ["symlink", (id) => ({ symlink: `target-${id}.txt`, target: Buffer.from(`${chainOf(id, "linked").join("\n")}\n`) })],
  ["dangling_symlink", (id) => ({ symlink: `missing-${id}.txt` })],
];
const files = [];
for (const [name, make] of FILES) {
  const id = fsid();
  const body = make(id);
  const path = join(fileDir, `${id}.jsonl`);
  const kept = { name, sessionId: id };
  if (body.bytes !== undefined) {
    writeFileSync(path, body.bytes);
    kept.hex = body.bytes.toString("hex");
  } else if (body.dir) {
    // Not empty, so its `stat` size is over 0 and the lookup takes it.
    mkdirSync(path);
    writeFileSync(join(path, "inside"), "x");
    kept.dir = true;
  } else {
    if (body.target !== undefined) {
      writeFileSync(join(fileDir, body.symlink), body.target);
      kept.targetHex = body.target.toString("hex");
    }
    symlinkSync(body.symlink, path);
    kept.symlink = body.symlink;
  }
  if (body.mode !== undefined) {
    chmodSync(path, body.mode);
    kept.mode = body.mode;
  }
  for (const includeSystemMessages of [false, true]) {
    kept[includeSystemMessages ? "withSystem" : "withoutSystem"] = JSON.stringify(
      await getSessionMessages(id, { includeSystemMessages }),
    );
  }
  files.push(kept);
}

// ---- 1c. getSessionMessages on 0.3.327 (R14m2) ----
//
// Appended to `cases` after the files, with session ids of their own, so the
// cases and files above keep their bytes. An entry is an object (written
// with `JSON.stringify`, like the cases above) or a string, written as it is
// (for number spellings and key orders `JSON.stringify` can't write).

let v = 0;
const vsid = () => `00000000-0000-4000-a000-${String(++v).padStart(12, "0")}`;
const system = (id, parent, subtype, extra) => entry(id, parent, "system", { subtype, content: `${subtype} text`, ...extra });
const VOICE = { kind: "voice-call", callId: "call-1" };
/** A `voice_call_talk` line that `ep` rewrites, unless `extra` breaks it. */
const talk = (id, parent, extra) =>
  entry(id, parent, "system", { subtype: "voice_call_talk", level: "info", msgV: 1, content: `said ${id}`, origin: VOICE, ...extra });
/** The removal that marks a queued command delivered mid-turn. */
const absorbed = (extra) => ({ type: "queue-operation", operation: "remove", reason: "absorbed_mid_turn", timestamp: "2026-01-01T00:01:00.000Z", ...extra });
const toolUse = (id, parent) =>
  entry(id, parent, "assistant", {
    message: { id: `msg_${id}`, role: "assistant", content: [{ type: "tool_use", id: `toolu_${id}`, name: "Bash", input: {} }] },
  });
const denial = (toolUseId) => ({ type: "tool_result", tool_use_id: toolUseId, content: "denied", is_error: true });
/** A boundary preserving `uuids` (u3, u4) under the summary s6, then a turn. */
const preserving = (uuids) => [
  user("u1", null, "old prompt"),
  assistant("u2", "u1", "old reply"),
  user("u3", "u2", "kept prompt"),
  assistant("u4", "u3", "kept reply"),
  system("b5", null, "compact_boundary", { compactMetadata: { trigger: "manual", preservedMessages: { uuids, anchorUuid: "s6" } } }),
  user("s6", "b5", "summary", { isCompactSummary: true }),
  user("u7", "s6", "after"),
  assistant("u8", "u7", "after reply"),
];
/** A compaction whose queued command q7 hangs off its anchor, not the leaf. */
const queuedOnAnchor = (meta, anchor) => [
  user("u1", null, "old prompt"),
  assistant("u2", "u1", "old reply"),
  user("u3", "u2", "kept prompt"),
  assistant("u4", "u3", "kept reply"),
  system("b5", null, "compact_boundary", { compactMetadata: { trigger: "manual", ...meta } }),
  user("s6", "b5", "summary", { isCompactSummary: true }),
  queued("q7", anchor, { prompt: "queued during compaction" }),
];
/** user u1, then for each `[content, extra]` a tool call and its result. */
function denials(steps) {
  const out = [user("u1", null, "go")];
  let prev = "u1";
  let k = 2;
  for (const [content, extra] of steps) {
    const a = `u${k++}`;
    const r = `u${k++}`;
    out.push(toolUse(a, prev), user(r, a, content(`toolu_${a}`), extra));
    prev = r;
  }
  out.push(assistant(`u${k}`, prev, "done"));
  return out;
}
const KINDS = ["user-rejected", "permission-rule", "automode-blocked", "automode-unavailable", "automode-parsing-error", "interrupted", "cancelled"];
const SYSTEM_STOPPED =
  "[Request interrupted: the system running this conversation stopped before this turn finished. Nobody asked to stop this turn.]";
const AGENT_STOPPED =
  "[Agent call interrupted: the process running this conversation stopped before this agent finished, so it returned no result. Nobody asked it to stop.]";

const CASES_327 = [
  // (a) `ep`: a voice-call talk line without a `fold` is the user's turn
  // (`blocks` as its content when they're an array); with an object
  // `fold.command` it is a queued_command attachment built from that
  // command; anything else is left as a system entry.
  ["voice_talk_is_a_user_turn", [user("u1", null, "go"), assistant("u2", "u1", "listening"), talk("t3", "u2"), assistant("u4", "t3", "heard")]],
  [
    "voice_talk_blocks_are_the_content",
    [
      user("u1", null, "go"),
      talk("t2", "u1", { blocks: [{ type: "text", text: "from blocks" }], message: { role: "system", content: "old" } }),
      talk("t3", "t2", { blocks: { type: "text", text: "not an array" } }),
      assistant("u4", "t3", "ok"),
    ],
  ],
  ["voice_talk_meta_stays_visible", [user("u1", null, "go"), talk("t2", "u1", { isMeta: true }), assistant("u3", "t2", "ok")]],
  [
    "voice_talk_left_as_system",
    [
      user("u1", null, "go"),
      talk("t2", "u1", { content: ["not", "a", "string"] }),
      talk("t3", "t2", { content: 7 }),
      talk("t4", "t3", { origin: { kind: "human" } }),
      talk("t5", "t4", { origin: [VOICE] }),
      talk("t6", "t5", { origin: "voice-call" }),
      talk("t7", "t6", { origin: undefined }),
      talk("t8", "t7", { fold: null }),
      talk("t9", "t8", { fold: {} }),
      talk("t10", "t9", { fold: { command: [] } }),
      talk("t11", "t10", { fold: { command: "x" } }),
      talk("t12", "t11", { fold: [{ command: {} }] }),
      system("t13", "t12", "voice_call", { origin: VOICE }),
      user("t14", "t13", "typed", { subtype: "voice_call_talk", content: "top level", origin: VOICE }),
      assistant("u15", "t14", "ok"),
    ],
  ],
  [
    "voice_talk_fold_is_a_queued_command",
    [
      user("u1", null, "go"),
      assistant("u2", "u1", "on it"),
      talk("t3", "u2", { isMeta: true, fold: { command: { source_uuid: "voice-src-1", commandMode: "prompt" }, note: "kept" } }),
      talk("t4", "t3", { blocks: [{ type: "text", text: "block prompt" }], fold: { command: { isMeta: true } } }),
      assistant("u5", "t4", "heard"),
    ],
  ],
  [
    "voice_talk_fold_keys_reach_the_entry",
    [
      user("u1", null, "go"),
      talk("t2", "u1", { fold: { command: {}, teamName: "crew" } }),
      talk("t3", "t2", { fold: { command: {}, uuid: "from-fold", timestamp: "2026-01-02T00:00:00.000Z" } }),
      assistant("u4", "t3", "ok"),
    ],
  ],
  // Key order: the rewritten attachment is `{...command, type, prompt,
  // origin}`, and two copies of one queued command compare as
  // `JSON.stringify` prints them (different: "mixed", the removal no longer
  // counts; equal: only the last copy is delivered).
  [
    "voice_fold_copy_differs_by_key_order",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "said t3", source_uuid: "src-k", origin: VOICE }),
      talk("t3", "q2", { fold: { command: { source_uuid: "src-k" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-k" }),
    ],
  ],
  [
    "voice_fold_copy_matches_in_key_order",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "said t3", source_uuid: "src-m", origin: VOICE }),
      talk("t3", "q2", { fold: { command: { type: "x", prompt: "y", source_uuid: "src-m", origin: "z" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-m" }),
    ],
  ],
  [
    "queued_copies_compare_as_printed",
    [
      user("u1", null, "go"),
      '{"parentUuid":"u1","isSidechain":false,"uuid":"q2","timestamp":"2026-01-01T00:00:02.000Z","type":"attachment","attachment":{"type":"queued_command","prompt":"p","source_uuid":"src-n","n":1.0,"10":"x"}}',
      '{"parentUuid":"q2","isSidechain":false,"uuid":"q3","timestamp":"2026-01-01T00:00:03.000Z","type":"attachment","attachment":{"10":"x","type":"queued_command","prompt":"p","source_uuid":"src-n","n":1}}',
      assistant("u4", "q3", "ok"),
      absorbed({ commandUuid: "src-n" }),
    ],
  ],
  // (b) `zz`: a voice-call line left as a system entry still carries its
  // `fold.command` as a queued command when deliveries are counted, its
  // `delivery_id` first.
  [
    "voice_fold_command_shares_the_delivery",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "typed", source_uuid: "src-b" }),
      talk("t3", "q2", { content: ["not a string"], fold: { command: { source_uuid: "src-b" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-b" }),
    ],
  ],
  [
    "voice_fold_command_other_origin_shares_the_delivery",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "typed", source_uuid: "src-o" }),
      talk("t3", "q2", { origin: { kind: "human" }, fold: { command: { source_uuid: "src-o", delivery_id: "" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-o" }),
    ],
  ],
  [
    "voice_fold_needs_the_talk_subtype",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "typed", source_uuid: "src-t" }),
      system("t3", "q2", "voice_call", { origin: VOICE, fold: { command: { source_uuid: "src-t" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-t" }),
    ],
  ],
  [
    "voice_fold_delivery_id_comes_first",
    [
      user("u1", null, "go"),
      queued("q2", "u1", { prompt: "typed", source_uuid: "src-d" }),
      talk("t3", "q2", { content: ["not a string"], fold: { command: { delivery_id: "dlv-1", source_uuid: "src-d" } } }),
      assistant("u4", "t3", "ok"),
      absorbed({ commandUuid: "src-d" }),
    ],
  ],
  // (c) `NLe`: a `voice-call` origin keeps an `isMeta` entry visible.
  [
    "voice_call_origin_keeps_meta",
    [
      user("u1", null, "go"),
      user("u2", "u1", "meta voice", { isMeta: true, origin: VOICE }),
      user("u3", "u2", "meta human", { isMeta: true, origin: { kind: "human" } }),
      queued("q4", "u3", { prompt: "queued meta voice", isMeta: true, origin: VOICE }),
      queued("q5", "q4", { prompt: "queued meta human", isMeta: true, origin: { kind: "human" } }),
      assistant("u6", "q5", "ok"),
    ],
  ],
  // (d) 0.3.323 `eNe`: a non-message entry is also a child of its relinked
  // parent, so a queued command on the compaction's anchor (relinked to the
  // preserved tail, the leaf) trails the leaf and is delivered.
  ["compaction_queued_on_anchor_segment", queuedOnAnchor({ preservedSegment: { headUuid: "u3", anchorUuid: "s6", tailUuid: "u4" } }, "s6")],
  ["compaction_queued_on_anchor_messages", queuedOnAnchor({ preservedMessages: { uuids: ["u3", "u4"], anchorUuid: "s6" } }, "s6")],
  ["compaction_queued_on_boundary", queuedOnAnchor({ preservedSegment: { headUuid: "u3", anchorUuid: "b5", tailUuid: "u4" } }, "b5")],
  // (e) `WT`: `tool_result_meta` for the seven denial kinds, only with
  // exactly one tool_result and a string tool_use_id.
  [
    "tool_result_meta",
    denials([
      ...KINDS.map((kind) => [(t) => [denial(t)], { toolDenialKind: kind }]),
      [(t) => [denial(t)], { toolDenialKind: "denied" }],
      [(t) => [denial(t)], { toolDenialKind: "USER-REJECTED" }],
      [(t) => [denial(t)], { toolDenialKind: ["cancelled"] }],
      [(t) => [denial(t), denial(t)], { toolDenialKind: "user-rejected" }],
      [() => [{ type: "tool_result", tool_use_id: 5 }], { toolDenialKind: "cancelled" }],
      [() => [{ type: "tool_result" }], { toolDenialKind: "cancelled" }],
      [() => [denial("")], { toolDenialKind: "cancelled" }],
      [(t) => [{ type: "text", text: "why" }, denial(t), "odd", null], { toolDenialKind: "interrupted" }],
      [() => "a string content", { toolDenialKind: "interrupted" }],
      [(t) => [denial(t)], { toolDenialKind: "user-rejected", toolDenialUnanswered: "stream-closed", isCompactSummary: true }],
    ]),
  ],
  // (f) `Bp`: a preservedMessages uuid that isn't a string is in no entry,
  // so the boundary is skipped; with strings only it relinks.
  ["preserved_uuids_relink", preserving(["u3", "u4"])],
  ["preserved_uuid_not_a_string_skips_the_boundary", preserving(["u3", "u4", 5])],
  ["preserved_uuid_null_skips_the_boundary", preserving([null, "u3", "u4"])],
  // `Bp` compares parents with a missing `anchorUuid` as `undefined`: only
  // entries without a `parentUuid` match it, not the `null` roots.
  [
    "relink_without_anchor_segment",
    queuedOnAnchor({ preservedSegment: { headUuid: "u3", tailUuid: "u4" } }, "s6").concat([user("u8", "s6", "after"), assistant("u9", "u8", "after reply")]),
  ],
  [
    "relink_without_anchor_messages",
    preserving(["u3", "u4"]).map((e) => (e.uuid === "b5" ? { ...e, compactMetadata: { preservedMessages: { uuids: ["u3", "u4"] } } } : e)),
  ],
  [
    "relink_without_tail",
    queuedOnAnchor({ preservedSegment: { headUuid: "u3", anchorUuid: "s6" } }, "s6").concat([user("u8", "s6", "after"), assistant("u9", "u8", "after reply")]),
  ],
  // `AF`: the 0.3.322 and 0.3.327 interrupt texts are replies.
  ["system_stopped_is_a_reply", queuedThen(user("u4", "u3", SYSTEM_STOPPED))],
  ["agent_stopped_is_a_reply", queuedThen(user("u4", "u3", [{ type: "text", text: AGENT_STOPPED }]))],
];

for (const [name, entries] of CASES_327) {
  const id = vsid();
  const transcript = `${entries.map((e) => (typeof e === "string" ? e : JSON.stringify({ ...e, sessionId: id }))).join("\n")}\n`;
  writeFileSync(join(projects, `${id}.jsonl`), transcript);
  const results = {};
  for (const includeSystemMessages of [false, true]) {
    results[includeSystemMessages ? "withSystem" : "withoutSystem"] = JSON.stringify(
      await getSessionMessages(id, { includeSystemMessages }),
    );
  }
  cases.push({ name, sessionId: id, transcript, ...results });
}

// ---- 1d. getSessionMessages on 0.3.358 (R15a) ----
//
// Appended after 1c, with session ids of their own. `fE` (0.3.358; 0.3.352
// `lE`): every `tool_result_meta` field (`call_ended`, `remedy`,
// `file_refusal`, `write_kind`, `input_invalid`, `for_claude`,
// `denial_words`, `parts`, `rewritten_by_plugin`, `input_changed`, and
// 0.3.358's `hook_framing` on a hook's refusal) and the top-level ones
// (`artifact_link`, `names_plan_file`, 0.3.358's `api_error_params`,
// `resultEndsInWaitingNote`, `reportPointer`, `queueTranscriptOnly`,
// `spoken_line_uuids`, `noCommandRan`); `fk`'s task-notification origin
// fields; `R9e`'s queued-command fields and `bY`'s plugin note; `vY`'s
// quiet-turn closer; and `MG`'s unsettled auto-mode text.

let w = 0;
const wsid = () => `00000000-0000-4000-b000-${String(++w).padStart(12, "0")}`;
const hookReject = (extra) => ({ decision: "reject", reasonType: "hook", ...extra });
const one = (extra) => [(t) => [denial(t)], extra];
const two = (extra) => [(t) => [denial(t), denial(`${t}b`)], extra];
const resultWith = (t, content) => [{ type: "tool_result", tool_use_id: t, content }];
const LONG = "x".repeat(2000);
const UNSETTLED =
  "Permission for this action was not settled: auto mode flagged it, and a new message ended the turn. The action did not run, and the user did not decline it. In auto mode, a re-run is judged again.";
const assistantWith = (id, parent, content, extra) =>
  entry(id, parent, "assistant", { message: { id: `msg_${id}`, role: "assistant", content }, ...extra });

const CASES_358 = [
  [
    "meta_call_ended",
    denials([
      ...["not_started", "refused", "stopped_before_run", "stopped_during_run", "task_stopped", "target_unavailable", "end_unknown"].map((v) =>
        one({ toolCallEnded: v }),
      ),
      one({ toolCallEnded: "ended" }),
      one({ toolCallEnded: ["refused"] }),
      two({ toolCallEnded: "refused" }),
    ]),
  ],
  [
    "meta_hook_framing",
    denials([
      one({ permissionDecision: hookReject({ hookFraming: { lead: "A hook said no." } }) }),
      one({ permissionDecision: { decision: "reject", source: "hook", hookFraming: { lead: "" } } }),
      one({ permissionDecision: hookReject({ hookFraming: { lead: 7 } }) }),
      one({ permissionDecision: hookReject({ hookFraming: "A hook said no." }) }),
      one({ permissionDecision: hookReject({ hookFraming: null }) }),
      one({ permissionDecision: hookReject() }),
      one({ permissionDecision: { decision: "reject", reasonType: "rule", hookFraming: { lead: "not a hook" } } }),
      one({ permissionDecision: { decision: "allow", reasonType: "hook", hookFraming: { lead: "allowed" } } }),
      one({ toolDenialFromHost: true, permissionDecision: hookReject({ hookFraming: { lead: "host" } }) }),
      one({ toolDenialKind: "automode-blocked", permissionDecision: hookReject({ hookFraming: { lead: "auto" } }) }),
      two({ permissionDecision: hookReject({ hookFraming: { lead: "two results" } }) }),
      one({ toolDenialKind: "user-rejected", permissionDecision: hookReject({ hookFraming: { lead: "with kind" } }) }),
    ]),
  ],
  [
    "meta_remedy",
    denials([
      one({ toolResultRemedy: { kind: "allow_rule", tool: "Bash" } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "mcp__srv__do-thing_2" } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "x".repeat(128) } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "x".repeat(129) } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "Bash(ls)" } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "" } }),
      one({ toolResultRemedy: { kind: "allow_rule", tool: "Bash\n" } }),
      one({ toolResultRemedy: { kind: "allow_rule" } }),
      ...["timed_out", "rate_limited", "overloaded", "server_error", "connection_failed", "response_ended", "other"].map((f) =>
        one({ toolResultRemedy: { kind: "check_failed", check_failure: f, extra: 1 } }),
      ),
      one({ toolResultRemedy: { kind: "check_failed", check_failure: "nope" } }),
      one({ toolResultRemedy: { kind: "advice_to_claude" } }),
      one({ toolResultRemedy: { kind: "advice_to_claude", long_sleep: true } }),
      one({ toolResultRemedy: { kind: "advice_to_claude", long_sleep: "true" } }),
      ...["top_folder", "working_folder", "variable_target", "command_output", "unknown_target", "unread_command"].map((r) =>
        one({ toolResultRemedy: { kind: "removal_refused", removal_risk: r } }),
      ),
      one({ toolResultRemedy: { kind: "removal_refused", removal_risk: "home" } }),
      one({ toolResultRemedy: { kind: "other" } }),
      one({ toolResultRemedy: "allow_rule" }),
      one({ toolResultRemedy: null }),
      one({ toolResultRemedy: [{ kind: "advice_to_claude" }] }),
      two({ toolResultRemedy: { kind: "advice_to_claude" } }),
      one({ toolResultRemedy: { kind: "advice_to_claude" }, toolResultRewritten: true }),
    ]),
  ],
  [
    "meta_file_refusal",
    denials([
      ...["changed_since_read", "not_read", "text_not_found", "no_change", "part_too_large", "is_folder", "not_text", "no_worktree"].map((r) =>
        one({ toolResultFileRefusal: { reason: r, matches: 3, bytes: 4, suggestion: "s" } }),
      ),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: 2 } }),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: 1 } }),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: 2.5 } }),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: "2" } }),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: 9007199254740991 } }),
      one({ toolResultFileRefusal: { reason: "text_repeated", matches: 9007199254740992 } }),
      one({ toolResultFileRefusal: { reason: "text_repeated" } }),
      one({ toolResultFileRefusal: { reason: "too_large", bytes: 0 } }),
      one({ toolResultFileRefusal: { reason: "too_large", bytes: 123456 } }),
      one({ toolResultFileRefusal: { reason: "too_large", bytes: -1 } }),
      one({ toolResultFileRefusal: { reason: "too_large", bytes: 1.5 } }),
      one({ toolResultFileRefusal: { reason: "too_large", bytes: null } }),
      one({ toolResultFileRefusal: { reason: "file_not_found", suggestion: "a.txt" } }),
      one({ toolResultFileRefusal: { reason: "folder_not_found" } }),
      one({ toolResultFileRefusal: { reason: "path_not_found", suggestion: 5 } }),
      one({ toolResultFileRefusal: { reason: "gone" } }),
      one({ toolResultFileRefusal: "not_read" }),
      one({ toolResultFileRefusal: { reason: "not_read" }, toolResultRewritten: 1 }),
    ]),
  ],
  // Numbers as written, past what `JSON.stringify` writes.
  [
    "meta_file_refusal_number_spellings",
    [
      user("u1", null, "go"),
      toolUse("u2", "u1"),
      '{"parentUuid":"u2","isSidechain":false,"uuid":"u3","timestamp":"2026-01-01T00:00:03.000Z","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_u2","content":"no","is_error":true}]},"toolResultFileRefusal":{"reason":"text_repeated","matches":2.0}}',
      toolUse("u4", "u3"),
      '{"parentUuid":"u4","isSidechain":false,"uuid":"u5","timestamp":"2026-01-01T00:00:05.000Z","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_u4","content":"no","is_error":true}]},"toolResultFileRefusal":{"reason":"too_large","bytes":1e3},"toolResultParts":[{"kind":"note","length":4.0}]}',
      toolUse("u6", "u5"),
      '{"parentUuid":"u6","isSidechain":false,"uuid":"u7","timestamp":"2026-01-01T00:00:07.000Z","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_u6","content":"no","is_error":true}]},"toolResultFileRefusal":{"reason":"too_large","bytes":-0}}',
      assistant("u8", "u7", "done"),
    ],
  ],
  [
    "meta_write_kind_input_invalid",
    denials([
      one({ toolResultWriteKind: "create" }),
      one({ toolResultWriteKind: "update" }),
      one({ toolResultWriteKind: "delete" }),
      one({ toolResultWriteKind: "create", toolResultRewritten: true }),
      one({ toolInputInvalid: true }),
      one({ toolInputInvalid: "true" }),
      one({ toolInputInvalid: true, toolResultRewritten: true }),
      two({ toolInputInvalid: true, toolResultWriteKind: "create" }),
    ]),
  ],
  [
    "meta_for_claude",
    denials([
      one({ toolResultForClaude: ["Do this instead."] }),
      one({ toolResultForClaude: Array.from({ length: 16 }, (_, i) => `line ${i}`) }),
      one({ toolResultForClaude: Array.from({ length: 17 }, (_, i) => `line ${i}`) }),
      one({ toolResultForClaude: [] }),
      one({ toolResultForClaude: ["ok", ""] }),
      one({ toolResultForClaude: ["ok", 3] }),
      one({ toolResultForClaude: [LONG] }),
      one({ toolResultForClaude: [`${LONG}y`] }),
      one({ toolResultForClaude: [`${"x".repeat(1999)}\u00e9`] }),
      one({ toolResultForClaude: [`${"x".repeat(1999)}\ud83d\ude00`] }),
      one({ toolResultForClaude: "Do this." }),
      one({ toolResultForClaude: ["Do this."], toolResultRewritten: true }),
    ]),
  ],
  [
    "meta_denial_words",
    denials([
      one({ toolRefusal: { lead: "No.", advice: "Ask first.", only_names_call: true } }),
      one({ toolRefusal: { advice: "Ask first." } }),
      one({ toolRefusal: { only_names_call: true } }),
      one({ toolRefusal: { only_names_call: "true", lead: "" } }),
      one({ toolRefusal: { lead: "", advice: "" } }),
      one({ toolRefusal: { lead: 1, advice: ["x"] } }),
      one({ toolRefusal: "No." }),
      one({ toolRefusal: ["No."] }),
      one({ toolRefusal: { lead: "No." }, toolResultRewritten: true }),
    ]),
  ],
  [
    "meta_parts",
    denials([
      one({ toolResultParts: [{ kind: "wording", length: 5, extra: 1 }, { kind: "total_files", length: 0 }] }),
      ...["empty", "question", "answer", "response", "note", "report", "files", "hits", "counts", "past_end", "limit", "total_matches", "other"].map((k) =>
        one({ toolResultParts: [{ kind: k, length: 1 }] }),
      ),
      one({ toolResultParts: [{ kind: "nope", length: 1 }] }),
      one({ toolResultParts: [{ kind: "note", length: -1 }] }),
      one({ toolResultParts: [{ kind: "note", length: 1.5 }] }),
      one({ toolResultParts: [{ kind: "note", length: "1" }] }),
      one({ toolResultParts: [{ kind: "note" }] }),
      one({ toolResultParts: [{ kind: "note", length: 1e21 }] }),
      one({ toolResultParts: [{ kind: "note", length: 1 }, null] }),
      one({ toolResultParts: [{ kind: "note", length: 1 }, "note"] }),
      one({ toolResultParts: [] }),
      one({ toolResultParts: { kind: "note", length: 1 } }),
      one({ toolResultParts: [{ kind: "note", length: 1 }], remoteSourced: true }),
      one({ toolResultParts: [{ kind: "note", length: 1 }], remoteSourced: "true" }),
      one({ toolResultParts: [{ kind: "note", length: 1 }], toolResultRewritten: true }),
    ]),
  ],
  [
    "meta_rewritten_and_input_changed",
    denials([
      one({ toolResultRewritten: true }),
      one({ toolResultRewritten: "yes" }),
      one({ toolResultRewritten: 0 }),
      two({ toolResultRewritten: true }),
      [(t) => [denial(t), { type: "tool_result", tool_use_id: 5 }, denial(`${t}c`)], { toolResultRewritten: true }],
      [() => [{ type: "text", text: "no results" }], { toolResultRewritten: true }],
      one({ executedInput: { sources: ["mod"] } }),
      one({ executedInput: { sources: ["settings-hook", "permission-answer", "mod"] } }),
      one({ executedInput: { sources: ["mod", "user"] } }),
      one({ executedInput: { sources: [] } }),
      one({ executedInput: { sources: "mod" } }),
      one({ executedInput: ["mod"] }),
      one({ executedInput: null }),
      two({ executedInput: { sources: ["mod"] } }),
      one({ executedInput: { sources: ["mod"] }, toolResultRewritten: true, toolDenialKind: "cancelled", toolCallEnded: "refused" }),
    ]),
  ],
  [
    "meta_every_field",
    denials([
      one({
        toolDenialKind: "user-rejected",
        toolCallEnded: "refused",
        permissionDecision: hookReject({ hookFraming: { lead: "Hook lead." } }),
        toolResultRemedy: { kind: "allow_rule", tool: "Edit" },
        toolResultFileRefusal: { reason: "file_not_found", suggestion: "b.txt" },
        toolResultWriteKind: "update",
        toolInputInvalid: true,
        toolResultForClaude: ["Try b.txt."],
        toolRefusal: { lead: "No.", only_names_call: true },
        toolResultParts: [{ kind: "note", length: 3 }],
        executedInput: { sources: ["permission-answer"] },
      }),
    ]),
  ],
  [
    "artifact_link",
    denials([
      [(t) => resultWith(t, "Opened https://a.example/x for you"), { teleportedArtifactLink: { url: "https://a.example/x", opened: true } }],
      [(t) => resultWith(t, "See https://a.example/x"), { teleportedArtifactLink: { url: "https://a.example/x", opened: "yes" } }],
      [(t) => resultWith(t, "See elsewhere"), { teleportedArtifactLink: { url: "https://a.example/x" } }],
      [(t) => resultWith(t, "See https://a.example/x"), { teleportedArtifactLink: { url: 5 } }],
      [(t) => resultWith(t, "anything"), { teleportedArtifactLink: { url: "" } }],
      [(t) => resultWith(t, [{ type: "text", text: "https://a.example/x" }]), { teleportedArtifactLink: { url: "https://a.example/x" } }],
      [(t) => resultWith(t, "https://a.example/x"), { teleportedArtifactLink: { url: "https://a.example/x" }, toolResultRewritten: true }],
      [(t) => [...resultWith(t, "https://a.example/x"), ...resultWith(`${t}b`, "https://a.example/x")], { teleportedArtifactLink: { url: "https://a.example/x" } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: false, toolUseResult: { url: "https://b.example/y", opened: true } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: { url: "https://b.example/y", created_from_type: true } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: { url: "https://b.example/y", updated: false } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: { url: "https://b.example/y", updated: true, type: "doc" } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: { url: "https://b.example/y", updated: true, type: null } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: { url: "https://b.example/y" } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: "true", toolUseResult: { url: "https://b.example/y", opened: true }, teleportedArtifactLink: { url: "https://b.example/y" } }],
      [(t) => resultWith(t, "made https://b.example/y"), { toolResultScreened: true, toolUseResult: "https://b.example/y", teleportedArtifactLink: { url: "https://b.example/y" } }],
    ]).concat([
      user("u90", "u34", "https://c.example/z", { teleportedArtifactLink: { url: "https://c.example/z" } }),
      assistant("u91", "u90", "ok"),
    ]),
  ],
  [
    "top_level_fields",
    [
      user("u1", null, "go", { resultEndsInWaitingNote: true, reportPointer: { path: "/r.md" }, queueTranscriptOnly: true, spokenOnCall: { lineUuids: ["a", "", 3, "b"] } }),
      assistantWith("u2", "u1", [{ type: "text", text: "plan" }], { namesPlanFile: "in_project" }),
      assistantWith("u3", "u2", [{ type: "text", text: "plan" }], { namesPlanFile: "in_default_directory", apiErrorParams: { context_full: "fully_compacted" } }),
      assistantWith("u4", "u3", [{ type: "text", text: "a" }, { type: "text", text: "b" }], { namesPlanFile: "in_project", apiErrorParams: { context_full: "partly" } }),
      assistantWith("u5", "u4", [{ type: "text", text: "plan" }], { namesPlanFile: "elsewhere", apiErrorParams: "fully_compacted" }),
      user("u6", "u5", "plan", { namesPlanFile: "in_project", apiErrorParams: { context_full: "fully_compacted" }, resultEndsInWaitingNote: "true", reportPointer: null }),
      assistantWith("u7", "u6", "a string reply", { namesPlanFile: "in_project", apiErrorParams: [{ context_full: "fully_compacted" }] }),
      user("u8", "u7", "said", { spokenOnCall: { lineUuids: [] }, queueTranscriptOnly: 1 }),
      user("u9", "u8", "said", { spokenOnCall: ["a"], isCompletedLocalCommand: true, noCommandRan: true }),
      user("u10", "u9", "said", { spokenOnCall: { lineUuids: "a" }, noCommandRan: true }),
      assistantWith("u11", "u10", [{ type: "text", text: "done" }], { apiErrorParams: { context_full: "fully_compacted", extra: 1 } }),
    ],
  ],
  [
    "origin_task_notification_fields",
    [
      user("u1", null, "go"),
      user("u2", "u1", "note 1", {
        origin: tn({ subkind: "s", fireReason: null, sentBySession: true, producer: "p", runId: "r1", failure: { message: "m", details: "d" }, taskKind: "mcp-task", mcpTask: { description: "desc", reason: "why" }, turnLimit: { turns: 3, note: "n" }, noReportNote: "nr", extra: 1 }),
      }),
      user("u3", "u2", "note 2", { origin: tn({ sentBySession: "true", failure: { message: "m" }, mcpTask: { description: 1, reason: "why" }, turnLimit: { turns: 1.5, note: "n" }, noReportNote: 4 }) }),
      user("u4", "u3", "note 3", { origin: tn({ failure: { message: "m", details: 2 }, mcpTask: { description: "d", reason: 2 }, turnLimit: { turns: 2, note: 5 } }) }),
      user("u5", "u4", "note 4", { origin: tn({ failure: "m", mcpTask: "d", turnLimit: { turns: "2", note: "n" } }) }),
      user("u6", "u5", "note 5", { origin: tn({ mcpTask: ["d"], turnLimit: { note: "n" }, failure: null, mcpTask2: { description: "x" } }) }),
      user("u7", "u6", "note 6", { origin: tn({ turnLimit: { turns: -4, note: "" }, sentBySession: false }) }),
      user("u8", "u7", "note 7", { origin: { kind: "human", sentBySession: true, failure: { message: "m", details: "d" } } }),
      assistant("u9", "u8", "ok"),
    ],
  ],
  [
    "queued_plugin_and_waiting_note",
    (() => {
      // Each queued command is answered, so each is delivered.
      const attachments = [
        { prompt: "from a plugin", origin: { kind: "plugin", name: "my-plugin@market" } },
        { prompt: "as the user", origin: { kind: "plugin", name: "p", asUser: true } },
        { prompt: "odd name", origin: { kind: "plugin", name: "has space" } },
        { prompt: "long name", origin: { kind: "plugin", name: "x".repeat(41) } },
        { prompt: "no name", origin: { kind: "plugin" } },
        { prompt: [{ type: "text", text: "blocks" }], origin: { kind: "plugin", name: "p" } },
        { prompt: "asUser string", origin: { kind: "plugin", name: "p", asUser: "true" } },
        { prompt: "waiting", resultEndsInWaitingNote: true, reportPointer: "r.md" },
        { prompt: "pointer null", resultEndsInWaitingNote: 1, reportPointer: null },
        { prompt: "kind not a string", origin: { kind: 5, name: "p" } },
        { prompt: "40 chars", origin: { kind: "plugin", name: `${"a".repeat(36)}.@:-` } },
        { prompt: "", origin: { kind: "plugin", name: "p" } },
        { prompt: "pointer object", reportPointer: { path: "/r.md", line: 2 }, origin: tn({ runId: "r9" }) },
      ];
      const out = [user("u1", null, "go"), assistant("u2", "u1", "on it")];
      let prev = "u2";
      let k = 3;
      for (const a of attachments) {
        const q = `u${k++}`;
        const r = `u${k++}`;
        out.push(queued(q, prev, a), assistant(r, q, `answered ${q}`));
        prev = r;
      }
      return out;
    })(),
  ],
  [
    "quiet_turn_closer",
    [
      user("u1", null, "go"),
      assistantWith("u2", "u1", [{ type: "text", text: "No response requested." }], { closesQuietTurn: true }),
      user("u3", "u2", "again"),
      assistantWith("u4", "u3", [{ type: "text", text: "" }], { closesQuietTurn: true }),
      user("u5", "u4", "again"),
      assistantWith("u6", "u5", [{ type: "text", text: "No response requested. " }], { closesQuietTurn: true }),
      user("u7", "u6", "again"),
      assistantWith("u8", "u7", [{ type: "text", text: "No response requested." }], { closesQuietTurn: "true" }),
      user("u9", "u8", "again"),
      assistantWith("u10", "u9", "No response requested.", { closesQuietTurn: true }),
      user("u11", "u10", "again"),
      assistantWith("u12", "u11", [{ type: "text", text: "" }, { type: "text", text: "" }], { closesQuietTurn: true }),
      user("u13", "u12", "again"),
      assistantWith("u14", "u13", [{ type: "thinking", thinking: "" }], { closesQuietTurn: true }),
      user("u15", "u14", "again"),
      assistantWith("u16", "u15", [{ type: "text", text: 0 }], { closesQuietTurn: true }),
      user("u17", "u16", "again"),
      user("u18", "u17", [{ type: "text", text: "No response requested." }], { closesQuietTurn: true }),
      assistantWith("u19", "u18", [{ type: "text", text: "done" }]),
    ],
  ],
  // `MG`: the unsettled auto-mode text is a reply.
  ["unsettled_auto_mode_is_a_reply", queuedThen(user("u4", "u3", UNSETTLED))],
  ["unsettled_auto_mode_tool_result_is_a_reply", queuedThen(user("u4", "u3", [{ type: "tool_result", tool_use_id: "toolu_x", content: `${UNSETTLED} More.`, is_error: true }]))],
];

// ---- 1e. which end of the chain wins, and what a compaction cuts off (0.3.358) ----
//
// `od` ranks the chain's ends by an adjusted position: a tool result whose
// parent is older than the newest prompt or reply takes its parent's rank, and
// so do the attachment, duration and harness rows under it (GF151). `Gc` hangs
// a result that was running when a compaction happened on the row before it
// (GF153). `GG` keeps the parallel-call repair inside one compaction (GF156).
// The ids say nothing about time here, so each row carries its second.

const at = (sec, e) => ({ ...e, timestamp: `2026-01-01T00:01:${String(sec).padStart(2, "0")}.000Z` });
const prompt = (sec, id, parent, extra) => at(sec, user(id, parent, id, extra));
const reply = (sec, id, parent, msg, extra) =>
  at(sec, entry(id, parent, "assistant", { message: { id: msg ?? `msg_${id}`, role: "assistant", content: [{ type: "text", text: id }] }, ...extra }));
const callRow = (sec, id, parent, tool, msg, extra) =>
  at(sec, entry(id, parent, "assistant", { message: { id: msg ?? `msg_${id}`, role: "assistant", content: [{ type: "tool_use", id: tool, name: "Bash", input: {} }] }, ...extra }));
const toolResult = (sec, id, parent, tool, extra) => at(sec, user(id, parent, [{ type: "tool_result", tool_use_id: tool, content: "ok" }], extra));
const systemRow = (sec, id, parent, subtype, extra) => at(sec, entry(id, parent, "system", { subtype, content: id, ...extra }));
const compaction = (sec, id, meta) => systemRow(sec, id, null, "compact_boundary", { compactMetadata: { trigger: "auto", ...meta } });
const summary = (sec, id, parent) => prompt(sec, id, parent, { isCompactSummary: true });

/** A tool call on one branch (`b`), then a second branch (`c`, `d`), then `late`. */
const rewound = (...late) => [
  prompt(0, "q", null),
  reply(1, "r", "q"),
  prompt(2, "a", "r"),
  callRow(3, "b", "a", "t1"),
  prompt(4, "c", "r"),
  reply(5, "d", "c"),
  ...late,
];
const lateResult = toolResult(6, "e", "b", "t1");
/** A call cut off by a compaction, whose result lands after the summary. */
const cutOff = (meta, resultSec, ...rest) => [
  prompt(1, "a", null),
  callRow(2, "b", "a", "t1"),
  compaction(4, "B", meta),
  summary(4, "s", "B"),
  ...rest,
  toolResult(resultSec, "e", "b", "t1", { sourceToolAssistantUUID: "b" }),
];

const CASES_CHAIN = [
  ["late_result_on_an_abandoned_branch", rewound(lateResult)],
  ["late_result_then_turn_duration", rewound(lateResult, systemRow(7, "z", "e", "turn_duration"))],
  ["late_result_then_subagent_file_changes", rewound(lateResult, systemRow(7, "z", "e", "subagent_file_changes"))],
  ["late_result_then_another_system_row", rewound(lateResult, systemRow(7, "z", "e", "informational"))],
  ["late_result_then_attachments", rewound(lateResult, at(7, entry("x", "e", "attachment", { attachment: { type: "todo" } })), at(8, entry("y", "x", "attachment", { attachment: { type: "todo" } })))],
  ["late_result_then_harness_row", rewound(lateResult, prompt(7, "h", "e", { rowSource: "harness" }))],
  ["late_result_then_harness_row_with_prompt_source", rewound(lateResult, prompt(7, "h", "e", { rowSource: "harness", promptSource: null }))],
  ["late_result_then_reply", rewound(lateResult, reply(7, "g", "e"))],
  ["late_result_dated_like_its_branch", rewound(toolResult(3, "e", "b", "t1"))],
  // A duration row under an old text reply isn't late: it still wins.
  [
    "turn_duration_under_an_old_reply",
    [prompt(0, "q", null), reply(1, "r", "q"), prompt(2, "a", "r"), reply(3, "b", "a"), prompt(4, "c", "r"), reply(5, "d", "c"), systemRow(6, "z", "b", "turn_duration")],
  ],
  // Without a prompt, only a reply the model made moves the mark, ...
  ["late_result_after_an_unmarked_reply", [prompt(0, "q", null), callRow(1, "b", "q", "t1"), reply(2, "d", "q"), toolResult(3, "e", "b", "t1")]],
  ["late_result_after_a_model_reply", [prompt(0, "q", null), callRow(1, "b", "q", "t1"), reply(2, "d", "q", undefined, { madeBy: "model" }), toolResult(3, "e", "b", "t1")]],
  // ... and only its first block: the results of one message's parallel calls aren't late.
  [
    "parallel_calls_of_one_message_are_not_late",
    [
      prompt(0, "q", null),
      callRow(1, "b1", "q", "t1", "M", { madeBy: "model" }),
      callRow(2, "b2", "b1", "t2", "M", { madeBy: "model" }),
      toolResult(3, "e2", "b2", "t2"),
      toolResult(4, "e1", "b1", "t1"),
    ],
  ],
  // A meta prompt moves the mark only when it is a wakeup's; a sidechain or teammate one never does.
  ["late_result_after_a_meta_prompt", [prompt(0, "q", null), callRow(1, "b", "q", "t1"), prompt(2, "c", "q", { isMeta: true }), toolResult(3, "e", "b", "t1")]],
  ["late_result_after_a_wakeup_prompt", [prompt(0, "q", null), callRow(1, "b", "q", "t1"), prompt(2, "c", "q", { isMeta: true, wakeupText: "w" }), reply(3, "d", "c"), toolResult(4, "e", "b", "t1")]],
  ["late_result_after_a_sidechain_prompt", [prompt(0, "q", null), callRow(1, "b", "q", "t1"), prompt(2, "c", "q", { isSidechain: true }), reply(2, "d", "q"), toolResult(3, "e", "b", "t1")]],
  // A row written twice counts as late only at its last copy.
  ["late_result_written_twice", rewound(lateResult, reply(7, "g", "d"), toolResult(8, "e", "b", "t1"))],
  // No main-chain end reaches a message (two cycles): the fallback ranks its candidates the same way.
  [
    "late_result_in_the_roots_fallback",
    [
      callRow(1, "b", "e", "t1"),
      prompt(2, "c", "d"),
      reply(3, "d", "c"),
      toolResult(4, "e", "b", "t1"),
      systemRow(5, "x", "e", "informational", { isSidechain: true }),
      systemRow(6, "y", "d", "informational", { isSidechain: true }),
    ],
  ],
  // `Gc`.
  ["late_result_after_a_compaction", [...cutOff({}, 3), reply(6, "f", "e")]],
  ["late_result_after_a_compaction_at_its_time", [...cutOff({}, 4), reply(6, "f", "e")]],
  ["result_dated_after_the_compaction", [...cutOff({}, 5), reply(6, "f", "e")]],
  ["late_result_after_a_compaction_with_no_source", [...cutOff({}, 3).slice(0, -1), toolResult(3, "e", "b", "t1"), reply(6, "f", "e")]],
  ["late_result_after_empty_preserved_messages", [...cutOff({ preservedMessages: { anchorUuid: "s", uuids: [] } }, 3), reply(6, "f", "e")]],
  ["late_result_after_preserved_messages", [...cutOff({ preservedMessages: { anchorUuid: "s", uuids: ["a"] } }, 3), reply(6, "f", "e")]],
  ["late_result_after_preserved_segment", [...cutOff({ preservedSegment: { headUuid: "a", anchorUuid: "s", tailUuid: "a" } }, 3), reply(6, "f", "e")]],
  // Moved onto the row before it, a result is where the chat goes on: it isn't late.
  ["moved_result_is_not_late", cutOff({}, 3, prompt(5, "c", "s"), reply(6, "d", "c"), prompt(7, "c2", "s"))],
  [
    "two_late_results_after_a_compaction",
    [
      prompt(1, "a", null),
      callRow(2, "b1", "a", "t1", "M"),
      callRow(2, "b2", "b1", "t2", "M"),
      compaction(5, "B"),
      summary(5, "s", "B"),
      toolResult(3, "e1", "b1", "t1", { sourceToolAssistantUUID: "b1" }),
      toolResult(4, "e2", "b2", "t2", { sourceToolAssistantUUID: "b2" }),
      reply(6, "f", "e2"),
    ],
  ],
  // `GG`.
  ["message_id_reused_across_a_compaction", [prompt(1, "a", null), reply(2, "b", "a", "M"), compaction(4, "B"), summary(5, "s", "B"), reply(6, "f", "s", "M")]],
  [
    "message_id_reused_across_preserved_messages",
    [prompt(1, "a", null), reply(2, "b", "a", "M"), compaction(4, "B", { preservedMessages: { anchorUuid: "s", uuids: ["a"] } }), summary(5, "s", "B"), reply(6, "f", "a", "M")],
  ],
  // A result before the compaction whose tool id a later, unanswered call uses.
  [
    "tool_id_reused_across_a_compaction",
    [prompt(1, "a", null), toolResult(2, "e", "a", "t1"), compaction(4, "B"), summary(5, "s", "B"), callRow(6, "f", "s", "t1")],
  ],
  // A call before the compaction no longer makes a later one's owner unclear.
  [
    "tool_id_reused_by_a_parallel_call",
    [
      prompt(1, "a", null),
      callRow(2, "b", "a", "t1"),
      compaction(4, "B"),
      summary(5, "s", "B"),
      callRow(6, "f", "s", "t1", "M"),
      callRow(7, "g", "f", "t2", "M"),
      at(8, entry("x", "g", "attachment", { attachment: { type: "todo" } })),
      toolResult(9, "e1", "x", "t1"),
      toolResult(10, "e2", "g", "t2"),
      reply(11, "h", "e2"),
    ],
  ],
  // An empty message id groups nothing.
  ["empty_message_ids_are_not_a_group", [prompt(1, "a", null), reply(2, "b", "a", ""), prompt(3, "c", "a"), reply(4, "d", "c", "")]],
];

for (const [name, entries] of [...CASES_358, ...CASES_CHAIN]) {
  const id = wsid();
  const transcript = `${entries.map((e) => (typeof e === "string" ? e : JSON.stringify({ ...e, sessionId: id }))).join("\n")}\n`;
  writeFileSync(join(projects, `${id}.jsonl`), transcript);
  const results = {};
  for (const includeSystemMessages of [false, true]) {
    results[includeSystemMessages ? "withSystem" : "withoutSystem"] = JSON.stringify(
      await getSessionMessages(id, { includeSystemMessages }),
    );
  }
  cases.push({ name, sessionId: id, transcript, ...results });
}

// ---- 2. the git stub check ----

/** `PD` and the fs / path names it imports, found by shape. */
function liftGitStub() {
  const fn = /function ([\w$]+)\(e,t\)\{if\(process\.platform!=="darwin"\|\|Boolean\(t\.DEVELOPER_DIR\)\)return!1;/.exec(bundle);
  if (!fn) throw new Error(`the git-stub check moved in sdk.mjs ${sdkVersion}: re-derive the extraction`);
  let depth = 0;
  let end = -1;
  for (let i = bundle.indexOf("{", fn.index); i < bundle.length; i++) {
    if (bundle[i] === "{") depth++;
    else if (bundle[i] === "}" && --depth === 0) {
      end = i + 1;
      break;
    }
  }
  const src = bundle.slice(fn.index, end);
  if (end < 0 || src.length > 1000 || !src.includes('"/var/db/xcode_select_link"')) {
    throw new Error(`the git-stub slice is wrong in sdk.mjs ${sdkVersion}: re-derive the extraction`);
  }
  // The module imports just before it bind the six helpers it calls.
  const head = bundle.slice(Math.max(0, fn.index - 1000), fn.index);
  const alias = (exported, module) => {
    const imports = [...head.matchAll(new RegExp(`import\\{([^}]*)\\}from"${module}"`, "g"))];
    for (const m of imports.reverse()) {
      const hit = new RegExp(`(?:^|,)${exported} as ([\\w$]+)(?:,|$)`).exec(m[1]);
      if (hit && src.includes(`${hit[1]}(`)) return hit[1];
    }
    throw new Error(`${module}.${exported} isn't imported before the git-stub check in sdk.mjs ${sdkVersion}`);
  };
  const names = [
    alias("existsSync", "fs"),
    alias("lstatSync", "fs"),
    alias("readdirSync", "fs"),
    alias("statSync", "fs"),
    alias("isAbsolute", "path"),
    alias("join", "path"),
  ];
  return (fake) =>
    new Function("process", ...names, `${src}\nreturn ${fn[1]};`)(
      { platform: fake.platform },
      (p) => fake.exists.includes(p),
      (p, o) => probe(fake.lstat?.[p], o),
      (p) => {
        if (p !== "/Applications" || fake.apps === "error") throw Object.assign(new Error("EACCES"), { code: "EACCES" });
        return fake.apps;
      },
      (p, o) => probe(fake.stat?.[p], o),
      nodePath.posix.isAbsolute,
      nodePath.posix.join,
    );
}
/** A staged stat: "present", "error" (throws), else missing. */
function probe(state, options) {
  if (options?.throwIfNoEntry !== false) throw new Error("the check always passes throwIfNoEntry: false");
  if (state === "present") return { isFile: () => false };
  if (state === "error") throw Object.assign(new Error("EACCES"), { code: "EACCES" });
  return undefined;
}

const gitStub = liftGitStub();
const CLT = "/Library/Developer/CommandLineTools";
const LINK = "/var/db/xcode_select_link";
const bare = { platform: "darwin", env: { PATH: "/usr/bin:/bin:/usr/sbin:/sbin" }, exists: ["/usr/bin/git"], apps: ["Safari.app"] };
const PROBES = [
  ["stub", bare],
  ["linux", { ...bare, platform: "linux" }],
  ["win32", { ...bare, platform: "win32" }],
  ["developer_dir", { ...bare, env: { ...bare.env, DEVELOPER_DIR: "/Applications/Xcode.app/Contents/Developer" } }],
  ["developer_dir_empty", { ...bare, env: { ...bare.env, DEVELOPER_DIR: "" } }],
  ["command_line_tools", { ...bare, stat: { [CLT]: "present" } }],
  ["command_line_tools_unreadable", { ...bare, stat: { [CLT]: "error" } }],
  ["xcode_select_link", { ...bare, lstat: { [LINK]: "present" } }],
  ["xcode_select_link_unreadable", { ...bare, lstat: { [LINK]: "error" } }],
  ["xcode_app", { ...bare, apps: ["Safari.app", "Xcode.app"] }],
  ["xcode_beta_app", { ...bare, apps: ["Xcode-beta.app"] }],
  ["xcode_lowercase", { ...bare, apps: ["xcode.APP"] }],
  ["xcode_no_suffix", { ...bare, apps: ["Xcode"] }],
  ["xcode_not_first", { ...bare, apps: ["MyXcode.app"] }],
  ["xcode_app_bak", { ...bare, apps: ["Xcode.app.bak"] }],
  ["xcode_newline", { ...bare, apps: ["Xcode\n.app"] }],
  ["xcode_line_separator", { ...bare, apps: ["Xcode\u2028.app"] }],
  ["xcode_tab", { ...bare, apps: ["Xcode\t.app"] }],
  ["xcode_non_ascii_fold", { ...bare, apps: ["\u212Acode.app", "Xcod\u00E9.app"] }],
  ["applications_unreadable", { ...bare, apps: "error" }],
  ["applications_empty", { ...bare, apps: [] }],
  ["homebrew_git_first", { ...bare, env: { PATH: "/opt/homebrew/bin:/usr/bin" }, exists: ["/opt/homebrew/bin/git", "/usr/bin/git"] }],
  ["homebrew_dir_without_git", { ...bare, env: { PATH: "/opt/homebrew/bin:/usr/bin" } }],
  ["no_git_anywhere", { ...bare, exists: [] }],
  ["no_path", { ...bare, env: {} }],
  ["empty_path", { ...bare, env: { PATH: "" } }],
  ["relative_entries_skipped", { ...bare, env: { PATH: "bin:.:/usr/bin" }, exists: ["bin/git", "git", "/usr/bin/git"] }],
  ["trailing_slash", { ...bare, env: { PATH: "/usr/bin/" } }],
  ["double_slash", { ...bare, env: { PATH: "/usr//bin" } }],
  ["dot_dot", { ...bare, env: { PATH: "/usr/local/../bin" } }],
  ["dot_segment", { ...bare, env: { PATH: "/usr/./bin" } }],
  ["root_git", { ...bare, env: { PATH: "/:/usr/bin" }, exists: ["/git", "/usr/bin/git"] }],
  ["other_git", { ...bare, env: { PATH: "/usr/local/bin" }, exists: ["/usr/local/bin/git"] }],
];
const gitStubResults = PROBES.map(([name, fake]) => ({ name, ...fake, stub: gitStub(fake)("git", fake.env) }));

writeFileSync(
  process.env.SESSION_MESSAGES_GOLDEN_CHILD,
  JSON.stringify({ sdkVersion, cases, gitStub: gitStubResults, files }),
);
