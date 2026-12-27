//! The menu bar's model (U18a) against `electron/menu.ts`, without a
//! window: every menu, label, accelerator and separator in order, the
//! command each item fires, for macOS and Linux, with the shipped
//! accelerators and under a remap; the synced accelerators
//! (`toElectronAccelerator` of the registry defaults); and the quit chord's
//! double press. The fixture is `scripts/menu-golden.mjs`'s, which runs
//! menu.ts as written against a stub `electron`.
//!
//! The roles' labels and accelerators live in Electron's binary
//! (`menu-item-roles.ts`), not in menu.ts: [`role`] is that table.

use std::time::{Duration, Instant};

use claudius_app::menu_bar::{
    Accel, Command, Entry, GITHUB_URL, ISSUES_URL, QuitChord, QuitStep, fixed_bindings, fixed_item,
    key_token, model,
};
use claudius_app::shortcuts::{self, Overrides};
use serde_json::Value;

const GOLDEN: &str = include_str!("fixtures/menu_golden.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).expect("the fixture is JSON")
}

/// menu.ts's items the native app drops (Electron's page and dev tools).
const DROPPED: [&str; 3] = ["Reload", "Force Reload", "Toggle Developer Tools"];

/// Electron's role defaults (menu-item-roles.ts): the label and the
/// accelerator, for macOS or not.
fn role(role: &str, mac: bool) -> (String, Option<&'static str>) {
    let (label, accel): (&str, Option<&str>) = match role {
        "about" => ("About Claudius", None),
        "services" => ("Services", None),
        "hide" => ("Hide Claudius", Some("Command+H")),
        "hideOthers" => ("Hide Others", Some("Command+Alt+H")),
        "unhide" => ("Show All", None),
        "undo" => ("Undo", Some("CommandOrControl+Z")),
        "redo" => ("Redo", Some("Shift+CommandOrControl+Z")),
        "cut" => ("Cut", Some("CommandOrControl+X")),
        "copy" => ("Copy", Some("CommandOrControl+C")),
        "paste" => ("Paste", Some("CommandOrControl+V")),
        "pasteAndMatchStyle" => (
            "Paste and Match Style",
            Some(if mac {
                "Cmd+Option+Shift+V"
            } else {
                "Shift+CommandOrControl+V"
            }),
        ),
        "delete" => ("Delete", None),
        "selectAll" => ("Select All", Some("CommandOrControl+A")),
        "resetZoom" => ("Actual Size", Some("CommandOrControl+0")),
        "zoomIn" => ("Zoom In", Some("CommandOrControl+Plus")),
        "zoomOut" => ("Zoom Out", Some("CommandOrControl+-")),
        "togglefullscreen" => (
            "Toggle Full Screen",
            Some(if mac { "Control+Command+F" } else { "F11" }),
        ),
        "minimize" => ("Minimize", Some("CommandOrControl+M")),
        "zoom" => ("Zoom", None),
        "front" => ("Bring All to Front", None),
        "window" => ("Window", None),
        "close" => (
            if mac { "Close Window" } else { "Close" },
            Some("CommandOrControl+W"),
        ),
        other => panic!("no role table entry for {other}"),
    };
    (label.to_owned(), accel)
}

/// An entry as menu.ts gives it: the label, the accelerator and what it
/// fires, as the native model names them.
#[derive(Debug, PartialEq)]
enum Want {
    Sep,
    Item(String, Option<Accel>, Command),
}

/// What an item's recorded click (or role) fires.
fn command_of(item: &Value) -> Command {
    if let Some(r) = item["role"].as_str() {
        return [
            Command::About,
            Command::Services,
            Command::Hide,
            Command::HideOthers,
            Command::ShowAll,
            Command::Undo,
            Command::Redo,
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::PasteAndMatchStyle,
            Command::Delete,
            Command::SelectAll,
            Command::ResetZoom,
            Command::ZoomIn,
            Command::ZoomOut,
            Command::ToggleFullscreen,
            Command::Minimize,
            Command::Zoom,
            Command::BringAllToFront,
            Command::WindowList,
            Command::Close,
        ]
        .into_iter()
        .find(|c| c.role() == Some(r))
        .unwrap_or_else(|| panic!("no command for role {r}"));
    }
    let click = item["click"].as_array().expect("an item clicks");
    assert_eq!(click.len(), 1, "{item}");
    let did = &click[0];
    if let Some(send) = did["send"].as_array() {
        assert_eq!(send[0], "menu:action");
        let id = send[1].as_str().unwrap();
        return match id {
            "app.whatsNew" => Command::WhatsNew,
            // The quit chord's first press.
            "app.quitWarning" => Command::Quit,
            // A registry id: leak it to match the model's `&'static str`.
            id => Command::Shortcut(Box::leak(id.to_owned().into_boxed_str())),
        };
    }
    if let Some(url) = did["openExternal"].as_str() {
        return match url {
            GITHUB_URL => Command::OpenGitHub,
            ISSUES_URL => Command::ReportIssue,
            other => panic!("an unknown link {other}"),
        };
    }
    if did["dialog"].is_object() {
        assert_eq!(did["dialog"]["title"], "About Claudius");
        assert_eq!(did["dialog"]["message"], "Claudius");
        assert_eq!(did["dialog"]["buttons"], serde_json::json!(["OK"]));
        return Command::AboutClaudius;
    }
    panic!("an unknown click {did}")
}

/// menu.ts's template as the native menu should be: the dropped items
/// left out (and the separator they leave leading), `&` mnemonics off.
fn wanted(template: &Value, mac: bool) -> Vec<(String, Vec<Want>)> {
    template
        .as_array()
        .unwrap()
        .iter()
        .map(|menu| {
            let label = menu["label"].as_str().unwrap().replace('&', "");
            let mut out: Vec<Want> = Vec::new();
            for item in menu["submenu"].as_array().unwrap() {
                if item["type"] == "separator" {
                    if !out.is_empty() {
                        out.push(Want::Sep);
                    }
                    continue;
                }
                let own = item["label"].as_str().map(str::to_owned);
                if own.as_deref().is_some_and(|l| DROPPED.contains(&l)) {
                    continue;
                }
                let (role_label, role_accel) = match item["role"].as_str() {
                    Some(r) => role(r, mac),
                    None => (String::new(), None),
                };
                let label = own.unwrap_or(role_label);
                let accel = item["accelerator"]
                    .as_str()
                    .or(role_accel)
                    .map(|s| Accel::parse(s, mac).unwrap_or_else(|| panic!("{s} parses")));
                out.push(Want::Item(label, accel, command_of(item)));
            }
            (label, out)
        })
        .collect()
}

fn native(mac: bool, overrides: &Overrides) -> Vec<(String, Vec<Want>)> {
    model(mac, overrides)
        .into_iter()
        .map(|m| {
            let entries = m
                .entries
                .into_iter()
                .map(|e| match e {
                    Entry::Separator => Want::Sep,
                    Entry::Item(i) => Want::Item(i.label, i.accel, i.command),
                })
                .collect();
            (m.label.to_owned(), entries)
        })
        .collect()
}

fn assert_menus(got: Vec<(String, Vec<Want>)>, want: Vec<(String, Vec<Want>)>) {
    let names = |v: &[(String, Vec<Want>)]| v.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&got), names(&want));
    for ((name, g), (_, w)) in got.iter().zip(&want) {
        assert_eq!(g.len(), w.len(), "{name}: {g:#?}\nwant {w:#?}");
        for (i, (a, b)) in g.iter().zip(w).enumerate() {
            assert_eq!(a, b, "{name} item {i}");
        }
    }
}

#[test]
fn the_mac_menu_is_menu_ts_s() {
    let g = golden();
    assert_menus(native(true, &Overrides::default()), wanted(&g["mac"], true));
}

#[test]
fn the_linux_menu_is_menu_ts_s() {
    let g = golden();
    assert_menus(
        native(false, &Overrides::default()),
        wanted(&g["linux"], false),
    );
}

#[test]
fn a_remap_shows_in_the_menu() {
    let g = golden();
    // The same remap the recorder synced, as stored overrides.
    let o = Overrides::parse(Some(
        r#"{"tab.new":{"mod":true,"alt":false,"shift":true,"code":"KeyN"},
            "nav.commandPalette":{"mod":true,"alt":true,"shift":false,"code":"KeyP"},
            "tab.next":{"mod":false,"alt":true,"shift":false,"code":"BracketRight"}}"#,
    ));
    for (id, accel) in g["remap"].as_object().unwrap() {
        let b = o.resolve(id).unwrap();
        assert_eq!(
            Accel::from_binding(b, true),
            Accel::parse(accel.as_str().unwrap(), true),
            "{id}"
        );
    }
    assert_menus(native(true, &o), wanted(&g["macRemapped"], true));
    // A disabled action shows no accelerator (menu.ts falls back to its
    // default; here the user's "off" wins: the chord is unbound).
    let mut off = Overrides::default();
    off.set("tab.new", None);
    let file = &model(true, &off)[1];
    let new_tab = file.items().find(|i| i.label == "New Tab").unwrap();
    assert_eq!(new_tab.accel, None);
    assert_eq!(new_tab.command, Command::Shortcut("tab.new"));
}

#[test]
fn the_display_only_menu_shows_the_same_items() {
    // menu.ts's recording mode keeps every label and accelerator and stops
    // them firing; the native recorder's interceptor takes the keys first.
    let g = golden();
    fn strip(v: &Value) -> Value {
        match v {
            Value::Object(m) => Value::Object(
                m.iter()
                    .filter(|(k, _)| *k != "registerAccelerator")
                    .map(|(k, v)| (k.clone(), strip(v)))
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(strip).collect()),
            other => other.clone(),
        }
    }
    assert_eq!(strip(&g["macDisplayOnly"]), g["mac"]);
    fn all_off(v: &Value) -> bool {
        v.as_array().unwrap().iter().all(|i| {
            i["registerAccelerator"] == false
                && (!i["submenu"].is_array() || all_off(&i["submenu"]))
        })
    }
    assert!(all_off(&g["macDisplayOnly"]));
}

#[test]
fn the_synced_ids_are_the_shortcut_items() {
    let g = golden();
    let ids: Vec<&str> = g["menuAcceleratorIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let menus = model(true, &Overrides::default());
    let mut shortcut_items: Vec<&str> = menus
        .iter()
        .flat_map(|m| m.items())
        .filter_map(|i| match i.command {
            Command::Shortcut(id) => Some(id),
            _ => None,
        })
        .collect();
    let mut want = ids.clone();
    want.sort_unstable();
    shortcut_items.sort_unstable();
    assert_eq!(shortcut_items, want);
    for id in ids {
        // Rebindable here: the app binds it, so an override takes effect.
        assert!(shortcuts::rebindable(id), "{id}");
        let synced = g["syncedDefaults"][id].as_str().unwrap();
        let default = shortcuts::action(id).unwrap().default.unwrap();
        // `toElectronAccelerator` of the default.
        assert_eq!(
            Accel::from_binding(default, true),
            Accel::parse(synced, true),
            "{id}"
        );
        let item = menus
            .iter()
            .flat_map(|m| m.items())
            .find(|i| matches!(i.command, Command::Shortcut(s) if s == id))
            .unwrap();
        assert_eq!(item.accel, Accel::parse(synced, true), "{id}");
        assert!(item.enabled, "{id}");
    }
}

#[test]
fn only_the_zoom_items_are_disabled() {
    for mac in [true, false] {
        for m in model(mac, &Overrides::default()) {
            for i in m.items() {
                let zoom = matches!(
                    i.command,
                    Command::ResetZoom | Command::ZoomIn | Command::ZoomOut
                );
                assert_eq!(i.enabled, !zoom, "{}", i.label);
                // Every item but the two macOS fills has an action.
                let os_filled = matches!(i.command, Command::Services | Command::WindowList);
                assert_eq!(i.command.action().is_some(), !os_filled, "{}", i.label);
            }
        }
    }
}

#[test]
fn accelerators_become_keystrokes() {
    let k = |s: &str, mac| Accel::parse(s, mac).unwrap().keystroke();
    assert_eq!(k("CommandOrControl+Shift+T", true), "shift-cmd-t");
    assert_eq!(k("CommandOrControl+Shift+T", false), "ctrl-shift-t");
    assert_eq!(k("Alt+Cmd+I", true), "alt-cmd-i");
    assert_eq!(k("Control+Command+F", true), "ctrl-cmd-f");
    assert_eq!(k("CommandOrControl+Alt+Right", true), "alt-cmd-right");
    assert_eq!(k("Cmd+,", true), "cmd-,");
    assert_eq!(k("CommandOrControl+-", true), "cmd--");
    assert_eq!(k("CommandOrControl+Plus", true), "cmd-=");
    assert_eq!(k("Alt+F4", false), "alt-f4");
    assert_eq!(k("F11", false), "f11");
    assert_eq!(k("Cmd+Return", true), "cmd-enter");
    assert_eq!(k("Esc", true), "escape");
    for bad in ["", "Cmd+", "Hyper+K", "+"] {
        assert_eq!(Accel::parse(bad, true), None, "{bad}");
    }
    // `codeToAcceleratorToken`, and the keys it has no token for.
    for (code, token) in [
        ("KeyA", Some("A")),
        ("Digit7", Some("7")),
        ("ArrowUp", Some("Up")),
        ("ArrowDown", Some("Down")),
        ("BracketLeft", Some("[")),
        ("Period", Some(".")),
        ("Backslash", Some("\\")),
        ("Semicolon", Some(";")),
        ("Quote", Some("'")),
        ("Backquote", Some("`")),
        ("Space", Some("Space")),
        ("Enter", Some("Return")),
        ("Escape", Some("Esc")),
        ("Tab", Some("Tab")),
        ("Backspace", Some("Backspace")),
        ("Delete", Some("Delete")),
        ("Home", Some("Home")),
        ("PageDown", Some("PageDown")),
        ("F1", Some("F1")),
        ("F12", Some("F12")),
        ("F13", None),
        ("F0", None),
        ("Fn", None),
        ("IntlBackslash", None),
    ] {
        assert_eq!(key_token(code), token, "{code}");
    }
    // A modifier-only binding has no accelerator.
    let by_number = shortcuts::action("tab.selectByNumber")
        .unwrap()
        .default
        .unwrap();
    assert_eq!(Accel::from_binding(by_number, true), None);
}

#[test]
fn the_fixed_chords_are_menu_ts_s_literal_ones() {
    let mac: Vec<(String, Command)> = fixed_bindings(true);
    assert_eq!(
        mac,
        [
            ("cmd-h", Command::Hide),
            ("alt-cmd-h", Command::HideOthers),
            ("cmd-q", Command::Quit),
            ("alt-shift-cmd-v", Command::PasteAndMatchStyle),
            ("cmd-0", Command::ResetZoom),
            ("cmd-=", Command::ZoomIn),
            ("cmd--", Command::ZoomOut),
            ("ctrl-cmd-f", Command::ToggleFullscreen),
            ("cmd-m", Command::Minimize),
        ]
        .map(|(k, c)| (k.to_owned(), c))
    );
    let other: Vec<(String, Command)> = fixed_bindings(false);
    assert_eq!(
        other,
        [
            ("ctrl-q", Command::Quit),
            ("ctrl-0", Command::ResetZoom),
            ("ctrl-=", Command::ZoomIn),
            ("ctrl--", Command::ZoomOut),
            ("f11", Command::ToggleFullscreen),
            ("ctrl-m", Command::Minimize),
            ("alt-f4", Command::Close),
        ]
        .map(|(k, c)| (k.to_owned(), c))
    );
}

#[test]
fn the_quit_chord_is_handle_quit_chord() {
    let g = golden();
    for steps in g["quitChord"].as_array().unwrap() {
        let start = Instant::now();
        let mut chord = QuitChord::default();
        for step in steps.as_array().unwrap() {
            let at = step["at"].as_u64().unwrap();
            let did = &step["did"][0];
            let want = if did["app"] == "quit" {
                QuitStep::Quit
            } else {
                assert_eq!(did["send"][1], "app.quitWarning");
                QuitStep::Warn
            };
            let got = chord.press(start + Duration::from_millis(at));
            assert_eq!(got, want, "{steps}");
        }
    }
    // A quit disarms: the next press warns again.
    let start = Instant::now();
    let mut chord = QuitChord::default();
    assert_eq!(chord.press(start), QuitStep::Warn);
    assert_eq!(
        chord.press(start + Duration::from_millis(10)),
        QuitStep::Quit
    );
    assert_eq!(
        chord.press(start + Duration::from_millis(20)),
        QuitStep::Warn
    );
}

/// The registry rows the menu owns with a chord of its own (U18a3): the
/// Settings card reads them from here. Each role item stands for the
/// registry row of the same name, a registry-dispatched item is not fixed,
/// and every id named is a registry row.
#[test]
fn the_fixed_items_name_their_registry_rows() {
    let rows = [
        ("app.quit", Command::Quit, None),
        ("window.minimize", Command::Minimize, Some("minimize")),
        ("window.zoom", Command::Zoom, Some("zoom")),
        (
            "window.toggleFullscreen",
            Command::ToggleFullscreen,
            Some("togglefullscreen"),
        ),
        ("view.zoomReset", Command::ResetZoom, Some("resetZoom")),
        ("view.zoomIn", Command::ZoomIn, Some("zoomIn")),
        ("view.zoomOut", Command::ZoomOut, Some("zoomOut")),
    ];
    for (id, command, role) in rows {
        assert_eq!(command.registry_id(), Some(id));
        assert_eq!(command.role(), role, "{id}");
        let item = fixed_item(id, true).unwrap_or_else(|| panic!("{id} has an item"));
        assert_eq!(item.command, command, "{id}");
        // The zoom items are in the menu, disabled (U18a1).
        assert_eq!(item.enabled, !id.starts_with("view."), "{id}");
    }
    // The item's own chord, which each fixed row's registry default now is
    // on both platforms (U18a5: full screen's was ⌘F, Find session's).
    assert_eq!(
        fixed_item("window.toggleFullscreen", true).and_then(|i| i.accel),
        Accel::parse("Control+Command+F", true)
    );
    assert_eq!(
        fixed_item("window.toggleFullscreen", false).and_then(|i| i.accel),
        Accel::parse("F11", false)
    );
    for mac in [true, false] {
        for (id, ..) in rows {
            let Some(item) = fixed_item(id, mac) else {
                continue;
            };
            let default = shortcuts::action(id).and_then(|a| a.default_for(mac));
            assert_eq!(
                default.and_then(|b| Accel::from_binding(b, mac)),
                item.accel,
                "{id} mac={mac}"
            );
        }
    }
    assert_eq!(
        fixed_item("app.quit", false).and_then(|i| i.accel),
        Accel::parse("Ctrl+Q", false)
    );
    // Off macOS the Window menu has no Zoom.
    assert_eq!(fixed_item("window.zoom", false), None);
    // Registry-dispatched items follow the overrides: not fixed. Nor is an
    // action the menu doesn't have.
    for id in [
        "tab.new",
        "app.preferences",
        "nav.commandPalette",
        "view.reload",
        "nav.git",
    ] {
        assert_eq!(fixed_item(id, true), None, "{id}");
        assert_eq!(fixed_item(id, false), None, "{id}");
    }
    assert_eq!(Command::Shortcut("tab.new").registry_id(), Some("tab.new"));
    // Seven fixed rows on macOS, six elsewhere; every id is a registry row,
    // and no row has two items.
    for (mac, want) in [(true, 7), (false, 6)] {
        let mut ids: Vec<&str> = model(mac, &Overrides::default())
            .iter()
            .flat_map(|m| m.items())
            .filter(|i| !matches!(i.command, Command::Shortcut(_)))
            .filter_map(|i| i.command.registry_id())
            .collect();
        assert_eq!(ids.len(), want);
        for id in &ids {
            assert!(shortcuts::action(id).is_some(), "{id}");
            assert!(!shortcuts::rebindable(id), "{id}");
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), want);
    }
    // The items with no registry row.
    for command in [
        Command::About,
        Command::Services,
        Command::Hide,
        Command::HideOthers,
        Command::ShowAll,
        Command::Undo,
        Command::Paste,
        Command::BringAllToFront,
        Command::WindowList,
        Command::Close,
        Command::WhatsNew,
        Command::AboutClaudius,
    ] {
        assert_eq!(command.registry_id(), None, "{command:?}");
    }
}
