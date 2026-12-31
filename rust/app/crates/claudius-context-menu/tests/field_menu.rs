//! The text fields' own right-click menu (U18c1b, U18c3) and their spelling
//! (U18c1b) in a headless window (`TestAppContext`, CoreText), with a fake
//! dictionary ([`WordList`]) as the spelling service.
//!
//! Electron's menu over an editable element (`context-menu.ts`'s template
//! over Chromium's `ContextMenuParams`): the marked word's corrections and
//! "Add to Dictionary" first, then Cut / Copy / Paste / Select All with
//! Blink's edit flags, then the selection's extras. Blink's spell checker:
//! the focused field's misspelt words underlined, but not the word a
//! keystroke is still typing; an edited field checked again once its edits
//! pause; a single-line field's marks dropped on blur, a textarea's kept;
//! nothing marked where `spellcheck` is off, in a password field, or in one
//! the user can't edit. Each item is "picked" by dispatching its action
//! through `Window::dispatch_action`, as gpui-kit's `NativeMenu` does.

#![cfg(target_os = "macos")]

use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc, time::Duration};

use claudius_context_menu::native::{self, Shown, last_shown};
use claudius_context_menu::rules::{Command, Entry, Host as MenuHost};
use claudius_context_menu::spelling::{self, SpellChecker, WordList};
use claudius_context_menu::{MenuKeys as _, show_input_menu};
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    Modifiers, MouseButton, ParentElement as _, Pixels, Point, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::input::{CHECK_IDLE, InputBaseState, InputModeKind, SpellingMark, mac_marks};
use gpui_kit::component::input::{self, Input, InputState, Textarea, TextareaState};
use gpui_kit::component::native_menu;

const WORDS: &[&str] = &[
    "alpha", "beta", "gamma", "hello", "help", "hero", "world", "the", "quick", "brown", "fox",
    "foxy",
];

struct Host {
    outer: FocusHandle,
    field: Entity<InputState>,
    area: Entity<TextareaState>,
    /// The field's `readonly` (the `Input` element's).
    readonly: bool,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host")
            .track_focus(&self.outer)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(24.))
            .p(px(24.))
            // As a page's root: Shift-F10 in a field opens its menu.
            .on_show_menu(|at, window, cx| {
                show_input_menu(at, window, cx);
            })
            .child(
                div()
                    .debug_selector(|| "field".into())
                    .w(px(400.))
                    .child(Input::new(&self.field).readonly(self.readonly)),
            )
            .child(
                div()
                    .debug_selector(|| "area".into())
                    .w(px(400.))
                    .child(Textarea::new(&self.area)),
            )
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

/// The window, with `words` as the spelling service (none without).
fn open(words: Option<Rc<WordList>>) -> Ui {
    open_with(words.map(|words| words as Rc<dyn SpellChecker>))
}

fn open_with(words: Option<Rc<dyn SpellChecker>>) -> Ui {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_context_menu::init(cx);
        if let Some(words) = words {
            spelling::install(words, cx);
        }
    });
    let mut host = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let h = cx.new(|cx| Host {
            outer: cx.focus_handle(),
            field: cx.new(|cx| InputState::new(window, cx)),
            area: cx.new(|cx| TextareaState::new(window, cx)),
            readonly: false,
        });
        host = Some(h.clone());
        gpui_kit::base::Root::new(h, window, cx)
    });
    let cx = cx.clone();
    cx.simulate_resize(size(px(900.), px(600.)));
    let mut ui = Ui {
        host: host.expect("the host"),
        cx,
    };
    ui.settle();
    ui
}

/// The dictionary: [`WORDS`], with corrections for "helo".
fn dictionary() -> Rc<WordList> {
    Rc::new(WordList::new(WORDS.iter().copied()).suggest("helo", &["hello", "help", "hero"]))
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    /// Lets `duration` pass on the test clock.
    fn wait(&mut self, duration: Duration) {
        self.cx.executor().advance_clock(duration);
        self.settle();
    }

    fn field(&mut self) -> Entity<InputState> {
        self.host.read_with(&self.cx, |h, _| h.field.clone())
    }

    fn area(&mut self) -> Entity<TextareaState> {
        self.host.read_with(&self.cx, |h, _| h.area.clone())
    }

    fn focus<M: InputModeKind>(&mut self, input: &Entity<InputBaseState<M>>) {
        self.cx
            .update(|window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    /// The words `input` marks misspelt.
    fn marked<M: InputModeKind>(&mut self, input: &Entity<InputBaseState<M>>) -> Vec<String> {
        self.cx.update(|_, cx| {
            let s = input.read(cx);
            let text = s.text().to_string();
            s.misspellings()
                .into_iter()
                .map(|r| text[r].to_owned())
                .collect()
        })
    }

    /// The underline marks `input`'s last paint drew.
    fn painted<M: InputModeKind>(
        &mut self,
        input: &Entity<InputBaseState<M>>,
    ) -> Vec<SpellingMark> {
        self.cx
            .update(|_, cx| input.read(cx).spelling_marks().to_vec())
    }

    /// Where `range` of `input`'s text is drawn.
    fn bounds_of<M: InputModeKind>(
        &mut self,
        input: &Entity<InputBaseState<M>>,
        range: Range<usize>,
    ) -> Bounds<Pixels> {
        self.cx
            .update(|_, cx| input.read(cx).range_to_bounds(&range))
            .expect("the range is laid out")
    }

    fn selected<M: InputModeKind>(&mut self, input: &Entity<InputBaseState<M>>) -> String {
        self.cx
            .update(|_, cx| input.read(cx).selected_value().to_string())
    }

    fn value<M: InputModeKind>(&mut self, input: &Entity<InputBaseState<M>>) -> String {
        self.cx.update(|_, cx| input.read(cx).value().to_string())
    }

    /// A right click at `at`, which pops up a menu there.
    fn right_click(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.settle();
        assert_eq!(
            self.shown().map(|s| s.position),
            Some(at),
            "a menu at {at:?}"
        );
    }

    /// A right click on `range` of `input`'s text.
    fn right_click_on<M: InputModeKind>(
        &mut self,
        input: &Entity<InputBaseState<M>>,
        range: Range<usize>,
    ) {
        let at = self.bounds_of(input, range).center();
        self.right_click(at);
    }

    fn shown(&mut self) -> Option<Shown> {
        self.cx.update(|_, cx| last_shown(cx))
    }

    fn menu(&mut self) -> Vec<(String, bool)> {
        let shown = self.shown().expect("a menu is shown");
        shown
            .entries
            .iter()
            .map(|e| match e {
                Entry::Item { label, enabled, .. } => (label.clone(), *enabled),
                other => (other.label().to_owned(), true),
            })
            .collect()
    }

    fn labels(&mut self) -> Vec<String> {
        self.menu().into_iter().map(|(label, _)| label).collect()
    }

    fn pick(&mut self, label: &str) {
        let shown = self.shown().expect("a menu is shown");
        let command = find(&shown.entries, label)
            .unwrap_or_else(|| panic!("no {label} in {:?}", shown.entries))
            .clone();
        self.cx.update(|window, cx| {
            window.dispatch_action(native::action(&command), cx);
        });
        self.settle();
    }
}

fn find<'a>(entries: &'a [Entry], label: &str) -> Option<&'a Command> {
    entries.iter().find_map(|e| match e {
        Entry::Item {
            label: l,
            command: Some(c),
            ..
        } if l == label => Some(c),
        Entry::Submenu { items, .. } => find(items, label),
        _ => None,
    })
}

const EDIT: [&str; 4] = ["Cut", "Copy", "Paste", "Select All"];
const EXTRAS: [&str; 3] = ["", "Copy as Quoted Markdown", "Search Web For Selection"];

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

// ---- the menu --------------------------------------------------------------

#[test]
fn an_empty_field_s_menu_offers_paste_alone() {
    let mut ui = open(None);
    let b = ui.cx.debug_bounds("field").expect("the field");
    ui.right_click(point(b.origin.x + px(40.), b.center().y));
    // Blink's edit flags: nothing to cut, copy or select in an empty field.
    assert_eq!(
        ui.menu(),
        [
            ("Cut".to_owned(), false),
            ("Copy".to_owned(), false),
            ("Paste".to_owned(), true),
            ("Select All".to_owned(), false),
        ]
    );
}

#[test]
fn a_selection_in_a_field_adds_the_selection_s_extras() {
    // U18c3: after Select All, the TS template's power moves on the
    // selection (`context-menu.ts:190-239`), in a field as anywhere.
    let mut ui = open(None);
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("hello world");
    ui.cx
        .update(|window, cx| window.dispatch_action(Box::new(input::SelectAll), cx));
    ui.settle();
    ui.right_click_on(&field, 2..4);
    assert_eq!(ui.labels(), strings(&[EDIT.as_slice(), &EXTRAS].concat()));
    assert!(ui.menu().iter().all(|(_, enabled)| *enabled));
    // A right click inside the selection keeps it.
    assert_eq!(ui.selected(&field), "hello world");

    ui.pick("Copy as Quoted Markdown");
    let clipboard = ui
        .cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text());
    assert_eq!(clipboard.as_deref(), Some("> hello world"));
    ui.pick("DuckDuckGo");
    assert_eq!(
        ui.cx.opened_url().as_deref(),
        Some("https://duckduckgo.com/?q=hello%20world")
    );

    // In a chat window, the chat moves too.
    ui.cx
        .update(|_, cx| native::set_host(MenuHost { chat: true }, cx));
    ui.right_click_on(&field, 2..4);
    assert_eq!(
        ui.labels(),
        strings(&[
            "Cut",
            "Copy",
            "Paste",
            "Select All",
            "",
            "Start New Chat With \"hello world\"",
            "Append Selection to Current Chat",
            "Copy as Quoted Markdown",
            "Quick Actions",
            "Search Web For Selection",
        ])
    );
}

#[test]
fn a_right_click_on_a_word_selects_it_but_not_on_the_caret() {
    // Blink's `ShouldSelectOnContextualMenuClick` on macOS: the closest
    // word, unless the click lands on the caret.
    let mut ui = open(None);
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("alpha beta gamma");
    ui.right_click_on(&field, 7..8);
    assert_eq!(ui.selected(&field), "beta");
    assert_eq!(ui.labels(), strings(&[EDIT.as_slice(), &EXTRAS].concat()));
    ui.pick("Copy as Quoted Markdown");
    let clipboard = ui
        .cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text());
    assert_eq!(clipboard.as_deref(), Some("> beta"));

    // The caret at the end, and a click past the text, on the caret.
    ui.cx.simulate_keystrokes("cmd-right");
    ui.settle();
    let end = ui.bounds_of(&field, 16..16);
    ui.right_click(point(end.origin.x + px(40.), end.center().y));
    assert_eq!(ui.selected(&field), "");
    assert_eq!(ui.labels(), strings(&EDIT));
}

// ---- spelling --------------------------------------------------------------

#[test]
fn a_misspelt_word_is_underlined_once_the_edits_pause() {
    let words = dictionary();
    let mut ui = open(Some(words));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("helo world");
    // Checked once the edits pause.
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helo"]);

    // Blink's macOS underline under the word, just under the baseline:
    // at 2x (the test window's), round dots 4 device pixels wide, spread
    // evenly over the word.
    let check = |marks: &[SpellingMark], word: Bounds<Pixels>| {
        assert!(marks.len() >= 3, "{marks:?}");
        for mark in marks {
            assert!(
                mark.bounds.left() >= word.left() - px(1.) && mark.bounds.right() <= word.right(),
                "{mark:?} under {word:?}"
            );
            assert!(
                mark.bounds.top() > word.center().y && mark.bounds.bottom() <= word.bottom(),
                "{mark:?} under {word:?}"
            );
        }
    };
    let word = ui.bounds_of(&field, 0..4);
    let dots = ui.painted(&field);
    check(&dots, word);
    for (i, dot) in dots.iter().enumerate() {
        assert!(dot.round, "{dots:?}");
        assert_eq!(dot.bounds.size, size(px(2.), px(2.)), "{dots:?}");
        if i > 0 {
            let step = dot.bounds.left() - dots[i - 1].bounds.left();
            assert!(step >= px(3.) && step <= px(5.), "{dots:?}");
        }
    }
    // At 1x: butt dashes as long as they are thick (2 px), with gaps as
    // long, from the run's whole-pixel start.
    ui.cx.simulate_scale_factor_change(1.);
    ui.settle();
    let word = ui.bounds_of(&field, 0..4);
    let dashes = ui.painted(&field);
    check(&dashes, word);
    assert_eq!(dashes[0].bounds.left(), word.left().floor());
    for (i, dash) in dashes.iter().enumerate() {
        assert!(!dash.round, "{dashes:?}");
        if i + 1 < dashes.len() {
            assert_eq!(dash.bounds.size, size(px(2.), px(2.)), "{dashes:?}");
        }
        if i > 0 {
            assert_eq!(dash.bounds.left() - dashes[i - 1].bounds.left(), px(4.));
        }
    }
    // "world" is spelt right: nothing past "helo".
    let world = ui.bounds_of(&field, 5..10);
    assert!(dashes.iter().all(|m| m.bounds.right() < world.left()));
}

#[test]
fn the_underline_is_blink_s_mac_one() {
    // 1x: 2 px thick, `max(1, ceil(1))` = 1 px under the baseline, its
    // middle floored; dashes from the run's whole-pixel start.
    assert_eq!(
        mac_marks(10.3, 20.7, 10., 1.),
        [
            (10., 11., 2., 2., false),
            (14., 11., 2., 2., false),
            (18., 11., 2., 2., false),
        ]
    );
    // Up to two dashes long, one bar; up to three, two dashes scaled.
    assert_eq!(mac_marks(10., 13., 10., 1.), [(10., 11., 3., 2., false)]);
    let two = mac_marks(10., 15., 10., 1.);
    assert_eq!(two.len(), 2);
    assert!((two[0].2 - 2. * 5. / 6.).abs() < 1e-4, "{two:?}");
    assert!((two[1].0 - (10. + 4. * 5. / 6.)).abs() < 1e-4, "{two:?}");
    assert!((two[1].0 + two[1].2 - 15.).abs() < 1e-4, "{two:?}");
    // 2x: 4 px thick, 2 px under the baseline, round dots, the ends pulled
    // in by half a dot and the gaps `SelectBestDashGap`'s (3.2 px over 40).
    let dots = mac_marks(20., 60., 20., 2.);
    assert_eq!(dots.len(), 6, "{dots:?}");
    for (i, &(x, y, w, h, round)) in dots.iter().enumerate() {
        assert!(round);
        assert_eq!((y, w, h), (22., 4., 4.));
        let want = 20. + i as f32 * (3.2 + 4. - 0.01);
        assert!((x - want).abs() < 1e-3, "{dots:?}");
    }
    // Nothing for an empty run.
    assert!(mac_marks(5., 5., 10., 1.).is_empty());
}

#[test]
fn the_word_being_typed_is_underlined_once_the_caret_leaves_it_or_a_second_passes() {
    let mut ui = open(Some(dictionary()));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("helo");
    ui.wait(CHECK_IDLE);
    // Blink's hot mode skips the word before the caret.
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    // Its cold mode, a second after the keystroke, does not.
    ui.wait(Duration::from_millis(800));
    assert_eq!(ui.marked(&field), ["helo"]);

    // A keystroke into the word: unmarked again, though still misspelt.
    ui.type_text("x");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    // The caret leaves it: marked.
    ui.cx.simulate_keystrokes("left");
    ui.settle();
    assert_eq!(ui.marked(&field), ["helox"]);

    // A space ends the word: marked as soon as the check runs.
    ui.cx.simulate_keystrokes("cmd-right");
    ui.type_text(" brwn");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helox"]);
    ui.type_text(" ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helox", "brwn"]);
}

#[test]
fn marks_follow_an_edit_until_the_words_are_checked_again() {
    let mut ui = open(Some(dictionary()));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("fox helo brwn");
    ui.wait(Duration::from_secs(1));
    assert_eq!(ui.marked(&field), ["helo", "brwn"]);
    // A letter typed in front of them: both marks move with their words
    // at once, before the words are checked again.
    ui.cx.simulate_keystrokes("cmd-left right right right");
    ui.type_text("y");
    assert_eq!(ui.value(&field), "foxy helo brwn");
    assert_eq!(ui.marked(&field), ["helo", "brwn"]);
    // A comma typed after a marked word keeps its mark.
    ui.cx.simulate_keystrokes("right right right right right");
    ui.type_text(",");
    assert_eq!(ui.value(&field), "foxy helo, brwn");
    assert_eq!(ui.marked(&field), ["helo", "brwn"]);
    // A letter typed against a marked word drops its mark until the
    // check, and the caret leaving it.
    ui.cx.simulate_keystrokes("cmd-right");
    ui.type_text("o");
    assert_eq!(ui.marked(&field), ["helo"]);
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helo"]);
    ui.cx.simulate_keystrokes("left");
    ui.settle();
    assert_eq!(ui.marked(&field), ["helo", "brwno"]);
}

#[test]
fn a_correction_replaces_the_word_and_add_to_dictionary_learns_it() {
    let words = dictionary();
    let mut ui = open(Some(words.clone()));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("helo world zorp ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helo", "zorp"]);

    // A right click on the marked word selects it and offers its
    // corrections, then the field's items and the selection's.
    ui.right_click_on(&field, 1..2);
    assert_eq!(ui.selected(&field), "helo");
    assert_eq!(
        ui.labels(),
        strings(
            &[
                ["hello", "help", "hero", "Add to Dictionary", ""].as_slice(),
                &EDIT,
                &EXTRAS
            ]
            .concat()
        )
    );
    ui.pick("help");
    assert_eq!(ui.value(&field), "help world zorp ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["zorp"]);
    // One undo step puts the misspelt word back.
    ui.cx.simulate_keystrokes("cmd-z");
    ui.settle();
    assert_eq!(ui.value(&field), "helo world zorp ");

    // No corrections: Chromium's disabled "No spelling suggestions".
    ui.right_click_on(&field, 12..13);
    assert_eq!(ui.selected(&field), "zorp");
    assert_eq!(
        ui.menu()[..3],
        [
            ("No spelling suggestions".to_owned(), false),
            ("Add to Dictionary".to_owned(), true),
            ("".to_owned(), true),
        ]
    );
    ui.pick("Add to Dictionary");
    assert_eq!(words.learnt(), ["zorp"]);
    // Learnt: no field marks it any more, at once.
    assert_eq!(ui.marked(&field), ["helo"]);
    let zorp = ui.bounds_of(&field, 11..15);
    assert!(
        ui.painted(&field)
            .iter()
            .all(|m| m.bounds.right() < zorp.left())
    );
}

#[test]
fn shift_f10_on_a_marked_word_offers_its_corrections() {
    let mut ui = open(Some(dictionary()));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("helo world");
    ui.wait(CHECK_IDLE);
    // The caret into "helo": the keyboard's menu selects the marked word
    // under it (`SelectMisspellingAsync`).
    ui.cx.simulate_keystrokes("cmd-left right");
    ui.settle();
    ui.cx.simulate_keystrokes("shift-f10");
    ui.settle();
    assert_eq!(ui.selected(&field), "helo");
    assert_eq!(
        ui.labels()[..5],
        strings(&["hello", "help", "hero", "Add to Dictionary", ""])
    );
    ui.pick("hello");
    assert_eq!(ui.value(&field), "hello world");
}

#[test]
fn a_single_line_field_drops_its_marks_on_blur_and_a_textarea_keeps_them() {
    let mut ui = open(Some(dictionary()));
    let field = ui.field();
    let area = ui.area();
    ui.focus(&field);
    ui.type_text("helo world ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helo"]);

    ui.focus(&area);
    // `DidEndEditingOnTextField`.
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    assert!(ui.painted(&field).is_empty());
    ui.type_text("brwn fox\nthe qick ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&area), ["brwn", "qick"]);
    // Marks on the second line sit under it.
    let qick = ui.bounds_of(&area, 13..17);
    assert!(
        ui.painted(&area)
            .iter()
            .any(|m| m.bounds.top() > qick.center().y && m.bounds.bottom() <= qick.bottom())
    );

    ui.focus(&field);
    assert_eq!(ui.marked(&area), ["brwn", "qick"]);
    // Focused again, the field checks its words at once.
    assert_eq!(ui.marked(&field), ["helo"]);
}

#[test]
fn fields_that_do_not_spellcheck_mark_nothing() {
    let mut ui = open(Some(dictionary()));
    let field = ui.field();
    ui.focus(&field);
    ui.type_text("helo world ");
    ui.wait(CHECK_IDLE);
    assert_eq!(ui.marked(&field), ["helo"]);

    // `spellcheck={false}`: the marks go at once, and the menu has no
    // spelling items.
    ui.cx
        .update(|_, cx| field.update(cx, |s, cx| s.set_spellcheck(false, cx)));
    ui.settle();
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    assert!(ui.painted(&field).is_empty());
    ui.right_click_on(&field, 1..2);
    assert_eq!(ui.labels(), strings(&[EDIT.as_slice(), &EXTRAS].concat()));
    ui.cx
        .update(|_, cx| field.update(cx, |s, cx| s.set_spellcheck(true, cx)));
    ui.settle();
    assert_eq!(ui.marked(&field), ["helo"]);

    // A password field.
    ui.cx.update(|window, cx| {
        field.update(cx, |s, cx| s.set_masked(true, window, cx));
    });
    ui.settle();
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    ui.cx.update(|window, cx| {
        field.update(cx, |s, cx| s.set_masked(false, window, cx));
    });
    ui.settle();
    assert_eq!(ui.marked(&field), ["helo"]);

    // A read-only field.
    let host = ui.host.clone();
    ui.cx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.readonly = true;
            cx.notify();
        })
    });
    ui.settle();
    assert_eq!(ui.marked(&field), Vec::<String>::new());
    assert!(ui.painted(&field).is_empty());
}

type Answer = oneshot::Sender<Vec<Range<usize>>>;

/// A checker whose answers the test gives, when it wants.
#[derive(Default)]
struct Held(RefCell<Vec<(String, Answer)>>);

impl Held {
    /// The oldest check that waits.
    fn take(&self) -> (String, Answer) {
        self.0.borrow_mut().remove(0)
    }

    fn waiting(&self) -> usize {
        self.0.borrow().len()
    }
}

impl SpellChecker for Held {
    fn check(&self, text: String) -> oneshot::Receiver<Vec<Range<usize>>> {
        let (tx, rx) = oneshot::channel();
        self.0.borrow_mut().push((text, tx));
        rx
    }

    fn suggestions(&self, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn learn(&self, _: &str) {}
}

impl Ui {
    /// Lets `duration` pass, with no draw but those the app asks for.
    fn pass(&mut self, duration: Duration) {
        self.cx.executor().advance_clock(duration);
        self.cx.run_until_parked();
    }
}

#[test]
fn typing_goes_on_while_the_words_are_checked_and_a_late_answer_is_dropped() {
    let held = Rc::new(Held::default());
    let mut ui = open_with(Some(held.clone()));
    let area = ui.area();
    ui.focus(&area);
    let _ = held.take().1.send(Vec::new());
    ui.cx.simulate_input("helo ");
    ui.pass(CHECK_IDLE);
    let (text, answer) = held.take();
    assert_eq!(text, "helo ");

    // The check is out: the letters arrive, and nothing else is asked.
    ui.cx.simulate_input("wrld ");
    ui.pass(CHECK_IDLE);
    assert_eq!(ui.value(&area), "helo wrld ");
    assert_eq!(held.waiting(), 0);

    // Its answer is for the older text; the text as it is now is asked for.
    let _ = answer.send(std::iter::once(0..4).collect());
    ui.pass(Duration::ZERO);
    assert_eq!(ui.marked(&area), Vec::<String>::new());
    let (text, answer) = held.take();
    assert_eq!(text, "helo wrld ");
    // That answer shows without another event.
    let _ = answer.send(vec![0..4, 5..9]);
    ui.pass(Duration::ZERO);
    assert_eq!(ui.marked(&area), ["helo", "wrld"]);
    assert!(!ui.painted(&area).is_empty());
    assert_eq!(held.waiting(), 0);
}

#[test]
fn a_check_without_an_answer_doesn_t_hold_up_the_next() {
    let held = Rc::new(Held::default());
    let mut ui = open_with(Some(held.clone()));
    let area = ui.area();
    ui.focus(&area);
    drop(held.take());
    ui.cx.simulate_input("helo ");
    ui.pass(CHECK_IDLE);
    let _ = held.take().1.send(std::iter::once(0..4).collect());
    ui.pass(Duration::ZERO);
    assert_eq!(ui.marked(&area), ["helo"]);
}

#[test]
fn a_menu_s_paste_goes_to_the_field_it_was_opened_on() {
    let mut ui = open(None);
    let (field, area) = (ui.field(), ui.area());
    ui.focus(&field);
    let opened_on = ui.cx.update(|window, cx| window.focused(cx));
    ui.cx
        .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into())));
    let paste = |ui: &mut Ui, on: Option<FocusHandle>| {
        ui.cx.update(|window, cx| {
            native_menu::dispatch(Box::new(input::Paste), on, window, cx);
        });
        ui.settle();
    };
    // The focus moved while the menu was open.
    ui.focus(&area);
    paste(&mut ui, opened_on.clone());
    assert_eq!(ui.value(&field), "pasted");
    assert_eq!(ui.value(&area), "");
    // Opened with the focus nowhere: nowhere.
    paste(&mut ui, None);
    assert_eq!(ui.value(&area), "");
    // The usual case.
    ui.focus(&field);
    paste(&mut ui, opened_on);
    assert_eq!(ui.value(&field), "pastedpasted");
}
