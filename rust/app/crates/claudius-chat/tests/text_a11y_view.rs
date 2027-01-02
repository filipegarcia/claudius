//! U22f4: the transcript's text drawn without markdown (thinking bodies,
//! a `!` command's output, the tool cards' plain text, a prompt's text
//! around its thumbnails) and its accessibility nodes, in a headless GPUI
//! window (`TestAppContext`, CoreText).
//!
//! GPUI's headless windows build no accessibility tree (U22a), so what a
//! frame pushes is read from the view's push log
//! ([`TranscriptView::a11y_pushed`], on with
//! [`TranscriptView::set_a11y_always`]): each text's plan, recorded in the
//! prepaint of the element that pushes it, so in the tree order GPUI pushes
//! them, with the element's id path (its row's `row-<key>` in it).
//!
//! - `fixtures/text_a11y_rows.txt`: every row of the card sessions, of a
//!   session with every other kind of text, of one with the transcript's
//!   chrome (U22f4a), of one with every kind of system pill (their own
//!   one-line texts, U22f4a1), and of one with every kind of panel under
//!   a reply (U22f4a2), everything open: the plans pushed under
//!   the row, in order (the markdown blocks' too, U22f, so the order among
//!   them shows), each node's description (its `title`, U22f4c).
//!   `UPDATE_GOLDEN=1` rewrites it; read the diff.
//! - The chrome's other states: the centered notes, a retry's line, the
//!   disconnected line, a hook's reason open or not, a pill's body shut.
//! - The pills' texts that read the clock (a rate limit's reset and
//!   countdown, a reset's time), their `title`s as tooltips, and turning
//!   their nodes on moves nothing (U22f4a1).
//! - The hit panel's texts that read the clock (its reset, countdown and
//!   auto-continue notice), and turning the panels' nodes on moves nothing
//!   (U22f4a2).
//! - Nothing is built while no assistive technology is connected.
//! - A text's nodes are built when its text changes (a streaming thinking
//!   body, a tool's input), not on a redraw.
//! - Turning the nodes on moves nothing.
//! - A stuck prompt's texts are asked for and pushed by its copy alone.
#![cfg(target_os = "macos")]

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use claudius_chat::cards::FileLink;
use claudius_chat::cards::{Card, Details, JsonView};
use claudius_chat::fixture::{self, CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts, ids};
use claudius_chat::markdown::A11yStats;
use claudius_chat::markdown_a11y::Plan;
use claudius_chat::rate_limit;
use claudius_chat::rows::{AssistantBlock, Row, Toggle};
use claudius_chat::script::{self, Script};
use claudius_chat::verbose::Verbose;
use claudius_chat::view::Pushed;
use claudius_chat::view::{message_full_stamp, message_stamp};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::api_retry::ApiRetryState;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{
    CompactStats, DisplayBlock, DisplayMessage, RateLimitHit, RateLimitInfo, Role as Who,
    SystemEntry, SystemEntryKind,
};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Bounds, Entity, FollowMode, ListOffset, Pixels, TestAppContext, VisualTestContext, px, size,
};
use serde_json::json;

fn test_app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
}

fn open<'a, S: TranscriptSource + 'static>(
    cx: &'a mut TestAppContext,
    src: &Arc<S>,
    session: &str,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let session = session.to_owned();
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, session, ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(900.), px(1400.)));
    view.update(vcx, |v, cx| {
        v.set_now(DEMO_START_MS + 9e6, cx);
        v.set_verbose(Verbose::UltraVerbose, cx);
        // The working row's tip: the first, each run.
        v.set_tip_rng(Box::new(|| 0.));
        // A workspace for the texts session's HTML preview (the cards'
        // paths stay text, not links, elsewhere).
        if v.session_id() == "texts" {
            let link = FileLink {
                workspace_id: "w".into(),
                cwd: CARDS_ROOT.into(),
            };
            v.set_file_link(Some(link), cx);
        }
    });
    draw(vcx);
    (view, vcx)
}

/// A `!` command with output on both streams, one with none, a prompt
/// with an image between its texts, a reply with an empty thinking block
/// (its note) and one with a body; then the cards' texts `tool_cards`
/// lacks: a drafted report, the Staged / background / files badges, an
/// HTML preview, a failed Task with its subagent's prompt and a running
/// one with none yet, a running Workflow's summary and a failed one's
/// error, a goal still being proposed.
fn texts_session(id: &str) -> Vec<EventLine> {
    let mut s = Script::new(id, DEMO_START_MS);
    s.ready().replay_done();
    s.user(
        "<bash-input>ls -la</bash-input>\n<bash-stdout>total 0\ndrwxr-xr-x  2 me  staff  64 .</bash-stdout><bash-stderr>ls: .git: Permission denied</bash-stderr>",
    );
    s.user("<bash-input>true</bash-input>\n<bash-stdout></bash-stdout><bash-stderr></bash-stderr>");
    s.user_with_image("See ", script::THUMB_PNG_B64, " please, then the next one.");
    s.running(true);
    s.thinking("msg_T1", "");
    s.text("msg_T1", "Looking.");
    s.thinking(
        "msg_T2",
        "The image is a 1x1 PNG.\nNothing in it but one pixel.",
    );
    s.text("msg_T2", "It's a single pixel.");
    s.result();
    s.tool(
        "msg_T3",
        "toolu_F1",
        "SendFeedback",
        json!({"title": "The tabs flicker", "details": "On every switch."}),
    );
    s.tool_result("toolu_F1", "Drafted.", false);
    s.tool(
        "msg_T3",
        "toolu_W1",
        "Write",
        json!({"file_path": format!("{CARDS_ROOT}/notes.html"), "content": "<p>hi</p>"}),
    );
    s.tool_result_with(
        "toolu_W1",
        "Held for review.",
        false,
        json!({"tool_use_result": {"staged": true}}),
    );
    s.tool(
        "msg_T3",
        "toolu_B2",
        "Bash",
        json!({"command": "sleep 60", "description": "Wait"}),
    );
    s.tool_result_with(
        "toolu_B2",
        "Moved to the background.",
        false,
        json!({"tool_use_result": {"detachedToolCall": true}}),
    );
    s.tool(
        "msg_T3",
        "toolu_M1",
        "mcp__files__export",
        json!({"format": "md"}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "m1", "tool_use_id": "toolu_M1", "description": "Export", "task_type": "mcp_task"}),
    );
    s.task_event(
        "task_notification",
        json!({"task_id": "m1", "tool_use_id": "toolu_M1", "status": "completed",
               "resource_links": [{"uri": "file:///tmp/notes.md", "name": "notes.md"},
                                  {"uri": "file:///tmp/diagram.png", "name": "diagram.png"}]}),
    );
    s.tool_result("toolu_M1", "Exported two files.", false);
    s.tool(
        "msg_T3",
        "toolu_K1",
        "Task",
        json!({"subagent_type": "Explore", "description": "Find the tabs", "prompt": "Find the tabs."}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "k1", "tool_use_id": "toolu_K1", "description": "Find the tabs"}),
    );
    s.event(json!({"type": "sdk", "message": {"type": "user",
        "message": {"role": "user", "content": "Find the tabs."},
        "parent_tool_use_id": "toolu_K1", "uuid": "u-sub1", "session_id": id}}));
    s.task_event(
        "task_updated",
        json!({"task_id": "k1", "patch": {"status": "failed", "error": "The subagent hit its turn limit."}}),
    );
    s.tool(
        "msg_T3",
        "toolu_V1",
        "Workflow",
        json!({"script": "export default 1", "description": "Port the tabs"}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "v1", "tool_use_id": "toolu_V1", "description": "Port the tabs",
               "task_type": "local_workflow", "workflow_name": "port-tabs"}),
    );
    s.task_event(
        "task_progress",
        json!({"task_id": "v1", "summary": "Porting the tab strip"}),
    );
    s.tool(
        "msg_T3",
        "toolu_V2",
        "Workflow",
        json!({"script": "export default 2"}),
    );
    s.tool_result("toolu_V2", "The script threw: no phases.", true);
    s.tool(
        "msg_T3",
        "toolu_W2",
        "Write",
        json!({"file_path": format!("{CARDS_ROOT}/page.html"), "content": "<p>page</p>"}),
    );
    s.tool_result("toolu_W2", "File created successfully.", false);
    s.tool(
        "msg_T3",
        "toolu_K2",
        "Task",
        json!({"subagent_type": "Explore", "description": "Wait", "prompt": "Wait."}),
    );
    s.tool("msg_T3", "toolu_G1", "ProposeGoal", json!({}));
    s.lines()
}

/// One session's state, which a test changes ([`StateSource::set`]).
struct StateSource {
    state: Mutex<ChatState>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
}

impl StateSource {
    fn new(state: ChatState) -> Arc<StateSource> {
        Arc::new(StateSource {
            state: Mutex::new(state),
            subscribers: Mutex::new(Vec::new()),
        })
    }

    fn set(&self, f: impl FnOnce(&mut ChatState)) {
        f(&mut self.state.lock().unwrap());
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "chrome".into(),
            });
        }
    }
}

impl TranscriptSource for StateSource {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.state.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn fetch(&self, _: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        None
    }
}

fn message(uuid: &str, who: Who, text: &str, at: f64) -> DisplayMessage {
    let mut m = DisplayMessage::new(uuid, who, vec![DisplayBlock::text(text)]);
    m.created_at = Some(DEMO_START_MS + at);
    m
}

/// The transcript's chrome (U22f4a): older messages above; a prompt sent
/// as the goal and a reply an interrupt cut short, a reminder under it; a
/// suggested prompt and a reply that ended in an error, a failed hook
/// with its stderr and a compaction with its tools line under it; a
/// prompt and its reply streaming, the working row under them.
fn chrome_state() -> ChatState {
    let mut s = ChatState::new("chrome");
    s.replaying = false;
    s.has_more_above = Some(serde_json::Value::Bool(true));
    let mut aborted = message("a1", Who::Assistant, "Shipping the", 2_000.);
    aborted.aborted = Some(true);
    let mut failed = message("a2", Who::Assistant, "The API failed.", 4_000.);
    failed.error_tag = Some("server_error".into());
    let mut streaming = message("a3", Who::Assistant, "Working on", 6_000.);
    streaming.streaming = Some(true);
    s.messages = vec![
        message("u1", Who::User, "Ship the goal.", 1_000.),
        aborted,
        message("u2", Who::User, "Try the suggestion.", 3_000.),
        failed,
        message("u3", Who::User, "Keep going.", 5_000.),
        streaming,
    ]
    .into_iter()
    .map(Arc::new)
    .collect();
    s.goal_uuids.insert("u1".into());
    s.suggested_uuids.insert("u2".into());
    let mut reminder = SystemEntry::new("s-reminder", "a1", SystemEntryKind::SystemReminder, "");
    reminder.reminder_body = Some("Remember the tests.\n  Run them first.".into());
    let mut hook = SystemEntry::new(
        "s-hook",
        "a2",
        SystemEntryKind::HookResponse,
        "PreToolUse hook failed",
    );
    hook.hook_failed = Some(true);
    hook.hook_stderr = Some("lint: 3 errors\nsrc/a.ts:1\nsrc/b.ts:2\nsrc/c.ts:3".into());
    let mut compact = SystemEntry::new(
        "s-compact",
        "a2",
        SystemEntryKind::CompactBoundary,
        "Conversation compacted",
    );
    compact.compact_summary = Some(
        "<tools-used-before-summary>Read, Bash</tools-used-before-summary>\nThe user ships.\nTests pass."
            .into(),
    );
    s.system_entries = vec![reminder, hook, compact];
    s.pending = true;
    s
}

/// The reset pill's time in [`pills_state`]'s timed state: a minute
/// before the clock [`open`] sets, so "today" in every zone.
const RESET_TS: &str = "2026-11-26T11:29:00.000Z";

/// The soft warning's rate limit in [`pills_state`]: 82% of the five-hour
/// window, extra usage on; `resets_at` epoch seconds.
fn warning(resets_at: Option<f64>) -> RateLimitInfo {
    RateLimitInfo {
        status: Some("allowed_warning".into()),
        rate_limit_type: Some("five_hour".into()),
        utilization: Some(0.82),
        overage_status: Some("allowed".into()),
        resets_at,
        ..Default::default()
    }
}

/// Every kind of system pill (U22f4a1), under a prompt and its reply: a
/// compaction whose earlier messages aren't loaded here (it has no
/// anchor, so it comes first), a retry repeated three times, a hook's
/// line, a compaction with its stats, a conversation reset, a soft
/// rate-limit warning, a hard stop offering pay-as-you-go with its
/// overage blocked, one that needs credits, one whose credits only an
/// admin can buy, a team's pooled limit, and a refusal. `timed`: the
/// warning resets in two hours, the reset has its time, and a last hard
/// stop has reset a minute ago; their texts read the clock and the local
/// zone, so the golden leaves them out.
fn pills_state(timed: bool) -> ChatState {
    let mut s = ChatState::new("pills");
    s.replaying = false;
    s.session_id = Some("sess-1".into());
    s.transcript_path = Some("/tmp/sess-0.jsonl".into());
    s.messages = vec![
        message("u1", Who::User, "Go on.", 1_000.),
        message("a1", Who::Assistant, "Going.", 2_000.),
    ]
    .into_iter()
    .map(Arc::new)
    .collect();
    let earlier = SystemEntry::new(
        "s-earlier",
        "",
        SystemEntryKind::CompactBoundary,
        "Conversation compacted",
    );
    let mut retry = SystemEntry::new(
        "s-retry",
        "a1",
        SystemEntryKind::ApiRetry,
        "Retrying the API request",
    );
    retry.count = Some(3.);
    retry.detail = Some("attempt 2 of 10".into());
    let mut hook = SystemEntry::new(
        "s-hook-ok",
        "a1",
        SystemEntryKind::HookResponse,
        "SessionStart hook",
    );
    hook.detail = Some("exit 0".into());
    let mut compacted = SystemEntry::new(
        "s-compacted",
        "a1",
        SystemEntryKind::CompactBoundary,
        "Conversation compacted",
    );
    compacted.compact_stats = Some(CompactStats {
        pre_tokens: Some(12_000.),
        post_tokens: Some(3_000.),
        duration_ms: Some(4_200.),
        trigger: None,
    });
    compacted.detail = Some("manual".into());
    let mut reset = SystemEntry::new(
        "s-reset",
        "a1",
        SystemEntryKind::ConversationReset,
        "Conversation reset",
    );
    reset.detail = Some("by /clear".into());
    let mut warn = SystemEntry::new("s-warn", "a1", SystemEntryKind::RateLimit, "");
    let now_s = (DEMO_START_MS + 9e6) / 1000.;
    warn.rate_limit = Some(warning(timed.then_some(now_s + 7_200.)));
    let mut hit = SystemEntry::new("s-hit", "a1", SystemEntryKind::RateLimit, "");
    hit.rate_limit = Some(RateLimitInfo {
        status: Some("rejected".into()),
        rate_limit_type: Some("seven_day".into()),
        overage_status: Some("allowed".into()),
        overage_disabled_reason: Some("out_of_credits".into()),
        ..Default::default()
    });
    let mut credits = SystemEntry::new("s-credits", "a1", SystemEntryKind::RateLimit, "");
    credits.rate_limit = Some(RateLimitInfo {
        status: Some("rejected".into()),
        rate_limit_type: Some("seven_day_opus".into()),
        error_code: Some("credits_required".into()),
        ..Default::default()
    });
    let mut admin = SystemEntry::new("s-admin", "a1", SystemEntryKind::RateLimit, "");
    admin.rate_limit = Some(RateLimitInfo {
        status: Some("rejected".into()),
        rate_limit_type: Some("overage".into()),
        error_code: Some("credits_required".into()),
        can_user_purchase_credits: Some(false),
        ..Default::default()
    });
    let mut pool = SystemEntry::new("s-pool", "a1", SystemEntryKind::RateLimit, "");
    pool.rate_limit = Some(RateLimitInfo {
        status: Some("rejected".into()),
        rate_limit_type: Some("five_hour".into()),
        limit_scope: Some("group_pool".into()),
        ..Default::default()
    });
    let mut refusal = SystemEntry::new(
        "s-refusal",
        "a1",
        SystemEntryKind::ModelRefusal,
        "Claude declined to answer",
    );
    refusal.detail = Some("The request was flagged.".into());
    if timed {
        reset.ts = Some(RESET_TS.into());
    }
    s.system_entries = vec![
        earlier, retry, hook, compacted, reset, warn, hit, credits, admin, pool, refusal,
    ];
    if timed {
        // A hard stop whose reset has passed: only a note under it.
        let mut was = SystemEntry::new("s-was", "a1", SystemEntryKind::RateLimit, "");
        was.rate_limit = Some(RateLimitInfo {
            status: Some("rejected".into()),
            rate_limit_type: Some("seven_day_sonnet".into()),
            resets_at: Some(now_s - 60.),
            ..Default::default()
        });
        s.system_entries.push(was);
    }
    s
}

/// The fallback a per-model weekly hit names in [`panels_state`].
const FALLBACK_MODEL: &str = "claude-sonnet-4-5";

/// Every kind of panel under a reply (U22f4a2), each reply's under one
/// prompt: a five-hour hit offering the upgrade links, a model that needs
/// usage credits, a weekly Opus hit that fell back to another model, one
/// that needs credits an admin buys, a team's pooled limit, a Team plan's
/// hit (usage credits), one that can buy credits, a credits-only model
/// whose credits an admin manages, and the Opus high-demand notice.
/// `timed`: the five-hour hit resets in two hours, and a last hit reset a
/// minute ago; their texts read the clock and the local zone, so the
/// golden leaves them out.
fn panels_state(timed: bool) -> ChatState {
    let mut s = ChatState::new("panels");
    s.replaying = false;
    s.session_id = Some("sess-1".into());
    let now_s = (DEMO_START_MS + 9e6) / 1000.;
    let mut messages = vec![message("u1", Who::User, "Go on.", 1_000.)];
    let mut reply = |uuid: &str, text: &str, hit: Option<RateLimitHit>| {
        let mut m = message(uuid, Who::Assistant, text, 2_000.);
        m.rate_limit_hit = hit;
        messages.push(m);
    };
    let hit = |rate_limit_type: &str| RateLimitHit {
        rate_limit_type: Some(rate_limit_type.into()),
        ..Default::default()
    };
    reply(
        "a-hit",
        "You've hit your session limit.",
        Some(RateLimitHit {
            resets_at: timed.then_some(now_s + 7_200.),
            ..hit("five_hour")
        }),
    );
    reply(
        "a-credits",
        "Claude Opus 4.5 requires usage credits.",
        Some(RateLimitHit {
            model_needs_credits: Some("Claude Opus 4.5".into()),
            subscription_type: Some("pro".into()),
            ..Default::default()
        }),
    );
    reply(
        "a-fallback",
        "You've hit your weekly Opus limit.",
        Some(RateLimitHit {
            fallback_model: Some(FALLBACK_MODEL.into()),
            ..hit("seven_day_opus")
        }),
    );
    reply(
        "a-admin",
        "Credits are required.",
        Some(RateLimitHit {
            error_code: Some("credits_required".into()),
            can_user_purchase_credits: Some(false),
            ..hit("overage")
        }),
    );
    reply(
        "a-pool",
        "Your team's limit is used up.",
        Some(RateLimitHit {
            limit_scope: Some("group_pool".into()),
            ..hit("five_hour")
        }),
    );
    reply(
        "a-team",
        "You've hit your weekly limit.",
        Some(RateLimitHit {
            subscription_type: Some("team".into()),
            ..hit("seven_day")
        }),
    );
    reply(
        "a-buy",
        "Credits are required.",
        Some(RateLimitHit {
            error_code: Some("credits_required".into()),
            ..hit("seven_day")
        }),
    );
    reply(
        "a-model-admin",
        "Claude Opus 4.5 requires usage credits.",
        Some(RateLimitHit {
            model_needs_credits: Some("Claude Opus 4.5".into()),
            can_user_purchase_credits: Some(false),
            ..Default::default()
        }),
    );
    if timed {
        reply(
            "a-was",
            "You've hit your weekly Sonnet limit.",
            Some(RateLimitHit {
                resets_at: Some(now_s - 60.),
                ..hit("seven_day_sonnet")
            }),
        );
    }
    let mut demand = message(
        "a-demand",
        Who::Assistant,
        "We are experiencing high demand for Opus 4.",
        3_000.,
    );
    demand.opus_high_demand = Some(true);
    messages.push(demand);
    s.messages = messages.into_iter().map(Arc::new).collect();
    s
}

/// Opens the pills `uuids` (their `▸`).
fn open_pills(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext, uuids: &[&str]) {
    view.update(vcx, |v, cx| {
        for u in uuids {
            v.toggle(Toggle::Pill((*u).to_owned()).key(), cx);
        }
    });
    draw(vcx);
}

/// Opens every `<details>` and every folded JSON dump on the cards, so
/// their texts are drawn.
fn open_details(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) {
    fn details<T>(d: &Option<Details<T>>, out: &mut Vec<String>) {
        if let Some(d) = d
            && d.body.is_none()
        {
            out.push(d.key.clone());
        }
    }
    fn json(d: &Option<Details<JsonView>>, out: &mut Vec<String>) {
        if let Some(Details { body: Some(j), .. }) = d
            && j.collapsed
        {
            out.push(j.key.clone());
        }
    }
    for _ in 0..3 {
        let keys = view.read_with(vcx, |v, _| {
            let mut out = Vec::new();
            for row in &v.transcript().rows {
                let Row::Assistant(m) = row else { continue };
                for b in &m.blocks {
                    let AssistantBlock::Tool(t) = b else { continue };
                    match &t.card {
                        Card::Call(call) => {
                            if let Some(p) = &call.preview
                                && !p.open
                            {
                                out.push(p.key.clone());
                            }
                        }
                        Card::Task(task) => {
                            if let Some(body) = &task.body {
                                details(&body.prompt, &mut out);
                                details(&body.returned, &mut out);
                            }
                        }
                        Card::Workflow(w) => {
                            if let Some(b) = &w.body {
                                details(&b.args, &mut out);
                                details(&b.raw, &mut out);
                                details(&b.script, &mut out);
                                json(&b.args, &mut out);
                                json(&b.raw, &mut out);
                            }
                        }
                        _ => {}
                    }
                }
            }
            out
        });
        if keys.is_empty() {
            return;
        }
        view.update(vcx, |v, cx| {
            for k in keys {
                v.toggle(k, cx);
            }
        });
        draw(vcx);
    }
}

/// The row a push is under: its `row-<key>` (or the stuck prompt's
/// `sticky-m:<uuid>`, inside the copy's own `sticky-…` boxes). Exactly
/// one.
fn row_of(p: &Pushed) -> String {
    let rows: Vec<&String> = p
        .path
        .iter()
        .filter(|s| s.starts_with("row-") || s.starts_with("sticky-m:"))
        .collect();
    assert_eq!(rows.len(), 1, "{:?}", p.path);
    rows[0].clone()
}

/// A frame's pushes: each under one row, no two at one element path (GPUI
/// would trip its duplicate-node assertion) or with one cache key (they
/// would rebuild each other's plan every frame).
fn check_frame(pushed: &[Pushed]) {
    let mut paths = HashSet::new();
    let mut keys = HashSet::new();
    for p in pushed {
        row_of(p);
        assert!(paths.insert(p.path.clone()), "two pushes at {:?}", p.path);
        assert!(
            keys.insert(p.key().to_owned()),
            "two pushes keyed {}",
            p.key()
        );
        assert!(!p.plan.is_empty(), "an empty plan pushed at {:?}", p.path);
    }
}

fn pushed(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> Vec<Pushed> {
    let p = view.read_with(vcx, |v, _| v.a11y_pushed());
    check_frame(&p);
    p
}

fn stats(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> A11yStats {
    view.read_with(vcx, |v, _| v.a11y_stats())
}

/// Each row's pushes, in order: the list scrolled to put it at the top.
fn rows_pushes(
    view: &Entity<TranscriptView>,
    vcx: &mut VisualTestContext,
) -> Vec<(String, Vec<Pushed>)> {
    let keys: Vec<String> = view.read_with(vcx, |v, _| {
        v.transcript().rows.iter().map(Row::key).collect()
    });
    let mut out = Vec::new();
    for (item_ix, key) in keys.into_iter().enumerate() {
        view.read_with(vcx, |v, _| {
            v.list_state().scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            })
        });
        draw(vcx);
        let row = format!("row-{key}");
        let mine = pushed(view, vcx)
            .into_iter()
            .filter(|p| row_of(p) == row)
            .collect();
        out.push((key, mine));
    }
    out
}

fn short(s: &str) -> String {
    const MAX: usize = 72;
    if s.chars().count() <= MAX {
        return format!("{s:?}");
    }
    let head: String = s.chars().take(MAX).collect();
    format!("{head:?}… ({} chars)", s.chars().count())
}

/// A plan as indented lines: each node's role, name and value.
fn dump_plan(plan: &Plan, depth: usize, out: &mut String) {
    fn node(plan: &Plan, i: usize, depth: usize, out: &mut String) {
        let n = &plan.nodes()[i];
        out.push_str(&"  ".repeat(depth));
        out.push_str(&format!("{:?}", n.role()));
        if let Some(l) = n.label() {
            out.push_str(&format!(" name={}", short(l)));
        }
        if let Some(v) = n.value() {
            out.push_str(&format!(" value={}", short(v)));
        }
        if let Some(d) = n.description() {
            out.push_str(&format!(" desc={}", short(d)));
        }
        out.push('\n');
        // As slices or, since U22f3, as `Vec`s.
        for c in plan.children(i).iter().copied() {
            node(plan, c, depth + 1, out);
        }
    }
    for i in plan.top().iter().copied() {
        node(plan, i, depth, out);
    }
}

fn golden(name: &str, got: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).expect("the golden is written");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != got {
        let at = want
            .lines()
            .zip(got.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| want.lines().count().min(got.lines().count()));
        panic!(
            "{name} differs at line {}:\n  want: {:?}\n  got:  {:?}\n(UPDATE_GOLDEN=1 rewrites it)",
            at + 1,
            want.lines().nth(at),
            got.lines().nth(at),
        );
    }
}

fn sessions() -> Arc<FixtureTranscripts> {
    let src = FixtureTranscripts::new();
    src.insert(
        ids::CARDS,
        &script::tool_cards(ids::CARDS, DEMO_START_MS, CARDS_ROOT, false),
    );
    // The running cards with the Workflow streaming under them.
    let (_, running) = fixture::logs()
        .into_iter()
        .find(|(id, _)| id == ids::CARDS_RUNNING)
        .expect("the running cards' log");
    src.insert(ids::CARDS_RUNNING, &running);
    src.insert("texts", &texts_session("texts"));
    Arc::new(src)
}

/// A pushed text as the checks see it: its key, its plan's values and its
/// plan's descriptions, each joined by `|`.
struct Seen {
    key: String,
    values: String,
    descriptions: String,
}

/// Each row's pushes, in the golden's lines, and each [`Seen`].
fn record(
    view: &Entity<TranscriptView>,
    vcx: &mut VisualTestContext,
    out: &mut String,
    seen: &mut Vec<Seen>,
) {
    for (row, pushes) in rows_pushes(view, vcx) {
        if pushes.is_empty() {
            continue;
        }
        out.push_str(&format!("row {row}\n"));
        for p in &pushes {
            out.push_str(&format!("  {}\n", p.key()));
            dump_plan(&p.plan, 2, out);
            let nodes = p.plan.nodes();
            seen.push(Seen {
                key: p.key().to_owned(),
                values: nodes
                    .iter()
                    .filter_map(|n| n.value())
                    .collect::<Vec<_>>()
                    .join("|"),
                descriptions: nodes
                    .iter()
                    .filter_map(|n| n.description())
                    .collect::<Vec<_>>()
                    .join("|"),
            });
        }
    }
}

#[test]
fn each_rows_texts_are_pushed_under_it_in_reading_order() {
    let src = sessions();
    let mut out = String::new();
    let mut seen: Vec<Seen> = Vec::new();
    for session in [ids::CARDS, ids::CARDS_RUNNING, "texts"] {
        let mut cx = test_app();
        let (view, vcx) = open(&mut cx, &src, session);
        view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
        draw(vcx);
        open_details(&view, vcx);
        out.push_str(&format!("== {session}\n"));
        record(&view, vcx, &mut out, &mut seen);
    }
    // The chrome (U22f4a), the reminder and the compaction open.
    let mut cx = test_app();
    let chrome = StateSource::new(chrome_state());
    let (view, vcx) = open(&mut cx, &chrome, "chrome");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    open_pills(&view, vcx, &["s-reminder", "s-compact"]);
    out.push_str("== chrome\n");
    record(&view, vcx, &mut out, &mut seen);
    // The system pills' own one-line texts (U22f4a1).
    let mut cx = test_app();
    let pills = StateSource::new(pills_state(false));
    let (view, vcx) = open(&mut cx, &pills, "pills");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    out.push_str("== pills\n");
    record(&view, vcx, &mut out, &mut seen);
    // The panels under a reply (U22f4a2).
    let mut cx = test_app();
    let panels = StateSource::new(panels_state(false));
    let (view, vcx) = open(&mut cx, &panels, "panels");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    out.push_str("== panels\n");
    record(&view, vcx, &mut out, &mut seen);
    golden("text_a11y_rows.txt", &out);
    // Every text the view wires (U22f4), seen at least once: its key's
    // end and a piece of its text.
    for (end, text) in [
        ("/body", "1x1 PNG"),
        ("/body", "No readable trace"),
        ("/stdout", "total 0"),
        ("/stderr", "Permission denied"),
        ("/empty", "(no output)"),
        (":0", "See "),
        ("/caption", "#1"),
        ("/path", "ToolCall.tsx"),
        ("/status:files", "2"),
        ("/status:staged", "Staged"),
        ("/status:detached", "Continuing in background"),
        ("/status:elapsed", "2h 29m"),
        ("/status:interrupted", "Interrupted"),
        ("/status:not-run", "Not run"),
        ("/plan/label", "plan"),
        ("/feedback/label", "drafted report"),
        ("/feedback-note", "/feedback."),
        ("/input/label", "input"),
        // An Edit's and a Write's text fields (CC 2.1.327): the label,
        // then the text, out of the input's JSON.
        ("/text:0/label", "old_string"),
        ("/text:0", "one compact row until U06"),
        ("/text:1/label", "new_string"),
        ("/text:1", "A tool call's card."),
        ("/text:0/label", "content"),
        ("/text:0", "The pure TS helpers"),
        ("/result/label", "error"),
        ("/result/label", "not run"),
        ("/files/label", "files returned"),
        ("/files/list", "notes.md|diagram.png"),
        ("/html", "Preview of page.html"),
        ("/input/more", "\"command\""),
        ("/result/more", "Compiling"),
        ("/prompt-text/more", "Find the tabs."),
        ("/returned-text/more", "Four components"),
        ("/json", "dry_run"),
        ("/script/text/more", "export default 1"),
        ("/error", "turn limit"),
        ("/empty", "Subagent working"),
        ("/provenance:0", "Artifact content"),
        ("/label", "\u{2192} subagent"),
        ("/text", "Find the tabs."),
        ("/label", "Subagent"),
        ("/description", "Port the tabs"),
        ("/summary", "Porting the tab strip"),
        ("/phases/label", "Phases"),
        ("/phases/list", "1|Read"),
        ("/phases/note", "Declared phases."),
        ("/error", "no phases"),
        ("/result/label", "Result"),
        ("/result/text", "Ported ToolCall"),
        ("/run", "run: "),
        ("/transcripts", "transcripts: "),
        ("/condition/label", "Completion condition"),
        ("/condition/text", "All four tool cards"),
        ("/condition/text", "Proposing a goal"),
        ("/note", "Sent for your approval"),
        // U22f4a: the chrome.
        ("/streaming", "streaming\u{2026}"),
        ("/aborted", "Interrupted"),
        ("/error", "Error \u{b7} server error"),
        ("/badge", "Goal"),
        ("/badge", "Suggested"),
        ("/body", "Remember the tests.\n  Run them first."),
        (
            "/reason",
            "lint: 3 errors\nsrc/a.ts:1\nsrc/b.ts:2\nsrc/c.ts:3",
        ),
        ("/tools", "Tools called before this summary:|Read|Bash"),
        ("/summary", "The user ships.\nTests pass."),
        ("working/label", "Claude is working\u{2026}"),
        ("working/tip", "Tip:|"),
        ("note:older", "Scroll up for older messages"),
        // U22f4a1: the pills' own texts.
        ("s-compact/label", "Conversation compacted"),
        ("s-retry/label", "Retrying the API request"),
        ("s-retry/count", "\u{d7}3"),
        ("s-retry/detail", "\u{2014} attempt 2 of 10"),
        ("s-hook-ok/label", "SessionStart hook"),
        ("s-hook-ok/detail", "\u{2014} exit 0"),
        (
            "s-compacted/stats",
            "\u{b7} 12,000\u{2192}3,000 tokens \u{b7} 4s",
        ),
        ("s-compacted/detail", "\u{2014} manual"),
        ("s-earlier/earlier", "Earlier messages aren't loaded"),
        ("s-earlier/earlier-path", "/tmp/sess-0.jsonl"),
        ("s-earlier/earlier-sep", "\u{b7}"),
        ("s-reset/label", "Conversation reset"),
        ("s-reset/detail", "\u{2014} by /clear"),
        ("s-warn/headline", "You've used 82% of your 5-hour limit"),
        ("s-warn/extra-usage", "Extra usage is on"),
        ("s-warn/burn", "Slow your burn:"),
        ("s-hit/headline", "You've hit your Weekly limit"),
        ("s-hit/payg", "Need to keep going?"),
        ("s-hit/payg-end", "."),
        ("s-hit/blocked", "Out of credits"),
        ("s-hit/steps", "Out of usage? Upgrade to keep going:"),
        ("s-credits/steps", "Credits required to continue:"),
        ("s-admin/steps", "contact your administrator."),
        ("s-pool/steps", "This is a shared team limit"),
        ("s-refusal/label", "Claude declined to answer"),
        ("s-refusal/detail", "The request was flagged."),
        // U22f4a2: the panels under a reply.
        ("a-hit/title", "You've hit your 5-hour limit"),
        ("a-hit/next:0", "Out of usage? Upgrade to keep going:"),
        ("a-credits/title", "Claude Opus 4.5 needs usage credits"),
        ("a-credits/next:0", "Claude stopped here. To keep going:"),
        ("a-credits/next:4", "or switch models with /model"),
        ("a-fallback/title", "You've hit your weekly Opus limit"),
        ("a-fallback/fallback", "Now using |claude-sonnet-4-5|."),
        ("a-admin/next:0", "contact your administrator."),
        ("a-pool/next:0", "This is a shared team limit"),
        ("a-team/next:0", "Out of usage?"),
        ("a-buy/next:0", "Credits required to continue:"),
        (
            "a-model-admin/next:0",
            "Usage credits are managed by your administrator",
        ),
        ("a-demand/title", "Opus 4 is experiencing high demand"),
        (
            "a-demand/body",
            "To continue immediately, use|/model|to switch to another model and keep coding.",
        ),
    ] {
        assert!(
            seen.iter()
                .any(|s| s.key.ends_with(end) && s.values.contains(text)),
            "no {end:?} text with {text:?}"
        );
    }
    // U22f4c: each `title` the text's description.
    for (end, title) in [
        ("/status:files", "2 files returned"),
        (
            "/status:staged",
            "Held for review \u{2014} the file was not written to disk",
        ),
        (
            "/status:detached",
            "Moved to the background so your message could go first \u{2014} the result arrives in a later turn",
        ),
        ("/status:elapsed", "Time since this tool call started"),
        (
            "/status:interrupted",
            "The agent was stopped before this tool call finished \u{2014} it may have partly run",
        ),
        (
            "/status:not-run",
            "Not run \u{2014} auto mode's check had no usable answer, so this tool call was skipped",
        ),
        (
            "/files/list",
            "file:///tmp/notes.md|file:///tmp/diagram.png",
        ),
        (
            "/aborted",
            "This message was cut short by an interrupt before it finished streaming.",
        ),
        ("/error", "The model turn ended with an error: server_error"),
        ("/badge", "Sent as the session goal"),
        ("/badge", "Sent from a suggested follow-up"),
        // U22f4a1: the count's and the earlier transcript's `title`s.
        ("s-retry/count", "Repeated 3\u{d7} in a row (collapsed)"),
        ("s-earlier/earlier-path", "/tmp/sess-0.jsonl"),
    ] {
        assert!(
            seen.iter()
                .any(|s| s.key.ends_with(end) && s.descriptions.contains(title)),
            "no {end:?} text described {title:?}"
        );
    }
    // Only a `title` describes: no other text has a description.
    let titled = [
        "/status:",
        "/files/list",
        "/aborted",
        "/error",
        "/badge",
        "/count",
        "/earlier-path",
    ];
    for s in &seen {
        if !s.descriptions.is_empty() {
            assert!(
                titled.iter().any(|t| s.key.contains(t)),
                "{} is described {:?}",
                s.key,
                s.descriptions
            );
        }
    }
    // A failed hook's line and a reminder's are `<button>`s, named by
    // their text (U22e), so their texts have no node of their own.
    for key in ["pill:s-hook/label", "pill:s-reminder/label"] {
        assert!(!seen.iter().any(|s| s.key == key), "{key}");
    }
}

#[test]
fn nothing_is_built_while_no_assistive_technology_is_connected() {
    let src = sessions();
    for session in [ids::CARDS, "texts"] {
        let mut cx = test_app();
        let (view, vcx) = open(&mut cx, &src, session);
        open_details(&view, vcx);
        rows_pushes(&view, vcx);
        assert_eq!(stats(&view, vcx), A11yStats::default(), "{session}");
        assert!(view.read_with(vcx, |v, _| v.a11y_pushed()).is_empty());
    }
}

#[test]
fn a_texts_nodes_are_built_when_it_changes_and_not_otherwise() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Stream every kind of block.").running(true);
    let history = s.take();
    s.stream_blocks(
        "msg_B1",
        (
            "toolu_B1",
            "Bash",
            json!({"command": "ls -la", "description": "List the files"}),
        ),
        "toolu_B0",
        12,
    );
    s.result().running(false);
    let src = FixtureTranscripts::new();
    src.insert_streaming("s", &history, s.lines());
    let src = Arc::new(src);
    let mut cx = test_app();
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);

    let mut last: BTreeMap<String, Arc<Plan>> = BTreeMap::new();
    let mut grew: BTreeMap<String, usize> = BTreeMap::new();
    let mut frame = |view: &Entity<TranscriptView>, vcx: &mut VisualTestContext| {
        let now = pushed(view, vcx);
        let mut built = 0;
        for p in &now {
            let key = p.key().to_owned();
            match last.get(&key) {
                // Kept: the same plan, not a copy.
                Some(old) if **old == *p.plan => {
                    assert!(Arc::ptr_eq(old, &p.plan), "{key} was built again unchanged");
                }
                Some(_) => {
                    *grew.entry(key.clone()).or_default() += 1;
                    built += 1;
                }
                None => built += 1,
            }
            last.insert(key, p.plan.clone());
        }
        built
    };
    // Built, or for a grown markdown text extended (U22f2).
    let work = |s: A11yStats| s.built + s.extended;
    let mut prev = work(stats(&view, vcx));
    frame(&view, vcx);
    while src.advance("s") {
        draw(vcx);
        let built = frame(&view, vcx);
        let now = work(stats(&view, vcx));
        // Each pushed text that changed (or appeared) was built or
        // extended this frame. (A block with nothing to say, an empty
        // reply's text so far, builds an empty plan that isn't pushed.)
        assert!(
            now - prev >= built,
            "{} builds for {built} new plans",
            now - prev
        );
        prev = now;
        // Drawn again with nothing new: nothing is built.
        draw(vcx);
        assert_eq!(frame(&view, vcx), 0);
        assert_eq!(work(stats(&view, vcx)), prev);
    }
    // The thinking body grew delta by delta, the tool's input `<pre>` too.
    let body = grew
        .iter()
        .find(|(k, _)| k.ends_with("/body"))
        .map_or(0, |(_, n)| *n);
    let input = grew
        .iter()
        .find(|(k, _)| k.starts_with("pre:") && k.contains("/input"))
        .map_or(0, |(_, n)| *n);
    assert!(body >= 8, "the thinking body grew {body} times: {grew:?}");
    assert!(input >= 4, "the input grew {input} times: {grew:?}");
}

#[test]
fn turning_the_nodes_on_moves_nothing() {
    let src = sessions();
    for session in [ids::CARDS, "texts"] {
        let mut cx = test_app();
        let (view, vcx) = open(&mut cx, &src, session);
        open_details(&view, vcx);
        let rows = view.read_with(vcx, |v, _| v.transcript().rows.len());
        let bounds = |view: &Entity<TranscriptView>,
                      vcx: &mut VisualTestContext|
         -> Vec<Option<Bounds<Pixels>>> {
            let mut out = Vec::new();
            for item_ix in 0..rows {
                view.read_with(vcx, |v, _| {
                    v.list_state().scroll_to(ListOffset {
                        item_ix,
                        offset_in_item: px(0.),
                    })
                });
                draw(vcx);
                out.push(view.read_with(vcx, |v, _| v.list_state().bounds_for_item(item_ix)));
                for sel in [
                    "bash-block",
                    "user-images",
                    "thinking-card",
                    "tool-call-input",
                    "tool-call-result",
                    "json-block",
                    "task-prompt",
                    "workflow-body",
                    "subagent-prompt",
                ] {
                    out.push(vcx.debug_bounds(sel));
                }
            }
            out
        };
        let off = bounds(&view, vcx);
        view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
        draw(vcx);
        let on = bounds(&view, vcx);
        assert!(stats(&view, vcx).built > 10, "{session}");
        assert_eq!(on, off, "{session}");
        assert!(off.iter().flatten().count() > rows, "{session}");
    }
}

#[test]
fn a_workflow_preparing_while_its_input_streams_says_so() {
    // WorkflowBlock.tsx:200-202: "Preparing workflow…" while the input
    // streams with no description yet.
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run the workflow.").running(true);
    let history = s.take();
    s.stream_blocks(
        "msg_W1",
        (
            "toolu_W1",
            "Workflow",
            json!({"script": "export default 1", "args": {"n": 2}}),
        ),
        "toolu_W0",
        6,
    );
    s.result().running(false);
    let src = FixtureTranscripts::new();
    src.insert_streaming("s", &history, s.lines());
    let src = Arc::new(src);
    let mut cx = test_app();
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let preparing = |view: &Entity<TranscriptView>, vcx: &mut VisualTestContext| {
        pushed(view, vcx)
            .into_iter()
            .filter(|p| p.key().ends_with("/preparing"))
            .map(|p| p.plan.nodes()[0].value().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let mut frames = 0;
    while src.advance("s") {
        draw(vcx);
        let now = preparing(&view, vcx);
        if !now.is_empty() {
            assert_eq!(now, [Some("Preparing workflow…".to_owned())]);
            frames += 1;
        }
    }
    assert!(frames >= 3, "preparing in {frames} frames");
    // Streamed, it is no longer preparing.
    draw(vcx);
    assert_eq!(preparing(&view, vcx), Vec::<Option<String>>::new());
}

#[test]
fn stuck_a_prompts_texts_are_asked_for_and_pushed_by_its_copy_alone() {
    // U22e2: while the prompt is stuck its copy is the prompt, and the
    // covered row only keeps its height. They share the texts' cache keys,
    // so the covered row must not ask for them either.
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image("See ", script::THUMB_PNG_B64, " please, then the next one.");
    let mut reply = String::new();
    for i in 1..=40 {
        reply.push_str(&format!("{i}. Row {i} of the reply.\n"));
    }
    s.text("msg_S1", &reply);
    s.result();
    let src = FixtureTranscripts::new();
    src.insert("s", &s.lines());
    let src = Arc::new(src);
    let mut cx = test_app();
    let (view, vcx) = open(&mut cx, &src, "s");
    vcx.simulate_resize(size(px(900.), px(600.)));
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    let row = view.read_with(vcx, |v, _| v.pinned().expect("a pinned prompt").0.row);
    view.update(vcx, |v, _| {
        v.list_state().set_follow_mode(FollowMode::Normal);
        v.list_state().scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(4.),
        });
    });
    draw(vcx);
    draw(vcx);
    assert!(
        view.read_with(vcx, |v, _| v.pinned().expect("pinned").1),
        "stuck"
    );
    assert!(
        vcx.debug_bounds("pinned-flow").is_some(),
        "the covered row is laid out"
    );
    let before = stats(&view, vcx);
    draw(vcx);
    let after = stats(&view, vcx);
    let now = pushed(&view, vcx);
    let texts: Vec<String> = now
        .iter()
        .filter(|p| p.key().starts_with("images:"))
        .map(row_of)
        .collect();
    assert_eq!(texts.len(), 3, "the two runs and the caption: {texts:?}");
    assert!(texts.iter().all(|r| r.starts_with("sticky-")), "{texts:?}");
    // Every plan asked for on a redraw is one the frame pushed.
    assert_eq!(after.built, before.built);
    assert_eq!(after.reused - before.reused, now.len(), "{after:?}");
}

/// Every text the rows push, by key: its plan's values joined by `|`.
fn texts(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> BTreeMap<String, String> {
    rows_pushes(view, vcx)
        .into_iter()
        .flat_map(|(_, pushes)| pushes)
        .map(|p| {
            let values: Vec<&str> = p.plan.nodes().iter().filter_map(|n| n.value()).collect();
            (p.key().to_owned(), values.join("|"))
        })
        .collect()
}

#[test]
fn the_chromes_other_states_have_their_texts() {
    let mut cx = test_app();
    let src = StateSource::new(chrome_state());
    let (view, vcx) = open(&mut cx, &src, "chrome");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let stderr = "lint: 3 errors\nsrc/a.ts:1\nsrc/b.ts:2\nsrc/c.ts:3";

    // Shut, a reminder and a compaction show no body, so it has no node;
    // the compaction's own line (U22f4a1) has its node shut or open.
    // The hook's reason shows its first lines (`line-clamp-3`), and its
    // `<div>` holds the whole stderr, so the node does too.
    let t = texts(&view, vcx);
    assert!(!t.contains_key("pill:s-reminder/body"), "{t:?}");
    let shut: Vec<&String> = t
        .keys()
        .filter(|k| k.starts_with("pill:s-compact/"))
        .collect();
    assert_eq!(shut, ["pill:s-compact/label"], "{t:?}");
    assert_eq!(
        t.get("pill:s-hook/reason").map(String::as_str),
        Some(stderr)
    );
    // Opened, the reason is the same text.
    open_pills(&view, vcx, &["s-hook"]);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("pill:s-hook/reason").map(String::as_str),
        Some(stderr)
    );

    // Older messages on their way (MessageList.tsx:638).
    src.set(|s| s.loading_older = true);
    draw(vcx);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("note:older").map(String::as_str),
        Some("Loading older messages\u{2026}")
    );

    // A retry in flight: the tip's line is its message (SpinnerTip.tsx:102).
    src.set(|s| {
        s.api_retry = Some(ApiRetryState {
            attempt: 1.,
            max_retries: 10.,
            retry_delay_ms: 500.,
            error_status: Some(529.),
            error: "overloaded".into(),
            no_response: None,
            usage_limit: None,
        })
    });
    draw(vcx);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("working/tip").map(String::as_str),
        Some("Anthropic's API is overloaded right now \u{2014} Claude will keep retrying.")
    );

    // Reconnecting: the working row says so, and the reply's
    // "streaming…" goes (AssistantMessage.tsx:75).
    src.set(|s| s.stream_status = "reconnecting");
    draw(vcx);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("working/label").map(String::as_str),
        Some("Disconnected \u{2014} reconnecting\u{2026}")
    );
    assert!(!t.contains_key("head:a3/streaming"), "{t:?}");

    // Nothing more above and more than 20 messages: the conversation's
    // beginning (MessageList.tsx:641-645).
    src.set(|s| {
        s.has_more_above = Some(serde_json::Value::Bool(false));
        s.loading_older = false;
        for i in 0..20 {
            let m = message(&format!("x{i}"), Who::User, "More.", 7_000. + f64::from(i));
            s.messages.push(Arc::new(m));
        }
    });
    draw(vcx);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("note:beginning").map(String::as_str),
        Some("Beginning of conversation")
    );
    assert!(!t.contains_key("note:older"));
}

/// Hovers the box `selector` finds until GPUI's tooltip delay has passed.
fn hover(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    vcx.simulate_mouse_move(at.center(), None, gpui::Modifiers::none());
    draw(vcx);
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    draw(vcx);
}

#[test]
fn a_badges_title_is_its_tooltip_too() {
    // U22f4c: the `title`s the native badges lacked (UserMessage.tsx:140,
    // :148, AssistantMessage.tsx:120) show on a hover, as a browser shows
    // a `title`; each badge's own, not the bubble's around it.
    let mut cx = test_app();
    let src = StateSource::new(chrome_state());
    let (_, vcx) = open(&mut cx, &src, "chrome");
    for (selector, title) in [
        ("user-message-goal-badge", "Sent as the session goal"),
        (
            "user-message-suggested-badge",
            "Sent from a suggested follow-up",
        ),
        (
            "assistant-error-badge",
            "The model turn ended with an error: server_error",
        ),
    ] {
        let tooltip: &'static str = format!("tooltip: {title}").leak();
        assert!(vcx.debug_bounds(tooltip).is_none(), "{selector}");
        hover(vcx, selector);
        assert!(vcx.debug_bounds(tooltip).is_some(), "{selector}'s tooltip");
        assert!(
            vcx.debug_bounds("tooltip: Scroll to this message")
                .is_none(),
            "{selector}: not the bubble's"
        );
    }
}

/// Every text the rows push, by key: its plan's descriptions joined by
/// `|`, the described ones only.
fn descriptions(
    view: &Entity<TranscriptView>,
    vcx: &mut VisualTestContext,
) -> BTreeMap<String, String> {
    rows_pushes(view, vcx)
        .into_iter()
        .flat_map(|(_, pushes)| pushes)
        .filter_map(|p| {
            let d: Vec<&str> = p
                .plan
                .nodes()
                .iter()
                .filter_map(|n| n.description())
                .collect();
            (!d.is_empty()).then(|| (p.key().to_owned(), d.join("|")))
        })
        .collect()
}

#[test]
fn the_pills_timed_texts_follow_the_clock() {
    // U22f4a1: a rate limit's "· resets <clock>" and its countdown
    // (SystemPill.tsx:670-684), and a reset's time, described by its full
    // date (:481-485). They read the clock and the local zone, so the
    // golden has none; here each is the text the pill draws.
    let mut cx = test_app();
    let src = StateSource::new(pills_state(true));
    let (view, vcx) = open(&mut cx, &src, "pills");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let now = DEMO_START_MS + 9e6;
    let info = warning(Some(now / 1000. + 7_200.));
    let reset = rate_limit::live_reset(&info);
    let clock = rate_limit::format_reset_clock(reset.expect("a reset")).expect("a clock");
    let at = claudius_core::js_date::date_parse(RESET_TS).expect("a time") as f64;
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("pill:s-warn/resets").map(String::as_str),
        Some(format!("\u{b7} resets {clock}").as_str())
    );
    let countdown = rate_limit::pill_countdown(&info, reset, now).expect("a countdown");
    assert_eq!(
        t.get("pill:s-warn/countdown").map(String::as_str),
        Some(countdown.as_str())
    );
    assert_eq!(
        t.get("pill:s-warn/until").map(String::as_str),
        Some("until reset")
    );
    let stamp = message_stamp(at, now, false).expect("a stamp");
    assert_eq!(
        t.get("pill:s-reset/stamp").map(String::as_str),
        Some(format!("\u{b7} {stamp}").as_str())
    );
    let d = descriptions(&view, vcx);
    assert_eq!(
        d.get("pill:s-reset/stamp").map(String::as_str),
        message_full_stamp(at).as_deref()
    );
    // The time is "today"'s as the view's clock has it (`new Date()`):
    // two days on, it has its date, here and when the view follows the
    // executor's clock (the app sets no clock of its own).
    view.update(vcx, |v, cx| v.set_now(at + 2. * 86_400_000., cx));
    draw(vcx);
    let dated = message_stamp(at, at + 2. * 86_400_000., false).expect("a stamp");
    assert_ne!(dated, stamp);
    assert_eq!(
        texts(&view, vcx)
            .get("pill:s-reset/stamp")
            .map(String::as_str),
        Some(format!("\u{b7} {dated}").as_str())
    );
    view.update(vcx, |v, cx| {
        v.follow_executor_clock(at + 2. * 86_400_000., cx)
    });
    draw(vcx);
    assert_eq!(
        texts(&view, vcx)
            .get("pill:s-reset/stamp")
            .map(String::as_str),
        Some(format!("\u{b7} {dated}").as_str())
    );
    view.update(vcx, |v, cx| v.set_now(now, cx));
    draw(vcx);
    // A hard stop that has reset: no countdown, the note (:757-762).
    assert_eq!(
        t.get("pill:s-was/steps").map(String::as_str),
        Some(rate_limit::LIMIT_RESET_NOTICE)
    );
    assert!(!t.contains_key("pill:s-was/countdown"), "{t:?}");
    // A second on, the countdown's node reads what the pill draws then.
    view.update(vcx, |v, cx| v.set_now(now + 1_000., cx));
    draw(vcx);
    let later = rate_limit::pill_countdown(&info, reset, now + 1_000.).expect("a countdown");
    assert_ne!(later, countdown);
    let t = texts(&view, vcx);
    assert_eq!(
        t.get("pill:s-warn/countdown").map(String::as_str),
        Some(later.as_str())
    );
    assert!(
        vcx.debug_bounds(leak(format!("rate-limit-pill-countdown:{later}")))
            .is_some()
    );
}

fn leak(s: String) -> &'static str {
    s.leak()
}

#[test]
fn a_pills_titles_are_tooltips_too() {
    // U22f4a1: the count's `title` (SystemPill.tsx:238) and the reset
    // time's (:482) show on a hover, as a browser shows a `title`. (The
    // earlier transcript's path had its tooltip already.)
    let mut cx = test_app();
    let src = StateSource::new(pills_state(true));
    let (_, vcx) = open(&mut cx, &src, "pills");
    let at = claudius_core::js_date::date_parse(RESET_TS).expect("a time") as f64;
    let full = message_full_stamp(at).expect("a date");
    for (selector, title) in [
        (
            "pill-count",
            "Repeated 3\u{d7} in a row (collapsed)".to_owned(),
        ),
        ("reset-stamp", full),
    ] {
        let tooltip = leak(format!("tooltip: {title}"));
        assert!(vcx.debug_bounds(tooltip).is_none(), "{selector}");
        hover(vcx, selector);
        assert!(vcx.debug_bounds(tooltip).is_some(), "{selector}'s tooltip");
    }
}

#[test]
fn turning_the_pills_nodes_on_moves_nothing() {
    // U22f4a1: each pill's texts are wrapped where they are drawn, and the
    // wrapper lays out as its text.
    let mut cx = test_app();
    let src = StateSource::new(pills_state(true));
    let (view, vcx) = open(&mut cx, &src, "pills");
    let rows = view.read_with(vcx, |v, _| v.transcript().rows.len());
    let bounds = |view: &Entity<TranscriptView>,
                  vcx: &mut VisualTestContext|
     -> Vec<Option<Bounds<Pixels>>> {
        let mut out = Vec::new();
        for item_ix in 0..rows {
            view.read_with(vcx, |v, _| {
                v.list_state().scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                })
            });
            draw(vcx);
            out.push(view.read_with(vcx, |v, _| v.list_state().bounds_for_item(item_ix)));
            for sel in [
                "pill",
                "pill-count",
                "compaction-divider",
                "compact-earlier-saved",
                "compact-earlier-path",
                "compact-earlier-history-link",
                "reset-divider",
                "reset-stamp",
                "rate-limit-pill",
                "rate-limit-resets",
                "rate-limit-pill-countdown",
                "rate-limit-overage",
                "rate-limit-burn",
                "rate-limit-threshold",
                "rate-limit-upgrade",
                "rate-limit-credits",
                "refusal-pill",
            ] {
                out.push(vcx.debug_bounds(sel));
            }
        }
        out
    };
    let off = bounds(&view, vcx);
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let on = bounds(&view, vcx);
    assert!(stats(&view, vcx).built > 20, "{:?}", stats(&view, vcx));
    assert_eq!(on, off);
    assert!(off.iter().flatten().count() > rows * 3);
}

#[test]
fn the_hit_panels_timed_texts_follow_the_clock() {
    // U22f4a2: the hit panel's "· resets <clock>" (RateLimitHitPanel.tsx:
    // 149), its countdown and "until reset" (:154-160) and the
    // auto-continue notice (:176) read the clock and the local zone, so
    // the golden has none; here each is the text the panel draws.
    let mut cx = test_app();
    let src = StateSource::new(panels_state(true));
    let (view, vcx) = open(&mut cx, &src, "panels");
    view.update(vcx, |v, cx| {
        v.set_a11y_always(true, cx);
        v.set_auto_continue(true, cx);
    });
    draw(vcx);
    let now = DEMO_START_MS + 9e6;
    let hit = RateLimitHit {
        rate_limit_type: Some("five_hour".into()),
        resets_at: Some(now / 1000. + 7_200.),
        ..Default::default()
    };
    let p = rate_limit::hit_panel(&hit, now, true, rate_limit::format_reset_clock);
    let clock = rate_limit::format_reset_clock(now / 1000. + 7_200.).expect("a clock");
    let countdown = p.countdown.clone().expect("a countdown");
    let t = texts(&view, vcx);
    let at = |t: &BTreeMap<String, String>, key: &str| t.get(key).cloned();
    assert_eq!(
        at(&t, "hit:a-hit/resets"),
        Some(format!("\u{b7} resets {clock}"))
    );
    assert_eq!(at(&t, "hit:a-hit/countdown"), Some(countdown.clone()));
    assert_eq!(at(&t, "hit:a-hit/until").as_deref(), Some("until reset"));
    assert_eq!(at(&t, "hit:a-hit/auto-continue"), p.auto_continue.clone());
    assert_eq!(
        p.auto_continue.as_deref(),
        Some(format!("Continuing automatically at {clock}").as_str())
    );
    // A hit that has reset: the note, no countdown and no notice
    // (:195-200).
    assert_eq!(
        at(&t, "hit:a-was/next:0").as_deref(),
        Some(rate_limit::LIMIT_RESET_NOTICE)
    );
    for part in ["countdown", "until", "auto-continue"] {
        assert!(!t.contains_key(&format!("hit:a-was/{part}")), "{t:?}");
    }
    // A second on, the countdown's node reads what the panel draws then.
    view.update(vcx, |v, cx| v.set_now(now + 1_000., cx));
    draw(vcx);
    let later = rate_limit::hit_panel(&hit, now + 1_000., true, rate_limit::format_reset_clock)
        .countdown
        .expect("a countdown");
    assert_ne!(later, countdown);
    assert_eq!(
        at(&texts(&view, vcx), "hit:a-hit/countdown"),
        Some(later.clone())
    );
    assert!(
        vcx.debug_bounds(leak(format!("rate-limit-hit-countdown:{later}")))
            .is_some()
    );
}

#[test]
fn turning_the_panels_nodes_on_moves_nothing() {
    // U22f4a2: each panel's texts are wrapped where they are drawn, and
    // the wrapper lays out as its text.
    let mut cx = test_app();
    let src = StateSource::new(panels_state(true));
    let (view, vcx) = open(&mut cx, &src, "panels");
    view.update(vcx, |v, cx| v.set_auto_continue(true, cx));
    draw(vcx);
    let rows = view.read_with(vcx, |v, _| v.transcript().rows.len());
    let bounds = |view: &Entity<TranscriptView>,
                  vcx: &mut VisualTestContext|
     -> Vec<Option<Bounds<Pixels>>> {
        let mut out = Vec::new();
        for item_ix in 0..rows {
            view.read_with(vcx, |v, _| {
                v.list_state().scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                })
            });
            draw(vcx);
            out.push(view.read_with(vcx, |v, _| v.list_state().bounds_for_item(item_ix)));
            for sel in [
                "rate-limit-hit-panel",
                "model-needs-credits-title",
                "rate-limit-hit-resets",
                "rate-limit-hit-countdown",
                "rate-limit-hit-fallback",
                "auto-continue-notice",
                "auto-continue-cancel",
                "rate-limit-reset-notice",
                "model-needs-credits-options",
                "model-needs-credits-switch-hint",
                "model-needs-credits-contact-admin",
                "credits-contact-admin",
                "group-pool-contact-admin",
                "buy-credits-link",
                "opus-high-demand-panel",
            ] {
                out.push(vcx.debug_bounds(sel));
            }
        }
        out
    };
    let off = bounds(&view, vcx);
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let on = bounds(&view, vcx);
    assert!(stats(&view, vcx).built > 20, "{:?}", stats(&view, vcx));
    assert_eq!(on, off);
    assert!(off.iter().flatten().count() > rows * 2);
}

/// GF282: a `title` the cards and pills only spoke, or lacked.
#[test]
fn the_cards_and_pills_titles_show_on_hover() {
    fn check(vcx: &mut VisualTestContext, rows: &[(&'static str, &str)]) {
        for (selector, title) in rows {
            hover(vcx, selector);
            let tooltip = leak(format!("tooltip: {title}"));
            assert!(vcx.debug_bounds(tooltip).is_some(), "{selector}: {title}");
        }
    }
    let mut chrome = chrome_state();
    chrome.messages.truncate(4);
    chrome.pending = false;
    chrome.messages[0] = Arc::new(message(
        "u1",
        Who::User,
        "<bash-input>ls</bash-input>\n<bash-stdout>a</bash-stdout><bash-stderr></bash-stderr>",
        1_000.,
    ));
    let mut cx = test_app();
    let src = StateSource::new(chrome);
    let (_, vcx) = open(&mut cx, &src, "chrome");
    check(
        vcx,
        &[
            ("bash-header", "Collapse output"),
            ("reminder-toggle", "Show reminder text"),
            ("hook-failure-toggle", "Show all of the hook output"),
        ],
    );

    let mut s = Script::new("titles", DEMO_START_MS);
    s.ready().replay_done();
    s.tool(
        "msg_1",
        "toolu_K",
        "Task",
        json!({"subagent_type": "Explore", "description": "Wait", "prompt": "Wait."}),
    );
    s.tool(
        "msg_1",
        "toolu_W",
        "Workflow",
        json!({"script": "export default 1"}),
    );
    s.tool_result(
        "toolu_W",
        "Workflow launched in background. Task ID: w1\nTranscript dir: /tmp/t\nScript file: /tmp/s.js\nRun ID: wf_abc123\n",
        false,
    );
    let mut state = fixture::replay("titles", &s.lines());
    state.pending = true;
    state.stream_status = "reconnecting";
    let mut cx = test_app();
    let src = StateSource::new(state);
    let (_, vcx) = open(&mut cx, &src, "titles");
    check(
        vcx,
        &[
            (
                "subagent-disconnected-badge",
                "Lost the live connection to this session \u{2014} reconnecting. This subagent's progress will show again once the connection is back.",
            ),
            ("workflow-run-id", "wf_abc123"),
            ("workflow-transcripts", "/tmp/t"),
        ],
    );
}
