// Synthetic Claude Code transcripts for the perf world (rust/scripts/perf,
// TODO F01). Deterministic: the same arguments write the same bytes and the
// same mtimes. Nothing is read; only --out is written.
//
// usage: node gen-transcripts.mjs --out <dir> --cwd <project path>
//          [--seed perf-1] [--scale 1] [--branch main]
//
// The world mirrors the 23 Nov 2026 benchmark's real data: 35 top-level
// transcripts, about 245 MB, one of 107 MB, and a median of 1.7 MB over the
// 32 that the session list shows. The other 3 are what a real projects dir
// also holds and the list drops: an old `agent-<id>.jsonl` subagent file, a
// session whose first line is a sidechain warm-up, and a session that only
// ever wrote a file-history snapshot.
//
// Line shapes follow what Claude Code writes and what the transcript code
// parses (crates/claudius-core/src/transcript.rs, sessions_list.rs,
// session_search.rs, cost_aggregate.rs):
// - every chain entry (user / assistant / system / attachment / progress)
//   carries uuid + parentUuid; assistant turns write one line per content
//   block (thinking, text, tool_use) sharing message.id and requestId, with
//   parallel tool_use siblings and their tool_results spliced the SDK's way;
// - tool results carry `toolUseResult` (the SDK's duplicate of the output,
//   Edit's `originalFile` included), so lines are much bigger than what the
//   transcript routes return;
// - "new" format files (CC 2.1.3xx) also hold api-request / -blob / -shape
//   lines (which the session search skips), attachments, queue operations,
//   last-prompt / custom-title / agent-name / mode / atis-latch metadata, and
//   compact boundaries with preservedSegment + preservedMessages relinks;
// - "old" format files (CC 2.0.x) hold progress lines and in-file sidechains
//   (`isSidechain: true` subagent runs under a Task tool call);
// - compact boundaries cut the big files, so a full load returns only the
//   chain after the last one (the 107 MB file returns about 1.4 MB), while
//   the 15.5 MB file has no boundary and one long chain;
// - 17 files contain the bench's search word in a plain line (a hit), and
//   every new-format session also has it inside api-request lines, which the
//   search must skip.
//
// The world summary (sizes, lines, entries per kind) is printed as JSON.

import fs from "node:fs";
import path from "node:path";

// ---------- arguments ----------

function parseArgs(argv) {
  const out = { seed: "perf-1", scale: 1, branch: "main" };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const val = () => {
      const v = argv[++i];
      if (v === undefined) throw new Error(`${a} needs a value`);
      return v;
    };
    if (a === "--out") out.out = val();
    else if (a === "--cwd") out.cwd = val();
    else if (a === "--seed") out.seed = val();
    else if (a === "--scale") out.scale = Number(val());
    else if (a === "--branch") out.branch = val();
    else if (a === "-h" || a === "--help") {
      console.log("usage: node gen-transcripts.mjs --out <dir> --cwd <project path> [--seed perf-1] [--scale 1] [--branch main]");
      process.exit(0);
    } else throw new Error(`unknown argument: ${a}`);
  }
  if (!out.out || !out.cwd) throw new Error("--out and --cwd are required");
  if (!(out.scale > 0 && out.scale <= 4)) throw new Error("--scale must be in (0, 4]");
  return out;
}

// ---------- deterministic randomness ----------

function hash32(s) {
  let h = 2166136261 >>> 0;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619) >>> 0;
  }
  return h;
}

function sfc32(a, b, c, d) {
  return () => {
    a |= 0; b |= 0; c |= 0; d |= 0;
    const t = (((a + b) | 0) + d) | 0;
    d = (d + 1) | 0;
    a = b ^ (b >>> 9);
    b = (c + (c << 3)) | 0;
    c = (c << 21) | (c >>> 11);
    c = (c + t) | 0;
    return (t >>> 0) / 4294967296;
  };
}

class Rng {
  constructor(seed, key) {
    const s = `${seed}/${key}`;
    this.next = sfc32(hash32(s + ":a"), hash32(s + ":b"), hash32(s + ":c"), hash32(s + ":d"));
    for (let i = 0; i < 20; i++) this.next();
  }
  float() { return this.next(); }
  int(lo, hi) { return lo + Math.floor(this.next() * (hi - lo + 1)); }
  chance(p) { return this.next() < p; }
  pick(xs) { return xs[Math.floor(this.next() * xs.length)]; }
  weighted(pairs) {
    let total = 0;
    for (const [, w] of pairs) total += w;
    let x = this.next() * total;
    for (const [v, w] of pairs) { x -= w; if (x < 0) return v; }
    return pairs[pairs.length - 1][0];
  }
  gauss() {
    const u = Math.max(this.next(), 1e-12);
    const v = this.next();
    return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
  }
  // A skewed size: `median` times e^(spread * N(0,1)), clamped.
  logn(median, spread, lo, hi) {
    const x = Math.round(median * Math.exp(spread * this.gauss()));
    return Math.min(hi, Math.max(lo, x));
  }
  hex(n) {
    let s = "";
    while (s.length < n) s += ((this.next() * 4294967296) >>> 0).toString(16).padStart(8, "0");
    return s.slice(0, n);
  }
  b62(n) {
    const A = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let s = "";
    for (let i = 0; i < n; i++) s += A[Math.floor(this.next() * 62)];
    return s;
  }
  b64(n) {
    const A = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const parts = [];
    for (let i = 0; i < n; i += 4) {
      const x = (this.next() * 16777216) >>> 0;
      parts.push(A[x & 63] + A[(x >> 6) & 63] + A[(x >> 12) & 63] + A[(x >> 18) & 63]);
    }
    return parts.join("").slice(0, n);
  }
  uuid() {
    const h = this.hex(32);
    const v = "89ab"[Math.floor(this.next() * 4)];
    return `${h.slice(0, 8)}-${h.slice(8, 12)}-4${h.slice(13, 16)}-${v}${h.slice(17, 20)}-${h.slice(20, 32)}`;
  }
}

// ---------- vocabulary ----------

const WORDS = (
  "the a an and or but so if then when while because after before since until this that these those it its " +
  "we you they our your their is are was were be been being has have had do does did will would should could can " +
  "may might must not no yes all any each every some many more most less few other same new old first last next " +
  "now still just also only even again already here there where why how what which who " +
  "session transcript workspace message chain leaf parent entry line file folder path project repo branch commit " +
  "diff patch hunk test tests suite case fixture golden parity port route handler request response status header " +
  "body query param cursor page limit offset cache index store table column row schema migration database sqlite " +
  "server client browser window panel sidebar composer toast modal dialog button input field label icon theme " +
  "render paint layout scroll viewport frame tick timer clock interval timeout retry backoff queue worker thread " +
  "process signal pipe socket stream event listener callback promise future task job scheduler runner hook plugin " +
  "agent tool permission prompt model token usage cost price budget memory heap allocator buffer chunk byte bytes " +
  "string number boolean array object map set key value field type struct enum trait impl module crate package " +
  "build compile link lint format check gate release debug profile benchmark latency throughput median percentile " +
  "error warning panic crash failure bug fix regression flake mutant survivor coverage assertion snapshot " +
  "read write open close create delete rename move copy parse serialize decode encode escape trim split join " +
  "sort filter reduce collect count find match search scan walk resolve splice relink compact boundary sidechain " +
  "summary title preview editor markdown code block fence heading list table link image attachment " +
  "small large huge tiny slow fast faster slower cold warm hot idle busy stale fresh empty full partial " +
  "correct wrong exact same different equal stable unstable flaky deterministic seeded random synthetic real " +
  "local remote native desktop terminal shell command script binary bundle universal arm64 x64"
).split(" ");

const IDENTS = [
  "session", "transcript", "workspace", "message", "cursor", "chain", "leaf", "entry", "snapshot", "cache",
  "row", "query", "result", "status", "branch", "token", "model", "usage", "cost", "limit", "offset", "page",
  "draft", "composer", "panel", "toast", "router", "handler", "stream", "event", "buffer", "decoder", "parser",
  "store", "registry", "plugin", "agent", "tool", "permission", "prompt", "title", "summary", "timestamp",
  "parent", "child", "sidechain", "boundary", "scheduler", "runner", "account", "profile", "theme", "preview",
];
const TYPES = [
  "Session", "Transcript", "Workspace", "Message", "Entry", "Chain", "Snapshot", "Row", "Query", "Status",
  "Usage", "Cost", "Page", "Draft", "Panel", "Event", "Buffer", "Store", "Agent", "Tool", "Prompt", "Summary",
  "Options", "Config", "Limits", "Hit", "Match", "Report", "Clock", "Profile",
];
const TS_FILES = [
  "lib/server/session.ts", "lib/server/sessions-store.ts", "lib/server/cost-aggregate.ts",
  "lib/server/scheduler.ts", "lib/server/session-manager.ts", "lib/client/use-session.ts",
  "lib/client/use-transcript.ts", "lib/shared/types.ts", "app/api/sessions/search/route.ts",
  "app/api/sessions/[id]/transcript/route.ts", "app/api/cost/overview/route.ts",
  "components/chat/MessageList.tsx", "components/chat/Composer.tsx", "components/sessions/SessionList.tsx",
  "components/status/StatusRow.tsx", "tests/e2e/sessions.spec.ts",
];
const RS_FILES = [
  "rust/crates/claudius-core/src/transcript.rs", "rust/crates/claudius-core/src/session_search.rs",
  "rust/crates/claudius-core/src/sessions_list.rs", "rust/crates/claudius-core/src/sessions_store.rs",
  "rust/crates/claudius-core/src/cost_aggregate.rs", "rust/crates/claudius-server/src/sessions.rs",
  "rust/crates/claudius-server/src/session_transcript.rs", "rust/crates/claudius-agent/src/transport.rs",
  "rust/app/crates/claudius-prompts/src/lib.rs", "rust/crates/claudius-core/tests/transcript_golden.rs",
];
const MD_FILES = ["rust/TODO.md", "rust/PORT_PLAN.md", "README.md", "CLAUDE.md"];
const MODELS = ["claude-opus-4-5-20251101", "claude-sonnet-4-5-20250929", "claude-haiku-4-5-20251001"];
// Sprinkled into prose: the non-ASCII a real transcript holds (dashes,
// ellipses, arrows, quotes, accents, CJK, an astral emoji).
const UNICODE = [
  "\u2014", "\u2026", "\u2192", "\u201cquoted\u201d", "caf\u00e9", "na\u00efve", "\u00d7", "\u2264",
  "\u65e5\u672c\u8a9e", "\ud83d\ude80", "\u2713", "\u00b5s",
];

// The search word the bench and the phase probe query. It appears only where
// a file is meant to hit (and in the skipped api-request lines).
const HIT_WORD = "useEffect";

// ---------- text ----------

class Text {
  constructor(r) { this.r = r; this.armed = false; this.placed = 0; }

  ident() { return this.r.pick(IDENTS); }
  camel() { const a = this.ident(); const b = this.ident(); return a + b[0].toUpperCase() + b.slice(1); }
  snake() { return `${this.ident()}_${this.ident()}`; }
  type() { return this.r.pick(TYPES); }

  words(n) {
    const r = this.r;
    const out = new Array(n);
    for (let i = 0; i < n; i++) {
      const x = r.float();
      if (x < 0.004) out[i] = r.pick(UNICODE);
      else if (x < 0.02) out[i] = "`" + this.camel() + "`";
      else if (x < 0.026) out[i] = "`" + r.pick(r.chance(0.5) ? TS_FILES : RS_FILES) + "`";
      else out[i] = WORDS[Math.floor(r.float() * WORDS.length)];
    }
    return out;
  }

  sentence(lo = 6, hi = 22) {
    const w = this.words(this.r.int(lo, hi));
    w[0] = w[0][0].toUpperCase() + w[0].slice(1);
    return w.join(" ") + this.r.pick([".", ".", ".", ".", "?", ":", "!"]);
  }

  // About `chars` characters of plain prose.
  prose(chars) {
    const parts = [];
    let n = 0;
    while (n < chars) {
      const s = this.sentence();
      parts.push(s);
      n += s.length + 1;
      if (this.r.chance(0.12)) { parts.push("\n\n"); n += 2; }
    }
    return parts.join(" ").replace(/ \n\n /g, "\n\n");
  }

  // A markdown answer: headings, bullets, a fenced block now and then.
  markdown(chars) {
    const parts = [];
    let n = 0;
    while (n < chars) {
      const x = this.r.float();
      let p;
      if (x < 0.12) p = `## ${this.sentence(2, 6).replace(/[.?:!]$/, "")}`;
      else if (x < 0.4) p = Array.from({ length: this.r.int(2, 6) }, () => `- ${this.sentence(4, 14)}`).join("\n");
      else if (x < 0.5) p = "```" + (this.r.chance(0.5) ? "ts" : "rust") + "\n" + this.code(this.r.int(3, 18), this.r.chance(0.5)) + "\n```";
      else if (x < 0.56) p = `| ${this.ident()} | ${this.ident()} | ${this.ident()} |\n|---|---|---|\n` +
        Array.from({ length: this.r.int(2, 6) }, () => `| ${this.camel()} | ${this.r.int(1, 999)} ms | ${this.r.pick(["ok", "slower", "faster", "same"])} |`).join("\n");
      else p = this.prose(this.r.int(120, 600));
      parts.push(p);
      n += p.length + 2;
    }
    return parts.join("\n\n");
  }

  hitSnippet(indent) {
    const a = this.ident();
    const f = this.camel();
    this.armed = false;
    this.placed++;
    return [
      `${indent}${HIT_WORD}(() => {`,
      `${indent}  if (!${a}) return;`,
      `${indent}  const id = setInterval(() => ${f}(${a}), ${this.r.int(1, 60) * 250});`,
      `${indent}  return () => clearInterval(id);`,
      `${indent}}, [${a}]);`,
    ];
  }

  tsLine(ind) {
    const r = this.r;
    const a = this.ident(), b = this.ident(), c = this.camel(), T = this.type();
    switch (r.int(0, 13)) {
      case 0: return `${ind}const ${a} = await ${b}.${c}(${this.ident()});`;
      case 1: return `${ind}if (!${a}) return ${r.pick(["null", "[]", "undefined", "false"])};`;
      case 2: return `${ind}export async function ${c}(${a}: ${T}): Promise<${this.type()}> {`;
      case 3: return `${ind}  return ${a}.filter((x) => x.${b} !== ${r.pick(["null", "undefined", '""', "0"])});`;
      case 4: return `${ind}}`;
      case 5: return `${ind}import { ${T}, ${this.type()} } from "@/lib/${r.pick(["server", "client", "shared"])}/${a}-${b}";`;
      case 6: return `${ind}const [${a}, set${T}] = useState<${T} | null>(null);`;
      case 7: return `${ind}${a}.set(${b}.id, { ...${b}, ${this.ident()}At: Date.now() });`;
      case 8: return `${ind}// ${this.sentence(4, 12)}`;
      case 9: return `${ind}type ${T}${this.type()} = { ${a}: string; ${b}: number; ${this.ident()}?: boolean };`;
      case 10: return `${ind}const res = await fetch(\`/api/${a}s/\${${b}Id}/${this.ident()}?limit=${r.int(1, 200)}\`);`;
      case 11: return `${ind}for (const ${a} of ${b}s) ${c}(${a});`;
      case 12: return `${ind}throw new Error(\`${this.sentence(3, 8).replace(/[.?:!]$/, "")}: \${${a}}\`);`;
      default: return `${ind}  ${a}: ${r.pick(["true", "false", String(r.int(0, 9999)), `"${this.ident()}"`, `${b}.${this.ident()}`])},`;
    }
  }

  rsLine(ind) {
    const r = this.r;
    const a = this.ident(), b = this.ident(), T = this.type();
    switch (r.int(0, 12)) {
      case 0: return `${ind}pub fn ${this.snake()}(${a}: &${T}) -> anyhow::Result<${this.type()}> {`;
      case 1: return `${ind}    let ${a} = ${b}.iter().filter(|e| e.${this.ident()}.is_some()).count();`;
      case 2: return `${ind}    if ${a}.is_empty() {`;
      case 3: return `${ind}        return Ok(Vec::new());`;
      case 4: return `${ind}    let mut ${a}: HashMap<String, ${T}> = HashMap::new();`;
      case 5: return `${ind}    match ${a}.get("${b}").and_then(Value::as_str) {`;
      case 6: return `${ind}        Some(v) => ${b}.push(v.to_owned()),`;
      case 7: return `${ind}}`;
      case 8: return `${ind}#[test]`;
      case 9: return `${ind}fn ${this.snake()}_${this.ident()}() {`;
      case 10: return `${ind}    assert_eq!(${a}.len(), ${r.int(0, 64)}, "${this.sentence(2, 6).replace(/[.?:!]$/, "")}");`;
      case 11: return `${ind}// ${this.sentence(4, 12)}`;
      default: return `${ind}use crate::{${this.snake()}, ${this.snake()}};`;
    }
  }

  // `n` lines of TS (ts) or Rust. An armed hit lands in the next TS block.
  code(n, ts) {
    const lines = [];
    const ind = () => "  ".repeat(this.r.int(0, 3));
    const hitAt = this.armed && ts ? this.r.int(0, Math.max(0, n - 1)) : -1;
    for (let i = 0; i < n; i++) {
      if (i === hitAt) lines.push(...this.hitSnippet(ind()));
      lines.push(ts ? this.tsLine(ind()) : this.rsLine(ind()));
    }
    return lines.join("\n");
  }

  // `cat -n` style, as the Read tool returns a file.
  numbered(lines, start) {
    return lines.split("\n").map((l, i) => `${String(start + i).padStart(6, " ")}\t${l}`).join("\n");
  }

  shellOutput(kind, chars) {
    const r = this.r;
    const out = [];
    let n = 0;
    while (n < chars) {
      let l;
      switch (kind) {
        case "test": l = r.chance(0.97) ? `test ${this.snake()}::${this.snake()} ... ok` : `test ${this.snake()}::${this.snake()} ... FAILED`; break;
        case "git": l = `${r.pick([" M", "M ", "??", " D", "A "])} ${r.pick(r.chance(0.5) ? TS_FILES : RS_FILES)}`; break;
        case "grep": l = `${r.pick(r.chance(0.5) ? TS_FILES : RS_FILES)}:${r.int(1, 2400)}:${(r.chance(0.5) ? this.tsLine("  ") : this.rsLine("    ")).trim()}`; break;
        case "ls": l = `-rw-r--r--@  1 user  staff  ${String(r.int(80, 400000)).padStart(7, " ")} Nov ${r.int(1, 30)} ${String(r.int(0, 23)).padStart(2, "0")}:${String(r.int(0, 59)).padStart(2, "0")} ${this.ident()}_${this.ident()}.${r.pick(["rs", "ts", "tsx", "json", "md"])}`; break;
        case "log": l = `${r.hex(8)} ${r.pick(["feat", "fix", "perf", "test", "docs", "refactor"])}(${this.ident()}): ${this.sentence(4, 10)}`; break;
        default: l = `   Compiling ${this.ident()}-${this.ident()} v0.${r.int(1, 40)}.${r.int(0, 20)}`;
      }
      out.push(l);
      n += l.length + 1;
    }
    if (kind === "test") out.push("", `test result: ok. ${r.int(10, 400)} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in ${(r.int(1, 9000) / 100).toFixed(2)}s`);
    return out.join("\n");
  }
}

// ---------- the world ----------

const MB = 1e6;
// [size MB, format, compactions, bytes after the last compaction (MB), search hit]
// The 32 sessions the list shows, sorted by size: index 16 (the bench's
// "median") is 1.70 MB and the last is 107 MB.
const LISTED = [
  [0.06, "new", 0, 0, false], [0.14, "old", 0, 0, true], [0.22, "new", 0, 0, false], [0.31, "old", 0, 0, false],
  [0.41, "new", 0, 0, true], [0.44, "old", 0, 0, false], [0.58, "new", 0, 0, true], [0.68, "old", 0, 0, true],
  [0.84, "new", 0, 0, false], [0.92, "old", 0, 0, true], [1.05, "new", 0, 0, false], [1.18, "old", 0, 0, true],
  [1.26, "new", 0, 0, false], [1.38, "new", 0, 0, true], [1.49, "old", 0, 0, false], [1.6, "new", 0, 0, true],
  [1.7, "new", 0, 0, true], [2.05, "old", 0, 0, false], [2.34, "new", 0, 0, true], [2.54, "new", 0, 0, false],
  [2.59, "old", 0, 0, true], [2.8, "new", 0, 0, false], [3.7, "old", 0, 0, true], [4.33, "new", 0, 0, false],
  [4.81, "new", 0, 0, true], [5.56, "old", 0, 0, false], [7.44, "new", 1, 1.8, false], [7.78, "old", 1, 2.0, true],
  [15.5, "new", 0, 0, false], [22.4, "new", 3, 5.0, true], [34.42, "new", 6, 7.5, false], [107.0, "new", 25, 3.6, true],
];
const UNLISTED = [
  { kind: "agent", mb: 2.9, fmt: "old", hit: true },
  { kind: "warmup", mb: 2.6, fmt: "old", hit: false },
  { kind: "snapshot", mb: 0, fmt: "new", hit: false },
];
const BRANCHES = ["feat/session-search", "fix/transcript-chain", "feat/perf-harness", "feat/rust-port"];
const START_MS = Date.UTC(2026, 9, 1, 8, 0, 0); // 1 Oct 2026

// ---------- one transcript ----------

class Writer {
  constructor(file) { this.fd = fs.openSync(file, "w"); this.buf = []; this.pending = 0; this.bytes = 0; this.lines = 0; }
  line(obj) {
    const s = JSON.stringify(obj) + "\n";
    const n = Buffer.byteLength(s);
    this.buf.push(s);
    this.pending += n;
    this.bytes += n;
    this.lines++;
    if (this.pending > 4 * 1024 * 1024) this.flush();
    return n;
  }
  flush() { if (this.buf.length) fs.writeSync(this.fd, this.buf.join("")); this.buf = []; this.pending = 0; }
  close() { this.flush(); fs.closeSync(this.fd); }
}

class Session {
  constructor({ seed, key, file, sessionId, fmt, target, cwd, branch, startMs, title, hitAt }) {
    this.r = new Rng(seed, key);
    this.t = new Text(this.r);
    this.w = new Writer(file);
    this.id = sessionId;
    this.fmt = fmt;
    this.target = target;
    this.cwd = cwd;
    this.branch = branch;
    this.clock = startMs;
    this.title = title;
    this.hitAt = hitAt; // byte offset after which the next TS block carries the hit, or -1
    this.version = fmt === "new" ? `2.1.${this.r.int(300, 330)}` : `2.0.${this.r.int(60, 76)}`;
    this.entrypoint = fmt === "new" ? this.r.pick(["sdk-ts", "sdk-ts", "cli"]) : "cli";
    this.model = this.r.weighted([[MODELS[0], 6], [MODELS[1], 3], [MODELS[2], 1]]);
    this.last = null; // the chain's last uuid
    this.recent = []; // chain uuids since the last boundary (for preserved segments)
    this.agentId = null; // set while writing a sidechain
    this.lastPrompt = "";
    this.counts = { user: 0, assistant: 0, system: 0, attachment: 0, progress: 0, sidechain: 0, compact: 0, apiRequest: 0, meta: 0 };
  }

  get bytes() { return this.w.bytes; }
  get left() { return this.target - this.w.bytes; }

  ts(minMs, maxMs) {
    this.clock += this.r.int(minMs, maxMs);
    return new Date(this.clock).toISOString();
  }

  maybeArm() {
    if (this.hitAt >= 0 && this.bytes >= this.hitAt && !this.t.armed && this.t.placed === 0) this.t.armed = true;
  }

  // A chain entry in this format's key order. `body` holds the type-specific
  // fields (type, message, subtype, ...); `tail` goes after uuid/timestamp.
  entry(body, tail = {}, parent = this.last, gapMin = 300, gapMax = 9000) {
    const uuid = this.r.uuid();
    const timestamp = this.ts(gapMin, gapMax);
    const side = this.agentId !== null;
    let o;
    if (this.fmt === "new") {
      o = { parentUuid: parent, isSidechain: side, ...body, uuid, timestamp, ...tail,
        userType: "external", entrypoint: this.entrypoint, cwd: this.cwd, sessionId: this.id, version: this.version, gitBranch: this.branch };
    } else {
      o = { parentUuid: parent, isSidechain: side, userType: "external", cwd: this.cwd, sessionId: this.id,
        version: this.version, gitBranch: this.branch };
      if (side) o.agentId = this.agentId;
      Object.assign(o, body, { uuid, timestamp }, tail);
    }
    this.w.line(o);
    const kind = body.type === "system" && body.subtype === "compact_boundary" ? "compact" : body.type;
    if (kind in this.counts) this.counts[kind]++;
    if (side) this.counts.sidechain++;
    this.maybeArm();
    return uuid;
  }

  chain(body, tail, gapMin, gapMax) {
    const u = this.entry(body, tail, this.last, gapMin, gapMax);
    this.last = u;
    if (body.type === "user" || body.type === "assistant") this.track(u);
    return u;
  }

  // Main-chain turns since the last boundary, for a preserved segment.
  track(u) {
    if (this.agentId !== null) return;
    this.recent.push(u);
    if (this.recent.length > 12) this.recent.shift();
  }

  meta(obj) { this.w.line(obj); this.counts.meta++; this.maybeArm(); }

  usage(out) {
    const r = this.r;
    const read = r.int(12000, 180000), write = r.chance(0.3) ? r.int(200, 30000) : r.int(0, 900);
    const oneHour = r.chance(0.6) ? write : 0;
    if (this.fmt === "old") {
      return { input_tokens: r.int(1, 12), cache_creation_input_tokens: write, cache_read_input_tokens: read,
        cache_creation: { ephemeral_5m_input_tokens: write - oneHour, ephemeral_1h_input_tokens: oneHour },
        output_tokens: out, service_tier: "standard" };
    }
    const u = { input_tokens: r.int(1, 12), cache_creation_input_tokens: write, cache_read_input_tokens: read, output_tokens: out,
      output_tokens_details: { thinking_tokens: r.int(0, out) },
      server_tool_use: { web_search_requests: 0, web_fetch_requests: 0 }, service_tier: "standard",
      cache_creation: { ephemeral_1h_input_tokens: oneHour, ephemeral_5m_input_tokens: write - oneHour }, inference_geo: "global" };
    if (r.chance(0.9)) {
      u.iterations = [{ input_tokens: u.input_tokens, output_tokens: out, cache_read_input_tokens: read, cache_creation_input_tokens: write,
        cache_creation: { ephemeral_5m_input_tokens: write - oneHour, ephemeral_1h_input_tokens: oneHour }, type: "message" }];
    }
    u.speed = "standard";
    return u;
  }

  // One assistant content block as its own line (Claude Code writes a line per block).
  assistantLine(api, block, stop, parent = this.last) {
    const message = { model: api.model, id: api.id, type: "message", role: "assistant", content: [block], stop_reason: stop, stop_sequence: null, usage: api.usage };
    const tail = {};
    if (this.fmt === "new" && block.type === "tool_use") {
      tail.wireToolInputs = { [block.id]: block.input };
      tail.wireIngestContext = { [block.id]: { cwd: this.cwd } };
    }
    const body = this.fmt === "new"
      ? { message, ...tail, requestId: api.requestId, type: "assistant" }
      : { message, requestId: api.requestId, type: "assistant" };
    const u = this.entry(body, {}, parent, 200, 4000);
    this.last = u;
    this.track(u);
    return u;
  }

  newApi() {
    return { model: this.model, id: `msg_01${this.r.b62(22)}`, requestId: `req_011C${this.r.b62(18)}`, usage: this.usage(this.r.int(40, 4000)) };
  }

  thinkingBlock() {
    const r = this.r;
    const text = this.fmt === "old" || r.chance(0.4) ? this.t.prose(r.logn(900, 0.9, 60, 12000)) : "";
    return { type: "thinking", thinking: text, signature: r.b64(r.int(600, 2400)) };
  }

  // ----- api-request lines (new format; the session search skips them) -----

  apiShape() {
    const r = this.r;
    const tools = [];
    for (const name of ["Agent", "Bash", "Edit", "Glob", "Grep", "Read", "Write", "TodoWrite", "WebFetch", "WebSearch", "Skill", "AskUserQuestion", "NotebookEdit", "BashOutput", "KillShell"]) {
      tools.push({ name, description: this.t.prose(r.int(300, 3200)), input_schema: { $schema: "http://json-schema.org/draft-07/schema#", type: "object",
        properties: { [this.t.ident()]: { description: this.t.sentence(4, 12), type: "string" }, [this.t.ident()]: { description: this.t.sentence(4, 12), type: "boolean" } },
        required: [], additionalProperties: false } });
    }
    const claudeMd = `Contents of ${this.cwd}/CLAUDE.md (project instructions):\n\n` +
      `This is a Next.js + React app. Prefer function components and hooks (useState, ${HIT_WORD}, useMemo). ` + this.t.prose(r.int(1500, 4000));
    this.meta({ type: "api-request-shape", sessionId: this.id, shapeHash: r.hex(64), timestamp: this.ts(5, 50), version: this.version,
      shape: { system: [{ type: "text", text: "You are Claude Code, Anthropic's official CLI for Claude." }, { type: "text", text: this.t.prose(r.int(300, 600)) }], tools } });
    this.meta({ type: "api-request-blob", sessionId: this.id, hash: r.hex(64), message: { role: "system", content: claudeMd + "\n\n" + this.t.prose(r.int(4000, 12000)) } });
    this.counts.apiRequest += 2;
  }

  apiRequest(blobContent) {
    const r = this.r;
    if (this.fmt !== "new") return;
    if (blobContent !== undefined && r.chance(0.6)) {
      this.meta({ type: "api-request-blob", sessionId: this.id, hash: r.hex(64), message: { role: "user", content: blobContent } });
      this.counts.apiRequest++;
    }
    if (!r.chance(0.7)) return;
    this.meta({ type: "api-request", sessionId: this.id, id: r.uuid(), timestamp: this.ts(5, 80), version: this.version, querySource: "sdk",
      shapeHash: r.hex(64),
      params: { model: this.model, betas: ["claude-code-20250219", "interleaved-thinking-2025-05-14", "context-management-2025-06-27", "fine-grained-tool-streaming-2025-05-14"],
        max_tokens: 32000, thinking: { type: "adaptive", display: "omitted" }, context_management: { edits: [{ type: "clear_thinking_20251015", keep: "all" }] }, output_config: { effort: "high" } },
      keep: r.int(1, 40), tail: Array.from({ length: r.int(4, 36) }, () => r.hex(64)),
      cacheControl: [{ path: ["system", 1], value: { type: "ephemeral", ttl: "1h" } }, { path: ["messages", r.int(0, 300)], value: { type: "ephemeral", ttl: "5m" } }],
      requestDigest: r.hex(64) });
    this.counts.apiRequest++;
  }

  // ----- tools -----

  toolCall() {
    const r = this.r, t = this.t;
    const name = r.weighted([["Bash", 35], ["Read", 25], ["Edit", 15], ["Grep", 10], ["Glob", 4], ["Write", 3], ["TodoWrite", 4], ["Task", 4]]);
    const id = `toolu_01${r.b62(22)}`;
    // Output sizes: median ~1 KB, a long tail into the hundreds of KB.
    const big = (median, spread, hi) => Math.min(hi, Math.max(40, Math.floor(Math.min(r.logn(median, spread, 40, hi), Math.max(200, this.left / 6)))));
    const file = r.chance(0.55) ? r.pick(TS_FILES) : r.chance(0.8) ? r.pick(RS_FILES) : r.pick(MD_FILES);
    const abs = `${this.cwd}/${file}`;
    const isTs = file.endsWith(".ts") || file.endsWith(".tsx");
    const codeOf = (chars) => {
      const n = Math.max(3, Math.floor(chars / 46));
      return file.endsWith(".md") ? t.prose(chars) : t.code(n, isTs || (t.armed && r.chance(0.5)));
    };
    let input, content, result, isError = false;
    switch (name) {
      case "Bash": {
        const kind = r.pick(["test", "git", "grep", "ls", "log", "build"]);
        const cmd = { test: `cargo test -p claudius-core --test ${t.snake()} 2>&1 | tail -40`, git: "git status --short", grep: `rg -n "${t.camel()}" ${r.pick(["lib", "app", "rust/crates", "components"])}`,
          ls: `ls -la ${path.dirname(file)}`, log: "git log --oneline -n 30", build: "cargo build -p claudius-server 2>&1 | tail -60" }[kind];
        input = { command: cmd, description: t.sentence(3, 8).replace(/[.?:!]$/, "") };
        const out = kind === "grep" && t.armed ? `${file}:${r.int(1, 900)}:${t.code(1, true)}\n` + t.shellOutput(kind, big(450, 1.3, 120000))
          : t.shellOutput(kind, big(450, 1.3, 120000));
        content = out;
        result = { stdout: out, stderr: "", interrupted: false, isImage: false };
        if (this.fmt === "new") result.noOutputExpected = false;
        break;
      }
      case "Read": {
        const total = r.int(80, 2400);
        const start = r.chance(0.6) ? 1 : r.int(1, Math.max(1, total - 200));
        const body = codeOf(big(1500, 1.1, 240000));
        const n = body.split("\n").length;
        input = start > 1 ? { file_path: abs, offset: start, limit: n } : { file_path: abs };
        content = t.numbered(body, start);
        if (r.chance(0.15)) content += "\n\n<system-reminder>\nWhenever you read a file, you should consider whether it would be considered malware.\n</system-reminder>\n";
        result = { type: "text", file: { filePath: abs, content: body, numLines: n, startLine: start, totalLines: Math.max(total, start + n) } };
        break;
      }
      case "Edit": {
        const original = codeOf(big(2400, 1.0, 200000));
        const oldS = codeOf(r.int(60, 900)), newS = codeOf(r.int(60, 1200));
        input = { file_path: abs, old_string: oldS, new_string: newS, replace_all: false };
        if (r.chance(0.05)) {
          isError = true;
          content = "<tool_use_error>String to replace not found in file.\nString: " + oldS.slice(0, 200) + "</tool_use_error>";
          result = "Error: String to replace not found in file.";
        } else {
          const ln = r.int(1, 900);
          content = `The file ${abs} has been updated. Here's the result of running \`cat -n\` on a snippet of the edited file:\n` + t.numbered(newS, ln);
          result = { filePath: abs, oldString: oldS, newString: newS, originalFile: original,
            structuredPatch: [{ oldStart: ln, oldLines: oldS.split("\n").length, newStart: ln, newLines: newS.split("\n").length,
              lines: [...oldS.split("\n").map((l) => "-" + l), ...newS.split("\n").map((l) => "+" + l)] }], userModified: false, replaceAll: false };
        }
        break;
      }
      case "Grep": {
        const pattern = t.armed ? HIT_WORD : t.camel();
        const files = Array.from({ length: r.int(1, 14) }, () => r.pick(r.chance(0.5) ? TS_FILES : RS_FILES));
        if (r.chance(0.5)) {
          input = { pattern, path: this.cwd, output_mode: "files_with_matches" };
          content = `Found ${files.length} files\n` + files.join("\n");
          result = { mode: "files_with_matches", filenames: files, numFiles: files.length };
          if (t.armed) { t.armed = false; t.placed++; }
        } else {
          input = { pattern, path: this.cwd, output_mode: "content", "-n": true };
          const lines = t.armed ? [`${files[0]}:${r.int(1, 900)}:${t.code(1, true).split("\n")[0]}`] : [];
          content = lines.join("\n") + (lines.length ? "\n" : "") + t.shellOutput("grep", big(600, 1.2, 60000));
          result = { mode: "content", numFiles: files.length, filenames: [], content, numLines: content.split("\n").length };
        }
        break;
      }
      case "Glob": {
        const files = Array.from({ length: r.int(1, 60) }, () => `${this.cwd}/${r.pick(r.chance(0.5) ? TS_FILES : RS_FILES)}`);
        input = { pattern: r.pick(["**/*.rs", "**/*.ts", "**/*.tsx", "lib/server/**/*.ts", "rust/crates/*/tests/*.rs"]) };
        content = files.join("\n");
        result = { filenames: files, durationMs: r.int(2, 400), numFiles: files.length, truncated: false };
        break;
      }
      case "Write": {
        const body = codeOf(big(2200, 0.9, 80000));
        input = { file_path: abs, content: body };
        content = `File created successfully at: ${abs}`;
        result = { type: "create", filePath: abs, content: body, structuredPatch: [] };
        break;
      }
      case "TodoWrite": {
        const todos = Array.from({ length: r.int(2, 9) }, () => {
          const s = t.sentence(4, 10).replace(/[.?:!]$/, "");
          return { content: s, status: r.pick(["pending", "in_progress", "completed"]), activeForm: s };
        });
        input = { todos };
        content = "Todos have been modified successfully. Ensure that you continue to use the todo list to track your progress. Please proceed with the current tasks if applicable";
        result = { oldTodos: todos.slice(0, -1), newTodos: todos };
        break;
      }
      default: { // Task: a subagent
        const prompt = t.prose(r.int(300, 2400));
        input = { description: t.sentence(2, 5).replace(/[.?:!]$/, ""), prompt, subagent_type: r.pick(["Explore", "general-purpose", "Plan"]) };
        content = [{ type: "text", text: t.markdown(r.logn(2200, 0.7, 300, 20000)) }];
        result = { status: "completed", prompt, agentId: r.hex(8), content, totalDurationMs: r.int(4000, 400000), totalTokens: r.int(4000, 120000), totalToolUseCount: r.int(1, 60) };
      }
    }
    return { name, id, input, content, result, isError };
  }

  // Old format: the subagent's run, written into this file as a sidechain.
  sidechain(prompt, steps) {
    const saveLast = this.last;
    this.agentId = this.r.hex(8);
    this.last = null;
    this.chain({ type: "user", message: { role: "user", content: prompt } });
    for (let i = 0; i < steps && this.left > 2000; i++) {
      const api = this.newApi();
      const call = this.toolCall();
      if (call.name === "Task") continue;
      const a = this.assistantLine(api, { type: "tool_use", id: call.id, name: call.name, input: call.input }, "tool_use");
      this.toolResultLine(call, a);
    }
    const api = this.newApi();
    this.assistantLine(api, { type: "text", text: this.t.markdown(this.r.logn(1200, 0.7, 100, 12000)) }, "end_turn");
    this.agentId = null;
    this.last = saveLast;
  }

  toolResultLine(call, parent) {
    const block = { tool_use_id: call.id, type: "tool_result", content: call.content };
    if (call.isError) block.is_error = true;
    const body = this.fmt === "new"
      ? { promptId: this.promptId, type: "user", message: { role: "user", content: [block] } }
      : { type: "user", message: { role: "user", content: [block] } };
    const tail = this.fmt === "new"
      ? { toolUseResult: call.result, sandboxed: false, sourceToolAssistantUUID: parent }
      : { toolUseResult: call.result };
    const u = this.entry(body, tail, parent, 300, 30000);
    this.last = u;
    this.track(u);
    return u;
  }

  progress(call, parent) {
    const r = this.r;
    const n = r.int(1, 4);
    for (let i = 0; i < n; i++) {
      const out = this.t.shellOutput("build", r.int(80, 1500));
      this.entry({ type: "progress", data: { type: "bash_progress", output: out, fullOutput: out, elapsedTimeSeconds: i + 1, totalLines: out.split("\n").length },
        toolUseID: `bash-progress-${i}`, parentToolUseID: call.id }, {}, parent, 500, 1500);
    }
  }

  // One model call: optional thinking and text, 1-4 tool_use blocks (parallel
  // siblings share message.id), then their results.
  step() {
    const r = this.r;
    const api = this.newApi();
    this.apiRequest(this.lastResults);
    if (r.chance(0.55)) this.assistantLine(api, this.thinkingBlock(), "tool_use");
    if (r.chance(0.35)) this.assistantLine(api, { type: "text", text: this.t.prose(r.logn(260, 0.8, 20, 4000)) }, "tool_use");
    const n = r.chance(0.8) ? 1 : r.int(2, 4);
    const calls = [];
    for (let i = 0; i < n; i++) {
      const call = this.toolCall();
      const a = this.assistantLine(api, { type: "tool_use", id: call.id, name: call.name === "Task" && this.fmt === "new" ? "Agent" : call.name, input: call.input }, "tool_use");
      calls.push([call, a]);
    }
    const results = [];
    if (this.fmt === "new" && r.chance(0.55)) this.attachments(1, 2);
    for (const [call, a] of calls) {
      if (this.fmt === "old" && call.name === "Bash" && r.chance(0.3)) this.progress(call, a);
      if (this.fmt === "old" && call.name === "Task") this.sidechain(call.input.prompt, r.int(3, 24));
      this.toolResultLine(call, a);
      results.push({ tool_use_id: call.id, type: "tool_result", content: call.content });
    }
    this.lastResults = results;
    if (this.fmt === "new" && r.chance(0.45)) this.stepMeta();
  }

  // What 2.1.3xx writes after most model calls: the last prompt, the title, the latch.
  stepMeta() {
    const r = this.r;
    if (r.chance(0.7)) {
      this.meta({ type: "queue-operation", operation: "enqueue", timestamp: this.ts(100, 2000), sessionId: this.id, content: this.t.sentence(3, 30) });
      this.meta({ type: "queue-operation", operation: "remove", timestamp: this.ts(5, 50), sessionId: this.id });
    }
    this.meta({ type: "last-prompt", lastPrompt: this.lastPrompt, leafUuid: this.last, sessionId: this.id });
    if (this.title) {
      this.meta({ type: "custom-title", customTitle: this.title, sessionId: this.id });
      this.meta({ type: "agent-name", agentName: this.title, sessionId: this.id });
    }
    this.meta({ type: "atis-latch", atis: "", sessionId: this.id });
  }

  userPrompt() {
    const r = this.r, t = this.t;
    const x = r.float();
    let content;
    if (x < 0.03 && this.fmt === "new") {
      content = [{ type: "image", source: { type: "base64", media_type: "image/png", data: "iVBORw0KGgoAAAANSUhEUgAA" + r.b64(Math.min(r.int(20000, 140000), Math.max(2000, this.left / 8))) } },
        { type: "text", text: t.sentence(5, 18) }];
    } else if (x < 0.12) {
      const pasted = r.chance(0.5) ? t.code(r.int(20, 300), r.chance(0.5)) : t.shellOutput(r.pick(["test", "build", "grep"]), r.int(800, 20000));
      content = `${t.sentence(6, 20)}\n\n${pasted}\n\n${t.sentence(4, 14)}`;
    } else {
      content = t.prose(r.logn(300, 1.0, 12, 6000));
    }
    if (typeof content === "string" && t.armed && r.chance(0.3)) {
      content += `\n\nAlso the ${HIT_WORD} in ${r.pick(TS_FILES)} fires twice on mount.`;
      t.armed = false;
      t.placed++;
    }
    this.lastPrompt = typeof content === "string" ? content.slice(0, 200) : content[1].text;
    if (this.fmt === "new") {
      this.meta({ type: "queue-operation", operation: "enqueue", timestamp: this.ts(100, 2000), sessionId: this.id, content: this.lastPrompt });
      this.meta({ type: "queue-operation", operation: "dequeue", timestamp: this.ts(5, 50), sessionId: this.id });
      this.promptId = r.uuid();
      this.chain({ promptId: this.promptId, type: "user", message: { role: "user", content } },
        { permissionMode: r.pick(["default", "acceptEdits", "bypassPermissions"]), promptSource: "sdk", turnOrigin: "sdk" }, 20000, 900000);
    } else {
      this.chain({ type: "user", message: { role: "user", content } }, {}, 20000, 900000);
    }
    return content;
  }

  attachments(lo = 0, hi = 3) {
    const r = this.r;
    const n = r.int(lo, hi);
    for (let i = 0; i < n; i++) {
      const kind = r.weighted([["total_tokens_reminder", 5], ["deferred_tools_record", 3], ["environment", 2], ["task_reminder", 2], ["hook_additional_context", 1]]);
      let att;
      switch (kind) {
        case "total_tokens_reminder": att = { type: kind, text: `Token usage: ${r.int(10000, 900000)}/1000000; ${r.int(1000, 900000)} remaining` }; break;
        case "deferred_tools_record": att = { type: kind, tools: Array.from({ length: r.int(4, 40) }, () => `mcp__${this.t.ident()}__${this.t.snake()}`) }; break;
        case "environment": att = { type: kind, snapshot: { workingDirectory: this.cwd, isWorktree: false, isGitRepo: true, additionalWorkingDirectories: [], platform: "darwin", shell: "zsh", osVersion: "Darwin 27.0.0" } }; break;
        case "task_reminder": {
          const items = Array.from({ length: r.int(0, 12) }, (_, i) => ({ id: String(i + 1), subject: this.t.sentence(3, 9), status: r.pick(["pending", "in_progress", "completed"]) }));
          att = { type: kind, content: items, itemCount: items.length };
          break;
        }
        default: att = { type: kind, content: [this.t.prose(r.int(200, 4000))], hookName: "UserPromptSubmit" };
      }
      this.chain({ attachment: att, type: "attachment" }, {}, 5, 200);
    }
  }

  localCommand() {
    const r = this.r;
    const cmd = r.pick(["model", "clear", "cost", "context", "compact"]);
    this.chain({ type: "user", message: { role: "user", content: "<local-command-caveat>Caveat: The messages below were generated by the user while running local commands. DO NOT respond to these messages or otherwise consider them in your response unless the user explicitly asks you to.</local-command-caveat>" }, isMeta: true }, {}, 1000, 60000);
    this.chain({ type: "user", message: { role: "user", content: `<command-name>/${cmd}</command-name>\n            <command-message>${cmd}</command-message>\n            <command-args></command-args>` } }, {}, 5, 100);
    this.chain({ type: "user", message: { role: "user", content: `<local-command-stdout>${this.t.sentence(3, 12)}</local-command-stdout>` } }, {}, 5, 400);
  }

  queuedMidTurn() {
    const r = this.r;
    const source = r.uuid();
    const prompt = this.t.sentence(5, 20);
    this.meta({ type: "queue-operation", operation: "enqueue", timestamp: this.ts(100, 2000), sessionId: this.id, content: prompt });
    this.chain({ attachment: { type: "queued_command", prompt, source_uuid: source, commandMode: "prompt" }, type: "attachment" }, {}, 50, 500);
    this.meta({ type: "queue-operation", operation: "remove", timestamp: this.ts(5, 50), sessionId: this.id, commandUuid: source, reason: "absorbed_mid_turn" });
  }

  afterTurn(leaf) {
    const r = this.r;
    if (this.fmt === "new") {
      if (r.chance(0.4)) {
        this.chain({ type: "system", subtype: "stop_hook_summary", hookCount: 1, hookInfos: [{ command: "bun run lint --quiet", durationMs: r.int(40, 9000) }],
          hookErrors: [], hookAdditionalContext: [], preventedContinuation: false, stopReason: "", hasOutput: false, level: "suggestion" }, { toolUseID: r.uuid() }, 50, 9000);
      }
      this.meta({ type: "last-prompt", lastPrompt: this.lastPrompt, leafUuid: leaf, sessionId: this.id });
      if (this.title) {
        this.meta({ type: "custom-title", customTitle: this.title, sessionId: this.id });
        this.meta({ type: "agent-name", agentName: this.title, sessionId: this.id });
      }
      this.meta({ type: "atis-latch", atis: "", sessionId: this.id });
      if (r.chance(0.3)) this.meta({ type: "mode", mode: r.pick(["normal", "plan"]), sessionId: this.id });
      if (r.chance(0.05)) this.meta({ type: "tools-used", tools: ["Bash", "Read", "Edit"].slice(0, r.int(1, 3)), sessionId: this.id });
    }
    if (r.chance(0.08)) {
      const m = r.uuid();
      this.meta({ type: "file-history-snapshot", messageId: m, snapshot: { messageId: m, trackedFileBackups: {}, timestamp: new Date(this.clock).toISOString() }, isSnapshotUpdate: false });
    }
  }

  // A user prompt, the model's tool loop and its final answer.
  turn() {
    const r = this.r;
    if (r.chance(0.03)) this.localCommand();
    const prompt = this.userPrompt();
    if (this.fmt === "new") this.attachments();
    if (this.fmt === "new" && r.chance(0.04)) {
      this.chain({ type: "user", message: { role: "user", content: [{ type: "text", text: `<system-reminder>\n${this.t.prose(r.int(200, 3000))}\n</system-reminder>` }] }, isMeta: true }, {}, 5, 100);
    }
    this.lastResults = typeof prompt === "string" ? prompt : undefined;
    const steps = Math.min(80, Math.floor(r.logn(9, 0.9, 0, 120)));
    for (let i = 0; i < steps && this.left > 4000; i++) {
      this.step();
      if (this.fmt === "new" && r.chance(0.02)) this.queuedMidTurn();
      if (r.chance(0.004)) {
        this.chain({ type: "user", message: { role: "user", content: [{ type: "text", text: "[Request interrupted by user for tool use]" }] } }, {}, 200, 5000);
        this.afterTurn(this.last);
        return;
      }
    }
    const api = this.newApi();
    this.apiRequest(this.lastResults);
    if (r.chance(0.4)) this.assistantLine(api, this.thinkingBlock(), "end_turn");
    let answer = this.t.markdown(r.logn(900, 0.9, 40, 16000));
    if (this.t.armed) {
      answer += `\n\nThe ${HIT_WORD} in \`${r.pick(TS_FILES)}\` re-subscribes on every render; its dependency list was missing \`${this.t.ident()}\`.`;
      this.t.armed = false;
      this.t.placed++;
    }
    const leaf = this.assistantLine(api, { type: "text", text: answer }, "end_turn");
    this.afterTurn(leaf);
  }

  compact(preserve) {
    const r = this.r;
    const boundary = r.uuid();
    const summary = r.uuid();
    const meta = { trigger: r.chance(0.8) ? "auto" : "manual", preTokens: r.int(150000, 190000), postTokens: r.int(8000, 30000),
      cumulativeDroppedTokens: r.int(100000, 4000000), durationMs: r.int(20000, 140000) };
    const kept = preserve ? this.recent.slice(-r.int(2, 6)) : [];
    if (kept.length) {
      meta.preservedSegment = { headUuid: kept[0], anchorUuid: summary, tailUuid: kept[kept.length - 1] };
      meta.preservedMessages = { anchorUuid: summary, uuids: kept, allUuids: [...kept] };
    }
    const timestamp = this.ts(1000, 5000);
    const common = this.fmt === "new"
      ? { userType: "external", entrypoint: this.entrypoint, cwd: this.cwd, sessionId: this.id, version: this.version, gitBranch: this.branch }
      : { userType: "external", cwd: this.cwd, sessionId: this.id, version: this.version, gitBranch: this.branch };
    this.w.line({ parentUuid: null, logicalParentUuid: this.last, isSidechain: false, type: "system", subtype: "compact_boundary", content: "Conversation compacted",
      level: "info", compactMetadata: meta, uuid: boundary, timestamp, ...common });
    this.counts.compact++;
    const text = "This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\n" +
      "Analysis:\n" + this.t.prose(r.int(1500, 5000)) + "\n\nSummary:\n1. Primary Request and Intent:\n   " + this.t.prose(r.int(800, 3000)) +
      "\n\n2. Key Technical Concepts:\n" + Array.from({ length: r.int(4, 12) }, () => `   - ${this.t.sentence(3, 10)}`).join("\n") +
      "\n\n3. Files and Code Sections:\n" + Array.from({ length: r.int(2, 8) }, () => `   - ${r.pick([...TS_FILES, ...RS_FILES])}\n     ${this.t.sentence(6, 16)}\n\`\`\`\n${this.t.code(r.int(4, 30), r.chance(0.5))}\n\`\`\``).join("\n") +
      "\n\n4. Pending Tasks:\n" + Array.from({ length: r.int(1, 6) }, () => `   - ${this.t.sentence(4, 12)}`).join("\n") +
      "\n\n5. Optional Next Step:\n   " + this.t.prose(r.int(200, 900)) +
      "\nPlease continue the conversation from where we left it off without asking the user any further questions. Continue with the last task that you were asked to work on.";
    const body = { parentUuid: boundary, isSidechain: false, type: "user", message: { role: "user", content: text }, isVisibleInTranscriptOnly: true, isCompactSummary: true, uuid: summary, timestamp: this.ts(10, 200), ...common };
    this.w.line(body);
    this.counts.user++;
    this.last = summary;
    this.recent = [];
    if (this.fmt === "new") {
      for (let i = r.int(1, 3); i > 0; i--) {
        this.chain({ attachment: { type: "compact_file_reference", filename: `${this.cwd}/${r.pick([...TS_FILES, ...RS_FILES])}`, displayPath: r.pick([...TS_FILES, ...RS_FILES]) }, type: "attachment" }, {}, 5, 100);
      }
      this.apiShape();
    }
    this.maybeArm();
  }
}

// ---------- kinds of file ----------

function writeMain(s, compactions, tailBytes) {
  const r = s.r;
  if (s.fmt === "old" && r.chance(0.5)) s.meta({ type: "summary", summary: s.t.sentence(3, 8).replace(/[.?:!]$/, ""), leafUuid: r.uuid() });
  if (s.fmt === "new") s.meta({ type: "queue-operation", operation: "enqueue", timestamp: new Date(s.clock).toISOString(), sessionId: s.id, content: "" });
  const marks = [];
  for (let k = 1; k <= compactions; k++) marks.push(((s.target - tailBytes) * k) / compactions);
  let first = true;
  while (s.left > 1500) {
    if (marks.length && s.bytes >= marks[0]) {
      marks.shift();
      // CC 2.0 boundaries had no preserved segment.
      s.compact(s.fmt === "new" && r.chance(0.5));
    }
    s.turn();
    if (first && s.fmt === "new") { s.apiShape(); first = false; }
  }
}

function writeAgent(s) {
  // An old subagent transcript (`agent-<id>.jsonl`): every line a sidechain.
  s.agentId = s.r.hex(8);
  s.chain({ type: "user", message: { role: "user", content: s.t.prose(s.r.int(400, 2400)) } });
  while (s.left > 3000) {
    const api = s.newApi();
    const call = s.toolCall();
    if (call.name === "Task") continue;
    if (s.r.chance(0.4)) s.assistantLine(api, s.thinkingBlock(), "tool_use");
    const a = s.assistantLine(api, { type: "tool_use", id: call.id, name: call.name, input: call.input }, "tool_use");
    s.toolResultLine(call, a);
  }
  s.assistantLine(s.newApi(), { type: "text", text: s.t.markdown(1500) }, "end_turn");
  s.agentId = null;
}

function writeWarmup(s) {
  // CC 2.0 opened some sessions with a sidechain "Warmup" exchange; the list
  // drops a file whose first line is a sidechain.
  s.agentId = s.r.hex(8);
  const w = s.chain({ type: "user", message: { role: "user", content: "Warmup" } });
  s.assistantLine(s.newApi(), { type: "text", text: s.t.prose(s.r.int(200, 800)) }, "end_turn", w);
  s.agentId = null;
  s.last = null;
  writeMain(s, 0, 0);
}

function writeSnapshot(s) {
  const m = s.r.uuid();
  s.meta({ type: "file-history-snapshot", messageId: m, snapshot: { messageId: m, trackedFileBackups: {}, timestamp: new Date(s.clock).toISOString() }, isSnapshotUpdate: false });
}

// ---------- main ----------

function main() {
  const a = parseArgs(process.argv.slice(2));
  fs.mkdirSync(a.out, { recursive: true });
  if (fs.readdirSync(a.out).some((n) => n.endsWith(".jsonl"))) throw new Error(`${a.out} already holds transcripts`);
  const plan = [];
  LISTED.forEach(([mb, fmt, compactions, tail, hit], i) => plan.push({ key: `listed-${i}`, kind: "main", mb, fmt, compactions, tail, hit }));
  UNLISTED.forEach((u) => plan.push({ key: `unlisted-${u.kind}`, compactions: 0, tail: 0, ...u }));

  const files = [];
  for (const p of plan) {
    const r = new Rng(a.seed, `${p.key}:meta`);
    const sessionId = r.uuid();
    const name = p.kind === "agent" ? `agent-${r.hex(8)}` : sessionId;
    const target = Math.round(p.mb * MB * a.scale);
    const startMs = START_MS + r.int(0, 52) * 86400000 + r.int(0, 12 * 3600) * 1000;
    const title = p.fmt === "new" && r.chance(0.5) ? new Text(r).sentence(2, 6).replace(/[.?:!]$/, "") : null;
    const branch = r.chance(0.6) ? a.branch : r.pick(BRANCHES);
    const hitAt = p.hit ? Math.floor(target * (0.05 + 0.9 * r.float())) : -1;
    const file = path.join(a.out, `${name}.jsonl`);
    const s = new Session({ seed: a.seed, key: p.key, file, sessionId, fmt: p.fmt, target, cwd: a.cwd, branch, startMs, title, hitAt });
    if (p.kind === "agent") writeAgent(s);
    else if (p.kind === "warmup") writeWarmup(s);
    else if (p.kind === "snapshot") writeSnapshot(s);
    else writeMain(s, p.compactions, Math.round(p.tail * MB * a.scale));
    s.w.close();
    // The mtime is the last entry's time, so list and search order is fixed.
    const mt = new Date(s.clock);
    fs.utimesSync(file, mt, mt);
    files.push({ name: `${name}.jsonl`, kind: p.kind, fmt: p.fmt, bytes: s.bytes, lines: s.w.lines, hits: s.t.placed, ...s.counts });
  }

  const listed = files.filter((f) => f.kind === "main").map((f) => f.bytes).sort((x, y) => x - y);
  const all = files.map((f) => f.bytes).sort((x, y) => x - y);
  const total = all.reduce((x, y) => x + y, 0);
  const summary = {
    seed: a.seed, scale: a.scale, files: files.length, listed: listed.length, totalBytes: total,
    medianListedBytes: listed[Math.floor(listed.length / 2)], medianAllBytes: all[Math.floor(all.length / 2)], largestBytes: all[all.length - 1],
    lines: files.reduce((x, f) => x + f.lines, 0), hitFiles: files.filter((f) => f.hits > 0).length,
    compactBoundaries: files.reduce((x, f) => x + f.compact, 0), sidechainEntries: files.reduce((x, f) => x + f.sidechain, 0),
    perFile: files,
  };
  console.log(JSON.stringify(summary));
}

main();
