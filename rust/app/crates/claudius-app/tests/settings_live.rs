//! The Settings page (U29, U33's Settings half) in the shell, over the
//! engine in this process (a temporary HOME and config dir, the fake CLI,
//! the updater off): Project reads the active workspace's
//! `<root>/.claude/settings.json`, not the launch directory; a save sends
//! only the key the page changed, so a key edited by hand after the page
//! loaded survives on disk; and switching the workspace reads the other
//! workspace's file. macOS (the CoreText text system). One test: one world
//! per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_core::settings_patch::SettingsPatch;
use claudius_gpui_theme::ThemeName;
use claudius_settings::{
    SaveFuture, Scope, ScopedSettings, SettingsData, SettingsFuture, TransportSettingsData,
};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// The live data, noting each patch it sends.
struct Recording {
    inner: TransportSettingsData,
    patches: Mutex<Vec<(Scope, String, SettingsPatch)>>,
}

impl Recording {
    fn patches(&self) -> Vec<(Scope, String, SettingsPatch)> {
        self.patches.lock().unwrap().clone()
    }
}

impl SettingsData for Recording {
    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value> {
        self.inner.settings(scope, cwd)
    }

    fn scopes(&self, cwd: &str) -> SettingsFuture<Vec<ScopedSettings>> {
        self.inner.scopes(cwd)
    }

    fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SaveFuture {
        self.inner.save(scope, cwd, settings)
    }

    fn export_bundle(&self) -> SettingsFuture<Vec<u8>> {
        self.inner.export_bundle()
    }

    fn import_bundle(&self, text: String) -> SettingsFuture<Value> {
        self.inner.import_bundle(text)
    }

    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        self.patches
            .lock()
            .unwrap()
            .push((scope, cwd.to_owned(), patch.clone()));
        self.inner.save_patch(scope, cwd, patch)
    }

    fn resolve_import(&self, id: &str, ws_index: i64, decision: Value) -> SettingsFuture<Value> {
        self.inner.resolve_import(id, ws_index, decision)
    }

    fn cancel_import(&self, id: &str) -> SettingsFuture<()> {
        self.inner.cancel_import(id)
    }

    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        self.inner.advisor_access()
    }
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
fn a_project_save_sends_only_what_changed_and_follows_the_workspace() {
    let w = world(test_bins::fake_claude(), &["Settings", "Other"]);
    let (one, two) = (w.workspaces[0].clone(), w.workspaces[1].clone());
    let file_one = settings_file(&one.root_path);
    let file_two = settings_file(&two.root_path);
    write_json(&file_one, &json!({ "model": "opus", "effortLevel": "low" }));
    write_json(&file_two, &json!({ "effortLevel": "max" }));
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
    cx.simulate_resize(size(px(1440.), px(1000.)));
    // As main.rs does: the live settings over the engine's transport, from
    // the launch directory (not a workspace).
    let settings = Arc::new(Recording {
        inner: TransportSettingsData::new(
            w.backend.transport(Arc::new(CookieJar::new())),
            w.backend.handle(),
        ),
        patches: Mutex::new(Vec::new()),
    });
    let launch = w.root.path().display().to_string();
    let settings_data: Arc<dyn SettingsData> = settings.clone();
    shell.update(cx, |s, cx| s.set_settings_data(settings_data, launch, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    let active = cx.read(|cx| shell.read(cx).state().active_workspace().cloned().unwrap());
    assert_eq!(active.id, one.id);
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().unwrap());

    // ── Project is the active workspace's file
    let read = wait(cx, &screen, "the project file", |s| {
        (s.cwd() == one.root_path).then(|| s.saved(Scope::Project).cloned())?
    });
    assert_eq!(read, json!({ "model": "opus", "effortLevel": "low" }));

    // ── an edit, then a hand edit of the same file behind the page's back
    screen.update(cx, |s, cx| s.show_scope(Scope::Project, cx));
    cx.update(|window, cx| screen.update(cx, |s, cx| s.set_query("effortlevel", window, cx)));
    settle(cx);
    click(cx, "catalog-effortLevel");
    click(cx, "catalog-effortLevel-3");
    assert_eq!(
        cx.read(|cx| screen.read(cx).draft(Scope::Project).cloned()),
        Some(json!({ "model": "opus", "effortLevel": "high" }))
    );
    write_json(
        &file_one,
        &json!({ "model": "haiku", "effortLevel": "low", "handEdited": true }),
    );

    // ── Save: only effortLevel goes; the hand edits stay on disk
    click(cx, "save-draft");
    wait(cx, &screen, "the save and its read-back", |s| {
        (s.draft(Scope::Project).is_none()
            && s.saved(Scope::Project)
                .is_some_and(|v| v.get("handEdited").is_some()))
        .then_some(())
    });
    let patches = settings.patches();
    assert_eq!(patches.len(), 1);
    let (scope, cwd, patch) = &patches[0];
    assert_eq!(
        (*scope, cwd.as_str()),
        (Scope::Project, one.root_path.as_str())
    );
    assert_eq!(
        patch.to_json(),
        json!({ "set": { "effortLevel": "high" }, "unset": [], "base": { "effortLevel": "low" } })
    );
    assert_eq!(
        read_json(&file_one),
        json!({ "model": "haiku", "effortLevel": "high", "handEdited": true })
    );
    let shown = cx.read(|cx| screen.read(cx).saved(Scope::Project).cloned());
    assert_eq!(shown, Some(read_json(&file_one)));

    // ── Save with nothing changed sends nothing
    click(cx, "catalog-effortLevel");
    click(cx, "catalog-effortLevel-3");
    click(cx, "save-draft");
    settle(cx);
    assert_eq!(settings.patches().len(), 1);

    // ── switching the workspace reads the other workspace's file
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_workspace(&two.id))
    });
    let read = wait(cx, &screen, "the other project file", |s| {
        (s.cwd() == two.root_path).then(|| s.saved(Scope::Project).cloned())?
    });
    assert_eq!(read, json!({ "effortLevel": "max" }));
    assert_eq!(
        cx.read(|cx| screen.read(cx).baseline(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "max" }))
    );
    // Neither workspace's save touched the user file.
    assert_eq!(std::fs::read(&user_file).ok(), user_before);
    assert_eq!(read_json(&file_two), json!({ "effortLevel": "max" }));
    w.shutdown();
}
