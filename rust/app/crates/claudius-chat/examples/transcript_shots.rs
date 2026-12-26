//! Screenshots of the transcript, light and dark, drawn offscreen by gpui's
//! headless Metal renderer (no window on screen, no Screen Recording grant).
//!
//! `cargo run -p claudius-chat --example transcript_shots -- <out-dir> [prefix]`
//! (from rust/app) writes `<theme>-<scene>.png` at 2x, only the scenes whose
//! name starts with `prefix` when one is given. The `u22e-focus-*` scene
//! moves the keyboard focus onto a card's toggle first, so its ring shows;
//! the `u22c4-focus-*` scenes walk it onto a named control (a thumbnail,
//! "Jump to latest"), whose ring is the outer one. Most `u21c2z1-bash-*`
//! scenes turn the wheel over a `!` command's output first, so it scrolls.
//! macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_a11y::{Ring, probe};
    use claudius_chat::TranscriptView;
    use claudius_chat::cards::{CallStatus, Card};
    use claudius_chat::fixture::{
        CARDS_ROOT, DEMO_START_MS, FixtureTranscripts, golden, parse_log,
    };
    use claudius_chat::rate_limit::Levers;
    use claudius_chat::rows::{AssistantBlock, InlinePart, Pill, Row, UserSegment};
    use claudius_chat::script::{self, LIMIT_RESET_IN, Script};
    use claudius_chat::verbose::Verbose;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, FollowMode, HeadlessAppContext,
        Keystroke, ListOffset, Modifiers, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource,
        TouchPhase, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Setup = fn(&mut TranscriptView, &mut Context<TranscriptView>);

    struct Scene {
        name: &'static str,
        session: &'static str,
        height: f32,
        setup: Setup,
    }

    /// U21j: a resumed session's compaction row (where the earlier
    /// messages are saved), a failed hook with a long stderr (its first
    /// three lines show), and a reply an interrupt cut short.
    fn u21j_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let mut s = Script::new("u21j", t);
        s.event(json!({"type": "ready", "sessionId": "u21j",
            "transcriptPath": "~/.claude/projects/-Users-me-claudius/aaaaaaaa-bbbb-cccc-dddd-000002301b01.jsonl"}));
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "compact_boundary", "uuid": "cb-301",
            "compact_metadata": {"trigger": "auto", "pre_tokens": 182_400, "post_tokens": 14_900}}}));
        s.replay_done();
        s.user("Now add the migration for the new column.");
        s.hook(
            "PreToolUse:Bash",
            "PreToolUse",
            Some("lint-staged: 4 files failed\n  src/rows.rs: no parser could be inferred\n  src/view.rs: no parser could be inferred\n  src/text.rs: no parser could be inferred\n  src/cards.rs: no parser could be inferred\nexit status 2"),
        );
        s.event(json!({"type": "sdk", "at": t + 4000.0, "message": {
            "type": "assistant", "uuid": "a1", "parent_tool_use_id": null, "aborted": true,
            "session_id": "u21j",
            "message": {"id": "msg_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "text",
                    "text": "Let me walk through the migration plan. First, we'll need to update the datab"}]}}}));
        s.lines()
    }

    /// U22f4a1: two conversation resets, one from an earlier day (its time
    /// carries the date) and one from today. Each time reads "· 10:30 AM"
    /// at half opacity, its full time the title (SystemPill.tsx:481-485).
    fn u22f4a1_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let iso = |ms: f64| {
            chrono::DateTime::from_timestamp_millis(ms as i64)
                .expect("a time")
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let mut s = Script::new("u22f4a1", t);
        s.ready();
        s.event(json!({"type": "sdk", "message": {
            "type": "conversation_reset", "uuid": "reset-earlier", "session_id": "u22f4a1",
            "trigger": "clear", "timestamp": iso(t - 2.0 * 86_400_000.0)}}));
        s.replay_done();
        s.user("List the settings files.");
        s.text(
            "msg_R1",
            "Three: `settings.json`, `settings.local.json` and `.mcp.json`.",
        );
        s.event(json!({"type": "sdk", "message": {
            "type": "conversation_reset", "uuid": "reset-today", "session_id": "u22f4a1",
            "trigger": "fresh_session", "timestamp": iso(t + 30.0 * 60_000.0)}}));
        s.lines()
    }

    /// U21p1: two model refusals. The first names the prompt it refused
    /// (`refused_user_message_uuid`), so it offers "Edit & retry"
    /// (SystemPill.tsx:197-219); the second, after a tool's turn, names
    /// none and offers nothing.
    fn u21p1_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let mut s = Script::new("u21p1", t);
        s.ready();
        s.event(json!({"type": "sdk", "message": {
            "type": "user", "uuid": "u-refused", "session_id": "u21p1",
            "message": {"role": "user", "content": [{"type": "text",
                "text": "explain what this file exports: @lib/foo.ts"}]}}}));
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "model_refusal_no_fallback", "uuid": "sys-refusal-1",
            "session_id": "u21p1",
            "content": "The model declined this request.",
            "api_refusal_explanation": "This request may violate the usage policy.",
            "refused_user_message_uuid": "u-refused"}}));
        s.user("List the settings files.");
        s.text(
            "msg_P1",
            "Three: `settings.json`, `settings.local.json` and `.mcp.json`.",
        );
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "model_refusal_fallback", "uuid": "sys-refusal-2",
            "session_id": "u21p1",
            "content": "The model declined to continue; retried on a fallback model."}}));
        s.replay_done();
        s.lines()
    }

    fn source() -> Arc<FixtureTranscripts> {
        let src = FixtureTranscripts::new();
        let t = DEMO_START_MS;
        src.insert("markdown", &script::markdown_turn("markdown", t));
        src.insert("code", &script::code_turn("code", t));
        src.insert("hooks", &script::hooks_turn("hooks", t));
        src.insert("folded", &script::long_turn("folded", t, 12));
        src.insert("pills", &parse_log(golden::PILLS));
        src.insert("cards", &script::tool_cards("cards", t, CARDS_ROOT, false));
        src.insert("parity", &script::parity_turns("parity", t));
        src.insert("math", &script::math_turn("math", t));
        src.insert("lightbox", &lightbox_turn(t));
        src.insert(
            "limits",
            &script::limit_turns("limits", t, serde_json::json!({})),
        );
        src.insert("json-token", &json_token_turn(t));
        src.insert("u21j", &u21j_turn(t));
        src.insert("u22f4a1", &u22f4a1_turn(t));
        src.insert("u21p1", &u21p1_turn(t));
        src.insert("u21c2", &u21c2_turn(t));
        src.insert("u21c2c", &u21c2c_turn(t));
        src.insert("u21c2k", &u21c2k_turn(t));
        src.insert("u21j1", &u21j1_turn(t));
        src.insert("u36c2e", &u36c2e_turn(t));
        src.insert("u36c2i", &u36c2i_turn(t));
        let sixty: Vec<String> = (1..=60).map(|i| format!("line {i}")).collect();
        let sixty = sixty.join("\n");
        src.insert("u21c2z1", &u21c2z1_turn("u21c2z1", t, &sixty, true));
        let wide = format!("{}\nline 1\nline 2", "x".repeat(300));
        src.insert(
            "u21c2z1-wide",
            &u21c2z1_turn("u21c2z1-wide", t, &wide, true),
        );
        src.insert(
            "u21c2z1-pin",
            &u21c2z1_turn("u21c2z1-pin", t, &sixty, false),
        );
        src.insert("u36c2k", &u36c2k_turn(t));
        src.insert("jump", &jump_turns(t));
        src.insert(
            "cards-running",
            &script::tool_cards("cards-running", t, CARDS_ROOT, true),
        );
        let (history, stream) = script::demo("demo", t, 60.0);
        src.insert_streaming("demo", &history, stream.clone());
        src.insert_streaming("streaming", &history, stream);
        // Mid-reply: about half the words in.
        let half = src.remaining("streaming") / 2;
        for _ in 0..half {
            src.advance("streaming");
        }
        Arc::new(src)
    }

    fn expand_hook_failures(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let keys: Vec<String> = view
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) if matches!(s.pill, Pill::HookFailure { .. }) => {
                    Some(format!("pill:{}", s.uuid))
                }
                _ => None,
            })
            .collect();
        for k in keys {
            view.toggle(k, cx);
        }
    }

    /// The cards of the tool calls `ids`, by their toggle key.
    fn card_keys(view: &TranscriptView, ids: &[&str]) -> Vec<String> {
        let mut keys = Vec::new();
        for r in &view.transcript().rows {
            if let Row::Assistant(a) = r {
                for b in &a.blocks {
                    if let AssistantBlock::Tool(t) = b
                        && ids.contains(&t.id.as_str())
                    {
                        keys.push(t.card.key().to_owned());
                    }
                }
            }
        }
        keys
    }

    /// Opens the cards of `ids`, then their `parts` (`{key}/{part}`).
    fn open_cards(
        view: &mut TranscriptView,
        cx: &mut Context<TranscriptView>,
        ids: &[&str],
        parts: &[&str],
    ) {
        for k in card_keys(view, ids) {
            view.toggle(k.clone(), cx);
            for p in parts {
                view.toggle(format!("{k}/{p}"), cx);
            }
        }
    }

    /// A Workflow whose args hold an unbreakable 300-character token and
    /// a run of words (U06f).
    fn json_token_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        let mut s = Script::new("json-token", t);
        s.ready().replay_done();
        s.user("Run the workflow with the long token.");
        s.tool(
            "msg_J1",
            "toolu_W",
            "Workflow",
            serde_json::json!({"script": "export default 1", "args": {
                "token": "a".repeat(300), "words": "word ".repeat(60)}}),
        );
        s.tool_result("toolu_W", "done", false);
        s.result();
        s.lines()
    }

    /// Three turns with long replies (U05m).
    fn jump_turns(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        let mut s = Script::new("jump", t);
        s.ready().replay_done();
        for (n, msg) in ["msg_A", "msg_B", "msg_C"].into_iter().enumerate() {
            s.user(&format!("Prompt number {n} asks for a long reply"));
            let reply: String = (1..=60)
                .map(|i| format!("{i}. Line {i} of reply {n}.\n"))
                .collect();
            s.text(msg, &reply);
            s.result();
        }
        s.lines()
    }

    /// Halfway down the pinned prompt's reply: the prompt sticks.
    fn pinned_scrolled(view: &mut TranscriptView, _: &mut Context<TranscriptView>) {
        if let Some((g, _)) = view.pinned() {
            view.list_state().set_follow_mode(FollowMode::Normal);
            view.list_state().scroll_to(ListOffset {
                item_ix: g.row + 1,
                offset_in_item: px(400.),
            });
        }
    }

    /// [`pinned_scrolled`], then the sticky prompt's click.
    fn pinned_jumped(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        pinned_scrolled(view, cx);
        let uuid = view
            .pinned()
            .and_then(|(g, _)| match &view.transcript().rows[g.row] {
                Row::User(u) => Some(u.uuid.clone()),
                _ => None,
            });
        if let Some(uuid) = uuid {
            view.jump_to_message(&uuid, cx);
        }
    }

    /// Puts row `ix` at the top (and stops following the tail).
    fn scroll_to(view: &TranscriptView, ix: usize) {
        view.list_state().set_follow_mode(FollowMode::Normal);
        view.list_state().scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    }

    /// The pinned prompt's row at the top.
    fn show_pinned(view: &mut TranscriptView, _: &mut Context<TranscriptView>) {
        if let Some((g, _)) = view.pinned() {
            scroll_to(view, g.row);
        }
    }

    /// Timestamps off and the first prompt hovered: its time shows.
    fn hover_first_prompt(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        view.set_show_timestamps(false, cx);
        let key = view.transcript().rows.iter().find_map(|r| match r {
            Row::User(_) => Some(r.key()),
            _ => None,
        });
        if let Some(key) = key {
            view.set_hovered(&key, true, cx);
        }
    }

    /// The compaction's summary open, from the top.
    fn open_compaction(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let key = view.transcript().rows.iter().find_map(|r| match r {
            Row::System(s) if matches!(s.pill, Pill::Compaction { .. }) => {
                Some(format!("pill:{}", s.uuid))
            }
            _ => None,
        });
        if let Some(key) = key {
            view.toggle(key, cx);
        }
        scroll_to(view, 0);
    }

    /// An Opus session on high effort with a Max plan: every chip shows.
    fn rate_limit_levers(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        view.set_levers(
            Levers {
                model: Some("claude-opus-4-5".into()),
                effort: Some("high".into()),
                subscription_type: Some("max".into()),
            },
            cx,
        );
    }

    /// A 640 x 400 PNG (a diagonal gradient with a grid), as base64.
    fn picture_b64() -> String {
        let img = image::RgbImage::from_fn(640, 400, |x, y| {
            if x % 80 == 0 || y % 80 == 0 {
                image::Rgb([255, 255, 255])
            } else {
                let t = (x + y) as f32 / 1040.0;
                image::Rgb([
                    (40.0 + 180.0 * t) as u8,
                    (90.0 + 60.0 * (1.0 - t)) as u8,
                    (200.0 - 120.0 * t) as u8,
                ])
            }
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("a PNG");
        const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in png.chunks(3) {
            let n = c
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= c.len() {
                    B64[(n >> (18 - 6 * i) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        out
    }

    /// U21c2 (`cc-parity-2.1.300-plan-chat-size`): the spec's transcript, a
    /// reply and its ExitPlanMode call, then a drafted report (which keeps
    /// its own size).
    fn u21c2_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let mut s = Script::new("u21c2", t);
        s.ready().replay_done();
        s.user("Plan how to split the settings loader.");
        s.text("msg_P", "Here's the plan.");
        s.tool(
            "msg_P",
            "toolu_plan_300",
            "ExitPlanMode",
            json!({"plan": "## Plan: split the settings loader\n\n1. Move `readSettings` into `lib/server/settings-io.ts`.\n2. Keep the old export as a re-export for one release.\n3. Add a unit test for an empty settings file."}),
        );
        s.tool_result("toolu_plan_300", "User approved the plan.", false);
        s.tool(
            "msg_F",
            "toolu_feedback",
            "SendFeedback",
            json!({"title": "Settings loader", "details": "- **What happened:** the loader read the file twice.\n- **Expected:** one read."}),
        );
        s.lines()
    }

    /// U21c2k: the boxes that scrolled bare, each past its `max-h`: a
    /// system reminder (SystemPill.tsx:290), a compaction summary (:431)
    /// and a tool result that is also wider than its box (ToolCall.tsx:455).
    fn u21c2k_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let sentence =
            "The loader reads three files and merges them in order, so a later file wins. ";
        let mut output = format!("{}\n", "=".repeat(400));
        for i in 1..=40 {
            output.push_str(&format!("test settings::merge::case_{i:02} ... ok\n"));
        }
        let mut s = Script::new("u21c2k", t);
        s.ready().replay_done();
        s.compact_summary(&format!(
            "This session is being continued from a previous conversation that ran out of context.\n\
             Summary:\n{}",
            sentence.repeat(60)
        ));
        s.user(&format!(
            "<system-reminder>\n{}\n</system-reminder>\nRun the settings tests.",
            sentence.repeat(40)
        ));
        s.tool(
            "msg_K",
            "toolu_k",
            "Bash",
            json!({"command": "cargo test -p settings"}),
        );
        s.tool_result("toolu_k", &output, false);
        s.result();
        s.lines()
    }

    /// U21c2k's three boxes open, from the top.
    fn open_thin_boxes(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let pills: Vec<String> = view
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s)
                    if matches!(s.pill, Pill::Compaction { .. } | Pill::Reminder { .. }) =>
                {
                    Some(format!("pill:{}", s.uuid))
                }
                _ => None,
            })
            .collect();
        for k in pills {
            view.toggle(k, cx);
        }
        open_cards(view, cx, &["toolu_k"], &[]);
        scroll_to(view, 0);
    }

    /// U21c2c: a plan and a drafted report long enough to pass their
    /// `max-h-96` (ToolCall.tsx:403, :413): each scrolls in its box.
    fn u21c2c_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let steps: String = (1..=24)
            .map(|i| format!("{i}. Step {i}: move one reader into `lib/server/settings-io.ts` and keep its old export.\n"))
            .collect();
        let notes: String = (1..=24)
            .map(|i| format!("- **Read {i}:** the loader opened the settings file again.\n"))
            .collect();
        let mut s = Script::new("u21c2c", t);
        s.ready().replay_done();
        s.user("Plan how to split the settings loader.");
        s.text("msg_P", "Here's the plan.");
        s.tool(
            "msg_P",
            "toolu_plan_300",
            "ExitPlanMode",
            json!({"plan": format!("## Plan: split the settings loader\n\n{steps}")}),
        );
        s.tool_result("toolu_plan_300", "User approved the plan.", false);
        s.tool(
            "msg_F",
            "toolu_feedback",
            "SendFeedback",
            json!({"title": "Settings loader", "details": notes}),
        );
        s.lines()
    }

    /// U21j1: a failed hook whose stderr is twenty lines (three show, cut
    /// with an ellipsis; opened, the box stops at `max-h-60` and scrolls),
    /// and one whose stderr is a single long line.
    fn u21j1_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        let trace: Vec<String> = (1..=20)
            .map(|i| format!("  at step {i} (hooks/pre-tool-use.sh:{})", 10 + i))
            .collect();
        let mut s = Script::new("u21j1", t);
        s.ready().replay_done();
        s.user("Now add the migration for the new column.");
        s.hook(
            "PreToolUse:Bash",
            "PreToolUse",
            Some(&format!(
                "lint-staged: 20 files failed\n{}",
                trace.join("\n")
            )),
        );
        s.hook(
            "PreToolUse:Edit",
            "PreToolUse",
            Some(&"error: the hook could not find its token in the environment; ".repeat(9)),
        );
        s.text("msg_1", "Both hooks failed before the tool ran.");
        s.result();
        s.lines()
    }

    /// U36c2e, U36c2f: failed hooks whose stderr is a Go trace (its paths
    /// indented by a tab, Chromium's 8 columns, not CoreText's 28 px) and
    /// a Node trace whose long path wraps after its last "-" that fits
    /// (Chromium never breaks after a "/" before a letter; UAX #14 did).
    fn u36c2e_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        let mut s = Script::new("u36c2e", t);
        s.ready().replay_done();
        s.user("Run the hooks against the staging config.");
        s.hook(
            "PreToolUse:Bash",
            "PreToolUse",
            Some(concat!(
                "goroutine 1 [running]:\n",
                "main.main()\n",
                "\t/Users/me/projects/claudius-hooks/pre-tool-use/check_token.go:120 +0x1d\n",
                "main.run(0x1400012c000)\n",
                "\t/Users/me/projects/claudius-hooks/pre-tool-use/main.go:31 +0x44\n",
                "exit status 2",
            )),
        );
        s.hook(
            "PreToolUse:WebFetch",
            "PreToolUse",
            Some(concat!(
                "TypeError: fetch failed\n",
                "    at Object.<anonymous> (/Users/me/projects/claudius-hooks/node_modules/",
                "some-package/dist/lib/deep/path/index.js:120:7)\n",
                "    at process.processTicksAndRejections (node:internal/process/task_queues:95:5)",
            )),
        );
        s.text("msg_1", "Both hooks refused the call.");
        s.result();
        s.lines()
    }

    /// Both cards open, at the automatic chat size.
    fn open_plan(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        open_cards(view, cx, &["toolu_plan_300", "toolu_feedback"], &[]);
    }

    /// The same at the spec's 20 px (Settings → Chat size).
    fn open_plan_at_20(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        open_plan(view, cx);
        view.set_chat_size(
            claudius_theme::chat::ChatSize {
                col_rem: None,
                col_full: false,
                text_px: Some(20.),
            },
            cx,
        );
    }

    /// A prompt with a screenshot attached, and a reply.
    fn lightbox_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        let mut s = Script::new("lightbox", t);
        s.ready().replay_done();
        s.user_with_image(
            "The grid in this mockup ",
            &picture_b64(),
            " is off by a pixel at the bottom - can you see why?",
        );
        s.text(
            "msg_Z",
            "The last row of cells is clipped by the container's `overflow: hidden`.",
        );
        s.result();
        s.lines()
    }

    /// U36c2i: the `pre` boxes with tabs and a long path: a compaction
    /// summary (SystemPill.tsx:431), a system reminder (:290), a `!`
    /// command's output (UserMessage.tsx:374), all `white-space:
    /// pre-wrap`, and a Bash call's result (ToolCall.tsx:455, `white-space:
    /// pre`). Each tab goes to Chromium's `tab-size: 8` stop, and the path
    /// stays whole (no break after a `/`).
    fn u36c2i_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        use serde_json::json;
        let table = concat!(
            "name\tsize\tmodified\n",
            "README.md\t4\t2026-12-01\n",
            "src\t-\t2026-12-17\n",
            "Cargo.toml\t1\t2026-12-02\n",
        );
        let path = concat!(
            "/Users/me/projects/claudius/node_modules/some_package/dist/lib/",
            "deep/path/to/the/module/index.js:120:7",
        );
        let mut s = Script::new("u36c2i", t);
        s.ready().replay_done();
        s.compact_summary(&format!("Summary:\n{table}Files:\n\t{path}"));
        s.user(&format!(
            "<system-reminder>\nThe user opened:\n\t{path}\n{table}</system-reminder>\nList the files."
        ));
        s.user(&format!(
            "<bash-input>ls -l</bash-input><bash-stdout>{table}  at {path}\n</bash-stdout><bash-stderr></bash-stderr>"
        ));
        s.tool("msg_L", "toolu_ls", "Bash", json!({"command": "ls -l"}));
        s.tool_result("toolu_ls", table, false);
        s.result();
        s.lines()
    }

    /// U21c2z1: a `!` command's long output (UserMessage.tsx:372, `max-h-80
    /// overflow-auto scroll-thin` in the `overflow-hidden rounded-lg border`
    /// box), then (`later`) a reply and a later prompt, so the box is in
    /// view whole; without them it is the latest prompt, pinned in a
    /// `max-h-[20vh]` scroller that cuts it.
    fn u21c2z1_turn(
        session: &str,
        t: f64,
        stdout: &str,
        later: bool,
    ) -> Vec<claudius_chat::fixture::EventLine> {
        let mut s = Script::new(session, t);
        s.ready().replay_done();
        s.user(&format!(
            "<bash-input>seq 60</bash-input><bash-stdout>{stdout}</bash-stdout><bash-stderr></bash-stderr>"
        ));
        if later {
            s.text("msg_1", "The output is above.");
            s.result();
            s.user("Thanks.");
            s.text("msg_2", "You're welcome.");
            s.result();
        }
        s.lines()
    }

    /// U36c2k: paths, a URL, a stack trace and `key=value` text in GPUI's
    /// own wrap (a user message, markdown paragraphs, a list item, a
    /// paragraph with inline code), now broken where Chromium breaks: never
    /// after a "/", ".", ":" or "=" before a letter (UAX #14 broke after
    /// each "/").
    fn u36c2k_turn(t: f64) -> Vec<claudius_chat::fixture::EventLine> {
        script::turn(
            "u36c2k",
            t,
            "Why does /Users/me/projects/claudius/rust/app/crates/claudius-chat/src/view/working_view.rs:412:17 panic when the transcript is empty?",
            concat!(
                "The panic comes from /Users/me/projects/claudius/rust/app/crates/claudius-chat/src/view/working_view.rs:412:17 ",
                "when the list is empty; the rule is in https://github.com/anthropics/claude-code/blob/main/docs/line-breaking.md#paths-and-urls today.\n\n",
                "- at render (/Users/me/projects/claudius/node_modules/some-package/dist/lib/deep/path/to/the/module/index.js:120:7)\n",
                "- at check (/Users/me/project/src/file.rs:12:5) with key=value&other=thing;max_tokens=8192,temperature=0.7|top_p=1\n\n",
                "Run `RUST_LOG=debug cargo test -p claudius-chat --test spec_rows` and open ",
                "`~/.claude/projects/-Users-me-claudius/aaaaaaaa-bbbb-cccc-dddd-000002301b01.jsonl` to read the turn.",
            ),
        )
    }

    /// U36c2i's boxes open, from the top.
    fn open_u36c2i(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let pills: Vec<String> = view
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s)
                    if matches!(s.pill, Pill::Compaction { .. } | Pill::Reminder { .. }) =>
                {
                    Some(format!("pill:{}", s.uuid))
                }
                _ => None,
            })
            .collect();
        for k in pills {
            view.toggle(k, cx);
        }
        open_cards(view, cx, &["toolu_ls"], &[]);
        scroll_to(view, 0);
    }

    /// U36c2i's boxes open, each tab and the word after it found (the
    /// highlight runs over the tab to its stop).
    fn find_u36c2i_tabs(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        open_u36c2i(view, cx);
        view.set_find_highlight(
            Some(claudius_chat::FindHighlight {
                query: "\\t[a-z0-9-]+".into(),
                match_case: true,
                use_regex: true,
                current_uuid: None,
                current_occurrence: 0,
            }),
            cx,
        );
    }

    /// The first attached image, opened in the lightbox.
    fn open_lightbox(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let found = view.transcript().rows.iter().find_map(|r| match r {
            Row::User(u) => u.body.iter().find_map(|s| match s {
                UserSegment::Images { parts } => parts.iter().find_map(|p| match p {
                    InlinePart::Image(t) => Some((u.uuid.clone(), t.clone())),
                    InlinePart::Text(_) => None,
                }),
                _ => None,
            }),
            _ => None,
        });
        if let Some((uuid, thumb)) = found {
            view.open_lightbox(&uuid, thumb, cx);
        }
    }

    /// The hard stop 1 h 23 m 5 s before its reset, auto-continue on.
    fn limits_counting(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        view.set_auto_continue(true, cx);
        view.set_now(
            DEMO_START_MS + (LIMIT_RESET_IN - (3600.0 + 23.0 * 60.0 + 5.0)) * 1000.0,
            cx,
        );
    }

    /// The running call's clock at 1m 23s.
    fn running_at_83s(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        let since = view.transcript().rows.iter().find_map(|r| match r {
            Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Call(c) => match c.status {
                        CallStatus::Running { since, .. } => since,
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        });
        if let Some(since) = since {
            view.set_now(since + 83_000.0, cx);
        }
    }

    fn scenes() -> Vec<Scene> {
        vec![
            // U21c2z1: the `!` command's output at rest, its thumbs at the
            // start of their tracks (the sideways one on the box's
            // bottom-left curve).
            Scene {
                name: "u21c2z1-bash-rest",
                session: "u21c2z1",
                height: 800.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21c2z1-bash-wide",
                session: "u21c2z1-wide",
                height: 800.,
                setup: |_, _| {},
            },
            Scene {
                name: "markdown",
                session: "markdown",
                height: 1040.,
                setup: |_, _| {},
            },
            Scene {
                name: "code",
                session: "code",
                height: 900.,
                setup: |_, _| {},
            },
            Scene {
                name: "streaming",
                session: "streaming",
                height: 900.,
                setup: |_, _| {},
            },
            Scene {
                name: "system-hooks",
                session: "hooks",
                height: 700.,
                setup: expand_hook_failures,
            },
            Scene {
                name: "system-hooks-collapsed",
                session: "hooks",
                height: 700.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21j-rows",
                session: "u21j",
                height: 500.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21j-rows-open",
                session: "u21j",
                height: 500.,
                setup: expand_hook_failures,
            },
            Scene {
                name: "u22f4a1-resets",
                session: "u22f4a1",
                height: 400.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21p1-refusal",
                session: "u21p1",
                height: 420.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21c2c-capped",
                session: "u21c2c",
                height: 1200.,
                setup: open_plan,
            },
            Scene {
                name: "u21c2k-thin-boxes",
                session: "u21c2k",
                height: 1300.,
                setup: open_thin_boxes,
            },
            Scene {
                name: "u21j1-reason",
                session: "u21j1",
                height: 520.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21j1-reason-open",
                session: "u21j1",
                height: 760.,
                setup: expand_hook_failures,
            },
            Scene {
                name: "u36c2e-reason",
                session: "u36c2e",
                height: 520.,
                setup: |_, _| {},
            },
            Scene {
                name: "u36c2e-reason-open",
                session: "u36c2e",
                height: 640.,
                setup: expand_hook_failures,
            },
            Scene {
                name: "u36c2i-pre-tabs",
                session: "u36c2i",
                height: 1000.,
                setup: open_u36c2i,
            },
            Scene {
                name: "u36c2i-pre-tabs-find",
                session: "u36c2i",
                height: 1000.,
                setup: find_u36c2i_tabs,
            },
            Scene {
                name: "u36c2k-paths",
                session: "u36c2k",
                height: 560.,
                setup: |_, _| {},
            },
            Scene {
                name: "u21c2-plan-auto",
                session: "u21c2",
                height: 900.,
                setup: open_plan,
            },
            Scene {
                name: "u21c2-plan-20px",
                session: "u21c2",
                height: 900.,
                setup: open_plan_at_20,
            },
            Scene {
                name: "system-pills",
                session: "pills",
                height: 900.,
                setup: |_, _| {},
            },
            Scene {
                name: "folded",
                session: "folded",
                height: 900.,
                setup: |_, _| {},
            },
            Scene {
                name: "verbose",
                session: "demo",
                height: 1400.,
                setup: |v, cx| v.set_verbose(Verbose::UltraVerbose, cx),
            },
            Scene {
                name: "cards-collapsed",
                session: "cards",
                height: 1000.,
                setup: |_, _| {},
            },
            Scene {
                name: "cards-expanded",
                session: "cards",
                height: 2300.,
                // The long Bash, the Edit, and the Task with its trail and
                // report.
                setup: |v, cx| {
                    open_cards(v, cx, &["toolu_C04", "toolu_C05"], &[]);
                    open_cards(v, cx, &["toolu_C10"], &["returned"]);
                },
            },
            Scene {
                name: "cards-workflow",
                session: "cards",
                height: 1500.,
                setup: |v, cx| {
                    open_cards(v, cx, &["toolu_C11", "toolu_C12", "toolu_C14"], &["args"])
                },
            },
            Scene {
                name: "cards-running",
                session: "cards-running",
                height: 700.,
                setup: running_at_83s,
            },
            Scene {
                name: "parity-sticky-prompt",
                session: "parity",
                height: 600.,
                setup: |_, _| {},
            },
            Scene {
                name: "parity-hover-stamp",
                session: "code",
                height: 700.,
                setup: hover_first_prompt,
            },
            Scene {
                name: "parity-thumbnail",
                session: "parity",
                height: 600.,
                setup: show_pinned,
            },
            Scene {
                name: "parity-peer-row",
                session: "parity",
                height: 700.,
                setup: |v, _| scroll_to(v, 0),
            },
            Scene {
                name: "parity-compaction-tools",
                session: "parity",
                height: 900.,
                setup: open_compaction,
            },
            Scene {
                name: "parity-rate-limit",
                session: "parity",
                height: 800.,
                setup: rate_limit_levers,
            },
            Scene {
                name: "math",
                session: "math",
                height: 1000.,
                setup: |_, _| {},
            },
            Scene {
                name: "lightbox",
                session: "lightbox",
                height: 700.,
                setup: open_lightbox,
            },
            Scene {
                name: "limits-rate-limit-panel",
                session: "limits",
                height: 1000.,
                setup: limits_counting,
            },
            Scene {
                name: "limits-high-demand",
                session: "limits",
                height: 420.,
                setup: limits_counting,
            },
            Scene {
                name: "u06f-json-long-token",
                session: "json-token",
                height: 560.,
                setup: |v, cx| open_cards(v, cx, &["toolu_W"], &["args"]),
            },
            Scene {
                name: "u05m-pinned-before-jump",
                session: "jump",
                height: 600.,
                setup: pinned_scrolled,
            },
            Scene {
                name: "u05m-pinned-after-jump",
                session: "jump",
                height: 600.,
                setup: pinned_jumped,
            },
            Scene {
                name: "cards-failed",
                session: "cards",
                height: 900.,
                setup: |v, cx| open_cards(v, cx, &["toolu_C15", "toolu_C16", "toolu_C19"], &[]),
            },
        ]
    }

    /// Where a scene puts the keyboard focus.
    #[derive(Clone, Copy)]
    enum Focus {
        Nowhere,
        /// `n` tab stops from the end (Shift-Tab's order).
        Back(usize),
        /// The `n`th tab stop (Tab's order).
        Fwd(usize),
        /// On the control whose element id starts with this: Shift-Tab
        /// until its outer ring is drawn.
        On(&'static str),
        /// Nowhere; the wheel turned (dx, dy) px over the `!` command's
        /// output, which scrolls.
        Wheel(f32, f32),
    }

    /// The top of the list, away from the tail: "Jump to latest" shows.
    fn scrolled_up(view: &mut TranscriptView, _: &mut Context<TranscriptView>) {
        scroll_to(view, 0);
    }

    /// U22e and U22c4: scenes with the keyboard focus on a control, so its
    /// accent ring shows: a card's toggle (the inset ring), and the two
    /// controls with the outer ring, a prompt's thumbnail and "Jump to
    /// latest".
    fn focus_scenes() -> Vec<(Scene, Focus)> {
        let bash = |name, session, dx, dy| {
            (
                Scene {
                    name,
                    session,
                    height: 800.,
                    setup: |_, _| {},
                },
                Focus::Wheel(dx, dy),
            )
        };
        vec![
            // U21c2z1: the output's thumb mid-track, at the end of its track
            // (on the box's bottom-right curve), the sideways one at its
            // end; and the box as the pinned prompt, cut by its scroller,
            // the thumb across the cut and at its end, under it.
            bash("u21c2z1-bash-mid", "u21c2z1", 0., -300.),
            bash("u21c2z1-bash-end", "u21c2z1", 0., -100_000.),
            bash("u21c2z1-bash-wide-end", "u21c2z1-wide", -100_000., 0.),
            bash("u21c2z1-bash-pinned-across", "u21c2z1-pin", 0., -200.),
            bash("u21c2z1-bash-pinned-end", "u21c2z1-pin", 0., -100_000.),
            (
                Scene {
                    name: "u22e-focus-card-toggle",
                    session: "cards",
                    height: 1000.,
                    setup: |_, _| {},
                },
                // Past the pinned prompt's Copy and Rewind here (U22e1),
                // the last two stops (its copy over the list paints last).
                Focus::Back(4),
            ),
            (
                Scene {
                    name: "u22c4-focus-thumb",
                    session: "lightbox",
                    height: 420.,
                    setup: |_, _| {},
                },
                Focus::On("thumb-"),
            ),
            // U22e1: the lightbox's X (its last tab stop), a hit panel's
            // link and Cancel, a rate-limit pill's chip.
            (
                Scene {
                    name: "u22e1-focus-lightbox-close",
                    session: "lightbox",
                    height: 700.,
                    setup: open_lightbox,
                },
                Focus::Back(1),
            ),
            (
                Scene {
                    name: "u22e1-focus-hit-cancel",
                    session: "limits",
                    height: 1000.,
                    setup: limits_counting,
                },
                Focus::Fwd(5),
            ),
            (
                Scene {
                    name: "u22e1-focus-hit-link",
                    session: "limits",
                    height: 1000.,
                    setup: limits_counting,
                },
                Focus::Fwd(6),
            ),
            (
                Scene {
                    name: "u22e1-focus-pill-chip",
                    session: "parity",
                    height: 800.,
                    setup: rate_limit_levers,
                },
                Focus::Back(5),
            ),
            (
                Scene {
                    name: "u22c4-focus-jump",
                    session: "jump",
                    height: 420.,
                    setup: scrolled_up,
                },
                Focus::On("jump-to-latest"),
            ),
        ]
    }

    /// Shift-Tab `n` times, as the keyboard.
    fn shift_tab(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        n: usize,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..n {
                window.focus_prev(cx);
            }
            // A key no one binds: the keyboard is the last input, so
            // `focus_visible` (the ring) applies.
            window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
        })?;
        draw(cx, handle)
    }

    /// Whether the accent is drawn just left of the control `id`.
    fn ringed(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        theme: ThemeName,
        id: &str,
    ) -> anyhow::Result<bool> {
        let at = cx.update_window(handle, |_, window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.path.last().is_some_and(|last| last.starts_with(id)))
                .find_map(|s| s.bounds)
        })?;
        let Some(at) = at else { return Ok(false) };
        let image = cx.capture_screenshot(handle)?;
        let scale = image.width() as f32 / 900.;
        let (x, y) = (
            f32::from(at.origin.x) - 1.,
            f32::from(at.origin.y) + (f32::from(at.size.height) / 2.).floor(),
        );
        let got = image.get_pixel(((x + 0.5) * scale) as u32, ((y + 0.5) * scale) as u32);
        let want = gpui::Rgba::from(Ring::of(theme).color);
        let byte = |v: f32| (v * 255.).round() as u8;
        Ok([want.r, want.g, want.b]
            .into_iter()
            .zip(got.0)
            .all(|(w, g)| byte(w).abs_diff(g) <= 3))
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // Markdown parses (some in the background) and the list measures.
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        src: &Arc<FixtureTranscripts>,
        out: &Path,
        focus: Focus,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        probe::enable();
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let session = scene.session;
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(900.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| {
                        let mut v = TranscriptView::new(source, session, theme, cx);
                        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                        v
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        cx.update(|cx| view.update(cx, |v, cx| (scene.setup)(v, cx)));
        draw(&mut cx, handle)?;
        match focus {
            Focus::Nowhere => {}
            Focus::Back(n) => shift_tab(&mut cx, handle, n)?,
            Focus::Fwd(n) => {
                cx.update_window(handle, |_, window, cx| {
                    for _ in 0..n {
                        window.focus_next(cx);
                    }
                    window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
                })?;
                draw(&mut cx, handle)?;
            }
            Focus::On(id) => {
                let mut found = false;
                for _ in 0..40 {
                    shift_tab(&mut cx, handle, 1)?;
                    if ringed(&mut cx, handle, theme, id)? {
                        found = true;
                        break;
                    }
                }
                anyhow::ensure!(found, "{}: {id:?} never showed its ring", scene.name);
            }
            Focus::Wheel(dx, dy) => {
                let header = cx.update_window(handle, |_, window, _| {
                    probe::all(window)
                        .into_iter()
                        .filter(|s| {
                            s.path.last().is_some_and(|last| {
                                last.starts_with("bash-") && !last.starts_with("bash-output")
                            })
                        })
                        .find_map(|s| s.bounds)
                })?;
                let header = header
                    .ok_or_else(|| anyhow::anyhow!("{}: no `!` command drawn", scene.name))?;
                cx.update_window(handle, |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(header.left() + px(40.), header.bottom() + px(40.)),
                            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                            modifiers: Modifiers::default(),
                            touch_phase: TouchPhase::Moved,
                            source: ScrollSource::Pointer,
                        }),
                        cx,
                    );
                })?;
                draw(&mut cx, handle)?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: shots <out-dir>"))?;
        let only = std::env::args().nth(2).unwrap_or_default();
        std::fs::create_dir_all(&out)?;
        let src = source();
        for theme in [ThemeName::Light, ThemeName::Dark] {
            let all = scenes()
                .into_iter()
                .map(|s| (s, Focus::Nowhere))
                .chain(focus_scenes());
            for (scene, focus) in all.filter(|(s, _)| s.name.starts_with(&only)) {
                let path = shoot(theme, &scene, &src, &out, focus)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
