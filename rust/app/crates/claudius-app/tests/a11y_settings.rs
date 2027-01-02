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
use claudius_core::settings_patch::SettingsPatch;
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::{SaveFuture, Scope, SettingsData, SettingsFuture};
use gpui::{
    AppContext as _, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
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
            let folders = claudius_workspaces_ui::fixture::FixtureWorkspacesData::new("/srv");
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
    // GF282: what describes a chip is also its tooltip.
    for id in [
        "rate-preset-1",
        "context-preset-1",
        "chat-fit",
        "chat-size-full",
    ] {
        let node = ui.find(id);
        let at = node.bounds.expect("drawn").center();
        ui.cx.simulate_mouse_move(at, None, Modifiers::none());
        ui.settle();
        ui.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        ui.settle();
        let tooltip = format!("tooltip: {}", node.description().expect("a title"));
        assert!(ui.cx.debug_bounds(tooltip.leak()).is_some(), "{id}");
    }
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
        Some("Set the column to the current width of the preview pane (a fixed size)")
    );
    let full = ui.find("chat-size-full");
    button(&full, "Full");
    assert_eq!(
        full.description(),
        Some(
            "Let the chat fill the whole pane, and keep filling it as the window or panels resize"
        )
    );
    assert_eq!(full.toggled(), Some(Toggled::False));
    // Pressed (`aria-pressed`), Full's title says how to go back
    // (ChatSizeSection.tsx:114-118), and Fit's stays its own.
    ui.click_node("chat-size-full");
    let full = ui.find("chat-size-full");
    assert_eq!(full.toggled(), Some(Toggled::True));
    assert_eq!(
        full.description(),
        Some("Filling the pane \u{2014} click to go back to the automatic width")
    );
    assert_eq!(
        ui.find("chat-fit").description(),
        Some("Set the column to the current width of the preview pane (a fixed size)")
    );
    assert!(
        !ui.find("chat-auto").disabled(),
        "a Full column can be reset"
    );
    ui.click_node("chat-size-full");
    assert_eq!(ui.find("chat-size-full").toggled(), Some(Toggled::False));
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
    // page.tsx:933-943 (named by its `title`), :1053-1067 (disabled with
    // the KEY blank, U21p13h).
    button(&ui.find("env-remove-FOO"), "Remove");
    let add = ui.find("env-add");
    assert_eq!((add.role(), add.name()), (Some(Role::Button), Some("Add")));
    assert!(add.disabled() && !add.focusable() && !add.clickable());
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

/// U21p13h (b): "Add" is `disabled={!k.trim()}` (page.tsx:1061): marked,
/// no Tab stop and no click while the KEY is blank or spaces, a named
/// button once it holds text. Tab and Shift-Tab pass it by without sticking
/// (`clickable_or_disabled`), and it is a stop again once enabled.
#[test]
fn the_environment_add_leaves_the_tab_ring_until_a_key_is_typed() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("environment");
    let disabled = |ui: &mut Ui| {
        let add = ui.find("env-add");
        assert_eq!((add.role(), add.name()), (Some(Role::Button), Some("Add")));
        assert!(add.disabled() && !add.focusable() && !add.clickable());
    };
    disabled(&mut ui);
    // From the KEY, Tab goes to the value, then on past "Add".
    ui.click("env-new-key");
    let off = ui.lap("tab");
    assert_eq!(off[0].1, Some((LINE, "value".to_owned())));
    assert_eq!(off.last().unwrap().1, Some((LINE, "KEY".to_owned())));
    let back = ui.lap("shift-tab");
    assert_mirrored(&off, &back);

    ui.type_in("env-new-key", "   ");
    disabled(&mut ui);
    ui.type_in("env-new-key", "FOO");
    button(&ui.find("env-add"), "Add");
    let on = ui.lap("tab");
    assert_eq!(on.len(), off.len() + 1, "Add is a stop again");
    assert_eq!(on[0].1, Some((LINE, "value".to_owned())));
    assert_eq!(on[1].1, None, "Add, right after the value");
    let back = ui.lap("shift-tab");
    assert_mirrored(&on, &back);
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
    ui.disabled_button("backup-import-paste-submit", "Import pasted JSON");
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

// ---- text fields (U22k4a) and the Tab ring (U22i1) ---------------------------

/// A stop of the Tab ring: its focus, and its text field's role and name
/// when it is one.
type Stop = (FocusHandle, Option<(Role, String)>);

impl Ui {
    /// The text fields drawn, top to bottom then left to right: the role
    /// and the accessible name of the editor gpui-component draws for each
    /// (U22k4a, through U22h5's probe). A field without a label is named
    /// by its placeholder, and "" is a field with neither.
    fn fields(&mut self) -> Vec<(Role, String)> {
        self.cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .map(|f| {
                    (
                        f.role().expect("a field's role"),
                        f.name().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
    }

    /// The text field that holds the focus: its role and name.
    fn focused_field(&mut self) -> Option<(Role, String)> {
        use gpui_kit::test::TestQueryExt as _;
        self.cx.update(|window, _| {
            window
                .elements()
                .into_iter()
                .filter(|e| {
                    e.path()
                        .last()
                        .is_some_and(|id| id.to_string() == "input-state")
                })
                .find(|e| e.focused() == Some(true))
                .map(|e| {
                    (
                        e.role().expect("a field's role"),
                        e.label().unwrap_or_default().to_owned(),
                    )
                })
        })
    }

    /// The multi-line fields that keep Tab or Shift-Tab for themselves: a
    /// click in each drawn one, then the key. Each is checked on its own,
    /// wherever it sits in the ring.
    fn fields_that_keep_tab(&mut self) -> Vec<(String, &'static str)> {
        let areas: Vec<_> = self.cx.update(|window, _| {
            probe::fields(window)
                .into_iter()
                .filter(|f| f.role() == Some(Role::MultilineTextInput))
                .collect()
        });
        let mut kept = Vec::new();
        for area in areas {
            for key in ["tab", "shift-tab"] {
                self.cx
                    .simulate_click(area.bounds.center(), gpui::Modifiers::none());
                self.settle();
                let before = self.cx.update(|window, cx| window.focused(cx));
                assert!(before.is_some(), "a click focuses {:?}", area.name());
                self.cx.simulate_keystrokes(key);
                self.settle();
                if self.cx.update(|window, cx| window.focused(cx)) == before {
                    kept.push((area.name().unwrap_or_default().to_owned(), key));
                }
            }
        }
        kept
    }

    /// One lap of the Tab ring with `key` ("tab" or "shift-tab"), from the
    /// focused stop back to it: the stop each press lands on. A press that
    /// leaves the focus where it was is a field that keeps the key: the
    /// trap this looks for (a walk that only counts forward to a stop
    /// before the field never sees it, U22kx).
    #[track_caller]
    fn lap(&mut self, key: &str) -> Vec<Stop> {
        let focused = |ui: &mut Self| {
            ui.cx
                .update(|window, cx| window.focused(cx))
                .expect("a focused stop")
        };
        let start = focused(self);
        let mut stops: Vec<Stop> = Vec::new();
        loop {
            let before = focused(self);
            self.cx.simulate_keystrokes(key);
            // One frame is enough to draw the new focus, and this page's
            // ring is long.
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            self.cx.run_until_parked();
            let now = focused(self);
            assert!(
                now != before,
                "{key} stays in {:?}, after {} stops",
                self.focused_field(),
                stops.len()
            );
            let field = self.focused_field();
            let done = now == start;
            stops.push((now, field));
            if done {
                return stops;
            }
            assert!(stops.len() < 400, "{key}: the ring does not close");
        }
    }
}

/// The text fields among a lap's stops, in the lap's order.
fn fields_of(lap: &[Stop]) -> Vec<(Role, &str)> {
    lap.iter()
        .filter_map(|(_, f)| f.as_ref().map(|(role, name)| (*role, name.as_str())))
        .collect()
}

/// A Shift-Tab lap visits the Tab lap's stops in the opposite order (both
/// end on the stop they began on).
#[track_caller]
fn assert_mirrored(forth: &[Stop], back: &[Stop]) {
    let handles = |lap: &[Stop]| lap.iter().map(|(h, _)| h.clone()).collect::<Vec<_>>();
    let (mut f, b) = (handles(forth), handles(back));
    assert_eq!(f.len(), b.len(), "the two laps have as many stops");
    assert!(f.len() > 1, "more than one stop");
    let last = f.len() - 1;
    f[..last].reverse();
    assert!(f == b, "Shift-Tab is Tab backwards");
    for (i, stop) in f.iter().enumerate() {
        assert!(!f[..i].contains(stop), "stop {i} comes twice in one lap");
    }
}

/// A lap's fields from the field named `first` on (a lap starts wherever
/// the focus was).
#[track_caller]
fn starting_at<'a>(fields: Vec<(Role, &'a str)>, first: &str) -> Vec<(Role, &'a str)> {
    let at = fields
        .iter()
        .position(|(_, name)| *name == first)
        .unwrap_or_else(|| panic!("{first:?} is not among {fields:?}"));
    let mut fields = fields;
    fields.rotate_left(at);
    fields
}

const LINE: Role = Role::TextInput;
const AREA: Role = Role::MultilineTextInput;
const SEARCH: (Role, &str) = (LINE, "Search settings");

/// The user file with an object under a key the page has no control for:
/// "Other" draws it as a JSON textarea.
fn user_file_with_json() -> Value {
    let mut file = user_file();
    file["customObj"] = json!({ "a": 1 });
    file
}

impl Ui {
    /// How many drawn text fields have this role and name.
    fn count(&mut self, role: Role, name: &str) -> usize {
        self.fields()
            .iter()
            .filter(|(r, n)| *r == role && n == name)
            .count()
    }

    /// The sliders' accessible names, top to bottom then left to right.
    fn sliders(&mut self) -> Vec<String> {
        self.cx.update(|window, _| {
            probe::sliders(window)
                .iter()
                .map(|s| s.name().unwrap_or_default().to_owned())
                .collect()
        })
    }
}

/// Each text field is named as the React page names it: the search by its
/// `aria-label` (page.tsx:284), a `Field`'s input by its `<label>`
/// (page.tsx:879-885; the Worktree ones hold their hint paragraph too,
/// :713-740), the two "Custom threshold" boxes by their `<label htmlFor>`
/// (RateLimitWarningSection.tsx:77-80, ContextWarningSection.tsx), an
/// "Other" row by its key (page.tsx:1594, :1643), and a field without a
/// label by its placeholder (page.tsx:951, :957, :1689).
#[test]
fn the_text_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file_with_json()));
    for (role, name, count) in [
        (SEARCH.0, SEARCH.1, 1),
        (LINE, "Custom threshold", 2),
        (LINE, "Model", 1),
        (LINE, "Status line script", 1),
        (LINE, "Refresh interval (s)", 1),
        (LINE, "autoMemoryDirectory", 1),
        (LINE, "claudeMdExcludes (comma-separated globs)", 1),
        (
            LINE,
            "sparsePaths (comma-separated dirs) Directories to include when creating worktrees, via git sparse-checkout (cone mode). Dramatically faster in large monorepos.",
            1,
        ),
        (
            LINE,
            "symlinkDirectories (comma-separated dirs) Directories symlinked from the main repository to each worktree to avoid disk bloat.",
            1,
        ),
        // Environment: the add row's two fields; a row's value field has
        // no label and no placeholder (page.tsx:925-931), so no name.
        (LINE, "KEY", 1),
        (LINE, "value", 1),
        (LINE, "", 1),
        // Other: a scalar row, a JSON row (a textarea), the new key.
        (LINE, "customNum", 1),
        (AREA, "customObj", 1),
        (LINE, "newSettingKey", 1),
    ] {
        assert_eq!(ui.count(role, name), count, "{role:?} {name:?}");
    }
    // The paste box has no label: its placeholder (BackupSection.tsx:205).
    let paste = "Paste the contents of a previously-exported claudius-backup-*.json here.";
    assert_eq!(ui.count(AREA, paste), 0);
    ui.click("backup-import-paste-toggle");
    assert_eq!(ui.count(AREA, paste), 1);
    // The raw JSON textarea has neither (page.tsx:552-562): no name, as in
    // the TS. The search box is not drawn in this mode.
    ui.click("settings-mode-toggle");
    assert_eq!(ui.count(AREA, ""), 1);
    assert_eq!(ui.count(SEARCH.0, SEARCH.1), 0);
}

/// page.tsx:579, :625, :647, :679, :700, :720, :734 (U22k4c): the seven
/// labelled fields expose their TS placeholders alongside their accessible
/// names.
#[test]
fn the_labelled_fields_expose_their_ts_placeholders() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    let drawn: Vec<(Role, String, Option<String>)> = ui.cx.update(|window, _| {
        probe::fields(window)
            .into_iter()
            .map(|f| {
                (
                    f.role().expect("a field's role"),
                    f.name().unwrap_or_default().to_owned(),
                    f.placeholder().map(str::to_owned),
                )
            })
            .collect()
    });
    for (name, placeholder) in [
        ("Model", "(unset — uses CLI default)"),
        ("Status line script", "/path/to/statusline.sh"),
        ("Refresh interval (s)", "(event-driven only)"),
        (
            "autoMemoryDirectory",
            "~/.claude/projects/<sanitized-cwd>/memory/",
        ),
        (
            "claudeMdExcludes (comma-separated globs)",
            "**/secrets/**, vendor/**",
        ),
        (
            "sparsePaths (comma-separated dirs) Directories to include when creating worktrees, via git sparse-checkout (cone mode). Dramatically faster in large monorepos.",
            "apps/web, packages/ui",
        ),
        (
            "symlinkDirectories (comma-separated dirs) Directories symlinked from the main repository to each worktree to avoid disk bloat.",
            "node_modules, .cache, .bin",
        ),
    ] {
        let matches: Vec<_> = drawn
            .iter()
            .filter(|(r, n, _)| *r == LINE && n == name)
            .collect();
        assert_eq!(matches.len(), 1, "{name:?}");
        assert_eq!(matches[0].2.as_deref(), Some(placeholder), "{name:?}");
    }
}

/// ChatSizeSection.tsx:220-229: `aria-label={`${label} ${value}${unit}`}`
/// on each range input, so the name follows the value.
#[test]
fn the_chat_size_sliders_are_named_by_their_label_and_value() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    let before = ui.sliders();
    assert_eq!(before, ["Column width 60rem", "Body text 17px"]);
    ui.click_node("chat-fit");
    let after = ui.sliders();
    assert_eq!(after.len(), 2);
    assert!(
        after[0].starts_with("Column width ") && after[0].ends_with("rem"),
        "{after:?}"
    );
    assert_ne!(after[0], before[0], "the fitted width is in the name");
    assert_eq!(after[1], before[1]);
}

/// Tab and Shift-Tab leave the raw JSON textarea, as a browser's
/// `<textarea>` (page.tsx:552): the whole ring (the shell's and the
/// page's) is lapped both ways through it.
#[test]
fn tab_laps_the_ring_both_ways_through_the_raw_json() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.click("settings-mode-toggle");
    assert_eq!(ui.count(AREA, ""), 1);
    let screen = ui.screen.clone();
    let text = |ui: &mut Ui| {
        ui.cx.read(|cx| {
            let editor = screen.read(cx).raw_editor(Scope::User).expect("the editor");
            editor.read(cx).value().to_string()
        })
    };
    let before = text(&mut ui);
    assert_eq!(ui.fields_that_keep_tab(), []);
    // The ring is this mode's whole page (the cards that are not the
    // scope's stay): a window of the usual height draws it faster.
    ui.cx.simulate_resize(size(px(1440.), px(900.)));
    ui.settle();
    let forth = ui.lap("tab");
    // The two "Custom threshold" boxes stay beside the raw JSON (their
    // cards are not the scope's).
    assert_eq!(
        starting_at(fields_of(&forth), ""),
        [
            (AREA, ""),
            (LINE, "Custom threshold"),
            (LINE, "Custom threshold")
        ]
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    assert_eq!(text(&mut ui), before, "neither key indented the JSON");
}

/// The same for an "Other" JSON row (page.tsx:1646).
#[test]
fn tab_laps_the_ring_both_ways_through_an_other_json_row() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file_with_json()));
    ui.query("other");
    assert_eq!(ui.count(AREA, "customObj"), 1);
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    // The card's fields, after the search box (the filter also keeps a
    // catalog field or two, which are not this test's).
    let other: Vec<_> = starting_at(fields_of(&forth), SEARCH.1)
        .into_iter()
        .filter(|(_, name)| ["customNum", "customObj", "newSettingKey"].contains(name))
        .collect();
    assert_eq!(
        other,
        [
            (LINE, "customNum"),
            (AREA, "customObj"),
            (LINE, "newSettingKey")
        ]
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    assert!(
        !ui.read(|s| s.is_dirty(Scope::User)),
        "neither key edited the row"
    );
}

/// The same for the import's paste box (BackupSection.tsx:200). It needs no
/// `tab_leaves`: it grows with its text (`auto_grow`), and such an editor
/// does not take Tab; this test is what says so.
#[test]
fn tab_laps_the_ring_both_ways_through_the_paste_box() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("backup");
    ui.click("backup-import-paste-toggle");
    let paste = "Paste the contents of a previously-exported claudius-backup-*.json here.";
    assert_eq!(ui.count(AREA, paste), 1);
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(
        starting_at(fields_of(&forth), SEARCH.1),
        [SEARCH, (AREA, paste)]
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    // Still empty: "Import pasted JSON" stays disabled.
    assert!(ui.find("backup-import-paste-submit").disabled());
}

// ---- the import dialog (U22j1) -------------------------------------------------

/// A settings source whose import steps never answer: a step in flight.
struct Stuck(Arc<FixtureSettingsData>);

impl SettingsData for Stuck {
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
        self.0.import_bundle(text)
    }
    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        self.0.save_patch(scope, cwd, patch)
    }
    fn resolve_import(&self, _: &str, _: i64, _: Value) -> SettingsFuture<Value> {
        Box::pin(futures::future::pending())
    }
    fn cancel_import(&self, import_id: &str) -> SettingsFuture<()> {
        self.0.cancel_import(import_id)
    }
    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        self.0.advisor_access()
    }
}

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
        "log": [{ "workspaceId": "wks_z9", "action": "created" }],
    })
}

fn failed() -> Value {
    json!({
        "state": "error", "importId": "imp-2", "error": "bundle version 9 is newer",
        "log": [{ "workspaceId": "wks_z9", "action": "created" }],
    })
}

/// The Settings page with an import started, which answers `script` step
/// by step (or never answers a step, when `stuck`).
fn importing(
    app: &mut TestAppContext,
    script: Vec<Value>,
    stuck: bool,
) -> (Ui, Arc<FixtureSettingsData>) {
    let data = Arc::new(
        FixtureSettingsData::new(HashMap::from([(Scope::User, user_file())])).with_import(script),
    );
    let source: Arc<dyn SettingsData> = if stuck {
        Arc::new(Stuck(data.clone()))
    } else {
        data.clone()
    };
    let mut ui = open(app, source);
    ui.query("backup");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.post_bundle("{}".into(), cx)));
    ui.settle();
    (ui, data)
}

impl Ui {
    /// Whether the focus is inside the dialog's layer (its key context).
    fn in_dialog(&mut self) -> bool {
        self.cx.update(|window, _| {
            window
                .context_stack()
                .iter()
                .any(|c| c.contains(claudius_overlays::view::frame::CONTEXT))
        })
    }

    /// Whether the import dialog is open.
    fn importing(&mut self) -> bool {
        self.read(|s| s.import_progress().is_some())
    }

    /// The dialog: a modal `Dialog` named by its title.
    #[track_caller]
    fn dialog(&mut self, title: &str) {
        let d = self.find("import-dialog");
        assert_eq!((d.role(), d.name()), (Some(Role::Dialog), Some(title)));
        assert!(d.modal(), "{title}: modal");
    }

    /// A disabled button: marked, not a tab stop, not clickable.
    #[track_caller]
    fn disabled_button(&mut self, id: &str, name: &str) {
        let b = self.find(id);
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::Button), Some(name)),
            "{id}"
        );
        assert!(b.disabled() && !b.focusable() && !b.clickable(), "{id}");
    }

    /// `key`, `n` times: the focus never leaves the dialog.
    #[track_caller]
    fn walk_inside(&mut self, key: &str, n: usize) {
        for i in 0..n {
            self.keys(key);
            assert!(self.in_dialog(), "{key} {}: out of the dialog", i + 1);
        }
    }
}

/// ImportHealDialog.tsx:69-74: the frame is the shared overlay's, so a
/// modal dialog named by its title; :128-137, :185-203: its buttons.
#[test]
fn a_paused_import_is_a_modal_dialog_with_named_buttons() {
    let mut app = app();
    let (mut ui, _) = importing(&mut app, vec![paused_missing_root()], false);
    ui.dialog("Import paused \u{2014} needs your input");
    // Overlay.tsx:183.
    button(&ui.find("import-dialog-close"), "Close");
    button(&ui.find("import-heal-pick"), "Pick new folder\u{2026}");
    button(&ui.find("import-heal-skip"), "Skip this workspace");
    let cancel = ui.find("import-cancel");
    button(&cancel, "Cancel import");
    assert_eq!(
        cancel.description(),
        Some(
            "Cancel stops here and undoes nothing: the backup’s user settings, keybindings, Customize prompt, update preferences and customizations are already merged in, and so are the workspaces listed above."
        )
    );
    assert_eq!(ui.fields(), [SEARCH].map(|(r, n)| (r, n.to_owned())));

    // A server that wrote nothing so far (GF698).
    let mut paused = paused_missing_root();
    paused["processed"] = 0.into();
    paused["log"] = json!([]);
    paused["nothingWritten"] = true.into();
    let (mut ui, _) = importing(&mut app, vec![paused], false);
    assert_eq!(
        ui.find("import-cancel").description(),
        Some("Nothing has been changed yet: Cancel leaves everything on this machine as it is.")
    );
    ui.click("import-cancel");
    assert_eq!(
        ui.read(|s| s.backup_notice().map(str::to_owned)).as_deref(),
        Some("Import cancelled. Nothing was changed.")
    );
}

/// ImportHealDialog.tsx:257-291: the collision's three choices; the rename
/// box has no label (its placeholder names it) and Rename is `disabled`
/// until it holds a name.
#[test]
fn a_collision_s_buttons_and_its_rename_field() {
    let mut app = app();
    let (mut ui, _) = importing(&mut app, vec![paused_collision()], false);
    ui.dialog("Import paused \u{2014} needs your input");
    button(&ui.find("import-collision-overwrite"), "Overwrite local");
    button(&ui.find("import-collision-skip"), "Skip");
    assert_eq!(ui.count(LINE, "Rename incoming\u{2026}"), 1);
    ui.disabled_button("import-collision-rename", "Rename");
    ui.type_in("import-collision-rename-input", "Laptop copy");
    button(&ui.find("import-collision-rename"), "Rename");
    button(&ui.find("import-cancel"), "Cancel import");
}

/// ImportHealDialog.tsx:188, :197, :132: `disabled={busy}` while a step
/// runs; the header's Close stays, and is then the dialog's only stop.
#[test]
fn while_a_step_runs_the_dialog_s_buttons_are_disabled_and_tab_only_finds_close() {
    let mut app = app();
    let (mut ui, _) = importing(&mut app, vec![paused_missing_root()], true);
    ui.click("import-heal-skip");
    ui.disabled_button("import-heal-pick", "Pick new folder\u{2026}");
    ui.disabled_button("import-heal-skip", "Skip this workspace");
    ui.disabled_button("import-cancel", "Cancel import");
    button(&ui.find("import-dialog-close"), "Close");
    assert!(ui.in_dialog());
    ui.walk_inside("tab", 3);
    ui.walk_inside("shift-tab", 3);
    // The one stop is Close.
    ui.press("enter");
    assert!(!ui.importing());
}

/// ImportHealDialog.tsx:329-334, :356-363.
#[test]
fn a_finished_import_is_a_dialog_with_two_close_buttons() {
    let mut app = app();
    let (mut ui, data) = importing(&mut app, vec![done()], false);
    ui.dialog("Import complete");
    button(&ui.find("import-dialog-close"), "Close");
    button(&ui.find("import-close"), "Close");
    // The header's, then the footer's, and round again.
    assert!(ui.in_dialog());
    ui.walk_inside("tab", 5);
    ui.walk_inside("shift-tab", 5);
    let forth = ui.lap("tab");
    assert_eq!(forth.len(), 2, "two stops");
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    ui.press("space");
    assert!(!ui.importing());
    assert!(data.cancelled().is_empty(), "closing cancels nothing");
}

/// ImportHealDialog.tsx:370, :392-399.
#[test]
fn a_failed_import_is_a_dialog_with_two_close_buttons() {
    let mut app = app();
    let (mut ui, _) = importing(&mut app, vec![failed()], false);
    ui.dialog("Import failed");
    button(&ui.find("import-dialog-close"), "Close");
    button(&ui.find("import-close"), "Close");
    assert!(ui.in_dialog());
    ui.walk_inside("tab", 1);
    let forth = ui.lap("tab");
    assert_eq!(forth.len(), 2, "two stops");
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    ui.walk_inside("tab", 5);
    ui.press("enter");
    assert!(!ui.importing());
}

/// The dialog takes the focus when it opens, and Tab and Shift-Tab cycle
/// through its own stops in the DOM's order (the header's Close, then the
/// body's buttons) without ever reaching the page under it.
#[test]
fn tab_stays_inside_a_paused_import_and_walks_its_buttons_in_order() {
    // (the key, how many times, what the pressed stop did)
    for (key, n, did) in [
        ("tab", 1, "closed"),
        ("tab", 2, "asked for a folder"),
        ("tab", 3, "skipped"),
        ("tab", 4, "cancelled"),
        ("tab", 5, "closed"),
        ("shift-tab", 1, "cancelled"),
        ("shift-tab", 2, "skipped"),
        ("shift-tab", 4, "closed"),
    ] {
        let mut app = app();
        let (mut ui, data) = importing(&mut app, vec![paused_missing_root(), done()], false);
        assert!(ui.in_dialog(), "the dialog has the focus as it opens");
        ui.walk_inside(key, n);
        ui.press("enter");
        let screen = ui.screen.clone();
        let asked = ui
            .cx
            .update(|_, cx| screen.read(cx).import_folder_picker().is_some());
        let got = if asked {
            "asked for a folder"
        } else if !data.cancelled().is_empty() {
            "cancelled"
        } else if !data.resolved().is_empty() {
            "skipped"
        } else if !ui.importing() {
            "closed"
        } else {
            "nothing"
        };
        assert_eq!(got, did, "{key} x {n}");
    }
}

/// The collision's ring: Close, Overwrite, Skip, the rename box, (Rename
/// while a name is typed), Cancel.
#[test]
fn tab_walks_a_collision_s_controls_in_order() {
    let mut app = app();
    let (mut ui, data) = importing(&mut app, vec![paused_collision(), done()], false);
    ui.walk_inside("tab", 1);
    let forth = ui.lap("tab");
    assert_eq!(forth.len(), 5, "Rename is disabled: five stops");
    assert_eq!(fields_of(&forth), [(LINE, "Rename incoming\u{2026}")]);
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    assert!(ui.in_dialog());
    // The fourth stop is the rename box: typing goes to it, and Rename
    // becomes the fifth.
    let mut app = self::app();
    let (mut ui, data2) = importing(&mut app, vec![paused_collision(), done()], false);
    ui.walk_inside("tab", 4);
    ui.cx.simulate_input("Laptop copy");
    ui.settle();
    ui.walk_inside("tab", 1);
    ui.press("enter");
    assert_eq!(
        data2.resolved(),
        vec![(
            "imp-1".to_owned(),
            2,
            json!({ "kind": "rename", "newName": "Laptop copy" })
        )]
    );
    assert!(data.resolved().is_empty());
}

/// A step that replaces the dialog's buttons leaves the focus in the
/// dialog (the pressed button is gone), so Tab goes on inside it.
#[test]
fn the_focus_stays_in_the_dialog_when_a_step_replaces_its_buttons() {
    let mut app = app();
    let (mut ui, data) = importing(
        &mut app,
        vec![paused_missing_root(), paused_collision(), done()],
        false,
    );
    // Close, "Pick new folder…", then "Skip this workspace".
    ui.walk_inside("tab", 3);
    ui.press("space");
    assert_eq!(data.resolved().len(), 1);
    assert!(ui.maybe("import-collision-overwrite").is_some());
    assert!(ui.in_dialog(), "the next pause has the focus");
    // Close, then "Overwrite local".
    ui.walk_inside("tab", 2);
    ui.press("enter");
    assert_eq!(
        data.resolved()[1].2,
        json!({ "kind": "overwrite" }),
        "Enter on the second stop"
    );
    ui.dialog("Import complete");
    assert!(ui.in_dialog());
}

/// Overlay.tsx:125-132, :142: Escape and a click on the dimmed layer close
/// the dialog (they do not cancel the import), and the keyboard is back on
/// the page.
#[test]
fn escape_and_the_dimmed_layer_close_the_dialog_without_cancelling() {
    let mut app = app();
    let (mut ui, data) = importing(&mut app, vec![paused_missing_root()], false);
    ui.keys("escape");
    assert!(!ui.importing());
    assert!(ui.maybe("import-dialog").is_none());
    assert!(data.cancelled().is_empty());
    // Tab works on the page again.
    ui.keys("tab");
    assert!(!ui.in_dialog());
    assert!(ui.cx.update(|window, cx| window.focused(cx)).is_some());

    let mut app = self::app();
    let (mut ui, data) = importing(&mut app, vec![paused_missing_root()], false);
    let layer = ui
        .cx
        .debug_bounds("import-dialog-backdrop")
        .expect("the dimmed layer");
    // Below the 32 px title bar, which is over the layer (`z-index: 100`,
    // U21c2w): a press on the bar is the bar's.
    ui.cx.simulate_click(
        layer.origin + gpui::point(px(8.), px(32. + 8.)),
        Modifiers::none(),
    );
    ui.settle();
    assert!(!ui.importing());
    assert!(data.cancelled().is_empty());
}

/// U22j1a: closing the dialog gives the focus back to the control that
/// opened it, the standard dialog pattern: "Choose file\u{2026}", which the
/// press focused (U22j2) and which kept its place while the import ran
/// (disabled, T07b2d6). Its Close, Escape, the dimmed layer and "Cancel
/// import" alike, and the control works from there: Space presses it.
#[test]
fn closing_the_dialog_gives_the_focus_back_to_its_opener() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("claudius-backup.json");
    std::fs::write(&bundle, "{\"version\":1}").unwrap();
    for close in ["close", "escape", "layer", "cancel"] {
        let mut app = app();
        let data = Arc::new(
            FixtureSettingsData::new(HashMap::from([(Scope::User, user_file())]))
                .with_import(vec![paused_missing_root()]),
        );
        let mut ui = open(&mut app, data.clone());
        ui.query("backup");
        ui.click("backup-import-pick");
        let pick = ui.focused().expect("the press focused Choose file\u{2026}");
        let picked = bundle.clone();
        ui.cx
            .simulate_path_prompt_response(move |_| Some(vec![picked]));
        ui.settle();
        assert!(
            ui.importing() && ui.in_dialog(),
            "{close}: the dialog has it"
        );
        match close {
            "close" => ui.click("import-dialog-close"),
            "escape" => ui.keys("escape"),
            "layer" => {
                let layer = ui
                    .cx
                    .debug_bounds("import-dialog-backdrop")
                    .expect("the dimmed layer");
                ui.cx.simulate_click(
                    layer.origin + gpui::point(px(8.), px(32. + 8.)),
                    Modifiers::none(),
                );
                ui.settle();
            }
            _ => ui.click("import-cancel"),
        }
        assert!(!ui.importing(), "{close}");
        assert_eq!(data.cancelled().is_empty(), close != "cancel", "{close}");
        assert_eq!(ui.focused(), Some(pick.clone()), "{close}: back on it");
        assert!(!ui.cx.did_prompt_for_paths());
        ui.press("space");
        assert!(ui.cx.did_prompt_for_paths(), "{close}: Space presses it");
        ui.cx.simulate_path_prompt_response(|_| None);
        ui.settle();
    }
}

/// U22j1a: an opener that went away (the paste box's "Import pasted JSON",
/// which closes with its box) gets nothing back, as the TS's
/// `isConnected` check: the focus leaves the dialog for the page's place.
#[test]
fn a_dialog_whose_opener_went_away_leaves_the_focus_on_the_page() {
    let mut app = app();
    let data = Arc::new(
        FixtureSettingsData::new(HashMap::from([(Scope::User, user_file())]))
            .with_import(vec![paused_missing_root()]),
    );
    let mut ui = open(&mut app, data);
    ui.query("backup");
    ui.click("backup-import-paste-toggle");
    ui.type_in("backup-import-paste-textarea", "{\"version\":1}");
    ui.click("backup-import-paste-submit");
    assert!(ui.maybe("backup-import-paste-submit").is_none());
    assert!(ui.importing() && ui.in_dialog());
    ui.keys("escape");
    assert!(!ui.importing());
    assert!(!ui.in_dialog());
    assert!(ui.focused().is_some(), "the page's focus");
    ui.keys("tab");
    assert!(ui.focused().is_some(), "Tab goes on from there");
}

// ---- U21p: cc-parity-2.1.295-advisor-unavailable, over the spec's data ------

/// The spec's beforeEach saves `advisorModel: "claude-fable-5"` in the user
/// settings (:69-72); `/api/models` answers from a live session
/// (`source: "session"`, authoritative) or the fallback list, Opus and
/// Sonnet only (:43-57).
fn saved_fable(authoritative: bool) -> Arc<FixtureSettingsData> {
    let mut user = user_file();
    user["advisorModel"] = json!("claude-fable-5");
    Arc::new(
        FixtureSettingsData::new(HashMap::from([
            (Scope::User, user),
            (Scope::Project, json!({ "outputStyle": "Explanatory" })),
            (Scope::Local, json!({})),
        ]))
        .with_advisor_access(authoritative, false),
    )
}

impl Ui {
    /// The advisor radios drawn, in order: `(name, checked)`.
    fn advisor_radios(&mut self) -> Vec<(String, bool)> {
        (0..8)
            .filter_map(|i| self.maybe(&format!("advisor-setting-option-{i}")))
            .map(|row| {
                assert_eq!(row.role(), Some(Role::RadioButton));
                (
                    row.name().unwrap_or_default().to_owned(),
                    row.toggled() == Some(Toggled::True),
                )
            })
            .collect()
    }

    /// The text painted inside `selector` (text components and
    /// `test_text`), in paint order.
    fn drawn_texts(&mut self, selector: &'static str) -> Vec<String> {
        let within = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        self.cx.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|t| t.visible() && !t.is_alternative())
                .filter(|t| within.contains(&t.bounds().center()))
                .map(|t| t.text().to_owned())
                .collect()
        })
    }

    /// The user scope's saved `advisorModel` as the page holds it, and
    /// whether the page has an unsaved draft of that scope.
    fn saved_advisor(&mut self) -> (Option<Value>, bool) {
        self.read(|s| {
            (
                s.baseline(Scope::User)
                    .and_then(|b| b.get("advisorModel").cloned()),
                s.draft(Scope::User).is_some(),
            )
        })
    }
}

fn radios(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
    rows.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect()
}

/// Spec :78-101: a saved Fable advisor the live model list lacks opens on
/// "No advisor", with the note naming it, and opening the page saves
/// nothing.
#[test]
fn cc_2_1_295_a_saved_fable_the_live_list_lacks_opens_on_no_advisor() {
    let mut app = app();
    let data = saved_fable(true);
    let mut ui = open(&mut app, data.clone());
    ui.query("advisorModel");
    assert!(ui.drawn("catalog-field-advisorModel"));

    // :82-86: the note, inside the field, in the spec's words.
    let field = ui.cx.debug_bounds("catalog-field-advisorModel").unwrap();
    let note = ui
        .cx
        .debug_bounds("advisor-setting-unavailable")
        .expect("the unavailable note is drawn");
    assert!(field.contains(&note.center()));
    assert_eq!(
        ui.drawn_texts("advisor-setting-unavailable"),
        [
            "Saved advisor Fable 5 isn't available to this account \u{2014} pick another, or keep No advisor."
        ]
    );
    // :88-91: four rows, none of them Fable, and "No advisor" the only one
    // checked.
    assert_eq!(
        ui.advisor_radios(),
        radios(&[
            ("Opus 5.5 recommended", false),
            ("Opus 4.8", false),
            ("Sonnet 5", false),
            ("No advisor", true),
        ])
    );
    // :93: not filed as a hand-edited "custom" advisor either.
    assert!(!ui.drawn("advisor-setting-custom"));
    // :99-100: the saved value is left alone until a row is picked.
    assert!(data.patches().is_empty(), "{:?}", data.patches());
    assert_eq!(data.value(Scope::User)["advisorModel"], "claude-fable-5");
    assert_eq!(ui.saved_advisor(), (Some(json!("claude-fable-5")), false));
}

/// Spec :103-111: without a live model list it can't tell, so the saved
/// Fable advisor stays checked and no note shows.
#[test]
fn cc_2_1_295_without_a_live_list_the_saved_fable_stays_checked() {
    let mut app = app();
    let data = saved_fable(false);
    let mut ui = open(&mut app, data.clone());
    ui.query("advisorModel");
    assert!(ui.drawn("catalog-field-advisorModel"));
    assert_eq!(
        ui.advisor_radios(),
        radios(&[
            ("Opus 5.5 recommended", false),
            ("Opus 4.8", false),
            ("Sonnet 5", false),
            ("Fable 5", true),
            ("No advisor", false),
        ])
    );
    assert!(!ui.drawn("advisor-setting-unavailable"));
    assert!(data.patches().is_empty());
}

// ---------------------------------------------------------------------------
// U21p: goal.spec.ts "hide: the × dismisses the empty goal prompt and
// Settings restores it" (:133-172), the Settings side: a dismissed prompt
// (the stored "1" the × writes) reads unchecked, checking it clears it and
// unchecking stores "1" again. The mounted goal row following it is
// live_rail.rs's (U21p10).

#[test]
fn goal_spec_settings_shows_a_dismissed_prompt_unchecked_and_restores_it() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    let shell = ui.shell.clone();
    let stored = |ui: &mut Ui| {
        let shell = ui.shell.clone();
        ui.cx.update(|_, cx| {
            shell
                .read(cx)
                .store()
                .get(claudius_panels::goal::GOAL_HIDDEN_KEY)
                .map(str::to_owned)
        })
    };
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.set_goal_banner_hidden(true, cx)));
    assert_eq!(stored(&mut ui), Some("1".into()));
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    ui.settle();
    // :160-162: the toggle reflects the hidden state.
    assert_eq!(
        ui.find("goal-banner-toggle").toggled(),
        Some(Toggled::False)
    );
    ui.click_node("goal-banner-toggle");
    assert_eq!(ui.find("goal-banner-toggle").toggled(), Some(Toggled::True));
    // U21p10: `setHidden(false)` is `removeItem` (useGoalBannerHidden.ts:47).
    assert_eq!(stored(&mut ui), None, "the prompt is shown again");
    // Unchecking hides it: `setItem(…, "1")` (:46).
    ui.click_node("goal-banner-toggle");
    assert_eq!(
        ui.find("goal-banner-toggle").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(stored(&mut ui), Some("1".into()), "the prompt is hidden");
}

#[test]
fn settings_horizontal_scrollers_require_overflow() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(json!({"enabledPlugins":{"short":true}})));
    assert!(!ui.find("settings-plugins-json").focusable());
    ui.click("chat-size-full");
    assert!(!ui.find("settings-preview-pane").focusable());
    let mut second = self::app();
    let mut ui = open(
        &mut second,
        fixture(json!({"enabledPlugins":{("plugin".repeat(100)):true}})),
    );
    ui.cx.simulate_resize(size(px(880.), px(9000.)));
    ui.settle();
    for (pane, content) in [
        ("settings-plugins-json", "settings-plugins-text"),
        ("settings-preview-pane", "settings-chat-size-preview"),
    ] {
        ui.query(if pane == "settings-plugins-json" {
            "syncClaudeAiPlugins"
        } else {
            "Chat size"
        });
        assert!(ui.find(pane).focusable(), "{pane}");
        let before = ui.cx.debug_bounds(content).unwrap();
        ui.cx.update(|window, cx| window.blur(cx));
        for _ in 0..20 {
            ui.cx.update(|window, cx| window.focus_prev(cx));
            ui.settle();
            ui.keys("right");
            // Past the keyboard scroll's motion (U22k2d1m13).
            ui.cx
                .executor()
                .advance_clock(claudius_a11y::scroller::GLIDE);
            ui.settle();
            if ui.cx.debug_bounds(content).unwrap().origin.x != before.origin.x {
                break;
            }
        }
        assert_eq!(
            ui.cx.debug_bounds(content).unwrap().origin.x,
            before.origin.x - px(40.),
            "{pane}"
        );
    }
}

// ---- T07b2d6d: a disabled control leaves the Tab order and keeps its place ----

/// The fixture, with each save left in flight (the patch is recorded).
struct SlowSave(Arc<FixtureSettingsData>);

impl SettingsData for SlowSave {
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
        self.0.import_bundle(text)
    }
    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        drop(self.0.save_patch(scope, cwd, patch));
        Box::pin(futures::future::pending())
    }
    fn resolve_import(&self, id: &str, index: i64, decision: Value) -> SettingsFuture<Value> {
        self.0.resolve_import(id, index, decision)
    }
    fn cancel_import(&self, import_id: &str) -> SettingsFuture<()> {
        self.0.cancel_import(import_id)
    }
    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        self.0.advisor_access()
    }
}

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn focus(&mut self, handle: &FocusHandle) {
        self.cx.update(|window, cx| window.focus(handle, cx));
        self.settle();
    }

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }

    /// The control Tab focuses next: its handle, and the one after it.
    #[track_caller]
    fn next_two(&mut self) -> (FocusHandle, FocusHandle) {
        self.keys("tab");
        let control = self.focused().expect("a stop");
        self.keys("tab");
        let after = self.focused().expect("the stop after it");
        assert_ne!(after, control);
        assert_eq!(self.back_tab_from(&after), Some(control.clone()));
        (control, after)
    }

    /// The focus stayed on `control`, disabled, in its place: Tab goes on
    /// to `after`, and Shift-Tab from `after` passes `control` by.
    #[track_caller]
    fn kept_its_place(&mut self, control: &FocusHandle, after: &FocusHandle) {
        assert_eq!(self.focused().as_ref(), Some(control), "its place kept");
        self.keys("tab");
        assert_eq!(self.focused().as_ref(), Some(after), "Tab goes on after it");
        let before = self.back_tab_from(after);
        assert!(
            before.is_some() && before.as_ref() != Some(control),
            "Shift-Tab passes it by"
        );
    }
}

/// Save is `<button disabled={!dirty || saving}>` (page.tsx:318-325): a
/// keyboard Enter that starts the save leaves it disabled ("Saving…") and
/// the focus in its place, so Tab goes on to the User tab, where the focus
/// used to be lost with the button's handle (T07b2d6d).
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = fixture(user_file());
    let mut ui = open(&mut app, Arc::new(SlowSave(data.clone())));
    ui.query("syncClaudeAiPlugins");
    ui.click("flag-syncClaudeAiPlugins");
    // The search box, its clear button, Refresh, the mode toggle, then Save.
    ui.click("settings-search");
    for _ in 0..3 {
        ui.keys("tab");
    }
    let (save, after) = ui.next_two();
    ui.focus(&save);
    ui.press("enter");
    assert_eq!(data.patches().len(), 1);
    let n = ui.find("save-draft");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(data.patches().len(), 1, "which presses nothing");
    ui.kept_its_place(&save, &after);
    button(&ui.one(Role::Button, "User"), "User");
}

/// "Auto" is `disabled={colAuto && textAuto}` (ChatSizeSection.tsx:126):
/// no Tab stop and no press at the automatic sizes (it used to stay
/// focusable and clickable, only out of the Tab order); once a size is
/// set, a stop after "Full", and an Enter on it, which makes both sizes
/// automatic again, keeps the focus in its place (T07b2d6d).
#[test]
fn a_disabled_auto_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    let auto = ui.find("chat-auto");
    assert!(auto.disabled() && !auto.focusable() && !auto.clickable());
    // Fit holds the focus: Tab goes on to Full, then to Auto.
    ui.click_node("chat-fit");
    ui.keys("tab");
    let (auto, after) = ui.next_two();
    button(&ui.find("chat-auto"), "Auto");
    ui.focus(&auto);
    ui.press("enter");
    let n = ui.find("chat-auto");
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    ui.kept_its_place(&auto, &after);
}

/// "Add key" is `disabled={!trimmed || duplicate}` (page.tsx:1703-1711): a
/// keyboard Enter that adds the key empties the name box, which disables
/// it, and the focus stays in its place (T07b2d6d).
#[test]
fn a_disabled_add_key_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(user_file()));
    ui.query("other");
    ui.type_in("other-new-key", "customNew");
    // The name box holds the focus: Tab goes on to the type, then "Add key".
    ui.keys("tab");
    let (add, after) = ui.next_two();
    button(&ui.find("other-add-key"), "Add key");
    ui.focus(&add);
    ui.press("enter");
    assert!(ui.read(|s| {
        s.draft(Scope::User)
            .is_some_and(|d| d.get("customNew") == Some(&json!("")))
    }));
    ui.disabled_button("other-add-key", "Add key");
    ui.kept_its_place(&add, &after);
}

/// The import dialog's buttons are `disabled={busy}` (ImportHealDialog.tsx
/// :132, :188, :197): an Enter on "Skip this workspace" leaves the focus
/// on it while the step runs, and a press on the disabled "Cancel import"
/// takes the focus without cancelling; Tab goes on from either to Close,
/// the one stop left (T07b2d6d).
#[test]
fn the_import_dialog_s_disabled_buttons_keep_their_place() {
    let mut app = app();
    let (mut ui, data) = importing(&mut app, vec![paused_missing_root()], true);
    // Close, "Pick new folder…", "Skip this workspace", "Cancel import".
    ui.walk_inside("tab", 4);
    let cancel = ui.focused().expect("Cancel import");
    ui.walk_inside("shift-tab", 1);
    let skip = ui.focused().expect("Skip this workspace");
    ui.walk_inside("shift-tab", 2);
    let close = ui.focused().expect("Close");
    // The step never answers (`Stuck`).
    ui.focus(&skip);
    ui.press("enter");
    ui.disabled_button("import-heal-skip", "Skip this workspace");
    ui.disabled_button("import-cancel", "Cancel import");
    assert_eq!(ui.focused(), Some(skip.clone()), "its place kept");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(close.clone()), "Tab goes on to Close");

    ui.click_node("import-cancel");
    assert!(data.cancelled().is_empty() && ui.importing());
    assert_eq!(ui.focused(), Some(cancel), "a press takes the focus");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(close), "Shift-Tab goes on to Close");
    assert!(ui.in_dialog());
}

// ---- T07b2d6h: the text controls the TS disables ----------------------------

impl Ui {
    /// The settings editor `key` of the User scope.
    fn editor(&mut self, key: &str) -> Entity<gpui_kit::component::input::InputState> {
        self.read(|s| s.text_input(Scope::User, key))
            .unwrap_or_else(|| panic!("no editor {key}"))
    }

    /// Puts `text` in `input`, as code does (a disabled box takes it too).
    fn set_text(&mut self, input: &Entity<gpui_kit::component::input::InputState>, text: &str) {
        self.cx.update(|window, cx| {
            input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx))
        });
        self.settle();
    }

    /// Focuses `input`, as code does (a disabled box takes it too, as one
    /// keeps a focus it had when it went disabled; T07b2d6f).
    fn focus_input(&mut self, input: &Entity<gpui_kit::component::input::InputState>) {
        self.cx
            .update(|window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
        self.settle();
    }

    fn value_of(&mut self, input: &Entity<gpui_kit::component::input::InputState>) -> String {
        self.cx.read(|cx| input.read(cx).value().to_string())
    }

    /// The refresh interval's editor's disabled flag, as test support
    /// reads it off its AccessKit node.
    fn refresh_editor_disabled(&mut self) -> Option<bool> {
        use gpui_kit::test::TestQueryExt as _;
        self.cx.update(|window, _| {
            let editors: Vec<_> = window
                .elements()
                .into_iter()
                .filter(|e| {
                    e.path()
                        .last()
                        .is_some_and(|id| id.to_string() == "input-state")
                        && e.label() == Some("Refresh interval (s)")
                })
                .collect();
            assert_eq!(editors.len(), 1, "one refresh interval editor");
            editors[0].disabled()
        })
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }

    fn input_disabled(&mut self, input: &Entity<gpui_kit::component::input::InputState>) -> bool {
        self.cx
            .read(|cx| input.read(cx).presentation().is_disabled())
    }

    fn user_draft(&mut self) -> Option<Value> {
        self.read(|s| s.draft(Scope::User).cloned())
    }
}

/// T07b2d6h: "Refresh interval (s)" is `disabled={!(draft.statusLine as
/// StatusLineConfig | undefined)?.command}` (page.tsx:670). With a status
/// line but no command its box is disabled: a click doesn't focus it, nor
/// does Tab (T07b2d6f), its editor reads as disabled (U21d1b), and focused
/// anyway it takes no typing, and Enter writes nothing, even over text code
/// put there. A command enables it; Enter then writes the interval.
#[test]
fn the_refresh_interval_is_disabled_without_a_command() {
    let mut app = app();
    let file = json!({ "statusLine": { "type": "command", "refreshInterval": 5 } });
    let mut ui = open(&mut app, fixture(file));
    let refresh = ui.editor("statusLine.refreshInterval");
    assert!(ui.input_disabled(&refresh), "no command: disabled");

    ui.click("settings-input-statusLine.refreshInterval");
    let focused = |ui: &mut Ui| {
        ui.cx.update(|window, cx| {
            gpui::Focusable::focus_handle(refresh.read(cx), cx).is_focused(window)
        })
    };
    assert!(!focused(&mut ui), "a click doesn't focus it");
    // Its editor reads as disabled (U21d1b), and it is no Tab stop
    // (T07b2d6f): Shift-Tab back from the stop after it passes it by.
    assert_eq!(ui.refresh_editor_disabled(), Some(true));
    let handle = ui
        .cx
        .update(|_, cx| gpui::Focusable::focus_handle(refresh.read(cx), cx));
    let after = ui.tab_from(&handle).expect("a stop after it");
    assert_ne!(ui.back_tab_from(&after), Some(handle.clone()));
    ui.focus_input(&refresh);
    ui.cx.simulate_input("30");
    ui.settle();
    assert_eq!(ui.value_of(&refresh), "5", "no typing");
    ui.keys("enter");
    ui.set_text(&refresh, "30");
    ui.focus_input(&refresh);
    ui.keys("enter");
    assert_eq!(ui.user_draft(), None, "Enter wrote nothing");
    assert!(!ui.read(|s| s.is_dirty(Scope::User)));

    // A command enables it.
    let command = ui.editor("statusLine.command");
    ui.set_text(&command, "/bin/sl.sh");
    ui.focus_input(&command);
    ui.keys("enter");
    assert!(!ui.input_disabled(&refresh), "a command: enabled");
    assert_eq!(ui.refresh_editor_disabled(), None);
    assert_eq!(ui.back_tab_from(&after), Some(handle), "a Tab stop again");
    ui.focus_input(&refresh);
    ui.keys("enter");
    assert_eq!(
        ui.user_draft(),
        Some(
            json!({ "statusLine": { "type": "command", "command": "/bin/sl.sh", "refreshInterval": 30 } })
        ),
        "Enter wrote the interval"
    );
}

/// The auto-compact field's add button's `title`, its name (page.tsx:2531,
/// U21p13q).
const ADD_TITLE: &str = "Add a per-model window";

/// T07b2d6h: the auto-compact field's add button is `disabled={newModel.trim()
/// === "" || parseAutoCompactWindowInput(newWindow).kind !== "set"}`
/// (page.tsx:2522): marked, no Tab stop and no click while the model is
/// blank or the window is blank or doesn't parse; a named button once both
/// hold, and it adds the window.
#[test]
fn the_auto_compact_add_is_disabled_until_a_model_and_a_window_are_typed() {
    let mut app = app();
    let mut ui = open(&mut app, fixture(json!({})));
    ui.query("autocompact");
    let (model, window) = (ui.editor("acw:new-model"), ui.editor("acw:new-window"));
    ui.disabled_button("auto-compact-window-add", ADD_TITLE);
    ui.set_text(&window, "200k");
    ui.disabled_button("auto-compact-window-add", ADD_TITLE);
    ui.set_text(&model, "   ");
    ui.disabled_button("auto-compact-window-add", ADD_TITLE);
    ui.set_text(&model, " claude-x ");
    button(&ui.find("auto-compact-window-add"), ADD_TITLE);
    for (text, why) in [("soon", "ignored"), ("", "remove")] {
        ui.set_text(&window, text);
        let add = ui.find("auto-compact-window-add");
        assert!(
            add.disabled() && !add.focusable() && !add.clickable(),
            "{why}"
        );
        ui.click("auto-compact-window-add");
        assert_eq!(
            ui.user_draft()
                .and_then(|d| d.get("modelSettings").cloned()),
            None,
            "{why}: nothing added"
        );
    }
    ui.set_text(&window, "auto");
    button(&ui.find("auto-compact-window-add"), ADD_TITLE);
    ui.click("auto-compact-window-add");
    assert_eq!(
        ui.user_draft(),
        Some(json!({ "modelSettings": { "claude-x": { "autoCompactWindow": "auto" } } }))
    );
    // The row emptied: disabled again.
    ui.disabled_button("auto-compact-window-add", ADD_TITLE);
}

/// U21p13q: the auto-compact field's buttons are icons (page.tsx:2519-2534,
/// :2595-2603): a lucide `Plus` and a `Trash2`, `aria-hidden`, so each
/// button is named by its `title` ("Add a per-model window", "Remove this
/// model's window"), with no description repeating it. Not "Add" and
/// "Remove" text buttons described by the title.
#[test]
fn the_auto_compact_icon_buttons_are_named_by_their_titles() {
    let mut app = app();
    let mut ui = open(
        &mut app,
        fixture(json!({ "modelSettings": { "claude-x": { "autoCompactWindow": 200000 } } })),
    );
    ui.query("autocompact");
    let remove = ui.find("acw-remove-claude-x");
    button(&remove, "Remove this model's window");
    assert_eq!(remove.description(), None);
    let add = ui.find("auto-compact-window-add");
    assert_eq!(
        (add.role(), add.name(), add.description()),
        (Some(Role::Button), Some(ADD_TITLE), None)
    );
    ui.click("acw-remove-0");
    assert_eq!(
        ui.user_draft().map(|d| d.get("modelSettings").cloned()),
        Some(None),
        "the press removed the window"
    );
}

/// T07b2d6h: the collision's rename box is `disabled={busy}`
/// (ImportHealDialog.tsx:280): while a step runs it is disabled and,
/// focused anyway, takes no typing.
#[test]
fn the_rename_box_is_disabled_while_a_step_runs() {
    let mut app = app();
    let (mut ui, _) = importing(&mut app, vec![paused_collision()], true);
    let rename = ui
        .read(|s| s.import_rename_input())
        .expect("the rename box");
    assert!(!ui.input_disabled(&rename));
    ui.type_in("import-collision-rename-input", "Laptop");
    assert_eq!(ui.value_of(&rename), "Laptop");

    // The step never answers (`Stuck`).
    ui.click("import-collision-skip");
    assert!(ui.input_disabled(&rename), "busy: disabled");
    ui.focus_input(&rename);
    ui.cx.simulate_input(" copy");
    ui.settle();
    assert_eq!(ui.value_of(&rename), "Laptop", "no typing");
}
