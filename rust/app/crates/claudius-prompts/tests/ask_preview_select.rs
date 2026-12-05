//! Selecting and copying the HTML preview's native text (U08i), headless,
//! under GPUI Kit's `Root` as the app's windows are (the window-wide text
//! selection and the Cmd+C binding live there): a drag across two
//! paragraphs selects both and Cmd+C copies them a newline apart, as the
//! browser's `Selection.toString()`; a double-click takes a word; a row of
//! words and an inline block select as one paragraph; the card keeps its
//! paste and its option keys. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::AskView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::TextSelection;
use gpui_kit::component::text::TextView;
use serde_json::{Value, json};

/// The chat route's stand-in: the prompts, the window's key listener
/// routing the cards' keys (as the app's).
struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
    /// A transcript stand-in above the card: a kit text view, numbered in
    /// paint order by the window's selection.
    transcript: Option<&'static str>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transcript = self.transcript.map(|t| {
            div()
                .debug_selector(|| "transcript".into())
                .child(TextView::markdown("transcript", t))
        });
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(self.prompts.banner.clone())
            .children(transcript)
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The live ask with one option per preview (the first focused).
fn ask(previews: &[&str]) -> Value {
    let options: Vec<Value> = previews
        .iter()
        .enumerate()
        .map(|(i, p)| json!({ "label": format!("O{i}"), "description": "", "preview": p }))
        .collect();
    json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "toolu_a1",
        "questions": [{
            "question": "Which?",
            "header": "Pick",
            "options": options,
            "multiSelect": false
        }]
    })
}

fn open<'a>(
    app: &'a mut TestAppContext,
    previews: &[&str],
) -> (Entity<AskView>, &'a mut VisualTestContext) {
    let (p, cx) = open_prompts(app, Some(ask(previews)), None);
    let view = cx
        .read(|cx| p.inline.read(cx).view().cloned())
        .expect("the live ask");
    (view, cx)
}

/// The prompts in a rooted window, with `event` (if any) delivered.
fn open_prompts<'a>(
    app: &'a mut TestAppContext,
    event: Option<Value>,
    transcript: Option<&'static str>,
) -> (ChatPrompts, &'a mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let t = FixturePrompts::new("s1");
    if let Some(e) = event {
        t.event(e);
    }
    let target: Arc<dyn PromptTarget> = t;
    let mut host = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let h = cx.new(|cx| {
            let focus = cx.focus_handle();
            Host {
                prompts: ChatPrompts::new(target, ThemeName::Light, cx),
                focus,
                transcript,
            }
        });
        let focus = h.read(cx).focus.clone();
        window.focus(&focus, cx);
        host = Some(h.clone());
        gpui_kit::base::Root::new(h, window, cx)
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    let host = host.expect("the host");
    let p = cx.read(|cx| host.read(cx).prompts.clone());
    (p, cx)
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

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A left-button drag from `from` to `to`, drawn between the moves.
fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    for k in 1..=4 {
        let at = from + (to - from) * (k as f32 / 4.);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    settle(cx);
}

fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    for click_count in 1..=2 {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
        draw(cx);
    }
    settle(cx);
}

fn selected(cx: &mut VisualTestContext) -> String {
    draw(cx);
    cx.update(TextSelection::selected_text)
}

/// The left edge of `b`'s first line and the right edge of its last.
fn ends(b: Bounds<Pixels>) -> (Point<Pixels>, Point<Pixels>) {
    (
        point(b.origin.x + px(1.), b.origin.y + px(10.)),
        point(
            b.origin.x + b.size.width - px(1.),
            b.origin.y + b.size.height - px(10.),
        ),
    )
}

#[test]
fn a_drag_across_two_paragraphs_copies_them_a_newline_apart() {
    let mut app = app();
    let (_view, cx) = open(&mut app, &["<p>alpha beta</p><p>gamma delta</p>"]);
    let (a, b) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-1"),
    );
    assert_eq!(selected(cx), "");
    drag(cx, ends(a).0, ends(b).1);
    // `Selection.toString()`: the block boundary is a newline.
    assert_eq!(selected(cx), "alpha beta\ngamma delta");
    cx.simulate_keystrokes("cmd-c");
    settle(cx);
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("alpha beta\ngamma delta"));
    // Half of each: the second paragraph from its start.
    let mid = point(a.origin.x + px(30.), a.origin.y + px(10.));
    let into = point(b.origin.x + px(20.), b.origin.y + px(10.));
    drag(cx, mid, into);
    let got = selected(cx);
    assert!(
        got.ends_with(" beta\nga") && !got.starts_with("alpha"),
        "{got:?}"
    );
}

#[test]
fn a_drag_from_the_transcript_into_the_card_copies_in_document_order() {
    let mut app = app();
    let (p, cx) = open_prompts(
        &mut app,
        Some(ask(&["<p>alpha beta</p><p>gamma delta</p>"])),
        Some("said before"),
    );
    assert!(cx.read(|cx| p.inline.read(cx).view().is_some()));
    let (t, a, b) = (
        bounds(cx, "transcript"),
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-1"),
    );
    assert!(t.bottom() <= a.top(), "{t:?} {a:?}");
    // From the transcript's text down to the first paragraph's end: the
    // card's text views come after the transcript's, whatever numbers
    // the kit gave those.
    drag(
        cx,
        point(t.origin.x + px(1.), t.origin.y + px(8.)),
        ends(a).1,
    );
    // (The kit's markdown view copies its paragraph with a closing newline.)
    assert_eq!(selected(cx), "said before\n\nalpha beta");
    // Inside the card: the transcript stays out.
    drag(cx, ends(a).0, ends(b).1);
    assert_eq!(selected(cx), "alpha beta\ngamma delta");
}

#[test]
fn a_double_click_selects_a_word() {
    let mut app = app();
    let (_view, cx) = open(&mut app, &["<p>alpha beta gamma</p>"]);
    let p = bounds(cx, "ask-preview-para-0");
    // "beta" sits past "alpha " (~45 px at 14 px Geist).
    double_click(cx, point(p.origin.x + px(55.), p.origin.y + px(10.)));
    assert_eq!(selected(cx).trim(), "beta");
}

#[test]
fn a_row_of_words_and_an_inline_block_select_as_one_paragraph() {
    let mut app = app();
    // Two font sizes (a row of words), an inline block, a `<br>`.
    let (_view, cx) = open(
        &mut app,
        &["<p>one <span style=\"font-size:20px\">two</span> \
           <span style=\"display:inline-block;padding:2px 6px;border:1px solid #ccc\">chip text</span> \
           three<br>four</p><p>after</p>"],
    );
    let (a, b) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-2"),
    );
    // The chip's own paragraph (para-1) is inside para-0's line.
    let chip = bounds(cx, "ask-preview-para-1");
    assert!(a.contains(&chip.center()), "{a:?} {chip:?}");
    drag(cx, ends(a).0, ends(b).1);
    assert_eq!(selected(cx), "one two chip text three\nfour\nafter");
}

#[test]
fn list_items_select_as_lines_and_cells_tab_apart() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<ul><li>first item</li><li style=\"padding:4px\">second item</li></ul>\
           <table><tr><td style=\"padding:4px\">cell a</td><td style=\"padding:4px\">cell b</td></tr>\
           <tr><td colspan=\"2\">row two</td></tr></table>",
        ],
    );
    let (first, last) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-4"),
    );
    drag(cx, ends(first).0, ends(last).1);
    // As Chromium's `Selection.toString()`: items on their lines, a tab
    // between a row's cells.
    assert_eq!(
        selected(cx),
        "first item\nsecond item\ncell a\tcell b\nrow two"
    );
}

#[test]
fn the_card_keeps_its_paste_with_a_selection() {
    let mut app = app();
    let (view, cx) = open(&mut app, &["<p>alpha beta</p><p>gamma delta</p>"]);
    let (a, b) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-1"),
    );
    // A press on the card takes the focus (U08e); the drag selects.
    let card = cx.read(|cx| gpui::Focusable::focus_handle(view.read(cx), cx));
    drag(cx, ends(a).0, ends(b).1);
    assert!(cx.update(|window, _| card.is_focused(window)));
    cx.simulate_keystrokes("cmd-c");
    settle(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("alpha beta\ngamma delta")
    );
    // Cmd+V on the card still goes into "Other" (`onPaste`), the
    // selection standing.
    cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    cx.simulate_keystrokes("cmd-v");
    settle(cx);
    let custom = cx.read(|cx| view.read(cx).form().working().custom.to_owned());
    assert_eq!(custom, "pasted");
}

#[test]
fn the_modal_keeps_its_option_keys_with_a_selection() {
    let mut app = app();
    let (p, cx) = open_prompts(&mut app, None, None);
    let input = json!({ "questions": ask(&["<p>alpha beta</p><p>gamma delta</p>", "<p>b</p>"])["questions"].clone() });
    assert!(!cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx)));
    settle(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx);
    let modal = cx
        .read(|cx| p.overlays.read(cx).resurrected().cloned())
        .expect("the reopened ask");
    let (a, b) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-1"),
    );
    drag(cx, ends(a).0, ends(b).1);
    assert_eq!(selected(cx), "alpha beta\ngamma delta");
    cx.simulate_keystrokes("cmd-c");
    settle(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("alpha beta\ngamma delta")
    );
    // The modal's keys still go to it: a digit picks, Down moves.
    cx.simulate_keystrokes("2");
    settle(cx);
    assert_eq!(cx.read(|cx| modal.read(cx).form().focused_option), 1);
    cx.simulate_keystrokes("up");
    settle(cx);
    assert_eq!(cx.read(|cx| modal.read(cx).form().focused_option), 0);
}
