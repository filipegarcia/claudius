//! U18c in the transcript, in a headless GPUI window (`TestAppContext`,
//! CoreText): a right click on a reply's markdown link opens the link menu
//! (`context-menu.ts`), and its items copy the raw href or open it through
//! the opener a left click uses; a right press over selected reply text
//! opens the selection menu. The OS menu isn't drawn headless: the test
//! reads the menu the view asked for and picks an item by dispatching its
//! action, as the menu does. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_context_menu::native::{action, last_shown};
use claudius_context_menu::rules::{Command, Entry};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, TestDispatcher,
    VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;

const HREF: &str = "https://docs.example.com/guide?q=a&b=%20c";

fn reply() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where are the docs?");
    s.text("msg_A", &format!("[the guide]({HREF}) has it all"));
    s.result();
    s.lines()
}

fn open_with_view(
    app: &mut TestAppContext,
) -> (gpui::Entity<TranscriptView>, &mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", &reply());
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
    cx.simulate_resize(size(px(900.), px(600.)));
    settle(cx);
    (view.expect("the view"), cx)
}

fn open(app: &mut TestAppContext) -> &mut VisualTestContext {
    open_with_view(app).1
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
        claudius_context_menu::init(cx);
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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The middle of the reply's one line (under the stamp header), at `x`.
fn on_line(cx: &mut VisualTestContext, x: f32) -> Point<Pixels> {
    let b = bounds(cx, "assistant-message");
    point(b.origin.x + px(x), b.origin.y + b.size.height - px(24.))
}

/// The link's first word.
fn on_link(cx: &mut VisualTestContext) -> Point<Pixels> {
    on_line(cx, 14.)
}

fn right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    settle(cx);
}

fn entries(cx: &mut VisualTestContext) -> Vec<Entry> {
    cx.update(|_, cx| last_shown(cx))
        .expect("a menu is shown")
        .entries
}

fn pick(cx: &mut VisualTestContext, label: &str) {
    let command = entries(cx)
        .into_iter()
        .find_map(|e| match e {
            Entry::Item {
                label: l,
                command: Some(c),
                ..
            } if l == label => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {label}"));
    dispatch(cx, &command);
}

fn dispatch(cx: &mut VisualTestContext, command: &Command) {
    cx.update(|window, cx| window.dispatch_action(action(command), cx));
    settle(cx);
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
}

#[test]
fn a_right_click_on_a_reply_link_opens_the_link_menu() {
    let mut app = app();
    let cx = open(&mut app);
    let at = on_link(cx);
    right_click(cx, at);
    let labels: Vec<String> = entries(cx).iter().map(|e| e.label().to_owned()).collect();
    assert_eq!(labels, ["Open Link in Browser", "Copy Link Address"]);
    assert_eq!(
        cx.opened_url(),
        None,
        "the right click itself opens nothing"
    );

    pick(cx, "Copy Link Address");
    assert_eq!(clipboard(cx).as_deref(), Some(HREF));
    pick(cx, "Open Link in Browser");
    assert_eq!(cx.opened_url().as_deref(), Some(HREF));
}

#[test]
fn a_left_click_on_a_reply_link_still_opens_it() {
    let mut app = app();
    let cx = open(&mut app);
    let at = on_link(cx);
    cx.simulate_click(at, Modifiers::none());
    settle(cx);
    assert_eq!(cx.opened_url().as_deref(), Some(HREF));
    assert_eq!(cx.update(|_, cx| last_shown(cx)), None);
}

#[test]
fn a_right_press_over_selected_reply_text_opens_the_selection_menu() {
    let mut app = app();
    let cx = open(&mut app);
    // Nothing selected: a right click off the link shows nothing.
    let tail = on_line(cx, 160.);
    right_click(cx, tail);
    assert_eq!(cx.update(|_, cx| last_shown(cx)), None);

    // Drag across the reply's first line.
    let from = on_line(cx, 1.);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for k in 1..=4 {
        let at = from + (tail - from) * (k as f32 / 4.);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    cx.simulate_mouse_up(tail, MouseButton::Left, Modifiers::none());
    settle(cx);
    let sel = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert!(sel.starts_with("the guide"), "{sel:?}");
    assert_eq!(cx.opened_url(), None, "selecting opens nothing");

    right_click(cx, from + point(px(20.), px(0.)));
    let labels: Vec<String> = entries(cx).iter().map(|e| e.label().to_owned()).collect();
    assert_eq!(
        labels,
        [
            "Copy",
            "Select All",
            "",
            "Copy as Quoted Markdown",
            "Search Web For Selection"
        ]
    );
    pick(cx, "Copy");
    assert_eq!(clipboard(cx), Some(sel));
}

#[test]
fn shift_f10_over_selected_reply_text_opens_the_selection_menu() {
    claudius_a11y::probe::enable();
    let mut app = app();
    let (view, cx) = open_with_view(&mut app);

    // The transcript node offers VoiceOver's ShowContextMenu action.
    let node = cx
        .update(|window, _| claudius_a11y::probe::find(window, "transcript"))
        .expect("the transcript node");
    assert_eq!(node.role(), Some(claudius_a11y::Role::Region));
    assert!(
        node.node()
            .supports_action(gpui::accesskit::Action::ShowContextMenu)
    );

    // Drag across the reply's first line to create a selection.
    let from = on_line(cx, 1.);
    let tail = on_line(cx, 160.);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for k in 1..=4 {
        let at = from + (tail - from) * (k as f32 / 4.);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    cx.simulate_mouse_up(tail, MouseButton::Left, Modifiers::none());
    settle(cx);

    // Focus the transcript and press Shift-F10.
    let focus = view.read_with(cx, |v, _| v.focus_handle());
    cx.update(|window, cx| window.focus(&focus, cx));
    settle(cx);
    cx.simulate_keystrokes("shift-f10");
    settle(cx);
    let labels: Vec<String> = entries(cx).iter().map(|e| e.label().to_owned()).collect();
    assert_eq!(
        labels,
        [
            "Copy",
            "Select All",
            "",
            "Copy as Quoted Markdown",
            "Search Web For Selection"
        ]
    );
}

#[test]
fn voiceover_link_menu_opens_the_link_context_menu() {
    let mut app = app();
    let cx = open(&mut app);
    cx.update(|window, cx| {
        claudius_chat::view::link_menu(&gpui::SharedString::from(HREF), window, cx);
    });
    let labels: Vec<String> = entries(cx).iter().map(|e| e.label().to_owned()).collect();
    assert_eq!(labels, ["Open Link in Browser", "Copy Link Address"]);
}
