//! Reduced motion (U04l) in a headless GPUI window over the bundled
//! fixture: `App::reduce_motion` follows the OS's "Reduce motion" (read at
//! launch and on display-option notifications) and the user-scope
//! `prefersReducedMotion` (`useReducedMotionSetting`, read again when the
//! Settings page saves it), either one (`globals.css` :321–338). The U04c
//! motion itself honours the flag (GPUI's `with_animation`, tested in
//! `shell_chrome.rs`).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::motion::OsMotion;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::{Scope, SettingsData};
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use objc2::rc::Retained;
use objc2_app_kit::NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification;
use objc2_foundation::NSNotificationCenter;
use serde_json::{Value, json};

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, cx)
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

fn reduced(cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| cx.reduce_motion())
}

/// An OS flag the test flips, counting its reads.
struct Flag {
    value: Arc<AtomicBool>,
    center: Retained<NSNotificationCenter>,
}

impl Flag {
    fn set(&self, on: bool) {
        self.value.store(on, Ordering::SeqCst);
        // SAFETY: the private center has no object filter or payload.
        unsafe {
            self.center.postNotificationName_object(
                NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
                None,
            );
        }
    }
}

fn os_flag(on: bool) -> (Flag, Arc<AtomicUsize>, OsMotion) {
    let center = NSNotificationCenter::new();
    let flag = Arc::new(AtomicBool::new(on));
    let reads = Arc::new(AtomicUsize::new(0));
    let (f, r) = (flag.clone(), reads.clone());
    let reader = OsMotion::observe(center.clone(), move || {
        r.fetch_add(1, Ordering::SeqCst);
        f.load(Ordering::SeqCst)
    });
    (
        Flag {
            value: flag,
            center,
        },
        reads,
        reader,
    )
}

fn user_settings(user: Value) -> Arc<FixtureSettingsData> {
    Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, user),
        (Scope::Project, json!({})),
        (Scope::Local, json!({})),
    ])))
}

/// The window loses focus, then gets it back.
fn reactivate(cx: &mut VisualTestContext) {
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    settle(cx);
}

#[test]
fn nothing_set_leaves_the_motion_running() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let (_flag, reads, reader) = os_flag(false);
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(
            Some(reader),
            Some(user_settings(json!({ "prefersReducedMotion": false }))),
            ".".into(),
            cx,
        )
    });
    settle(cx);
    assert_eq!(reads.load(Ordering::SeqCst), 1, "read at launch");
    assert_eq!(
        cx.read(|cx| shell.read(cx).reduced_motion_inputs()),
        (false, false)
    );
    assert!(!reduced(cx));
}

#[test]
fn display_changes_update_motion_live_without_activation() {
    // `@media (prefers-reduced-motion: reduce)` (globals.css :327).
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let (flag, reads, reader) = os_flag(true);
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(Some(reader), None, ".".into(), cx)
    });
    settle(cx);
    assert!(reduced(cx));
    assert_eq!(
        cx.read(|cx| shell.read(cx).reduced_motion_inputs()),
        (true, false)
    );
    reactivate(cx);
    assert_eq!(reads.load(Ordering::SeqCst), 1, "no activation poll");
    flag.set(false);
    settle(cx);
    assert!(!reduced(cx));
    flag.set(true);
    flag.set(false);
    flag.set(true);
    settle(cx);
    assert!(reduced(cx));
    assert_eq!(reads.load(Ordering::SeqCst), 3, "one read per burst");

    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(None, None, ".".into(), cx)
    });
    settle(cx);
    flag.set(true);
    settle(cx);
    assert!(!reduced(cx));
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    assert_eq!(Arc::strong_count(&reads), 1, "released the reader");
}

#[test]
fn the_setting_forces_reduced_motion_without_the_os() {
    // `useReducedMotionSetting`: only `prefersReducedMotion === true`.
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let (_flag, _reads, reader) = os_flag(false);
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(
            Some(reader),
            Some(user_settings(json!({ "prefersReducedMotion": true }))),
            ".".into(),
            cx,
        )
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).reduced_motion_inputs()),
        (false, true)
    );
    assert!(reduced(cx));
}

#[test]
fn a_stray_value_doesnt_force_it() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(
            None,
            Some(user_settings(json!({ "prefersReducedMotion": "true" }))),
            ".".into(),
            cx,
        )
    });
    settle(cx);
    assert!(!reduced(cx));
}

#[test]
fn a_change_on_disk_lands_on_the_next_activation() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let data = user_settings(json!({}));
    let dyn_data: Arc<dyn SettingsData> = data.clone();
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(None, Some(dyn_data), ".".into(), cx)
    });
    settle(cx);
    assert!(!reduced(cx));
    // Another editor writes the file.
    let _ = futures::executor::block_on(data.save(
        Scope::User,
        ".",
        json!({ "prefersReducedMotion": true }),
    ));
    settle(cx);
    assert!(!reduced(cx), "nothing re-reads it yet");
    reactivate(cx);
    assert!(reduced(cx));
}

#[test]
fn the_settings_page_turns_it_on_and_off() {
    // Settings → Display's `prefersReducedMotion` (page.tsx :1429), saved
    // through the page.
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let data = user_settings(json!({ "model": "opus" }));
    shell.update(cx, |s, cx| {
        s.set_settings_data(data.clone(), ".".into(), cx);
        s.set_reduced_motion_sources(None, Some(data.clone()), ".".into(), cx);
    });
    settle(cx);
    assert!(!reduced(cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    settle(cx);
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().expect("the page"));
    screen.update(cx, |p, cx| {
        p.save_setting(Scope::User, "prefersReducedMotion", json!(true), cx)
    });
    settle(cx);
    assert!(reduced(cx));
    screen.update(cx, |p, cx| {
        p.save_setting(Scope::User, "prefersReducedMotion", json!(false), cx)
    });
    settle(cx);
    assert!(!reduced(cx));
}

#[test]
fn the_pages_stale_copy_doesnt_undo_a_fresher_read() {
    // The page loaded `false`; another editor turned it on and the window
    // came back: a later change on the page that isn't this setting
    // leaves it on.
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let data = user_settings(json!({ "prefersReducedMotion": false }));
    shell.update(cx, |s, cx| {
        s.set_settings_data(data.clone(), ".".into(), cx);
        s.set_reduced_motion_sources(None, Some(data.clone()), ".".into(), cx);
    });
    settle(cx);
    assert!(!reduced(cx));
    let _ = futures::executor::block_on(data.save(
        Scope::User,
        ".",
        json!({ "prefersReducedMotion": true }),
    ));
    reactivate(cx);
    assert!(reduced(cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    settle(cx);
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().expect("the page"));
    screen.update(cx, |_, cx| cx.notify());
    settle(cx);
    assert!(reduced(cx));
}

#[test]
fn a_null_file_changes_nothing() {
    // `data.settings.prefersReducedMotion` throws on a `null` file: the
    // `.catch` leaves the attribute as it was.
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let data = user_settings(json!({ "prefersReducedMotion": true }));
    let dyn_data: Arc<dyn SettingsData> = data.clone();
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(None, Some(dyn_data), ".".into(), cx)
    });
    settle(cx);
    assert!(reduced(cx));
    let _ = futures::executor::block_on(data.save(Scope::User, ".", Value::Null));
    reactivate(cx);
    assert!(reduced(cx), "still on");
}

#[test]
fn either_one_is_enough() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let data = user_settings(json!({ "prefersReducedMotion": true }));
    let (flag, _reads, reader) = os_flag(true);
    shell.update(cx, |s, cx| {
        s.set_settings_data(data.clone(), ".".into(), cx);
        s.set_reduced_motion_sources(Some(reader), Some(data.clone()), ".".into(), cx);
    });
    settle(cx);
    assert!(reduced(cx));
    // The OS lets go: the setting still forces it.
    flag.set(false);
    settle(cx);
    assert!(reduced(cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    settle(cx);
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().expect("the page"));
    screen.update(cx, |p, cx| {
        p.save_setting(Scope::User, "prefersReducedMotion", json!(false), cx)
    });
    settle(cx);
    assert!(!reduced(cx));
}
