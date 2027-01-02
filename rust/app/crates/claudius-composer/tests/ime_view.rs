//! Input methods in the composer (U22g), in a headless GPUI window over the
//! fixture target. The composition is driven through the text-input
//! protocol the platform's input method speaks (`NSTextInputClient` on
//! macOS), with an `ElementInputHandler` over the editor's entity and its
//! drawn bounds, as GPUI installs one for the focused field (gpui-kit's
//! `test/input.rs:39-58` does the same): `replace_and_mark_text_in_range`
//! is the IME's preedit (`setMarkedText:`), `replace_text_in_range` its
//! commit (`insertText:`), `unmark_text` its `unmarkText`.
//!
//! What PromptInput does with a composition (PromptInput.tsx:2533-2563,
//! :1758-1761): its `keydown` rules step aside while `composingRef` is set,
//! so Enter belongs to the IME and sends nothing, and the pickers' key
//! listeners do too (`isImeComposing`). Its `onChange` runs for every edit
//! of the preedit (U22g1). Composing the hiragana for "nihongo",
//! cancelling, committing, and a dead key (acute accent, then `e`).
//!
//! Two things a reader should know:
//! - On macOS a key pressed during a composition goes to the input method
//!   first and never reaches the app's key handling (gpui-pre-macos
//!   `window.rs` ~2738-2800). [`key_down`] delivers the key to the window
//!   anyway: the tests prove the composer's own guard, the worst case.
//!   (`simulate_keystrokes` would also type an unhandled Enter's `\n`
//!   through the input handler, which no platform does mid-composition.)
//! - The composer's editor reports each edit of a preedit (gpui-base's
//!   `report_preedit`, U22g1), as Chromium fires `input` for every
//!   `insertCompositionText` and React runs `onChange` for it, with
//!   `selectionStart` at the input method's own caret. So the draft, the
//!   character count, the Send button, the draft save and the pickers
//!   follow the preedit, while the keys stay the input method's. What
//!   `composingRef` holds back (:2563) never runs for a composition, its
//!   commit included (Chromium fires the commit's `input` before
//!   `compositionend`): the image-token cleanup, the `* ` bullet and the
//!   `:name:` completion. A commit of the preedit as it stands, and the
//!   unmark that keeps it, change no value, so React fires no `onChange`
//!   for them. That event order was read from React 19 in headless
//!   Chromium, driven through CDP's `Input.imeSetComposition` and
//!   `Input.insertText`.
//!
//! Not covered here: the platform's own input methods and their candidate
//! window (U22b, at the machine). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::probe;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView, SessionCall, rules};
use claudius_gpui_theme::ThemeName;
use gpui::{
    ElementInputHandler, Entity, Focusable as _, InputHandler as _, KeyDownEvent, Keystroke,
    TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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
    probe::enable();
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
    let end = preedit.encode_utf16().count();
    compose_at(view, cx, preedit, end);
}

/// `setMarkedText:` with the input method's caret `at` UTF-16 units into
/// the preedit.
fn compose_at(view: &Entity<ComposerView>, cx: &mut VisualTestContext, preedit: &str, at: usize) {
    let mut h = ime(view, cx);
    cx.update(|window, cx| {
        h.replace_and_mark_text_in_range(None, preedit, Some(at..at), window, cx);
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

/// The footer's `N chars` (PromptInput.tsx: `value.length`), as the view
/// draws it from the model.
fn chars(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> usize {
    rules::utf16_len(&draft(view, cx))
}

/// Whether the Send button is `disabled` (PromptInput.tsx:2315).
fn send_disabled(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| probe::find(window, "composer-send"))
        .expect("Send is drawn")
        .disabled()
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
        // `onChange` runs for each edit of the preedit (see the module docs).
        assert_eq!(draft(&view, cx), *preedit, "step {i}");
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
    assert_eq!(draft(&view, cx), format!("draft {NIHONGO}"));
    for k in ["ctrl-c", "cmd-up", "tab", "shift-tab", "up", "down"] {
        key_down(cx, k);
        assert_eq!(
            draft(&view, cx),
            format!("draft {NIHONGO}"),
            "{k}: the draft is kept"
        );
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
fn a_preedit_on_a_recalled_prompt_is_an_edit() {
    // Cmd+Up shows the last prompt; while it is untouched the save keeps
    // the stashed draft, here the empty box (CC 2.1.348). A preedit on it
    // changes the value, so the save effect sees an edit, the user's work,
    // and saves it as it stands.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    cx.simulate_input("sent before");
    keys(cx, "enter");
    fx.finish(S1);
    settle(cx);
    keys(cx, "cmd-up");
    assert_eq!(draft(&view, cx), "sent before");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    settle(cx);
    assert_eq!(
        fx.draft(S1),
        Some(json!({"text": "", "images": []})),
        "browsing saves the stash"
    );
    compose(&view, cx, " \u{306b}");
    assert_eq!(draft(&view, cx), "sent before \u{306b}");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    settle(cx);
    assert_eq!(
        fx.draft(S1),
        Some(json!({"text": "sent before \u{306b}", "images": []}))
    );
    assert_eq!(marked(&view, cx), Some(11..13), "still composing");
}

#[test]
fn a_slash_typed_into_a_composition_opens_no_picker() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    compose(&view, cx, "\u{306b}\u{307b}");
    assert!(menu(&view, cx).is_none());
    // `/` joins the preedit after the kana, mid-word: it is no command's
    // start, so the pickers `onChange` refreshes stay shut.
    let preedit = "\u{306b}\u{307b}/";
    compose(&view, cx, preedit);
    assert_eq!(marked(&view, cx), Some(0..3));
    assert_eq!(editor_text(&view, cx), preedit);
    assert_eq!(draft(&view, cx), preedit);
    assert!(menu(&view, cx).is_none(), "a mid-word `/`");
    assert!(cx.debug_bounds("composer-slash-picker").is_none());
    // Nor do `@` and `:` mid-word.
    for extra in ["@", ":sm"] {
        let preedit = format!("\u{306b}\u{307b}{extra}");
        compose(&view, cx, &preedit);
        assert_eq!(editor_text(&view, cx), preedit);
        assert_eq!(draft(&view, cx), preedit);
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
fn a_preedit_that_is_only_a_trigger_opens_its_picker_while_composing() {
    // A preedit of exactly `/`, `@` or `:sm` at the box's start: PromptInput's
    // `onChange` refreshes the pickers during a composition too
    // (PromptInput.tsx:2539-2667), so each opens while it is marked, and the
    // keys stay the input method's (`isImeComposing`).
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    compose(&view, cx, "/");
    assert_eq!(marked(&view, cx), Some(0..1));
    assert_eq!(draft(&view, cx), "/");
    assert!(matches!(menu(&view, cx), Some(Menu::Slash(_))), "marked");
    assert!(cx.debug_bounds("composer-slash-picker").is_some());
    // Enter is the input method's: the picker picks nothing, nothing is sent.
    key_down(cx, "enter");
    assert_eq!(editor_text(&view, cx), "/");
    assert_eq!(marked(&view, cx), Some(0..1));
    assert_eq!(sends(&fx), Vec::<String>::new());
    assert!(matches!(menu(&view, cx), Some(Menu::Slash(_))));
    // Cancelled (an empty preedit): the empty value shuts it.
    compose(&view, cx, "");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "");
    assert_eq!(draft(&view, cx), "");
    assert!(menu(&view, cx).is_none());
    assert!(cx.debug_bounds("composer-slash-picker").is_none());
    // `@` and `:sm` open theirs the same way.
    compose(&view, cx, "@");
    assert!(matches!(menu(&view, cx), Some(Menu::At(_))), "@");
    compose(&view, cx, ":sm");
    assert!(matches!(menu(&view, cx), Some(Menu::Emoji(_))), ":sm");
    compose(&view, cx, "");
    assert!(menu(&view, cx).is_none());
    // Composed again and committed as it stands: the commands stay open.
    compose(&view, cx, "/");
    assert!(matches!(menu(&view, cx), Some(Menu::Slash(_))));
    commit(&view, cx, "/");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(draft(&view, cx), "/");
    assert!(matches!(menu(&view, cx), Some(Menu::Slash(_))));
    assert!(cx.debug_bounds("composer-slash-picker").is_some());
    keys(cx, "escape");
    assert!(menu(&view, cx).is_none());
}

#[test]
fn the_pickers_read_the_input_methods_caret() {
    // `refreshPickerState(next, e.target.selectionStart)`: in a preedit,
    // Chromium's `selectionStart` is the input method's caret, here right
    // after the `/`, so the commands are filtered by nothing yet.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    let preedit = "/\u{306b}\u{307b}";
    compose_at(&view, cx, preedit, 1);
    assert_eq!(marked(&view, cx), Some(0..3));
    assert_eq!(draft(&view, cx), preedit);
    let Some(Menu::Slash(m)) = menu(&view, cx) else {
        panic!("the commands are open");
    };
    assert_eq!(m.filter, "");
    assert!(!m.rows.is_empty());
    // Committed as it stands: the value is the one React last saw, so no
    // `onChange` runs, but the caret moves to the end with the composition
    // over, and `onSelect` has the filter follow it (CC 2.1.347). No
    // command matches it, so no row shows.
    commit(&view, cx, preedit);
    assert_eq!(marked(&view, cx), None);
    assert_eq!(draft(&view, cx), preedit);
    let picker = cx.update(|_, cx| view.read(cx).model().picker().clone());
    assert!(picker.open);
    assert_eq!(picker.slash_query.as_deref(), Some("\u{306b}\u{307b}"));
    assert!(menu(&view, cx).is_none());
}

#[test]
fn the_count_the_send_button_and_the_saved_draft_follow_the_preedit() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    assert_eq!(chars(&view, cx), 0);
    assert!(send_disabled(cx), "an empty box");
    compose(&view, cx, NIHONGO);
    assert_eq!(marked(&view, cx), Some(0..4));
    assert_eq!(chars(&view, cx), 4);
    assert!(!send_disabled(cx), "the preedit is the draft");
    // The draft save's debounce runs off the value, the preedit's included.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    settle(cx);
    assert_eq!(fx.draft(S1), Some(json!({"text": NIHONGO, "images": []})));
    assert_eq!(marked(&view, cx), Some(0..4), "still composing");
    // Cancelled: back to an empty box.
    compose(&view, cx, "");
    assert_eq!(chars(&view, cx), 0);
    assert!(send_disabled(cx));
    assert_eq!(sends(&fx), Vec::<String>::new());
}

#[test]
fn a_commit_is_still_part_of_the_composition() {
    // Chromium fires the commit's `input` before `compositionend`, so
    // `composingRef` is still set when `onChange` sees it: the rules it
    // holds back for typed text skip the commit's edit as they skip the
    // preedit's (PromptInput.tsx:2563).
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    // `* ` at a line start, committed: no bullet (typed, it is one).
    compose(&view, cx, "*");
    commit(&view, cx, "* ");
    assert_eq!(marked(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "* ");
    assert_eq!(draft(&view, cx), "* ");
    keys(cx, "cmd-a backspace");
    assert_eq!(draft(&view, cx), "");
    // A `:smile:` closed by a commit: no emoji (typed, it is one).
    cx.simulate_input(":smil");
    settle(cx);
    compose(&view, cx, "e");
    assert_eq!(draft(&view, cx), ":smile");
    commit(&view, cx, "e:");
    assert_eq!(editor_text(&view, cx), ":smile:");
    assert_eq!(draft(&view, cx), ":smile:");
    // The same keys typed: both rules fire.
    keys(cx, "cmd-a backspace");
    cx.simulate_input("* ");
    settle(cx);
    assert_eq!(draft(&view, cx), "\u{2022} ");
    keys(cx, "cmd-a backspace");
    cx.simulate_input(":smile:");
    settle(cx);
    assert_eq!(draft(&view, cx), "\u{1f604}");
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
    assert_eq!(draft(&view, cx), format!("say {NIHONGO}"), "the preedit");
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
    assert_eq!(draft(&view, cx), "keep me \u{306b}\u{307b}");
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
    assert_eq!(draft(&view, cx), format!("caf{ACUTE}"));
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

/// GF754: the app's own write ends the system's composition too, or its next
/// key would put the preedit in a second time.
#[test]
fn a_write_by_the_app_ends_the_composition() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    let ended = Rc::new(Cell::new(0));
    let count = ended.clone();
    gpui_kit::base::input::set_end_composition(Some(Rc::new(move || count.set(count.get() + 1))));
    compose(&view, cx, NIHONGO);
    assert_eq!((marked(&view, cx), ended.get()), (Some(0..4), 0));
    cx.update(|window, cx| view.update(cx, |v, cx| v.append("quoted", window, cx)));
    settle(cx);
    assert_eq!((marked(&view, cx), ended.get()), (None, 1));
    let both = format!("{NIHONGO}\nquoted");
    assert_eq!(editor_text(&view, cx), both);
    assert_eq!(draft(&view, cx), both);
    // With nothing composing the system isn't asked.
    cx.update(|window, cx| view.update(cx, |v, cx| v.append("more", window, cx)));
    settle(cx);
    assert_eq!(ended.get(), 1);
    gpui_kit::base::input::set_end_composition(None);
}
