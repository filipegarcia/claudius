//! A chat's code blocks and prose width in a headless GPUI window: Copy on
//! every block and Execute on a reply's `!` shell block (`CodeBlock.tsx`,
//! GF06), and `maxProseWidth`, which tables and code blocks don't keep to
//! (`Markdown.tsx`, GF08). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::markdown::prose_max_cols;
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, Role};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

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

/// The session showing `messages`.
fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    messages: Vec<Arc<DisplayMessage>>,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    src.set(|s| {
        s.session_id = Some("sess-1".into());
        s.messages = messages;
    });
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, "tab", ThemeName::Dark, cx));
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    (view, cx)
}

fn width(cx: &mut VisualTestContext, selector: &'static str) -> f32 {
    let b = cx.debug_bounds(selector);
    f32::from(
        b.unwrap_or_else(|| panic!("{selector} is drawn"))
            .size
            .width,
    )
}

/// Clicks without a forced draw after it: the view must ask for its own.
fn click_only(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(b.center(), Modifiers::default());
    cx.run_until_parked();
}

fn type_password(cx: &mut VisualTestContext) {
    cx.simulate_input("pw");
    settle(cx);
}

const BANG: &str = "Run this:\n\n```bash\n!echo hi\n```";

#[test]
fn copy_is_on_every_block_and_execute_only_on_a_reply_s_bang_block() {
    for (message, execute) in [
        (reply("a1", BANG), true),
        (reply("a1", "```bash\necho hi\n```"), false),
        (reply("a1", "```js\n!hi\n```"), false),
        (reply("a1", "```\nplain\n```"), false),
        (user("u1", BANG), false),
    ] {
        let mut app = app();
        let (_, cx) = open(
            &mut app,
            &Arc::new(Source::default()),
            vec![message.clone()],
        );
        assert!(drawn(cx, "codeblock-lang"), "{message:?}");
        assert!(drawn(cx, "codeblock-copy"), "{message:?}");
        assert_eq!(drawn(cx, "codeblock-execute"), execute, "{message:?}");
    }
}

#[test]
fn copy_takes_the_code() {
    let mut app = app();
    let (_, cx) = open(
        &mut app,
        &Arc::new(Source::default()),
        vec![reply("a1", BANG)],
    );
    click(cx, "codeblock-copy");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("!echo hi"));
}

#[test]
fn execute_runs_the_command_and_shows_its_output() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, vec![reply("a1", BANG)]);
    click_only(cx, "codeblock-execute");
    settle(cx);
    assert!(drawn(cx, "codeblock-spin"));
    // Still running: a second click asks for nothing.
    click_only(cx, "codeblock-execute");
    let sent = src.requests();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "/api/sessions/sess-1/bash");
    assert_eq!(sent[0].1.as_deref(), Some(r#"{"command":"echo hi"}"#));
    assert!(!drawn(cx, "codeblock-execute-output"));
    src.reply(
        200,
        r#"{"stdout":"hi\n","stderr":"","exitCode":0,"truncated":false,"timedOut":false}"#,
    );
    cx.run_until_parked();
    assert!(drawn(cx, "codeblock-execute-result"));
}

#[test]
fn a_sudo_command_asks_for_the_password_first() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, vec![reply("a1", "```sh\n!sudo ls\n```")]);
    click_only(cx, "codeblock-execute");
    assert!(drawn(cx, "codeblock-sudo-modal"));
    assert_eq!(src.requests(), []);
    // Escape cancels.
    settle(cx);
    type_password(cx);
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!drawn(cx, "codeblock-sudo-modal"));
    assert_eq!(src.requests(), []);
    // An empty password isn't sent; Enter sends a typed one, once.
    click(cx, "codeblock-execute");
    click(cx, "codeblock-sudo-run");
    assert_eq!(src.requests(), []);
    click(cx, "codeblock-sudo-password");
    type_password(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    let sent = src.requests();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let body: Value = serde_json::from_str(sent[0].1.as_deref().unwrap()).unwrap();
    assert_eq!(body, json!({"command": "sudo ls", "sudoPassword": "pw"}));
    assert!(!drawn(cx, "codeblock-sudo-modal"));
}

#[test]
fn max_prose_width_reads_as_the_ts_reads_it() {
    for (value, cols) in [
        (json!(80), Some(80.)),
        (json!("80"), Some(80.)),
        (json!(12), Some(40.)),
        (json!(0), None),
        (json!(-3), None),
        (json!("wide"), None),
        (json!(null), None),
    ] {
        assert_eq!(prose_max_cols(Some(&value)), cols, "{value}");
    }
    assert_eq!(prose_max_cols(None), None);
}

#[test]
fn max_prose_width_caps_prose_and_leaves_tables_and_code_alone() {
    let long = "word ".repeat(80);
    let quote = format!("> {long}");
    let list = format!("- {long}");
    let heading = format!("## {long}");
    for prose in [long.as_str(), &quote, &list, &heading] {
        let mut app = app();
        let (view, cx) = open(
            &mut app,
            &Arc::new(Source::default()),
            vec![reply("a1", prose)],
        );
        assert!(!drawn(cx, "prose-cap"), "no cap by default");
        view.update(cx, |v, cx| v.set_prose_max_cols(Some(30.), cx));
        cx.run_until_parked();
        let narrow = width(cx, "prose-cap");
        view.update(cx, |v, cx| v.set_prose_max_cols(Some(60.), cx));
        cx.run_until_parked();
        let wide = width(cx, "prose-cap");
        // A quote or list also has its indent inside the cap.
        assert!(
            (wide / narrow - 2.).abs() < 0.15,
            "{narrow} {wide}: {prose}"
        );
        view.update(cx, |v, cx| v.set_prose_max_cols(None, cx));
        cx.run_until_parked();
        assert!(!drawn(cx, "prose-cap"));
    }
    let blocks = format!("| a | b |\n|---|---|\n| {long} | {long} |\n\n```js\nx\n```");
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &Arc::new(Source::default()),
        vec![reply("a1", &blocks)],
    );
    let full = width(cx, "codeblock");
    view.update(cx, |v, cx| v.set_prose_max_cols(Some(40.), cx));
    settle(cx);
    assert!(!drawn(cx, "prose-cap"), "a table or code block is capped");
    assert_eq!(width(cx, "codeblock"), full);
    assert!(full > 600., "{full}");
}

/// GF616: a long line stays one line and a wide table keeps its columns;
/// the wheel brings the end of both into view, and only sideways.
#[test]
fn long_lines_and_wide_tables_scroll_sideways() {
    let cells = |s: &str| format!("|{}", format!(" {s} |").repeat(12));
    let code = |line: &str| format!("```js\n{line}\n```");
    let table = [cells("a long column"), cells("---"), cells("a long column")].join("\n");
    let mut app = app();
    let (_, cx) = open(
        &mut app,
        &Arc::new(Source::default()),
        vec![reply("a1", &code("x"))],
    );
    let short = cx.debug_bounds("codeblock").unwrap().size.height;
    for (text, track) in [
        (code(&"long ".repeat(40)), "codeblock-track"),
        (table, "table-track"),
    ] {
        let mut app = self::app();
        let message = reply("a1", &format!("Above.\n\n{text}"));
        let (_, cx) = open(&mut app, &Arc::new(Source::default()), vec![message]);
        cx.simulate_resize(size(px(800.), px(600.)));
        settle(cx);
        if track == "codeblock-track" {
            let height = cx.debug_bounds("codeblock").unwrap().size.height;
            assert_eq!(height, short, "one line");
        }
        let at = cx.debug_bounds(track).expect(track);
        assert!(at.right() > px(800.), "{track}: {at:?}");
        let mut wheel = |x: f32, y: f32| {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(at.left() + px(40.), at.center().y),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(x), px(y))),
                ..Default::default()
            });
            settle(cx);
            cx.debug_bounds(track).expect(track)
        };
        assert_eq!(wheel(0., -40.).left(), at.left(), "{track}: up and down");
        let end = wheel(-5000., 0.);
        assert!(end.left() < at.left(), "{track} scrolled: {end:?}");
        assert!(end.right() < px(800.), "{track}'s end is in view: {end:?}");
    }
}
