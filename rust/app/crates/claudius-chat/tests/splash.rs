//! The new-session splash (T07b2d) in a headless GPUI window:
//! `SplashScreen.tsx`'s mark, greeting and suggestion chips over an empty
//! transcript, laid out as the TS lays them out, named as VoiceOver reads
//! them, sending a chip as a prompt on a click or a key, and reading the
//! workspace's chips and name from `GET /api/splash-examples`
//! (`useSplashExamples`). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::TranscriptView;
use claudius_chat::fixture::DEMO_START_MS;
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::splash::{self, FALLBACK_EXAMPLES, SPLASH_EXAMPLES_URL};
use claudius_chat::view::RowAction;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::{ThemeName, fonts};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The splash's clock: a fixed one, so the greeting is known.
const NOW: f64 = DEMO_START_MS;

/// An empty session until the test fills it, whose splash requests the
/// test answers (held until it does), and whose row requests it records.
#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    /// The splash's requests not answered yet.
    held: Mutex<VecDeque<oneshot::Sender<FetchOutcome>>>,
    /// How many times the splash asked.
    asked: Mutex<usize>,
    /// The rows' requests (none here).
    fetched: Mutex<Vec<FetchRequest>>,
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

    /// Answers the oldest request still held.
    fn answer(&self, outcome: FetchOutcome) {
        let tx = self.held.lock().unwrap().pop_front().expect("a request");
        let _ = tx.send(outcome);
    }

    fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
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
        self.fetched.lock().unwrap().push(req);
        None
    }

    fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        *self.asked.lock().unwrap() += 1;
        let (tx, rx) = oneshot::channel();
        self.held.lock().unwrap().push_back(tx);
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
    probe::enable();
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

/// A view over `src` in a `w` x `h` window, its clock at [`NOW`].
fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    w: f32,
    h: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
        v.set_now(NOW, cx);
        v
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    (view, cx)
}

/// The view under the app's root text style (`ui.rs`: Geist), as
/// `splash_edit.rs` hosts it.
struct Host {
    view: Entity<TranscriptView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .font_family(fonts::SANS)
            .child(self.view.clone())
    }
}

/// [`open`] in Geist (the app's font), the clock at `now`.
fn open_in_geist<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    w: f32,
    h: f32,
    now: f64,
) -> &'a mut VisualTestContext {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (_, cx) = app.add_window_view(|_, cx| {
        let view = cx.new(|cx| {
            let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
            v.set_now(now, cx);
            v
        });
        Host { view }
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn chip(i: usize) -> &'static str {
    format!("splash-example-{i}").leak()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn actions(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<RowAction> {
    cx.update(|_, cx| view.read(cx).row_actions().to_vec())
}

/// The drawn nodes with role `role` and name `name`.
fn named(cx: &mut VisualTestContext, role: Role, name: &str) -> Vec<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.in_tree() && s.role() == Some(role) && s.name() == Some(name))
            .collect()
    })
}

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

fn ok(body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.into(),
    }
}

#[test]
fn an_empty_session_shows_the_mark_the_greeting_and_the_four_chips() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, 900., 700.);
    assert!(drawn(cx, "splash"));
    // The old placeholder's copy is gone.
    assert!(
        cx.update(|window, _| probe::all(window))
            .iter()
            .all(|s| s.name() != Some("What are we building?"))
    );
    // `<ClaudiusMark>`: `role="img" aria-label="Claudius"`, 96 x 120.
    assert_eq!(named(cx, Role::Image, "Claudius").len(), 1);
    let mark = bounds(cx, "splash-mark");
    assert_eq!((f(mark.size.width), f(mark.size.height)), (96., 120.));
    // The `<h1>`: the greeting for the clock, no name until one comes.
    let greeting = splash::greeting_at(None, NOW);
    let h1 = named(cx, Role::Heading, &greeting);
    assert_eq!(h1.len(), 1, "{greeting}");
    assert_eq!(h1[0].node().level(), Some(1));
    // The four built-in chips, in order, each a button named by its text.
    for (i, label) in FALLBACK_EXAMPLES.iter().enumerate() {
        let n = named(cx, Role::Button, label);
        assert_eq!(n.len(), 1, "{label}");
        assert!(n[0].focusable() && n[0].clickable(), "{label}");
        // The `title`.
        assert_eq!(n[0].description(), Some("Send as prompt"), "{label}");
        assert!(drawn(cx, chip(i)));
    }
    assert!(!drawn(cx, chip(4)));
    assert_eq!(src.asked(), 1, "the splash asked for the workspace's chips");
}

#[test]
fn the_splash_is_laid_out_as_the_ts() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, 800., 700.);
    let mark = bounds(cx, "splash-mark");
    let greeting = bounds(cx, "splash-greeting");
    let grid = bounds(cx, "splash-examples");
    let chips: Vec<_> = (0..4).map(|i| bounds(cx, chip(i))).collect();
    // `px-8` on an 800 px column under `max-w-5xl`: 736 wide, centered.
    assert_eq!(f(grid.size.width), 800. - 64.);
    assert_eq!(f(grid.origin.x), 32.);
    // The mark and the greeting centered over it.
    let mid = |b: Bounds<Pixels>| f(b.origin.x) + f(b.size.width) / 2.;
    assert!((mid(mark) - 400.).abs() <= 0.5, "{mark:?}");
    assert!((mid(greeting) - 400.).abs() <= 0.5, "{greeting:?}");
    // `mb-4`, one 36 px line, `mb-6`.
    assert_eq!(f(greeting.origin.y), f(mark.origin.y) + 120. + 16.);
    assert_eq!(f(greeting.size.height), 36.);
    assert_eq!(f(grid.origin.y), f(greeting.origin.y) + 36. + 24.);
    // Two columns from 640 px (`sm:grid-cols-2`), `gap-3` both ways.
    let col = (736. - 12.) / 2.;
    for c in &chips {
        assert_eq!(f(c.size.width), col, "{c:?}");
    }
    assert_eq!(chips[0].origin.y, chips[1].origin.y);
    assert_eq!(f(chips[1].origin.x), f(chips[0].origin.x) + col + 12.);
    assert_eq!(chips[2].origin.x, chips[0].origin.x);
    assert_eq!(chips[3].origin.x, chips[1].origin.x);
    assert_eq!(
        f(chips[2].origin.y),
        f(chips[0].origin.y) + f(chips[0].size.height) + 12.
    );
    // `px-4 py-3`, a border, `text-sm` lines: the first chip wraps to two
    // lines and its row neighbour is as tall (the grid's stretch); the
    // second row is one line.
    assert_eq!(f(chips[0].size.height), 12. * 2. + 20. * 2. + 2.);
    assert_eq!(chips[1].size.height, chips[0].size.height);
    assert_eq!(f(chips[2].size.height), 12. * 2. + 20. + 2.);
    assert_eq!(chips[3].size.height, chips[2].size.height);
    // The toolbar under the grid (T07b2d1): `mt-3`, the 28 px pencil
    // centered (`p-1.5` around a 14 px icon, a transparent border).
    let bar = bounds(cx, "splash-toolbar");
    let pencil = bounds(cx, "splash-edit");
    assert_eq!(
        f(bar.origin.y),
        f(grid.origin.y) + f(grid.size.height) + 12.
    );
    assert_eq!((f(pencil.size.width), f(pencil.size.height)), (28., 28.));
    assert_eq!(pencil.origin, bar.origin);
    assert!((mid(pencil) - 400.).abs() <= 0.5, "{pencil:?}");
    // The block sits in the middle of the view (`justify-center`): where
    // Chromium puts SplashScreen's markup in an 800 x 700 column (Geist,
    // headless; the mark a 96 x 120 box): the mark at 170, the greeting at
    // 306, the grid at 366 (66 + 12 + 46 tall), the pencil at 502.
    assert_eq!(
        (
            f(mark.origin.y),
            f(greeting.origin.y),
            f(grid.origin.y),
            f(grid.size.height),
            f(pencil.origin.y)
        ),
        (170., 306., 366., 124., 502.)
    );
    assert_eq!(f(pencil.origin.x), 386.);
}

/// The 10-minute bucket whose greeting (no name) is the same at every
/// hour, so in every time zone: "What are we building today?".
const BUILDING_BUCKET: i64 = 2_833_913;
const BUILDING: &str = "What are we building today?";

/// T07b2d2: the greeting's `tracking-tight` (-0.025em), in lines that wrap
/// where Chromium's do (`rust/scripts/tracking-chromium.test.mjs`, the
/// `<h1>` in SplashScreen's `px-8 text-center` column): 386.375 px on one
/// line (406.625 untracked), its box that rounded up and centred, so the
/// text starts where Chromium's does; at 459 px the 395 px column still
/// holds it on one line; at 360 px it breaks after "building" and the box
/// is the column's 296 px (`fit-content`), 72 tall.
#[test]
fn the_greeting_is_tracked_tight_and_wraps_as_chromium() {
    assert!(
        (0..24).all(|h| splash::greeting_for(None, h, BUILDING_BUCKET) == BUILDING),
        "the bucket's greeting doesn't depend on the hour"
    );
    let now = BUILDING_BUCKET as f64 * splash::ROTATION_MS + 60_000.;
    for (w, want) in [
        (800., (206.5, 387., 36.)),
        (459., (36., 387., 36.)),
        (360., (32., 296., 72.)),
    ] {
        let mut app = app();
        let src = Arc::new(Source::default());
        let cx = open_in_geist(&mut app, &src, w, 800., now);
        assert_eq!(named(cx, Role::Heading, BUILDING).len(), 1, "{w}");
        let g = bounds(cx, "splash-greeting");
        assert_eq!(
            (f(g.origin.x), f(g.size.width), f(g.size.height)),
            want,
            "the greeting at {w} px"
        );
    }
}

#[test]
fn a_narrow_window_stacks_the_chips_in_one_column() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, 600., 800.);
    let grid = bounds(cx, "splash-examples");
    assert_eq!(f(grid.size.width), 600. - 64.);
    let chips: Vec<_> = (0..4).map(|i| bounds(cx, chip(i))).collect();
    for (i, c) in chips.iter().enumerate() {
        assert_eq!(c.origin.x, grid.origin.x, "{i}");
        assert_eq!(c.size.width, grid.size.width, "{i}");
        if i > 0 {
            let above = chips[i - 1];
            assert_eq!(
                f(c.origin.y),
                f(above.origin.y) + f(above.size.height) + 12.
            );
        }
    }
}

#[test]
fn a_chip_sends_itself_as_a_prompt() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, 900., 700.);
    // The keyboard: Tab reaches the first chip, Enter presses it.
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
    press(cx, "enter");
    assert_eq!(
        actions(&view, cx),
        [RowAction::RunCommand(FALLBACK_EXAMPLES[0].into())]
    );
    click(cx, chip(1));
    assert_eq!(
        actions(&view, cx)[1..],
        [RowAction::RunCommand("Improve test coverage".into())]
    );
    // Nothing went over the rows' fetch.
    assert!(src.fetched.lock().unwrap().is_empty());
}

#[test]
fn a_hovered_chip_says_it_sends_as_a_prompt() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, 900., 700.);
    let tooltip = "tooltip: Send as prompt";
    assert!(!drawn(cx, tooltip));
    let at = bounds(cx, chip(2));
    cx.simulate_mouse_move(at.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, tooltip));
}

#[test]
fn the_workspaces_chips_and_name_replace_the_built_in_ones() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, 900., 700.);
    assert_eq!(src.asked(), 1);
    src.answer(ok(
        r#"{"examples":["Ship it","Write the docs","Fix the flaky test"],"customized":true,"defaults":[],"limits":{"maxLen":240,"maxCount":12,"nameMaxLen":60},"displayName":{"override":null,"fallback":"Ada"}}"#,
    ));
    settle(cx);
    for label in ["Ship it", "Write the docs", "Fix the flaky test"] {
        assert_eq!(named(cx, Role::Button, label).len(), 1, "{label}");
    }
    assert!(named(cx, Role::Button, FALLBACK_EXAMPLES[0]).is_empty());
    // Three chips: the last row keeps its column's width.
    assert!(!drawn(cx, chip(3)));
    assert_eq!(
        bounds(cx, chip(2)).size.width,
        bounds(cx, chip(0)).size.width
    );
    // The greeting now says the name.
    let greeting = splash::greeting_at(Some("Ada"), NOW);
    assert!(greeting.contains("Ada"), "{greeting}");
    assert_eq!(named(cx, Role::Heading, &greeting).len(), 1, "{greeting}");
    click(cx, chip(2));
    assert_eq!(
        actions(&view, cx),
        [RowAction::RunCommand("Fix the flaky test".into())]
    );
    // No more requests while it stays.
    assert_eq!(src.asked(), 1);
}

#[test]
fn a_failed_answer_keeps_the_built_in_chips() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, &src, 900., 700.);
    src.answer(FetchOutcome::Response {
        status: 500,
        body: String::new(),
    });
    settle(cx);
    for label in FALLBACK_EXAMPLES {
        assert_eq!(named(cx, Role::Button, label).len(), 1, "{label}");
    }
    let greeting = splash::greeting_at(None, NOW);
    assert_eq!(named(cx, Role::Heading, &greeting).len(), 1);
}

#[test]
fn a_new_workspace_asks_again_and_a_late_answer_is_dropped() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, 900., 700.);
    assert_eq!(src.asked(), 1);
    // `[activeWorkspaceId]`: a switch asks again.
    view.update(cx, |v, cx| v.set_workspace_id(Some("w2".into()), cx));
    settle(cx);
    assert_eq!(src.asked(), 2);
    // The first workspace's answer lands late: dropped.
    src.answer(ok(
        r#"{"examples":["stale"],"displayName":{"override":"Old","fallback":null}}"#,
    ));
    settle(cx);
    assert!(named(cx, Role::Button, "stale").is_empty());
    src.answer(ok(
        r#"{"examples":["fresh"],"displayName":{"override":null,"fallback":null}}"#,
    ));
    settle(cx);
    assert_eq!(named(cx, Role::Button, "fresh").len(), 1);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).splash_data().examples.clone()),
        ["fresh"]
    );
}

#[test]
fn the_splash_forgets_its_chips_when_the_transcript_fills_and_asks_again_when_it_empties() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, &src, 900., 700.);
    src.answer(ok(
        r#"{"examples":["Mine"],"displayName":{"override":null,"fallback":null}}"#,
    ));
    settle(cx);
    assert_eq!(named(cx, Role::Button, "Mine").len(), 1);
    // A prompt lands: the list replaces the splash (`SplashScreen`
    // unmounts).
    src.set(|s| {
        s.messages = vec![Arc::new(DisplayMessage::new(
            "u1",
            claudius_client::Role::User,
            vec![DisplayBlock::text("hello")],
        ))];
    });
    settle(cx);
    assert!(!drawn(cx, "splash"));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).splash_data().examples.clone()),
        FALLBACK_EXAMPLES
    );
    // Emptied again (a `/clear`): it mounts afresh, with the built-in
    // chips until its own answer.
    src.set(|s| s.messages.clear());
    settle(cx);
    assert!(drawn(cx, "splash"));
    assert_eq!(src.asked(), 2);
    assert_eq!(named(cx, Role::Button, FALLBACK_EXAMPLES[0]).len(), 1);
    assert!(named(cx, Role::Button, "Mine").is_empty());
}

#[test]
fn the_request_is_the_hooks_get() {
    let req = splash::examples_request();
    assert_eq!(
        (req.method, req.url.as_str(), req.headers.len(), req.body),
        ("GET", SPLASH_EXAMPLES_URL, 0, None)
    );
    assert_eq!(SPLASH_EXAMPLES_URL, "/api/splash-examples");
}
