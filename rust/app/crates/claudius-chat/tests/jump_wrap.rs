//! U05m and U06f in a headless GPUI window (`TestAppContext`, CoreText):
//! a prompt's click scrolls its turn to the top (the pinned copy too),
//! not while text is selected and not through a thumbnail; a JsonBlock
//! keeps an unbreakable token whole and scrolls sideways while text with
//! spaces still wraps. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::Row;
use claudius_chat::script::{self, Script};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Entity, FollowMode, ListOffset, Modifiers, MouseButton, Pixels,
    ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TestDispatcher, TouchPhase,
    VisualTestContext, point, px, size,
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
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
}

/// [`open`] under GPUI Kit's `Root`, as the app's windows are (the
/// window-wide text selection lives there).
fn open_rooted<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let mut view = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| {
            let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
            v
        });
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view.expect("the transcript"), cx)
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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click_at(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

fn top(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> ListOffset {
    read(view, cx, |v| v.list_state().logical_scroll_top())
}

/// Puts row `ix` 200 px under the top of the list.
fn show_below_top(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, ix: usize) {
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.list_state().set_follow_mode(FollowMode::Normal);
            v.list_state().scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        })
    });
    settle(cx);
    cx.update(|_, cx| view.read(cx).list_state().scroll_by(px(-200.)));
    settle(cx);
    assert!(top(view, cx).item_ix < ix, "{:?}", top(view, cx));
}

// ---- U05m: a prompt's click scrolls its turn to the top ---------------

#[test]
fn clicking_the_sticky_prompt_scrolls_its_turn_to_the_top() {
    let mut app = app();
    let (view, cx) = open(&mut app, &script::parity_turns("s", DEMO_START_MS), 600.);
    let (g, stuck) = read(&view, cx, |v| v.pinned()).expect("a pinned prompt");
    assert!(stuck, "at the bottom the latest prompt is stuck");
    assert!(read(&view, cx, |v| v.following()));
    let before = top(&view, cx);
    assert!(before.item_ix > g.row, "{before:?}");
    // A click in the sticky copy's bubble (its padding, not a thumbnail).
    let b = bounds(cx, "sticky-bubble");
    let sticky = bounds(cx, "sticky-prompt");
    assert!(sticky.contains(&b.center()), "{b:?} in {sticky:?}");
    click_at(cx, b.origin + point(px(6.), px(4.)));
    assert_eq!(
        top(&view, cx),
        ListOffset {
            item_ix: g.row,
            offset_in_item: px(0.)
        },
        "its turn starts at the top"
    );
    assert_eq!(read(&view, cx, |v| v.pinned().map(|p| p.1)), Some(false));
    assert!(!drawn(cx, "sticky-prompt"), "back in the flow");
    assert!(drawn(cx, "pinned-flow"));
    assert!(
        !read(&view, cx, |v| v.following()),
        "the jump stops following"
    );
    // "Jump to latest" brings the tail back.
    assert!(drawn(cx, "jump-to-latest"));
}

#[test]
fn a_thumbnail_in_the_sticky_prompt_opens_the_lightbox_without_jumping() {
    let mut app = app();
    let (view, cx) = open(&mut app, &script::parity_turns("s", DEMO_START_MS), 600.);
    assert_eq!(read(&view, cx, |v| v.pinned().map(|p| p.1)), Some(true));
    let before = top(&view, cx);
    let sticky = bounds(cx, "sticky-prompt");
    // The sticky copy paints over the flow row: its thumbnail is the one
    // drawn last.
    let thumb = bounds(cx, "user-thumb-button");
    assert!(sticky.contains(&thumb.center()), "{thumb:?} in {sticky:?}");
    click_at(cx, thumb.center());
    assert_eq!(
        read(&view, cx, |v| v.lightbox()).as_deref(),
        Some("Image #1")
    );
    assert_eq!(top(&view, cx), before, "no jump");
    assert_eq!(read(&view, cx, |v| v.pinned().map(|p| p.1)), Some(true));
}

/// A prompt's own controls (a peer message's header, a `!` command's
/// header, a long prompt's "Show more") toggle without jumping: they stop
/// the click before the bubble's.
#[test]
fn a_prompts_own_toggles_do_not_jump() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Start.");
    s.text("msg_S", &"An opening line.\n\n".repeat(30));
    s.peer("reviewer", "Please look at the diff before merging.");
    s.text("msg_P", &"A reply line.\n\n".repeat(30));
    s.user("<bash-input>ls -la</bash-input>\n<bash-stdout>total 0</bash-stdout>\n<bash-stderr></bash-stderr>");
    s.text("msg_B", &"Another reply line.\n\n".repeat(30));
    s.user(&"A very long prompt line that goes on. ".repeat(600));
    s.text("msg_L", &"A third reply line.\n\n".repeat(30));
    s.user("The last prompt.");
    s.text("msg_Z", &"The last reply.\n\n".repeat(80));
    s.result();
    // Tall enough for the folded prompt's "Show more" (4 KB of text).
    let (view, cx) = open(&mut app, &s.lines(), 1800.);
    for (n, control) in [(1, "peer-header"), (2, "bash-header"), (3, "fold-more")] {
        let row = user_row(&view, cx, n);
        show_below_top(&view, cx, row);
        let before = top(&view, cx);
        let toggled = read(&view, cx, |v| v.options().toggled.len());
        let at = bounds(cx, control);
        click_at(cx, at.center());
        assert_eq!(
            read(&view, cx, |v| v.options().toggled.len()),
            toggled + 1,
            "{control} toggles"
        );
        assert_eq!(top(&view, cx), before, "{control} doesn't jump");
    }
}

/// Three turns, each reply taller than the window.
fn three_turns() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for (n, msg) in ["msg_A", "msg_B", "msg_C"].into_iter().enumerate() {
        s.user(&format!("Prompt number {n} asks for a long reply"));
        let mut reply = String::new();
        for i in 1..=60 {
            reply.push_str(&format!("{i}. Line {i} of reply {n}.\n"));
        }
        s.text(msg, &reply);
        s.result();
    }
    s.lines()
}

fn user_row(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, n: usize) -> usize {
    let rows = read(view, cx, |v| v.transcript().rows.clone());
    rows.iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, Row::User(_)))
        .nth(n)
        .map(|(i, _)| i)
        .expect("the prompt's row")
}

#[test]
fn clicking_an_earlier_prompt_scrolls_its_turn_to_the_top() {
    let mut app = app();
    let (view, cx) = open(&mut app, &three_turns(), 700.);
    let second = user_row(&view, cx, 1);
    // The first reply's end at the top: the second prompt below it.
    show_below_top(&view, cx, second);
    let b = bounds(cx, "user-bubble");
    let row = read(&view, cx, |v| v.list_state().bounds_for_item(second)).expect("on screen");
    assert!(row.contains(&b.center()), "the second prompt's bubble");
    click_at(cx, b.origin + point(px(6.), px(4.)));
    assert_eq!(
        top(&view, cx),
        ListOffset {
            item_ix: second,
            offset_in_item: px(0.)
        }
    );
}

#[test]
fn a_selecting_drag_in_a_prompt_does_not_jump() {
    let mut app = app();
    let (view, cx) = open_rooted(&mut app, &three_turns(), 700.);
    let second = user_row(&view, cx, 1);
    show_below_top(&view, cx, second);
    let before = top(&view, cx);
    let b = bounds(cx, "user-bubble");
    let row = read(&view, cx, |v| v.list_state().bounds_for_item(second)).expect("on screen");
    assert!(row.contains(&b.center()));
    // Drag across the prompt's text (16 px padding, 24 px lines).
    let y = b.origin.y + px(8. + 12.);
    let from = point(b.origin.x + px(18.), y);
    let to = point(b.origin.x + b.size.width - px(18.), y);
    let draw = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        })
    };
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    for k in 1..=4 {
        let at = from + (to - from) * (k as f32 / 4.);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    settle(cx);
    let selected = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert!(!selected.is_empty(), "the drag selected text");
    assert_eq!(top(&view, cx), before, "selecting doesn't scroll");
    // A plain click on the text clears the selection, as a browser's
    // does, and jumps.
    click_at(cx, from);
    let selected = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert_eq!(selected, "");
    assert_eq!(
        top(&view, cx),
        ListOffset {
            item_ix: second,
            offset_in_item: px(0.)
        }
    );
}

// ---- U06f: JsonBlock's `whitespace-pre-wrap` --------------------------

#[test]
fn a_long_json_token_stays_whole_and_scrolls_sideways_while_words_wrap() {
    let mut app = app();
    let token = "a".repeat(300);
    let words = "word ".repeat(60);
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool(
        "msg_1",
        "toolu_W",
        "Workflow",
        json!({"script": "export default 1", "args": {"token": token, "words": words}}),
    );
    s.tool_result("toolu_W", "done", false);
    s.result();
    let (_, cx) = open(&mut app, &s.lines(), 1200.);
    let toggle = bounds(cx, "workflow-toggle");
    click_at(cx, toggle.center());
    let args = bounds(cx, "details:Args");
    click_at(cx, args.center());
    let pre = bounds(cx, "json-block");
    let text = bounds(cx, "json-block-wrap");
    // The token line runs past the box (300 `a`s at 11 px mono are about
    // 2000 px); GPUI's own wrapper would have broken it to the box.
    assert!(
        text.size.width > pre.size.width * 2.,
        "the token is one line: {:?} in {:?}",
        text.size.width,
        pre.size.width
    );
    // `{`, `"token": `, the token, the words over several lines, `}`:
    // the words wrapped (each line the column's 28 px: `text-[11px]` sets
    // no line height, U21p11g).
    let lines = (f32::from(text.size.height) / 28.).round() as usize;
    assert!(lines >= 7, "{lines} lines");
    // Broken inside the token at the box width, it would take more lines
    // than the words do now (2000 px over a box under 900).
    assert!(lines <= 9, "{lines} lines: the token wasn't broken");
    // The box scrolls sideways; it stays put.
    let x0 = text.origin.x;
    cx.simulate_event(ScrollEvent {
        position: pre.center(),
        delta: ScrollDelta::Pixels(point(px(-300.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(bounds(cx, "json-block-wrap").origin.x, x0 - px(300.));
    assert_eq!(bounds(cx, "json-block").origin, pre.origin);
}

#[test]
fn json_with_short_lines_does_not_scroll_sideways() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool(
        "msg_1",
        "toolu_W",
        "Workflow",
        json!({"script": "export default 1", "args": {"crate": "claudius-chat", "words": "word ".repeat(60)}}),
    );
    s.tool_result("toolu_W", "done", false);
    s.result();
    let (_, cx) = open(&mut app, &s.lines(), 1200.);
    let toggle = bounds(cx, "workflow-toggle");
    click_at(cx, toggle.center());
    let args = bounds(cx, "details:Args");
    click_at(cx, args.center());
    let pre = bounds(cx, "json-block");
    let text = bounds(cx, "json-block-wrap");
    // `p-2`: the lines fit inside the box's padding.
    assert!(
        text.size.width <= pre.size.width - px(16.),
        "{:?} in {:?}",
        text.size.width,
        pre.size.width
    );
    assert!(text.size.height >= px(5. * 15.), "the words wrapped");
    let x0 = text.origin.x;
    cx.simulate_event(ScrollEvent {
        position: pre.center(),
        delta: ScrollDelta::Pixels(point(px(-300.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(
        bounds(cx, "json-block-wrap").origin.x,
        x0,
        "nothing to scroll"
    );
}

/// Each hard line's visual lines index the whole text (the JSON's
/// highlights are cut by them).
#[test]
fn pre_wrap_lines_index_the_whole_text() {
    use claudius_chat::view::pre_wrap::{PreWrapHandle, PreWrapText};
    use gpui::{ParentElement as _, Styled as _};

    struct Pre(PreWrapHandle);
    impl gpui::Render for Pre {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
                .w(px(400.))
                .flex()
                .flex_col()
                .items_start()
                .child(PreWrapText::new("ab\ncd\n\nef").with_handle(self.0.clone()))
        }
    }
    let mut app = app();
    let handle = PreWrapHandle::default();
    let h = handle.clone();
    let (_, cx) = app.add_window_view(|_, _| Pre(h));
    settle(cx);
    let layout = handle.layout().expect("laid out");
    assert_eq!(layout.lines, [0..2, 3..5, 6..6, 7..9]);
}
