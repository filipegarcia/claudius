//! The modal's keyboard and VoiceOver access (U22j) through claudius-a11y's
//! probe and the keyboard: the frame is a modal Dialog named by its title
//! (U22h4), "Not now", "Allow & set up" and "Done" are named Buttons
//! (FilePermissionsModal.tsx:142-164), Tab walks the X and the two buttons
//! in the DOM's order and stays inside, Enter and Space press the focused
//! one, and a `disabled` button leaves the Tab order. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_file_permissions::fixture::FixturePriming;
use claudius_file_permissions::modal::Phase;
use claudius_file_permissions::priming::Priming;
use claudius_file_permissions::view::{FilePermissionsModal, ModalEvent};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Subscription, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    modal: Entity<FilePermissionsModal>,
    events: Rc<RefCell<Vec<ModalEvent>>>,
    _sub: Subscription,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The modal in a gpui-kit window (its Root binds Tab, as the app's), with
/// the focus on the modal as the host puts it.
fn open(app: &mut TestAppContext, priming: Option<Arc<dyn Priming>>) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    probe::enable();
    let (handle, modal) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let m = FilePermissionsModal::new(priming, ThemeName::Dark, cx);
                    window.focus(&m.focus_handle(), cx);
                    m
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1000.), px(800.)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let sub = cx.update(|_, cx| {
        cx.subscribe(&modal, move |_, e: &ModalEvent, _| {
            sink.borrow_mut().push(*e)
        })
    });
    let mut ui = Ui {
        modal,
        events,
        _sub: sub,
        cx,
    };
    ui.settle();
    ui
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

    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn node(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} has no node"))
    }

    fn phase(&mut self) -> Phase {
        let m = self.modal.clone();
        self.cx.update(|_, cx| m.read(cx).model().phase())
    }

    fn closes(&self) -> usize {
        self.events.borrow().len()
    }

    /// An enabled button: named, a tab stop with a click.
    fn button(&mut self, id: &str, name: &str) {
        let n = self.node(id);
        assert_eq!(n.role(), Some(Role::Button), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.focusable() && n.clickable(), "{id}");
        assert!(!n.disabled(), "{id}");
    }

    /// A `disabled` button: named, marked, and neither focusable nor
    /// clickable.
    fn disabled(&mut self, id: &str, name: &str) {
        let n = self.node(id);
        assert_eq!(n.role(), Some(Role::Button), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.disabled(), "{id}");
        assert!(!n.focusable() && !n.clickable(), "{id}");
    }
}

// Overlay.tsx's frame over FilePermissionsModal.tsx:45-50 (U22h4).
#[test]
fn the_frame_is_a_modal_dialog_named_by_its_title() {
    let mut app = app();
    let mut ui = open(&mut app, Some(FixturePriming::first_run()));
    let frame = ui.node("file-permissions");
    assert_eq!(frame.role(), Some(Role::Dialog));
    assert_eq!(frame.name(), Some("File access for Claude Code"));
    assert!(frame.modal());
    ui.button("file-permissions-close", "Close");
}

// FilePermissionsModal.tsx:142-164.
#[test]
fn the_choices_are_named_buttons_and_done_replaces_them() {
    let mut app = app();
    let mut ui = open(&mut app, Some(FixturePriming::first_run()));
    ui.button("file-permissions-not-now", "Not now");
    ui.button("file-permissions-allow", "Allow & set up");
    let m = ui.modal.clone();
    ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
    ui.settle();
    assert_eq!(ui.phase(), Phase::Done);
    ui.button("file-permissions-done", "Done");
}

// The DOM order: the frame's X, "Not now", "Allow & set up".
#[test]
fn tab_walks_the_x_and_the_two_choices_and_stays_inside() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()));
    // 1: the X.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.closes(), 1);
    assert_eq!(f.scans(), 0);
    // 2: "Not now".
    ui.tab(1);
    ui.press("space");
    assert_eq!(ui.closes(), 2);
    assert_eq!(f.scans(), 0);
    // 3: "Allow & set up".
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.closes(), 2, "Allow doesn't close");
    assert_eq!(f.scans(), 1);
    assert_eq!(ui.phase(), Phase::Done);
}

#[test]
fn tab_wraps_from_allow_to_the_x() {
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()));
    // The X, "Not now", "Allow & set up", and round to the X again.
    ui.tab(4);
    ui.press("enter");
    assert_eq!(ui.closes(), 1, "the fourth Tab is the X again");
    assert_eq!(f.scans(), 0);
}

// FilePermissionsModal.tsx:152, :159: `disabled={phase === "scanning"}`.
#[test]
fn while_scanning_both_choices_are_disabled_and_tab_only_finds_the_x() {
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()));
    let m = ui.modal.clone();
    ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
    ui.settle();
    assert_eq!(ui.phase(), Phase::Scanning);
    ui.disabled("file-permissions-not-now", "Not now");
    ui.disabled("file-permissions-allow", "Allow & set up");
    // Every Tab lands on the X.
    for n in 1..=3 {
        ui.tab(1);
        ui.press("enter");
        assert_eq!(ui.closes(), n);
    }
    assert_eq!(f.scans(), 1);
}

/// "Not now" is `disabled={phase === "scanning"}` (FilePermissionsModal.tsx
/// :152): out of the Tab order while the scan runs (T07b2d6a). A focus on
/// it when the scan starts keeps its place, where Chromium blurs it and
/// Tab goes on after it: past the disabled Allow, round to the X.
#[test]
fn a_disabled_not_now_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()));
    let focused = |ui: &mut Ui| ui.cx.update(|window, cx| window.focused(cx));
    // The X, "Not now", "Allow & set up".
    ui.tab(3);
    let allow = focused(&mut ui).expect("Allow has the focus");
    ui.cx.update(|window, cx| window.focus_prev(cx));
    ui.settle();
    let not_now = focused(&mut ui).expect("Not now has the focus");
    assert_ne!(allow, not_now);

    let m = ui.modal.clone();
    ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
    ui.settle();
    assert_eq!(ui.phase(), Phase::Scanning);
    ui.disabled("file-permissions-not-now", "Not now");
    assert_eq!(focused(&mut ui), Some(not_now.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.closes(), 0, "nothing to press");
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.closes(), 1, "Tab went on, past Allow, to the X");
    // Shift-Tab from the X wraps past both choices: back to the X.
    ui.cx.update(|window, cx| window.focus_prev(cx));
    ui.settle();
    let back = focused(&mut ui);
    assert!(back != Some(not_now) && back != Some(allow));
    assert_eq!(f.scans(), 1);
}

// FilePermissionsModal.tsx:159: `disabled={!bridge …}`.
#[test]
fn without_the_bridge_allow_is_disabled_and_tab_skips_it() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    ui.button("file-permissions-not-now", "Not now");
    ui.disabled("file-permissions-allow", "Allow & set up");
    // The X, "Not now", and round to the X: three closes, no scan.
    for n in 1..=3 {
        ui.tab(1);
        ui.press("enter");
        assert_eq!(ui.closes(), n);
    }
    assert_eq!(ui.phase(), Phase::Intro);
}

// FilePermissionsModal.tsx:142-147.
#[test]
fn done_is_reached_by_tab_and_closes() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()));
    let m = ui.modal.clone();
    ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
    ui.settle();
    // The X, then Done.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.closes(), 1);
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.closes(), 2, "the X again");
}

// Overlay.tsx's Escape is the window's: it closes whatever has the focus,
// also once the pressed button has gone `disabled` under it.
#[test]
fn escape_still_closes_once_the_pressed_allow_is_disabled() {
    // Pressed from the keyboard.
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()));
    ui.tab(3);
    ui.press("enter");
    assert_eq!(ui.phase(), Phase::Scanning);
    ui.disabled("file-permissions-allow", "Allow & set up");
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.closes(), 1, "after Enter on Allow");

    // Pressed with the mouse.
    let mut app = self::app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()));
    let b = ui.cx.debug_bounds("file-permissions-allow").unwrap();
    ui.cx.simulate_click(b.center(), gpui::Modifiers::none());
    ui.settle();
    assert_eq!(ui.phase(), Phase::Scanning);
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.closes(), 1, "after a click on Allow");
    // And Tab still finds the X.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.closes(), 2);
}

/// The modal has no text field in any phase (FilePermissionsModal.tsx):
/// nothing for U22k4a to name, and no multi-line field to trap Tab.
#[test]
fn the_modal_draws_no_text_field() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    assert!(ui.cx.update(|window, _| probe::fields(window)).is_empty());
    let mut app = self::app();
    let mut ui = open(&mut app, Some(FixturePriming::first_run()));
    assert!(ui.cx.update(|window, _| probe::fields(window)).is_empty());
}

// ---- U22k2d1: the frame's body follows Tab's focus ---------------------------

/// The modal's choices sit in the shared frame's scrolling body
/// (Overlay.tsx's `overflow-y-auto`, marked by `claudius-overlays`, U22k2a;
/// the modal has no scroll area of its own). In a window whose `max-h`
/// leaves "Allow & set up" below the body's fold, the third Tab brings it
/// into view by its end, and Enter presses it.
#[test]
fn tab_scrolls_the_focused_choice_into_the_frame_s_body() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()));
    ui.cx.simulate_resize(size(px(1000.), px(240.)));
    ui.settle();
    let bounds = |ui: &mut Ui, s: &'static str| {
        ui.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{s} isn't on screen"))
    };
    let body = bounds(&mut ui, "file-permissions-body");
    assert!(
        bounds(&mut ui, "file-permissions-allow").top() > body.bottom(),
        "below the fold"
    );
    // The X and "Not now" without a release (nothing is scrolled), then
    // Tab pressed and released.
    ui.tab(2);
    assert!(bounds(&mut ui, "file-permissions-allow").top() > body.bottom());
    ui.press("tab");
    assert_eq!(
        bounds(&mut ui, "file-permissions-allow").bottom(),
        bounds(&mut ui, "file-permissions-body").bottom()
    );
    ui.press("enter");
    assert_eq!(f.scans(), 1, "the button Tab focused");
    assert_eq!(ui.closes(), 0);
}
