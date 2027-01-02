//! CC 2.1.354 (`cc-parity-2.1.354-bash-scroll`, `shouldAnchorToLatestUser`):
//! a finished `!` command lands as a user message that is only a bash-IO
//! block, and it no longer jumps a reader who scrolled up to the bottom. A
//! reader at the bottom still follows it, and a typed prompt still jumps.
//! In a headless GPUI window (`TestAppContext`, CoreText for real glyph
//! widths). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::rows::Row;
use claudius_chat::script::Script;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;

/// What `formatBashIOBlock` broadcasts when `!ls` finishes.
const IO: &str =
    "<bash-input>ls</bash-input>\n<bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>";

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

/// Runs the tasks (change notifications, background parses), then draws.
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

/// A wheel scroll over the transcript: positive `dy` scrolls up.
fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let b = cx
        .debug_bounds("transcript")
        .expect("the transcript is drawn");
    cx.simulate_event(ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// A dozen questions and answers that overflow a 500 px window, then
/// `next` (one user message per entry) streamed one line per `advance`.
fn open<'a>(
    app: &'a mut TestAppContext,
    next: &[&str],
) -> (
    Arc<FixtureTranscripts>,
    Entity<TranscriptView>,
    &'a mut VisualTestContext,
) {
    let mut s = Script::new("chat", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..12 {
        s.user(&format!("Question {i}"));
        s.text(&format!("msg_{i}"), "An answer long enough to take a few lines of the column, so that a dozen of them overflow the window and the list has somewhere to scroll.");
    }
    let history = s.take();
    for text in next {
        s.user(text);
    }
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("chat", &history, s.lines());
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    // Under the app's `Root`, which makes the selection.
    let mut view = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| TranscriptView::new(source, "chat", ThemeName::Dark, cx));
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(900.), px(500.)));
    settle(cx);
    (src, view.expect("the transcript"), cx)
}

/// The latest prompt row's `bash_io_only`, and whether it is the pinned
/// (latest) one.
fn latest_user(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> (bool, bool) {
    read(view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .rev()
            .find_map(|r| match r {
                Row::User(u) => Some((u.bash_io_only, u.pinned)),
                _ => None,
            })
            .expect("a prompt")
    })
}

#[test]
fn a_finished_command_leaves_a_scrolled_up_reader_where_they_are() {
    let mut app = app();
    let (src, view, cx) = open(&mut app, &[IO, "why does ls show b?"]);
    wheel(cx, 600.);
    assert!(!read(&view, cx, |v| v.following()));
    let top = read(&view, cx, |v| v.list_state().logical_scroll_top());
    // The command's output arrives: the newest prompt, but not typed.
    src.advance("chat");
    settle(cx);
    assert_eq!(latest_user(&view, cx), (true, true));
    assert!(!read(&view, cx, |v| v.following()), "yanked to the bottom");
    let after = read(&view, cx, |v| v.list_state().logical_scroll_top());
    assert_eq!(
        (after.item_ix, after.offset_in_item),
        (top.item_ix, top.offset_in_item)
    );
    // A typed prompt still jumps to the bottom.
    src.advance("chat");
    settle(cx);
    assert_eq!(latest_user(&view, cx), (false, true));
    assert!(read(&view, cx, |v| v.following()));
}

#[test]
fn a_finished_command_still_follows_a_reader_at_the_bottom() {
    let mut app = app();
    let (src, view, cx) = open(&mut app, &[&format!("{IO}\n{IO}\n")]);
    assert!(read(&view, cx, |v| v.following()));
    src.advance("chat");
    settle(cx);
    assert_eq!(latest_user(&view, cx), (true, true));
    assert!(read(&view, cx, |v| v.following()));
    assert_ne!(
        read(&view, cx, |v| v.list_state().is_scrolled_to_end()),
        Some(false)
    );
}

#[test]
fn a_block_quoted_next_to_typed_text_is_a_prompt_and_jumps() {
    let mut app = app();
    let (src, view, cx) = open(&mut app, &[&format!("{IO}\nwhy does ls show b?")]);
    wheel(cx, 600.);
    assert!(!read(&view, cx, |v| v.following()));
    src.advance("chat");
    settle(cx);
    assert_eq!(latest_user(&view, cx), (false, true));
    assert!(read(&view, cx, |v| v.following()));
}

/// GF269: the `$ command` line can be selected; a click still opens its
/// output.
#[test]
fn a_drag_over_the_command_copies_it_and_a_click_opens_the_output() {
    let mut app = app();
    let (src, _view, cx) = open(&mut app, &[IO]);
    src.advance("chat");
    settle(cx);
    let row = cx.debug_bounds("bash-command").expect("the command");
    let open = cx.debug_bounds("bash-output").is_some();
    let (left, none) = (gpui::MouseButton::Left, Modifiers::none());
    let end = row.top_right() + point(px(2.), px(8.));
    cx.simulate_mouse_down(row.origin + point(px(0.), px(8.)), left, none);
    cx.simulate_mouse_move(end, left, none);
    cx.simulate_mouse_up(end, left, none);
    settle(cx);
    let copied = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert_eq!(copied, "$ ls");
    assert_eq!(cx.debug_bounds("bash-output").is_some(), open);
    cx.simulate_click(row.center(), none);
    settle(cx);
    assert_eq!(cx.debug_bounds("bash-output").is_some(), !open);
}
