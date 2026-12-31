//! Synthetic session transcripts for the transcript loader (F03): the
//! differential tests against the old `Value` pipeline, the page-vs-full
//! comparisons, and the `#[ignore]` benchmark in `tests/transcript_perf.rs`.
//! Shared with `src/transcript` unit tests through `#[path]`.
//!
//! - [`realistic`] writes a Claude Code-shaped session: prompts, split
//!   assistant entries (thinking / text / tool_use with one `message.id`),
//!   tool results with a `toolUseResult` copy, hook and agent progress lines,
//!   sidechains, file-history snapshots, queued commands, local commands,
//!   attachments, abandoned branches, and compactions (a parentless
//!   `compact_boundary` and its summary), sized to a byte target.
//! - [`chaos`] writes a small transcript of random structure (shared and
//!   missing uuids, odd field types, duplicate keys, broken lines, control
//!   bytes, CRLF, a BOM, invalid UTF-8) for the differential tests.
//! - [`chain_ends`] writes a small well-formed one about which end of the
//!   chain wins: branches, late tool results, compactions that a result
//!   overtook, and message and tool ids reused across them.
#![allow(dead_code)] // each test binary uses a different subset

use std::io::{self, Write};

use serde_json::{Map, Value, json};

/// splitmix64: a small deterministic generator (no `rand` dependency).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x2545_f491_4f6c_dd1d)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
    pub fn chance(&mut self, p: f64) -> bool {
        ((self.next_u64() >> 11) as f64 / (1u64 << 53) as f64) < p
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
    /// A length with a long tail: mostly near `typical`, sometimes up to `max`.
    pub fn size(&mut self, typical: usize, max: usize) -> usize {
        let roll = self.below(100);
        let n = if roll < 80 {
            self.range(typical / 4, typical * 2)
        } else if roll < 97 {
            self.range(typical, typical * 8)
        } else {
            self.range(typical * 8, max.max(typical * 8))
        };
        n.min(max)
    }
}

#[rustfmt::skip]
const WORDS: &[&str] = &[
    "the", "session", "transcript", "chain", "parent", "assistant", "tool", "result", "file",
    "read", "write", "error", "function", "return", "value", "async", "await", "const", "let",
    "struct", "impl", "fn", "match", "Some", "None", "Ok", "Err", "path", "line", "offset",
    "cache", "index", "page", "message", "uuid", "café", "naïve", "日本語", "中文", "🦀",
    "→", "—", "“quoted”", "a\"b", "back\\slash", "tab\there", "x<y>z", "&amp;", "0x1f",
];

const CODE: &[&str] = &[
    "fn main() {\n    println!(\"hello, {}\", name);\n}\n",
    "export async function GET(req: Request) {\n  const url = new URL(req.url);\n  return NextResponse.json({ ok: true });\n}\n",
    "    let re = Regex::new(r\"^\\s*(\\d+)\\s*$\").unwrap();\n",
    "\tif (x > 0 && y < 10) { return \"a\\\\b\"; }\n",
    "// TODO: handle the \u{1b}[31mred\u{1b}[0m ANSI case\n",
    "SELECT id, name FROM sessions WHERE cwd = ? ORDER BY updated_at DESC;\n",
    "{\"type\":\"user\",\"message\":{\"content\":\"nested json in text\"}}\n",
];

/// A corpus to cut texts from: prose and code with quotes, backslashes,
/// tabs, newlines, control bytes and non-ASCII.
pub struct Corpus(String);

impl Corpus {
    pub fn new(rng: &mut Rng, bytes: usize) -> Self {
        let mut s = String::with_capacity(bytes + 256);
        while s.len() < bytes {
            if rng.chance(0.3) {
                s.push_str(rng.pick(CODE));
            } else {
                for _ in 0..rng.range(5, 25) {
                    s.push_str(rng.pick(WORDS));
                    s.push(' ');
                }
                s.push_str(if rng.chance(0.3) { ".\n\n" } else { ". " });
            }
        }
        Corpus(s)
    }
    /// About `len` bytes from a random place, cut at char boundaries.
    pub fn text(&self, rng: &mut Rng, len: usize) -> String {
        let s = &self.0;
        let len = len.min(s.len() - 1).max(1);
        let mut out = String::with_capacity(len);
        while out.len() < len {
            let want = len - out.len();
            let mut a = rng.below(s.len());
            while !s.is_char_boundary(a) {
                a -= 1;
            }
            let mut b = (a + want).min(s.len());
            while !s.is_char_boundary(b) {
                b -= 1;
            }
            out.push_str(&s[a..b]);
        }
        out
    }
}

/// The realistic session's shape.
#[derive(Clone, Debug)]
pub struct Shape {
    pub seed: u64,
    /// Stop once the file reaches this many bytes.
    pub target_bytes: usize,
    /// Compactions + 1: the file is split into this many segments of about
    /// equal size, each after the first starting at a `compact_boundary`.
    pub segments: usize,
    /// Write subagent turns into the main file (`isSidechain: true`).
    pub sidechains: bool,
    /// Typical tool result size in bytes (the long tail goes 8x and more).
    pub result_bytes: usize,
}

impl Shape {
    pub fn new(seed: u64, target_bytes: usize, segments: usize) -> Self {
        Shape {
            seed,
            target_bytes,
            segments,
            sidechains: true,
            result_bytes: 3_000,
        }
    }
}

/// What [`realistic`] wrote.
#[derive(Clone, Debug, Default)]
pub struct Written {
    pub bytes: usize,
    pub lines: usize,
    pub session_id: String,
}

struct Session<'a, W: Write> {
    rng: Rng,
    corpus: Corpus,
    out: &'a mut W,
    written: Written,
    sid: String,
    clock: u64,
    last: Option<String>,
    shape: Shape,
}

const CWD: &str = "/Users/dev/projects/claudius";

impl<W: Write> Session<'_, W> {
    fn uuid(&mut self) -> String {
        let a = self.rng.next_u64();
        let b = self.rng.next_u64();
        format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xfff,
            0x8000 | (b >> 48) & 0x3fff,
            b & 0xffff_ffff_ffff
        )
    }
    fn id(&mut self, prefix: &str) -> String {
        let mut s = String::from(prefix);
        for _ in 0..24 {
            let c = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
                [self.rng.below(62)];
            s.push(c as char);
        }
        s
    }
    fn ts(&mut self) -> String {
        self.clock += self.rng.range(5, 4_000) as u64;
        let ms = 1_764_000_000_000u64 + self.clock;
        let secs = ms / 1000;
        let (d, rem) = (secs / 86_400, secs % 86_400);
        format!(
            "2025-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            11 + (d / 30) % 2,
            1 + d % 28,
            rem / 3600,
            (rem / 60) % 60,
            rem % 60,
            ms % 1000
        )
    }
    fn text(&mut self, len: usize) -> String {
        self.corpus.text(&mut self.rng, len)
    }
    fn emit(&mut self, v: &Value) -> io::Result<()> {
        let line = serde_json::to_string(v).unwrap();
        self.out.write_all(line.as_bytes())?;
        self.out.write_all(b"\n")?;
        self.written.bytes += line.len() + 1;
        self.written.lines += 1;
        Ok(())
    }
    /// The common head of a chain entry, in the CLI's key order.
    fn head(&mut self, parent: Option<&str>, side: Option<&str>) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("parentUuid".into(), json!(parent));
        m.insert("isSidechain".into(), json!(side.is_some()));
        if let Some(agent) = side {
            m.insert("agentId".into(), json!(agent));
        }
        m.insert("userType".into(), json!("external"));
        m.insert("cwd".into(), json!(CWD));
        m.insert("sessionId".into(), json!(self.sid));
        m.insert("version".into(), json!("2.1.312"));
        m.insert("gitBranch".into(), json!("feat/rust-port"));
        m
    }
    fn tail(&mut self, m: &mut Map<String, Value>, uuid: &str) {
        m.insert("uuid".into(), json!(uuid));
        let ts = self.ts();
        m.insert("timestamp".into(), json!(ts));
    }
    /// A main-chain or sidechain entry hanging off `parent`.
    fn entry(
        &mut self,
        ty: &str,
        parent: Option<String>,
        side: Option<&str>,
        body: Map<String, Value>,
    ) -> io::Result<String> {
        let uuid = self.uuid();
        let mut m = self.head(parent.as_deref(), side);
        m.insert("type".into(), json!(ty));
        m.extend(body);
        self.tail(&mut m, &uuid);
        self.emit(&Value::Object(m))?;
        Ok(uuid)
    }
    fn user_text(&mut self, parent: Option<String>, content: Value) -> io::Result<String> {
        let mut b = Map::new();
        b.insert(
            "message".into(),
            json!({"role": "user", "content": content}),
        );
        self.entry("user", parent, None, b)
    }
    fn assistant(
        &mut self,
        parent: Option<String>,
        side: Option<&str>,
        msg_id: &str,
        block: Value,
    ) -> io::Result<String> {
        let usage = json!({
            "input_tokens": self.rng.range(1, 40),
            "cache_creation_input_tokens": self.rng.range(0, 9000),
            "cache_read_input_tokens": self.rng.range(1000, 160_000),
            "output_tokens": self.rng.range(1, 3000),
            "service_tier": "standard"
        });
        let mut b = Map::new();
        b.insert(
            "message".into(),
            json!({
                "id": msg_id,
                "type": "message",
                "role": "assistant",
                "model": "claude-opus-4-5-20251101",
                "content": [block],
                "stop_reason": null,
                "stop_sequence": null,
                "usage": usage
            }),
        );
        let req = self.id("req_");
        b.insert("requestId".into(), json!(req));
        self.entry("assistant", parent, side, b)
    }
    fn progress(
        &mut self,
        parent: &str,
        tool_id: &str,
        data: Value,
        side: Option<&str>,
    ) -> io::Result<String> {
        let mut b = Map::new();
        b.insert("data".into(), data);
        b.insert("toolUseID".into(), json!(tool_id));
        b.insert("parentToolUseID".into(), json!(tool_id));
        self.entry("progress", Some(parent.to_owned()), side, b)
    }
    fn snapshot(&mut self, message_id: &str) -> io::Result<()> {
        let ts = self.ts();
        let mut backups = Map::new();
        for i in 0..self.rng.range(0, 6) {
            backups.insert(
                format!("src/module_{i}.rs"),
                json!({"backupFileName": format!("{:016x}@v{}", self.rng.next_u64(), i + 1), "version": i + 1, "backupTime": ts}),
            );
        }
        self.emit(&json!({
            "type": "file-history-snapshot",
            "messageId": message_id,
            "snapshot": {"messageId": message_id, "trackedFileBackups": backups, "timestamp": ts},
            "isSnapshotUpdate": false
        }))
    }

    /// One tool round: the split assistant message, its progress lines and
    /// its results. Returns the entry the next one hangs off.
    fn tool_round(&mut self, parent: String, side: Option<&str>) -> io::Result<String> {
        let msg_id = self.id("msg_01");
        let mut last = parent;
        if self.rng.chance(0.6) {
            let n = self.rng.size(800, 6_000);
            let thinking = self.text(n);
            let sig = self.id("Eu").repeat(self.rng.range(8, 30));
            last = self.assistant(
                Some(last),
                side,
                &msg_id,
                json!({"type": "thinking", "thinking": thinking, "signature": sig}),
            )?;
        }
        if self.rng.chance(0.5) {
            let n = self.rng.size(300, 3_000);
            let text = self.text(n);
            last = self.assistant(
                Some(last),
                side,
                &msg_id,
                json!({"type": "text", "text": text}),
            )?;
        }
        let tools = if self.rng.chance(0.75) {
            1
        } else {
            self.rng.range(2, 4)
        };
        let mut uses = Vec::new();
        for _ in 0..tools {
            let tool_id = self.id("toolu_01");
            let name = *self
                .rng
                .pick(&["Read", "Bash", "Edit", "Grep", "Glob", "Write"]);
            let input = match name {
                "Bash" => {
                    json!({"command": format!("cargo test -p claudius-core {}", self.rng.below(99)), "description": "Run the tests"})
                }
                "Edit" | "Write" => {
                    let n = self.rng.size(400, 8_000);
                    let old = self.text(n);
                    let new = self.text(n);
                    json!({"file_path": format!("{CWD}/src/lib.rs"), "old_string": old, "new_string": new})
                }
                _ => json!({"file_path": format!("{CWD}/src/file_{}.rs", self.rng.below(500))}),
            };
            let entry = self.assistant(
                Some(last.clone()),
                side,
                &msg_id,
                json!({"type": "tool_use", "id": tool_id, "name": name, "input": input}),
            )?;
            if self.rng.chance(0.4) {
                let data = json!({"type": "hook_progress", "hookEvent": "PostToolUse", "hookName": format!("PostToolUse:{name}"), "command": "callback"});
                self.progress(&entry, &tool_id, data, side)?;
            }
            uses.push((entry.clone(), tool_id, name));
            last = entry;
        }
        // Results: chained after the last tool_use, or each hanging off its
        // own tool_use entry (the parallel shape the splice re-inserts).
        let hang_off_own = tools > 1 && self.rng.chance(0.5);
        for (entry, tool_id, name) in uses {
            let n = self.rng.size(self.shape.result_bytes, 400_000);
            let content = self.text(n);
            let is_error = self.rng.chance(0.03);
            let tool_use_result = match name {
                "Read" => {
                    json!({"type": "text", "file": {"filePath": format!("{CWD}/src/x.rs"), "content": content, "numLines": n / 40, "startLine": 1, "totalLines": n / 40}})
                }
                "Bash" => {
                    json!({"stdout": content, "stderr": "", "interrupted": false, "isImage": false})
                }
                _ => {
                    json!({"filePath": format!("{CWD}/src/x.rs"), "structuredPatch": [], "userModified": false})
                }
            };
            let mut b = Map::new();
            b.insert(
                "message".into(),
                json!({"role": "user", "content": [{"tool_use_id": tool_id, "type": "tool_result", "content": content, "is_error": is_error}]}),
            );
            b.insert("toolUseResult".into(), tool_use_result);
            b.insert("sourceToolAssistantUUID".into(), json!(entry));
            let parent = if hang_off_own { entry } else { last.clone() };
            let r = self.entry("user", Some(parent), side, b)?;
            last = r;
        }
        Ok(last)
    }

    /// A subagent (Task) run: agent progress lines on the main chain and,
    /// with `sidechains`, the agent's own turns as sidechain entries.
    fn agent_run(&mut self, parent: String) -> io::Result<String> {
        let msg_id = self.id("msg_01");
        let tool_id = self.id("toolu_01");
        let prompt = self.text(600);
        let task = self.assistant(
            Some(parent),
            None,
            &msg_id,
            json!({"type": "tool_use", "id": tool_id, "name": "Task", "input": {"description": "Explore", "prompt": prompt, "subagent_type": "Explore"}}),
        )?;
        let agent = format!("{:08x}", self.rng.next_u64() as u32);
        let steps = self.rng.range(3, 25);
        let mut side_last: Option<String> = None;
        for _ in 0..steps {
            let n = self.rng.size(1_500, 30_000);
            let inner = self.text(n);
            let inner_uuid = self.uuid();
            let ts = self.ts();
            let data = json!({
                "type": "agent_progress",
                "message": {"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": inner}]}, "uuid": inner_uuid, "timestamp": ts},
                "normalizedMessages": [],
                "prompt": "",
                "agentId": agent
            });
            self.progress(&task, &tool_id, data, None)?;
            if self.shape.sidechains {
                let last = match side_last.take() {
                    None => {
                        let mut b = Map::new();
                        b.insert(
                            "message".into(),
                            json!({"role": "user", "content": prompt.clone()}),
                        );
                        self.entry("user", None, Some(&agent), b)?
                    }
                    Some(l) => l,
                };
                side_last = Some(self.tool_round(last, Some(&agent))?);
            }
        }
        let n = self.rng.size(2_000, 20_000);
        let report = self.text(n);
        let mut b = Map::new();
        b.insert(
            "message".into(),
            json!({"role": "user", "content": [{"tool_use_id": tool_id, "type": "tool_result", "content": [{"type": "text", "text": report}]}]}),
        );
        b.insert("toolUseResult".into(), json!({"status": "completed", "prompt": prompt, "agentId": agent, "content": [{"type": "text", "text": report}], "totalDurationMs": self.rng.range(1000, 900_000)}));
        b.insert("sourceToolAssistantUUID".into(), json!(task));
        self.entry("user", Some(task), None, b)
    }

    fn turn(&mut self, parent: Option<String>) -> io::Result<String> {
        let mut last = parent;
        // A slash command: caveat, record, output.
        if self.rng.chance(0.05) {
            let mut b = Map::new();
            b.insert("message".into(), json!({"role": "user", "content": "<local-command-caveat>Caveat: The messages below were generated by the user while running local commands. DO NOT respond to these messages or otherwise consider them in your response unless the user explicitly asks you to.</local-command-caveat>"}));
            b.insert("isMeta".into(), json!(true));
            last = Some(self.entry("user", last, None, b)?);
            last = Some(self.user_text(
                last,
                json!("<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>"),
            )?);
            last = Some(self.user_text(
                last,
                json!("<local-command-stdout>Set model to opus</local-command-stdout>"),
            )?);
        }
        let n = self.rng.size(300, 6_000);
        let prompt = self.text(n);
        let content = if self.rng.chance(0.3) {
            let mut blocks = vec![json!({"type": "text", "text": prompt})];
            if self.rng.chance(0.05) {
                let n = self.rng.size(40_000, 400_000);
                let data = self.id("iVBOR").repeat(n / 30);
                blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}}));
            }
            Value::Array(blocks)
        } else {
            Value::String(prompt)
        };
        let user = self.user_text(last, content)?;
        self.snapshot(&user.clone())?;
        let mut last = user;
        let rounds = self.rng.range(1, 14);
        for _ in 0..rounds {
            last = if self.rng.chance(0.03) {
                self.agent_run(last)?
            } else {
                self.tool_round(last, None)?
            };
            if self.rng.chance(0.03) {
                // A message typed mid-turn, delivered as a queued command.
                let ts = self.ts();
                let n = self.rng.size(200, 2_000);
                let text = self.text(n);
                self.emit(&json!({"type": "queue-operation", "operation": "enqueue", "timestamp": ts, "sessionId": self.sid, "content": text}))?;
                let ts = self.ts();
                self.emit(&json!({"type": "queue-operation", "operation": "remove", "reason": "absorbed_mid_turn", "timestamp": ts, "sessionId": self.sid}))?;
                let mut b = Map::new();
                b.insert(
                    "attachment".into(),
                    json!({"type": "queued_command", "prompt": text, "commandMode": "prompt"}),
                );
                last = self.entry("attachment", Some(last), None, b)?;
            }
            if self.rng.chance(0.08) {
                let n = self.rng.size(500, 8_000);
                let snippet = self.text(n);
                let mut b = Map::new();
                b.insert("attachment".into(), json!({"type": "edited_text_file", "filename": format!("{CWD}/src/lib.rs"), "snippet": snippet}));
                last = self.entry("attachment", Some(last), None, b)?;
            }
        }
        let msg_id = self.id("msg_01");
        let n = self.rng.size(500, 5_000);
        let answer = self.text(n);
        last = self.assistant(
            Some(last),
            None,
            &msg_id,
            json!({"type": "text", "text": answer}),
        )?;
        if self.rng.chance(0.5) {
            let mut b = Map::new();
            b.insert("subtype".into(), json!("turn_duration"));
            b.insert("durationMs".into(), json!(self.rng.range(800, 900_000)));
            b.insert("isMeta".into(), json!(false));
            last = self.entry("system", Some(last), None, b)?;
        }
        if self.rng.chance(0.02) {
            last = self.user_text(Some(last), json!("[Request interrupted by user]"))?;
        }
        if self.rng.chance(0.02) {
            let ts = self.ts();
            self.emit(&json!({"type": "ai-title", "aiTitle": "Port the transcript loader", "sessionId": self.sid, "timestamp": ts}))?;
        }
        Ok(last)
    }

    fn compact(&mut self, before: Option<String>) -> io::Result<String> {
        let mut b = Map::new();
        b.insert("logicalParentUuid".into(), json!(before));
        b.insert("subtype".into(), json!("compact_boundary"));
        b.insert("content".into(), json!("Conversation compacted"));
        b.insert("isMeta".into(), json!(false));
        b.insert("level".into(), json!("info"));
        b.insert(
            "compactMetadata".into(),
            json!({"trigger": "auto", "preTokens": self.rng.range(150_000, 190_000)}),
        );
        let boundary = self.entry("system", None, None, b)?;
        let n = self.rng.size(6_000, 20_000);
        let summary = format!(
            "This session is being continued from a previous conversation that ran out of context. The conversation is summarized below:\n{}",
            self.text(n)
        );
        let mut b = Map::new();
        b.insert(
            "message".into(),
            json!({"role": "user", "content": summary}),
        );
        b.insert("isVisibleInTranscriptOnly".into(), json!(true));
        b.insert("isCompactSummary".into(), json!(true));
        self.entry("user", Some(boundary), None, b)
    }
}

/// Write a realistic session of about `shape.target_bytes` to `out`.
pub fn realistic(shape: &Shape, out: &mut impl Write) -> io::Result<Written> {
    let mut rng = Rng::new(shape.seed);
    let corpus = Corpus::new(&mut rng, 1 << 20);
    let mut s = Session {
        rng,
        corpus,
        out,
        written: Written::default(),
        sid: String::new(),
        clock: 0,
        last: None,
        shape: shape.clone(),
    };
    s.sid = s.uuid();
    s.written.session_id = s.sid.clone();
    let per_segment = shape.target_bytes / shape.segments.max(1);
    let mut last: Option<String> = None;
    let mut branch_points: Vec<String> = Vec::new();
    for seg in 0..shape.segments.max(1) {
        if seg > 0 {
            last = Some(s.compact(last)?);
        }
        let end = per_segment * (seg + 1);
        // At least one turn after each compaction.
        let mut first = true;
        while first || s.written.bytes < end {
            first = false;
            // Now and then the user edits an earlier prompt: the new turn
            // forks off an older entry and the old branch is left behind.
            let parent = if !branch_points.is_empty() && s.rng.chance(0.03) {
                Some(s.rng.pick(&branch_points).clone())
            } else {
                last.clone()
            };
            let l = s.turn(parent)?;
            branch_points.push(l.clone());
            if branch_points.len() > 8 {
                branch_points.remove(0);
            }
            last = Some(l);
        }
        branch_points.clear();
    }
    s.last = last;
    Ok(s.written)
}

// ───────────────────────────────── chaos ─────────────────────────────────

/// A raw JSON object written by hand, so keys can repeat.
struct Obj(Vec<(String, String)>);

impl Obj {
    fn new() -> Self {
        Obj(Vec::new())
    }
    fn raw(&mut self, k: &str, raw: impl Into<String>) {
        self.0.push((k.to_owned(), raw.into()));
    }
    fn val(&mut self, k: &str, v: &Value) {
        self.raw(k, serde_json::to_string(v).unwrap());
    }
    fn text(&self) -> String {
        let body: Vec<String> = self
            .0
            .iter()
            .map(|(k, v)| format!("{}:{v}", serde_json::to_string(k).unwrap()))
            .collect();
        format!("{{{}}}", body.join(","))
    }
}

fn odd_number(rng: &mut Rng) -> &'static str {
    rng.pick(&[
        "1",
        "1.0",
        "1e2",
        "-0",
        "0.5",
        "12345678901234567890",
        "1E-7",
        "-12.50",
    ])
}

const INTERRUPTS: &[&str] = &[
    "[Request interrupted by user]",
    "[Request interrupted by user for tool use]",
    "[Request interrupted: the session ended before this agent finished. Nobody asked it to stop.]",
    "The user doesn't want to take this action right now. STOP what you are doing and wait for the user to tell you how to proceed.",
];

fn chaos_text(rng: &mut Rng) -> String {
    match rng.below(12) {
        0 => format!("{} and more", rng.pick(INTERRUPTS)),
        1 => (*rng.pick(INTERRUPTS)).to_owned(),
        2 => "<command-name>/clear</command-name>".into(),
        3 => "<local-command-stdout>out</local-command-stdout>".into(),
        4 => "<local-command-stderr>err</local-command-stderr>".into(),
        5 => "<local-command-caveat>Caveat</local-command-caveat>".into(),
        6 => " [Request interrupted by user]".into(),
        7 => "caf\u{e9} \u{1f980} \"q\" \\ \t".into(),
        _ => format!("text {}", rng.below(1000)),
    }
}

fn chaos_block(rng: &mut Rng, tools: &[&str]) -> Value {
    let tool = *rng.pick(tools);
    match rng.below(9) {
        0 | 1 => json!({"type": "text", "text": chaos_text(rng)}),
        2 => json!({"type": "tool_use", "id": tool, "name": "Bash", "input": {"command": "ls"}}),
        3 => json!({"type": "tool_result", "tool_use_id": tool, "content": chaos_text(rng)}),
        4 => {
            json!({"type": "tool_result", "tool_use_id": tool, "is_error": true, "content": chaos_text(rng)})
        }
        5 => {
            json!({"type": "tool_result", "tool_use_id": tool, "content": [{"type": "text", "text": "inner"}]})
        }
        6 => json!({"type": "thinking", "thinking": "hmm", "signature": "sig"}),
        7 => json!({"type": "text", "text": 5}),
        _ => rng
            .pick(&[json!(null), json!("block"), json!({"type": 1}), json!({})])
            .clone(),
    }
}

/// A small transcript of random structure, as bytes (it can hold invalid
/// UTF-8). Uuids come from a small pool, so entries share uuids, parents
/// point anywhere (cycles included) and chains fork.
pub fn chaos(seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let n = rng.range(1, 70);
    let pool: Vec<String> = (0..rng.range(2, n + 6)).map(|i| format!("u{i}")).collect();
    let tools = ["t1", "t2", "t3", "t4"];
    let msgs = ["m1", "m2", "m3"];
    let stamps = [
        "2026-01-01T00:00:01Z",
        "2026-01-01T00:00:02Z",
        "2026-01-01T00:00:03Z",
    ];
    let mut out: Vec<u8> = Vec::new();
    if rng.chance(0.05) {
        out.extend_from_slice("\u{feff}".as_bytes());
    }
    let mut prev: Option<String> = None;
    for i in 0..n {
        match rng.below(40) {
            0 => out.extend_from_slice(rng.pick(&[
                &b"{\"type\":\"user\",\"uuid\":\"u1\""[..],
                b"not json",
                b"[1,2,3]",
                b"\"str\"",
                b"{}",
                b"",
                b"   ",
                b"{\"type\":\"user\",\"uuid\":\"u1\",\"x\":1e400}",
                b"{\"type\":\"user\",\"uuid\":\"u2\",\"x\":\"\\ud800\"}",
                b"{\"type\":\"user\",\"uuid\":\"u2\",\"x\":\"\\ud83d\\ude00\"}",
                b"{\"type\":\"user\",\"uuid\":\"u3\"}\x0b",
                b"\x0c\x01 {\"type\":\"user\",\"uuid\":\"u3\",\"parentUuid\":\"u1\",\"message\":{\"content\":\"ctl\"}}",
                b"{\"type\":\"user\",\"uuid\":\"u4\",\"message\":{\"content\":\"bad \xff byte\"}}",
                b"{\"type\":\"user\",\"uuid\":\"u4\",\xff\"message\":{\"content\":\"between\"}}",
            ])),
            1 => {
                // Nesting around serde_json's limit, which V8 doesn't have.
                let depth = rng.range(120, 135);
                let line = format!(
                    "{{\"type\":\"user\",\"uuid\":\"u0\",\"x\":{}1{}}}",
                    "[".repeat(depth),
                    "]".repeat(depth)
                );
                out.extend_from_slice(line.as_bytes());
            }
            _ => {
                let mut o = Obj::new();
                let ty = *rng.pick(&[
                    "user",
                    "user",
                    "user",
                    "assistant",
                    "assistant",
                    "assistant",
                    "progress",
                    "system",
                    "attachment",
                    "attachment",
                    "queue-operation",
                    "summary",
                    "file-history-snapshot",
                ]);
                // Duplicate a key now and then (the later value wins, the
                // first place stays).
                if rng.chance(0.05) {
                    o.val("type", &json!("system"));
                }
                if rng.chance(0.03) {
                    o.raw("10", odd_number(&mut rng));
                }
                match rng.below(25) {
                    0 => {}
                    1 => o.raw("parentUuid", "null"),
                    2 => o.raw("parentUuid", "\"\""),
                    3 => o.raw("parentUuid", "7"),
                    4..=9 => o.val("parentUuid", &json!(rng.pick(&pool))),
                    _ => match &prev {
                        Some(p) => o.val("parentUuid", &json!(p)),
                        None => o.raw("parentUuid", "null"),
                    },
                }
                match rng.below(20) {
                    0 => o.raw("isSidechain", "true"),
                    1 => o.raw("isSidechain", "\"x\""),
                    2 => o.raw("isSidechain", "1"),
                    3 => o.raw("isSidechain", "null"),
                    4 => {}
                    _ => o.raw("isSidechain", "false"),
                }
                if rng.chance(0.05) {
                    o.val("teamName", &json!(rng.pick(&["", "team"])));
                }
                if rng.chance(0.1) {
                    o.val("agentId", &json!(rng.pick(&["a", "b"])));
                }
                o.val("type", &json!(ty));
                if rng.chance(0.15) {
                    let v = rng.pick(&["true", "false", "1", "\"y\"", "0"]);
                    o.raw("isMeta", *v);
                }
                if rng.chance(0.05) {
                    o.raw("isCompactSummary", *rng.pick(&["true", "1"]));
                }
                if rng.chance(0.03) {
                    o.raw("isVisibleInTranscriptOnly", "true");
                }
                if rng.chance(0.03) {
                    o.raw("interruptedByShutdown", *rng.pick(&["true", "1"]));
                }
                if rng.chance(0.03) {
                    o.val(
                        "toolDenialUnanswered",
                        &json!(rng.pick(&["stream-closed", "other"])),
                    );
                }
                if rng.chance(0.05) {
                    o.raw("promptSource", *rng.pick(&["\"x\"", "null"]));
                }
                if rng.chance(0.1) {
                    let origin = match rng.below(7) {
                        0 => json!(null),
                        1 => json!("str"),
                        2 => json!({"kind": "channel"}),
                        3 => json!({"kind": "observer-activity", "extra": 1}),
                        4 => {
                            json!({"kind": "task-notification", "runId": "run-1", "subkind": "s", "taskKind": "mcp-task", "x": 1})
                        }
                        5 => json!({"kind": "task-notification", "runId": "bad id"}),
                        _ => json!({"kind": "human"}),
                    };
                    o.val("origin", &origin);
                }
                if rng.chance(0.1) {
                    o.val("sourceToolAssistantUUID", &json!(rng.pick(&pool)));
                }
                if rng.chance(0.03) {
                    o.raw("sessionId", "\"00000000-0000-4000-8000-000000000001\"");
                }
                match ty {
                    "user" | "assistant" if !rng.chance(0.05) => {
                        let content = match rng.below(6) {
                            0 => json!(chaos_text(&mut rng)),
                            1 => json!(5),
                            _ => Value::Array(
                                (0..rng.range(0, 4))
                                    .map(|_| chaos_block(&mut rng, &tools))
                                    .collect(),
                            ),
                        };
                        let mut m = Obj::new();
                        if ty == "assistant" && !rng.chance(0.1) {
                            m.val("id", &json!(rng.pick(&msgs)));
                        }
                        m.val("role", &json!(ty));
                        m.val("content", &content);
                        if rng.chance(0.05) {
                            m.raw("content", "\"dup\"");
                        }
                        if rng.chance(0.05) {
                            m.raw("usage", format!("{{\"n\":{}}}", odd_number(&mut rng)));
                        }
                        o.raw(
                            "message",
                            if rng.chance(0.03) {
                                "\"flat\"".to_owned()
                            } else {
                                m.text()
                            },
                        );
                    }
                    "system" => {
                        if rng.chance(0.5) {
                            o.val("subtype", &json!("compact_boundary"));
                            let meta = if rng.chance(0.5) {
                                let k = rng.range(0, 3);
                                let uuids: Vec<Value> =
                                    (0..k).map(|_| json!(rng.pick(&pool))).collect();
                                let anchor = match rng.below(3) {
                                    0 => json!(null),
                                    1 => json!(3),
                                    _ => json!(rng.pick(&pool)),
                                };
                                json!({"preservedMessages": {"uuids": uuids, "anchorUuid": anchor}})
                            } else {
                                json!({"preservedSegment": {"headUuid": rng.pick(&pool), "anchorUuid": rng.pick(&pool), "tailUuid": rng.pick(&pool)}})
                            };
                            if rng.chance(0.7) {
                                o.val("compactMetadata", &meta);
                            }
                        } else {
                            o.val("subtype", &json!(rng.pick(&["local_command", "turn_duration"])));
                        }
                        o.val("content", &json!("sys"));
                    }
                    "attachment" => {
                        let kind = *rng.pick(&["queued_command", "queued_command", "fork_briefing", "todo"]);
                        let mut a = Obj::new();
                        a.val("type", &json!(kind));
                        match rng.below(4) {
                            0 => a.val("prompt", &json!([{"type": "text", "text": "arr"}])),
                            1 => a.raw("prompt", "5"),
                            _ => a.val("prompt", &json!(chaos_text(&mut rng))),
                        }
                        if rng.chance(0.4) {
                            a.val("source_uuid", &json!(rng.pick(&pool)));
                        }
                        if rng.chance(0.3) {
                            a.val("delivery_id", &json!(rng.pick(&["d1", "d2", ""])));
                        }
                        if rng.chance(0.2) {
                            a.raw("isMeta", "true");
                        }
                        if rng.chance(0.2) {
                            a.val("commandMode", &json!(rng.pick(&["task-notification", "prompt"])));
                        }
                        if rng.chance(0.2) {
                            a.val("runId", &json!(rng.pick(&["run-2", "bad id", ""])));
                        }
                        if rng.chance(0.2) {
                            a.val("origin", &json!({"kind": rng.pick(&["channel", "task-notification", "human"]), "runId": "r1"}));
                        }
                        if rng.chance(0.1) {
                            a.val("forwardedIntent", &json!({"lineage": rng.pick(&["x", ""])}));
                        }
                        if rng.chance(0.05) {
                            a.raw("n", odd_number(&mut rng));
                        }
                        o.raw("attachment", a.text());
                    }
                    "queue-operation" => {
                        o.val("operation", &json!(rng.pick(&["remove", "remove", "enqueue"])));
                        o.val("reason", &json!(rng.pick(&["absorbed_mid_turn", "absorbed_mid_turn", "other"])));
                        match rng.below(4) {
                            0 => o.val("deliveryId", &json!(rng.pick(&["d1", "d2", ""]))),
                            1 => o.raw("deliveryId", "3"),
                            _ => {}
                        }
                        if rng.chance(0.6) {
                            o.val("commandUuid", &json!(rng.pick(&pool)));
                        }
                    }
                    _ => {}
                }
                let uuid = match rng.below(30) {
                    0 => None,
                    1 => {
                        o.raw("uuid", "5");
                        None
                    }
                    _ => {
                        let u = if rng.chance(0.2) {
                            rng.pick(&pool).clone()
                        } else {
                            format!("u{}", pool.len() + i)
                        };
                        o.val("uuid", &json!(u));
                        Some(u)
                    }
                };
                match rng.below(8) {
                    0 => {}
                    1 => o.raw("timestamp", "5"),
                    _ => o.val("timestamp", &json!(rng.pick(&stamps))),
                }
                if rng.chance(0.03) {
                    o.raw("x", "\"bad \u{1}\"".replace('\u{1}', "\\u0001"));
                }
                let mut line = o.text().into_bytes();
                if rng.chance(0.02) {
                    // Invalid UTF-8 inside a string: U+FFFD once decoded.
                    if let Some(p) = line.windows(4).position(|w| w == b"text") {
                        line.insert(p + 1, 0xff);
                    }
                }
                if rng.chance(0.05) {
                    line.splice(0..0, b"  \t".iter().copied());
                }
                out.extend_from_slice(&line);
                if uuid.is_some() {
                    prev = uuid;
                }
            }
        }
        out.extend_from_slice(if rng.chance(0.05) { b"\r\n" } else { b"\n" });
        if rng.chance(0.02) {
            out.push(b'\n');
        }
    }
    if rng.chance(0.2) {
        // Torn or missing last newline.
        out.pop();
    }
    out
}

// ─────────────────────────────── chain ends ───────────────────────────────

/// A small transcript whose rows are well formed but whose tree isn't: rows
/// hang off earlier branches, results come late, compactions (with and
/// without preserved messages) restart the chain, uuids repeat, and message
/// and tool ids are shared by a few rows. Every field that `od`, `Gc` and
/// `xI` (SDK 0.3.358) read to pick, re-parent and repair rows is covered.
pub fn chain_ends(seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed ^ 0xc4a1_ed65);
    let mut seen: Vec<String> = Vec::new();
    let mut calls: Vec<(String, String)> = Vec::new(); // (row, tool id)
    let mut clock = 10usize;
    let mut out = Vec::new();
    for i in 0..rng.range(4, 26) {
        let id = if !seen.is_empty() && rng.chance(0.04) {
            rng.pick(&seen).clone()
        } else {
            format!("e{i}")
        };
        clock += rng.below(3);
        let sec = if rng.chance(0.25) {
            clock.saturating_sub(rng.below(8))
        } else {
            clock
        };
        let mut parent = match rng.below(20) {
            0 => json!(null),
            1 => json!("missing"),
            2..=6 if !seen.is_empty() => json!(rng.pick(&seen)),
            _ => json!(seen.last()),
        };
        let mut m = Map::new();
        let kind = rng.below(20);
        match kind {
            // A tool call.
            0..=4 => {
                let tool = format!("t{}", rng.below(4));
                m.insert("type".into(), json!("assistant"));
                m.insert("message".into(), json!({"id": format!("m{}", rng.below(5)), "role": "assistant", "content": [{"type": "tool_use", "id": tool, "name": "Bash", "input": {}}]}));
                calls.push((id.clone(), tool));
            }
            // A text reply.
            5 | 6 => {
                let msg = match rng.below(12) {
                    0 => json!(""),
                    1 => json!(null),
                    n => json!(format!("m{}", n % 5)),
                };
                m.insert("type".into(), json!("assistant"));
                m.insert("message".into(), json!({"id": msg, "role": "assistant", "content": [{"type": "text", "text": id}]}));
            }
            // A tool result, mostly of an earlier call.
            7..=12 => {
                let (row, tool) = if calls.is_empty() {
                    ("missing".to_owned(), "t0".to_owned())
                } else {
                    rng.pick(&calls).clone()
                };
                if rng.chance(0.7) {
                    parent = json!(row);
                }
                m.insert("type".into(), json!("user"));
                m.insert("message".into(), json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool, "content": "ok"}]}));
                if rng.chance(0.7) {
                    m.insert("sourceToolAssistantUUID".into(), json!(row));
                }
            }
            // A prompt.
            13 | 14 => {
                m.insert("type".into(), json!("user"));
                m.insert("message".into(), json!({"role": "user", "content": id}));
                if rng.chance(0.2) {
                    m.insert("isMeta".into(), json!(true));
                    if rng.chance(0.5) {
                        m.insert(
                            "wakeupText".into(),
                            rng.pick(&[json!("w"), json!(null)]).clone(),
                        );
                    }
                }
            }
            15 | 16 => {
                m.insert("type".into(), json!("system"));
                m.insert("content".into(), json!(id));
                m.insert(
                    "subtype".into(),
                    json!(rng.pick(&["turn_duration", "subagent_file_changes", "informational"])),
                );
            }
            17 => {
                m.insert("type".into(), json!("attachment"));
                m.insert("attachment".into(), json!({"type": rng.pick(&["todo", "queued_command", "fork_briefing"]), "prompt": id}));
            }
            18 => {
                m.insert("type".into(), json!("progress"));
            }
            _ => {
                let picked = |rng: &mut Rng| match seen.is_empty() {
                    true => json!("missing"),
                    false => json!(rng.pick(&seen)),
                };
                let meta = match rng.below(10) {
                    0 => {
                        json!({"preservedMessages": {"anchorUuid": picked(&mut rng), "uuids": []}})
                    }
                    1 => {
                        json!({"preservedMessages": {"anchorUuid": picked(&mut rng), "uuids": [5]}})
                    }
                    2 => {
                        json!({"preservedMessages": {"anchorUuid": picked(&mut rng), "uuids": [picked(&mut rng)]}})
                    }
                    3 => json!({"preservedSegment": {}}),
                    4 => {
                        json!({"preservedSegment": {"headUuid": picked(&mut rng), "anchorUuid": picked(&mut rng), "tailUuid": picked(&mut rng)}})
                    }
                    5 => json!(null),
                    _ => json!({"trigger": "auto"}),
                };
                m.insert("type".into(), json!("system"));
                m.insert("subtype".into(), json!("compact_boundary"));
                m.insert("content".into(), json!(id));
                m.insert("compactMetadata".into(), meta);
                if rng.chance(0.9) {
                    parent = json!(null);
                }
            }
        }
        for (k, v, p) in [
            ("isSidechain", json!(true), 0.04),
            ("teamName", json!("team"), 0.02),
            ("madeBy", json!("model"), if kind < 7 { 0.6 } else { 0.02 }),
            ("rowSource", json!("harness"), 0.06),
            ("promptSource", json!("typed"), 0.04),
        ] {
            if rng.chance(p) {
                m.insert(k.into(), v);
            }
        }
        m.insert("uuid".into(), json!(id));
        if !rng.chance(0.03) {
            m.insert("parentUuid".into(), parent);
        }
        if !rng.chance(0.03) {
            m.insert(
                "timestamp".into(),
                json!(format!("2026-01-01T00:00:{sec:02}.000Z")),
            );
        }
        out.extend_from_slice(Value::Object(m).to_string().as_bytes());
        out.push(b'\n');
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    out
}
