//! The transcript's cursors outside the cards (U21p11k): each control
//! shows the cursor its TS element gets in Chromium. A link and an element
//! with `cursor-pointer` (the prompt's bubble, `onJumpTo`'s target) show
//! the pointer; a plain `<button>` keeps the arrow, as Tailwind v4's
//! preflight sets no cursor (globals.css adds none): ThinkingBlock's
//! header, the `!` command's header, the reminder, hook
//! failure and compaction toggles, "Jump to latest", the peer header's
//! toggle and its open-sender button, the prompt's footer buttons, the
//! pill's "Slow your burn:" chips (its threshold `<Link>` has the
//! pointer), the working row's tip buttons and Restore files' dialog
//! buttons.
//!
//! GPUI has no public read of a frame's cursor, so this reads each
//! element's own style through GPUI's inspector (debug builds): picking,
//! the inspector takes the innermost element under the mouse, and its
//! `DivInspectorState` holds the element's base style, whose
//! `mouse_cursor` is what `.cursor_pointer()` sets (`None` is the arrow).
//! Each probe point is in the control's own padding or over its own text,
//! not over a child element, and the test checks the inspector picked the
//! control itself. A long prompt's fold isn't probed: under a 4 KB prompt
//! the inspector's picking hitboxes don't match the drawn bounds (it
//! picks the root over the fold). macOS (the CoreText text system).

#![cfg(all(target_os = "macos", debug_assertions))]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rate_limit::Levers;
use claudius_chat::script::Script;
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::tips::TipContext;
use claudius_chat::verbose::Verbose;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Bounds, Context, CursorStyle, DivInspectorState, Empty, Entity, FollowMode, IntoElement as _,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Pixels, Point,
    TestAppContext, TestDispatcher, VisualTestContext, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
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

/// What the inspector last saw of its active element: the element's
/// `mouse_cursor` (`None`: the arrow) and its bounds.
type Seen = Rc<RefCell<Option<(Option<CursorStyle>, Bounds<Pixels>)>>>;

/// A session's state, and its requests answered from a queue (dropped,
/// an error, once it is empty).
#[derive(Default)]
struct Session {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    replies: Mutex<VecDeque<FetchOutcome>>,
}

impl TranscriptSource for Session {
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

    fn fetch(&self, _: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let (tx, rx) = oneshot::channel();
        if let Some(o) = self.replies.lock().unwrap().pop_front() {
            let _ = tx.send(o);
        }
        Some(rx)
    }
}

/// `lines` as the session "s".
fn fixture(lines: &[EventLine]) -> Arc<dyn TranscriptSource> {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    Arc::new(src)
}

/// The session in an 1800 x 1000 px window (the inspector takes 30rem of
/// its width), set up by `setup`; `before` runs once the inspector is on
/// (keys and the list's own scrolling: picking, it takes every mouse
/// event).
fn open(
    app: &mut TestAppContext,
    source: Arc<dyn TranscriptSource>,
    setup: impl FnOnce(&mut TranscriptView, &mut Context<TranscriptView>),
    before: impl FnOnce(&Entity<TranscriptView>, &mut VisualTestContext),
) -> (&mut VisualTestContext, Seen) {
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Light, cx));
    view.update(cx, setup);
    cx.simulate_resize(size(px(1800.), px(1000.)));
    settle(cx);
    let seen: Seen = Rc::default();
    let sink = seen.clone();
    cx.update(|window, cx| {
        cx.register_inspector_element(move |_, _| {
            let sink = sink.clone();
            move |_, state: &DivInspectorState, _, _| {
                *sink.borrow_mut() = Some((state.base_style.mouse_cursor, state.bounds));
                Empty
            }
        });
        cx.set_inspector_renderer(Box::new(|inspector, window, cx| {
            div()
                .children(inspector.render_inspector_states(window, cx))
                .into_any_element()
        }));
        window.toggle_inspector(cx);
    });
    settle(cx);
    // After the inspector narrows the root (a new width lays the list out
    // again from its top).
    before(&view, cx);
    settle(cx);
    (cx, seen)
}

/// `verbose`, as the transcript's setting.
fn at(verbose: Verbose) -> impl FnOnce(&mut TranscriptView, &mut Context<TranscriptView>) {
    move |v, cx| v.set_verbose(verbose, cx)
}

/// Scrolls the transcript's list `dy` px down (negative: up), out of
/// following its tail.
fn scroll_by(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, dy: f32) {
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.list_state().set_follow_mode(FollowMode::Normal);
            v.list_state().scroll_by(px(dy));
        })
    });
    settle(cx);
}

/// The cursor of the element `selector` names, read at `at(bounds)`.
fn cursor(
    cx: &mut VisualTestContext,
    seen: &Seen,
    selector: &'static str,
    at: impl FnOnce(Bounds<Pixels>) -> Point<Pixels>,
) -> Option<CursorStyle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    // Away first, so the probe is a new hover.
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
    settle(cx);
    *seen.borrow_mut() = None;
    cx.simulate_mouse_move(at(b), None, Modifiers::default());
    settle(cx);
    let (style, picked) = seen
        .borrow_mut()
        .take()
        .unwrap_or_else(|| panic!("the inspector picked nothing at {selector}"));
    // The probe is the control's own: not a child, nor what covers it.
    assert_eq!(picked, b, "the probe at {selector} picked another element");
    style
}

/// `left` px into the box, halfway down: its left padding.
fn pad(left: f32) -> impl FnOnce(Bounds<Pixels>) -> Point<Pixels> {
    move |b| point(b.left() + px(left), b.center().y)
}

/// Inside the box's top-left corner, past its border: its padding (a tall
/// box's middle may be past the window's bottom).
fn corner(b: Bounds<Pixels>) -> Point<Pixels> {
    point(b.left() + px(2.), b.top() + px(4.))
}

/// `right` px in from the box's right edge, halfway down: its last text.
fn end(right: f32) -> impl FnOnce(Bounds<Pixels>) -> Point<Pixels> {
    move |b| point(b.right() - px(right), b.center().y)
}

/// The prompt's own controls: its bubble (`cursor-pointer`, the jump) and
/// the plain buttons in it.
#[test]
fn a_prompts_buttons_keep_the_arrow_and_its_bubble_the_pointer() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.peer("reviewer", "Please look at the diff before merging.");
    s.text("msg_P", "Looking.");
    s.user("<bash-input>ls -la</bash-input>\n<bash-stdout>total 0</bash-stdout>\n<bash-stderr></bash-stderr>");
    s.text("msg_B", "Listed.");
    s.user("A plain prompt.");
    s.text("msg_C", "Read.");
    s.result();
    let mut app = app();
    let (cx, seen) = open(
        &mut app,
        fixture(&s.lines()),
        at(Verbose::Normal),
        |_, _| {},
    );
    // UserMessage.tsx:113-123: `cursor-pointer` on the bubble.
    assert_eq!(
        cursor(cx, &seen, "user-bubble", corner),
        Some(CursorStyle::PointingHand)
    );
    // UserMessage.tsx:359-370: a `<button>`, `px-2`.
    assert_eq!(cursor(cx, &seen, "bash-header", pad(3.)), None);
    // PeerMessageHeader.tsx:129-153: two `<button>`s, the toggle's last
    // text its ▸, the open button `p-0.5`.
    assert_eq!(cursor(cx, &seen, "peer-header", end(2.)), None);
    assert_eq!(cursor(cx, &seen, "user-message-peer-open", pad(1.)), None);
    // UserMessage.tsx:170-177: the footer's Copy `<button>` (its label).
    assert_eq!(cursor(cx, &seen, "user-copy-hidden", end(2.)), None);
}

/// ThinkingBlock's header (ThinkingBlock.tsx:52-58, `px-3`).
#[test]
fn the_thinking_header_keeps_the_arrow() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.thinking("msg_1", "Which one?");
    s.text("msg_1", "Done.");
    s.result();
    let mut app = app();
    let (cx, seen) = open(
        &mut app,
        fixture(&s.lines()),
        at(Verbose::Verbose),
        |_, _| {},
    );
    assert_eq!(cursor(cx, &seen, "thinking-toggle", pad(4.)), None);
}

/// SystemPill's toggles (SystemPill.tsx:277-288, :311-317, :396-404): plain
/// `<button>`s (`px-1`, `px-1.5`).
#[test]
fn the_pills_toggles_keep_the_arrow() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("<system-reminder>\nmemory: the memory file\n</system-reminder>\nCarry on.");
    s.text("msg_1", "Carrying on.");
    s.hook("SessionStart", "SessionStart", Some("boom"));
    s.result();
    s.compact_summary("The conversation so far.");
    s.user("And then?");
    s.text("msg_2", "Then the rest.");
    s.result();
    let mut app = app();
    let (cx, seen) = open(
        &mut app,
        fixture(&s.lines()),
        at(Verbose::Normal),
        |_, _| {},
    );
    assert_eq!(cursor(cx, &seen, "reminder-toggle", pad(2.)), None);
    assert_eq!(cursor(cx, &seen, "hook-failure-toggle", pad(2.)), None);
    assert_eq!(cursor(cx, &seen, "compact-summary-toggle", pad(2.)), None);
}

/// "Jump to latest" (MessageList.tsx:801-823): a `<button>`, `px-3`.
#[test]
fn jump_to_latest_keeps_the_arrow() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..16 {
        s.user(&format!("Prompt {i}."));
        s.text(
            &format!("msg_{i}"),
            &format!("Reply {i}.\n\n{}", "Line.\n\n".repeat(4)),
        );
        s.result();
    }
    let mut app = app();
    let (cx, seen) = open(
        &mut app,
        fixture(&s.lines()),
        at(Verbose::Normal),
        |view, cx| {
            scroll_by(view, cx, -4000.);
        },
    );
    assert_eq!(cursor(cx, &seen, "jump-to-latest", pad(4.)), None);
}

/// SystemPill.tsx:719-745: the "Slow your burn:" chips, two `<button>`s
/// (`px-1.5`) and the threshold's `<Link>`.
#[test]
fn the_pills_chips_keep_the_arrow_and_its_threshold_link_the_pointer() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go on.");
    s.text("msg_1", "Going.");
    s.rate_limit(
        json!({"status": "allowed_warning", "rateLimitType": "five_hour",
        "utilization": 0.82, "resetsAt": DEMO_START_MS / 1000.0 + 7200.0,
        "overageStatus": "allowed"}),
    );
    s.result();
    let levers = |v: &mut TranscriptView, cx: &mut Context<TranscriptView>| {
        v.set_levers(
            Levers {
                model: Some("claude-opus-4-5".into()),
                effort: Some("high".into()),
                subscription_type: Some("max".into()),
            },
            cx,
        )
    };
    let mut app = app();
    let (cx, seen) = open(&mut app, fixture(&s.lines()), levers, |_, _| {});
    assert_eq!(cursor(cx, &seen, "rate-limit-try-sonnet", pad(2.)), None);
    assert_eq!(cursor(cx, &seen, "rate-limit-try-effort", pad(2.)), None);
    assert_eq!(
        cursor(cx, &seen, "rate-limit-threshold", pad(2.)),
        Some(CursorStyle::PointingHand)
    );
}

fn message(uuid: &str, role: claudius_client::Role, text: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, role, vec![DisplayBlock::text(text)]);
    m.created_at = Some(1_700_000_000_000.0);
    Arc::new(m)
}

/// A session with one prompt and one reply, `pending` (working) or not.
fn one_turn(pending: bool) -> Arc<Session> {
    let mut state = ChatState::new("s");
    state.session_id = Some("sess-1".into());
    state.messages = vec![
        message("u1", claudius_client::Role::User, "hello there"),
        message("a1", claudius_client::Role::Assistant, "hi"),
    ];
    state.pending = pending;
    let src = Session::default();
    *src.state.lock().unwrap() = Some(state);
    Arc::new(src)
}

/// SpinnerTip.tsx:148-166: the tip's `/command` and its dismiss, plain
/// `<button>`s (the dismiss `p-0.5`).
#[test]
fn the_tips_buttons_keep_the_arrow() {
    let setup = |v: &mut TranscriptView, cx: &mut Context<TranscriptView>| {
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v.set_tip_rng(Box::new(|| 0.0));
        v.set_tip_context(
            TipContext {
                open_tabs: 1,
                startup_count: 50.0,
                ..TipContext::default()
            },
            cx,
        );
    };
    let mut app = app();
    let (cx, seen) = open(&mut app, one_turn(true), setup, |_, _| {});
    assert_eq!(cursor(cx, &seen, "spinner-tip-command", end(2.)), None);
    assert_eq!(cursor(cx, &seen, "spinner-tip-dismiss", pad(1.)), None);
}

/// RewindFilesButton.tsx:205-210, :240-245: the dialog's Cancel and
/// Restore files, plain `<button>`s (`px-3`).
#[test]
fn restore_files_dialog_buttons_keep_the_arrow() {
    let src = one_turn(false);
    src.replies.lock().unwrap().push_back(FetchOutcome::Response {
        status: 200,
        body: r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#.into(),
    });
    let mut app = app();
    let (cx, seen) = open(
        &mut app,
        src,
        |_, _| {},
        |_, cx| {
            // Tab 2 is the prompt's Restore files: Enter asks for the dry run,
            // whose answer opens the dialog.
            for _ in 0..2 {
                cx.update(|window, cx| window.focus_next(cx));
                settle(cx);
            }
            let enter = Keystroke::parse("enter").expect("a key");
            cx.simulate_event(KeyDownEvent {
                keystroke: enter.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            cx.simulate_event(KeyUpEvent { keystroke: enter });
            settle(cx);
            assert!(
                cx.debug_bounds("restore-files-preview").is_some(),
                "the dialog"
            );
        },
    );
    assert_eq!(cursor(cx, &seen, "restore-cancel", pad(4.)), None);
    assert_eq!(cursor(cx, &seen, "restore-confirm", pad(4.)), None);
}
