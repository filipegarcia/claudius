//! The rows' own controls (U27) in a headless GPUI window: the working
//! row's tip line (`SpinnerTip`: the start, the 9 s rotation, ×, the
//! command, the retry line, a cooldown tip's record) and a prompt's footer
//! (`UserMessage`: Copy, Restore files' dry run / preview / confirm /
//! result, Rewind here's fork), over a source whose requests a test
//! answers; how the spinners and a streaming reply's dot move (U27a1a).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::TranscriptView;
use claudius_chat::message_actions::RewindPhase;
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::spinner::Line;
use claudius_chat::tips::{TipContext, default_tips};
use claudius_chat::view::RowAction;
use claudius_client::api_retry::ApiRetryState;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::{ChatState, Prompt};
use claudius_client::{DisplayBlock, DisplayMessage, Role};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// One session's state, changed by the test, and its requests answered
/// from a queue (held until one is queued).
#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    replies: Mutex<VecDeque<FetchOutcome>>,
    held: Mutex<VecDeque<oneshot::Sender<FetchOutcome>>>,
    requests: Mutex<Vec<FetchRequest>>,
}

impl Source {
    fn set(&self, f: impl FnOnce(&mut ChatState)) {
        let mut s = self.state.lock().unwrap();
        f(s.get_or_insert_with(|| ChatState::new("tab")));
        drop(s);
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "tab".into(),
            });
        }
    }

    fn reply(&self, status: u16, body: &str) {
        let outcome = FetchOutcome::Response {
            status,
            body: body.into(),
        };
        match self.held.lock().unwrap().pop_front() {
            Some(tx) => {
                let _ = tx.send(outcome);
            }
            None => self.replies.lock().unwrap().push_back(outcome),
        }
    }

    fn requests(&self) -> Vec<(String, Option<String>)> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| (r.url.clone(), r.body.clone()))
            .collect()
    }
}

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        match &*self.state.lock().unwrap() {
            Some(s) => {
                f(s);
                true
            }
            None => false,
        }
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.requests.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        match self.replies.lock().unwrap().pop_front() {
            Some(o) => {
                let _ = tx.send(o);
            }
            None => self.held.lock().unwrap().push_back(tx),
        }
        Some(rx)
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn user(uuid: &str, text: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text(text)]);
    m.created_at = Some(1_700_000_000_000.0);
    Arc::new(m)
}

fn reply(uuid: &str, text: &str) -> Arc<DisplayMessage> {
    Arc::new(DisplayMessage::new(
        uuid,
        Role::Assistant,
        vec![DisplayBlock::text(text)],
    ))
}

/// A view over `src` (a session with a prompt and a reply), its rolls
/// fixed: 0 for the start, then `rolls` for each later one.
fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    rolls: Vec<f64>,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    src.set(|s| {
        s.session_id = Some("sess-1".into());
        s.messages = vec![user("u1", "hello there"), reply("a1", "hi")];
    });
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
        let mut rolls: VecDeque<f64> = std::iter::once(0.0).chain(rolls).collect();
        v.set_tip_rng(Box::new(move || rolls.pop_front().unwrap_or(0.5)));
        v
    });
    cx.simulate_resize(size(px(900.), px(700.)));
    settle(cx);
    (view, cx)
}

fn actions(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<RowAction> {
    cx.read(|cx| view.read(cx).row_actions().to_vec())
}

fn line(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Option<Line> {
    cx.read(|cx| view.read(cx).tip_line())
}

fn tip_id(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Option<String> {
    match line(view, cx)? {
        Line::Tip { id, .. } => Some(id),
        Line::Retry(_) => None,
    }
}

fn ctx(startup: f64) -> TipContext {
    TipContext {
        open_tabs: 1,
        startup_count: startup,
        ..TipContext::default()
    }
}

#[test]
fn the_working_row_rotates_a_tip_every_nine_seconds() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    // Not working: no line, no timer.
    assert_eq!(line(&view, cx), None);
    assert!(!drawn(cx, "spinner-tip"));
    view.update(cx, |v, cx| v.set_tip_context(ctx(50.0), cx));

    // The turn starts: the row mounts the spinner at the roll (0 → the
    // first tip of the gated defaults).
    src.set(|s| s.pending = true);
    settle(cx);
    assert!(drawn(cx, "working-row") && drawn(cx, "spinner-tip"));
    assert_eq!(
        line(&view, cx),
        Some(Line::Tip {
            id: "mcp".into(),
            prefix: "Tip".into(),
            text: default_tips()[0].text.clone(),
            command: Some("/mcp".into()),
        })
    );
    assert!(cx.read(|cx| view.read(cx).tip_rotating()));

    // 9 s: the next tip.
    cx.executor().advance_clock(Duration::from_millis(8_999));
    settle(cx);
    assert_eq!(tip_id(&view, cx).as_deref(), Some("mcp"));
    cx.executor().advance_clock(Duration::from_millis(1));
    settle(cx);
    assert_eq!(tip_id(&view, cx).as_deref(), Some("skills"));
    cx.executor().advance_clock(Duration::from_secs(9));
    settle(cx);
    assert_eq!(tip_id(&view, cx).as_deref(), Some("cost"));
    assert_eq!(cx.read(|cx| view.read(cx).tip_rotations()), 2);

    // The turn ends: the spinner unmounts and the timer stops.
    src.set(|s| s.pending = false);
    settle(cx);
    assert_eq!(line(&view, cx), None);
    assert!(!cx.read(|cx| view.read(cx).tip_rotating()));
    cx.executor().advance_clock(Duration::from_secs(30));
    settle(cx);
    assert_eq!(cx.read(|cx| view.read(cx).tip_rotations()), 2);
}

#[test]
fn a_view_opened_on_a_running_turn_takes_its_first_tip_from_the_rolls_it_is_given() {
    // The view rolls the tip as it reads a running turn in `new`, before a
    // host (or a test) hands it its rolls: those roll the tip again, so a
    // fixed roll is the tip shown (U22f4a's golden opens on a running turn).
    let mut app = app();
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.session_id = Some("sess-1".into());
        s.messages = vec![user("u1", "hello there")];
        s.pending = true;
    });
    for roll in [0.0, 0.999, 0.0, 0.999, 0.0, 0.999] {
        let source: Arc<dyn TranscriptSource> = src.clone();
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
            v.set_tip_rng(Box::new(move || roll));
            v
        });
        settle(cx);
        let want = cx.read(|cx| {
            let list = view.read(cx).tip_list();
            let at = if roll == 0.0 { 0 } else { list.len() - 1 };
            list[at].id.clone()
        });
        assert_eq!(tip_id(&view, cx), Some(want), "roll {roll}");
    }
}

#[test]
fn dismissing_steps_on_and_running_the_command_goes_to_the_host() {
    let mut app = app();
    let src = Arc::new(Source::default());
    // After the start: the skip rolls for the dismissed tip.
    let (view, cx) = open(&mut app, &src, vec![0.9, 0.9]);
    view.update(cx, |v, cx| v.set_tip_context(ctx(50.0), cx));
    src.set(|s| s.pending = true);
    settle(cx);
    assert_eq!(tip_id(&view, cx).as_deref(), Some("mcp"));

    click(cx, "spinner-tip-command");
    assert_eq!(actions(&view, cx), [RowAction::RunCommand("/mcp".into())]);

    click(cx, "spinner-tip-dismiss");
    assert_eq!(
        actions(&view, cx)[1],
        RowAction::DismissTip("mcp".into()),
        "the host stores it"
    );
    assert_eq!(tip_id(&view, cx).as_deref(), Some("skills"), "on at once");
    assert!(cx.read(|cx| view.read(cx).tip_context().dismissed.contains("mcp")));

    // A lap later the dismissed tip is skipped on a high roll.
    let n = cx.read(|cx| view.read(cx).tip_list().len());
    for _ in 0..n - 1 {
        cx.executor().advance_clock(Duration::from_secs(9));
        settle(cx);
    }
    assert_eq!(tip_id(&view, cx).as_deref(), Some("skills"), "mcp skipped");
}

#[test]
fn a_retry_replaces_the_tip_and_an_overload_links_the_status_page() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    src.set(|s| {
        s.pending = true;
        s.api_retry = Some(ApiRetryState {
            attempt: 2.0,
            max_retries: 10.0,
            retry_delay_ms: 500.0,
            error_status: Some(429.0),
            error: "rate_limit".into(),
            no_response: None,
            usage_limit: None,
        });
    });
    settle(cx);
    let Some(Line::Retry(d)) = line(&view, cx) else {
        panic!("the retry line");
    };
    assert_eq!(d.message, "Retrying after a rate limit (attempt 2/10)…");
    assert!(!drawn(cx, "spinner-tip-status-link"));
    assert!(!drawn(cx, "spinner-tip-dismiss"));

    src.set(|s| s.api_retry.as_mut().unwrap().error = "overloaded".into());
    settle(cx);
    click(cx, "spinner-tip-status-link");
    assert_eq!(
        actions(&view, cx),
        [RowAction::OpenUrl("https://status.anthropic.com".into())]
    );

    // The retry clears (the next assistant message): the tip is back.
    src.set(|s| s.api_retry = None);
    settle(cx);
    assert!(matches!(line(&view, cx), Some(Line::Tip { .. })));
}

#[test]
fn the_sessions_list_and_the_hosts_context_make_the_rotation() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    // Two tabs and a new user: the gated tips join.
    view.update(cx, |v, cx| {
        v.set_tip_context(
            TipContext {
                open_tabs: 2,
                startup_count: 1.0,
                ..TipContext::default()
            },
            cx,
        )
    });
    let ids = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| -> Vec<String> {
        cx.read(|cx| {
            view.read(cx)
                .tip_list()
                .iter()
                .map(|t| t.id.clone())
                .collect()
        })
    };
    let all = ids(&view, cx);
    assert!(all.contains(&"multi-claude-color-rename".to_owned()));
    assert!(all.contains(&"powerup-onboarding".to_owned()));
    assert!(!all.contains(&"default-permission-mode-config".to_owned()));

    // The server's list replaces the defaults.
    src.set(|s| {
        s.tips = Some(json!([
            {"id": "custom:a", "text": "Team tip A", "label": "Team"},
            {"id": "custom:b", "text": "Team tip B", "label": "Team"},
        ]));
        s.pending = true;
    });
    settle(cx);
    assert_eq!(ids(&view, cx), ["custom:a", "custom:b"]);
    assert_eq!(
        line(&view, cx),
        Some(Line::Tip {
            id: "custom:a".into(),
            prefix: "Team".into(),
            text: "Team tip A".into(),
            command: None,
        })
    );
    assert!(!drawn(cx, "spinner-tip-command"), "no command");
    assert!(cx.read(|cx| view.read(cx).tip_rotating()));

    // One tip: nothing to rotate to (`list.length <= 1`), no timer.
    src.set(|s| s.tips = Some(json!([{"id": "custom:solo", "text": "Solo"}])));
    settle(cx);
    assert_eq!(tip_id(&view, cx).as_deref(), Some("custom:solo"));
    assert!(!cx.read(|cx| view.read(cx).tip_rotating()));
}

#[test]
fn a_cooldown_tip_is_recorded_as_it_draws_and_then_left_out() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    view.update(cx, |v, cx| v.set_tip_context(ctx(7.0), cx));
    src.set(|s| {
        s.tips = Some(json!([
            {"id": "custom:c", "text": "Cooling", "cooldownSessions": 2},
            {"id": "custom:d", "text": "Plain"},
        ]));
        s.pending = true;
    });
    settle(cx);
    // Drawn at launch 7: recorded (the effect), and the next list drops it.
    assert_eq!(
        actions(&view, cx),
        [RowAction::TipShown {
            id: "custom:c".into(),
            startup_count: 7.0,
        }]
    );
    assert_eq!(tip_id(&view, cx).as_deref(), Some("custom:d"));
    assert_eq!(
        cx.read(|cx| view
            .read(cx)
            .tip_context()
            .last_shown_at
            .get("custom:c")
            .copied()),
        Some(7.0)
    );
    // Recorded once per launch.
    settle(cx);
    assert_eq!(actions(&view, cx).len(), 1);
}

#[test]
fn copy_puts_the_text_on_the_clipboard_and_says_copied_for_a_moment() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    // Hidden until hovered (still there).
    assert!(drawn(cx, "user-copy-hidden"));
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    assert!(drawn(cx, "user-copy"));
    assert!(drawn(cx, "restore-files-button"));
    assert!(drawn(cx, "user-message-rewind"));
    click(cx, "user-copy");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("hello there")
    );
    assert!(cx.read(|cx| view.read(cx).copied("u1")));
    cx.executor().advance_clock(Duration::from_millis(1_500));
    settle(cx);
    assert!(!cx.read(|cx| view.read(cx).copied("u1")));
}

#[test]
fn a_pending_prompt_or_a_bash_echo_gets_no_actions_and_no_session_no_restore() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    src.set(|s| {
        s.session_id = None;
    });
    settle(cx);
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    assert!(drawn(cx, "user-message-rewind"));
    assert!(!drawn(cx, "restore-files-button"), "no session id");
    // Rewind here without a session does nothing (`if (!id) return`).
    click(cx, "user-message-rewind");
    assert!(src.requests().is_empty());

    src.set(|s| {
        let mut m = (*user("u1", "hello there")).clone();
        m.pending = Some(true);
        s.messages = vec![Arc::new(m), reply("a1", "hi")];
        s.session_id = Some("sess-1".into());
    });
    settle(cx);
    assert!(drawn(cx, "user-copy"));
    assert!(!drawn(cx, "user-message-rewind") && !drawn(cx, "restore-files-button"));
}

#[test]
fn rewind_here_forks_and_opens_the_fork_or_toasts_why_not() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    click(cx, "user-message-rewind");
    assert_eq!(
        cx.read(|cx| view.read(cx).forking().map(str::to_owned)),
        Some("u1".into())
    );
    assert_eq!(
        src.requests(),
        [(
            "/api/sessions/fork".into(),
            Some(r#"{"sessionId":"sess-1","upToMessageId":"u1"}"#.into())
        )]
    );
    src.reply(200, r#"{"sessionId":"forked-1","worktree":null}"#);
    settle(cx);
    assert_eq!(
        cx.read(|cx| view.read(cx).forking().map(str::to_owned)),
        None
    );
    assert_eq!(
        actions(&view, cx),
        [RowAction::Navigate("/?session=forked-1".into())]
    );

    src.reply(500, r#"{"error":"Message not found in session"}"#);
    click(cx, "user-message-rewind");
    assert_eq!(
        actions(&view, cx)[1],
        RowAction::Toast("Couldn't fork from here: Message not found in session".into())
    );
}

#[test]
fn restore_files_previews_confirms_and_shows_the_result() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    let phase = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        cx.read(|cx| view.read(cx).rewind().map(|r| r.phase.clone()))
    };
    // The pointer left the row for the dialog: back over it.
    let hover = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
        settle(cx);
    };

    click(cx, "restore-files-button");
    assert_eq!(phase(&view, cx), Some(RewindPhase::Loading));
    assert!(!drawn(cx, "restore-files-dialog"));
    assert_eq!(
        src.requests()[0],
        (
            "/api/sessions/sess-1/rewind".into(),
            Some(r#"{"userMessageId":"u1","dryRun":true}"#.into())
        )
    );
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts","src/b.ts"],"insertions":3,"deletions":1}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    assert!(drawn(cx, "restore-files-preview-note"));
    assert!(drawn(cx, "restore-files-list"));
    assert!(!drawn(cx, "restore-files-list-scrollbar"));

    click(cx, "restore-confirm");
    assert_eq!(
        src.requests()[1].1.as_deref(),
        Some(r#"{"userMessageId":"u1","dryRun":false}"#)
    );
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"skippedLinks":1}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-done"));
    assert!(drawn(cx, "rewind-skipped-links-warning"));
    click(cx, "restore-done");
    assert_eq!(phase(&view, cx), None);
    assert!(!drawn(cx, "restore-files-dialog"));

    // An empty preview: "Code changes unknown", Close only.
    src.reply(200, r#"{"result":{"canRewind":true,"filesChanged":[]}}"#);
    hover(&view, cx);
    click(cx, "restore-files-button");
    assert!(drawn(cx, "restore-files-unknown"));
    assert!(!drawn(cx, "restore-confirm"));
    // Escape closes it.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(phase(&view, cx), None);

    // Nothing to rewind to, then a server error: the error dialog.
    src.reply(200, r#"{"result":{"canRewind":false}}"#);
    hover(&view, cx);
    click(cx, "restore-files-button");
    assert_eq!(
        phase(&view, cx),
        Some(RewindPhase::Error(
            "Nothing to restore to this message.".into()
        ))
    );
    assert!(drawn(cx, "restore-files-error"));
    // The backdrop closes it.
    let b = cx.debug_bounds("restore-files-backdrop").unwrap();
    cx.simulate_click(b.origin + gpui::point(px(4.), px(4.)), Modifiers::default());
    settle(cx);
    assert_eq!(phase(&view, cx), None);
    src.reply(503, r#"{"error":"session not active"}"#);
    hover(&view, cx);
    click(cx, "restore-files-button");
    assert_eq!(
        phase(&view, cx),
        Some(RewindPhase::Error("session not active".into()))
    );
    click(cx, "restore-close");
    assert_eq!(phase(&view, cx), None);

    // Many files (> max-h-48 = 192 px): the list caps at 192 px and shows
    // the thin scrollbar inside its 1 px border.
    let many: Vec<String> = (0..20).map(|i| format!("\"src/file_{i}.rs\"")).collect();
    src.reply(
        200,
        &format!(
            r#"{{"result":{{"canRewind":true,"filesChanged":[{}]}}}}"#,
            many.join(",")
        ),
    );
    hover(&view, cx);
    click(cx, "restore-files-button");
    let list = cx.debug_bounds("restore-files-list").unwrap();
    assert_eq!(list.size.height, px(192.));
    let bar = cx.debug_bounds("restore-files-list-scrollbar").unwrap();
    assert_eq!(bar.size, size(px(8.), px(190.)));
    assert_eq!(bar.right(), list.right() - px(1.));
    assert_eq!(bar.top(), list.top() + px(1.));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(phase(&view, cx), None);
}

#[test]
fn a_replaced_restore_drops_its_late_reply_and_a_prompt_that_left_takes_its_dialog() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    let phase = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        cx.read(|cx| view.read(cx).rewind().map(|r| r.phase.clone()))
    };
    // A second Restore files replaces the first: the first's reply, late,
    // lands nowhere.
    view.update(cx, |v, cx| {
        v.restore_files("u1", cx);
        v.restore_files("u1", cx);
    });
    settle(cx);
    assert_eq!(src.requests().len(), 2);
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["old.ts"]}}"#,
    );
    settle(cx);
    assert_eq!(phase(&view, cx), Some(RewindPhase::Loading));
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["new.ts"]}}"#,
    );
    settle(cx);
    let Some(RewindPhase::Preview(r)) = phase(&view, cx) else {
        panic!("the second flow's preview");
    };
    assert_eq!(r.files_changed, ["new.ts"]);
    assert!(drawn(cx, "restore-files-dialog"));

    // The prompt leaves the transcript: its dialog goes with it (the TS
    // button unmounts with its row).
    src.set(|s| s.messages = vec![reply("a1", "hi")]);
    settle(cx);
    assert_eq!(phase(&view, cx), None);
    assert!(!drawn(cx, "restore-files-dialog"));

    // A prompt without text: the actions, no Copy.
    src.set(|s| s.messages = vec![user("u2", ""), reply("a1", "hi")]);
    settle(cx);
    view.update(cx, |v, cx| v.set_hovered("m:u2", true, cx));
    settle(cx);
    assert!(drawn(cx, "user-message-rewind"));
    assert!(!drawn(cx, "user-copy"));
}

/// How often what pulses or spins moved while the clock ran `ms` in 10 ms
/// steps: a change of the finished picture, for which the view doesn't ask to
/// be drawn (GF836; its counters may, once a second).
fn moves(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, ms: u64) -> usize {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = count.clone();
    let sub = cx.update(|_, cx| {
        cx.observe(view, move |_, _| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    });
    let before = cx.update(|window, _| window.live_ticks());
    for _ in 0..ms / 10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        settle(cx);
    }
    drop(sub);
    let redraws = count.load(std::sync::atomic::Ordering::SeqCst);
    assert!(redraws <= 1, "{redraws} redraws in {ms} ms");
    cx.update(|window, _| window.live_ticks()) - before
}

#[test]
fn working_row_spinner_animates_and_respects_reduced_motion() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    assert!(!drawn(cx, "working-row-spinner"));
    assert_eq!(moves(&view, cx, 100), 0);

    // Pending while connected: Loader2 spins, which draws nothing. (These
    // windows load no icons: that it turns is `spinner_pixels.rs`'s.)
    src.set(|s| s.pending = true);
    settle(cx);
    assert!(drawn(cx, "working-row-spinner"));
    moves(&view, cx, 200);

    // Disconnected swaps to the static WifiOff icon and stops spinning.
    src.set(|s| s.stream_status = "reconnecting");
    settle(cx);
    assert!(drawn(cx, "working-row-disconnected"));
    assert!(!drawn(cx, "working-row-spinner"));

    // Reconnected: spinner returns, and reduced motion stills it.
    src.set(|s| s.stream_status = "connected");
    settle(cx);
    assert!(drawn(cx, "working-row-spinner"));
    cx.update(|_, cx| cx.set_reduce_motion(true));
    settle(cx);
    assert!(drawn(cx, "working-row-spinner"));
    assert_eq!(moves(&view, cx, 200), 0, "reduced motion stills spinner");

    // Turn ends: spinner unmounts.
    src.set(|s| s.pending = false);
    settle(cx);
    assert!(!drawn(cx, "working-row-spinner"));
}

#[test]
fn restore_files_spinner_animates_while_loading_and_respects_reduced_motion() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    assert!(drawn(cx, "restore-files-button"));
    assert!(!drawn(cx, "restore-files-spinner"));
    assert_eq!(moves(&view, cx, 100), 0);

    // Loading: History swaps to spinning Loader2.
    click(cx, "restore-files-button");
    assert!(drawn(cx, "restore-files-spinner"));
    moves(&view, cx, 200);

    // Reduced motion keeps the icon rendered but stills the animation.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    settle(cx);
    assert!(drawn(cx, "restore-files-spinner"));
    assert_eq!(moves(&view, cx, 200), 0, "reduced motion stills spinner");

    // Reply lands: back to static History, no redraws even with motion on.
    cx.update(|_, cx| cx.set_reduce_motion(false));
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"]}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    assert!(!drawn(cx, "restore-files-spinner"));
    assert_eq!(moves(&view, cx, 200), 0, "spinner stops after loading");
}

/// A skill's move to the background is spoken: macOS reads a live node's
/// value (GF927).
#[test]
fn a_skills_move_to_the_background_is_spoken() {
    for (status, body, selector, said) in [
        (
            200,
            r#"{"backgrounded":true}"#,
            "bg-moved-skill-1",
            "Moving to background…",
        ),
        (
            200,
            r#"{"backgrounded":false}"#,
            "bg-refused-skill-1",
            "This skill can't move to the background",
        ),
        (
            500,
            "err",
            "bg-failed-skill-1",
            "Couldn't reach the session",
        ),
    ] {
        claudius_a11y::probe::enable();
        let mut app = app();
        let src = Arc::new(Source::default());
        let (_view, cx) = open(&mut app, &src, vec![]);
        let skill = DisplayBlock::ToolUse {
            id: "skill-1".into(),
            name: "Skill".into(),
            input: json!({"skill": "deploy"}),
            result: None,
            started_at: None,
        };
        src.set(|s| {
            s.messages[1] = Arc::new(DisplayMessage::new("a1", Role::Assistant, vec![skill]));
            s.pending = true;
        });
        settle(cx);
        src.reply(status, body);
        click(cx, "tool-call-run-in-background");
        let node = cx
            .update(|window, _| claudius_a11y::probe::find(window, selector))
            .expect(selector);
        assert_eq!(node.value(), Some(said));
        assert_eq!(node.live(), Some(claudius_a11y::Live::Polite));
        // After a failure the button is back, and works (GF119).
        assert_eq!(drawn(cx, "tool-call-run-in-background"), status == 500);
        if status == 500 {
            let again = cx
                .update(|window, _| claudius_a11y::probe::find(window, "bg-btn-skill-1"))
                .expect("the button");
            assert_eq!(again.name(), Some("Try again"));
            src.reply(200, r#"{"backgrounded":true}"#);
            click(cx, "tool-call-run-in-background");
            assert!(drawn(cx, "tool-call-run-in-background-moved"));
            assert!(!drawn(cx, "tool-call-run-in-background-failed"));
        }
    }
}

/// `reply`, streaming.
fn streaming(uuid: &str, text: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, Role::Assistant, vec![DisplayBlock::text(text)]);
    m.streaming = Some(true);
    Arc::new(m)
}

/// U27a1a: a streaming reply's header dot pulses (`streamingLive ?
/// "animate-pulse"`, AssistantMessage.tsx:96) on the window's
/// one clock, with the working row's spinner under it for the whole turn.
/// The dot is still while the stream reconnects
/// (`!disconnected`, :75) and under reduced motion, and stops with the
/// stream.
#[test]
fn a_streaming_replys_dot_pulses_with_the_spinner() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    assert!(drawn(cx, "assistant-dot"));
    assert!(
        !drawn(cx, "assistant-dot-pulse"),
        "a settled reply's is still"
    );
    assert_eq!(moves(&view, cx, 100), 0);

    // The turn runs: the spinner alone.
    src.set(|s| s.pending = true);
    settle(cx);
    assert!(drawn(cx, "working-row-spinner"));
    moves(&view, cx, 350);

    // The reply starts streaming.
    src.set(|s| s.messages[1] = streaming("a1", "hi"));
    settle(cx);
    assert!(drawn(cx, "assistant-dot-pulse"));
    assert!(drawn(cx, "assistant-dot"));
    assert!(drawn(cx, "working-row-spinner"));
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves while streaming");

    // A delta lands 5 ms into a frame.
    cx.executor().advance_clock(Duration::from_millis(5));
    src.set(|s| s.messages[1] = streaming("a1", "hi there"));
    settle(cx);
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves after a delta");

    // A question pending hides the working row (MessageList.tsx:727-729):
    // the dot alone keeps the same pace.
    src.set(|s| {
        s.pending_asks.push(Prompt(json!({
            "requestId": "req-1",
            "toolUseId": "toolu_ask_1",
            "questions": []
        })))
    });
    settle(cx);
    assert!(!drawn(cx, "working-row-spinner"));
    assert!(drawn(cx, "assistant-dot-pulse"));
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves with the dot alone");

    // Reconnecting (CC 2.1.302): the dot stays, without its pulse.
    src.set(|s| s.stream_status = "reconnecting");
    settle(cx);
    assert!(drawn(cx, "assistant-dot"));
    assert!(!drawn(cx, "assistant-dot-pulse"));
    assert_eq!(moves(&view, cx, 200), 0, "still while reconnecting");

    // Reconnected, under reduced motion: drawn, and still.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    src.set(|s| s.stream_status = "connected");
    settle(cx);
    assert!(drawn(cx, "assistant-dot-pulse"));
    assert_eq!(moves(&view, cx, 200), 0, "reduced motion stills the dot");
    cx.update(|_, cx| cx.set_reduce_motion(false));
    settle(cx);
    assert!(moves(&view, cx, 200) >= 4, "it pulses again");

    // The stream ends: the dot stays, still, and the frames stop.
    src.set(|s| s.messages[1] = reply("a1", "hi there"));
    settle(cx);
    assert!(drawn(cx, "assistant-dot"));
    assert!(!drawn(cx, "assistant-dot-pulse"));
    assert_eq!(moves(&view, cx, 350), 0, "the pulse stops with the stream");
}

/// The visible text drawn inside `selector` in a fresh frame, in paint
/// order: what gpui-kit's text observation recorded (its text components,
/// and elements opted in with `.test_text`), as claudius-ui-driver's
/// `Drive::drawn_texts` reads it (U21d2, U21p3).
fn drawn_texts(cx: &mut VisualTestContext, selector: &'static str) -> Vec<String> {
    cx.update(|window, cx| {
        gpui_kit::base::test_support::begin_frame(window);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let within = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.update(|window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|t| t.visible() && !t.is_alternative())
            .filter(|t| within.contains(&t.bounds().center()))
            .map(|t| t.text().to_owned())
            .collect()
    })
}

/// cc-parity-2.1.311-restore-files-copy (U21p3), over the spec's session
/// and its dry run's three files (:43-112): both prompts are drawn
/// (:122-123); on the first one, Restore files opens the preview, whose title (:133), file count (:134) and note
/// (:136-141: later changes, your own and Bash's, are overwritten; files
/// only you or Bash changed are left as they are; nothing about "Unsaved")
/// are read as drawn; Cancel closes it with no rewind (:147-148).
#[test]
fn cc_2_1_311_the_restore_preview_says_later_edits_are_overwritten() {
    const SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000311rf01";
    claudius_a11y::probe::enable();
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    src.set(|s| {
        s.session_id = Some(SID.into());
        s.messages = vec![
            user(
                "user-msg-1",
                "Split the pricing module into tiers and update the tests.",
            ),
            reply(
                "a1",
                "Done. The pricing module is split into tiers, and the tests are updated.",
            ),
            user("user-msg-2", "Now run the formatter."),
        ];
    });
    settle(cx);
    // :122-123: both prompts drawn.
    let shown = drawn_texts(cx, "transcript").join("\n");
    assert!(shown.contains("Split the pricing module"), "{shown}");
    assert!(shown.contains("Now run the formatter."), "{shown}");
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["lib/pricing/index.ts","lib/pricing/tiers.ts","tests/pricing.test.ts"],"insertions":48,"deletions":17}}"#,
    );

    // :125-129: the first prompt's Restore files, on its hover.
    view.update(cx, |v, cx| v.set_hovered("m:user-msg-1", true, cx));
    settle(cx);
    let restore = cx
        .update(|window, _| claudius_a11y::probe::find(window, "restore-u-user-msg-1"))
        .and_then(|s| s.bounds)
        .expect("the first prompt's Restore files");
    cx.simulate_click(restore.center(), Modifiers::default());
    settle(cx);
    assert_eq!(
        src.requests(),
        [(
            format!("/api/sessions/{SID}/rewind"),
            Some(r#"{"userMessageId":"user-msg-1","dryRun":true}"#.into())
        )]
    );

    // :131-134.
    assert!(drawn(cx, "restore-files-dialog"));
    let preview = drawn_texts(cx, "restore-files-preview");
    assert_eq!(preview[0], "Restore files to this message?", "{preview:?}");
    assert!(preview.iter().any(|t| t == "3 files"), "{preview:?}");
    // :136-141.
    let note = drawn_texts(cx, "restore-files-preview-note").join("\n");
    assert!(note.contains("removing any it created since"), "{note}");
    assert!(
        note.contains("Later changes to them are overwritten, including your own edits and Bash's"),
        "{note}"
    );
    assert!(
        note.contains("files changed only by you or by Bash commands are left as they are."),
        "{note}"
    );
    assert!(!note.contains("Unsaved"), "{note}");

    // :147-148.
    click(cx, "restore-cancel");
    assert!(!drawn(cx, "restore-files-dialog"));
    assert_eq!(src.requests().len(), 1, "no rewind");
}

/// Rewind here is `disabled={rewinding}` (UserMessage.tsx:206): out of the
/// Tab order while its fork is out, a stop again once it settles
/// (T07b2d6a). Enter on it starts the fork and disables it under the
/// focus: Chromium blurs it and Shift-Tab goes on before it; natively it
/// keeps its place (as no Tab stop), so the keys still reach gpui-kit's
/// `Root` and Shift-Tab lands on Restore files.
#[test]
fn a_disabled_rewind_here_leaves_the_tab_order_and_keeps_its_place() {
    use gpui::{AppContext as _, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, WindowOptions};

    let app = app();
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.session_id = Some("sess-1".into());
        s.messages = vec![user("u1", "hello there"), reply("a1", "hi")];
    });
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| TranscriptView::new(source, "tab", ThemeName::Dark, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    let cx = &mut cx;
    cx.simulate_resize(size(px(900.), px(700.)));
    settle(cx);
    view.update(cx, |v, cx| v.set_hovered("m:u1", true, cx));
    settle(cx);
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    let press_focus = |cx: &mut VisualTestContext, selector: &'static str| {
        let b = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
        cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
        settle(cx);
        cx.update(|window, cx| window.focused(cx))
    };
    let tab_from = |cx: &mut VisualTestContext, from: &gpui::FocusHandle| {
        cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        settle(cx);
        cx.update(|window, cx| window.focused(cx))
    };
    let forking =
        |cx: &mut VisualTestContext| cx.read(|cx| view.read(cx).forking().map(str::to_owned));
    let rewind = press_focus(cx, "user-message-rewind").expect("Rewind here is focusable");
    let restore = press_focus(cx, "restore-files-button").expect("Restore files is focusable");
    assert_ne!(rewind, restore);
    assert_eq!(tab_from(cx, &restore), Some(rewind.clone()));

    // Enter on it: the fork is out (no reply yet), and it is disabled.
    cx.update(|window, cx| window.focus(&rewind, cx));
    settle(cx);
    let keystroke = Keystroke::parse("enter").unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
    assert_eq!(forking(cx).as_deref(), Some("u1"));
    assert_eq!(src.requests().len(), 1);
    assert_eq!(focused(cx), Some(rewind.clone()), "its place kept");
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(
        focused(cx),
        Some(restore.clone()),
        "Shift-Tab goes on before it"
    );
    let after = tab_from(cx, &restore);
    assert!(
        after.is_some() && after != Some(rewind.clone()),
        "Tab passes it by"
    );

    // The fork fails: a stop again, with the handle it had.
    src.reply(500, r#"{"error":"Message not found in session"}"#);
    settle(cx);
    assert_eq!(forking(cx), None);
    assert_eq!(tab_from(cx, &restore), Some(rewind));
    assert_eq!(src.requests().len(), 1, "one fork");
}

/// GF647: a view that isn't shown has no timer and records no tip, and its
/// first frame back is current.
#[test]
fn a_view_that_is_not_shown_rests() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    view.update(cx, |v, cx| v.set_tip_context(ctx(7.0), cx));
    view.update(cx, |v, cx| v.set_shown(false, cx));
    src.set(|s| {
        s.tips = Some(json!([
            {"id": "custom:c", "text": "Cooling", "cooldownSessions": 2},
            {"id": "custom:d", "text": "Plain"},
            {"id": "custom:e", "text": "Other"},
        ]));
        s.pending = true;
        s.messages.push(reply("a2", "more"));
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.tip_rotating() && !v.ticking());
        assert_eq!((v.tip_rotations(), v.ticks()), (0, 0));
        assert_eq!(v.actions().len(), 0);
    });
    assert_eq!(actions(&view, cx), []);
    view.update(cx, |v, cx| v.set_shown(true, cx));
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(v.tip_rotating());
        assert_eq!(v.transcript().rows.len(), 4, "before any frame");
    });
    settle(cx);
    assert_eq!(
        actions(&view, cx),
        [RowAction::TipShown {
            id: "custom:c".into(),
            startup_count: 7.0,
        }]
    );
}

/// GF322: each prompt's Restore files keeps its own state, and their dialogs
/// show one after the other.
#[test]
fn two_restores_keep_their_own_results() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, vec![]);
    src.set(|s| s.messages = vec![user("u1", "one"), reply("a1", "hi"), user("u2", "two")]);
    settle(cx);
    let shown = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        cx.read(|cx| view.read(cx).rewind().map(|r| r.uuid.clone()))
    };
    let preview = r#"{"result":{"canRewind":true,"filesChanged":["a.ts"]}}"#;
    // u1's preview, confirmed: its restore is out.
    view.update(cx, |v, cx| v.restore_files("u1", cx));
    src.reply(200, preview);
    settle(cx);
    click(cx, "restore-confirm");
    // u2's starts meanwhile and shows its preview first.
    view.update(cx, |v, cx| v.restore_files("u2", cx));
    settle(cx);
    let u1 = src.held.lock().unwrap().pop_front().unwrap();
    src.reply(200, preview);
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    assert_eq!(shown(&view, cx).as_deref(), Some("u2"));
    // u1's result doesn't take u2's place under the pointer.
    let _ = u1.send(FetchOutcome::Response {
        status: 200,
        body: preview.into(),
    });
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    assert_eq!(shown(&view, cx).as_deref(), Some("u2"));
    // u2 confirmed: u1's result shows, then u2's.
    click(cx, "restore-confirm");
    assert!(drawn(cx, "restore-files-done"));
    assert_eq!(shown(&view, cx).as_deref(), Some("u1"));
    assert_eq!(
        src.requests().last().unwrap().1.as_deref(),
        Some(r#"{"userMessageId":"u2","dryRun":false}"#)
    );
    src.reply(500, r#"{"error":"boom"}"#);
    settle(cx);
    assert_eq!(shown(&view, cx).as_deref(), Some("u1"));
    click(cx, "restore-done");
    assert!(drawn(cx, "restore-files-error"));
    assert_eq!(shown(&view, cx).as_deref(), Some("u2"));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(shown(&view, cx), None);
    assert!(!drawn(cx, "restore-files-dialog"));
}

/// GF284: the lock on an encrypted thinking block only.
#[test]
fn only_an_encrypted_thinking_block_has_the_lock() {
    for (text, redacted, lock) in [
        ("", Some(true), true),
        ("", None, false),
        ("hm", None, false),
    ] {
        let mut app = app();
        let src = Arc::new(Source::default());
        let (view, cx) = open(&mut app, &src, vec![]);
        // The default level leaves thinking out.
        view.update(cx, |v, cx| {
            v.set_verbose(claudius_chat::verbose::Verbose::Verbose, cx)
        });
        let block = DisplayBlock::Thinking {
            text: text.into(),
            redacted,
        };
        src.set(|s| {
            s.messages = vec![Arc::new(DisplayMessage::new(
                "a1",
                Role::Assistant,
                vec![block],
            ))]
        });
        settle(cx);
        assert_eq!(drawn(cx, "thinking-icon-Lock"), lock, "{text:?}");
        assert_eq!(drawn(cx, "thinking-icon-Brain"), !lock, "{text:?}");
    }
}

/// GF281: while a skill moves to the background, its button's icon turns.
#[test]
fn a_skill_moving_to_the_background_spins() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, vec![]);
    let skill = DisplayBlock::ToolUse {
        id: "skill-1".into(),
        name: "Skill".into(),
        input: json!({"skill": "deploy"}),
        result: None,
        started_at: None,
    };
    src.set(|s| {
        s.messages[1] = Arc::new(DisplayMessage::new("a1", Role::Assistant, vec![skill]));
        s.pending = true;
    });
    settle(cx);
    assert!(!drawn(cx, "run-in-background-spin"));
    click(cx, "tool-call-run-in-background");
    assert!(drawn(cx, "run-in-background-spin"));
    src.reply(200, r#"{"backgrounded":true}"#);
    settle(cx);
    assert!(!drawn(cx, "run-in-background-spin"));
}
