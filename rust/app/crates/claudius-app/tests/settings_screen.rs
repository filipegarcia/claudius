//! The Settings page's U29 / U33 parts in the shell's headless window
//! (`TestAppContext`, CoreText) over in-memory settings: the search box,
//! the SDK catalog fields, saves that send only what changed, the Raw JSON
//! refusal, following the active workspace, "Choose file…" and the
//! import's dialog; and U29a-c: the header's Refresh, Raw JSON ⇄ Form and
//! Save, "Other"'s rows, × and add-key row, and the advisor's probe on
//! each showing. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::view::{PROMPT_LEADING, PROMPT_LEADING_2XL, REPLY_LEADING, REPLY_LEADING_2XL};
use claudius_core::settings_patch::{SettingsPatch, apply_settings_patch};
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::import::ImportProgress;
use claudius_settings::other::NewKeyType;
use claudius_settings::{
    SaveFailure, SaveFuture, Scope, ScopedSettings, SettingsData, SettingsFuture,
};
use claudius_workspaces_ui::PickerEvent;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use futures::FutureExt as _;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TestDispatcher, TouchPhase,
    VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const W1_ROOT: &str = "/Users/demo/src/claudius";
const W2: &str = "wks_7b41e05c92aa";
const W2_ROOT: &str = "/Users/demo/src/claudius-rust";

struct Ui {
    shell: Entity<Shell>,
    screen: Entity<SettingsScreen>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, data: Arc<dyn SettingsData>) -> Ui {
    open_with_store(app, data, LocalStore::in_memory())
}

fn open_with_store(app: &mut TestAppContext, data: Arc<dyn SettingsData>, store: LocalStore) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_store(
                        shell_data,
                        Appearance::Fixed(ThemeName::Dark),
                        store,
                        window,
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(data, "/launch/dir".into(), cx);
            // The folders of the server the app is on.
            let folders = FixtureWorkspacesData::new("/srv/me");
            s.set_workspaces_data(Arc::new(folders), cx);
        })
    });
    let screen = cx
        .update(|_, cx| shell.read(cx).settings_screen().cloned())
        .expect("the shell has the settings screen");
    let mut ui = Ui { shell, screen, cx };
    // The workspaces land first (they route to the active chat).
    ui.settle();
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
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

    /// Wheels the shell's `#screen` scroller until `selector`'s middle is
    /// inside its viewport, so clicks land on controls below the fold without
    /// growing the window.
    fn reveal(&mut self, selector: &str) {
        let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let mut last = f32::NAN;
        for _ in 0..20 {
            let b = self
                .cx
                .debug_bounds(name)
                .unwrap_or_else(|| panic!("{selector} isn't on screen"));
            let y = f32::from(b.center().y);
            let screen = self
                .cx
                .debug_bounds("screen")
                .expect("the shell's #screen container");
            let top = f32::from(screen.top());
            let bottom = f32::from(screen.bottom());
            if y >= top + 10. && y <= bottom - 50. {
                return;
            }
            if y == last {
                assert!(
                    y >= top && y <= bottom,
                    "a wheel over #screen doesn't move {selector} into view (y = {y}, screen = {top}..{bottom})"
                );
                return;
            }
            last = y;
            let mid_y = f32::from(screen.center().y);
            self.cx.simulate_event(ScrollEvent {
                position: screen.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(mid_y - y))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            self.settle();
        }
        panic!("{selector} never scrolled into view");
    }

    fn click(&mut self, selector: &str) {
        self.reveal(selector);
        let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn read<R>(&mut self, f: impl FnOnce(&SettingsScreen) -> R) -> R {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| f(screen.read(cx)))
    }

    fn query(&mut self, q: &str) {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.set_query(q, window, cx)));
        self.settle();
    }

    fn show(&mut self, scope: Scope) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.show_scope(scope, cx)));
        self.settle();
    }

    fn type_in(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_input(text);
        self.settle();
    }
}

fn user_file() -> Value {
    json!({ "model": "opus", "effortLevel": "low", "theme": "dark" })
}

fn fixture(user: Value) -> Arc<FixtureSettingsData> {
    Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, user),
        (Scope::Project, json!({ "outputStyle": "Explanatory" })),
        (Scope::Local, json!({})),
    ])))
}

fn patch(set: Value, unset: &[&str]) -> SettingsPatch {
    SettingsPatch {
        set: set.as_object().cloned().unwrap_or_default(),
        unset: unset.iter().map(|k| (*k).to_owned()).collect(),
        base: None,
    }
}

/// Settings per `(scope, cwd)`, logging each read; saves merge their patch
/// (or fail with "disk full" while `fail` is set, or as `fail_with` says).
#[derive(Default)]
struct PerCwd {
    files: Mutex<HashMap<(Scope, String), Value>>,
    reads: Mutex<Vec<(Scope, String)>>,
    /// Without their `base`.
    patches: Mutex<Vec<(Scope, String, SettingsPatch)>>,
    fail: AtomicBool,
    /// While set, saves fail this way (U21p13).
    fail_with: Mutex<Option<SaveFailure>>,
    /// The file paths its reads report, as `GET /api/settings/full` does
    /// (none by default).
    paths: Mutex<Vec<(Scope, String)>>,
    /// While set, reads wait until [`PerCwd::release`].
    hold: AtomicBool,
    held: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
    /// While set, reads fail with this message.
    read_fail: Mutex<Option<String>>,
    /// The `/api/models` probes made, what they answer next (`(false,
    /// false)` once it runs out) and, while `probe_hold` is set, the
    /// probes waiting for [`PerCwd::release_probes`].
    probes: AtomicUsize,
    probe_script: Mutex<VecDeque<(bool, bool)>>,
    probe_hold: AtomicBool,
    probes_held: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
    /// While set, saves answer only on [`PerCwd::release_saves`] (U21p13c:
    /// a save in flight). The outcome is decided when the save is sent: a
    /// landing one merges its patch into the file then.
    save_hold: AtomicBool,
    saves_held: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
}

impl PerCwd {
    /// Lets the held reads answer, the newest first.
    fn release(&self) {
        self.hold.store(false, Ordering::SeqCst);
        let mut held = self.held.lock().unwrap();
        while let Some(tx) = held.pop() {
            tx.send(()).ok();
        }
    }

    /// Sets `scope`'s file at `cwd`, as a hand edit would.
    fn write(&self, scope: Scope, cwd: &str, value: Value) {
        self.files
            .lock()
            .unwrap()
            .insert((scope, cwd.to_owned()), value);
    }

    fn with(files: &[(Scope, &str, Value)]) -> Arc<Self> {
        let data = PerCwd::default();
        for (scope, cwd, value) in files {
            data.files
                .lock()
                .unwrap()
                .insert((*scope, (*cwd).to_owned()), value.clone());
        }
        Arc::new(data)
    }

    fn reads(&self) -> Vec<(Scope, String)> {
        self.reads.lock().unwrap().clone()
    }

    /// Lets the held probes answer, the newest first.
    fn release_probes(&self) {
        self.probe_hold.store(false, Ordering::SeqCst);
        let mut held = self.probes_held.lock().unwrap();
        while let Some(tx) = held.pop() {
            tx.send(()).ok();
        }
    }

    fn patches(&self) -> Vec<(Scope, String, SettingsPatch)> {
        self.patches.lock().unwrap().clone()
    }

    /// What a save answers: the failure set, else the patch merged into
    /// the file.
    fn save_outcome(
        &self,
        scope: Scope,
        cwd: &str,
        patch: SettingsPatch,
    ) -> Result<(), SaveFailure> {
        if let Some(failure) = self.fail_with.lock().unwrap().clone() {
            return Err(failure);
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(SaveFailure::Route("disk full".to_owned()));
        }
        let mut files = self.files.lock().unwrap();
        let key = (scope, cwd.to_owned());
        let current = files.get(&key).cloned().unwrap_or_else(|| json!({}));
        files.insert(key, Value::Object(apply_settings_patch(&current, &patch)));
        let patch = SettingsPatch {
            base: None,
            ..patch
        };
        self.patches
            .lock()
            .unwrap()
            .push((scope, cwd.to_owned(), patch));
        Ok(())
    }

    /// Lets the held saves answer, the newest first.
    fn release_saves(&self) {
        self.save_hold.store(false, Ordering::SeqCst);
        let mut held = self.saves_held.lock().unwrap();
        while let Some(tx) = held.pop() {
            tx.send(()).ok();
        }
    }
}

impl SettingsData for PerCwd {
    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value> {
        self.reads.lock().unwrap().push((scope, cwd.to_owned()));
        let value = self
            .files
            .lock()
            .unwrap()
            .get(&(scope, cwd.to_owned()))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(message) = self.read_fail.lock().unwrap().clone() {
            return async move { Err(message) }.boxed();
        }
        if self.hold.load(Ordering::SeqCst) {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.held.lock().unwrap().push(tx);
            return async move {
                rx.await.ok();
                Ok(value)
            }
            .boxed();
        }
        async move { Ok(value) }.boxed()
    }

    fn scopes(&self, cwd: &str) -> SettingsFuture<Vec<ScopedSettings>> {
        let paths = self.paths.lock().unwrap().clone();
        let reads: Vec<_> = Scope::ALL
            .into_iter()
            .map(|scope| {
                let path = paths
                    .iter()
                    .find(|(s, _)| *s == scope)
                    .map(|(_, p)| p.clone());
                self.settings(scope, cwd).map(move |r| {
                    r.map(|settings| ScopedSettings {
                        scope,
                        path,
                        settings,
                    })
                })
            })
            .collect();
        futures::future::try_join_all(reads).boxed()
    }

    fn save(&self, _: Scope, _: &str, _: Value) -> SaveFuture {
        async { Err(SaveFailure::Route("a whole-file save".to_owned())) }.boxed()
    }

    fn export_bundle(&self) -> SettingsFuture<Vec<u8>> {
        async { Ok(Vec::new()) }.boxed()
    }

    fn import_bundle(&self, _: String) -> SettingsFuture<Value> {
        async { Err("no import here".to_owned()) }.boxed()
    }

    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        let outcome = self.save_outcome(scope, cwd, patch);
        if self.save_hold.load(Ordering::SeqCst) {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.saves_held.lock().unwrap().push(tx);
            return async move {
                rx.await.ok();
                outcome
            }
            .boxed();
        }
        async move { outcome }.boxed()
    }

    fn resolve_import(&self, _: &str, _: i64, _: Value) -> SettingsFuture<Value> {
        async { Err("no import here".to_owned()) }.boxed()
    }

    fn cancel_import(&self, _: &str) -> SettingsFuture<()> {
        async { Ok(()) }.boxed()
    }

    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        let answer = self
            .probe_script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or((false, false));
        if self.probe_hold.load(Ordering::SeqCst) {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.probes_held.lock().unwrap().push(tx);
            return async move {
                rx.await.ok();
                Ok(answer)
            }
            .boxed();
        }
        async move { Ok(answer) }.boxed()
    }
}

// ---- search -----------------------------------------------------------------

#[test]
fn the_search_box_filters_the_page_and_clears() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    assert!(ui.drawn("settings-search"));
    assert!(!ui.drawn("settings-filter-banner"));

    ui.type_in("settings-search", "backup");
    assert_eq!(ui.read(|s| s.query().to_owned()), "backup");
    assert!(ui.drawn("settings-filter-banner"));
    assert!(ui.drawn("backup-section"));
    assert!(!ui.drawn("settings-other"));
    assert!(!ui.drawn("catalog-field-effortLevel"));

    ui.click("settings-clear-filter");
    assert_eq!(ui.read(|s| s.query().to_owned()), "");
    assert!(!ui.drawn("settings-filter-banner"));

    ui.query("zzzz");
    assert!(ui.drawn("settings-no-matches"));
    assert!(!ui.drawn("backup-section"));
    assert!(!ui.drawn("settings-filter-banner"));
    ui.click("settings-search-clear");
    assert_eq!(ui.read(|s| s.query().to_owned()), "");
    assert!(!ui.drawn("settings-no-matches"));
    assert!(!ui.drawn("settings-search-clear"));
}

#[test]
fn a_catalog_query_shows_only_its_fields() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("effortlevel");
    assert!(ui.drawn("catalog-field-effortLevel"));
    assert!(!ui.drawn("catalog-field-alwaysThinkingEnabled"));
    assert!(!ui.drawn("backup-section"));
    ui.query("thinking & effort");
    assert!(ui.drawn("catalog-field-effortLevel"));
    assert!(ui.drawn("catalog-field-alwaysThinkingEnabled"));
}

// ---- saves send what changed ---------------------------------------------

#[test]
fn a_catalog_pick_saves_only_that_key() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );
    ui.query("effortlevel");

    // "high" is the fourth chip: Default, low, medium, high.
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(json!({ "model": "opus", "effortLevel": "high", "theme": "dark" }))
    );
    assert!(data.patches().is_empty(), "nothing is written before Save");
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "effortLevel": "high" }), &[])
        )]
    );
    let saved = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    assert_eq!(data.value(Scope::User), saved);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(ui.read(|s| s.baseline(Scope::User).cloned()), Some(saved));
    assert!(!ui.read(|s| s.can_save()), "Save is disabled again");

    // "Default" removes the key: the patch unsets it.
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-0");
    ui.click("save-draft");
    // Each says what its keys were when they were read (GF984).
    let bases = data.bases().into_iter().map(|b| b.map(Value::Object));
    let want = [
        json!({ "effortLevel": "low" }),
        json!({ "effortLevel": "high" }),
    ];
    assert_eq!(bases.collect::<Vec<_>>(), want.map(Some));
    assert_eq!(
        data.patches()[1],
        (
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({}), &["effortLevel"])
        )
    );
    assert_eq!(
        data.value(Scope::User),
        json!({ "model": "opus", "theme": "dark" })
    );
}

#[test]
fn an_unchanged_draft_sends_nothing() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("effortlevel");
    // "high", then "low" again: what the file holds already. (Picking the
    // selected option makes no draft at all: a `<select>` fires no change.)
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-1");
    assert!(ui.read(|s| s.draft(Scope::User).is_some()));
    assert!(ui.drawn("save-draft"));
    ui.click("save-draft");
    assert!(data.patches().is_empty());
    // U21p13c: it counts as saved, so the draft is no longer an unsaved
    // edit; it stays as edited, here the file again (page.tsx:171-174).
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(user_file())
    );
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
    assert!(!ui.read(|s| s.can_save()));
    assert_eq!(ui.read(|s| s.notice().map(str::to_owned)), None);
}

#[test]
fn a_hand_edit_after_the_page_loaded_survives_a_save() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    // Someone edits the file behind the page's back.
    let mut edited = user_file();
    edited["handEdited"] = json!(true);
    futures::executor::block_on(data.save(Scope::User, W1_ROOT, edited)).unwrap();

    ui.query("effortlevel");
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-2");
    ui.click("save-draft");
    assert_eq!(
        data.patches().last().map(|p| p.2.clone()),
        Some(patch(json!({ "effortLevel": "medium" }), &[]))
    );
    assert_eq!(
        data.value(Scope::User),
        json!({ "model": "opus", "effortLevel": "medium", "theme": "dark", "handEdited": true })
    );
    // The read after the save brings the hand edit onto the page.
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(data.value(Scope::User))
    );
}

#[test]
fn a_boolean_field_writes_true_false_or_nothing() {
    let mut app = app();
    let data = fixture(json!({ "alwaysThinkingEnabled": true }));
    let mut ui = open(&mut app, data.clone());
    ui.query("alwaysthinking");
    ui.click("catalog-alwaysThinkingEnabled");
    ui.click("catalog-alwaysThinkingEnabled-2");
    ui.click("save-draft");
    assert_eq!(
        data.patches()[0].2,
        patch(json!({ "alwaysThinkingEnabled": false }), &[])
    );
    ui.click("catalog-alwaysThinkingEnabled");
    ui.click("catalog-alwaysThinkingEnabled-0");
    ui.click("save-draft");
    assert_eq!(
        data.patches()[1].2,
        patch(json!({}), &["alwaysThinkingEnabled"])
    );
}

#[test]
fn raw_json_must_be_an_object() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    let raw = ui
        .read(|s| s.raw_editor(Scope::User))
        .expect("the user scope's raw editor");
    let save_raw = |ui: &mut Ui, text: &str| {
        let screen = ui.screen.clone();
        let raw = raw.clone();
        let text = text.to_owned();
        ui.cx.update(|window, cx| {
            raw.update(cx, |s, cx| s.set_value(text, window, cx));
            screen.update(cx, |s, cx| s.save_raw(Scope::User, cx));
        });
        ui.settle();
    };

    for text in ["[1, 2]", "null", "42"] {
        save_raw(&mut ui, text);
        assert_eq!(
            ui.read(|s| s.raw_error(Scope::User).map(str::to_owned))
                .as_deref(),
            Some("Settings must be a JSON object"),
            "{text}"
        );
    }
    save_raw(&mut ui, "{");
    let message = ui
        .read(|s| s.raw_error(Scope::User).map(str::to_owned))
        .expect("the parse error");
    assert_ne!(message, "Settings must be a JSON object");
    assert!(data.patches().is_empty(), "a refused text writes nothing");
    assert_eq!(data.value(Scope::User), user_file());

    save_raw(&mut ui, r#"{ "model": "sonnet", "effortLevel": "low" }"#);
    assert_eq!(
        ui.read(|s| s.raw_error(Scope::User).map(str::to_owned)),
        None
    );
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "sonnet" }), &["theme"])
        )]
    );
}

impl Ui {
    fn enter(&mut self) {
        self.cx.simulate_keystrokes("enter");
        self.settle();
    }

    fn draft_key(&mut self, scope: Scope, key: &str) -> Option<Value> {
        self.read(|s| s.draft(scope).and_then(|d| d.get(key).cloned()))
    }
}

#[test]
fn a_number_field_commits_on_enter_and_ignores_junk() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("cleanupperiod");
    ui.type_in("catalog-input-catalog:cleanupPeriodDays", "abc");
    ui.enter();
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);

    ui.click("catalog-input-catalog:cleanupPeriodDays");
    ui.cx.simulate_keystrokes("backspace backspace backspace");
    ui.cx.simulate_input("45");
    ui.settle();
    ui.enter();
    assert_eq!(
        ui.draft_key(Scope::User, "cleanupPeriodDays"),
        Some(json!(45))
    );
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "cleanupPeriodDays": 45 }), &[])
        )]
    );
}

#[test]
fn the_auto_compact_window_reads_suffixes_warns_and_edits_per_model() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("autocompact");

    // Typed text that isn't a window is flagged before it's committed.
    ui.type_in("catalog-input-acw:top", "auto");
    assert!(ui.drawn("auto-compact-window-top-warning"));
    ui.enter();
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    ui.cx
        .simulate_keystrokes("backspace backspace backspace backspace");
    ui.cx.simulate_input("50k");
    ui.settle();
    assert!(!ui.drawn("auto-compact-window-top-warning"));
    // Committed: 50,000 is below the floor, so the note is back.
    ui.enter();
    assert_eq!(
        ui.draft_key(Scope::User, "autoCompactWindow"),
        Some(json!(50000))
    );
    assert!(ui.drawn("auto-compact-window-top-warning"));

    // A per-model window through the add row; its note follows the text.
    ui.type_in("catalog-input-acw:new-model", "claude-opus-4-8");
    ui.type_in("catalog-input-acw:new-window", "abc");
    assert!(ui.drawn("auto-compact-window-new-warning"));
    ui.cx.simulate_keystrokes("backspace backspace backspace");
    ui.cx.simulate_input("1.5M");
    ui.settle();
    assert!(!ui.drawn("auto-compact-window-new-warning"));
    ui.click("auto-compact-window-add");
    assert_eq!(
        ui.draft_key(Scope::User, "modelSettings"),
        Some(json!({ "claude-opus-4-8": { "autoCompactWindow": 1500000 } }))
    );
    assert!(ui.drawn("catalog-input-acw:model:claude-opus-4-8"));
    ui.click("acw-remove-0");
    assert_eq!(ui.draft_key(Scope::User, "modelSettings"), None);

    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "autoCompactWindow": 50000 }), &[])
        )]
    );
}

#[test]
fn the_model_picker_adds_names_and_removes_entries() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("modelpicker");
    ui.click("model-picker-add-entry");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPicker"),
        Some(json!({ "options": [{ "model": "" }] }))
    );
    ui.type_in("catalog-input-mp:id:0", "claude-opus-4-8");
    ui.enter();
    ui.type_in("catalog-input-mp:label:0", "Opus");
    ui.enter();
    ui.click("model-picker-mode");
    ui.click("model-picker-mode-1");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPicker"),
        Some(json!({
            "options": [{ "model": "claude-opus-4-8", "label": "Opus" }],
            "replaceBuiltInOptions": true,
        }))
    );
    // With no entries, "replace" alone keeps the key; "append" drops it.
    ui.click("model-picker-entry-remove-0");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPicker"),
        Some(json!({ "options": [], "replaceBuiltInOptions": true }))
    );
    ui.click("model-picker-mode");
    ui.click("model-picker-mode-0");
    assert_eq!(ui.draft_key(Scope::User, "modelPicker"), None);
}

/// GF122: the editor reads both shapes and writes the SDK's; fields it
/// doesn't show stay, and adding then removing a row changes nothing.
#[test]
fn the_model_picker_writes_the_sdk_shape() {
    let mut app = app();
    let sdk = json!({
        "options": [{ "model": "opusplan", "description": "Plans", "behavesAs": "opus" }],
        "other": 1,
    });
    let mut ui = open(&mut app, fixture(json!({ "modelPicker": sdk })));
    ui.query("modelpicker");
    assert!(ui.drawn("model-picker-entry-remove-0"), "its row shows");
    ui.click("model-picker-add-entry");
    ui.click("model-picker-entry-remove-1");
    assert_eq!(ui.draft_key(Scope::User, "modelPicker"), Some(sdk));
    ui.type_in("catalog-input-mp:label:0", "Plan");
    ui.enter();
    assert_eq!(
        ui.draft_key(Scope::User, "modelPicker"),
        Some(json!({
            "options": [{
                "model": "opusplan", "description": "Plans", "behavesAs": "opus",
                "label": "Plan",
            }],
            "other": 1,
        }))
    );

    let mut app = self::app();
    let old = json!({ "mode": "replace", "entries": [{ "id": "opus", "label": "O" }] });
    let mut ui = open(&mut app, fixture(json!({ "modelPicker": old })));
    ui.query("modelpicker");
    ui.click("model-picker-add-entry");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPicker"),
        Some(json!({
            "options": [{ "model": "opus", "label": "O" }, { "model": "" }],
            "replaceBuiltInOptions": true,
        }))
    );
}

/// GF663: a change to one price row keeps what was typed in the others, and
/// a name another row has doesn't take that row's prices.
#[test]
fn a_price_row_change_keeps_the_other_rows_text() {
    let mut app = app();
    let file = json!({ "modelPricing": { "rates": {
        "opus": { "input": 15 }, "sonnet": { "input": 3 },
    } } });
    let mut ui = open(&mut app, fixture(file));
    ui.query("pricing");
    let rates = |ui: &mut Ui| {
        ui.draft_key(Scope::User, "modelPricing")
            .map(|p| p["rates"].clone())
    };
    // Typed, not entered; then the other row is renamed.
    ui.retype("catalog-input-pr:input:1", "4");
    ui.retype("catalog-input-pr:key:0", "opus-5");
    ui.click("model-pricing-add-rate");
    let want = json!({ "opus-5": { "input": 15 }, "sonnet": { "input": 4 }, "": {} });
    assert_eq!(rates(&mut ui), Some(want.clone()));
    assert_eq!(
        rates(&mut ui)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["opus-5", "sonnet", ""],
        "a renamed row keeps its place"
    );
    // A name in use waits, with a note.
    ui.retype("catalog-input-pr:key:0", "sonnet");
    ui.enter();
    assert_eq!(rates(&mut ui), Some(want));
    assert!(ui.drawn("model-pricing-rate-taken"));
    // The row's own remove takes that row.
    ui.click("model-pricing-rate-remove-1");
    assert_eq!(
        rates(&mut ui),
        Some(json!({ "opus-5": { "input": 15 }, "": {} }))
    );
}

/// GF233: Save writes what the boxes hold, entered or not; typing alone
/// enables it.
#[test]
fn save_writes_text_typed_without_enter() {
    let mut app = app();
    let data = fixture(json!({ "model": "opus", "env": { "FOO": "bar" } }));
    let mut ui = open(&mut app, data.clone());
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
    ui.type_in("settings-input-model", "plan");
    assert!(ui.read(|s| s.is_dirty(Scope::User)), "typing is an edit");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.save_active(cx)));
    ui.settle();
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "opusplan" }), &[])
        )]
    );
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
}

/// GF770: a box whose value it can't show whole changes nothing until it is
/// typed in.
#[test]
fn enter_in_an_untouched_box_changes_nothing() {
    let mut app = app();
    let file = json!({
        "model": 5,
        "worktree": { "sparsePaths": ["a, b", "c"] },
        "env": { "FOO": "two\nlines" },
        "apiKeyHelper": "a\nb",
    });
    let data = fixture(file.clone());
    let mut ui = open(&mut app, data.clone());
    for key in [
        "model",
        "worktree.sparsePaths",
        "env.FOO",
        "catalog:apiKeyHelper",
    ] {
        let input = ui
            .read(|s| s.text_input(Scope::User, key))
            .unwrap_or_else(|| panic!("{key} has a box"));
        ui.cx.update(|window, cx| {
            input.update(cx, |_, cx| {
                cx.emit(gpui_kit::component::input::InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                })
            });
            window.refresh();
        });
        ui.settle();
    }
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
}

/// GF146: each visit reads the files again and starts without the last
/// one's edits, so Save can't put an old copy back.
#[test]
fn each_visit_reads_the_files_again() {
    let mut app = app();
    let data = PerCwd::with(&[(
        Scope::User,
        W1_ROOT,
        json!({ "model": "opus", "env": { "A": "1" } }),
    )]);
    let mut ui = open(&mut app, data.clone());
    ui.type_in("settings-input-model", "x");
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::ReleaseNotes, cx)));
    ui.settle();
    assert!(!ui.read(|s| s.is_dirty(Scope::User)), "the edit went");
    let newer = json!({ "model": "haiku", "env": { "A": "1", "B": "2" } });
    data.write(Scope::User, W1_ROOT, newer.clone());
    data.hold.store(true, Ordering::SeqCst);
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    ui.settle();
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        None,
        "the old copy can't be edited while the read is out"
    );
    data.release();
    ui.settle();
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(newer));
}

/// GF146: an older read that lands last doesn't replace the newer one's.
#[test]
fn only_the_newest_read_counts() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.hold.store(true, Ordering::SeqCst);
    ui.click("settings-refresh");
    let newer = json!({ "model": "haiku" });
    data.write(Scope::User, W1_ROOT, newer.clone());
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.refresh(cx)));
    // The newest answers first.
    data.release();
    ui.settle();
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(newer));
}

/// GF268: a file that can't be read leaves the page, with its other
/// sections, and none of the unread settings can be changed.
#[test]
fn an_unreadable_file_keeps_the_page() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    *data.read_fail.lock().unwrap() = Some("bad JSON".to_owned());
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("settings-read-error"));
    assert!(ui.drawn("settings-unread"));
    assert!(ui.drawn("settings-chat-size"));
    assert!(ui.drawn("backup-section"));
    ui.type_in("settings-input-model", "haiku");
    ui.enter();
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
    // Raw JSON has no box to type over the unread file in.
    ui.click("settings-mode-toggle");
    assert!(ui.read(|s| s.raw_editor(Scope::User).is_none()));
    assert!(!ui.read(|s| s.can_save()));
    ui.click("save-draft");
    assert_eq!(data.patches(), vec![]);
    ui.click("settings-mode-toggle");
    *data.read_fail.lock().unwrap() = None;
    ui.click("settings-refresh");
    assert!(!ui.drawn("settings-unread"));
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );
}

/// GF108: the palette picked here is the next launch's, and following the
/// system again keeps none.
#[test]
fn the_picked_theme_is_kept_for_the_next_launch() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |_, cx| {
            cx.emit(claudius_app::settings::SettingsEvent::Theme(
                ThemeName::Paper,
            ))
        })
    });
    ui.cx.run_until_parked();
    let shell = ui.shell.clone();
    let store = ui.cx.read(|cx| shell.read(cx).store().clone());
    assert_eq!(
        Appearance::at_launch(None, &store),
        Ok(Appearance::Fixed(ThemeName::Paper))
    );
    assert_eq!(
        Appearance::at_launch(Some("system"), &store),
        Ok(Appearance::System),
        "the environment wins"
    );
    assert!(Appearance::at_launch(Some("nope"), &store).is_err());
    ui.cx.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_appearance(Appearance::System, window, cx))
    });
    let store = ui.cx.read(|cx| shell.read(cx).store().clone());
    assert_eq!(store.get("claudius.theme"), None);
    assert_eq!(Appearance::at_launch(None, &store), Ok(Appearance::System));
}

#[test]
fn the_pricing_multiplier_warns_above_its_ceiling() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("pricing");
    ui.type_in("catalog-input-pr:discount", "12");
    ui.enter();
    assert_eq!(
        ui.draft_key(Scope::User, "modelPricing"),
        Some(json!({ "discountMultiplier": 12 }))
    );
    assert!(ui.drawn("model-pricing-discount-warning"));
    ui.click("model-pricing-add-rate");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPricing"),
        Some(json!({ "discountMultiplier": 12, "rates": { "": {} } }))
    );
    ui.click("model-pricing-rate-remove-0");
    assert_eq!(
        ui.draft_key(Scope::User, "modelPricing"),
        Some(json!({ "discountMultiplier": 12, "rates": {} }))
    );
}

#[test]
fn the_attribution_and_advisor_fields_write_their_values() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("attribution");
    ui.click("catalog-attribution");
    ui.click("catalog-attribution-1");
    assert_eq!(ui.draft_key(Scope::User, "attribution"), Some(json!(false)));
    ui.click("catalog-attribution");
    ui.click("catalog-attribution-0");
    assert_eq!(ui.draft_key(Scope::User, "attribution"), None);

    ui.query("advisor");
    // Opus 4.8 is the second row; "No advisor" (the last) removes the key.
    ui.click("advisor-setting-option-1");
    assert_eq!(
        ui.draft_key(Scope::User, "advisorModel"),
        Some(json!("claude-opus-4-8"))
    );
    assert!(!ui.drawn("advisor-setting-option-4"), "no Fable row");
    ui.click("advisor-setting-option-3");
    assert_eq!(ui.draft_key(Scope::User, "advisorModel"), None);
}

#[test]
fn a_failed_save_keeps_the_draft_and_says_why() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.fail.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    ui.click("save-draft");
    // The strip is the save's message as is (useSettings.ts:79-86).
    assert_eq!(
        ui.read(|s| s.notice().map(str::to_owned)).as_deref(),
        Some("disk full")
    );
    let draft = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), Some(draft));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );

    // A hand edit lands, then another failed save: nothing is read after
    // it (U21p13a: only a save that lands refetches, useSettings.ts:89-94),
    // so the page still holds the file as first read, and the baseline
    // stays.
    let hand = json!({ "model": "haiku", "effortLevel": "low", "theme": "dark" });
    data.write(Scope::User, W1_ROOT, hand.clone());
    let reads = data.reads().len();
    ui.click("save-draft");
    assert_eq!(data.reads().len(), reads);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );

    // The retry sends the same patch, so the hand edit stays.
    data.fail.store(false, Ordering::SeqCst);
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "effortLevel": "high" }), &[])
        )]
    );
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(json!({ "model": "haiku", "effortLevel": "high", "theme": "dark" }))
    );
}

/// The user file as the route reports it (cc-parity-2.1.327-settings.spec.ts
/// `PATHS.user`): absolute, never `~/.claude/settings.json`.
const USER_PATH: &str = "/Users/me/.claude/settings.json";

impl Ui {
    fn notice(&mut self) -> Option<String> {
        self.read(|s| s.notice().map(str::to_owned))
    }

    /// Picks `effortLevel`'s option `index` (Default, low, medium, high,
    /// …), with the search showing it.
    fn pick_effort(&mut self, index: usize) {
        self.click("catalog-effortLevel");
        self.click(&format!("catalog-effortLevel-{index}"));
    }
}

/// U21p13 (a, b): a save refused without an `error` of its own names the
/// file the page's read reported and the status
/// (`settingsRequestFailedMessage(fileFor(scope), { status })`,
/// useSettings.ts:79-85); a rejected one names it with the rejection's
/// message (useSettings.ts:75-77). A failed read keeps the paths the last
/// good one reported (`scopes` changes only on a read that lands).
#[test]
fn a_failed_save_names_the_file_the_read_reported() {
    probe::enable();
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    *data.paths.lock().unwrap() = vec![
        (Scope::User, USER_PATH.to_owned()),
        (Scope::Project, format!("{W1_ROOT}/.claude/settings.json")),
    ];
    let mut ui = open(&mut app, data.clone());
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Status(500));
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some("Not saved: couldn't update /Users/me/.claude/settings.json (HTTP 500).")
    );
    assert!(ui.drawn("settings-save-error"));
    // Spoken: macOS reads an alert's value (GF927).
    let alert = ui
        .cx
        .update(|window, _| probe::find(window, "settings-save-error"))
        .expect("the alert");
    assert_eq!(alert.value().map(str::to_owned), ui.notice());
    assert!(ui.read(|s| s.draft(Scope::User).is_some()));

    *data.read_fail.lock().unwrap() = Some("Failed to fetch".to_owned());
    ui.click("settings-refresh");
    assert_eq!(
        ui.read(|s| s.read_error().map(str::to_owned)).as_deref(),
        Some("Failed to fetch")
    );
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Unreachable("Failed to fetch".into()));
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some(
            "Not saved: couldn't reach Claudius to update /Users/me/.claude/settings.json (Failed to fetch)."
        )
    );

    // The route's own message is the strip as is.
    *data.read_fail.lock().unwrap() = None;
    let route =
        format!("Not saved: couldn't write {USER_PATH} \u{2014} permission denied (EACCES).");
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Route(route.clone()));
    ui.click("save-draft");
    assert_eq!(ui.notice(), Some(route));
}

/// U21p13 (b): until a read reports the file, a failed save names the
/// scope's file in words, as `fileFor` does with no `scopes` yet
/// (useSettings.ts:63); the next read's path is named from then on.
#[test]
fn a_failed_save_names_the_scopes_file_in_words_until_a_read_reports_it() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Status(503));
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some("Not saved: couldn't update the user settings file (HTTP 503).")
    );
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Unreachable("Failed to fetch".into()));
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some(
            "Not saved: couldn't reach Claudius to update the user settings file (Failed to fetch)."
        )
    );

    // The draft is still unsaved; the Refresh reads the same file.
    *data.paths.lock().unwrap() = vec![(Scope::User, USER_PATH.to_owned())];
    ui.click("settings-refresh");
    assert!(ui.read(|s| s.draft(Scope::User).is_some()));
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Status(503));
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some("Not saved: couldn't update /Users/me/.claude/settings.json (HTTP 503).")
    );
}

/// U21p13 (c): the strip stays through an edit, a Refresh and a save that
/// sends nothing, and clears only when a save lands (`setSaveError(null)`
/// after `res.ok`, useSettings.ts:88; the empty patch returns before it,
/// :67).
#[test]
fn the_save_error_strip_stays_until_a_save_lands() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.fail.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("save-draft");
    assert_eq!(ui.notice().as_deref(), Some("disk full"));

    // An edit leaves it.
    ui.pick_effort(2);
    assert_eq!(
        ui.draft_key(Scope::User, "effortLevel"),
        Some(json!("medium"))
    );
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    assert!(ui.drawn("settings-save-error"));

    // So does a Refresh.
    ui.click("settings-refresh");
    assert_eq!(ui.notice().as_deref(), Some("disk full"));

    // And a save with nothing to send (the draft is the file again): no
    // longer an unsaved edit, the draft kept as edited (U21p13c).
    ui.pick_effort(1);
    ui.click("save-draft");
    assert!(data.patches().is_empty());
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(user_file())
    );
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    assert!(ui.drawn("settings-save-error"));

    // A save that lands clears it.
    data.fail.store(false, Ordering::SeqCst);
    ui.pick_effort(3);
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    ui.click("save-draft");
    assert_eq!(data.patches().len(), 1);
    assert_eq!(ui.notice(), None);
    assert!(!ui.drawn("settings-save-error"));
}

impl Ui {
    /// The text drawn inside `selector` (text components and `test_text`),
    /// in paint order, joined with `"\n"`.
    fn drawn_text(&mut self, selector: &str) -> String {
        let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let within = self
            .cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        self.cx.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|t| t.visible() && !t.is_alternative())
                .filter(|t| within.contains(&t.bounds().center()))
                .map(|t| t.text().to_owned())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    fn bounds(&mut self, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"))
    }
}

/// U21p13a: a failed save changes nothing but the strip (`save` resolves
/// `false` and `onSave` leaves the page as it was, page.tsx:171): nothing
/// is read after it (useSettings refetches only after a save that lands,
/// useSettings.ts:89-94), the page holds the file as it read it before the
/// save (a hand edit made meanwhile shows on the next read only), and the
/// edit stays the draft as edited, still dirty: a blank model-picker row
/// too, though the save leaves it out (`dropBlankModelPickerRows(draft)`
/// is what's sent, page.tsx:165).
#[test]
fn a_failed_save_puts_the_file_back_and_reads_nothing() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Status(500));
    ui.query("effortlevel");
    ui.pick_effort(3);
    let hand = json!({ "model": "haiku", "effortLevel": "low", "theme": "dark" });
    data.write(Scope::User, W1_ROOT, hand);
    let reads = data.reads().len();
    ui.click("save-draft");
    assert_eq!(
        ui.notice().as_deref(),
        Some("Not saved: couldn't update the user settings file (HTTP 500).")
    );
    assert_eq!(data.reads().len(), reads, "a failed save reads nothing");
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );
    let edited = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), Some(edited));
    assert!(ui.read(|s| s.can_save()));

    let picker = json!({ "options": [{ "model": "claude-opus-4-8" }, { "model": "  " }] });
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.save_setting(Scope::User, "modelPicker", picker.clone(), cx)
        })
    });
    ui.settle();
    assert_eq!(data.reads().len(), reads);
    assert_eq!(ui.draft_key(Scope::User, "modelPicker"), Some(picker));
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );

    // The retry lands: the blank row isn't sent, the hand edit stays, and
    // the read-back is what the page holds.
    *data.fail_with.lock().unwrap() = None;
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(
                json!({
                    "effortLevel": "high",
                    "modelPicker": { "options": [{ "model": "claude-opus-4-8" }] },
                }),
                &[]
            )
        )]
    );
    assert!(data.reads().len() > reads);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(json!({
            "model": "haiku",
            "effortLevel": "high",
            "theme": "dark",
            "modelPicker": { "options": [{ "model": "claude-opus-4-8" }] },
        }))
    );
}

/// U21p13a: a failed Raw JSON save keeps both of the page's drafts as they
/// were (page.tsx:82-87: the Form's `draft` and the typed `rawDraft` are
/// apart, and a failed save touches neither): the typed text stays an
/// unsaved edit, the Form's draft is still the file, and nothing is read.
#[test]
fn a_failed_raw_json_save_keeps_the_typed_text_and_the_forms_draft() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.fail.store(true, Ordering::SeqCst);
    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", r#"{ "model": "haiku" }"#);
    let reads = data.reads().len();
    ui.click("save-draft");
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    assert_eq!(data.reads().len(), reads);
    assert_eq!(ui.raw_text(Scope::User), r#"{ "model": "haiku" }"#);
    assert!(ui.read(|s| s.is_dirty(Scope::User)));
    assert!(ui.read(|s| s.can_save()));
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );

    // The retry sends the typed text.
    data.fail.store(false, Ordering::SeqCst);
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "haiku" }), &["effortLevel", "theme"])
        )]
    );
    assert_eq!(ui.notice(), None);
    assert!(!ui.read(|s| s.can_save()));
}

// ---- U21p13c: a save in flight ----------------------------------------------

impl Ui {
    fn dirty(&mut self, scope: Scope) -> bool {
        self.read(|s| s.is_dirty(scope))
    }

    fn saving(&mut self) -> bool {
        self.read(|s| s.saving())
    }

    /// The rail's tile for `id` (the app selects that workspace and leaves
    /// the page), then back to Settings.
    fn switch_workspace(&mut self, id: &'static str) {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            // In one go: a page that shows between is a new visit, which
            // starts over (GF146).
            shell.update(cx, |s, cx| {
                s.update_state(cx, |st| {
                    let mut effects = st.select_workspace(id);
                    effects.extend(st.navigate(Route::Settings));
                    effects
                })
            })
        });
        self.settle();
    }
}

/// U21p13c (a): the draft stays, still dirty, until the save lands
/// (`onSave` clears `dirty` only once `settings.save` resolves `true`,
/// page.tsx:171-174), and the file shows as read (`scopes` changes only on
/// a read). A Refresh landing meanwhile re-seeds over the edit
/// (`forceReseed`, page.tsx:134): the draft goes and `dirty` clears, so the
/// save failing after it brings nothing back (`onSave` changes nothing on
/// `false`): the edit is lost for good, as in the TS.
#[test]
fn a_refresh_during_a_save_drops_the_draft_for_good() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    *data.fail_with.lock().unwrap() = Some(SaveFailure::Status(500));
    data.save_hold.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.pick_effort(3);
    let edited = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    ui.click("save-draft");
    assert!(ui.saving());
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(edited.clone())
    );
    assert!(ui.dirty(Scope::User));
    assert!(!ui.read(|s| s.can_save()), "Save is off while saving");
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );

    // The file changed by hand; the Refresh's read re-seeds over the edit.
    let hand = json!({ "model": "haiku", "effortLevel": "low", "theme": "dark" });
    data.write(Scope::User, W1_ROOT, hand.clone());
    ui.click("settings-refresh");
    assert!(ui.saving());
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.dirty(Scope::User));
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(hand.clone())
    );

    // The save fails: the strip, nothing read, and the edit stays gone.
    let reads = data.reads().len();
    data.release_saves();
    ui.settle();
    assert!(!ui.saving());
    assert_eq!(
        ui.notice().as_deref(),
        Some("Not saved: couldn't update the user settings file (HTTP 500).")
    );
    assert_eq!(data.reads().len(), reads);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.dirty(Scope::User));
    assert!(!ui.read(|s| s.can_save()));
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(hand.clone())
    );
    assert_eq!(ui.read(|s| s.baseline(Scope::User).cloned()), Some(hand));
}

/// U21p13c (a, b): a workspace switch during a User-scope save. The
/// switch's read isn't forced, so it leaves the dirty draft and its
/// baseline alone (page.tsx:134) while the page takes the file it read.
/// The user file is the same one from every workspace, so the save failing
/// after the switch keeps the draft dirty for a retry (TS: `onSave` changes
/// nothing on `false`), and the retry writes from the workspace showing.
#[test]
fn a_user_save_that_fails_after_a_workspace_switch_keeps_the_draft() {
    let mut app = app();
    // The user file as the switch's read finds it: edited by hand meanwhile.
    let hand = json!({ "model": "haiku", "effortLevel": "low", "theme": "dark" });
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, user_file()),
        (Scope::User, W2_ROOT, hand.clone()),
    ]);
    let mut ui = open(&mut app, data.clone());
    data.fail.store(true, Ordering::SeqCst);
    data.save_hold.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.pick_effort(3);
    let edited = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    ui.click("save-draft");

    // (a) The switch's read lands under the save and re-seeds nothing.
    ui.switch_workspace(W2);
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W2_ROOT);
    assert!(data.reads().contains(&(Scope::User, W2_ROOT.to_owned())));
    assert!(ui.saving());
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(hand.clone())
    );
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(edited.clone())
    );
    assert!(ui.dirty(Scope::User));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );

    // (b) The save fails: still dirty, and Save can be retried.
    data.release_saves();
    ui.settle();
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), Some(edited));
    assert!(ui.dirty(Scope::User));
    assert!(ui.read(|s| s.can_save()));

    // The retry sends the edit against the baseline, from the workspace
    // showing; the hand edit survives, and the read-back re-seeds.
    data.fail.store(false, Ordering::SeqCst);
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W2_ROOT.to_owned(),
            patch(json!({ "effortLevel": "high" }), &[])
        )]
    );
    assert_eq!(ui.notice(), None);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.dirty(Scope::User));
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(json!({ "model": "haiku", "effortLevel": "high", "theme": "dark" }))
    );
}

/// U21p13c (c): a save with nothing to send (`save` returns `true` before
/// any request, useSettings.ts:67) makes what it would have sent the
/// baseline and clears `dirty` (page.tsx:171-174), and leaves the draft as
/// edited: a blank model-picker row stays in it, though the save leaves it
/// out (`dropBlankModelPickerRows(draft)`, page.tsx:165). Nothing is read.
#[test]
fn a_save_with_nothing_to_send_keeps_the_draft_as_edited() {
    let mut app = app();
    let mut file = user_file();
    file["modelPicker"] = json!({ "options": [{ "model": "claude-opus-4-8" }] });
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, file.clone())]);
    let mut ui = open(&mut app, data.clone());
    let reads = data.reads().len();
    let blank = json!({ "options": [{ "model": "claude-opus-4-8" }, { "model": "  " }] });
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.save_setting(Scope::User, "modelPicker", blank.clone(), cx)
        })
    });
    ui.settle();
    assert!(data.patches().is_empty());
    assert_eq!(data.reads().len(), reads, "nothing is read");
    assert_eq!(ui.draft_key(Scope::User, "modelPicker"), Some(blank));
    assert!(!ui.dirty(Scope::User));
    assert!(!ui.read(|s| s.can_save()));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(file.clone())
    );
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(file));
}

/// U21p13e: a save that lands clears `dirty` only while the draft is still
/// the one it saved (`onSave` compares the draft it started from with the
/// page's, `settingsSaveLanding`), so an edit made while it was in flight
/// stays an unsaved edit and the read-back, which differs from the last
/// read, doesn't re-seed over it (page.tsx:134). What the save wrote is the
/// baseline, so the next save sends only the newer edit.
#[test]
fn an_edit_made_while_a_save_is_in_flight_survives_its_read_back() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.save_hold.store(true, Ordering::SeqCst);
    ui.query("thinking & effort");
    ui.pick_effort(3);
    ui.click("save-draft");
    ui.click("catalog-alwaysThinkingEnabled");
    ui.click("catalog-alwaysThinkingEnabled-1");
    assert_eq!(
        ui.draft_key(Scope::User, "alwaysThinkingEnabled"),
        Some(json!(true))
    );
    assert!(ui.dirty(Scope::User));
    assert!(!ui.read(|s| s.can_save()), "Save is off while saving");

    data.release_saves();
    ui.settle();
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "effortLevel": "high" }), &[])
        )]
    );
    let written = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(written.clone())
    );
    assert!(ui.dirty(Scope::User));
    assert!(ui.read(|s| s.can_save()));
    assert_eq!(
        ui.draft_key(Scope::User, "alwaysThinkingEnabled"),
        Some(json!(true))
    );
    assert_eq!(ui.read(|s| s.baseline(Scope::User).cloned()), Some(written));

    ui.click("save-draft");
    assert_eq!(
        data.patches()[1],
        (
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "alwaysThinkingEnabled": true }), &[])
        )
    );
    assert!(!ui.dirty(Scope::User));
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
}

/// U21p13e in Raw JSON: text typed while the save is in flight is an
/// unsaved edit too (`onSave` compares the Raw JSON text it started from,
/// `rawDraft`), so the read-back keeps it and Save sends it next.
#[test]
fn raw_json_typed_while_a_save_is_in_flight_survives_its_read_back() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    data.save_hold.store(true, Ordering::SeqCst);
    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", r#"{ "model": "haiku" }"#);
    ui.click("save-draft");
    assert!(ui.saving());
    ui.retype("settings-raw-textarea", r#"{ "model": "sonnet" }"#);

    data.release_saves();
    ui.settle();
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "haiku" }), &["effortLevel", "theme"])
        )]
    );
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(json!({ "model": "haiku" }))
    );
    assert!(ui.dirty(Scope::User));
    assert_eq!(ui.raw_text(Scope::User), r#"{ "model": "sonnet" }"#);

    ui.click("save-draft");
    assert_eq!(
        data.patches()[1],
        (
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "sonnet" }), &[])
        )
    );
    assert!(!ui.dirty(Scope::User));
}

/// U21p13b: the scope bar names the active scope's file as the last good
/// read reported it (`{active?.path ?? "—"}`, page.tsx:377-379): "—" until
/// a read reports one, kept through a failed read; mono 10px muted text
/// 16px right of the Local tab (`gap-2` and `ml-2`), centred on the tabs.
#[test]
fn the_scope_bar_names_the_active_scopes_file() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    assert_eq!(ui.drawn_text("settings-scope-path"), "\u{2014}");

    let project = format!("{W1_ROOT}/.claude/settings.json");
    *data.paths.lock().unwrap() = vec![
        (Scope::User, USER_PATH.to_owned()),
        (Scope::Project, project.clone()),
    ];
    ui.click("settings-refresh");
    assert_eq!(ui.drawn_text("settings-scope-path"), USER_PATH);
    assert_eq!(ui.read(|s| s.scope_path()), USER_PATH);
    let local = ui.bounds("scope-tab-local");
    let path = ui.bounds("settings-scope-path");
    assert_eq!(f32::from(path.left() - local.right()), 16.);
    assert!((f32::from(path.center().y - local.center().y)).abs() < 1.);
    ui.click("scope-tab-project");
    assert_eq!(ui.drawn_text("settings-scope-path"), project);
    // No path reported for Local.
    ui.click("scope-tab-local");
    assert_eq!(ui.drawn_text("settings-scope-path"), "\u{2014}");

    // A failed read keeps the paths the last good one reported.
    ui.click("scope-tab-user");
    data.paths.lock().unwrap().clear();
    *data.read_fail.lock().unwrap() = Some("Failed to fetch".to_owned());
    ui.click("settings-refresh");
    assert!(ui.read(|s| s.read_error().is_some()));
    assert_eq!(ui.drawn_text("settings-scope-path"), USER_PATH);
}

/// U21p13b: a long path is cut at the page's edge (`truncate`), the tabs
/// keep their width.
#[test]
fn a_long_scope_path_is_truncated() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    *data.paths.lock().unwrap() = vec![(Scope::User, format!("/{}", "deep/".repeat(400)))];
    let mut ui = open(&mut app, data.clone());
    let path = ui.bounds("settings-scope-path");
    let screen = ui.bounds("screen");
    assert!(path.right() <= screen.right(), "{path:?} inside {screen:?}");
    let user = ui.bounds("scope-tab-user");
    let local = ui.bounds("scope-tab-local");
    assert!(f32::from(user.size.width) > 40.);
    assert_eq!(f32::from(path.left() - local.right()), 16.);
}

/// U21p13b: an override note names the overriding file as the read
/// reported it (`settingOverriddenBy(key, scope, settings.scopes)`,
/// page.tsx:104), not a path guessed from the workspace: from its
/// `.claude` folder on, a Windows path's backslashes and all.
#[test]
fn an_override_note_names_the_file_the_read_reported() {
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, json!({ "model": "opus" })),
        (Scope::Project, W1_ROOT, json!({ "model": "sonnet" })),
    ]);
    *data.paths.lock().unwrap() = vec![(
        Scope::Project,
        r"C:\Users\me\claudius\.claude\settings.json".to_owned(),
    )];
    let mut ui = open(&mut app, data.clone());
    ui.reveal("setting-override-model");
    assert_eq!(
        ui.drawn_text("setting-override-model"),
        r"Project (.claude\settings.json) takes precedence"
    );
}

#[test]
fn a_save_is_the_next_baseline_while_its_read_back_is_pending() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    ui.query("thinking & effort");
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    data.hold.store(true, Ordering::SeqCst);
    ui.click("save-draft");
    // The read-back hasn't landed; a new edit starts from the saved file.
    ui.click("catalog-alwaysThinkingEnabled");
    ui.click("catalog-alwaysThinkingEnabled-1");
    data.release();
    ui.settle();
    ui.click("save-draft");
    let sent: Vec<SettingsPatch> = data.patches().into_iter().map(|p| p.2).collect();
    assert_eq!(
        sent,
        vec![
            patch(json!({ "effortLevel": "high" }), &[]),
            patch(json!({ "alwaysThinkingEnabled": true }), &[]),
        ]
    );
}

#[test]
fn a_read_for_a_workspace_the_page_left_is_dropped() {
    const W1: &str = "wks_3f2a9c81d0e4";
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::Project, W1_ROOT, json!({ "effortLevel": "low" })),
        (Scope::Project, W2_ROOT, json!({ "effortLevel": "max" })),
    ]);
    let mut ui = open(&mut app, data.clone());
    let shell = ui.shell.clone();
    data.hold.store(true, Ordering::SeqCst);
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_workspace(W2))));
    ui.settle();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_workspace(W1))));
    ui.settle();
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W1_ROOT);
    // W1's reads answer first, then W2's late ones: those are dropped.
    data.release();
    ui.settle();
    assert_eq!(
        ui.read(|s| s.saved(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "low" }))
    );
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "low" }))
    );
}

// ---- U21p13f: a scope-tab switch re-seeds -----------------------------------

/// The Project file of the scope-switch tests.
fn project_file() -> Value {
    json!({ "outputStyle": "Explanatory" })
}

/// U21p13f: another scope tab re-seeds the page whatever it holds
/// (`scopeChanged`, page.tsx:132-141): the edit on the tab left is gone
/// with its `dirty`, its baseline is the file as read, and coming back
/// shows the file, Save off. An edit on the tab shown goes the same way.
/// The query stays.
#[test]
fn a_scope_switch_drops_the_unsaved_edit_of_the_tab_left() {
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, user_file()),
        (Scope::Project, W1_ROOT, project_file()),
    ]);
    let mut ui = open(&mut app, data.clone());
    ui.query("effortlevel");
    ui.pick_effort(3);
    assert!(ui.dirty(Scope::User));
    assert!(ui.read(|s| s.can_save()));

    ui.click("scope-tab-project");
    assert_eq!(ui.read(SettingsScreen::active_scope), Scope::Project);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.dirty(Scope::User));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );
    assert!(!ui.dirty(Scope::Project));
    assert!(!ui.read(|s| s.can_save()), "Save is off on the tab shown");
    assert_eq!(ui.read(|s| s.query().to_owned()), "effortlevel");

    ui.pick_effort(2);
    assert!(ui.dirty(Scope::Project));
    ui.click("scope-tab-user");
    assert_eq!(ui.read(|s| s.draft(Scope::Project).cloned()), None);
    assert!(!ui.dirty(Scope::Project));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(project_file())
    );
    // The form shows the user file as read, with nothing to save.
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.read(|s| s.can_save()));
    assert!(data.patches().is_empty());
}

/// U21p13f: text typed in a field but not yet entered goes with the edit
/// (the TS input writes the draft on each keystroke, so the re-seed drops
/// it): coming back, the field holds the file's value again.
#[test]
fn a_scope_switch_drops_text_typed_but_not_entered() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("cleanupperiod");
    ui.type_in("catalog-input-catalog:cleanupPeriodDays", "45");
    ui.click("scope-tab-project");
    ui.click("scope-tab-user");
    ui.click("catalog-input-catalog:cleanupPeriodDays");
    ui.enter();
    assert_eq!(ui.draft_key(Scope::User, "cleanupPeriodDays"), None);
}

/// U21p13f: in Raw JSON mode the switch re-seeds the text
/// (`setRawDraft(JSON.stringify(settings, null, 2))`, page.tsx:137) and
/// clears the refusal under it (`setRawError(null)`, :138); the mode stays.
#[test]
fn a_scope_switch_reseeds_the_raw_json_text_and_clears_its_refusal() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.click("settings-mode-toggle");
    let seeded = ui.raw_text(Scope::User);
    ui.retype("settings-raw-textarea", "{ nope");
    ui.click("save-draft");
    assert!(ui.read(|s| s.raw_error(Scope::User).is_some()));
    assert!(ui.drawn("settings-raw-error"));
    assert!(ui.dirty(Scope::User));

    ui.click("scope-tab-project");
    assert!(ui.read(SettingsScreen::showing_raw));
    assert!(!ui.drawn("settings-raw-error"));
    assert_eq!(
        ui.raw_text(Scope::Project),
        "{\n  \"outputStyle\": \"Explanatory\"\n}"
    );
    ui.click("scope-tab-user");
    assert!(ui.read(SettingsScreen::showing_raw));
    assert_eq!(ui.raw_text(Scope::User), seeded);
    assert_eq!(
        ui.read(|s| s.raw_error(Scope::User).map(str::to_owned)),
        None
    );
    assert!(!ui.drawn("settings-raw-error"));
    assert!(!ui.dirty(Scope::User));
    assert!(!ui.read(|s| s.can_save()));
}

/// U21p13f: the tab already showing changes nothing (`setScope` to the
/// same scope keeps `activeKey`, page.tsx:131): the edit and the typed Raw
/// JSON stay, and Save with them.
#[test]
fn clicking_the_tab_showing_keeps_the_edit() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("scope-tab-user");
    assert!(ui.dirty(Scope::User));
    assert_eq!(
        ui.draft_key(Scope::User, "effortLevel"),
        Some(json!("high"))
    );
    assert!(ui.read(|s| s.can_save()));

    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", "{}");
    ui.click("scope-tab-user");
    assert_eq!(ui.raw_text(Scope::User), "{}");
    assert!(ui.dirty(Scope::User));
}

/// U21p13f: what isn't the scope's draft stays through a switch: the
/// save-error strip (`useSettings`' `saveError`) and the Environment add
/// row's KEY and value (`EnvEditor`'s own state: it isn't keyed by scope,
/// page.tsx:864), which "Add" then puts in the tab shown.
#[test]
fn a_scope_switch_keeps_the_strip_and_the_env_add_row() {
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, user_file()),
        (Scope::Project, W1_ROOT, project_file()),
    ]);
    let mut ui = open(&mut app, data.clone());
    data.fail.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("save-draft");
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    ui.query("environment");
    ui.type_in("env-new-key", "FOO");
    ui.type_in("env-new-value", "bar");

    ui.click("scope-tab-project");
    assert_eq!(ui.notice().as_deref(), Some("disk full"));
    assert!(ui.drawn("settings-save-error"));
    ui.click("env-add");
    assert_eq!(
        ui.read(|s| s.draft(Scope::Project).cloned()),
        Some(json!({ "outputStyle": "Explanatory", "env": { "FOO": "bar" } }))
    );
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
}

/// U21p13f: a save still in flight when the tab changes lands on the scope
/// it saved, and Save reads "Saving…" on the tab shown meanwhile (the
/// page's one `saving`). The tab shown is left alone: its edit stays
/// unsaved and its next save diffs against its own file (the TS's `onSave`
/// applies the landing only while the saved tab still shows, U21p13j).
#[test]
fn a_save_landing_after_a_switch_leaves_the_tab_shown_alone() {
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, user_file()),
        (Scope::Project, W1_ROOT, project_file()),
    ]);
    let mut ui = open(&mut app, data.clone());
    data.save_hold.store(true, Ordering::SeqCst);
    ui.query("effortlevel");
    ui.pick_effort(3);
    ui.click("save-draft");
    ui.click("scope-tab-project");
    assert!(ui.saving());
    ui.pick_effort(2);
    assert!(!ui.read(|s| s.can_save()), "Save is off while saving");

    data.release_saves();
    ui.settle();
    assert!(!ui.saving());
    assert!(ui.dirty(Scope::Project));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(project_file())
    );
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![
            (
                Scope::User,
                W1_ROOT.to_owned(),
                patch(json!({ "effortLevel": "high" }), &[])
            ),
            (
                Scope::Project,
                W1_ROOT.to_owned(),
                patch(json!({ "effortLevel": "medium" }), &[])
            ),
        ]
    );
}

// ---- U21p13h: the Environment add row ---------------------------------------

impl Ui {
    /// How wide `text` shapes in the window's text style at `size` px.
    fn shaped(&mut self, size: f32, text: &str) -> f32 {
        let text: gpui::SharedString = text.to_owned().into();
        self.cx.update(|window, _| {
            let style = window.text_style();
            let run = style.to_run(text.len());
            f32::from(
                window
                    .text_system()
                    .shape_line(text.clone(), px(size), &[run], None)
                    .width,
            )
        })
    }
}

/// U21p13h (a): Enter in the add row's KEY or value box does nothing (the
/// TS inputs have no Enter handler, page.tsx:1039-1050): the draft stays
/// as read and the text stays in the boxes for "Add". Natively it used to
/// write a top-level `env.__new_key` / `env.__new_value` key.
#[test]
fn enter_in_the_env_add_row_writes_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("environment");
    ui.type_in("env-new-key", "FOO");
    ui.enter();
    ui.type_in("env-new-value", "bar");
    ui.enter();
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(!ui.dirty(Scope::User));
    ui.click("env-add");
    assert_eq!(
        ui.draft_key(Scope::User, "env"),
        Some(json!({ "FOO": "bar" }))
    );
}

/// U21p13h (c): "Add" trims the KEY and keeps the value as typed
/// (`onChange({ ...value, [k.trim()]: v })`, page.tsx:1056).
#[test]
fn env_add_trims_the_key_but_not_the_value() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("environment");
    ui.type_in("env-new-key", "  FOO ");
    ui.type_in("env-new-value", " bar  ");
    ui.click("env-add");
    assert_eq!(
        ui.draft_key(Scope::User, "env"),
        Some(json!({ "FOO": " bar  " }))
    );
}

/// U21p13h (d): `EnvEditor` isn't keyed (page.tsx:864), so its KEY and
/// value outlive a re-seed: a Refresh over a changed file drops the draft,
/// not the add row's text, which "Add" then puts in the file as read.
#[test]
fn the_env_add_row_keeps_its_text_through_a_reseed() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    ui.query("environment");
    ui.type_in("env-new-key", "FOO");
    ui.type_in("env-new-value", "bar");
    let hand = json!({ "model": "haiku" });
    data.write(Scope::User, W1_ROOT, hand.clone());
    ui.click("settings-refresh");
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(hand));
    ui.click("env-add");
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(json!({ "model": "haiku", "env": { "FOO": "bar" } }))
    );
}

/// U21p13h (d): the section unmounts when a search hides it or Raw JSON
/// replaces the form (`sEnv`, page.tsx:862), and its text goes with it:
/// shown again, the row is empty and "Add" does nothing.
#[test]
fn hiding_the_environment_section_drops_the_add_rows_text() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("environment");
    ui.type_in("env-new-key", "FOO");
    ui.type_in("env-new-value", "bar");
    ui.query("effortlevel");
    assert!(!ui.drawn("env-new-key"));
    ui.query("environment");
    ui.click("env-add");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);

    ui.type_in("env-new-key", "BAZ");
    ui.click("settings-mode-toggle");
    ui.click("settings-mode-toggle");
    ui.click("env-add");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
}

/// U21p13h (e): "Add" is `px-2 py-1` (page.tsx:1062), 8 px each side of its
/// label (Chromium: 36.14 px for its 20.14 px label at 11 px Geist); the
/// row is `flex gap-2` with no `items-center` (:1037), so it stretches
/// "Add" to the boxes' height, its label centred as a `<button>`'s.
#[test]
fn env_add_is_px_2_and_as_tall_as_the_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("environment");
    let add = ui.bounds("env-add");
    let key = ui.bounds("env-new-key");
    let label = ui.shaped(11., "Add");
    let padding = f32::from(add.size.width) - label;
    assert!(
        (padding - 16.).abs() <= 1.,
        "8 px each side: {} - {label} = {padding}",
        f32::from(add.size.width)
    );
    assert_eq!(add.top(), key.top());
    assert_eq!(add.size.height, key.size.height);
    // U21p13l: the boxes are the TS's 26.5 px (`py-1`, the 1.5 line of
    // `text-[11px]`), so "Add" is too (Chromium: 26.5 px).
    assert_eq!(f32::from(add.size.height), 26.5);
}

/// An environment variable whose name starts with `__` edits on Enter like
/// any other (the add row's old editor keys, `env.__new_key`, used to send
/// it to a top-level `env.__<name>` key).
#[test]
fn a_double_underscore_variable_edits_its_value() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(json!({ "env": { "__X": "1" } })));
    ui.query("environment");
    ui.retype("env-value-0", "2");
    ui.enter();
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(json!({ "env": { "__X": "2" } }))
    );
}

// ---- U21p13m: "Other" and the auto-compact field follow the re-seeds --------

/// U21p13m: "Other" and the auto-compact field are keyed by the scope and
/// `seedGen` (page.tsx:852, :898), which only a re-seed bumps, so a read of
/// the tab showing that differs but that an edit keeps from re-seeding
/// leaves what they hold: the JSON row's text and error, the add row's name
/// and type, and the auto-compact inputs' text (top-level and the add
/// row's), as a read of another scope does. A read that re-seeds (a Refresh
/// over a changed file with no edit since) drops it all with the draft.
/// "Other"'s text row keeps what was typed either way until then (the TS
/// row shows the draft, which holds it).
#[test]
fn a_changed_read_over_an_edit_keeps_what_other_and_the_auto_compact_field_hold() {
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, other_file()),
        (Scope::Project, W1_ROOT, project_file()),
    ]);
    let mut ui = open(&mut app, data.clone());
    // A Refresh's reads, with an edit made while they're out: it cancels
    // the Refresh's forced re-seed (page.tsx:191), so only `dirty` decides.
    let refresh_over_an_edit = |ui: &mut Ui| {
        data.hold.store(true, Ordering::SeqCst);
        ui.click("settings-refresh");
        ui.click("other-toggle-customFlag");
        data.release();
        ui.settle();
        assert!(ui.dirty(Scope::User));
    };
    ui.retype("other-json-customObj", "{");
    ui.retype("other-new-key", "newKey");
    ui.click("other-new-type");
    ui.click("other-new-type-number");
    ui.retype("other-input-customStr", "typed");
    ui.type_in("catalog-input-acw:top", "abc");
    ui.type_in("catalog-input-acw:new-model", "claude-opus-4-8");
    ui.type_in("catalog-input-acw:new-window", "abc");
    let kept = |ui: &mut Ui, how: &str| {
        assert!(
            ui.read(|s| s.other_json_error(Scope::User, "customObj").is_some()),
            "{how}: the JSON row's error"
        );
        assert!(ui.drawn("other-json-error-customObj"), "{how}");
        assert_eq!(
            ui.read(|s| s.new_key_type(Scope::User)),
            NewKeyType::Number,
            "{how}: the add row's type"
        );
        assert!(ui.drawn("auto-compact-window-top-warning"), "{how}");
        assert!(ui.drawn("auto-compact-window-new-warning"), "{how}");
    };
    kept(&mut ui, "typed");

    // Only the project file changed.
    data.write(
        Scope::Project,
        W1_ROOT,
        json!({ "outputStyle": "Learning" }),
    );
    refresh_over_an_edit(&mut ui);
    kept(&mut ui, "a project read");

    // The user file changed, but the edit keeps it from re-seeding: the
    // draft keeps the edit, and both keep what they hold.
    let mut hand = other_file();
    hand["customNew"] = json!(1);
    data.write(Scope::User, W1_ROOT, hand.clone());
    refresh_over_an_edit(&mut ui);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(hand.clone())
    );
    assert_eq!(ui.draft_key(Scope::User, "customFlag"), Some(json!(true)));
    assert_eq!(ui.draft_key(Scope::User, "customNew"), None);
    kept(&mut ui, "a user read over the edit");
    // The add rows still hold their text: "Add key" adds the number
    // `newKey`, and the per-model "+" takes the model typed.
    ui.click("other-add-key");
    assert_eq!(ui.draft_key(Scope::User, "newKey"), Some(json!(0)));
    ui.retype("catalog-input-acw:new-window", "200k");
    ui.click("auto-compact-window-add");
    assert_eq!(
        ui.draft_key(Scope::User, "modelSettings"),
        Some(json!({ "claude-opus-4-8": { "autoCompactWindow": 200000 } }))
    );
    // The text row still holds what was typed.
    ui.click("other-input-customStr");
    ui.enter();
    assert_eq!(ui.draft_key(Scope::User, "customStr"), Some(json!("typed")));

    // A Refresh over a changed file with no edit since re-seeds: the draft
    // goes, and "Other" and the auto-compact field start from the file.
    assert!(ui.drawn("other-json-error-customObj"));
    assert!(ui.drawn("auto-compact-window-top-warning"));
    let mut again = hand;
    again["customNew"] = json!(2);
    data.write(Scope::User, W1_ROOT, again.clone());
    ui.click("settings-refresh");
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(again));
    assert!(!ui.dirty(Scope::User));
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(
        ui.read(|s| s
            .other_json_error(Scope::User, "customObj")
            .map(str::to_owned)),
        None
    );
    assert!(!ui.drawn("other-json-error-customObj"));
    assert!(!ui.drawn("auto-compact-window-top-warning"));
}

// ---- U21p13k: "Other" and the auto-compact field unmount when hidden --------

/// U21p13k: "Other" (`{sOther && …}`, page.tsx:893) and the auto-compact
/// field (its catalog row, :846) unmount when a search or Raw JSON hides
/// them (both are form-only, :587), and what they hold of their own goes
/// with them, as the Environment add row's text does (U21p13h): the JSON
/// row's text and error, the add row's name and type, and the auto-compact
/// inputs' text (top-level, a per-model row's, the add row's). Shown again,
/// they start from the draft. Natively they used to keep it all.
#[test]
fn hiding_other_and_the_auto_compact_field_drops_what_they_hold() {
    let mut app = app();
    let mut file = other_file();
    file["modelSettings"] = json!({ "claude-opus-4-8": { "autoCompactWindow": 200000 } });
    let mut ui = open(&mut app, fixture(file));
    let type_all = |ui: &mut Ui| {
        ui.retype("other-json-customObj", "{");
        ui.retype("other-new-key", "newKey");
        ui.click("other-new-type");
        ui.click("other-new-type-number");
        ui.retype("catalog-input-acw:top", "abc");
        ui.retype("catalog-input-acw:model:claude-opus-4-8", "abc");
        ui.retype("catalog-input-acw:new-model", "claude-sonnet-4-6");
        ui.retype("catalog-input-acw:new-window", "abc");
        assert!(ui.read(|s| s.other_json_error(Scope::User, "customObj").is_some()));
        assert_eq!(ui.read(|s| s.new_key_type(Scope::User)), NewKeyType::Number);
        for note in [
            "auto-compact-window-top-warning",
            "auto-compact-window-model-warning",
            "auto-compact-window-new-warning",
        ] {
            assert!(ui.drawn(note), "{note}");
        }
    };
    let dropped = |ui: &mut Ui, how: &str| {
        assert_eq!(
            ui.read(|s| s
                .other_json_error(Scope::User, "customObj")
                .map(str::to_owned)),
            None,
            "{how}: the JSON row's error"
        );
        assert!(!ui.drawn("other-json-error-customObj"), "{how}");
        assert_eq!(
            ui.read(|s| s.new_key_type(Scope::User)),
            NewKeyType::String,
            "{how}: the add row's type"
        );
        for note in [
            "auto-compact-window-top-warning",
            "auto-compact-window-model-warning",
            "auto-compact-window-new-warning",
        ] {
            assert!(!ui.drawn(note), "{how}: {note}");
        }
        // The add rows are empty: "Add key" and the per-model "+" add nothing.
        ui.click("other-add-key");
        ui.retype("catalog-input-acw:new-window", "200k");
        ui.click("auto-compact-window-add");
        assert_eq!(
            ui.read(|s| s.draft(Scope::User).cloned()),
            None,
            "{how}: nothing typed reached the draft"
        );
    };

    type_all(&mut ui);
    ui.query("effortlevel");
    assert!(!ui.drawn("other-add-row") && !ui.drawn("catalog-input-acw:top"));
    ui.query("");
    dropped(&mut ui, "a search");

    type_all(&mut ui);
    ui.click("settings-mode-toggle");
    ui.click("settings-mode-toggle");
    dropped(&mut ui, "Raw JSON");
}

// ---- following the active workspace -----------------------------------------

#[test]
fn project_and_local_follow_the_active_workspace() {
    const W1: &str = "wks_3f2a9c81d0e4";
    let mut app = app();
    let data = PerCwd::with(&[
        (Scope::User, W1_ROOT, json!({ "model": "opus" })),
        (Scope::User, W2_ROOT, json!({ "model": "opus" })),
        (Scope::Project, W1_ROOT, json!({ "effortLevel": "low" })),
        (Scope::Project, W2_ROOT, json!({ "effortLevel": "max" })),
    ]);
    let mut ui = open(&mut app, data.clone());
    // The launch dir isn't a workspace: the page reads it only until the
    // workspaces arrive (never `""`), then the active one.
    let reads = data.reads();
    assert_eq!(reads[0], (Scope::User, "/launch/dir".to_owned()));
    assert!(reads.iter().all(|(_, cwd)| !cwd.is_empty()), "{reads:?}");
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W1_ROOT);
    assert!(data.reads().contains(&(Scope::Project, W1_ROOT.to_owned())));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "low" }))
    );

    // An unsaved user edit stays through the switch: the user file is the
    // same one from every workspace.
    ui.query("effortlevel");
    ui.pick_effort(2);
    ui.switch_workspace(W2);
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W2_ROOT);
    assert!(data.reads().contains(&(Scope::Project, W2_ROOT.to_owned())));
    assert!(data.reads().contains(&(Scope::Local, W2_ROOT.to_owned())));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "max" }))
    );
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(json!({ "model": "opus", "effortLevel": "medium" }))
    );

    // U21p13f: the Project tab drops it (page.tsx:132-141). An unsaved
    // project edit is the other workspace's once it switches: it's gone.
    ui.show(Scope::Project);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    ui.pick_effort(3);
    assert!(ui.read(|s| s.draft(Scope::Project).is_some()));
    ui.switch_workspace(W1);
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W1_ROOT);
    assert_eq!(ui.read(|s| s.draft(Scope::Project).cloned()), None);
    assert_eq!(
        ui.read(|s| s.baseline(Scope::Project).cloned()),
        Some(json!({ "effortLevel": "low" }))
    );

    // A project save now lands in the new workspace's file.
    ui.pick_effort(2);
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::Project,
            W1_ROOT.to_owned(),
            patch(json!({ "effortLevel": "medium" }), &[])
        )]
    );
}

/// U21p13g: a workspace switch on the Project tab drops what "Other"
/// holds there with the draft (the TS re-seeds the tab and bumps
/// `seedGen`, remounting `<OtherEditor>`): the JSON row's text and error
/// and the add row's type go at once, before the new workspace's read
/// lands, and the tab then shows that workspace's file.
#[test]
fn a_workspace_switch_drops_what_other_holds_on_the_project_tab() {
    let mut app = app();
    let w1 = json!({ "customFlag": true, "customObj": { "a": 1 } });
    let w2 = json!({ "customObj": { "b": 2 } });
    let data = PerCwd::with(&[
        (Scope::Project, W1_ROOT, w1),
        (Scope::Project, W2_ROOT, w2.clone()),
    ]);
    let mut ui = open(&mut app, data.clone());
    ui.show(Scope::Project);
    ui.click("other-toggle-customFlag");
    ui.retype("other-json-customObj", "{");
    ui.click("other-new-type");
    ui.click("other-new-type-number");
    assert!(ui.dirty(Scope::Project));
    assert!(ui.read(|s| s.other_json_error(Scope::Project, "customObj").is_some()));

    // The switch, with the new workspace's read still out.
    data.hold.store(true, Ordering::SeqCst);
    ui.switch_workspace(W2);
    assert_eq!(ui.read(|s| s.cwd().to_owned()), W2_ROOT);
    assert_eq!(ui.read(|s| s.draft(Scope::Project).cloned()), None);
    assert!(!ui.dirty(Scope::Project));
    assert_eq!(
        ui.read(|s| s
            .other_json_error(Scope::Project, "customObj")
            .map(str::to_owned)),
        None
    );
    assert_eq!(
        ui.read(|s| s.new_key_type(Scope::Project)),
        NewKeyType::String
    );

    data.release();
    ui.settle();
    assert_eq!(ui.read(|s| s.saved(Scope::Project).cloned()), Some(w2));
    assert!(!ui.read(|s| s.can_save()));
    assert!(!ui.drawn("other-json-error-customObj"));
    assert!(data.patches().is_empty());
}

// ---- backup & restore -------------------------------------------------------

fn ws(id: &str, name: &str, root: &str) -> Value {
    json!({ "id": id, "name": name, "rootPath": root })
}

fn paused_missing_root() -> Value {
    json!({
        "state": "paused", "importId": "imp-1", "processed": 1, "total": 3,
        "pause": { "kind": "missing_root", "wsIndex": 1,
                   "workspace": ws("wks_a1", "claudius", "/Users/old/claudius") },
        "log": [{ "workspaceId": "wks_z9", "action": "created" }],
    })
}

fn paused_collision() -> Value {
    json!({
        "state": "paused", "importId": "imp-1", "processed": 2, "total": 3,
        "pause": { "kind": "path_collision", "wsIndex": 2,
                   "incoming": ws("wks_new", "Laptop", "/Users/me/x"),
                   "existing": ws("wks_old", "x", "/Users/me/x") },
        "log": [],
    })
}

fn done() -> Value {
    json!({
        "state": "done", "importId": "imp-1", "processed": 3, "total": 3,
        "log": [
            { "workspaceId": "wks_z9", "action": "created" },
            { "workspaceId": "wks_a1", "action": "healed", "note": "rootPath rewritten to /new" },
            { "workspaceId": "wks_new", "action": "renamed" },
        ],
    })
}

/// GF246: a second backup of the day is a second file. GF877: a press while
/// one is written starts none.
#[test]
fn two_backups_of_a_day_are_two_files() {
    let mut app = app();
    let dir = tempfile::tempdir().unwrap();
    let data = Arc::new(FixtureSettingsData::new(HashMap::new()));
    let mut ui = open(&mut app, data);
    ui.query("backup");
    let screen = ui.screen.clone();
    let to = dir.path().join("Downloads");
    let at = to.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.set_downloads_dir(at);
            s.export_backup(cx);
            s.export_backup(cx);
        })
    });
    ui.settle();
    let files = || {
        let mut names: Vec<String> = std::fs::read_dir(&to)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_by_key(String::len);
        names
    };
    let one = files();
    assert_eq!(one.len(), 1, "{one:?}");
    let day = one[0].strip_prefix("claudius-backup-").unwrap();
    std::fs::write(to.join(&one[0]), "the first").unwrap();
    ui.click("backup-export");
    let day = day.strip_suffix(".json").unwrap();
    assert_eq!(
        files(),
        [one[0].clone(), format!("claudius-backup-{day} (1).json")]
    );
    assert_eq!(
        std::fs::read_to_string(to.join(&one[0])).unwrap(),
        "the first"
    );
}

/// GF202: the page may ask about another workspace by the time a folder is
/// chosen.
#[test]
fn a_folder_chosen_for_one_workspace_isnt_another_s() {
    let mut app = app();
    let data = Arc::new(FixtureSettingsData::new(HashMap::new()).with_import(vec![
        paused_missing_root(),
        paused_collision(),
        done(),
    ]));
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    ui.click("import-heal-pick");
    let picker = ui.read(|s| s.import_folder_picker()).expect("open");
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    assert!(ui.drawn("import-collision-overwrite"));
    assert!(!ui.drawn("dir-picker"), "it went with its question");
    ui.cx
        .update(|_, cx| picker.update(cx, |_, cx| cx.emit(PickerEvent::Pick("/srv/me".into()))));
    ui.settle();
    assert_eq!(data.resolved(), vec![]);
}

#[test]
fn choose_file_posts_the_file_and_the_dialog_walks_the_pauses() {
    let mut app = app();
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("claudius-backup.json");
    std::fs::write(&bundle, "{\"version\":1}").unwrap();
    let data = Arc::new(FixtureSettingsData::new(HashMap::new()).with_import(vec![
        paused_missing_root(),
        paused_collision(),
        done(),
    ]));
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");

    ui.click("backup-import-pick");
    assert!(ui.cx.did_prompt_for_paths());
    let picked = bundle.clone();
    ui.cx.simulate_path_prompt_response(move |opts| {
        assert!(opts.files && !opts.directories && !opts.multiple);
        Some(vec![picked])
    });
    ui.settle();
    assert_eq!(data.imported(), vec!["{\"version\":1}".to_owned()]);
    assert!(ui.drawn("import-dialog"));
    assert!(ui.drawn("import-heal-pick"));
    assert!(matches!(
        ui.read(|s| s.import_progress().cloned()),
        Some(ImportProgress::Paused { .. })
    ));

    // "Pick new folder…" heals with the folder picked among the server's
    // (GF453), never in this computer's dialog. Escape closes only the picker.
    ui.click("import-heal-pick");
    assert!(!ui.cx.did_prompt_for_paths());
    assert!(ui.drawn("dir-picker"));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("dir-picker") && ui.drawn("import-dialog"));
    ui.click("import-heal-pick");
    let picker = ui.read(|s| s.import_folder_picker()).expect("open");
    ui.cx
        .update(|_, cx| picker.update(cx, |p, cx| p.act(|m| m.load(Some("/srv/me".into())), cx)));
    ui.settle();
    ui.cx
        .update(|_, cx| picker.update(cx, |p, cx| p.pick_current(cx)));
    ui.settle();
    assert!(!ui.drawn("dir-picker"));
    assert_eq!(
        data.resolved(),
        vec![(
            "imp-1".to_owned(),
            1,
            json!({ "kind": "heal", "newRootPath": "/srv/me" })
        )]
    );
    assert!(ui.drawn("import-collision-overwrite"));

    // Rename: the box's text as typed.
    ui.type_in("import-collision-rename-input", "  Laptop copy ");
    ui.click("import-collision-rename");
    assert_eq!(
        data.resolved()[1],
        (
            "imp-1".to_owned(),
            2,
            json!({ "kind": "rename", "newName": "Laptop copy" })
        )
    );
    assert!(ui.drawn("import-counts"));
    assert!(ui.drawn("import-log"));
    ui.click("import-close");
    assert!(!ui.drawn("import-dialog"));
    assert_eq!(ui.read(|s| s.import_progress().cloned()), None);
    assert!(data.cancelled().is_empty());
}

#[test]
fn a_cancelled_pick_posts_nothing() {
    let mut app = app();
    let data = Arc::new(FixtureSettingsData::new(HashMap::new()));
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    ui.click("backup-import-pick");
    ui.cx.simulate_path_prompt_response(|_| None);
    ui.settle();
    assert!(data.imported().is_empty());
    assert!(!ui.drawn("import-dialog"));
}

#[test]
fn skip_overwrite_and_cancel_resolve_the_pause() {
    let mut app = app();
    let data = Arc::new(FixtureSettingsData::new(HashMap::new()).with_import(vec![
        paused_missing_root(),
        paused_collision(),
        paused_collision(),
    ]));
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    ui.click("backup-import-paste-toggle");
    ui.type_in("backup-import-paste-textarea", "  {\"version\":1}  ");
    ui.click("backup-import-paste-submit");
    assert_eq!(data.imported(), vec!["{\"version\":1}".to_owned()]);

    ui.click("import-heal-skip");
    ui.click("import-collision-overwrite");
    assert_eq!(
        data.resolved()
            .into_iter()
            .map(|(_, i, d)| (i, d))
            .collect::<Vec<_>>(),
        vec![
            (1, json!({ "kind": "skip" })),
            (2, json!({ "kind": "overwrite" })),
        ]
    );
    // Still paused: Cancel deletes the import and closes the dialog.
    assert!(ui.drawn("import-cancel"));
    ui.click("import-cancel");
    assert_eq!(data.cancelled(), vec!["imp-1".to_owned()]);
    assert!(!ui.drawn("import-dialog"));
}

#[test]
fn a_failed_import_shows_its_error() {
    let mut app = app();
    let data = Arc::new(
        FixtureSettingsData::new(HashMap::new()).with_import(vec![json!({
            "state": "error", "importId": "imp-2", "error": "bundle version 9 is newer",
            "log": [{ "workspaceId": "wks_z9", "action": "created" }],
        })]),
    );
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    assert!(ui.drawn("import-error-text"));
    assert!(ui.drawn("import-log"));
    // No subtitle of its own: the frame's line says "Claudius"
    // (Overlay.tsx:167, `subtitle ?? "Claudius"`).
    assert!(ui.drawn("import-dialog-subtitle"));
    ui.click("import-dialog-close");
    assert!(!ui.drawn("import-dialog"));
}

#[test]
fn an_unknown_answer_shows_the_red_box() {
    let mut app = app();
    let data = Arc::new(
        FixtureSettingsData::new(HashMap::new()).with_import(vec![json!({ "state": "weird" })]),
    );
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    assert!(ui.drawn("backup-import-error"));
    assert!(!ui.drawn("import-dialog"));
}

/// "Chat size"'s Fit and Auto stay inside the card, its description
/// wrapping beside them (U36: in the shell's shots the description ran
/// past the card's edge and the buttons sat outside it), at the default
/// window and the narrowest.
#[test]
fn the_chat_size_buttons_stay_in_their_card() {
    let mut app = app();
    let mut ui = open(&mut app, Arc::new(FixtureSettingsData::demo()));
    for w in [1280., 800.] {
        ui.cx.simulate_resize(size(px(w), px(3000.)));
        ui.settle();
        let card = ui.cx.debug_bounds("settings-chat-size").unwrap();
        let buttons = ui.cx.debug_bounds("settings-chat-size-buttons").unwrap();
        assert!(
            buttons.right() <= card.right() - px(16.),
            "at {w} px the buttons end at {:?}, the card at {:?}",
            buttons.right(),
            card.right()
        );
        assert!(buttons.size.width > px(0.));
        assert!(card.right() <= px(w));
    }
}

/// U21c2g: `ChatSizeSection.tsx:257,272,290` uses `leading-6 2xl:leading-7`
/// on the sample prompt and `leading-7 2xl:leading-8` on the sample reply.
/// From a 1536 px window (`density::is_2xl`) both step up to match the chat.
#[test]
fn the_chat_size_preview_line_heights_grow_at_the_2xl_breakpoint() {
    let mut app = app();
    let mut ui = open(&mut app, Arc::new(FixtureSettingsData::demo()));
    let mut seen = Vec::new();
    for w in [1535., 1536., 2000.] {
        ui.cx.simulate_resize(size(px(w), px(3000.)));
        ui.settle();
        let prompt = ui
            .cx
            .debug_bounds("settings-chat-size-preview-prompt")
            .expect("chat-size preview prompt");
        let reply = ui
            .cx
            .debug_bounds("settings-chat-size-preview-reply")
            .expect("chat-size preview reply");
        seen.push((prompt.size, reply.size));
    }
    let [below, at, above] = [seen[0], seen[1], seen[2]];
    assert_eq!(at.0.width, below.0.width);
    assert_eq!(at.1.width, below.1.width);
    assert_eq!(below.0.height, px(PROMPT_LEADING));
    assert_eq!(at.0.height, px(PROMPT_LEADING_2XL));
    assert_eq!(below.1.height, px(REPLY_LEADING));
    assert_eq!(at.1.height, px(REPLY_LEADING_2XL));
    assert_eq!(above, at, "every width from 1536 px");
}

/// U21c2h: the Settings page opens with the Chat size the shell read from
/// `localStorage` (`Shell::stored_chat_size`): both sliders' states and their
/// rendered labels reflect saved `claudius.chatColRem` and
/// `claudius.chatTextPx` values independently, together, and after clamping.
#[test]
fn the_chat_size_sliders_open_with_the_saved_values() {
    probe::enable();
    for (saved, want_col, want_text, want_labels) in [
        (&[][..], 60., 17., ["Column width 60rem", "Body text 17px"]),
        (
            &[("claudius.chatColRem", "44")][..],
            44.,
            17.,
            ["Column width 44rem", "Body text 17px"],
        ),
        (
            &[("claudius.chatTextPx", "22")][..],
            60.,
            22.,
            ["Column width 60rem", "Body text 22px"],
        ),
        (
            &[("claudius.chatColRem", "48"), ("claudius.chatTextPx", "20")][..],
            48.,
            20.,
            ["Column width 48rem", "Body text 20px"],
        ),
        (
            &[("claudius.chatColRem", "10"), ("claudius.chatTextPx", "90")][..],
            36.,
            48.,
            ["Column width 36rem", "Body text 48px"],
        ),
    ] {
        let mut app = app();
        let mut store = LocalStore::in_memory();
        for (k, v) in saved {
            store.set(k, v);
        }
        let mut ui = open_with_store(&mut app, Arc::new(FixtureSettingsData::demo()), store);
        ui.reveal("settings-chat-size");
        let (col, text) = ui
            .read(SettingsScreen::chat_sliders)
            .expect("the chat size sliders are drawn");
        let (col_val, text_val) = ui
            .cx
            .read(|cx| (col.read(cx).value().start(), text.read(cx).value().start()));
        assert_eq!(
            (col_val, text_val),
            (want_col, want_text),
            "slider states for {saved:?}"
        );
        let labels: Vec<String> = ui.cx.update(|window, _| {
            probe::sliders(window)
                .iter()
                .map(|s| s.name().unwrap_or_default().to_owned())
                .collect()
        });
        assert_eq!(labels, want_labels, "slider labels for {saved:?}");
    }
}

/// GF110, GF127: each slider writes its own key, so the text slider leaves
/// a Full column; both follow the setting and the window; Fit takes the
/// drawn pane's width.
#[test]
fn the_chat_size_sliders_follow_the_setting_and_write_their_own() {
    use claudius_app::settings::SettingsEvent;

    probe::enable();
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set("claudius.chatColRem", "full");
    let mut ui = open_with_store(&mut app, Arc::new(FixtureSettingsData::demo()), store);
    ui.reveal("settings-chat-size");
    let stored = |ui: &mut Ui, key: &str| {
        let shell = ui.shell.clone();
        ui.cx
            .read(|cx| shell.read(cx).store().get(key).map(str::to_owned))
    };
    let shown = |ui: &mut Ui| {
        let (col, text) = ui.read(SettingsScreen::chat_sliders).expect("the sliders");
        ui.cx.read(|cx| {
            let (col, text) = (col.read(cx), text.read(cx));
            (col.value().start(), col.max_value(), text.value().start())
        })
    };
    // 1440 px is 90 rem: Full parks at the right end.
    assert_eq!(shown(&mut ui), (90., 90., 17.));

    // The text slider, clicked in its middle.
    let text = ui
        .cx
        .update(|window, _| probe::sliders(window)[1].bounds.center());
    ui.cx.simulate_click(text, Modifiers::none());
    ui.settle();
    let px_set = stored(&mut ui, "claudius.chatTextPx").expect("a size");
    assert_eq!(
        stored(&mut ui, "claudius.chatColRem").as_deref(),
        Some("full")
    );
    let text_shown = shown(&mut ui).2;
    assert_eq!(text_shown.to_string(), px_set);

    // The window narrows: the end follows it.
    ui.cx.simulate_resize(size(px(1280.), px(900.)));
    ui.settle();
    assert_eq!(shown(&mut ui), (80., 80., text_shown));

    // Fit: the pane's width in rem.
    ui.click("chat-size-fit");
    let pane = ui.cx.debug_bounds("settings-preview-pane").unwrap();
    let rem = (f32::from(pane.size.width) / 16.).floor().max(36.);
    assert_eq!(
        stored(&mut ui, "claudius.chatColRem"),
        Some(rem.to_string())
    );
    assert_eq!(shown(&mut ui), (rem, 80., text_shown));

    // Auto drops both keys and the thumbs go back.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |_, cx| {
            cx.emit(SettingsEvent::ChatSize {
                col: None,
                text: None,
            })
        })
    });
    ui.settle();
    assert_eq!(stored(&mut ui, "claudius.chatColRem"), None);
    assert_eq!(stored(&mut ui, "claudius.chatTextPx"), None);
    assert_eq!(shown(&mut ui), (60., 80., 17.));
}

// ---- U29a: the header's Refresh, Raw JSON ⇄ Form and Save --------------------

impl Ui {
    fn raw_text(&mut self, scope: Scope) -> String {
        let raw = self.read(|s| s.raw_editor(scope)).expect("the raw box");
        self.cx.update(|_, cx| raw.read(cx).value().to_string())
    }

    /// Selects all of the box under `selector` and types `text` over it.
    fn retype(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_keystrokes("cmd-a");
        self.cx.simulate_input(text);
        self.settle();
    }
}

/// GF270: a box whose value went another way shows what Save would write.
#[test]
fn a_box_follows_a_value_changed_elsewhere() {
    let mut app = app();
    let file = json!({
        "statusLine": { "type": "command", "command": "/bin/sl.sh", "refreshInterval": 30 },
    });
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, file)]);
    let mut ui = open(&mut app, data);
    let input = |ui: &mut Ui, key: &str| {
        let key = key.to_owned();
        ui.read(move |s| s.text_input(Scope::User, &key)).unwrap()
    };
    let command = input(&mut ui, "statusLine.command");
    let interval = input(&mut ui, "statusLine.refreshInterval");
    let mut apply = |text: &str| {
        ui.cx.update(|window, cx| {
            command.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_value(text.to_owned(), window, cx);
            });
        });
        ui.settle();
        ui.cx.simulate_keystrokes("enter");
        ui.settle();
        let line = ui.read(|s| s.draft(Scope::User).cloned()).unwrap()["statusLine"].clone();
        let box_text = ui.cx.update(|_, cx| interval.read(cx).value().to_string());
        (line, box_text)
    };
    // The interval goes with the command, and isn't back with a new one.
    assert_eq!(apply(""), (Value::Null, String::new()));
    let line = json!({ "type": "command", "command": "/bin/new.sh" });
    assert_eq!(apply("/bin/new.sh"), (line, String::new()));
}

#[test]
fn refresh_rereads_and_drops_an_edit_only_when_the_file_changed() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("settings-refresh"));
    assert!(!ui.drawn("settings-loading"));
    ui.query("effortlevel");
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    let edited = json!({ "model": "opus", "effortLevel": "high", "theme": "dark" });

    // The file didn't change: the edit stays.
    let before = data.reads().len();
    ui.click("settings-refresh");
    assert_eq!(data.reads().len(), before + 3, "every scope is read again");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), Some(edited));
    assert!(ui.read(|s| s.can_save()));

    // It did: the edit goes, the file shows and seeds the baseline.
    let hand = json!({ "model": "haiku", "theme": "dark" });
    data.write(Scope::User, W1_ROOT, hand.clone());
    ui.click("settings-refresh");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(hand.clone())
    );
    assert_eq!(ui.read(|s| s.baseline(Scope::User).cloned()), Some(hand));
    assert!(!ui.read(|s| s.can_save()));
    assert!(data.patches().is_empty(), "Refresh writes nothing");
}

#[test]
fn an_edit_made_while_a_refresh_reads_survives_it() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    ui.query("effortlevel");
    // The file changed on disk; the Refresh's reads bring it.
    let hand = json!({ "model": "haiku", "effortLevel": "low", "theme": "dark" });
    data.write(Scope::User, W1_ROOT, hand.clone());
    data.hold.store(true, Ordering::SeqCst);
    ui.click("settings-refresh");
    assert!(
        ui.drawn("settings-loading"),
        "loading… while the reads are out"
    );
    // A fresh edit supersedes the Refresh (page.tsx:174).
    ui.click("catalog-effortLevel");
    ui.click("catalog-effortLevel-3");
    data.release();
    ui.settle();
    assert!(!ui.drawn("settings-loading"));
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).cloned()),
        Some(json!({ "model": "opus", "effortLevel": "high", "theme": "dark" }))
    );
    // The page shows the new file under the edit; the baseline stays.
    assert_eq!(ui.read(|s| s.saved(Scope::User).cloned()), Some(hand));
    assert_eq!(
        ui.read(|s| s.baseline(Scope::User).cloned()),
        Some(user_file())
    );
}

#[test]
fn a_failed_read_shows_in_the_header_and_keeps_the_page() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    assert!(!ui.drawn("settings-read-error"));
    *data.read_fail.lock().unwrap() = Some("HTTP 500".to_owned());
    ui.click("settings-refresh");
    assert!(ui.drawn("settings-read-error"));
    assert_eq!(
        ui.read(|s| s.read_error().map(str::to_owned)).as_deref(),
        Some("HTTP 500")
    );
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(user_file())
    );
    *data.read_fail.lock().unwrap() = None;
    ui.click("settings-refresh");
    assert!(!ui.drawn("settings-read-error"));
}

#[test]
fn raw_json_replaces_the_form_and_ignores_the_query() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("backup");
    assert!(ui.drawn("settings-filter-banner"));
    assert!(!ui.drawn("settings-chat-size"));

    ui.click("settings-mode-toggle");
    assert!(ui.read(|s| s.showing_raw()));
    assert!(ui.drawn("settings-raw"));
    assert!(!ui.drawn("settings-search"), "the search box is hidden");
    assert!(!ui.drawn("settings-filter-banner"));
    // Every card outside the scope tabs shows; the form's don't.
    assert!(ui.drawn("settings-chat-size"));
    assert!(ui.drawn("backup-section"));
    assert!(!ui.drawn("settings-other"));
    assert!(!ui.drawn("catalog-field-effortLevel"));
    // The text is `JSON.stringify(settings, null, 2)`.
    assert_eq!(
        ui.raw_text(Scope::User),
        "{\n  \"model\": \"opus\",\n  \"effortLevel\": \"low\",\n  \"theme\": \"dark\"\n}"
    );

    // Back to the form: the query applies again.
    ui.click("settings-mode-toggle");
    assert!(!ui.read(|s| s.showing_raw()));
    assert_eq!(ui.read(|s| s.query().to_owned()), "backup");
    assert!(ui.drawn("settings-filter-banner"));
    assert!(!ui.drawn("settings-raw"));
}

#[test]
fn save_in_raw_json_mode_writes_the_text_as_a_patch() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.click("settings-mode-toggle");
    assert!(!ui.read(|s| s.can_save()), "nothing typed yet");

    // Not an object: refused under the box, nothing written.
    ui.retype("settings-raw-textarea", "[1, 2]");
    assert!(ui.read(|s| s.can_save()));
    ui.click("save-draft");
    assert!(ui.drawn("settings-raw-error"));
    assert!(data.patches().is_empty());
    // Typing again clears the refusal (page.tsx:559).
    ui.retype(
        "settings-raw-textarea",
        r#"{ "model": "sonnet", "effortLevel": "low" }"#,
    );
    assert!(!ui.drawn("settings-raw-error"));
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "model": "sonnet" }), &["theme"])
        )]
    );
    assert!(!ui.read(|s| s.can_save()));
    assert_eq!(
        data.value(Scope::User),
        json!({ "model": "sonnet", "effortLevel": "low" })
    );
    // The form shows what was saved.
    ui.click("settings-mode-toggle");
    ui.query("effortlevel");
    assert_eq!(
        ui.read(|s| s.saved(Scope::User).cloned()),
        Some(json!({ "model": "sonnet", "effortLevel": "low" }))
    );
}

#[test]
fn typed_raw_json_leaves_the_form_draft_and_a_form_save_drops_it() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", r#"{ "model": "haiku" }"#);
    assert!(ui.read(|s| s.is_dirty(Scope::User)));

    // The form's draft is the file still (page.tsx:131: two drafts).
    ui.click("settings-mode-toggle");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    assert!(
        ui.read(|s| s.can_save()),
        "the typed text is an unsaved edit"
    );
    // Save in Form mode sends the unchanged form: nothing, and it counts.
    ui.click("save-draft");
    assert!(data.patches().is_empty());
    assert!(!ui.read(|s| s.can_save()));
    // The typed text is still there.
    ui.click("settings-mode-toggle");
    assert_eq!(ui.raw_text(Scope::User), r#"{ "model": "haiku" }"#);
}

#[test]
fn refresh_reseeds_typed_raw_json_when_the_file_changed() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", "{");
    ui.click("save-draft");
    assert!(ui.drawn("settings-raw-error"));
    // Unchanged on disk: the typed text stays.
    ui.click("settings-refresh");
    assert_eq!(ui.raw_text(Scope::User), "{");
    data.write(Scope::User, W1_ROOT, json!({ "model": "haiku" }));
    ui.click("settings-refresh");
    assert_eq!(ui.raw_text(Scope::User), "{\n  \"model\": \"haiku\"\n}");
    assert!(!ui.drawn("settings-raw-error"));
    assert!(!ui.read(|s| s.can_save()));
}

// ---- U29b: "Other" -----------------------------------------------------------

fn other_file() -> Value {
    json!({
        "model": "opus",
        "customFlag": true,
        "customNum": 3,
        "customStr": "hi",
        "customObj": { "a": 1 },
    })
}

#[test]
fn other_lists_each_kind_with_its_control_and_removes() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("other");
    for sel in [
        "other-toggle-customFlag",
        "other-input-customNum",
        "other-input-customStr",
        "other-json-customObj",
        "other-remove-customObj",
        "other-add-row",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    assert!(!ui.drawn("other-toggle-model"), "a known key isn't listed");
    assert!(!ui.drawn("settings-other-empty"));

    ui.click("other-toggle-customFlag");
    assert_eq!(ui.draft_key(Scope::User, "customFlag"), Some(json!(false)));
    ui.click("other-remove-customStr");
    assert_eq!(ui.draft_key(Scope::User, "customStr"), None);
    assert!(!ui.drawn("other-input-customStr"));
    ui.click("save-draft");
    assert_eq!(
        data.patches(),
        vec![(
            Scope::User,
            W1_ROOT.to_owned(),
            patch(json!({ "customFlag": false }), &["customStr"])
        )]
    );
}

#[test]
fn the_add_row_checks_the_name_and_adds_by_type() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("other");

    // A taken name (an own key, or Object.prototype's) can't be added.
    for taken in ["customNum", "toString"] {
        ui.retype("other-new-key", taken);
        ui.click("other-add-key");
        assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None, "{taken}");
    }
    // Blank does nothing either.
    ui.retype("other-new-key", "   ");
    ui.click("other-add-key");
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);

    // A number key, trimmed; the row empties and goes back to "string".
    ui.retype("other-new-key", "  newNum ");
    ui.click("other-new-type");
    ui.click("other-new-type-number");
    assert_eq!(ui.read(|s| s.new_key_type(Scope::User)), NewKeyType::Number);
    ui.click("other-add-key");
    assert_eq!(ui.draft_key(Scope::User, "newNum"), Some(json!(0)));
    assert_eq!(ui.read(|s| s.new_key_type(Scope::User)), NewKeyType::String);
    assert!(ui.drawn("other-input-newNum"));
    // Enter in the box adds too; "string" starts empty.
    ui.retype("other-new-key", "viaEnter");
    ui.enter();
    assert_eq!(ui.draft_key(Scope::User, "viaEnter"), Some(json!("")));
    ui.retype("other-new-key", "newObj");
    ui.click("other-new-type");
    ui.click("other-new-type-json");
    ui.click("other-add-key");
    assert_eq!(ui.draft_key(Scope::User, "newObj"), Some(json!({})));
    ui.retype("other-new-key", "newFlag");
    ui.click("other-new-type");
    ui.click("other-new-type-boolean");
    ui.click("other-add-key");
    assert_eq!(ui.draft_key(Scope::User, "newFlag"), Some(json!(true)));
    assert!(ui.drawn("other-toggle-newFlag"));

    ui.click("save-draft");
    assert_eq!(
        data.patches()[0].2,
        patch(
            json!({ "newNum": 0, "viaEnter": "", "newObj": {}, "newFlag": true }),
            &[]
        )
    );
}

#[test]
fn other_rows_parse_what_is_typed() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("other");

    // Numbers: junk is ignored, a number applies on Enter.
    ui.retype("other-input-customNum", "abc");
    ui.enter();
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    ui.retype("other-input-customNum", "42");
    ui.enter();
    assert_eq!(ui.draft_key(Scope::User, "customNum"), Some(json!(42)));
    // Text: as typed, empty included (the key stays).
    ui.click("other-input-customStr");
    ui.cx.simulate_keystrokes("cmd-a backspace");
    ui.enter();
    assert_eq!(ui.draft_key(Scope::User, "customStr"), Some(json!("")));

    // JSON: each change that parses applies; one that doesn't says why.
    ui.retype("other-json-customObj", "{");
    assert!(ui.drawn("other-json-error-customObj"));
    assert_eq!(
        ui.read(|s| s
            .other_json_error(Scope::User, "customObj")
            .map(str::to_owned))
            .as_deref(),
        Some("Expected property name or '}' in JSON at position 1 (line 1 column 2)")
    );
    assert_eq!(
        ui.draft_key(Scope::User, "customObj"),
        Some(json!({ "a": 1 }))
    );
    ui.cx.simulate_input("\"b\": [2]}");
    ui.settle();
    assert!(!ui.drawn("other-json-error-customObj"));
    assert_eq!(
        ui.draft_key(Scope::User, "customObj"),
        Some(json!({ "b": [2] }))
    );
}

#[test]
fn a_raw_save_remakes_the_forms_fields() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data.clone());
    ui.click("settings-mode-toggle");
    ui.retype("settings-raw-textarea", r#"{ "customStr": "bye" }"#);
    ui.click("save-draft");
    assert_eq!(data.value(Scope::User), json!({ "customStr": "bye" }));
    // The form's text box shows what was saved, not what it was made with.
    ui.click("settings-mode-toggle");
    ui.query("other");
    let input = ui
        .read(|s| s.text_input(Scope::User, "other:customStr"))
        .expect("its box");
    assert_eq!(ui.cx.read(|cx| input.read(cx).value().to_string()), "bye");
}

#[test]
fn other_says_so_without_keys() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(json!({ "model": "opus" })));
    ui.query("other");
    assert!(ui.drawn("settings-other-empty"));
    assert!(ui.drawn("other-add-row"));
}

// ---- U29c: the advisor's probe -----------------------------------------------

#[test]
fn the_advisor_probe_runs_each_time_the_field_shows() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    let probes = |d: &PerCwd| d.probes.load(Ordering::SeqCst);
    assert_eq!(probes(&data), 1, "the first showing");
    ui.settle();
    assert_eq!(probes(&data), 1, "a redraw doesn't probe");

    // Another page, then back: probed again.
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::ReleaseNotes, cx)));
    ui.settle();
    assert_eq!(probes(&data), 1);
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    ui.settle();
    assert_eq!(probes(&data), 2);

    // Raw JSON unmounts the field; Form mounts it again.
    ui.click("settings-mode-toggle");
    assert_eq!(probes(&data), 2);
    ui.click("settings-mode-toggle");
    assert_eq!(probes(&data), 3);

    // A query that hides it, then one that shows it.
    ui.query("backup");
    assert_eq!(probes(&data), 3);
    ui.query("advisor");
    assert_eq!(probes(&data), 4);
}

#[test]
fn only_the_newest_probe_counts() {
    let mut app = app();
    let data = PerCwd::with(&[(Scope::User, W1_ROOT, user_file())]);
    let mut ui = open(&mut app, data.clone());
    ui.query("advisor");
    assert!(!ui.drawn("advisor-setting-option-4"), "no Fable row");
    // Two showings; the older probe says Fable, the newer doesn't.
    data.probe_script
        .lock()
        .unwrap()
        .extend([(true, true), (true, false)]);
    data.probe_hold.store(true, Ordering::SeqCst);
    ui.click("settings-mode-toggle");
    ui.click("settings-mode-toggle");
    ui.click("settings-mode-toggle");
    ui.click("settings-mode-toggle");
    // The newer answers first, then the older one, late: it's dropped.
    data.release_probes();
    ui.settle();
    assert_eq!(ui.read(|s| s.advisor_access()), (true, false));
    assert!(!ui.drawn("advisor-setting-option-4"));

    // A probe that says Fable, alone, adds the row.
    data.probe_script.lock().unwrap().push_back((true, true));
    ui.query("backup");
    ui.query("advisor");
    assert_eq!(ui.read(|s| s.advisor_access()), (true, true));
    assert!(ui.drawn("advisor-setting-option-4"));
}

#[test]
fn the_selects_take_the_browsers_keys() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, data.clone());
    let open = |ui: &mut Ui| ui.read(|s| s.select_open());
    let effort = |ui: &mut Ui| {
        ui.read(|s| {
            s.draft(Scope::User)
                .and_then(|d| d.get("effortLevel").cloned())
        })
    };
    let keys = |ui: &mut Ui, k: &str| {
        ui.cx.simulate_keystrokes(k);
        ui.settle();
    };
    ui.query("effortlevel");
    // A press opens the list: Default, then the options, in order.
    ui.click("catalog-effortLevel");
    assert_eq!(
        open(&mut ui),
        Some((Scope::User, "catalog-effortLevel".to_owned()))
    );
    for i in 0..5 {
        let id: &'static str = Box::leak(format!("catalog-effortLevel-{i}").into_boxed_str());
        assert!(ui.drawn(id), "{id}");
    }
    assert!(!ui.drawn("catalog-effortLevel-5"));
    // Escape closes it without a draft.
    keys(&mut ui, "escape");
    assert_eq!(open(&mut ui), None);
    assert_eq!(ui.read(|s| s.draft(Scope::User).cloned()), None);
    // Down opens it on `low`; Down Enter picks `medium`.
    keys(&mut ui, "down down enter");
    assert_eq!(effort(&mut ui), Some(json!("medium")));
    assert_eq!(open(&mut ui), None);
    // Typing on the closed select picks: `x` is `xhigh`.
    keys(&mut ui, "x");
    assert_eq!(effort(&mut ui), Some(json!("xhigh")));
    // Enter does nothing: the page has no `<form>` (nothing is saved).
    keys(&mut ui, "enter");
    assert!(data.patches().is_empty());
    assert_eq!(open(&mut ui), None);
    // An open list whose select a search filters out goes with it.
    ui.click("catalog-effortLevel");
    assert!(open(&mut ui).is_some());
    ui.query("alwaysthinking");
    assert_eq!(open(&mut ui), None);
    assert!(!ui.drawn("catalog-effortLevel-list"));
    // A boolean field's select: Default, On (true), Off (false).
    ui.click("catalog-alwaysThinkingEnabled");
    keys(&mut ui, "end enter");
    assert_eq!(
        ui.read(|s| s
            .draft(Scope::User)
            .and_then(|d| d.get("alwaysThinkingEnabled").cloned())),
        Some(json!(false))
    );
    // Model & UI's Theme: "(unset)" first; a pick edits the draft.
    ui.query("");
    ui.click("settings-theme");
    assert_eq!(
        open(&mut ui),
        Some((Scope::User, "settings-theme".to_owned()))
    );
    ui.click("settings-theme-0");
    assert_eq!(
        ui.read(|s| s.draft(Scope::User).and_then(|d| d.get("theme").cloned())),
        None
    );
    assert_eq!(open(&mut ui), None);
    // The other scope's tab: its own selects (the open one closes).
    ui.click("settings-outputStyle");
    assert!(open(&mut ui).is_some());
    ui.show(Scope::Project);
    assert_eq!(open(&mut ui), None);
    ui.click("settings-outputStyle");
    assert_eq!(
        open(&mut ui),
        Some((Scope::Project, "settings-outputStyle".to_owned()))
    );
    ui.click("settings-outputStyle-2");
    assert_eq!(
        ui.read(|s| s
            .draft(Scope::Project)
            .and_then(|d| d.get("outputStyle").cloned())),
        Some(json!("Proactive"))
    );
}

#[test]
fn the_small_selects_fit_their_options() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data.clone());
    ui.query("other");
    // The add row's type is as wide as "boolean", whichever is picked.
    let width = |ui: &mut Ui| ui.cx.debug_bounds("other-new-type").unwrap().size.width;
    let first = width(&mut ui);
    assert!(first < gpui::px(120.), "{first:?}");
    for t in ["boolean", "number", "json", "string"] {
        ui.click("other-new-type");
        let id: &'static str = Box::leak(format!("other-new-type-{t}").into_boxed_str());
        ui.click(id);
        assert_eq!(width(&mut ui), first, "{t}");
    }
    // The keyboard: Down opens on `string`, End Enter picks the last.
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.focus_select(Scope::User, "other-new-type", window, cx)
        })
    });
    ui.cx.simulate_keystrokes("down end enter");
    ui.settle();
    assert_eq!(
        ui.read(|s| s.new_key_type(Scope::User)),
        *NewKeyType::ALL.last().unwrap()
    );
}

// ---- U22k2d: Settings' scroll area follows Tab's focus ----------------------

fn press_key(ui: &mut Ui, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    ui.cx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    ui.settle();
}

/// Tab, pressed and released, until what `at` finds has its end at
/// `area`'s end (or its start at `area`'s start when it is taller than
/// `area`). Until then it stays below `area`'s end.
fn tab_until_shown(
    ui: &mut Ui,
    area: gpui::Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui) -> gpui::Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        let fits = b.size.height <= area.size.height;
        if (fits && b.bottom() == area.bottom()) || (!fits && b.top() == area.top()) {
            return steps;
        }
        assert!(
            b.bottom() > area.bottom(),
            "step {steps}: above the end? b={b:?} area={area:?}"
        );
        assert!(steps < 120, "never came into view: b={b:?} area={area:?}");
        press_key(ui, "tab");
        steps += 1;
    }
}

/// Settings' `settings-scroll` area follows Tab's focus to an off-screen
/// control (`other-toggle-customFlag`) and Space toggles it (U22k2d).
#[test]
fn tab_scrolls_the_focused_control_into_settings() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data);
    ui.query("other");
    ui.cx.simulate_resize(size(px(1440.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("settings-scroll").unwrap();
    let target = |ui: &mut Ui| ui.cx.debug_bounds("other-toggle-customFlag").unwrap();
    assert!(target(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, target);
    assert!(steps > 0);
    press_key(&mut ui, "space");
    assert_eq!(ui.draft_key(Scope::User, "customFlag"), Some(json!(false)));
}

/// Settings' `settings-scroll` area follows Tab's focus to an off-screen
/// text field (`other-new-key`, wrapped in `scroll::field`) and gives it the
/// keyboard (U22k2d).
#[test]
fn tab_scrolls_the_focused_field_into_settings() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data);
    ui.query("other");
    ui.cx.simulate_resize(size(px(1440.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("settings-scroll").unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("other-new-key").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("myCustomKey");
    press_key(&mut ui, "enter");
    assert_eq!(
        ui.read(|s| s
            .draft(Scope::User)
            .and_then(|d| d.get("myCustomKey").cloned())),
        Some(json!(""))
    );
}

/// Settings' "Other" JSON `Textarea` (`other-json-customObj`, wrapped in
/// `scroll::field`) scrolls into `settings-scroll` when Tab reaches it in a
/// short window (U22k2d).
#[test]
fn tab_scrolls_the_focused_textarea_into_settings() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data);
    ui.query("other");
    ui.cx.simulate_resize(size(px(1440.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("settings-scroll").unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("other-json-customObj").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
}

fn drag_by(ui: &mut Ui, selector: &'static str, dy: f32) {
    ui.reveal(selector);
    let from = ui.cx.debug_bounds(selector).unwrap().center();
    ui.cx
        .simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    for step in 1..=4 {
        let at = from + gpui::point(px(0.), px(dy * step as f32 / 4.));
        ui.cx
            .simulate_mouse_move(at, Some(gpui::MouseButton::Left), Modifiers::none());
        ui.settle();
    }
    let to = from + gpui::point(px(0.), px(dy));
    ui.cx
        .simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    ui.settle();
}

/// Settings' "Other" JSON `<textarea>` (`resize-y`, page.tsx:1651, U14c5d):
/// its 15 px bottom-right corner drags its height down, up to the 15 px floor,
/// without dirtying the draft.
#[test]
fn other_json_textarea_corner_drags_its_height() {
    let mut app = app();
    let data = fixture(other_file());
    let mut ui = open(&mut app, data);
    ui.query("other");

    let height = |ui: &mut Ui| {
        f32::from(
            ui.cx
                .debug_bounds("other-json-customObj")
                .unwrap()
                .size
                .height,
        )
    };
    let initial = height(&mut ui);
    let area = ui.cx.debug_bounds("other-json-customObj").unwrap();
    let corner = ui.cx.debug_bounds("other-json-customObj-resize").unwrap();
    assert_eq!(f32::from(corner.size.width), 15.);
    assert_eq!(f32::from(corner.size.height), 15.);
    assert_eq!(
        corner.bottom_right(),
        area.bottom_right() - gpui::point(px(1.), px(1.))
    );

    drag_by(&mut ui, "other-json-customObj-resize", 40.);
    assert_eq!(height(&mut ui), initial + 40.);

    drag_by(&mut ui, "other-json-customObj-resize", -500.);
    assert_eq!(height(&mut ui), 15.);

    drag_by(&mut ui, "other-json-customObj-resize", 20.);
    assert_eq!(height(&mut ui), 35.);

    // Dragging the corner does not dirty the draft.
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));
}

// ---- U21p13d, U21p13h: pixels ------------------------------------------------

/// The page as gpui's headless Metal renderer draws it (no window on
/// screen; skipped without Metal). U21p13d: an inactive scope tab's label
/// is `text-[var(--muted)]` and turns `hover:text-[var(--foreground)]`
/// (page.tsx:368-370), on the tab's own `bg-[var(--panel)]` either way;
/// the active tab's is the page's foreground, hovered or not. U21p13h: the
/// Environment row's "Add" (page.tsx:1062).
mod page_pixels {
    use super::*;
    use claudius_gpui_theme::icons::IconAssets;
    use claudius_theme::{Rgba, Theme as Tokens};
    use gpui::{
        AnyWindowHandle, Bounds, HeadlessAppContext, MouseMoveEvent, Pixels, PlatformInput, Point,
        WindowBounds,
    };
    use gpui_apple::metal_renderer::MetalHeadlessRenderer;

    const SIZE: (f32, f32) = (1440., 900.);

    fn rgb(c: Rgba) -> [u8; 3] {
        let u = |v: f32| (v * 255.).round() as u8;
        [u(c.r), u(c.g), u(c.b)]
    }

    /// The largest channel gap between two colours.
    fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
    }

    /// A tab as drawn: its surface (just inside its border) and the device
    /// pixels of its padding box, row by row.
    struct Tab {
        surface: [u8; 3],
        pixels: Vec<[u8; 3]>,
    }

    impl Tab {
        /// The label's most covered pixel: the farthest from the surface.
        fn strongest(&self) -> [u8; 3] {
            self.pixels
                .iter()
                .copied()
                .max_by_key(|p| off(*p, self.surface))
                .unwrap_or(self.surface)
        }

        /// How far that pixel is from the surface.
        fn ink(&self) -> u8 {
            off(self.strongest(), self.surface)
        }
    }

    struct Stage {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        shell: Entity<Shell>,
    }

    impl Stage {
        fn open() -> Option<Stage> {
            Stage::open_with(user_file())
        }

        /// The page over `user` as the user file.
        fn open_with(user: Value) -> Option<Stage> {
            if let Err(e) = MetalHeadlessRenderer::new() {
                // GF817: CI can ask for the pixels.
                let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
                assert!(!required, "no Metal renderer: {e}");
                eprintln!("no Metal renderer ({e}): skipped");
                return None;
            }
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| {
                claudius_app::init(ThemeName::Dark, cx);
                cx.set_reduce_motion(true);
            });
            probe::enable();
            let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
            let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx
                .update(|cx| {
                    gpui_kit::open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds {
                                origin: Default::default(),
                                size: size(px(SIZE.0), px(SIZE.1)),
                            })),
                            focus: false,
                            show: false,
                            ..Default::default()
                        },
                        cx,
                        |window, cx| {
                            cx.new(|cx| {
                                Shell::with_store(
                                    shell_data,
                                    Appearance::Fixed(ThemeName::Dark),
                                    LocalStore::in_memory(),
                                    window,
                                    cx,
                                )
                            })
                        },
                    )
                })
                .expect("the window");
            let mut stage = Stage {
                cx,
                handle,
                shell: shell.clone(),
            };
            stage.draw();
            let data: Arc<dyn SettingsData> = fixture(user);
            stage.cx.update(|cx| {
                shell.update(cx, |s, cx| {
                    s.set_settings_data(data, "/launch/dir".into(), cx);
                })
            });
            stage.draw();
            stage
                .cx
                .update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
            stage.draw();
            Some(stage)
        }

        fn draw(&mut self) {
            for _ in 0..4 {
                self.cx.run_until_parked();
                self.cx
                    .update_window(self.handle, |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    })
                    .expect("the window");
            }
            self.cx.run_until_parked();
        }

        fn pointer(&mut self, position: Point<Pixels>) {
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: None,
                            modifiers: Modifiers::none(),
                        }),
                        cx,
                    );
                })
                .expect("the window");
            self.draw();
        }

        /// The scope tab named `label`: the bar's button of that name.
        fn bounds(&mut self, label: &str) -> Bounds<Pixels> {
            self.cx
                .update_window(self.handle, |_, window, _| {
                    probe::all(window).into_iter().find(|s| {
                        s.path.last().is_some_and(|id| id.starts_with("scope-tab"))
                            && s.name() == Some(label)
                    })
                })
                .expect("the window")
                .and_then(|s| s.bounds)
                .unwrap_or_else(|| panic!("the {label} tab isn't drawn"))
        }

        /// The tab named `label` as drawn now.
        fn tab(&mut self, label: &str) -> Tab {
            let b = self.bounds(label);
            let image = self
                .cx
                .capture_screenshot(self.handle)
                .expect("a screenshot");
            let scale = image.width() as f32 / SIZE.0;
            let dev = |v: f32| (v * scale).round() as u32;
            let at = |x: u32, y: u32| {
                let p = image.get_pixel(x, y);
                [p[0], p[1], p[2]]
            };
            let (left, top) = (f32::from(b.left()), f32::from(b.top()));
            let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
            let surface = at(dev(left + 3.), dev(top + 3.));
            let mut pixels = Vec::new();
            for y in dev(top + 2.)..dev(bottom - 2.) {
                for x in dev(left + 2.)..dev(right - 2.) {
                    pixels.push(at(x, y));
                }
            }
            Tab { surface, pixels }
        }
    }

    #[test]
    fn an_inactive_scope_tab_is_muted_until_hovered() {
        let Some(mut stage) = Stage::open() else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel, muted, fg) = (rgb(p.panel), rgb(p.muted), rgb(p.foreground));
        // The most a label can be from the panel in each colour.
        let (muted_ink, fg_ink) = (off(muted, panel), off(fg, panel));
        let away = point(px(SIZE.0 - 40.), px(SIZE.1 - 40.));
        stage.pointer(away);

        // At rest: Project's label is muted, on the panel.
        let rest = stage.tab("Project");
        assert!(
            off(rest.surface, panel) <= 1,
            "the tab is bg-[var(--panel)]: {:?}",
            rest.surface
        );
        assert!(
            rest.ink() > muted_ink / 2,
            "the label is drawn: {}",
            rest.ink()
        );
        assert!(
            rest.ink() <= muted_ink + 2,
            "no pixel past muted ({muted_ink}): {}",
            rest.ink()
        );

        // Hovered: the same label in the foreground, on the same panel.
        // (Glyph edges blend with gamma and contrast, so only the fully
        // covered pixels are the label's colour itself.)
        let b = stage.bounds("Project");
        stage.pointer(b.center());
        let hovered = stage.tab("Project");
        assert!(off(hovered.surface, panel) <= 1, "no hover background");
        assert!(
            hovered.ink() > muted_ink + 8,
            "past muted ({muted_ink}), toward the foreground ({fg_ink}): {}",
            hovered.ink()
        );
        assert!(
            off(rest.strongest(), muted) <= 2,
            "the label's core is muted: {:?} vs {muted:?}",
            rest.strongest()
        );
        assert!(
            off(hovered.strongest(), fg) <= 2,
            "the hovered label's core is the foreground: {:?} vs {fg:?}",
            hovered.strongest()
        );

        // The pointer leaves: muted again.
        stage.pointer(away);
        let again = stage.tab("Project");
        assert_eq!(again.ink(), rest.ink(), "muted again");

        // The active tab (User) is the foreground, and its hover changes
        // nothing.
        let user = stage.tab("User");
        assert!(
            off(user.surface, rgb(p.panel_2)) <= 1,
            "the active tab is bg-[var(--panel-2)]: {:?}",
            user.surface
        );
        assert!(
            off(user.strongest(), fg) <= 2,
            "the active label is the foreground: {:?}",
            user.strongest()
        );
        let b = stage.bounds("User");
        stage.pointer(b.center());
        let user_hovered = stage.tab("User");
        let moved = user
            .pixels
            .iter()
            .zip(&user_hovered.pixels)
            .map(|(a, b)| off(*a, *b))
            .max()
            .unwrap_or(0);
        assert!(moved <= 1, "the active tab doesn't hover: {moved} off");
    }

    impl Stage {
        fn screen(&mut self) -> Entity<SettingsScreen> {
            let shell = self.shell.clone();
            self.cx
                .update(|cx| shell.read(cx).settings_screen().cloned())
                .expect("the settings screen")
        }

        fn query(&mut self, q: &str) {
            let screen = self.screen();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    screen.update(cx, |s, cx| s.set_query(q, window, cx));
                })
                .expect("the window");
            self.draw();
        }

        /// Types `text` over the Environment add row's KEY.
        fn env_key(&mut self, text: &str) {
            let screen = self.screen();
            let (key, _) = self
                .cx
                .update(|cx| screen.read(cx).env_add_inputs())
                .expect("the add row");
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    key.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
                })
                .expect("the window");
            self.draw();
        }

        /// The border box (gpui-component's `Input` frame) of the text box
        /// named `name` (`""`: one with neither a label nor a placeholder).
        fn field_frame(&mut self, name: &str) -> Bounds<Pixels> {
            use gpui_kit::test::TestQueryExt as _;
            self.cx
                .update_window(self.handle, |_, window, _| {
                    let elements = window.elements();
                    let state = elements.iter().find(|e| {
                        e.path()
                            .last()
                            .is_some_and(|id| id.to_string() == "input-state")
                            && e.label().unwrap_or_default() == name
                    })?;
                    let frame = &state.path()[..state.path().len() - 2];
                    elements
                        .iter()
                        .find(|e| e.path() == frame)
                        .map(|e| e.bounds())
                })
                .expect("the window")
                .unwrap_or_else(|| panic!("no text box {name}"))
        }

        /// The probed control `id`'s bounds.
        fn node(&mut self, id: &str) -> Bounds<Pixels> {
            self.cx
                .update_window(self.handle, |_, window, _| probe::find(window, id))
                .expect("the window")
                .and_then(|s| s.bounds)
                .unwrap_or_else(|| panic!("{id} isn't drawn"))
        }

        /// "Add" as drawn now: the colour of its padding left of the label,
        /// the card's colour in the gap left of it, and its label's pixels.
        fn add(&mut self) -> (Tab, [u8; 3]) {
            let b = self.node("env-add");
            let image = self
                .cx
                .capture_screenshot(self.handle)
                .expect("a screenshot");
            let scale = image.width() as f32 / SIZE.0;
            let dev = |v: f32| (v * scale).round() as u32;
            let at = |x: u32, y: u32| {
                let p = image.get_pixel(x, y);
                [p[0], p[1], p[2]]
            };
            let (left, top) = (f32::from(b.left()), f32::from(b.top()));
            let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
            let mid = f32::from(b.center().y);
            let surface = at(dev(left + 3.), dev(mid));
            let gap = at(dev(left - 4.), dev(mid));
            let mut pixels = Vec::new();
            for y in dev(top + 2.)..dev(bottom - 2.) {
                for x in dev(left + 6.)..dev(right - 6.) {
                    pixels.push(at(x, y));
                }
            }
            (Tab { surface, pixels }, gap)
        }
    }

    /// `under` with `over` on top at `alpha`.
    fn blend(over: [u8; 3], under: [u8; 3], alpha: f32) -> [u8; 3] {
        let mix = |o: u8, u: u8| (o as f32 * alpha + u as f32 * (1. - alpha)).round() as u8;
        [
            mix(over[0], under[0]),
            mix(over[1], under[1]),
            mix(over[2], under[2]),
        ]
    }

    /// U21p13h (b, e): "Add" is `bg-[var(--accent)] text-white` (page.tsx:
    /// 1062): the accent under a white label, `disabled:opacity-40` while
    /// the KEY is blank and `hover:opacity-90` once it isn't.
    #[test]
    fn env_add_is_white_on_the_accent_and_dims_while_disabled() {
        let Some(mut stage) = Stage::open() else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (accent, white) = (rgb(p.accent), [255, 255, 255]);
        let away = point(px(SIZE.0 - 40.), px(SIZE.1 - 40.));
        stage.pointer(away);
        stage.query("environment");

        // Blank KEY: the whole button at 40%, over the card.
        let (off_add, gap) = stage.add();
        let dimmed = blend(accent, gap, 0.4);
        assert!(
            off(off_add.surface, dimmed) <= 2,
            "disabled: {:?}, accent {accent:?} at 40% over {gap:?} is {dimmed:?}",
            off_add.surface
        );

        // A KEY: the accent itself, the label's core white.
        stage.env_key("FOO");
        let (on, _) = stage.add();
        assert!(
            off(on.surface, accent) <= 1,
            "enabled: {:?} vs {accent:?}",
            on.surface
        );
        assert!(
            off(on.strongest(), white) <= 3,
            "the label's core is white: {:?}",
            on.strongest()
        );

        // Hovered: 90%.
        let b = stage.node("env-add");
        stage.pointer(point(b.left() + px(3.), b.center().y));
        let (hovered, gap) = stage.add();
        let ninety = blend(accent, gap, 0.9);
        assert!(
            off(hovered.surface, ninety) <= 2,
            "hovered: {:?} vs {ninety:?}",
            hovered.surface
        );
    }

    /// U21p13l: the Environment add row's boxes are `rounded-md border
    /// border-[var(--border)] bg-[var(--panel-2)]` (page.tsx:1045, :1051):
    /// the panel-2 surface inside a 1 px border of the palette's border,
    /// its corners rounded off, and a variable's value box is
    /// `bg-[var(--panel)]` (:1024) on its row's panel-2 (gpui-component's
    /// own surface is the border colour at 30%, over whatever is under
    /// it). The KEY's placeholder sits 9 px in (the border and `px-2`).
    #[test]
    fn the_env_add_boxes_are_panel_2_in_a_border() {
        let Some(mut stage) = Stage::open_with(json!({ "env": { "FOO": "" } })) else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel, panel_2, border) = (rgb(p.panel), rgb(p.panel_2), rgb(p.border));
        stage.query("environment");
        let b = stage.field_frame("KEY");
        let value = stage.field_frame("");
        let image = stage
            .cx
            .capture_screenshot(stage.handle)
            .expect("a screenshot");
        let scale = image.width() as f32 / SIZE.0;
        let dev = |v: f32| (v * scale).floor() as u32;
        let at = |x: u32, y: u32| {
            let q = image.get_pixel(x, y);
            [q[0], q[1], q[2]]
        };
        let (left, top) = (f32::from(b.left()), f32::from(b.top()));
        let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
        let mid = f32::from(b.center().y);
        // Inside the padding, left of the placeholder.
        let surface = at(dev(left + 4.), dev(mid));
        assert!(
            off(surface, panel_2) <= 1,
            "the surface is panel-2: {surface:?} vs {panel_2:?}"
        );
        // The variable's (empty) value box.
        let row_value = at(
            dev(f32::from(value.center().x)),
            dev(f32::from(value.center().y)),
        );
        assert!(
            off(row_value, panel) <= 1,
            "the value box is panel: {row_value:?} vs {panel:?}"
        );
        // The border's device pixels on all four sides.
        for (x, y, side) in [
            (dev(left), dev(mid), "left"),
            (dev(right) - 1, dev(mid), "right"),
            (dev(left + 20.), dev(top), "top"),
            (dev(left + 20.), dev(bottom) - 1, "bottom"),
        ] {
            let edge = at(x, y);
            assert!(
                off(edge, border) <= 2,
                "{side} border: {edge:?} vs {border:?}"
            );
        }
        // The corner is rounded off: its outermost pixel isn't the border.
        let corner = at(dev(left), dev(top));
        assert!(off(corner, border) > 2, "the corner is cut: {corner:?}");
        // The placeholder's ink starts at the text's left, 9 px in.
        let row: Vec<u32> = (dev(left + 2.)..dev(left + 20.))
            .filter(|&x| (dev(top + 3.)..dev(bottom - 3.)).any(|y| off(at(x, y), panel_2) > 24))
            .collect();
        let first = *row.first().expect("the placeholder's ink") as f32 / scale;
        assert!(
            (first - (left + 9.)).abs() <= 1.5,
            "the placeholder starts at {first}, the text's left {}",
            left + 9.
        );
    }

    // ---- U21p13o, T07b2d6h ---------------------------------------------------

    impl Stage {
        /// The page over `data`.
        fn open_data(data: Arc<dyn SettingsData>) -> Option<Stage> {
            let mut stage = Stage::open()?;
            let shell = stage.shell.clone();
            stage.cx.update(|cx| {
                shell.update(cx, |s, cx| {
                    s.set_settings_data(data, "/launch/dir".into(), cx);
                })
            });
            stage.draw();
            Some(stage)
        }

        fn screenshot(&mut self) -> Shot {
            let image = self
                .cx
                .capture_screenshot(self.handle)
                .expect("a screenshot");
            let scale = image.width() as f32 / SIZE.0;
            Shot { image, scale }
        }

        /// Puts `text` in the editor `input`.
        fn set_text(&mut self, input: &Entity<gpui_kit::component::input::InputState>, text: &str) {
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
                })
                .expect("the window");
            self.draw();
        }
    }

    /// A screenshot, read in the page's pixels.
    struct Shot {
        image: image::RgbaImage,
        scale: f32,
    }

    impl Shot {
        fn dev(&self, v: f32) -> u32 {
            (v * self.scale).floor() as u32
        }

        fn at(&self, x: f32, y: f32) -> [u8; 3] {
            let p = self.image.get_pixel(self.dev(x), self.dev(y));
            [p[0], p[1], p[2]]
        }

        /// The device pixels of `area` farther than 24 from `surface`, as
        /// the page's `(left, top, right, bottom)` bounds of that ink, and
        /// its pixel farthest from `surface`.
        fn ink(&self, area: Bounds<Pixels>, surface: [u8; 3]) -> Option<([f32; 4], [u8; 3])> {
            let (x0, y0) = (
                self.dev(f32::from(area.left())),
                self.dev(f32::from(area.top())),
            );
            let (x1, y1) = (
                self.dev(f32::from(area.right())),
                self.dev(f32::from(area.bottom())),
            );
            let mut found: Option<([u32; 4], [u8; 3])> = None;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = self.image.get_pixel(x, y);
                    let p = [p[0], p[1], p[2]];
                    if off(p, surface) <= 24 {
                        continue;
                    }
                    let (b, strongest) = found.get_or_insert(([x, y, x, y], p));
                    *b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
                    if off(p, surface) > off(*strongest, surface) {
                        *strongest = p;
                    }
                }
            }
            found.map(|(b, p)| (b.map(|v| v as f32 / self.scale), p))
        }
    }

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
        Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
    }

    /// U21p13o: the search box as drawn (page.tsx:296-312): `bg-[var(--panel-2)]`;
    /// the search icon's ink inside its 14 px box 10 px in, centred, muted
    /// (lucide's magnifier fills 20/24 of it); the text from 33 px in; the
    /// clear button's X inside the middle 12 px of its 20 px box, muted, and
    /// `hover:text-[var(--foreground)]`.
    #[test]
    fn the_search_box_draws_its_icon_its_text_and_its_clear_x_in_place() {
        let Some(mut stage) = Stage::open() else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel_2, muted, fg) = (rgb(p.panel_2), rgb(p.muted), rgb(p.foreground));
        let away = point(px(SIZE.0 - 40.), px(SIZE.1 - 40.));
        stage.pointer(away);
        stage.query("mod");
        let b = stage.field_frame("Search settings");
        let (left, top) = (f32::from(b.left()), f32::from(b.top()));
        let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
        assert_eq!(bottom - top, 26., "the box is 26 px");
        let shot = stage.screenshot();
        let mid = top + 13.;
        let surface = shot.at(left + 4., mid);
        assert!(off(surface, panel_2) <= 1, "panel-2: {surface:?}");

        // The icon: all its ink inside its box, its core muted.
        let (ink, strongest) = shot
            .ink(area(left + 2., top + 2., left + 30., bottom - 2.), surface)
            .expect("the search icon's ink");
        let [l, t, r, bt] = ink;
        assert!(
            l >= left + 10. && r <= left + 24. && t >= top + 6. && bt <= top + 20.,
            "the icon's ink {ink:?} is inside its box at {}, {} (14 px)",
            left + 10.,
            top + 6.
        );
        assert!(
            r - l >= 10. && bt - t >= 10.,
            "the icon is drawn whole: {ink:?}"
        );
        assert!(
            off(strongest, muted) <= 10,
            "muted: {strongest:?} vs {muted:?}"
        );

        // The text from 33 px in.
        let (text, _) = shot
            .ink(area(left + 28., top + 3., left + 60., bottom - 3.), surface)
            .expect("the text's ink");
        assert!(
            (text[0] - (left + 33.)).abs() <= 1.5,
            "the text starts at {}, 33 px in at {}",
            text[0],
            left + 33.
        );

        // The X: inside the middle 12 px of the clear button.
        let clear = stage.node("settings-search-clear");
        let (cl, ct) = (f32::from(clear.left()), f32::from(clear.top()));
        assert_eq!((right - f32::from(clear.right()), ct - top), (6., 3.));
        let (x, rest) = shot
            .ink(area(cl, ct, cl + 20., ct + 20.), surface)
            .expect("the X's ink");
        assert!(
            x[0] >= cl + 4. && x[2] <= cl + 16. && x[1] >= ct + 4. && x[3] <= ct + 16.,
            "the X's ink {x:?} is inside the middle 12 px of {cl}, {ct}"
        );
        assert!(
            off(rest, muted) <= 12,
            "the X is muted: {rest:?} vs {muted:?}"
        );
        stage.pointer(clear.center());
        let shot = stage.screenshot();
        let (_, hovered) = shot
            .ink(area(cl, ct, cl + 20., ct + 20.), surface)
            .expect("the hovered X's ink");
        assert!(
            off(hovered, fg) < off(hovered, muted),
            "hovered, the X is the foreground: {hovered:?}"
        );
    }

    /// The box named `name`: its surface 4 px in at mid-height, the colour
    /// under it 3 px left of it, and its text's most covered pixel.
    fn dimmed(stage: &mut Stage, name: &str) -> ([u8; 3], [u8; 3], [u8; 3]) {
        let b = stage.field_frame(name);
        let (left, top) = (f32::from(b.left()), f32::from(b.top()));
        let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
        let shot = stage.screenshot();
        let mid = (top + bottom) / 2.;
        let surface = shot.at(left + 4., mid);
        let under = shot.at(left - 3., mid);
        let (_, text) = shot
            .ink(area(left + 6., top + 3., right - 4., bottom - 3.), surface)
            .unwrap_or_else(|| panic!("{name}: no text"));
        (surface, under, text)
    }

    /// T07b2d6h: the status line's refresh interval is `disabled={!command}`
    /// with `disabled:opacity-50` (page.tsx:670, :685): without a command
    /// its surface is panel-2 at half over the card and its text the
    /// foreground at half; with one, both at full.
    #[test]
    fn the_refresh_interval_dims_to_half_without_a_command() {
        let Some(mut stage) =
            Stage::open_with(json!({ "statusLine": { "type": "command", "refreshInterval": 5 } }))
        else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel_2, fg) = (rgb(p.panel_2), rgb(p.foreground));
        stage.query("refresh");
        let (surface, under, text) = dimmed(&mut stage, "Refresh interval (s)");
        let half = blend(panel_2, under, 0.5);
        assert!(
            off(surface, half) <= 2,
            "disabled: {surface:?}, panel-2 at 50% over {under:?} is {half:?}"
        );
        let ink = blend(fg, surface, 0.5);
        assert!(off(text, ink) <= 6, "the text at 50%: {text:?} vs {ink:?}");

        let screen = stage.screen();
        let command = stage
            .cx
            .update(|cx| {
                screen
                    .read(cx)
                    .text_input(Scope::User, "statusLine.command")
            })
            .expect("the command box");
        stage.set_text(&command, "/bin/sl.sh");
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                command.update(cx, |s, cx| s.focus(window, cx));
            })
            .expect("the window");
        stage.draw();
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
            })
            .expect("the window");
        stage.draw();
        assert_eq!(
            stage.cx.update(|cx| screen
                .read(cx)
                .draft(Scope::User)
                .and_then(|d| d["statusLine"]["command"].as_str().map(str::to_owned))),
            Some("/bin/sl.sh".to_owned()),
            "the command is set"
        );
        let (surface, _, text) = dimmed(&mut stage, "Refresh interval (s)");
        assert!(off(surface, panel_2) <= 1, "enabled: {surface:?}");
        assert!(off(text, fg) <= 6, "the text at full: {text:?} vs {fg:?}");
    }

    /// The fixture's import, its second request held (a step in flight).
    struct HeldSecond(Arc<FixtureSettingsData>, AtomicUsize);

    impl SettingsData for HeldSecond {
        fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value> {
            self.0.settings(scope, cwd)
        }
        fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SaveFuture {
            self.0.save(scope, cwd, settings)
        }
        fn export_bundle(&self) -> SettingsFuture<Vec<u8>> {
            self.0.export_bundle()
        }
        fn import_bundle(&self, text: String) -> SettingsFuture<Value> {
            if self.1.fetch_add(1, Ordering::SeqCst) == 0 {
                self.0.import_bundle(text)
            } else {
                Box::pin(futures::future::pending())
            }
        }
        fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
            self.0.save_patch(scope, cwd, patch)
        }
        fn resolve_import(&self, id: &str, ws: i64, decision: Value) -> SettingsFuture<Value> {
            self.0.resolve_import(id, ws, decision)
        }
        fn cancel_import(&self, import_id: &str) -> SettingsFuture<()> {
            self.0.cancel_import(import_id)
        }
        fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
            self.0.advisor_access()
        }
    }

    /// T07b2d6h: the import's rename box is `disabled={busy}` with
    /// `disabled:opacity-40` (ImportHealDialog.tsx:280, :282): while a step
    /// runs its surface is panel-2 at 40% over the dialog and its text the
    /// foreground at 40%.
    #[test]
    fn the_rename_box_dims_to_40_percent_while_a_step_runs() {
        let data = Arc::new(
            FixtureSettingsData::new(HashMap::from([(Scope::User, user_file())]))
                .with_import(vec![paused_collision()]),
        );
        let Some(mut stage) = Stage::open_data(Arc::new(HeldSecond(data, AtomicUsize::new(0))))
        else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel_2, fg) = (rgb(p.panel_2), rgb(p.foreground));
        let screen = stage.screen();
        let post = |stage: &mut Stage| {
            stage
                .cx
                .update(|cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
            stage.draw();
        };
        post(&mut stage);
        let rename = stage
            .cx
            .update(|cx| screen.read(cx).import_rename_input())
            .expect("the rename box");
        stage.set_text(&rename, "Laptop copy");
        let name = "Rename incoming\u{2026}";
        let (surface, _, text) = dimmed(&mut stage, name);
        assert!(off(surface, panel_2) <= 1, "enabled: {surface:?}");
        assert!(off(text, fg) <= 6, "the text at full: {text:?} vs {fg:?}");

        // A step in flight.
        post(&mut stage);
        let (surface, under, text) = dimmed(&mut stage, name);
        let dim = blend(panel_2, under, 0.4);
        assert!(
            off(surface, dim) <= 2,
            "busy: {surface:?}, panel-2 at 40% over {under:?} is {dim:?}"
        );
        let ink = blend(fg, surface, 0.4);
        assert!(off(text, ink) <= 6, "the text at 40%: {text:?} vs {ink:?}");
    }

    /// The probed control `id`'s icon as drawn: its ink's `(left, top,
    /// right, bottom)` against the control's box, and its strongest pixel,
    /// over `surface` (the button's fill 2 px in at mid-height).
    fn icon_ink(stage: &mut Stage, id: &str) -> ([f32; 4], [u8; 3], [u8; 3]) {
        let b = stage.node(id);
        let (l, t) = (f32::from(b.left()), f32::from(b.top()));
        let (r, bt) = (f32::from(b.right()), f32::from(b.bottom()));
        let shot = stage.screenshot();
        let surface = shot.at(l + 2., (t + bt) / 2.);
        let (ink, strongest) = shot
            .ink(area(l + 1., t + 1., r - 1., bt - 1.), surface)
            .unwrap_or_else(|| panic!("{id}: no icon"));
        (
            [ink[0] - l, ink[1] - t, ink[2] - l, ink[3] - t],
            strongest,
            surface,
        )
    }

    /// U21p13q: the auto-compact field's buttons draw their lucide icons
    /// (page.tsx:2519-2534, :2595-2603): each icon's ink inside the middle
    /// 12 px of its 22 px button (`p-1` and the border), on `panel-2`; the
    /// remove's `Trash2` muted and red-400 on hover; the add's `Plus` in the
    /// accent, at 40 % while it is disabled. Not "Add" / "Remove" text.
    #[test]
    fn the_auto_compact_buttons_draw_their_icons() {
        let Some(mut stage) = Stage::open_with(
            json!({ "modelSettings": { "claude-x": { "autoCompactWindow": 200000 } } }),
        ) else {
            return;
        };
        let p = Tokens::of(ThemeName::Dark).palette;
        let (panel_2, muted, accent) = (rgb(p.panel_2), rgb(p.muted), rgb(p.accent));
        let red_400 = rgb(claudius_theme::tailwind::color("red-400").expect("red-400"));
        let away = point(px(SIZE.0 - 40.), px(SIZE.1 - 40.));
        stage.pointer(away);
        stage.query("autocompact");
        let inside = |ink: [f32; 4], id: &str| {
            assert!(
                ink[0] >= 5. && ink[1] >= 5. && ink[2] <= 17. && ink[3] <= 17.,
                "{id}: the icon's ink {ink:?} is inside the middle 12 px"
            );
            assert!(
                ink[2] - ink[0] >= 8. && ink[3] - ink[1] >= 8.,
                "{id}: the icon is drawn whole: {ink:?}"
            );
        };

        // The remove: a muted Trash2, red-400 under the pointer.
        let (ink, strongest, surface) = icon_ink(&mut stage, "acw-remove-claude-x");
        assert!(off(surface, panel_2) <= 1, "panel-2: {surface:?}");
        inside(ink, "remove");
        assert!(off(strongest, muted) <= 12, "muted: {strongest:?}");
        let remove = stage.node("acw-remove-claude-x");
        stage.pointer(remove.center());
        let (_, hovered, _) = icon_ink(&mut stage, "acw-remove-claude-x");
        assert!(
            off(hovered, red_400) < off(hovered, muted),
            "hovered, red-400: {hovered:?} vs {red_400:?}"
        );
        stage.pointer(away);

        // The add, enabled by a model and a window: the accent's Plus.
        let screen = stage.screen();
        let editor = |stage: &mut Stage, key: &str| {
            stage
                .cx
                .update(|cx| screen.read(cx).text_input(Scope::User, key))
                .unwrap_or_else(|| panic!("no editor {key}"))
        };
        let disabled = icon_ink(&mut stage, "auto-compact-window-add");
        let (model, window) = (
            editor(&mut stage, "acw:new-model"),
            editor(&mut stage, "acw:new-window"),
        );
        stage.set_text(&model, "claude-y");
        stage.set_text(&window, "auto");
        let (ink, strongest, surface) = icon_ink(&mut stage, "auto-compact-window-add");
        assert!(off(surface, panel_2) <= 1, "panel-2: {surface:?}");
        inside(ink, "add");
        assert!(
            off(strongest, accent) <= 12,
            "the accent: {strongest:?} vs {accent:?}"
        );
        // Disabled (both boxes blank): the same Plus at 40 %.
        let (ink, dim, surface) = disabled;
        inside(ink, "disabled add");
        let want = blend(accent, surface, 0.4);
        assert!(
            off(dim, want) <= 12,
            "disabled, the accent at 40 %: {dim:?} vs {want:?}"
        );
    }
}

// ---- U21p13l: the text boxes --------------------------------------------------

/// A TS text box as headless Chromium draws it
/// (`rust/scripts/settings-inputs-chromium.test.mjs`): its height, its
/// padding left and right, and above and below, its face, size and line;
/// a 1 px border, a 6 px radius.
#[derive(Clone, Copy, Debug)]
struct Look {
    height: f32,
    pad_x: f32,
    pad_y: f32,
    mono: bool,
    size: f32,
    line: f32,
}

/// `px-2 py-1.5 font-mono text-xs`.
const MONO_XS: Look = Look {
    height: 30.,
    pad_x: 8.,
    pad_y: 6.,
    mono: true,
    size: 12.,
    line: 16.,
};
/// `px-2 py-1 font-mono text-[11px]`, the page's 1.5 line.
const MONO_11: Look = Look {
    height: 26.5,
    pad_x: 8.,
    pad_y: 4.,
    mono: true,
    size: 11.,
    line: 16.5,
};
/// `px-2 py-1 text-[11px]`.
const SANS_11: Look = Look {
    mono: false,
    ..MONO_11
};
/// `px-1.5 py-1 font-mono text-[10px]`.
const MONO_10: Look = Look {
    height: 25.,
    pad_x: 6.,
    pad_y: 4.,
    mono: true,
    size: 10.,
    line: 15.,
};
/// `px-2 py-1 font-mono text-xs`.
const MONO_XS_TIGHT: Look = Look {
    height: 26.,
    pad_x: 8.,
    pad_y: 4.,
    mono: true,
    size: 12.,
    line: 16.,
};
/// `px-2 py-1 text-xs`.
const SANS_XS_TIGHT: Look = Look {
    mono: false,
    ..MONO_XS_TIGHT
};

impl Ui {
    /// The text box inside `selector`: its border box (gpui-component's
    /// `Input` frame) and its editor's text box (the `input-state` element).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        use gpui_kit::test::TestQueryExt as _;
        self.reveal(selector);
        let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let within = self.bounds(name);
        self.cx
            .update(|window, _| {
                let elements = window.elements();
                let state = elements.iter().find(|e| {
                    e.path()
                        .last()
                        .is_some_and(|id| id.to_string() == "input-state")
                        && within.contains(&e.bounds().center())
                })?;
                let frame = &state.path()[..state.path().len() - 2];
                let frame = elements.iter().find(|e| e.path() == frame)?;
                Some((frame.bounds(), state.bounds()))
            })
            .unwrap_or_else(|| panic!("{selector} holds no text box"))
    }

    /// The width `text` shapes to in the mono or the UI face at `size`.
    fn shaped_in(&mut self, mono: bool, size: f32, text: &str) -> f32 {
        let text: gpui::SharedString = text.to_owned().into();
        self.cx.update(|window, _| {
            let mut style = window.text_style();
            style.font_family = if mono {
                claudius_gpui_theme::fonts::MONO
            } else {
                claudius_gpui_theme::fonts::SANS
            }
            .into();
            let run = style.to_run(text.len());
            f32::from(
                window
                    .text_system()
                    .shape_line(text.clone(), px(size), &[run], None)
                    .width,
            )
        })
    }

    /// The box inside `selector` is drawn as `look`; its editor `input`
    /// lays its text out in `look`'s face and size, on `look`'s line as
    /// GPUI rounds it to a whole pixel (16.5 px is 17), centred in the
    /// box's padding box.
    #[track_caller]
    fn assert_look(
        &mut self,
        selector: &str,
        look: Look,
        input: Entity<gpui_kit::component::input::InputState>,
    ) {
        let (frame, text) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        assert_eq!(at(frame.size.height), look.height, "{selector}: height");
        assert_eq!(
            at(text.left() - frame.left()),
            1. + look.pad_x,
            "{selector}: the text's left"
        );
        let top = at(text.top() - frame.top());
        let centred = 1. + look.pad_y + (look.line - look.line.round()) / 2.;
        assert!(
            (top - centred).abs() <= 0.5,
            "{selector}: the line's top {top}, centred at {centred}"
        );
        let (line, value, drawn) = self.cx.read(|cx| {
            let s = input.read(cx);
            let value = s.value().to_string();
            let drawn = s
                .range_to_bounds(&(0..value.len()))
                .map(|b| f32::from(b.size.width));
            (s.line_height().map(f32::from), value, drawn)
        });
        assert_eq!(line, Some(look.line.round()), "{selector}: line");
        assert!(!value.is_empty(), "{selector}: no text to shape");
        let shaped = self.shaped_in(look.mono, look.size, &value);
        let drawn = drawn.unwrap_or_else(|| panic!("{selector}: text not laid out"));
        assert!(
            (drawn - shaped).abs() < 0.01,
            "{selector}: {value:?} drawn {drawn} wide, {shaped} in the {} face at {} px",
            if look.mono { "mono" } else { "UI" },
            look.size
        );
    }

    fn input_of(&mut self, key: &str) -> Entity<gpui_kit::component::input::InputState> {
        self.read(|s| s.text_input(Scope::User, key))
            .unwrap_or_else(|| panic!("no editor {key}"))
    }
}

/// U21p13l: each text box of the form is the TS's box, not
/// gpui-component's 32 px default in the UI face: its height, padding,
/// face, size and line as Chromium draws the TS's markup, per section:
/// Model & UI, Memory, Worktree, the catalog and "Other"'s rows `px-2
/// py-1.5 font-mono text-xs` (30 px); the Environment boxes, "Other"'s add
/// row, the auto-compact field, the model picker's ids and the rates'
/// models `px-2 py-1 font-mono text-[11px]` (26.5 px); the picker's labels
/// the same in the UI face; the pricing multiplier and the rates' prices
/// `px-1.5 py-1 font-mono text-[10px]` (25 px); the custom thresholds `px-2
/// py-1 font-mono text-xs` (26 px). `w-20` and `w-28` boxes keep their
/// widths.
#[test]
fn each_text_box_is_the_ts_s_box() {
    let mut app = app();
    let file = json!({
        "model": "opus",
        "env": { "FOO": "bar" },
        "customStr": "hi",
        "customNum": 3,
        "cleanupPeriodDays": 30,
        "autoCompactWindow": 200000,
        "modelSettings": { "claude-opus-4-8": { "autoCompactWindow": 300000 } },
        "modelPicker": { "entries": [{ "id": "claude-opus-4-8", "label": "Opus" }] },
        "modelPricing": { "discountMultiplier": 0.9, "rates": { "opus": { "input": 15 } } },
        "autoMemoryDirectory": "~/notes",
        "worktree": { "sparsePaths": ["apps/web"] },
    });
    let mut ui = open(&mut app, fixture(file));
    // The empty boxes get text to shape.
    ui.type_in("env-new-key", "KEY_1");
    ui.type_in("env-new-value", "v a l");
    ui.type_in("other-new-key", "newKey");
    ui.type_in("catalog-input-acw:new-model", "claude-x");
    ui.type_in("catalog-input-acw:new-window", "200k");
    let (env_key, env_value) = ui.read(|s| s.env_add_inputs()).expect("the add row");
    let boxes: [(&str, &str, Look); 21] = [
        ("settings-input-model", "model", MONO_XS),
        (
            "settings-input-autoMemoryDirectory",
            "autoMemoryDirectory",
            MONO_XS,
        ),
        (
            "settings-input-worktree.sparsePaths",
            "worktree.sparsePaths",
            MONO_XS,
        ),
        (
            "catalog-input-catalog:cleanupPeriodDays",
            "catalog:cleanupPeriodDays",
            MONO_XS,
        ),
        ("other-input-customStr", "other:customStr", MONO_XS),
        ("other-input-customNum", "other:customNum", MONO_XS),
        ("env-value-0", "env.FOO", MONO_11),
        ("env-new-key", "", MONO_11),
        ("env-new-value", "", MONO_11),
        ("other-new-key", "other-new:name", MONO_11),
        ("catalog-input-acw:top", "acw:top", MONO_11),
        (
            "catalog-input-acw:model:claude-opus-4-8",
            "acw:model:claude-opus-4-8",
            MONO_11,
        ),
        ("catalog-input-acw:new-model", "acw:new-model", MONO_11),
        ("catalog-input-acw:new-window", "acw:new-window", MONO_11),
        ("catalog-input-mp:id:0", "mp:id:0", MONO_11),
        ("catalog-input-pr:key:0", "pr:key:0", MONO_11),
        ("catalog-input-mp:label:0", "mp:label:0", SANS_11),
        ("catalog-input-pr:discount", "pr:discount", MONO_10),
        ("catalog-input-pr:input:0", "pr:input:0", MONO_10),
        (
            "rate-limit-custom",
            "rateLimitWarning.custom",
            MONO_XS_TIGHT,
        ),
        (
            "context-warning-custom",
            "contextWarning.custom",
            MONO_XS_TIGHT,
        ),
    ];
    for (selector, key, look) in boxes {
        let input = match selector {
            "env-new-key" => env_key.clone(),
            "env-new-value" => env_value.clone(),
            _ => ui.input_of(key),
        };
        ui.assert_look(selector, look, input);
    }
    // `w-20` and `w-28`.
    for (selector, width) in [
        ("rate-limit-custom", 80.),
        ("context-warning-custom", 80.),
        ("catalog-input-pr:discount", 80.),
        ("catalog-input-acw:model:claude-opus-4-8", 112.),
        ("catalog-input-acw:new-window", 112.),
    ] {
        let (frame, _) = ui.text_box(selector);
        assert_eq!(f32::from(frame.size.width), width, "{selector}: width");
    }
}

/// U21p13l: the import's rename box is `w-44 px-2 py-1 text-xs` in the UI
/// face (ImportHealDialog.tsx:282): 176 x 26 px.
#[test]
fn the_rename_box_is_the_ts_s_box() {
    let mut app = app();
    let data = Arc::new(
        FixtureSettingsData::new(HashMap::from([(Scope::User, user_file())]))
            .with_import(vec![paused_collision()]),
    );
    let mut ui = open(&mut app, data);
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    ui.type_in("import-collision-rename-input", "Laptop copy");
    let rename = ui
        .read(|s| s.import_rename_input())
        .expect("the rename box");
    ui.assert_look("import-collision-rename-input", SANS_XS_TIGHT, rename);
    let (frame, _) = ui.text_box("import-collision-rename-input");
    assert_eq!(f32::from(frame.size.width), 176.);
}

/// `py-1 pl-8 pr-7 text-xs` (page.tsx:301): 26 px, the text 33 px in.
const SEARCH: Look = Look {
    pad_x: 32.,
    ..SANS_XS_TIGHT
};

/// U21p13o: the header's search box is the TS's `py-1 pl-8 pr-7 text-xs`
/// in the UI face (page.tsx:298-302), as headless Chromium draws it
/// (`rust/scripts/settings-inputs-chromium.test.mjs`): 26 px tall and
/// `max-w-md` (448 px) wide, its text 33 px in from the left and 29 px clear
/// of the right; its search icon (:296) 14 px, 10 px in and centred; its
/// clear button (:304-312) 20 px, 6 px in from the right and centred.
/// gpui-component's `Input::h` sizes only a multi-line box, so the old
/// `.h(px(26.))` left it at its 32 px default, and it had no icon.
#[test]
fn the_search_box_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("mod");
    let search = ui.read(|s| s.search_input()).expect("the search box");
    ui.assert_look("settings-search", SEARCH, search);
    let at = |v: gpui::Pixels| f32::from(v);
    let (frame, text) = ui.text_box("settings-search");
    assert_eq!(at(frame.size.width), 448., "max-w-md");
    assert_eq!(at(frame.right() - text.right()), 29., "pr-7 and the border");

    let icon = ui.bounds("settings-search-icon");
    assert_eq!((at(icon.size.width), at(icon.size.height)), (14., 14.));
    assert_eq!(at(icon.left() - frame.left()), 10., "left-2.5");
    assert_eq!(at(icon.top() - frame.top()), 6., "centred");

    let clear = ui.bounds("settings-search-clear");
    assert_eq!((at(clear.size.width), at(clear.size.height)), (20., 20.));
    assert_eq!(at(frame.right() - clear.right()), 6., "right-1.5");
    assert_eq!(at(clear.top() - frame.top()), 3., "centred");

    // Cleared, the box keeps its size and its icon, without the button.
    ui.click("settings-search-clear");
    assert_eq!(ui.read(|s| s.query().to_owned()), "");
    assert!(!ui.drawn("settings-search-clear"));
    let (empty, _) = ui.text_box("settings-search");
    assert_eq!(at(empty.size.height), 26.);
    assert!(ui.drawn("settings-search-icon"));
}

/// U21p13q: the auto-compact field's buttons are the TS's `p-1` icon
/// buttons (page.tsx:2519-2534, :2595-2603; `settings-inputs-chromium.
/// test.mjs`): 22 px squares (the border, `p-1` and a 12 px icon), each
/// centred on its row's 26.5 px boxes (`items-center`). Not "Add" /
/// "Remove" text buttons.
#[test]
fn the_auto_compact_buttons_are_22_px_icon_squares() {
    let mut app = app();
    let mut ui = open(
        &mut app,
        fixture(json!({ "modelSettings": { "claude-x": { "autoCompactWindow": 200000 } } })),
    );
    ui.query("autocompact");
    let at = |v: gpui::Pixels| f32::from(v);
    for (button, beside) in [
        ("acw-remove-0", "catalog-input-acw:model:claude-x"),
        ("auto-compact-window-add", "catalog-input-acw:new-window"),
    ] {
        let b = ui.bounds(button);
        let row = ui.bounds(beside);
        assert_eq!(
            (at(b.size.width), at(b.size.height)),
            (22., 22.),
            "{button}"
        );
        // Chromium's 2.25 px; GPUI places the button on a device pixel.
        let (top, centred) = (
            at(b.top() - row.top()),
            at(row.size.height - b.size.height) / 2.,
        );
        assert!(
            (top - centred).abs() <= 0.25,
            "{button} is {top} px under {beside}'s top, centred is {centred}"
        );
    }
}

#[test]
fn a_turned_off_advisor_keeps_only_what_is_saved() {
    use claudius_core::advisor;
    advisor::fix_clock(Some(advisor::OFF_AT_MS));
    let mut app = app();
    let data = fixture(json!({"advisorModel": "claude-opus-4-8"}));
    let mut ui = open(&mut app, data);
    ui.query("advisor");
    // Opus 4.8 (saved) and "No advisor"; not Opus 5.5 or Sonnet 5.
    assert!(ui.drawn("advisor-setting-option-1") && ui.drawn("advisor-setting-option-3"));
    assert!(!ui.drawn("advisor-setting-option-0") && !ui.drawn("advisor-setting-option-2"));
    assert!(ui.drawn("advisor-setting-off"));
    advisor::fix_clock(None);

    // Kept by the file's own `env` block.
    advisor::fix_clock(Some(advisor::OFF_AT_MS));
    let kept = json!({"env": {"CLAUDE_CODE_ENABLE_DEPRECATED_ADVISOR": "1"}});
    let mut ui = open(&mut app, fixture(kept));
    ui.query("advisor");
    assert!(ui.drawn("advisor-setting-option-0") && !ui.drawn("advisor-setting-off"));
    advisor::fix_clock(None);
}

/// GF288: the "change threshold" links' address opens the page at the
/// rate-limit section, as the browser's hash scroll does.
#[test]
fn the_threshold_link_lands_on_the_rate_limit_section() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.cx.simulate_resize(size(px(1440.), px(500.)));
    ui.settle();
    let view = ui.cx.debug_bounds("settings-scroll").expect("the page");
    let before = ui.cx.debug_bounds("rate-limit-section").expect("drawn");
    assert!(before.top() > view.bottom(), "{before:?} in {view:?}");
    let shell = ui.shell.clone();
    ui.cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.open_url(claudius_chat::rate_limit::THRESHOLD_HREF, cx)
        })
    });
    ui.settle();
    let after = ui.cx.debug_bounds("rate-limit-section").expect("drawn");
    assert!(
        (after.top() - view.top()).abs() < px(1.),
        "{after:?} in {view:?}"
    );
}

/// GF74: `/settings#mcp` opens the page at the MCP section.
#[test]
fn the_mcp_link_lands_on_the_mcp_section() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.cx.simulate_resize(size(px(1440.), px(500.)));
    ui.settle();
    let view = ui.cx.debug_bounds("settings-scroll").expect("the page");
    let before = ui.cx.debug_bounds("mcp-section").expect("drawn");
    assert!(before.top() > view.bottom(), "{before:?} in {view:?}");
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.open_url("/settings#mcp", cx)));
    ui.settle();
    let after = ui.cx.debug_bounds("mcp-section").expect("drawn");
    assert!(
        after.top() >= view.top() - px(1.) && after.top() < view.bottom() - px(100.),
        "{after:?} in {view:?}"
    );
}

/// GF271: taking a variable out leaves the others in the file's order.
#[test]
fn removing_a_variable_keeps_the_order_of_the_rest() {
    let mut app = app();
    let data = fixture(json!({ "env": { "D": "4", "A": "1", "C": "3", "B": "2" } }));
    let mut ui = open(&mut app, data);
    ui.query("environment");
    ui.click("env-remove-0");
    let env = ui.draft_key(Scope::User, "env").unwrap();
    assert_eq!(env.to_string(), r#"{"A":"1","C":"3","B":"2"}"#);
}

// ---- GF842, GF273, GF594 ------------------------------------------------------

/// GF842: the custom thresholds read their box as `parseInt` does, an empty
/// one being the default, and the box shows what was stored.
#[test]
fn a_custom_threshold_takes_an_empty_or_fractional_text() {
    let mut app = app();
    let store = LocalStore::in_memory();
    let mut ui = open_with_store(&mut app, fixture(json!({})), store);
    for (key, stored_as, default) in [
        (
            "rateLimitWarning.custom",
            "claudius.rateLimitWarningPct",
            "50",
        ),
        ("contextWarning.custom", "claudius.contextWarningPct", "90"),
    ] {
        let input = ui.read(|s| s.text_input(Scope::User, key)).unwrap();
        let mut apply = |text: &str| {
            ui.cx.update(|window, cx| {
                input.update(cx, |s, cx| {
                    s.focus(window, cx);
                    s.set_value(text.to_owned(), window, cx);
                });
            });
            ui.settle();
            ui.cx.simulate_keystrokes("enter");
            ui.settle();
            let shell = ui.shell.clone();
            let stored = ui
                .cx
                .read(|cx| shell.read(cx).store().get(stored_as).map(str::to_owned));
            let shown = ui.cx.update(|_, cx| input.read(cx).value().to_string());
            (stored.unwrap_or_default(), shown)
        };
        let both = |v: &str| (v.to_owned(), v.to_owned());
        assert_eq!(apply("75.5"), both("75"), "{key}");
        assert_eq!(apply("75.9"), both("75"), "{key}: the same value again");
        assert_eq!(apply(""), both(default), "{key}");
        assert_eq!(apply(""), both(default), "{key}: empty at the default");
        assert_eq!(apply("400"), both("100"), "{key}");
    }
}

/// GF842, GF273: the status line's boxes show what was stored: the script
/// trimmed, the interval a plain number.
#[test]
fn the_status_line_boxes_show_what_they_store() {
    let mut app = app();
    let file = json!({
        "statusLine": { "type": "command", "command": "/bin/a.sh", "refreshInterval": 30.0 },
    });
    let mut ui = open(&mut app, fixture(file));
    let mut apply = |key: &str, text: Option<&str>| {
        let input = ui.read(|s| s.text_input(Scope::User, key)).unwrap();
        if let Some(text) = text {
            ui.cx.update(|window, cx| {
                input.update(cx, |s, cx| {
                    s.focus(window, cx);
                    s.set_value(text.to_owned(), window, cx);
                });
            });
            ui.settle();
            ui.cx.simulate_keystrokes("enter");
            ui.settle();
        }
        let line = ui.read(|s| s.draft(Scope::User).cloned());
        let shown = ui.cx.update(|_, cx| input.read(cx).value().to_string());
        (line.map(|d| d["statusLine"].clone()), shown)
    };
    let interval = "statusLine.refreshInterval";
    assert_eq!(apply(interval, None).1, "30", "the file's 30.0");
    let (line, shown) = apply("statusLine.command", Some("  /bin/b.sh "));
    assert_eq!(line.unwrap()["command"], json!("/bin/b.sh"));
    assert_eq!(shown, "/bin/b.sh");
    let (line, shown) = apply(interval, Some("45"));
    assert_eq!(line.unwrap()["refreshInterval"].to_string(), "45");
    assert_eq!(shown, "45");
}

/// GF273: a value outside a list shows the list's first option, as React's
/// `<select>` does, and "Chat" leads back to the chat.
#[test]
fn an_unlisted_value_shows_the_first_option_and_chat_leads_back() {
    probe::enable();
    let mut app = app();
    let file = json!({ "theme": "my-theme", "effortLevel": "unheard-of" });
    let mut ui = open(&mut app, fixture(file));
    for (id, first) in [
        ("settings-theme", "(unset)"),
        ("catalog-effortLevel", "Default"),
    ] {
        let select = ui.cx.update(|window, _| probe::find(window, id)).unwrap();
        assert_eq!(select.value(), Some(first), "{id}");
    }
    ui.click("settings-back-chat");
    let shell = ui.shell.clone();
    let route = ui.cx.read(|cx| shell.read(cx).state().route().clone());
    assert!(
        matches!(
            &route,
            Route::Workspace {
                page: claudius_app::route::WorkspacePage::Chat { .. },
                ..
            }
        ),
        "{route:?}"
    );
}

/// GF594: a second Enter on a Remove doesn't remove the row that took its
/// place.
#[test]
fn enter_twice_on_a_remove_removes_one_row() {
    let mut app = app();
    let window = |n: u64| json!({ "autoCompactWindow": n });
    let file = json!({
        "env": { "A": "1", "B": "2", "C": "3" },
        "modelSettings": { "m-a": window(200_000), "m-b": window(200_000), "m-c": window(200_000) },
    });
    let mut ui = open(&mut app, fixture(file));
    for (query, button, key, left) in [
        ("env", "env-remove-0", "env", json!({ "B": "2", "C": "3" })),
        (
            "autocompact",
            "acw-remove-0",
            "modelSettings",
            json!({ "m-b": window(200_000), "m-c": window(200_000) }),
        ),
    ] {
        ui.query(query);
        // Pressed and let go outside: it has the focus, and nothing went.
        ui.reveal(button);
        let name: &'static str = button;
        let at = ui.cx.debug_bounds(name).unwrap().center();
        ui.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        ui.cx.simulate_mouse_up(
            at + point(px(-300.), px(0.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        ui.settle();
        for _ in 0..2 {
            let enter = Keystroke::parse("enter").unwrap();
            ui.cx.simulate_event(KeyDownEvent {
                keystroke: enter.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            ui.cx.simulate_event(KeyUpEvent { keystroke: enter });
            ui.settle();
        }
        assert_eq!(ui.draft_key(Scope::User, key), Some(left), "{key}");
    }
}
