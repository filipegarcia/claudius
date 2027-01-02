//! The user's shortcut overrides (U13, Settings → App shortcuts) in a
//! headless GPUI window: `shortcuts::apply` rebinds the keymap live,
//! keeping every other binding in its place, and the Settings card records
//! a chord, stores it as the TS does and rebinds. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts::{self, Binding, Overrides, STORAGE_KEY};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use gpui::{
    Entity, KeyContext, Keystroke, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open(app: &mut TestAppContext, height: f32) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(height)));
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

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn keys(cx: &mut VisualTestContext, keystrokes: &str) {
    cx.simulate_keystrokes(keystrokes);
    settle(cx);
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn stored(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).store().get(STORAGE_KEY).map(str::to_owned))
}

fn recording(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<&'static str> {
    cx.read(|cx| {
        shell
            .read(cx)
            .settings_screen()
            .and_then(|s| s.read(cx).recording_shortcut())
    })
}

/// Every binding that isn't the app's: its action and keystrokes, in order.
fn others(cx: &mut VisualTestContext) -> Vec<String> {
    let ours: Vec<&str> = shortcuts::shortcuts()
        .iter()
        .map(|s| (s.action)().name())
        .collect();
    cx.update(|_, cx| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter(|b| !ours.contains(&b.action().name()))
            .map(|b| format!("{} {:?}", b.action().name(), b.keystrokes()))
            .collect()
    })
}

fn chord(cmd: bool, alt: bool, shift: bool, code: &'static str) -> Binding {
    Binding {
        cmd,
        ctrl: false,
        alt,
        shift,
        code: Some(code),
    }
}

#[test]
fn overrides_rebind_the_keymap_live() {
    let mut app = app();
    let (shell, cx) = open(&mut app, 900.);
    let before = others(cx);
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));

    let mut o = Overrides::default();
    o.set("nav.git", Some(chord(true, true, false, "KeyY")));
    o.set("nav.memory", None);
    o.set(
        "tab.selectByNumber",
        Some(Binding {
            code: None,
            ..chord(false, true, true, "KeyA")
        }),
    );
    cx.update(|_, cx| shortcuts::apply(o.clone(), cx));
    settle(cx);
    // Every other binding is still there, in its order.
    assert_eq!(others(cx), before);

    keys(cx, "cmd-alt-c");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    // The old chord is dead and the new one fires.
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    keys(cx, "cmd-alt-y");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    // A disabled one fires nothing; the rest keep theirs.
    keys(cx, "cmd-alt-m");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    keys(cx, "cmd-alt-w");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Workspace));
    // The modifier-only selector takes the new modifiers with each digit.
    keys(cx, "cmd-alt-c");
    let tabs: Vec<String> = cx.read(|cx| {
        let s = shell.read(cx).state();
        s.strip(W1).unwrap().tabs().to_vec()
    });
    let active = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = shell.read(cx).state();
            s.strip(W1).unwrap().active().map(str::to_owned)
        })
    };
    keys(cx, "alt-shift-1");
    assert_eq!(active(cx).as_deref(), Some(tabs[0].as_str()));
    keys(cx, "cmd-shift-2");
    assert_eq!(active(cx).as_deref(), Some(tabs[0].as_str()));
    keys(cx, "alt-shift-2");
    assert_eq!(active(cx).as_deref(), Some(tabs[1].as_str()));
    // The overlays' keys still answer: ⌘K opens the palette, Esc closes it.
    keys(cx, "cmd-k");
    assert!(cx.read(|cx| shell.read(cx).command_palette().is_some()));
    keys(cx, "escape");
    assert!(cx.read(|cx| shell.read(cx).command_palette().is_none()));
    // The tooltips' lookup reads what was applied.
    let applied = cx.update(|_, cx| shortcuts::active(cx).clone());
    assert_eq!(applied, o);

    // Back to the defaults.
    cx.update(|_, cx| shortcuts::apply(Overrides::default(), cx));
    settle(cx);
    assert_eq!(others(cx), before);
    keys(cx, "cmd-alt-y");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
}

#[test]
fn stored_overrides_apply_at_launch() {
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set(
        STORAGE_KEY,
        r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"},"nav.chat":null}"#,
    );
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    keys(cx, "cmd-alt-y");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    keys(cx, "cmd-alt-c");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
}

#[test]
fn the_settings_card_records_stores_and_rebinds() {
    let mut app = app();
    // Tall enough for the whole Settings page to be on screen.
    let (shell, cx) = open(&mut app, 9000.);
    shell.update(cx, |s, cx| {
        s.set_settings_data(Arc::new(FixtureSettingsData::demo()), ".".into(), cx)
    });
    keys(cx, "cmd-,");
    assert_eq!(route(&shell, cx), Route::Settings);

    // Pressing the action's own chord records it (the default, so nothing
    // is stored) instead of firing it.
    click(cx, "shortcut-record-nav.git");
    assert_eq!(recording(&shell, cx), Some("nav.git"));
    keys(cx, "cmd-alt-g");
    assert_eq!(recording(&shell, cx), None);
    assert_eq!(route(&shell, cx), Route::Settings);
    assert_eq!(stored(&shell, cx), None);

    // A bare modifier waits for the key; the chord is stored as the TS's.
    click(cx, "shortcut-record-nav.git");
    keys(cx, "shift");
    assert_eq!(recording(&shell, cx), Some("nav.git"));
    keys(cx, "cmd-alt-y");
    assert_eq!(recording(&shell, cx), None);
    assert_eq!(
        stored(&shell, cx).as_deref(),
        Some(r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"}}"#)
    );
    assert_eq!(route(&shell, cx), Route::Settings);

    // Escape cancels, storing nothing.
    click(cx, "shortcut-record-nav.chat");
    keys(cx, "escape");
    assert_eq!(recording(&shell, cx), None);
    assert_eq!(
        stored(&shell, cx).as_deref(),
        Some(r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"}}"#)
    );

    // Disable stores `null`.
    click(cx, "shortcut-disable-nav.chat");
    assert_eq!(
        stored(&shell, cx).as_deref(),
        Some(r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"},"nav.chat":null}"#)
    );

    // The new chord fires, the old and the disabled ones don't.
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::Settings);
    keys(cx, "cmd-alt-c");
    assert_eq!(route(&shell, cx), Route::Settings);
    keys(cx, "cmd-alt-y");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));

    // Reset all removes the key and restores the defaults.
    keys(cx, "cmd-,");
    click(cx, "shortcuts-reset-all");
    assert_eq!(stored(&shell, cx), None);
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
}

fn shown(cx: &mut VisualTestContext, selector: String) -> bool {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
        .is_some()
}

/// U18a3: the card's "app menu" badge is on the rows the TS puts it on
/// (`electronMenuOwned`), and the rows the menu bar owns with a chord of
/// its own (Quit, the window and the zoom items) say so and take no chord.
/// Every other row keeps its Record button. U18a6: Reload and Toggle
/// Developer Tools, Electron's own, have no row at all. U18a1: the zoom
/// items are enabled, so their rows have the plain reason.
#[test]
fn the_menu_rows_carry_the_badge_and_the_fixed_ones_take_no_chord() {
    let mut app = app();
    let (shell, cx) = open(&mut app, 9000.);
    shell.update(cx, |s, cx| {
        s.set_settings_data(Arc::new(FixtureSettingsData::demo()), ".".into(), cx)
    });
    keys(cx, "cmd-,");
    assert_eq!(route(&shell, cx), Route::Settings);

    let fixed = [
        "window.minimize",
        "window.zoom",
        "window.toggleFullscreen",
        "view.zoomIn",
        "view.zoomOut",
        "view.zoomReset",
        "app.quit",
    ];
    // No menu item is disabled any more.
    let fixed_off: [&str; 0] = [];
    // Off macOS Zoom has no handler; here every drawn row has one.
    let no_handler: [&str; 0] = [];
    let missing = ["view.toggleDevTools", "view.reload"];
    let reasons = [
        ("shortcut-menu-fixed", &fixed[..]),
        ("shortcut-menu-fixed-off", &fixed_off[..]),
        ("shortcut-not-native", &no_handler[..]),
    ];
    let mut badges = 0;
    let mut editable = 0;
    for a in &shortcuts::REGISTRY {
        let id = a.id;
        if missing.contains(&id) {
            // U18a6: no row, no badge, no reason.
            for selector in ["shortcut-row", "shortcut-menu-badge", "shortcut-record"] {
                assert!(!shown(cx, format!("{selector}-{id}")), "{selector} {id}");
            }
            continue;
        }
        assert!(shown(cx, format!("shortcut-row-{id}")), "{id}");
        // The badge: the TS's flag.
        assert_eq!(
            shown(cx, format!("shortcut-menu-badge-{id}")),
            a.menu_owned,
            "{id}"
        );
        badges += usize::from(a.menu_owned);
        // The reason: the one of the row's kind, and no other.
        let mut locked = false;
        for (selector, ids) in reasons {
            let want = ids.contains(&id);
            assert_eq!(
                shown(cx, format!("{selector}-{id}")),
                want,
                "{selector} {id}"
            );
            locked |= want;
        }
        // A locked row has no Record, Disable, Restore or Reset button;
        // every other row has its Record button.
        assert_eq!(shown(cx, format!("shortcut-record-{id}")), !locked, "{id}");
        assert_eq!(shortcuts::rebindable(id), !locked, "{id}");
        if locked {
            for button in ["disable", "restore", "reset"] {
                assert!(
                    !shown(cx, format!("shortcut-{button}-{id}")),
                    "{button} {id}"
                );
            }
        } else {
            editable += 1;
            // Its Disable button is there while it has a chord.
            assert_eq!(
                shown(cx, format!("shortcut-disable-{id}")),
                a.default.is_some(),
                "{id}"
            );
        }
    }
    // The TS flags 25; Reload and Toggle Developer Tools aren't drawn.
    assert_eq!(badges, 23);
    // 62 rows, less the 2 missing and the 7 locked.
    assert_eq!(editable, shortcuts::REGISTRY.len() - 9);

    // Every menu-locked row carries the badge here (the TS flags them all);
    // `view.splitChat` is no menu item.
    for id in fixed.iter().chain(&fixed_off) {
        assert!(shown(cx, format!("shortcut-menu-badge-{id}")), "{id}");
    }
    assert!(shown(cx, "shortcut-record-view.splitChat".into()));
    assert!(!shown(cx, "shortcut-menu-badge-view.splitChat".into()));

    // A press on a fixed row, its badge or its reason records nothing.
    for selector in [
        "shortcut-row-app.quit",
        "shortcut-menu-badge-app.quit",
        "shortcut-menu-fixed-app.quit",
        "shortcut-row-window.minimize",
        "shortcut-menu-fixed-view.zoomIn",
    ] {
        click(cx, selector);
        assert_eq!(recording(&shell, cx), None, "{selector}");
    }
    keys(cx, "cmd-alt-y");
    assert_eq!(stored(&shell, cx), None);
    assert_eq!(route(&shell, cx), Route::Settings);

    // A badged row that isn't fixed still records.
    click(cx, "shortcut-record-tab.new");
    assert_eq!(recording(&shell, cx), Some("tab.new"));
    keys(cx, "cmd-alt-y");
    assert_eq!(recording(&shell, cx), None);
    assert_eq!(
        stored(&shell, cx).as_deref(),
        Some(r#"{"tab.new":{"mod":true,"alt":true,"shift":false,"code":"KeyY"}}"#)
    );
    // Customised, it keeps the badge.
    assert!(shown(cx, "shortcut-menu-badge-tab.new".into()));
    assert!(shown(cx, "shortcut-reset-tab.new".into()));
}

#[test]
fn ctrl_fires_window_listener_mod_shortcuts_on_macos() {
    use claudius_app::nav::FocusLevel;

    let mut app = app();
    let (shell, cx) = open(&mut app, 900.);

    let focus = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).state().focus());
    let tabs_len = |cx: &mut VisualTestContext| {
        cx.read(|cx| shell.read(cx).state().strip(W1).unwrap().tabs().len())
    };

    // view.focusMode: Ctrl+. cycles focus mode just like Cmd+.
    assert_eq!(focus(cx), FocusLevel::Off);
    keys(cx, "ctrl-.");
    assert_eq!(focus(cx), FocusLevel::Focus);
    keys(cx, "ctrl-.");
    assert_eq!(focus(cx), FocusLevel::Zen);
    keys(cx, "cmd-.");
    assert_eq!(focus(cx), FocusLevel::Off);

    // SideNav window-listener shortcuts: Ctrl+Alt+<letter> works alongside Cmd+Alt+<letter>.
    keys(cx, "ctrl-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    keys(cx, "ctrl-alt-c");
    assert_eq!(route(&shell, cx), Route::chat(W1));

    // ChatSurface's: Ctrl+\ toggles the split view (GF335).
    let split = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).split_open());
    keys(cx, "ctrl-\\");
    assert!(split(cx));
    keys(cx, "ctrl-\\");
    assert!(!split(cx));

    // WorkspaceSwitcher window-listener shortcuts: Ctrl+Shift+] / [ and Ctrl+Alt+1..9.
    let w2 = cx.read(|cx| shell.read(cx).state().workspaces()[1].id.clone());
    keys(cx, "ctrl-shift-]");
    assert_eq!(route(&shell, cx), Route::chat(&w2));
    keys(cx, "ctrl-shift-[");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    keys(cx, "ctrl-alt-2");
    assert_eq!(route(&shell, cx), Route::chat(&w2));
    keys(cx, "ctrl-alt-1");
    assert_eq!(route(&shell, cx), Route::chat(W1));

    // Menu-owned shortcuts do NOT bind ctrl- on macOS (avoids shadowing readline/composer Ctrl keys).
    let before_tabs = tabs_len(cx);
    keys(cx, "ctrl-k");
    assert!(cx.read(|cx| shell.read(cx).command_palette().is_none()));
    keys(cx, "ctrl-t");
    assert_eq!(tabs_len(cx), before_tabs);
    keys(cx, "ctrl-,");
    assert_eq!(route(&shell, cx), Route::chat(W1));

    // Overrides move both cmd- and ctrl- together, and disabling unbinds both.
    let mut o = Overrides::default();
    o.set("view.focusMode", Some(chord(true, false, false, "KeyY")));
    cx.update(|_, cx| shortcuts::apply(o, cx));
    settle(cx);
    keys(cx, "ctrl-.");
    assert_eq!(focus(cx), FocusLevel::Off);
    keys(cx, "ctrl-y");
    assert_eq!(focus(cx), FocusLevel::Focus);
    keys(cx, "cmd-y");
    assert_eq!(focus(cx), FocusLevel::Zen);

    let mut off = Overrides::default();
    off.set("view.focusMode", None);
    cx.update(|_, cx| shortcuts::apply(off, cx));
    settle(cx);
    keys(cx, "ctrl-y");
    keys(cx, "cmd-y");
    keys(cx, "ctrl-.");
    assert_eq!(focus(cx), FocusLevel::Zen);

    // Restoring defaults brings ctrl-. back.
    cx.update(|_, cx| shortcuts::apply(Overrides::default(), cx));
    settle(cx);
    keys(cx, "ctrl-.");
    assert_eq!(focus(cx), FocusLevel::Off);
}

/// The action `keys` runs with the focus in `contexts` (outermost first).
fn first_action(
    cx: &mut TestAppContext,
    keys: &'static str,
    contexts: &[&str],
) -> Option<&'static str> {
    let stack: Vec<KeyContext> = contexts
        .iter()
        .map(|c| KeyContext::parse(c).unwrap())
        .collect();
    let keys = [Keystroke::parse(keys).unwrap()];
    cx.update(|cx| {
        let keymap = cx.key_bindings();
        let (found, _) = keymap.borrow().bindings_for_input(&keys, &stack);
        found.first().map(|b| b.action().name())
    })
}

/// GF334, GF336: which of a field's own keys the app's shortcuts take.
#[test]
fn a_text_field_and_the_shortcuts_share_the_keys() {
    let mut app = app();
    let name = |id: &str| {
        let s = shortcuts::shortcuts().into_iter().find(|s| s.id == id);
        (s.unwrap().action)().name()
    };
    let page = ["Root", "ClaudiusShell"];
    let field = ["Root", "ClaudiusShell", "Input"];
    let code = ["Root", "ClaudiusShell", "Input mode=editor"];

    // Back and Forward, but in a code editor.
    for (keys, id) in [("cmd-[", "history.back"), ("cmd-]", "history.forward")] {
        assert_eq!(first_action(&mut app, keys, &page), Some(name(id)));
        assert_eq!(first_action(&mut app, keys, &field), Some(name(id)));
        let indents = first_action(&mut app, keys, &code);
        assert!(indents.is_some() && indents != Some(name(id)), "{keys}");
    }

    let mut o = Overrides::default();
    o.set("workspace.next", Some(chord(false, false, false, "KeyJ")));
    o.set("workspace.prev", Some(chord(false, true, false, "KeyJ")));
    o.set("tab.next", Some(chord(true, false, true, "ArrowRight")));
    o.set("tab.prev", Some(chord(true, false, true, "ArrowLeft")));
    app.update(|cx| shortcuts::apply(o, cx));
    // A plain key types in a field; a chord goes before the field.
    let next = Some(name("workspace.next"));
    assert_eq!(first_action(&mut app, "j", &page), next);
    assert_eq!(first_action(&mut app, "j", &field), None);
    assert_eq!(first_action(&mut app, "j", &code), None);
    let prev = Some(name("workspace.prev"));
    assert_eq!(first_action(&mut app, "alt-j", &field), prev);
    // The tab shortcuts are the menu's, which goes before the field.
    for (keys, id) in [
        ("cmd-shift-right", "tab.next"),
        ("cmd-shift-left", "tab.prev"),
    ] {
        for at in [&page[..], &field, &code] {
            assert_eq!(first_action(&mut app, keys, at), Some(name(id)));
        }
    }
}
