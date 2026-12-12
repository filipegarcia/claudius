//! Input methods in the composer (U22g), in a headless GPUI window over the
//! fixture target. The composition is driven through the text-input
//! protocol the platform's input method speaks (`NSTextInputClient` on
//! macOS), with an `ElementInputHandler` over the editor's entity and its
//! drawn bounds, as GPUI installs one for the focused field (gpui-kit's
//! `test/input.rs:39-58` does the same): `replace_and_mark_text_in_range`
//! is the IME's preedit (`setMarkedText:`), `replace_text_in_range` its
//! commit (`insertText:`), `unmark_text` its `unmarkText`.
//!
//! What PromptInput does with a composition (PromptInput.tsx:2125-2130,
//! :1407-1410): its `keydown` rules step aside while `composingRef` is set,
//! so Enter belongs to the IME and sends nothing. Composing the hiragana
//! for "nihongo", cancelling, committing, and a dead key (acute accent,
//! then `e`).
//!
//! Two things a reader should know:
//! - On macOS a key pressed during a composition goes to the input method
//!   first and never reaches the app's key handling (gpui-pre-macos
//!   `window.rs` ~2738-2800). [`key_down`] delivers the key to the window
//!   anyway: the tests prove the composer's own guard, the worst case.
//!   (`simulate_keystrokes` would also type an unhandled Enter's `\n`
//!   through the input handler, which no platform does mid-composition.)
//! - gpui-base's editor reports no change while text is marked
//!   (`input/base/state.rs`, `replace_and_mark_text_in_range`: "Marked text
//!   does not emit `InputEvent::Change`"), so the composer's model hears of
//!   a composition when it commits (or is unmarked), not while it grows.
//!   The TS's `onChange` runs during a composition. The tests pin what the
//!   port does: the draft, the character count and the pickers follow the
//!   commit (follow-up U22g1).
//!
//! Not covered here: the platform's own input methods and their candidate
//! window (U22b, at the machine). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::ops::Range;
use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use gpui::{
    ElementInputHandler, Entity, Focusable as _, InputHandler as _, KeyDownEvent, Keystroke,
    TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;

const S1: &str = "ime-s1";

/// "nihongo" in hiragana: NI HO N GO.
const NIHONGO: &str = "\u{306b}\u{307b}\u{3093}\u{3054}";
/// The preedit as a romaji input method grows it, key by key: n, NI, NI h,
/// NI HO, NI HO n, NI HO N, NI HO N g, NI HO N GO.
const PREEDITS: [&str; 8] = [
    "n",
    "\u{306b}",
    "\u{306b}h",
    "\u{306b}\u{307b}",
    "\u{306b}\u{307b}n",
    "\u{306b}\u{307b}\u{3093}",
    "\u{306b}\u{307b}\u{3093}g",
    NIHONGO,
];
/// The dead key's preedit (U+00B4 ACUTE ACCENT) and what `e` makes of it.
const ACUTE: &str = "\u{b4}";
const E_ACUTE: &str = "\u{e9}";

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
    fx: &Arc<FixtureComposer>,
) -> (Entity<ComposerView>, &'a mut VisualTestContext) {
    let target: Arc<dyn ComposerTarget> = fx.clone();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(600.)));
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    // The box has the focus, as the input method's client must.
    assert!(cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window)));
    (view, cx)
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

/// The input method's client for the composer's editor: the handler GPUI
/// installs for the focused field, over the editor's drawn bounds.
fn ime(
    view: &Entity<ComposerView>,
    cx: &mut VisualTestContext,
) -> ElementInputHandler<gpui_kit::component::input::TextareaState> {
    let bounds = cx
        .debug_bounds("composer-input")
        .expect("the editor is drawn");
    let editor = cx.update(|_, cx| view.read(cx).editor().clone());
    ElementInputHandler::new(bounds, editor)
}

/// `setMarkedText:` with the caret at the preedit's end.
fn compose(view: &Entity<ComposerView>, cx: &mut VisualTestContext, preedit: &str) {
    let mut h = ime(view, cx);
    let end = preedit.encode_utf16().count();
    cx.update(|window, cx| {
        h.replace_and_mark_text_in_range(None, preedit, Some(end..end), window, cx);
    });
    settle(cx);
}

/// `insertText:`: the composition's commit (or a plain insertion).
fn commit(view: &Entity<ComposerView>, cx: &mut VisualTestContext, text: &str) {
    let mut h = ime(view, cx);
    cx.update(|window, cx| h.replace_text_in_range(None, text, window, cx));
    settle(cx);
}

/// `unmarkText`.
fn unmark(view: &Entity<ComposerView>, cx: &mut VisualTestContext) {
    let mut h = ime(view, cx);
    cx.update(|window, cx| h.unmark_text(window, cx));
    settle(cx);
}

/// The preedit's range in UTF-16 units, `None` when nothing is composing.
fn marked(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<Range<usize>> {
    let mut h = ime(view, cx);
    cx.update(|window, cx| h.marked_text_range(window, cx))
}

/// A key with no composition on: as the user types it.
fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

/// A key press handed to the window's key handling and nothing else (see
/// the module docs): what the composer does with a key that reaches it
/// during a composition.
fn key_down(cx: &mut VisualTestContext, k: &'static str) {
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(k).expect("a keystroke"),
        is_held: false,
        prefer_character_input: false,
    });
    settle(cx);
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

/// The draft as the model holds it (what a send would carry).
fn draft(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().value().to_owned())
}

fn menu(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<Menu> {
    cx.update(|_, cx| view.read(cx).model().menu())
}

/// Every prompt the composer sent.
fn sends(fx: &FixtureComposer) -> Vec<String> {
    fx.calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn fixture() -> Arc<FixtureComposer> {
    FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None)
}

#[test]
fn enter_while_composing_sends_nothing() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    for (i, preedit) in PREEDITS.iter().enumerate() {
        compose(&view, cx, preedit);
        let units = preedit.encode_utf16().count();
        assert_eq!(marked(&view, cx), Some(0..units), "step {i}");
        assert_eq!(editor_text(&view, cx), *preedit, "step {i}");
        // The model hears of it at the commit (see the module docs).
        assert_eq!(draft(&view, cx), "", "step {i}");
    }
    // Enter is the input method's (it would commit the preedit): the
    // composer's Enter rule steps aside (PromptInput.tsx:1410).
    key_down(cx, "enter");
    assert_eq!(sends(&fx), Vec::<String>::new());
    assert_eq!(editor_text(&view, cx), NIHONGO, "the preedit is untouched");
    assert_eq!(marked(&view, cx), Some(0..4), "still composing");
    assert!(cx.debug_bounds("composer-interrupt").is_none(), "no turn");
    // Shift+Enter and Cmd+Enter are no sends either.
    for k in ["shift-enter", "cmd-enter", "ctrl-enter"] {
        key_down(cx, k);
        assert_eq!(sends(&fx), Vec::<String>::new(), "{k}");
    }
}

#[test]
fn the_other_composer_keys_are_the_input_methods_too() {
    // The whole `onKeyDown` returns while composing: Ctrl+C clears nothing,
    // Cmd+Up recalls nothing, Tab moves no focus, Escape clears nothing.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    cx.simulate_input("sent before");
    keys(cx, "enter");
    assert_eq!(sends(&fx), ["sent before"]);
    fx.finish(S1);
    settle(cx);
    cx.simulate_input("draft ");
    settle(cx);
    compose(&view, cx, NIHONGO);
    for k in ["ctrl-c", "cmd-up", "tab", "shift-tab", "up", "down"] {
        key_down(cx, k);
        assert_eq!(draft(&view, cx), "draft ", "{k}: the draft is kept");
        assert_eq!(
            editor_text(&view, cx),
            format!("draft {NIHONGO}"),
            "{k}: the box is untouched"
        );
        assert_eq!(marked(&view, cx), Some(6..10), "{k}: still composing");
        assert!(
            cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window)),
            "{k}: the box keeps the focus"
        );
    }
    // Escape: the composer's clear steps aside, and the editor's own Escape
    // ends the composition keeping its text (gpui-base's `unmark_text`).
    key_down(cx, "escape");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), format!("draft {NIHONGO}"));
    assert_eq!(draft(&view, cx), format!("draft {NIHONGO}"));
    assert_eq!(sends(&fx), ["sent before"]);
}

#[test]
fn a_slash_typed_into_a_composition_opens_no_picker() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    compose(&view, cx, "\u{306b}\u{307b}");
    assert!(menu(&view, cx).is_none());
    // `/` joins the preedit: it is no command's start.
    let preedit = "\u{306b}\u{307b}/";
    compose(&view, cx, preedit);
    assert_eq!(marked(&view, cx), Some(0..3));
    assert_eq!(editor_text(&view, cx), preedit);
    assert!(menu(&view, cx).is_none(), "no picker over a composition");
    assert!(cx.debug_bounds("composer-slash-picker").is_none());
    // Nor do `@` and `:` mid-word.
    for extra in ["@", ":sm"] {
        let preedit = format!("\u{306b}\u{307b}{extra}");
        compose(&view, cx, &preedit);
        assert_eq!(editor_text(&view, cx), preedit);
        assert!(menu(&view, cx).is_none(), "{extra}");
    }
    // Committed, it is plain text: still no picker, and Enter sends it.
    commit(&view, cx, "\u{306b}\u{307b}/");
    assert_eq!(marked(&view, cx), None);
    assert!(menu(&view, cx).is_none());
    keys(cx, "enter");
    assert_eq!(sends(&fx), ["\u{306b}\u{307b}/"]);
}

#[test]
fn a_preedit_that_is_only_a_trigger_opens_its_picker_at_the_commit() {
    // A preedit of exactly `/`, `@` or `:sm` at the box's start: no picker
    // while it is marked, the picker once it commits. (PromptInput's
    // `onChange` refreshes the pickers during a composition too,
    // PromptInput.tsx:2131-2219; the port's editor reports the text at the
    // commit: see the module docs.)
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    compose(&view, cx, "/");
    assert_eq!(marked(&view, cx), Some(0..1));
    assert!(menu(&view, cx).is_none(), "marked: no picker");
    assert!(cx.debug_bounds("composer-slash-picker").is_none());
    // Enter picks nothing and sends nothing.
    key_down(cx, "enter");
    assert_eq!(editor_text(&view, cx), "/");
    assert_eq!(sends(&fx), Vec::<String>::new());
    // Cancelled (an empty preedit): nothing is left, nothing opened.
    compose(&view, cx, "");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "");
    assert!(menu(&view, cx).is_none());
    // Composed again and committed: the commands open.
    compose(&view, cx, "/");
    assert!(menu(&view, cx).is_none());
    commit(&view, cx, "/");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(draft(&view, cx), "/");
    assert!(matches!(menu(&view, cx), Some(Menu::Slash(_))));
    assert!(cx.debug_bounds("composer-slash-picker").is_some());
    keys(cx, "escape");
    assert!(menu(&view, cx).is_none());
}

#[test]
fn commit_then_enter_sends_the_composed_text() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    cx.simulate_input("say ");
    settle(cx);
    for preedit in PREEDITS {
        compose(&view, cx, preedit);
    }
    assert_eq!(marked(&view, cx), Some(4..8), "after the typed text");
    assert_eq!(editor_text(&view, cx), format!("say {NIHONGO}"));
    assert_eq!(draft(&view, cx), "say ", "the model waits for the commit");
    commit(&view, cx, NIHONGO);
    assert_eq!(marked(&view, cx), None, "the commit ends the composition");
    assert_eq!(editor_text(&view, cx), format!("say {NIHONGO}"));
    assert_eq!(draft(&view, cx), format!("say {NIHONGO}"));
    assert_eq!(sends(&fx), Vec::<String>::new(), "a commit is no send");
    keys(cx, "enter");
    assert_eq!(sends(&fx), [format!("say {NIHONGO}")]);
    assert_eq!(editor_text(&view, cx), "");
    assert_eq!(draft(&view, cx), "");
}

#[test]
fn cancelling_a_composition_leaves_the_draft() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    cx.simulate_input("keep me ");
    settle(cx);
    // Escape in the candidate window: the input method empties the preedit.
    compose(&view, cx, "\u{306b}\u{307b}");
    assert_eq!(editor_text(&view, cx), "keep me \u{306b}\u{307b}");
    compose(&view, cx, "");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "keep me ");
    assert_eq!(draft(&view, cx), "keep me ");
    // `unmarkText` (a click elsewhere, the input source switched): the
    // composition ends and its text stays, as the platform keeps it.
    compose(&view, cx, "\u{306b}\u{307b}");
    assert_eq!(marked(&view, cx), Some(8..10));
    unmark(&view, cx);
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "keep me \u{306b}\u{307b}");
    assert_eq!(draft(&view, cx), "keep me \u{306b}\u{307b}");
    assert_eq!(sends(&fx), Vec::<String>::new(), "nothing was sent");
    // The keys are the composer's again.
    keys(cx, "enter");
    assert_eq!(sends(&fx), ["keep me \u{306b}\u{307b}"]);
}

#[test]
fn a_dead_key_acute_then_e_types_e_acute() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    cx.simulate_input("caf");
    settle(cx);
    // Option-E: the accent waits as the preedit.
    compose(&view, cx, ACUTE);
    assert_eq!(marked(&view, cx), Some(3..4));
    assert_eq!(editor_text(&view, cx), format!("caf{ACUTE}"));
    // Enter doesn't send a half-typed letter.
    key_down(cx, "enter");
    assert_eq!(sends(&fx), Vec::<String>::new());
    assert_eq!(marked(&view, cx), Some(3..4));
    // `e`: the platform inserts the composed letter over the preedit.
    commit(&view, cx, E_ACUTE);
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), format!("caf{E_ACUTE}"));
    assert_eq!(draft(&view, cx), format!("caf{E_ACUTE}"));
    // One UTF-16 unit, not the accent and the letter.
    assert_eq!(draft(&view, cx).encode_utf16().count(), 4);
    keys(cx, "enter");
    assert_eq!(sends(&fx), [format!("caf{E_ACUTE}")]);
}
