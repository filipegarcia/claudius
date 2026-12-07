//! The Settings page's header and "Other" (U29a, U29b) in the shell, over
//! the engine in this process (a temporary HOME and config dir, the fake
//! CLI, the updater off), on the active workspace's
//! `<root>/.claude/settings.json`: Refresh brings a hand edit onto the
//! page; "Other"'s × and add-key row save as a patch that keeps the hand
//! edit; Raw JSON saves the text typed, unsetting the keys it dropped; and
//! the user file is never touched. macOS (the CoreText text system). One
//! test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_settings::{Scope, SettingsData, TransportSettingsData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Selects all of the box under `selector` and types `text` over it.
fn retype(cx: &mut VisualTestContext, selector: &str, text: &str) {
    click(cx, selector);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(text);
    settle(cx);
}

/// Settles until `f` answers over the Settings page (the engine works on
/// its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    screen: &Entity<SettingsScreen>,
    what: &str,
    mut f: impl FnMut(&SettingsScreen) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(screen.read(cx))) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the file on disk is `want`.
fn wait_file(cx: &mut VisualTestContext, path: &Path, want: &Value) {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if read_json(path) == *want {
            return;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for {} to be {want}, it is {}",
            path.display(),
            read_json(path)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settings_file(root: &str) -> PathBuf {
    Path::new(root).join(".claude").join("settings.json")
}

fn write_json(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn refresh_other_and_raw_json_write_the_project_file() {
    let w = world(test_bins::fake_claude(), &["Settings"]);
    let one = w.workspaces[0].clone();
    let file = settings_file(&one.root_path);
    write_json(
        &file,
        &json!({ "model": "opus", "customFlag": true, "customObj": { "a": 1 } }),
    );
    let user_file = claudius_core::paths::claude_config_dir().join("settings.json");
    let user_before = std::fs::read(&user_file).ok();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    // Tall enough for the whole page: a click lands only on what's in view.
    cx.simulate_resize(size(px(1440.), px(9000.)));
    let settings: Arc<dyn SettingsData> = Arc::new(TransportSettingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let launch = w.root.path().display().to_string();
    shell.update(cx, |s, cx| s.set_settings_data(settings, launch, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().unwrap());
    screen.update(cx, |s, cx| s.show_scope(Scope::Project, cx));
    let read = wait(cx, &screen, "the project file", |s| {
        (s.cwd() == one.root_path).then(|| s.saved(Scope::Project).cloned())?
    });
    assert_eq!(read["customFlag"], json!(true));

    // ── Refresh: a hand edit on disk comes onto the page
    write_json(
        &file,
        &json!({ "model": "opus", "customFlag": true, "customObj": { "a": 1 }, "handEdited": 1 }),
    );
    click(cx, "settings-refresh");
    wait(cx, &screen, "the refreshed file", |s| {
        s.saved(Scope::Project)
            .is_some_and(|v| v.get("handEdited").is_some())
            .then_some(())
    });

    // ── Other: remove a key, add one, Save: a patch of those two keys
    cx.update(|window, cx| screen.update(cx, |s, cx| s.set_query("other", window, cx)));
    settle(cx);
    click(cx, "other-remove-customFlag");
    retype(cx, "other-new-key", "newKey");
    click(cx, "other-new-type");
    click(cx, "other-new-type-number");
    click(cx, "other-add-key");
    // A hand edit after the page read the file survives the save.
    write_json(
        &file,
        &json!({ "model": "opus", "customFlag": true, "customObj": { "a": 1 }, "handEdited": 2 }),
    );
    click(cx, "save-draft");
    wait_file(
        cx,
        &file,
        &json!({ "model": "opus", "customObj": { "a": 1 }, "handEdited": 2, "newKey": 0 }),
    );

    // ── Raw JSON: the text typed is saved; dropped keys are unset
    click(cx, "settings-mode-toggle");
    wait(cx, &screen, "the read-back", |s| {
        s.saved(Scope::Project)
            .is_some_and(|v| v.get("handEdited") == Some(&json!(2)))
            .then_some(())
    });
    retype(
        cx,
        "settings-raw-textarea",
        r#"{ "model": "sonnet", "newKey": 7 }"#,
    );
    click(cx, "save-draft");
    wait_file(cx, &file, &json!({ "model": "sonnet", "newKey": 7 }));
    wait(cx, &screen, "the raw save's read-back", |s| {
        (!s.saving() && !s.is_dirty(Scope::Project)).then_some(())
    });

    // Nothing here touched the user file.
    assert_eq!(std::fs::read(&user_file).ok(), user_before);
    w.shutdown();
}
