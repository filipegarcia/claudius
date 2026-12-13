//! The Settings page's accessibility (U22j, U21k1) through claudius-a11y's
//! probe and the keyboard, in the shell's headless window over in-memory
//! settings: every control of `app/settings/page.tsx` and
//! `components/settings/*.tsx` that the native page draws is a named
//! Button, CheckBox, Switch, RadioButton or Link with its state on the
//! node, and Tab reaches the header's controls in the DOM's order. macOS
//! (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::Arc;

use claudius_a11y::{Role, Toggled, probe};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::{Scope, SettingsData};
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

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
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    // Tall, so that every card is on screen and can be clicked.
    cx.simulate_resize(size(px(1440.), px(9000.)));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(data, "/launch/dir".into(), cx);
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

    fn click(&mut self, selector: &str) {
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

    fn type_in(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_input(text);
        self.settle();
    }
}

impl Ui {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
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

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    /// The theme chip at `index` (its id is the pair `("theme", index)`).
    fn find_theme(&mut self, index: usize) -> probe::Snapshot {
        let name = ThemeName::ALL[index].label();
        self.one(Role::Button, name)
    }

    /// A click at the middle of the probed control `id` (for one without
    /// a `debug_selector`).
    fn click_node(&mut self, id: &str) {
        let b = self
            .find(id)
            .bounds
            .unwrap_or_else(|| panic!("{id} has no bounds"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn maybe(&mut self, id: &str) -> Option<probe::Snapshot> {
        self.cx.update(|window, _| probe::find(window, id))
    }

    /// The drawn controls with this role and name.
    fn named(&mut self, role: Role, name: &str) -> Vec<probe::Snapshot> {
        self.cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.role() == Some(role) && s.name() == Some(name))
                .collect()
        })
    }

    /// The one drawn control with this role and name.
    fn one(&mut self, role: Role, name: &str) -> probe::Snapshot {
        let mut found = self.named(role, name);
        assert_eq!(found.len(), 1, "{role:?} {name:?}");
        found.pop().unwrap()
    }
}

fn fixture(user: Value) -> Arc<FixtureSettingsData> {
    Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, user),
        (Scope::Project, json!({ "outputStyle": "Explanatory" })),
        (Scope::Local, json!({})),
    ])))
}

fn user_file() -> Value {
    json!({
        "model": "opus",
        "env": { "FOO": "bar" },
        "customFlag": true,
        "customNum": 3,
    })
}

fn button(s: &probe::Snapshot, name: &str) {
    assert_eq!((s.role(), s.name()), (Some(Role::Button), Some(name)));
    assert!(s.focusable() && s.clickable(), "{name}");
    assert!(!s.disabled(), "{name}");
}

#[test]
fn the_header_s_buttons_are_named_and_save_is_disabled_until_an_edit() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // page.tsx:300-325.
    button(&ui.find("settings-refresh"), "Refresh");
    button(&ui.find("settings-mode-toggle"), "Raw JSON");
    let save = ui.find("save-draft");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled() && !save.focusable() && !save.clickable());
    // The mode toggle is renamed by a press (page.tsx:316).
    ui.click("settings-mode-toggle");
    button(&ui.find("settings-mode-toggle"), "Form");
    ui.click("settings-mode-toggle");
    // An edit enables Save.
    ui.query("syncClaudeAiPlugins");
    ui.click("flag-syncClaudeAiPlugins");
    button(&ui.find("save-draft"), "Save");
    // page.tsx:288-296, :353-358: the search's two clear buttons.
    button(&ui.find("settings-search-clear"), "Clear search");
    button(&ui.find("settings-clear-filter"), "Clear filter");
}

#[test]
fn the_scope_tabs_the_editors_and_the_themes_are_buttons_named_by_their_text() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // page.tsx:363-376.
    for name in ["User", "Project", "Local"] {
        button(&ui.one(Role::Button, name), name);
    }
    // page.tsx:386-398: the `title` (the URL scheme) describes the chip.
    let editor = ui.find("editor-0");
    button(&editor, "VS Code");
    assert_eq!(editor.description(), Some("vscode://file/<path>:<line>"));
    // page.tsx:411-431.
    let theme = ui.find_theme(0);
    assert_eq!(theme.role(), Some(Role::Button));
    assert_eq!(theme.name(), Some(ThemeName::ALL[0].label()));
    // page.tsx:489-505: both lines of text.
    let link = ui.find("link-target-0");
    assert_eq!(link.role(), Some(Role::Button));
    let name = link.name().unwrap().to_owned();
    assert!(name.starts_with("Default browser "), "{name}");
    // FilePermissionsSection.tsx:37-44.
    button(&ui.find("file-permissions-open"), "Open permissions setup");
}

#[test]
fn a_flag_row_is_a_switch_named_by_its_label_that_says_whether_it_is_on() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("syncClaudeAiPlugins");
    let row = ui.find("flag-syncClaudeAiPlugins");
    assert_eq!(row.role(), Some(Role::Switch));
    // page.tsx:888-911: the `<label>`'s text, the key then its description.
    let name = row.name().unwrap().to_owned();
    assert!(
        name.starts_with("syncClaudeAiPlugins Sync plugins you've enabled on claude.ai"),
        "{name}"
    );
    assert!(name.ends_with("On by default."), "{name}");
    assert_eq!(row.toggled(), Some(Toggled::True));
    assert!(row.focusable() && row.clickable());
    assert!(ui.drawn("flag-syncClaudeAiPlugins-on"));
    ui.click("flag-syncClaudeAiPlugins");
    assert_eq!(
        ui.find("flag-syncClaudeAiPlugins").toggled(),
        Some(Toggled::False)
    );
    assert!(ui.drawn("flag-syncClaudeAiPlugins-off"));
}

#[test]
fn the_browser_stored_checkboxes_say_whether_they_are_checked() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // page.tsx:443-453, ResumeFromSummarySection.tsx:36-50,
    // GoalBannerSection.tsx:32-46: each named by its `<label>`'s text.
    for (id, name) in [
        (
            "previews-toggle",
            "Show file previews — images (PNG, GIF, SVG, …) and rendered HTML",
        ),
        (
            "resume-summary-toggle",
            "Offer to resume idle sessions from a summary On by default. “Don't ask me again” on the offer turns this off.",
        ),
        (
            "goal-banner-toggle",
            "Show the session goal prompt On by default. Turn off to hide the empty “Set a session goal” row (same as dismissing it with the × on the banner).",
        ),
    ] {
        let before = ui.find(id);
        assert_eq!(
            (before.role(), before.name()),
            (Some(Role::CheckBox), Some(name))
        );
        assert!(before.focusable() && before.clickable(), "{id}");
        // All three are on by default (media-pref, resume-summary and
        // goal-banner stores), and the fixture changes none.
        let was = before.toggled().expect(id);
        assert_eq!(was, Toggled::True, "{id}: checked by default");
        ui.click_node(id);
        let now = ui.find(id).toggled().expect(id);
        assert_ne!(now, Toggled::Mixed);
        assert_ne!(now, was, "{id}: a press flips the node's state");
    }
}

#[test]
fn the_presets_are_buttons_described_by_their_titles_and_auto_is_disabled_at_auto() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // RateLimitWarningSection.tsx:54-72.
    let rate = ui.find("rate-preset-0");
    button(&rate, "Always 0%");
    assert_eq!(
        rate.description(),
        Some("Show every rate-limit event the SDK fires.")
    );
    let last = ui.find("rate-preset-4");
    assert!(last.name().unwrap().ends_with(" rejection only"));
    // ContextWarningSection.tsx:47-65.
    let context = ui.find("context-preset-0");
    button(&context, "Early ≥ 75%");
    assert_eq!(
        context.description(),
        Some("Heads-up with plenty of headroom left.")
    );
    assert!(
        ui.find("context-preset-4")
            .name()
            .unwrap()
            .ends_with(" off")
    );
    // ChatSizeSection.tsx:92-110.
    let fit = ui.find("chat-fit");
    button(&fit, "Fit");
    assert_eq!(
        fit.description(),
        Some("Set the column to the full width of the preview pane")
    );
    let auto = ui.find("chat-auto");
    assert_eq!(
        (auto.role(), auto.name()),
        (Some(Role::Button), Some("Auto"))
    );
    assert_eq!(auto.description(), Some("Restore the responsive default"));
    assert!(auto.disabled(), "both sizes are automatic");
    ui.click_node("chat-fit");
    assert!(
        !ui.find("chat-auto").disabled(),
        "a fitted column can be reset"
    );
}

#[test]
fn the_environment_and_other_rows_have_their_roles_and_names() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // page.tsx:933-943 (named by its `title`), :960-972.
    button(&ui.find("env-remove-0"), "Remove");
    button(&ui.find("env-add"), "Add");
    // page.tsx:1561-1571: a checkbox named by its key.
    let flag = ui.find("other-toggle-customFlag");
    assert_eq!(
        (flag.role(), flag.name()),
        (Some(Role::CheckBox), Some("customFlag"))
    );
    assert_eq!(flag.toggled(), Some(Toggled::True));
    ui.query("other");
    ui.click("other-toggle-customFlag");
    assert_eq!(
        ui.find("other-toggle-customFlag").toggled(),
        Some(Toggled::False)
    );
    // page.tsx:1535-1544.
    button(&ui.find("other-remove-customNum"), "Remove key");
    // page.tsx:1703-1711: disabled until a new name is typed.
    let add = ui.find("other-add-key");
    assert_eq!(
        (add.role(), add.name()),
        (Some(Role::Button), Some("Add key"))
    );
    assert!(add.disabled() && !add.focusable() && !add.clickable());
    ui.type_in("other-new-key", "customNew");
    button(&ui.find("other-add-key"), "Add key");
    ui.type_in("other-new-key", "customNum");
}

#[test]
fn the_advisor_rows_are_radios_in_a_named_group() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("advisor");
    // page.tsx:2672-2676.
    let group = ui.find("advisor-setting-options");
    assert_eq!(group.role(), Some(Role::RadioGroup));
    assert_eq!(
        group.name(),
        Some(claudius_settings::advisor::ADVISOR_HEADER)
    );
    // page.tsx:2681-2712: "No advisor" (the last row) is checked without a key.
    let checked = |ui: &mut Ui| -> Vec<bool> {
        (0..4)
            .map(|i| {
                let row = ui.find(&format!("advisor-setting-option-{i}"));
                assert_eq!(row.role(), Some(Role::RadioButton), "{i}");
                assert!(row.focusable() && row.clickable(), "{i}");
                assert!(row.name().is_some_and(|n| !n.is_empty()), "{i}");
                row.toggled() == Some(Toggled::True)
            })
            .collect()
    };
    assert_eq!(checked(&mut ui), [false, false, false, true]);
    ui.click("advisor-setting-option-1");
    assert_eq!(checked(&mut ui), [false, true, false, false]);
    let recommended: Vec<String> = (0..4)
        .filter_map(|i| {
            let name = ui
                .find(&format!("advisor-setting-option-{i}"))
                .name()?
                .to_owned();
            name.ends_with(" recommended").then_some(name)
        })
        .collect();
    assert_eq!(recommended.len(), 1, "{recommended:?}");
    let more = ui.find("advisor-learn-more");
    assert_eq!(more.role(), Some(Role::Link));
    assert!(more.name().unwrap().ends_with(" →"));
}

#[test]
fn the_shortcuts_card_s_buttons_are_named_and_described_by_their_titles() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // ShortcutsSection.tsx:314-341.
    let record = ui.find("shortcut-record-nav.git");
    button(&record, "Record");
    assert_eq!(record.description(), Some("Record a new chord"));
    // ShortcutsSection.tsx:343-352: an icon button named by its `title`.
    button(
        &ui.find("shortcut-disable-nav.git"),
        "Disable this shortcut",
    );
    // A fixed row (U18a3) has no Record button.
    assert!(ui.maybe("shortcut-record-app.quit").is_none());
    // No override yet: no "Reset all" (ShortcutsSection.tsx:96).
    assert!(ui.maybe("shortcuts-reset-all").is_none());
    ui.click("shortcut-disable-nav.git");
    let all = ui.find("shortcuts-reset-all");
    button(&all, "Reset all");
    assert_eq!(
        all.description(),
        Some("Restore every shortcut to its default")
    );
    // ShortcutsSection.tsx:355-364: a disabled chord offers its default back.
    button(
        &ui.find("shortcut-restore-nav.git"),
        "Restore default binding",
    );
    assert!(ui.maybe("shortcut-disable-nav.git").is_none());
    // While it listens the button says so.
    ui.click("shortcut-record-nav.chat");
    let listening = ui.find("shortcut-record-nav.chat");
    button(&listening, "Listening…");
    assert_eq!(
        listening.description(),
        Some("Press the chord, or Esc to cancel")
    );
}

#[test]
fn the_backup_card_s_buttons_are_named_by_their_text() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // BackupSection.tsx:143-215. The primary buttons' ring is the foreground.
    button(&ui.find("backup-export"), "Download bundle");
    button(&ui.find("backup-import-pick"), "Choose file…");
    button(&ui.find("backup-import-paste-toggle"), "Paste JSON instead");
    ui.click("backup-import-paste-toggle");
    button(&ui.find("backup-import-paste-toggle"), "Hide paste");
    // Nothing pasted yet: `disabled`.
    let submit = ui.find("backup-import-paste-submit");
    assert_eq!(
        (submit.role(), submit.name()),
        (Some(Role::Button), Some("Import pasted JSON"))
    );
    assert!(submit.disabled());
}

#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_or_space_presses() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // The search box (page.tsx:280), then Refresh (:300) and the mode
    // toggle (:309).
    ui.click("settings-search");
    ui.keys("tab");
    ui.keys("tab");
    ui.press("enter");
    assert!(ui.read(SettingsScreen::showing_raw), "Enter on Raw JSON");
    ui.press("space");
    assert!(!ui.read(SettingsScreen::showing_raw), "Space on Form");
    // One back is Refresh: a press keeps the form.
    ui.keys("shift-tab");
    ui.press("enter");
    assert!(!ui.read(SettingsScreen::showing_raw));
    ui.keys("tab");
    // Save is disabled (:318), so the next stops are the scope tabs (:363):
    // User, then Project.
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.read(SettingsScreen::active_scope), Scope::User);
    ui.keys("tab");
    ui.press("space");
    assert_eq!(ui.read(SettingsScreen::active_scope), Scope::Project);
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.read(SettingsScreen::active_scope), Scope::Local);
}

#[test]
fn the_keyboard_flips_a_switch_row() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("syncClaudeAiPlugins");
    // The search box, its clear button, Refresh, the mode toggle (Save is
    // disabled), the three scope tabs, "Clear filter", then the Plugins
    // card's first switch.
    ui.click("settings-search");
    for _ in 0..8 {
        ui.keys("tab");
    }
    ui.press("space");
    assert_eq!(
        ui.find("flag-syncClaudeAiPlugins").toggled(),
        Some(Toggled::False)
    );
    ui.press("enter");
    assert_eq!(
        ui.find("flag-syncClaudeAiPlugins").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn the_shortcuts_card_s_keybindings_link_is_a_link_the_keyboard_follows() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    // ShortcutsSection.tsx:87-92: the subtitle's inline `<Link>`.
    let link = ui.find("shortcuts-keybindings-link");
    assert_eq!(
        (link.role(), link.name()),
        (Some(Role::Link), Some("/keybindings"))
    );
    assert!(link.focusable() && link.clickable() && !link.disabled());
    // A pointer click on the paragraph, off the link's words, only takes
    // the focus.
    let shell = ui.shell.clone();
    let route = |ui: &mut Ui| {
        ui.cx
            .read(|cx| format!("{:?}", shell.read(cx).state().route()))
    };
    let before = route(&mut ui);
    ui.click_node("shortcuts-keybindings-link");
    assert_eq!(route(&mut ui), before);
    // Enter follows it.
    ui.press("enter");
    let after = route(&mut ui);
    assert!(after.contains("Keybindings"), "{before} -> {after}");
}
