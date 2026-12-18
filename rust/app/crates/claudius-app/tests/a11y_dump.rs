//! Headless window checks for `CLAUDIUS_A11Y_DUMP` (U22n).
//!
//! GPUI's headless `TestAppContext` window never activates an accessibility
//! client (`window.is_a11y_active()` is `false`, `window.debug_a11y_tree_json()`
//! is `None`), so rendering `Shell` with a dump path configured must be a safe
//! no-op that leaves the target path untouched.

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use claudius_app::a11y_dump::{A11yDumper, DumpOutcome, dump_window};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

fn unique_target(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "claudius-a11y-dump-headless-{label}-{}-{n}",
            std::process::id()
        ))
        .join("tree.json")
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

#[test]
fn headless_window_with_inactive_a11y_does_not_write_dump() {
    let app = app();
    let target = unique_target("inactive");
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());

    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut shell =
                        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx);
                    shell.set_a11y_dump_path(Some(target.clone()));
                    shell
                })
            })
        })
        .unwrap();

    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1280.), px(820.)));
    cx.run_until_parked();

    // Trigger an explicit re-render of Shell to exercise `a11y_dump::sync`.
    cx.update(|_, cx| {
        shell.update(cx, |_, cx| cx.notify());
    });
    cx.run_until_parked();

    // Verify `dump_window` directly on the headless window as well.
    cx.update(|window, _| {
        assert!(!window.is_a11y_active());
        assert_eq!(window.debug_a11y_tree_json(), None);

        let mut enabled = A11yDumper::new(Some(target.clone()));
        assert_eq!(dump_window(&mut enabled, window), None);

        let mut disabled = A11yDumper::disabled();
        assert_eq!(
            dump_window(&mut disabled, window),
            Some(DumpOutcome::Disabled)
        );
    });

    assert!(
        !target.exists(),
        "dump file must not be created when no accessibility client is active"
    );
}
