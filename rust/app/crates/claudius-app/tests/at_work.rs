//! What Claude runs when the app goes (GF854): the last window's close and
//! Quit in the Dock ask, and a quit nobody answered for is told at the next
//! start. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_app::at_work::{self, CUT_OFF_KEY, dock_quit};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::main_window;
use claudius_app::menu_bar::{self, CloseWindow, Quit};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

type Work = Arc<Mutex<Vec<String>>>;

fn app() -> (TestAppContext, Work) {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    let work = Work::default();
    let running = work.clone();
    cx.update(|cx| {
        claudius_app::init(ThemeName::Dark, cx);
        at_work::watch(Arc::new(move || running.lock().unwrap().clone()), cx);
    });
    (cx, work)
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

fn open(app: &mut TestAppContext, store: LocalStore) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
}

fn message(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()))
}

#[test]
fn closing_the_last_window_asks_while_claude_is_at_work() {
    let (mut app, work) = app();
    let (shell, cx) = open(&mut app, LocalStore::in_memory());
    cx.cx
        .update(|cx| main_window::keep(&shell, |_, _| {}, |_| {}, cx));
    *work.lock().unwrap() = vec!["Port the parser".into()];
    assert!(!cx.simulate_close(), "it waits for the answer");
    settle(cx);
    assert_eq!(
        message(&shell, cx).as_deref(),
        Some(
            "Claude is still at work in \u{201c}Port the parser\u{201d}. Quitting stops it. Quit anyway?"
        )
    );
    click(cx, "confirm-no");
    settle(cx);
    assert_eq!(message(&shell, cx), None);
    cx.dispatch_action(CloseWindow);
    settle(cx);
    click(cx, "confirm-yes");
    assert!(cx.cx.update(|cx| cx.windows().is_empty()));
}

#[test]
fn nothing_is_asked_at_rest_or_after_the_second_quit_press() {
    let (mut app, work) = app();
    let (shell, cx) = open(&mut app, LocalStore::in_memory());
    *work.lock().unwrap() = vec!["A".into()];
    for _ in 0..2 {
        cx.dispatch_action(Quit);
    }
    settle(cx);
    assert_eq!(cx.cx.update(|cx| menu_bar::quit_requests(cx)), 1);
    work.lock().unwrap().clear();
    cx.cx
        .update(|cx| main_window::keep(&shell, |_, _| {}, |_| {}, cx));
    cx.dispatch_action(CloseWindow);
    assert!(cx.cx.update(|cx| cx.windows().is_empty()));
}

/// A logout or a signal: nobody is asked.
#[test]
fn the_next_start_tells_what_was_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("store.json");
    {
        let (mut app, work) = app();
        app.update(|cx| claudius_app::quit::on_quit(|| {}, || {}, (), cx));
        let (_shell, _) = open(&mut app, LocalStore::open(&file));
        *work.lock().unwrap() = (1..=7).map(|n| format!("Chat {n}")).collect();
        app.quit();
    }
    let (mut app, _) = app();
    let (shell, cx) = open(&mut app, LocalStore::open(&file));
    shell.update(cx, |s, cx| s.tell_cut_off(cx));
    settle(cx);
    let said = message(&shell, cx).expect("the note");
    assert!(
        said.contains("7 chats: \u{201c}Chat 1\u{201d}") && said.contains(" and 2 more."),
        "{said}"
    );
    assert!(cx.debug_bounds("confirm-no").is_none(), "nothing to choose");
    click(cx, "confirm-yes");
    settle(cx);
    // Once.
    assert_eq!(LocalStore::open(&file).get(CUT_OFF_KEY), None);
}

/// After a yes there is nothing to tell.
#[test]
fn an_answered_quit_leaves_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("store.json");
    let (mut app, work) = app();
    app.update(|cx| claudius_app::quit::on_quit(|| {}, || {}, (), cx));
    let (_shell, cx) = open(&mut app, LocalStore::open(&file));
    *work.lock().unwrap() = vec!["A".into()];
    for _ in 0..2 {
        cx.dispatch_action(Quit);
    }
    settle(cx);
    app.quit();
    assert_eq!(LocalStore::open(&file).get(CUT_OFF_KEY), None);
}

#[test]
fn only_the_users_own_quit_waits() {
    use dock_quit::{Told, waits};
    assert!(waits(Some(Told::QUIT), true));
    assert!(!waits(Some(Told::QUIT), false), "nothing runs");
    let logout = Told {
        reason: true,
        ..Told::QUIT
    };
    assert!(!waits(Some(logout), true), "a logout isn't held up");
    assert!(!waits(None, true), "the app's own quit");
}

/// The delegate's new method: without an Apple event it lets the app go.
#[test]
fn the_delegate_answers_a_quit() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ClassBuilder, NSObject};
    use objc2::{ClassType as _, msg_send};
    let class = ClassBuilder::new(c"AtWorkDelegate", NSObject::class())
        .expect("a new class")
        .register();
    assert!(dock_quit::watch_class(class));
    assert!(!dock_quit::watch_class(class), "once");
    // SAFETY: `NSObject`'s `new`, and the selector's signature.
    let answer: usize = unsafe {
        let delegate: Retained<AnyObject> = msg_send![class, new];
        let app: *mut AnyObject = std::ptr::null_mut();
        msg_send![&*delegate, applicationShouldTerminate: app]
    };
    assert_eq!(answer, 1, "NSTerminateNow");
}
