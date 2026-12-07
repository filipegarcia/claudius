//! The modal on screen (`TestAppContext`, CoreText) over the in-memory
//! priming: the intro, the scan (spinner, "Not now" disabled), the results
//! (a refused folder's note, an empty scan), the desktop-only note without
//! the bridge, and every way it closes. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_file_permissions::fixture::FixturePriming;
use claudius_file_permissions::modal::{self, Phase};
use claudius_file_permissions::priming::Priming;
use claudius_file_permissions::view::{FilePermissionsModal, ModalEvent};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, Modifiers, Subscription, TestAppContext, TestDispatcher, VisualTestContext, point, px,
    size,
};
use gpui_apple::AppleTextSystem;

struct Ui<'a> {
    modal: Entity<FilePermissionsModal>,
    events: Rc<RefCell<Vec<ModalEvent>>>,
    _sub: Subscription,
    cx: &'a mut VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, priming: Option<Arc<dyn Priming>>, theme: ThemeName) -> Ui<'_> {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
        claudius_overlays::bind(cx);
    });
    let (modal, cx) = app.add_window_view(move |window, cx| {
        let m = FilePermissionsModal::new(priming, theme, cx);
        window.focus(&m.focus_handle(), cx);
        m
    });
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

impl Ui<'_> {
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

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn phase(&mut self) -> Phase {
        let m = self.modal.clone();
        self.cx.update(|_, cx| m.read(cx).model().phase())
    }

    fn closes(&self) -> usize {
        self.events.borrow().len()
    }
}

#[test]
fn the_intro_has_the_frame_the_copy_and_the_choice() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Dark);
    let panel = ui.cx.debug_bounds("file-permissions").expect("the panel");
    assert_eq!(panel.size.width, px(modal::WIDTH), "width={{520}}");
    for sel in [
        "file-permissions-title",
        "file-permissions-subtitle",
        "file-permissions-close",
        "file-permissions-intro",
        "file-permissions-not-now",
        "file-permissions-allow",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    for sel in [
        "file-permissions-results",
        "file-permissions-hint",
        "file-permissions-bridge-note",
        "file-permissions-done",
        "file-permissions-spinner",
    ] {
        assert!(!ui.drawn(sel), "{sel}");
    }
    assert_eq!(ui.phase(), Phase::Intro);
    assert_eq!(f.scans(), 0, "nothing is touched until Allow");
}

#[test]
fn allow_scans_and_lists_each_folder() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Light);
    ui.click("file-permissions-allow");
    assert_eq!(f.scans(), 1);
    assert_eq!(ui.phase(), Phase::Done);
    for sel in [
        "file-permissions-results",
        "file-permissions-row-Desktop",
        "file-permissions-row-Documents",
        "file-permissions-row-Downloads",
        "file-permissions-row-Movies",
        "file-permissions-row-Music",
        "file-permissions-row-Pictures",
        "file-permissions-hint",
        "file-permissions-done",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    for sel in [
        "file-permissions-not-now",
        "file-permissions-allow",
        "file-permissions-empty",
    ] {
        assert!(!ui.drawn(sel), "{sel}");
    }
    // The rows keep CATEGORY_DIRS' order.
    let tops: Vec<f32> = [
        "Desktop",
        "Documents",
        "Downloads",
        "Movies",
        "Music",
        "Pictures",
    ]
    .iter()
    .map(|c| {
        let sel: &'static str = Box::leak(format!("file-permissions-row-{c}").into_boxed_str());
        f32::from(ui.cx.debug_bounds(sel).unwrap().top())
    })
    .collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
    // Done closes.
    assert_eq!(ui.closes(), 0);
    ui.click("file-permissions-done");
    assert_eq!(ui.closes(), 1);
}

#[test]
fn while_scanning_allow_spins_and_not_now_is_disabled() {
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Dark);
    ui.click("file-permissions-allow");
    assert_eq!(ui.phase(), Phase::Scanning);
    assert!(ui.drawn("file-permissions-spinner"));
    ui.click("file-permissions-allow");
    assert_eq!(f.scans(), 1, "disabled while scanning");
    ui.click("file-permissions-not-now");
    assert_eq!(ui.closes(), 0, "Not now is disabled while scanning");
    // The frame's X still closes (Overlay's close button isn't disabled).
    ui.click("file-permissions-close");
    assert_eq!(ui.closes(), 1);
}

#[test]
fn allow_scans_once_whoever_calls_it() {
    let mut app = app();
    let f = FixturePriming::first_run();
    f.hold_scans();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Dark);
    let m = ui.modal.clone();
    for _ in 0..2 {
        ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
        ui.settle();
    }
    assert_eq!(f.scans(), 1, "not again while scanning");
    // Once done, there is nothing to allow.
    let g = FixturePriming::first_run();
    let mut app = self::app();
    let mut ui = open(&mut app, Some(g.clone()), ThemeName::Dark);
    let m = ui.modal.clone();
    for _ in 0..2 {
        ui.cx.update(|_, cx| m.update(cx, |m, cx| m.allow(cx)));
        ui.settle();
    }
    assert_eq!(ui.phase(), Phase::Done);
    assert_eq!(g.scans(), 1, "not again once done");
}

#[test]
fn an_empty_scan_says_this_isnt_macos() {
    let mut app = app();
    let f = FixturePriming::linux();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Dark);
    ui.click("file-permissions-allow");
    assert_eq!(f.scans(), 1);
    assert!(ui.drawn("file-permissions-results"));
    assert!(ui.drawn("file-permissions-empty"));
    assert!(ui.drawn("file-permissions-hint"));
    assert!(!ui.drawn("file-permissions-row-Desktop"));
}

#[test]
fn without_the_bridge_it_only_explains() {
    let mut app = app();
    let mut ui = open(&mut app, None, ThemeName::Dark);
    assert!(ui.drawn("file-permissions-bridge-note"));
    ui.click("file-permissions-allow");
    assert_eq!(ui.phase(), Phase::Intro, "Allow is disabled");
    assert!(!ui.drawn("file-permissions-spinner"));
    ui.click("file-permissions-not-now");
    assert_eq!(ui.closes(), 1);
}

#[test]
fn not_now_escape_the_x_and_the_backdrop_close() {
    let mut app = app();
    let f = FixturePriming::first_run();
    let mut ui = open(&mut app, Some(f.clone()), ThemeName::Dark);
    ui.click("file-permissions-not-now");
    assert_eq!(ui.closes(), 1);
    ui.click("file-permissions-close");
    assert_eq!(ui.closes(), 2);
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.closes(), 3);
    // A click on the dimmed layer, outside the panel.
    ui.cx
        .simulate_click(point(px(10.), px(790.)), Modifiers::none());
    ui.settle();
    assert_eq!(ui.closes(), 4);
    // A click inside the panel doesn't.
    let panel = ui.cx.debug_bounds("file-permissions-intro").unwrap();
    ui.cx.simulate_click(panel.center(), Modifiers::none());
    ui.settle();
    assert_eq!(ui.closes(), 4);
    assert_eq!(f.scans(), 0, "closing never scans");
}

#[test]
fn the_theme_follows_the_host() {
    let mut app = app();
    let mut ui = open(&mut app, None, ThemeName::Dark);
    let m = ui.modal.clone();
    ui.cx
        .update(|_, cx| m.update(cx, |m, cx| m.set_theme(ThemeName::Light, cx)));
    ui.settle();
    assert!(ui.drawn("file-permissions"));
}
