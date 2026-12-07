//! macOS file-permission priming in the shell (U18f), over a temp HOME and
//! a temp data dir (never the real ones: a scan of the real home raises the
//! real macOS prompts): the first launch marks the priming seen and opens
//! the modal once; "Allow & set up" reads each folder under the temp home
//! and writes the marker with the result; a later launch stays quiet; and
//! Settings → "Open permissions setup" opens it again. The shell's headless
//! window (`TestAppContext`, CoreText). macOS.

#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_core::tcc_protected::CATEGORY_DIRS;
use claudius_file_permissions::priming::{marker_path, run_scan};
use claudius_file_permissions::{DiskPriming, FilePermissionsModal, Phase, Priming};
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Ui {
    shell: Entity<Shell>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// A temp home: every protected folder but Downloads.
fn temp_home(root: &Path) -> PathBuf {
    let home = root.join("home");
    for c in CATEGORY_DIRS.iter().filter(|c| **c != "Downloads") {
        std::fs::create_dir_all(home.join(c)).unwrap();
    }
    std::fs::write(home.join("Desktop/todo.txt"), "x").unwrap();
    home
}

/// A launch: the shell, the Settings page and the priming over `priming`.
fn launch(app: &mut TestAppContext, priming: Arc<dyn Priming>) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(
                Arc::new(FixtureSettingsData::demo()),
                "/launch/dir".into(),
                cx,
            );
            s.set_file_permissions(priming, cx);
        })
    });
    let mut ui = Ui { shell, cx };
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

    fn modal(&mut self) -> Option<Entity<FilePermissionsModal>> {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).file_permissions_modal())
    }

    fn phase(&mut self) -> Option<Phase> {
        let m = self.modal()?;
        Some(self.cx.update(|_, cx| m.read(cx).model().phase()))
    }

    /// Settings, filtered to its "File permissions (macOS)" card.
    fn settings_card(&mut self) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
        self.settle();
        let screen = self
            .cx
            .update(|_, cx| shell.read(cx).settings_screen().cloned())
            .expect("the settings screen");
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.set_query("tcc", window, cx)));
        self.settle();
    }
}

fn marker(data: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(marker_path(data)).unwrap()).unwrap()
}

#[test]
fn the_first_launch_shows_the_modal_once_and_allow_scans_the_temp_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = temp_home(tmp.path());
    let data = tmp.path().join("data");
    let mut app = app();
    let mut ui = launch(&mut app, Arc::new(DiskPriming::new(&home, &data, "darwin")));

    // The gate: marked seen as it opens (no scan yet).
    assert_eq!(ui.phase(), Some(Phase::Intro));
    assert!(ui.drawn("file-permissions"));
    assert!(ui.drawn("file-permissions-allow"));
    let seen = marker(&data);
    assert_eq!(seen["completed"], json!(true));
    assert!(seen["ts"].is_i64());
    assert_eq!(seen.get("lastResult"), None);

    // Allow & set up: each folder under the temp home, once.
    ui.click("file-permissions-allow");
    assert_eq!(ui.phase(), Some(Phase::Done));
    for sel in [
        "file-permissions-results",
        "file-permissions-row-Desktop",
        "file-permissions-row-Downloads",
        "file-permissions-row-Pictures",
        "file-permissions-hint",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    let done = marker(&data);
    let expected = run_scan(&home, "darwin");
    assert_eq!(done["lastResult"], serde_json::to_value(&expected).unwrap());
    let downloads = &done["lastResult"][2];
    assert_eq!(downloads["category"], json!("Downloads"));
    assert_eq!(downloads["ok"], json!(false));
    assert_eq!(
        downloads["error"],
        json!(format!(
            "ENOENT: no such file or directory, scandir '{}'",
            home.join("Downloads").display()
        ))
    );
    assert!(!home.join("Downloads").exists(), "the scan only reads");

    // Done closes it.
    ui.click("file-permissions-done");
    assert!(ui.modal().is_none());
    assert!(!ui.drawn("file-permissions"));
    drop(ui);

    // The next launch stays quiet.
    let mut app = self::app();
    let mut ui = launch(&mut app, Arc::new(DiskPriming::new(&home, &data, "darwin")));
    assert!(ui.modal().is_none());
    assert!(!ui.drawn("file-permissions"));
    assert_eq!(marker(&data), done, "untouched");
}

#[test]
fn not_now_is_final_and_settings_reopens_it() {
    let tmp = tempfile::tempdir().unwrap();
    let home = temp_home(tmp.path());
    let data = tmp.path().join("data");
    let mut app = app();
    let mut ui = launch(&mut app, Arc::new(DiskPriming::new(&home, &data, "darwin")));
    assert!(ui.drawn("file-permissions-not-now"));
    ui.click("file-permissions-not-now");
    assert!(ui.modal().is_none());
    let seen = marker(&data);
    assert_eq!(seen["completed"], json!(true), "any dismissal is final");
    assert_eq!(seen.get("lastResult"), None);

    // Settings → "Open permissions setup": a fresh modal at its intro.
    ui.settings_card();
    assert!(ui.drawn("file-permissions-open"));
    ui.click("file-permissions-open");
    assert_eq!(ui.phase(), Some(Phase::Intro));
    assert!(ui.drawn("file-permissions"));
    // A second click (it's behind the modal) doesn't stack another.
    let shell = ui.shell.clone();
    let first = ui.modal().unwrap();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.open_file_permissions(cx)));
    ui.settle();
    assert_eq!(ui.modal().unwrap(), first);

    // Escape closes it (the modal has the focus) and leaves the marker.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.modal().is_none());
    assert_eq!(marker(&data), seen);

    // Re-test from Settings: the scan runs and the marker keeps its result.
    ui.click("file-permissions-open");
    ui.click("file-permissions-allow");
    assert_eq!(ui.phase(), Some(Phase::Done));
    assert_eq!(
        marker(&data)["lastResult"],
        serde_json::to_value(run_scan(&home, "darwin")).unwrap()
    );
}

#[test]
fn off_macos_nothing_shows_or_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let home = temp_home(tmp.path());
    let data = tmp.path().join("data");
    let mut app = app();
    let mut ui = launch(&mut app, Arc::new(DiskPriming::new(&home, &data, "linux")));
    assert!(ui.modal().is_none());
    assert!(!data.exists());
    // Settings still opens it; the scan is empty there.
    ui.settings_card();
    ui.click("file-permissions-open");
    ui.click("file-permissions-allow");
    assert!(ui.drawn("file-permissions-empty"));
    assert_eq!(marker(&data)["lastResult"], json!([]));
}

#[test]
fn a_done_marker_from_before_keeps_the_gate_quiet() {
    let tmp = tempfile::tempdir().unwrap();
    let home = temp_home(tmp.path());
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(marker_path(&data), r#"{"completed":true,"ts":1}"#).unwrap();
    let mut app = app();
    let mut ui = launch(&mut app, Arc::new(DiskPriming::new(&home, &data, "darwin")));
    assert!(ui.modal().is_none());
    assert_eq!(
        std::fs::read_to_string(marker_path(&data)).unwrap(),
        r#"{"completed":true,"ts":1}"#
    );
}
