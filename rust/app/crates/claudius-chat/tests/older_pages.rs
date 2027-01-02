//! GF138: scrolling to the top of a chat loads older messages
//! (`MessageList.tsx`'s `IntersectionObserver` over the top row, and the
//! scroll position it restores when a page lands), through the drawn list:
//! wheel events, the rows' painted bounds, and the requests the real
//! client (`ChatState::load_older`) makes. In a headless GPUI window
//! (CoreText for real heights), so macOS only.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::rows::Row;
use claudius_chat::verbose::Verbose;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::FixedEnv;
use claudius_client::effect::{Effect, FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Bounds, Entity, InputEvent as _, Modifiers, Pixels, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Inner {
    state: ChatState,
    env: FixedEnv,
    /// No transport: a tab that rests.
    resting: bool,
    in_flight: Option<(FetchRequest, Vec<oneshot::Sender<()>>)>,
    urls: Vec<String>,
    subscribers: Vec<UnboundedSender<TranscriptChange>>,
}

impl Inner {
    fn changed(&mut self) {
        self.subscribers.retain(|tx| {
            tx.unbounded_send(TranscriptChange {
                session_id: "chat".into(),
            })
            .is_ok()
        });
    }
}

/// One session over the real client, its pages answered by the test.
#[derive(Clone)]
struct Pages(Arc<Mutex<Inner>>);

/// A prompt of `lines` paragraphs, as a JSONL record.
fn record(uuid: &str, lines: usize) -> Value {
    let text = (0..lines.max(1))
        .map(|i| format!("{uuid}, paragraph {i}."))
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "type": "user",
        "uuid": uuid,
        "timestamp": "2025-01-02T10:00:00.000Z",
        "message": { "role": "user", "content": text },
    })
}

/// `n` records, `{name}-0` first, of unlike heights.
fn page(name: &str, n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| record(&format!("{name}-{i}"), 1 + (i * 5) % 7))
        .collect()
}

impl Pages {
    /// A live session of `n` prompts (`live-0`…) of `lines` paragraphs,
    /// with more above.
    fn new(n: usize, lines: usize) -> Self {
        let mut state = ChatState::new("tab");
        let mut env = FixedEnv::new(1_800_000_000_000.0);
        let mut events = vec![json!({ "type": "ready", "sessionId": "chat" })];
        events.extend(
            (0..n)
                .map(|i| json!({ "type": "sdk", "message": record(&format!("live-{i}"), lines) })),
        );
        events.push(json!({ "type": "replay_done", "hasMoreAbove": true }));
        for mut ev in events {
            env.now += 1000.0;
            // The server stamps each event; without it a paged prompt, which
            // has its time, would count as the latest one.
            ev["at"] = json!(env.now);
            let _ = state.on_message(&ev.to_string(), &mut env);
        }
        state.session_id = Some("chat".into());
        Pages(Arc::new(Mutex::new(Inner {
            state,
            env,
            resting: false,
            in_flight: None,
            urls: Vec::new(),
            subscribers: Vec::new(),
        })))
    }

    fn urls(&self) -> Vec<String> {
        self.0.lock().unwrap().urls.clone()
    }

    fn settle_with(&self, outcome: FetchOutcome) {
        let mut guard = self.0.lock().unwrap();
        let inner = &mut *guard;
        let (req, done) = inner.in_flight.take().expect("a page in flight");
        let _ = inner.state.fetch_settled(req.id, outcome, &mut inner.env);
        inner.changed();
        for tx in done {
            let _ = tx.send(());
        }
    }

    fn serve(&self, messages: Vec<Value>, has_more: bool) {
        self.settle_with(FetchOutcome::Response {
            status: 200,
            body: json!({ "messages": messages, "hasMore": has_more }).to_string(),
        });
    }

    fn event(&self, mut ev: Value) {
        let mut guard = self.0.lock().unwrap();
        let inner = &mut *guard;
        inner.env.now += 1000.0;
        ev["at"] = json!(inner.env.now);
        let _ = inner.state.on_message(&ev.to_string(), &mut inner.env);
        inner.changed();
    }

    fn set_resting(&self, on: bool) {
        let mut inner = self.0.lock().unwrap();
        inner.resting = on;
        inner.changed();
    }
}

impl TranscriptSource for Pages {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        assert_eq!(session_id, "chat");
        f(&self.0.lock().unwrap().state);
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.0.lock().unwrap().subscribers.push(tx);
        rx
    }

    /// As the live source (`claudius-app/src/transcripts.rs`): a page
    /// already in flight is waited for, not asked for again.
    fn load_older(&self, _: &str) -> Option<oneshot::Receiver<()>> {
        let mut guard = self.0.lock().unwrap();
        let inner = &mut *guard;
        if inner.resting {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        if let Some((_, waiting)) = &mut inner.in_flight {
            waiting.push(tx);
            return Some(rx);
        }
        let req = inner
            .state
            .load_older(&mut inner.env)
            .into_iter()
            .find_map(|e| match e {
                Effect::Fetch(f) => Some(f),
                _ => None,
            })?;
        inner.urls.push(req.url.clone());
        inner.in_flight = Some((req, vec![tx]));
        inner.changed();
        Some(rx)
    }
}

fn before(uuid: &str) -> String {
    format!("/api/sessions/chat/transcript?before={uuid}&limit=50")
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

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// Runs the tasks and draws, more often than any page needs.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..6 {
        cx.run_until_parked();
        draw(cx);
    }
    cx.run_until_parked();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    pages: &Pages,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = Arc::new(pages.clone());
    // Its first frame has its real size, as a pane's does.
    let window = app.open_window(size(px(900.), px(500.)), |_, cx| {
        TranscriptView::new(source, "chat", ThemeName::Dark, cx)
    });
    let view = window.root(app).unwrap();
    let cx = VisualTestContext::from_window(window.into(), app).into_mut();
    settle(cx);
    (view, cx)
}

/// A wheel event over the transcript: positive `dy` scrolls up.
fn wheel_event(cx: &mut VisualTestContext, dy: f32) -> ScrollEvent {
    let b = cx.debug_bounds("transcript").expect("the transcript");
    ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    }
}

fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let ev = wheel_event(cx, dy);
    cx.simulate_event(ev);
    settle(cx);
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// How much is scrolled away above the window.
fn above(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> f32 {
    read(view, cx, |v| {
        -f32::from(v.list_state().scroll_px_offset_for_scrollbar().y)
    })
}

/// Row `key` where it was last painted.
fn painted(cx: &mut VisualTestContext, key: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(format!("row-{key}").into_boxed_str()))
}

/// Scrolls up until `to` px are above the window.
fn scroll_to_above(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, to: f32) {
    for _ in 0..200 {
        let now = above(view, cx);
        if (now - to).abs() < 0.5 {
            return;
        }
        wheel(cx, (now - to).min(400.));
    }
    panic!("never got to {to}px: {}", above(view, cx));
}

fn first_row(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Row {
    read(view, cx, |v| v.transcript().rows[0].clone())
}

fn same_place(cx: &mut VisualTestContext, key: &str, was: Bounds<Pixels>, when: &str) {
    let now = painted(cx, key).unwrap_or_else(|| panic!("{key} isn't drawn {when}"));
    let off = f32::from(now.top() - was.top()).abs();
    assert!(off < 0.6, "{key} moved {off}px {when}: {was:?} -> {now:?}");
    assert_eq!(now.size, was.size, "{key} {when}");
}

#[test]
fn near_the_top_one_page_is_asked_for_and_the_reader_stays_in_place() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    // Opened at the bottom of a long chat: nothing is asked for.
    assert!(read(&view, cx, |v| v.following()));
    assert!(above(&view, cx) > 800., "a chat taller than the overdraw");
    assert_eq!(pages.urls(), [""; 0]);

    // Up, but the top row is still more than 200px away.
    scroll_to_above(&view, cx, 300.);
    assert_eq!(pages.urls(), [""; 0]);

    // Within 200px of it: the page before the first message, once, however
    // much the reader scrolls while it is on its way.
    scroll_to_above(&view, cx, 230.);
    assert_eq!(pages.urls(), [before("live-0")]);
    assert_eq!(first_row(&view, cx), Row::Older { loading: true });
    for dy in [30., 20., -40., 25.] {
        wheel(cx, dy);
    }
    assert_eq!(pages.urls(), [before("live-0")]);

    // It lands: the message being read doesn't move, in the first frame
    // or later, and the reader is no longer near the top.
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    let kept = rows_of(&view, cx);
    pages.serve(page("p1", 50), true);
    cx.run_until_parked();
    draw(cx);
    same_place(cx, "m:live-0", was, "in the first frame");
    settle(cx);
    same_place(cx, "m:live-0", was, "later");
    assert!(above(&view, cx) >= 800.);
    assert_eq!(first_row(&view, cx), Row::Older { loading: false });
    assert!(!read(&view, cx, |v| v.following()));
    assert_eq!(pages.urls(), [before("live-0")]);

    // Only the page's rows were built: the others are the same rows.
    let now = rows_of(&view, cx);
    assert_eq!(now.len(), kept.len() + 50);
    for (a, b) in kept.iter().zip(&now[50..]) {
        assert!(Arc::ptr_eq(a, b), "{} was built again", a.uuid);
    }

    // Further up, the next page's cursor is this page's first message.
    scroll_to_above(&view, cx, 100.);
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
}

fn rows_of(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
) -> Vec<Arc<claudius_chat::rows::UserRow>> {
    read(view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::User(u) => Some(u.clone()),
                _ => None,
            })
            .collect()
    })
}

/// At the very top the list's first visible row is the one the page
/// replaces, and the rows over the message have no height yet.
#[test]
fn at_the_very_top_the_first_message_stays_in_place() {
    for scrolled in [0., 12.] {
        let mut app = app();
        let pages = Pages::new(12, 8);
        let (view, cx) = open(&mut app, &pages);
        scroll_to_above(&view, cx, scrolled);
        let top = read(&view, cx, |v| v.list_state().logical_scroll_top());
        assert_eq!(top.item_ix, 0, "the top row is the first one visible");
        assert_eq!(pages.urls(), [before("live-0")]);
        let was = painted(cx, "m:live-0").expect("live-0 is drawn");

        pages.serve(page("p1", 50), true);
        cx.run_until_parked();
        draw(cx);
        same_place(cx, "m:live-0", was, "in the first frame");
        settle(cx);
        same_place(cx, "m:live-0", was, "later");
        // The page's last message fills the space over it.
        let last = painted(cx, "m:p1-49").expect("p1-49 is drawn");
        assert!(f32::from(last.bottom() - was.top()).abs() < 0.6);
        // Not thrown to the new top, which would load every page there is.
        assert_eq!(pages.urls(), [before("live-0")]);
        // And the list scrolls from there.
        wheel(cx, 40.);
        let now = painted(cx, "m:live-0").expect("live-0 is drawn");
        assert!((f32::from(now.top() - was.top()) - 40.).abs() < 0.6);
    }
}

/// A wheel event (a trackpad sends one per frame) between the page landing
/// and the next frame counts from the last frame's rows: "row 3 is the
/// first visible one" would then name a row of the new page.
#[test]
fn a_wheel_event_before_the_next_frame_does_not_lose_the_place() {
    let mut app = app();
    let pages = Pages::new(60, 1);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 230.);
    assert_eq!(pages.urls(), [before("live-0")]);
    let (ix, key) = read(&view, cx, |v| {
        let ix = v.list_state().logical_scroll_top().item_ix;
        (ix, v.transcript().rows[ix].key())
    });
    assert!(ix >= 3, "short rows: {ix}");
    let was = painted(cx, &key).expect("the first visible row is drawn");
    let ev = wheel_event(cx, 5.);
    pages.serve(page("p1", 50), true);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.refresh(cx));
        window.dispatch_event(ev.to_platform_input(), cx);
    });
    settle(cx);
    let now = painted(cx, &key).expect("the row being read is drawn");
    let off = f32::from(now.top() - was.top()).abs();
    assert!(off <= 5.6, "moved {off}px");
    assert_eq!(pages.urls(), [before("live-0")]);
}

/// The observer reports a row that is still in view after a page: another
/// page follows, until the row is away or nothing is left.
#[test]
fn a_page_that_leaves_the_top_row_in_view_is_followed_by_the_next() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 0.);
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    pages.serve(page("p1", 1), true);
    settle(cx);
    same_place(cx, "m:live-0", was, "after a short page");
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
    // The last page: nothing is left, so nothing more is asked for.
    pages.serve(page("p2", 1), false);
    settle(cx);
    assert!(!matches!(first_row(&view, cx), Row::Older { .. }));
    for dy in [500., 500., -200., 500.] {
        wheel(cx, dy);
    }
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
}

/// A chat that doesn't fill the window has its top row in view from the
/// start; its reader is at the bottom and stays there.
#[test]
fn a_chat_shorter_than_the_window_fills_it_and_follows_the_bottom() {
    let mut app = app();
    let pages = Pages::new(1, 1);
    let (view, cx) = open(&mut app, &pages);
    assert_eq!(pages.urls(), [before("live-0")]);
    pages.serve(page("p1", 1), true);
    settle(cx);
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
    assert!(read(&view, cx, |v| v.following()));
    pages.serve(page("p2", 50), true);
    settle(cx);
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
    assert!(read(&view, cx, |v| v.following()));
    let vp = read(&view, cx, |v| v.list_state().viewport_bounds());
    let last = painted(cx, "m:live-0").expect("the last message is drawn");
    assert!(last.bottom() <= vp.bottom() && last.bottom() > vp.bottom() - px(80.));
}

/// A page landing while the list follows the bottom (find's, a task's), or
/// after the reader jumped back there, moves nothing.
#[test]
fn a_page_does_not_take_a_reader_off_the_bottom_or_undo_a_jump() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    let was = painted(cx, "m:live-11").expect("the last message is drawn");
    assert!(pages.load_older("chat").is_some());
    settle(cx);
    pages.serve(page("p1", 50), true);
    settle(cx);
    assert!(read(&view, cx, |v| v.following()));
    same_place(cx, "m:live-11", was, "while following");

    // "Jump to latest" with a page on its way.
    scroll_to_above(&view, cx, 0.);
    assert_eq!(pages.urls(), [before("live-0"), before("p1-0")]);
    let jump = cx.debug_bounds("jump-to-latest").expect("the jump button");
    cx.simulate_click(jump.center(), Modifiers::none());
    pages.serve(page("p2", 50), true);
    settle(cx);
    assert!(read(&view, cx, |v| v.following()));
    same_place(cx, "m:live-11", was, "after the jump");

    // A jump between the page landing and the next frame wins.
    scroll_to_above(&view, cx, 0.);
    pages.serve(page("p3", 50), true);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.refresh(cx);
            assert!(v.jump_to_row_uuid("p3-30", cx));
        });
    });
    settle(cx);
    let top = read(&view, cx, |v| v.list_state().logical_scroll_top());
    let key = read(&view, cx, |v| v.transcript().rows[top.item_ix].key());
    assert_eq!((key.as_str(), top.offset_in_item), ("m:p3-30", px(0.)));
    assert_eq!(pages.urls().len(), 3);
}

/// An error status ends the paging, as in the TS (the cursor can't move).
#[test]
fn an_error_status_ends_the_paging() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 100.);
    pages.settle_with(FetchOutcome::Response {
        status: 400,
        body: json!({ "error": "before uuid not found" }).to_string(),
    });
    settle(cx);
    assert!(!matches!(first_row(&view, cx), Row::Older { .. }));
    for dy in [500., -100., 500.] {
        wheel(cx, dy);
    }
    assert_eq!(pages.urls(), [before("live-0")]);
}

/// A request that never got an answer is asked again when the reader
/// scrolls, and not in a loop until then.
#[test]
fn a_failed_request_is_asked_again_by_the_next_scroll() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 100.);
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    pages.settle_with(FetchOutcome::Failed("TypeError: Failed to fetch".into()));
    settle(cx);
    settle(cx);
    assert_eq!(pages.urls(), [before("live-0")]);
    assert_eq!(first_row(&view, cx), Row::Older { loading: false });
    same_place(cx, "m:live-0", was, "after the failure");

    // At the very top a wheel event moves nothing and still counts.
    wheel(cx, 400.);
    assert_eq!(pages.urls(), [before("live-0"), before("live-0")]);
    pages.settle_with(FetchOutcome::Failed("TypeError: Failed to fetch".into()));
    settle(cx);
    assert_eq!(pages.urls().len(), 2);
    wheel(cx, 400.);
    assert_eq!(pages.urls().len(), 3);
    pages.serve(page("p1", 50), true);
    settle(cx);
    assert_eq!(pages.urls().len(), 3);
}

/// A resting tab has nothing to ask; once it wakes, the top row in view is
/// enough.
#[test]
fn a_woken_tab_asks_without_a_scroll() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    pages.set_resting(true);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 0.);
    wheel(cx, 100.);
    assert_eq!(pages.urls(), [""; 0]);
    pages.set_resting(false);
    settle(cx);
    assert_eq!(pages.urls(), [before("live-0")]);
}

/// A page the chat's level hides entirely is progress, not a failure: the
/// next one is asked for from its cursor.
#[test]
fn a_page_of_hidden_messages_is_followed_by_the_next() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    view.update(cx, |v, cx| v.set_verbose(Verbose::Compact, cx));
    settle(cx);
    scroll_to_above(&view, cx, 100.);
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    let thinking = json!({
        "type": "assistant",
        "uuid": "hidden-0",
        "timestamp": "2025-01-02T10:00:00.000Z",
        "message": {
            "id": "msg_hidden",
            "role": "assistant",
            "content": [{ "type": "thinking", "thinking": "Hm." }],
        },
    });
    let rows = read(&view, cx, |v| v.transcript().rows.len());
    pages.serve(vec![thinking], true);
    settle(cx);
    assert_eq!(read(&view, cx, |v| v.transcript().rows.len()), rows);
    assert_eq!(pages.urls(), [before("live-0"), before("hidden-0")]);
    same_place(cx, "m:live-0", was, "after a hidden page");
}

/// GF199: a page whose messages are all hidden can still add a pill at the
/// top; a reader at the very top stays on their row.
#[test]
fn a_pill_from_a_hidden_page_does_not_move_the_reader() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    view.update(cx, |v, cx| v.set_verbose(Verbose::Compact, cx));
    settle(cx);
    scroll_to_above(&view, cx, 0.);
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    let rows = read(&view, cx, |v| v.transcript().rows.len());
    let thinking = json!({
        "type": "assistant",
        "uuid": "hidden-0",
        "timestamp": "2025-01-02T10:00:00.000Z",
        "message": {
            "id": "msg_hidden",
            "role": "assistant",
            "content": [{ "type": "thinking", "thinking": "Hm." }],
        },
    });
    let compacted = json!({
        "type": "system",
        "subtype": "compact_boundary",
        "uuid": "compacted",
        "timestamp": "2025-01-02T10:00:01.000Z",
        "compactMetadata": { "trigger": "auto", "preTokens": 155_000 },
    });
    pages.serve(vec![thinking, compacted], true);
    settle(cx);
    let now = read(&view, cx, |v| v.transcript().rows.len());
    assert_eq!(now, rows + 1, "the page adds the divider alone");
    same_place(cx, "m:live-0", was, "after the divider landed");
}

/// The tail growing as a page lands above isn't counted as the page's.
#[test]
fn a_reply_at_the_end_does_not_move_the_reader_when_a_page_lands() {
    let mut app = app();
    let pages = Pages::new(12, 8);
    let (view, cx) = open(&mut app, &pages);
    scroll_to_above(&view, cx, 0.);
    let was = painted(cx, "m:live-0").expect("live-0 is drawn");
    pages.event(json!({
        "type": "sdk",
        "message": {
            "type": "assistant",
            "uuid": "reply",
            "message": {
                "id": "msg_reply",
                "role": "assistant",
                "content": [{ "type": "text", "text": "A reply.\n\nOf a few lines." }],
            },
        },
    }));
    pages.serve(page("p1", 50), true);
    settle(cx);
    same_place(cx, "m:live-0", was, "with a reply at the end");
    assert_eq!(pages.urls(), [before("live-0")]);
}

/// GF621: rows built anew keep the row being read where it is: at the 21st
/// message, which brings "Beginning of conversation", and when the level or
/// focus mode changes.
#[test]
fn rows_built_anew_keep_the_reader_in_place() {
    let mut app = app();
    let pages = Pages::new(20, 3);
    let (view, cx) = open(&mut app, &pages);
    // Nothing older is left.
    scroll_to_above(&view, cx, 150.);
    pages.serve(Vec::new(), false);
    settle(cx);
    let asked = pages.urls().len();
    scroll_to_above(&view, cx, 700.);
    settle(cx);
    let top = read(&view, cx, |v| v.list_state().logical_scroll_top());
    assert!(top.item_ix > 2, "{top:?}");
    let key = read(&view, cx, |v| v.transcript().rows[top.item_ix + 1].key());
    let was = painted(cx, &key).expect("the row being read");

    pages.event(json!({ "type": "sdk", "message": {
        "type": "assistant",
        "uuid": "reply",
        "message": { "id": "msg", "role": "assistant", "content": [{ "type": "text", "text": "Done." }] },
    }}));
    settle(cx);
    assert!(matches!(first_row(&view, cx), Row::Beginning));
    same_place(cx, &key, was, "after the reply");

    for level in [Verbose::Compact, Verbose::Normal] {
        view.update(cx, |v, cx| v.set_verbose(level, cx));
        settle(cx);
        same_place(cx, &key, was, &format!("{level:?}"));
    }
    assert_eq!(pages.urls().len(), asked);

    // A reader at the bottom stays there.
    let jump = cx.debug_bounds("jump-to-latest").expect("the jump button");
    cx.simulate_click(jump.center(), Modifiers::none());
    settle(cx);
    view.update(cx, |v, cx| v.set_verbose(Verbose::Compact, cx));
    settle(cx);
    assert!(read(&view, cx, |v| v.following()));
}
