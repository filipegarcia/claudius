//! The dialog's keys in a headless window (`TestAppContext`, CoreText), one
//! test group per kind, against the HTML Standard's simple dialogs as
//! Chromium shows them (see the crate docs): Escape aborts (`null` /
//! `false` / closed), Enter responds positively (the text / `true` /
//! closed), the prompt's default text starts selected, focus moves in on
//! open, Tab and Shift-Tab cycle inside, and focus goes back on close.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_dialog::{
    Answer, Ids, Look, Modal, ModalSpec, PAGE_WIDTH, PageDialog, Platform, Spec, follow_keys, sync,
    sync_modal,
};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyBinding, KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px,
    size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

gpui::actions!(host, [HostDismiss, HostSubmit]);

/// A page: a search field that has focus before the dialog opens, the
/// model's pending dialog, and what came back.
struct Host {
    pending: Option<Spec>,
    /// Opened after the next answer (a prompt's alert).
    then: Option<Spec>,
    dialog: Option<PageDialog>,
    /// The same for a custom-body modal.
    want_modal: Option<ModalSpec>,
    modal: Option<Modal>,
    search: Entity<InputState>,
    /// Another field, focused by the answer when `focus_other` is set (a
    /// page that opens an editor, say).
    other: Entity<InputState>,
    focus_other: bool,
    answers: Vec<Answer>,
    /// Host-level Escape / Enter that fired (they mustn't while a dialog is
    /// open).
    host_keys: Vec<&'static str>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        sync(&mut self.dialog, self.pending.clone(), window, cx);
        let dialog = self.dialog.as_ref().map(|d| {
            d.render(
                ThemeName::Dark,
                cx,
                |host: &mut Host, answer, window, cx| {
                    host.answers.push(answer);
                    if host.focus_other {
                        host.other.update(cx, |s, cx| s.focus(window, cx));
                    }
                    host.pending = host.then.take();
                    cx.notify();
                },
            )
        });
        sync_modal(&mut self.modal, self.want_modal.clone(), window, cx);
        let modal = self.modal.as_ref().map(|m| {
            m.render(
                ThemeName::Dark,
                div().child("body").into_any_element(),
                window,
                cx,
                |host: &mut Host, _, cx| {
                    host.want_modal = None;
                    cx.notify();
                },
            )
        });
        follow_keys(div(), window, cx)
            .key_context("Host")
            .on_action(cx.listener(|h, _: &HostDismiss, _, _| h.host_keys.push("escape")))
            .on_action(cx.listener(|h, _: &HostSubmit, _, _| h.host_keys.push("enter")))
            .relative()
            .size_full()
            .child(div().w(px(300.)).child(Input::new(&self.search)))
            .child(div().w(px(300.)).child(Input::new(&self.other)))
            .children(dialog)
            .children(modal)
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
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
        cx.bind_keys([
            KeyBinding::new("escape", HostDismiss, Some("Host")),
            KeyBinding::new("enter", HostSubmit, Some("Host")),
        ]);
    });
    cx
}

fn open(app: &mut TestAppContext) -> Ui {
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Host {
                    pending: None,
                    then: None,
                    dialog: None,
                    want_modal: None,
                    modal: None,
                    search: cx.new(|cx| InputState::new(window, cx)),
                    other: cx.new(|cx| InputState::new(window, cx)),
                    focus_other: false,
                    answers: Vec::new(),
                    host_keys: Vec::new(),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(600.)));
    let mut ui = Ui { host, cx };
    // The page's field has focus before any dialog.
    ui.cx.update(|window, cx| {
        let search = ui.host.read(cx).search.clone();
        search.update(cx, |s, cx| s.focus(window, cx));
    });
    ui.settle();
    ui
}

fn ids(word: &str) -> Ids {
    Ids::page("page", word)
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

    fn show(&mut self, spec: Spec) {
        self.host.update(&mut self.cx, |h, cx| {
            h.pending = Some(spec);
            cx.notify();
        });
        self.settle();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// `key` goes down (or repeats: a repeat may come without its flag).
    fn down(&mut self, key: &'static str, is_held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        });
        self.settle();
    }

    fn up(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} not drawn"));
        self.cx.simulate_click(b.center(), gpui::Modifiers::none());
        self.settle();
    }

    /// The card's drawn width, px.
    fn card_width(&mut self, selector: &str) -> f32 {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} not drawn"));
        f32::from(b.size.width)
    }

    fn answers(&mut self) -> Vec<Answer> {
        self.host.read_with(&self.cx, |h, _| h.answers.clone())
    }

    fn host_keys(&mut self) -> Vec<&'static str> {
        self.host.read_with(&self.cx, |h, _| h.host_keys.clone())
    }

    fn is_open(&mut self) -> bool {
        self.host.read_with(&self.cx, |h, _| h.dialog.is_some())
    }

    /// Which of the dialog's stops (or the page's field) has focus.
    fn focus(&mut self) -> &'static str {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let h = host.read(cx);
            let is = |f: FocusHandle| f.is_focused(window);
            if is(h.search.read(cx).focus_handle(cx)) {
                return "search";
            }
            if is(h.other.read(cx).focus_handle(cx)) {
                return "other";
            }
            let Some(d) = h.dialog.as_ref() else {
                return "none";
            };
            if d.input().is_some_and(|i| is(i.read(cx).focus_handle(cx))) {
                return "field";
            }
            if !d.has_focus(window, cx) {
                return "elsewhere";
            }
            "button"
        })
    }

    /// The prompt field's selection and text.
    fn field_selection(&mut self) -> (std::ops::Range<usize>, String) {
        self.host.read_with(&self.cx, |h, cx| {
            let i = h.dialog.as_ref().and_then(|d| d.input()).expect("a prompt");
            let s = i.read(cx);
            (s.selected_range(), s.value().to_string())
        })
    }
}

// confirm() -------------------------------------------------------------

#[test]
fn confirm_escape_is_false_and_focus_goes_back() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert_eq!(ui.focus(), "search");
    ui.show(Spec::confirm("Remove the server?", ids("confirm")));
    assert!(ui.drawn("page-confirm"));
    assert!(ui.drawn("page-confirm-message"));
    assert!(ui.drawn("page-confirm-cancel"));
    assert!(ui.drawn("page-confirm-ok"));
    assert!(!ui.drawn("page-confirm-input"));
    assert_eq!(ui.focus(), "button", "OK, the default button, has focus");
    ui.keys("escape");
    assert_eq!(ui.answers(), vec![Answer::Confirm(false)]);
    assert!(!ui.is_open());
    assert!(!ui.drawn("page-confirm"));
    assert_eq!(ui.focus(), "search", "focus is back where it was");
    assert!(ui.host_keys().is_empty(), "the page's Escape didn't fire");
}

#[test]
fn confirm_enter_is_true() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![Answer::Confirm(true)]);
    assert!(!ui.is_open());
    assert_eq!(ui.focus(), "search");
    assert!(ui.host_keys().is_empty(), "the page's Enter didn't fire");
}

#[test]
fn confirm_tab_cycles_ok_cancel_and_space_presses_the_focused_one() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    // OK → Tab wraps to Cancel; Space presses Cancel.
    ui.keys("tab");
    assert_eq!(ui.focus(), "button");
    ui.keys("space");
    assert_eq!(ui.answers(), vec![Answer::Confirm(false)]);

    ui.show(Spec::confirm("Delete?", ids("confirm")));
    // OK → Tab → Cancel → Tab → OK; Space presses OK.
    ui.keys("tab tab");
    ui.keys("space");
    assert_eq!(
        ui.answers(),
        vec![Answer::Confirm(false), Answer::Confirm(true)]
    );

    ui.show(Spec::confirm("Delete?", ids("confirm")));
    // Shift-Tab from OK is Cancel too (two stops).
    ui.keys("shift-tab");
    ui.keys("space");
    assert_eq!(ui.answers().last(), Some(&Answer::Confirm(false)));
    assert_eq!(ui.focus(), "search");
}

/// Enter with Cancel focused: OK on macOS, Cancel elsewhere (GF344). On OK,
/// and in a prompt's field, it is OK everywhere.
#[test]
fn enter_on_cancel_is_ok_only_on_macos() {
    let mac = cfg!(target_os = "macos");
    let here = if mac { Platform::Mac } else { Platform::Other };
    assert_eq!(Platform::CURRENT, here);
    assert_eq!(Spec::confirm("?", ids("confirm")).platform, here);
    for (platform, on_cancel) in [(Platform::Mac, true), (Platform::Other, false)] {
        let mut app = app();
        let mut ui = open(&mut app);
        let confirm = || Spec::confirm("Delete?", ids("confirm")).platform(platform);
        let prompt = || Spec::prompt("Name", "a", ids("prompt")).platform(platform);
        ui.show(confirm());
        ui.keys("tab enter");
        ui.show(confirm());
        ui.keys("tab tab enter");
        ui.show(prompt());
        ui.keys("tab enter");
        ui.show(prompt());
        ui.keys("tab tab enter");
        // From the field itself, the Enter before it let go.
        ui.up("enter");
        ui.show(prompt());
        ui.keys("enter");
        let text = |yes: bool| Answer::Prompt(yes.then(|| "a".into()));
        assert_eq!(
            ui.answers(),
            vec![
                Answer::Confirm(on_cancel),
                Answer::Confirm(true),
                text(on_cancel),
                text(true),
                text(true),
            ],
            "{platform:?}"
        );
        assert!(ui.host_keys().is_empty());
    }
}

// A key held down (GF345) -------------------------------------------------

#[test]
fn a_key_down_since_before_the_dialog_answers_nothing_until_it_comes_up() {
    let confirm = || Spec::confirm("Delete?", ids("confirm"));
    let prompt = || Spec::prompt("Name", "a", ids("prompt"));
    let alert = || Spec::alert("Invalid name", ids("alert"));
    let cases = [
        (confirm(), "enter", Answer::Confirm(true)),
        (confirm(), "space", Answer::Confirm(true)),
        (confirm(), "escape", Answer::Confirm(false)),
        (prompt(), "enter", Answer::Prompt(Some("a".into()))),
        (prompt(), "escape", Answer::Prompt(None)),
        (alert(), "enter", Answer::Alert),
        (alert(), "space", Answer::Alert),
        (alert(), "escape", Answer::Alert),
    ];
    for (spec, key, answer) in cases {
        let mut app = app();
        let mut ui = open(&mut app);
        let what = format!("{key} on {:?}", spec.kind);
        ui.down(key, false);
        ui.show(spec);
        ui.down(key, true);
        // Escape's repeats carry no flag on macOS.
        ui.down(key, false);
        assert!(ui.is_open(), "{what}: a repeat");
        ui.up(key);
        assert!(ui.is_open(), "{what}: its release");
        assert_eq!(ui.answers(), []);
        ui.down(key, false);
        ui.up(key);
        assert_eq!(ui.answers(), [answer], "{what}: a press of its own");
        assert!(!ui.is_open());
    }
}

/// The Enter that answers a question isn't the next one's answer, even when
/// the next is the same question again.
#[test]
fn a_held_key_answers_one_dialog() {
    let again = Spec::confirm("Delete?", ids("confirm"));
    let other = Spec::confirm("Force?", ids("confirm"));
    for next in [again.clone(), other] {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.host.update(&mut ui.cx, |h, _| h.then = Some(next));
        ui.show(again.clone());
        ui.down("enter", false);
        ui.down("enter", true);
        ui.down("enter", false);
        assert_eq!(ui.answers(), [Answer::Confirm(true)]);
        assert!(ui.is_open());
        ui.up("enter");
        ui.keys("enter");
        assert_eq!(ui.answers().len(), 2);
        assert!(!ui.is_open());
    }
}

/// Another key isn't held, and a release that never reached the window
/// (let go in another one) doesn't swallow presses for good.
#[test]
fn only_the_held_key_waits() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.down("enter", false);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.keys("escape");
    assert_eq!(ui.answers(), [Answer::Confirm(false)]);

    ui.down("enter", false);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(4));
    ui.down("enter", false);
    assert_eq!(ui.answers().last(), Some(&Answer::Confirm(true)));
}

#[test]
fn a_held_escape_leaves_a_modal_open() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.down("escape", false);
    ui.host.update(&mut ui.cx, |h, cx| {
        h.want_modal = Some(ModalSpec {
            backdrop: "modal-backdrop".into(),
            card: "modal-card".into(),
            label: None,
            stops: 0,
            max_width: 400,
            priority: None,
            dismiss_on_backdrop: false,
            window_anchored: false,
        });
        cx.notify();
    });
    ui.settle();
    ui.down("escape", false);
    ui.up("escape");
    assert!(ui.drawn("modal-card"));
    ui.keys("escape");
    assert!(!ui.drawn("modal-card"));
}

#[test]
fn confirm_buttons_click() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.click("page-confirm-cancel");
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.click("page-confirm-ok");
    assert_eq!(
        ui.answers(),
        vec![Answer::Confirm(false), Answer::Confirm(true)]
    );
    assert_eq!(ui.focus(), "search");
}

// prompt() --------------------------------------------------------------

#[test]
fn prompt_default_starts_selected_and_typing_replaces_it() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt("Skill name", "my-skill", ids("prompt")));
    assert!(ui.drawn("page-prompt-input"));
    assert_eq!(ui.focus(), "field");
    assert_eq!(ui.field_selection(), (0..8, "my-skill".into()));
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.field_selection().1, "x");
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![Answer::Prompt(Some("x".into()))]);
    assert_eq!(ui.focus(), "search");
    assert!(ui.host_keys().is_empty());
}

#[test]
fn prompt_enter_returns_the_default() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt("Agent name", "my-agent", ids("prompt")));
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![Answer::Prompt(Some("my-agent".into()))]);
}

#[test]
fn prompt_escape_is_null() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt("Skill name", "my-skill", ids("prompt")));
    ui.cx.simulate_input("abc");
    ui.keys("escape");
    assert_eq!(ui.answers(), vec![Answer::Prompt(None)]);
    assert!(!ui.is_open());
    assert_eq!(ui.focus(), "search");
    assert!(ui.host_keys().is_empty());
}

#[test]
fn prompt_tab_cycles_field_cancel_ok() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt("Name", "my-skill", ids("prompt")));
    ui.cx.simulate_input("abc");
    ui.settle();
    // field → Cancel → OK → field (its text selected again).
    ui.keys("tab");
    assert_eq!(ui.focus(), "button");
    ui.keys("tab");
    assert_eq!(ui.focus(), "button");
    ui.keys("tab");
    assert_eq!(ui.focus(), "field");
    assert_eq!(ui.field_selection(), (0..3, "abc".into()));
    // Shift-Tab: field → OK; Space presses OK.
    ui.keys("shift-tab");
    ui.keys("space");
    assert_eq!(ui.answers(), vec![Answer::Prompt(Some("abc".into()))]);

    ui.show(Spec::prompt("Name", "my-skill", ids("prompt")));
    // field → Cancel; Space presses Cancel.
    ui.keys("tab space");
    assert_eq!(ui.answers().last(), Some(&Answer::Prompt(None)));
}

#[test]
fn prompt_buttons_click_and_set_text() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt("Name", "my-skill", ids("prompt")));
    let host = ui.host.clone();
    ui.cx.update(|window, cx| {
        let d = host.read(cx).dialog.as_ref().map(|d| d.input().cloned());
        let input = d.flatten().expect("a field");
        input.update(cx, |s, cx| s.set_value("typed", window, cx));
    });
    ui.click("page-prompt-ok");
    ui.show(Spec::prompt("Name", "my-skill", ids("prompt")));
    ui.click("page-prompt-cancel");
    assert_eq!(
        ui.answers(),
        vec![Answer::Prompt(Some("typed".into())), Answer::Prompt(None)]
    );
}

// alert() ---------------------------------------------------------------

#[test]
fn alert_enter_and_escape_close_it() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::alert("Invalid name", ids("alert")));
    assert!(ui.drawn("page-alert-ok"));
    assert!(!ui.drawn("page-alert-cancel"));
    assert_eq!(ui.focus(), "button");
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![Answer::Alert]);
    assert_eq!(ui.focus(), "search");

    ui.show(Spec::alert("Invalid name", ids("alert")));
    ui.keys("escape");
    assert_eq!(ui.answers(), vec![Answer::Alert, Answer::Alert]);
    assert!(!ui.is_open());
    assert_eq!(ui.focus(), "search");
    assert!(ui.host_keys().is_empty());
}

#[test]
fn alert_tab_stays_on_ok() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::alert("Invalid name", ids("alert")));
    ui.keys("tab");
    assert_eq!(ui.focus(), "button");
    ui.keys("shift-tab");
    assert_eq!(ui.focus(), "button");
    ui.keys("space");
    assert_eq!(ui.answers(), vec![Answer::Alert]);
    ui.show(Spec::alert("Again", ids("alert")));
    ui.click("page-alert-ok");
    assert_eq!(ui.answers(), vec![Answer::Alert, Answer::Alert]);
}

// Between kinds ---------------------------------------------------------

#[test]
fn a_prompts_alert_keeps_the_focus_to_go_back_to() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.host.update(&mut ui.cx, |h, _| {
        h.then = Some(Spec::alert("Invalid name", ids("alert")));
    });
    ui.show(Spec::prompt("Name", "my-skill", ids("prompt")));
    ui.keys("enter");
    assert!(ui.drawn("page-alert"));
    assert!(!ui.drawn("page-prompt"));
    assert_eq!(ui.focus(), "button", "the alert's OK took focus");
    ui.keys("escape");
    assert_eq!(
        ui.answers(),
        vec![Answer::Prompt(Some("my-skill".into())), Answer::Alert]
    );
    assert_eq!(ui.focus(), "search", "back to the field before the prompt");
}

#[test]
fn an_answer_that_moves_focus_keeps_it_there() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.host.update(&mut ui.cx, |h, _| h.focus_other = true);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![Answer::Confirm(true)]);
    assert_eq!(ui.focus(), "other", "not pulled back to the search field");
}

#[test]
fn nothing_focused_before_stays_unfocused_after() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.update(|window, cx| window.blur(cx));
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    assert_eq!(ui.focus(), "button");
    ui.keys("escape");
    let focused = ui.cx.update(|window, cx| window.focused(cx).is_some());
    assert!(!focused);
}

#[test]
fn the_looks_options_draw() {
    let mut app = app();
    let mut ui = open(&mut app);
    let look = Look {
        priority: None,
        framed_input: true,
        mono_input: true,
        form_buttons: true,
        tight_buttons: true,
        width: 380,
    };
    ui.show(Spec::prompt("Rename", "a.txt", Ids::page("files", "dialog")).look(look));
    assert!(ui.drawn("files-dialog"));
    assert!(ui.drawn("files-dialog-input"));
    assert_eq!(ui.field_selection(), (0..5, "a.txt".into()));
    ui.keys("escape");
    assert_eq!(ui.answers(), vec![Answer::Prompt(None)]);
}

/// Every page that keeps `Look::default()`'s width keeps its 420px card;
/// the shell's "Close all tabs" asks for 380 (U35a), and the width moves
/// only the card, not the keys.
#[test]
fn the_default_width_is_the_pages_420_and_a_width_option_narrows_the_card() {
    assert_eq!(PAGE_WIDTH, 420);
    assert_eq!(Look::default().width, PAGE_WIDTH);
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::confirm("Delete?", ids("confirm")));
    assert_eq!(ui.card_width("page-confirm"), 420.);
    ui.keys("escape");
    let narrow = Look {
        width: 380,
        ..Look::default()
    };
    ui.show(Spec::confirm("Close all 5 tabs?", ids("confirm")).look(narrow));
    assert_eq!(ui.card_width("page-confirm"), 380.);
    // In the middle of the 900px window either way.
    let b = ui.cx.debug_bounds("page-confirm").expect("the card");
    assert_eq!(f32::from(b.center().x), 450.);
    assert_eq!(ui.focus(), "button");
    ui.keys("enter");
    assert_eq!(
        ui.answers(),
        vec![Answer::Confirm(false), Answer::Confirm(true)]
    );
    assert_eq!(ui.focus(), "search");
}

#[test]
fn answers_read_as_the_browser_returns() {
    assert!(Answer::Alert.ok());
    assert!(Answer::Confirm(true).ok());
    assert!(!Answer::Confirm(false).ok());
    assert!(Answer::Prompt(Some(String::new())).ok());
    assert!(!Answer::Prompt(None).ok());
    assert_eq!(
        Answer::Prompt(Some("a".into())).into_text(),
        Some("a".into())
    );
    assert_eq!(Answer::Prompt(None).into_text(), None);
    assert_eq!(Answer::Confirm(true).into_text(), None);
    let i = Ids::page("skills", "prompt");
    assert_eq!(i.backdrop.as_ref(), "skills-dialog");
    assert_eq!(i.card.as_ref(), "skills-prompt");
    assert_eq!(i.message.as_ref(), "skills-prompt-message");
    assert_eq!(i.input.as_ref(), "skills-prompt-input");
    assert_eq!(i.cancel.as_ref(), "skills-prompt-cancel");
    assert_eq!(i.ok.as_ref(), "skills-prompt-ok");
}
