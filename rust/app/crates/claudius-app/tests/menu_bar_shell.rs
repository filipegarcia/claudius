//! The menu bar (U18a) in a headless GPUI shell over the bundled fixture:
//! the menus `init` installs, each item's action doing what its keyboard
//! shortcut does (the menu path is `App::dispatch_action`, as GPUI's
//! `on_app_menu_action`), the key equivalents GPUI would show (each
//! action's first binding in the keymap) following a user override, the
//! quit chord and its HUD, the links, What's New, About and the window
//! items. The menu bar itself can't be drawn headless (it's AppKit's).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{
    self, AboutApp, AboutClaudius, Command, DeleteSelection, GITHUB_URL, ISSUES_URL, Minimize,
    OpenGitHub, PasteAndMatchStyle, QUIT_WARNING_MS, Quit, ReportIssue, ResetZoom,
    ToggleFullscreen, WhatsNew, ZoomIn, ZoomOut, ZoomWindow, model,
};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts::{self, Binding, NewTab, Overrides};
use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use gpui::{
    Action, AppContext as _, Entity, Focusable as _, Keystroke, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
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

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| {
        s.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx)
    });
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

fn keys(cx: &mut VisualTestContext, keystrokes: &str) {
    cx.simulate_keystrokes(keystrokes);
    settle(cx);
}

/// A menu item's click: GPUI's `on_app_menu_action` is
/// `cx.dispatch_action(action)`, to the active window.
fn click(cx: &mut VisualTestContext, action: &dyn Action) {
    cx.update(|window, _| window.activate_window());
    cx.cx.update(|cx| {
        assert!(cx.active_window().is_some(), "a window is active");
        cx.dispatch_action(action);
    });
    settle(cx);
}

/// What the shell shows, with the tabs a test opened named `new`.
#[derive(Debug, PartialEq)]
struct Snap {
    route: Route,
    tabs: Vec<String>,
    active: Option<String>,
    overlay: Option<String>,
    form: bool,
    /// The left navigation rail hidden (⌘B, U18a2).
    sidebar_hidden: bool,
}

fn snap(shell: &Entity<Shell>, cx: &mut VisualTestContext, known: &[String]) -> Snap {
    cx.read(|cx| {
        let s = shell.read(cx);
        let st = s.state();
        let name = |t: &str| {
            if known.iter().any(|k| k == t) {
                t.to_owned()
            } else {
                "new".to_owned()
            }
        };
        let strip = st.strip(W1);
        Snap {
            route: st.route().clone(),
            tabs: strip.map_or(Vec::new(), |s| s.tabs().iter().map(|t| name(t)).collect()),
            active: strip.and_then(|s| s.active()).map(name),
            overlay: s.overlay_kind().map(|k| format!("{k:?}")),
            form: s.workspace_form().is_some(),
            sidebar_hidden: s.sidebar_hidden(),
        }
    })
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| shell.read(cx).state().strip(W1).unwrap().tabs().to_vec())
}

#[test]
fn init_installs_the_menu_bar() {
    let mut app = app();
    let (_shell, cx) = open(&mut app);
    let menus = cx.cx.update(|cx| cx.get_menus()).expect("menus are set");
    let names: Vec<String> = menus.iter().map(|m| m.name.to_string()).collect();
    assert_eq!(
        names,
        ["Claudius", "File", "Edit", "View", "Tab", "Window", "Help"]
    );
    // The items GPUI got, in the model's order (the window list is
    // macOS's; Services is its submenu).
    let want = model(true, &Overrides::default());
    for (m, w) in menus.iter().zip(&want) {
        let got: Vec<String> = m
            .items
            .iter()
            .map(|i| match i {
                gpui::OwnedMenuItem::Separator => "-".to_owned(),
                gpui::OwnedMenuItem::Submenu(s) => format!("sub {}", s.name),
                gpui::OwnedMenuItem::SystemMenu(s) => format!("os {}", s.name),
                gpui::OwnedMenuItem::Action { name, disabled, .. } => {
                    format!("{name}{}", if *disabled { " (off)" } else { "" })
                }
            })
            .collect();
        let expected: Vec<String> = w
            .entries
            .iter()
            .filter_map(|e| match e {
                menu_bar::Entry::Separator => Some("-".to_owned()),
                menu_bar::Entry::Item(i) if i.command == Command::WindowList => None,
                menu_bar::Entry::Item(i) if i.command == Command::Services => {
                    Some(format!("os {}", i.label))
                }
                menu_bar::Entry::Item(i) => Some(format!(
                    "{}{}",
                    i.label,
                    if i.enabled { "" } else { " (off)" }
                )),
            })
            .collect();
        assert_eq!(got, expected, "{}", m.name);
    }
}

/// Each registry item's click does what its chord does, from the same
/// start (tab 2 active, a closed tab to reopen).
#[test]
fn each_shortcut_item_does_what_its_chord_does() {
    let items: Vec<(String, &'static str, String)> = model(true, &Overrides::default())
        .iter()
        .flat_map(|m| m.items().cloned().collect::<Vec<_>>())
        .filter_map(|i| match i.command {
            Command::Shortcut(id) => Some((i.label, id, i.accel?.keystroke())),
            _ => None,
        })
        .collect();
    assert_eq!(items.len(), 19);
    let changes = [
        "app.preferences",
        "tab.new",
        "app.openWorkspace",
        "tab.reopen",
        "tab.close",
        "nav.commandPalette",
        "nav.cheatsheet",
        "tab.next",
        "tab.prev",
        "tab.go1",
        "tab.go3",
        "tab.go4",
        "tab.go5",
        "tab.last",
        "nav.toggleSidebar",
    ];
    for (label, id, chord) in items {
        let run = |via_menu: bool| {
            let mut app = app();
            let (shell, cx) = open(&mut app);
            let known = tabs(&shell, cx);
            keys(cx, "cmd-4");
            keys(cx, "cmd-w");
            keys(cx, "cmd-2");
            let before = snap(&shell, cx, &known);
            if via_menu {
                let action = menu_bar::shortcut_action(id).expect("a bound action");
                click(cx, action.as_ref());
            } else {
                keys(cx, &chord);
            }
            (before, snap(&shell, cx, &known))
        };
        let (before, by_menu) = run(true);
        let (_, by_key) = run(false);
        assert_eq!(by_menu, by_key, "{label} ({id}, {chord})");
        assert_eq!(
            by_menu != before,
            changes.contains(&id),
            "{label}: {before:?} -> {by_menu:?}"
        );
    }
}

#[test]
fn open_workspace_opens_the_new_workspace_form() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    click(cx, &shortcuts::OpenWorkspace);
    assert!(cx.read(|cx| shell.read(cx).workspace_form().is_some()));
}

/// GPUI shows an item's key equivalent from the keymap: each action's
/// first binding. They are the model's accelerators, and an override
/// moves the shortcut items' with the chord that fires.
#[test]
fn the_key_equivalents_are_the_model_s_and_follow_overrides() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let first = |cx: &mut VisualTestContext, action: &dyn Action| {
        cx.cx.update(|cx| {
            cx.key_bindings()
                .borrow()
                .bindings_for_action(action)
                .next()
                .map(|b| {
                    let k = &b.keystrokes()[0];
                    (*k.modifiers(), k.key().to_owned())
                })
        })
    };
    let parsed = |s: &str| {
        // `Keystroke::parse` wants a `&'static str`.
        let k = Keystroke::parse(Box::leak(s.to_owned().into_boxed_str())).unwrap();
        (k.modifiers, k.key)
    };
    let check = |cx: &mut VisualTestContext, o: &Overrides| {
        for m in model(true, o) {
            for i in m.items() {
                let Some(action) = i.command.action() else {
                    continue;
                };
                let want = i.accel.as_ref().map(|a| parsed(&a.keystroke()));
                assert_eq!(first(cx, action.as_ref()), want, "{}", i.label);
            }
        }
    };
    check(cx, &Overrides::default());
    let installs = |cx: &mut VisualTestContext| cx.cx.update(|cx| menu_bar::installs(cx));
    let before = installs(cx);
    assert!(before >= 1);

    let mut o = Overrides::default();
    o.set(
        "tab.new",
        Some(Binding {
            cmd: true,
            ctrl: false,
            alt: false,
            shift: true,
            code: Some("KeyN"),
        }),
    );
    o.set("nav.cheatsheet", None);
    cx.update(|_, cx| shortcuts::apply(o.clone(), cx));
    settle(cx);
    check(cx, &o);
    assert_eq!(first(cx, &NewTab), Some(parsed("cmd-shift-n")));
    // The menu was set again (GPUI reads the keymap then), and the new
    // chord is the one that fires.
    assert_eq!(installs(cx), before + 1);
    assert!(cx.cx.update(|cx| cx.get_menus()).is_some());
    let before = tabs(&shell, cx).len();
    keys(cx, "cmd-t");
    assert_eq!(tabs(&shell, cx).len(), before);
    keys(cx, "cmd-shift-n");
    assert_eq!(tabs(&shell, cx).len(), before + 1);
}

/// One press of a chord the menu and the keymap share fires once: the
/// window's keymap has it (GPUI hands the menu only what the window
/// doesn't handle).
#[test]
fn a_shared_chord_fires_once() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    let before = tabs(&shell, cx).len();
    keys(cx, "cmd-t");
    assert_eq!(tabs(&shell, cx).len(), before + 1);
    keys(cx, "cmd-k");
    assert!(cx.read(|cx| shell.read(cx).command_palette().is_some()));
    // ⌘⌥H is nav.hooks' and Hide Others': the shortcut wins (the test
    // platform's hide_other_apps would panic).
    keys(cx, "escape");
    keys(cx, "cmd-alt-h");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::page(W1, WorkspacePage::Hooks)
    );
}

#[test]
fn quit_is_a_double_press_with_a_hud() {
    let mut app = app();
    let (_shell, cx) = open(&mut app);
    let hud = |cx: &mut VisualTestContext| cx.cx.update(|cx| menu_bar::quit_hud_shown(cx));
    let quits = |cx: &mut VisualTestContext| cx.cx.update(|cx| menu_bar::quit_requests(cx));
    // The first press warns.
    click(cx, &Quit);
    assert!(hud(cx));
    assert!(cx.debug_bounds("quit-warning-toast").is_some());
    assert_eq!(quits(cx), 0);
    // A second inside the window quits.
    cx.executor()
        .advance_clock(Duration::from_millis(QUIT_WARNING_MS - 1));
    keys(cx, "cmd-q");
    assert_eq!(quits(cx), 1);
    assert!(!hud(cx));
    // The HUD hides on its own after the window, and a later press warns
    // again instead of quitting.
    keys(cx, "cmd-q");
    assert!(hud(cx));
    cx.executor()
        .advance_clock(Duration::from_millis(QUIT_WARNING_MS));
    settle(cx);
    assert!(!hud(cx));
    assert!(cx.debug_bounds("quit-warning-toast").is_none());
    cx.executor().advance_clock(Duration::from_millis(200));
    click(cx, &Quit);
    assert_eq!(quits(cx), 1);
    assert!(hud(cx));
}

/// The shell's open question.
fn asked(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()))
}

#[test]
fn help_opens_the_links_the_release_notes_and_about() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    click(cx, &OpenGitHub);
    assert_eq!(cx.opened_url().as_deref(), Some(GITHUB_URL));
    click(cx, &ReportIssue);
    assert_eq!(cx.opened_url().as_deref(), Some(ISSUES_URL));
    click(cx, &WhatsNew);
    assert!(cx.read(|cx| shell.read(cx).whats_new().is_some()));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.close_whats_new(window, cx)));
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).whats_new().is_none()));
    for about in [&AboutClaudius as &dyn Action, &AboutApp] {
        assert_eq!(asked(&shell, cx), None);
        click(cx, about);
        // No system sheet: the app can be quit under it (GF870).
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            asked(&shell, cx).as_deref(),
            Some("Claudius\nVersion 0.3.358.0")
        );
        assert!(cx.debug_bounds("confirm-no").is_none(), "only an OK");
        cx.simulate_keystrokes("enter");
        settle(cx);
    }
    assert_eq!(menu_bar::about_detail(), "Version 0.3.358.0");
}

/// How often the installed About panel was shown (one test uses it).
static PANELS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn count_panel(_: &mut gpui::App) {
    PANELS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn the_app_menus_about_is_the_standard_panel_once_installed() {
    // U18a4: Electron's `role: "about"` shows AppKit's standard About panel
    // (`app.showAboutPanel()`), Help → About Claudius menu.ts's dialog.
    // The app's `main` installs the panel; a test installs a counter, so no
    // AppKit window opens.
    let mut app = app();
    app.update(|cx| menu_bar::set_about_panel(count_panel, cx));
    let (shell, cx) = open(&mut app);
    click(cx, &AboutApp);
    assert_eq!(PANELS.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(asked(&shell, cx), None, "the panel, not the dialog");
    click(cx, &AboutClaudius);
    assert!(asked(&shell, cx).is_some(), "Help's item is the dialog");
    assert_eq!(PANELS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn the_about_panel_takes_the_packaged_apps_info_plist_values() {
    // electron-builder's Info.plist: CFBundleName "Claudius", the version as
    // CFBundleShortVersionString and CFBundleVersion, and its `copyright`.
    let options = menu_bar::about_panel_options();
    let want = [
        ("ApplicationName", "Claudius"),
        ("ApplicationVersion", "0.3.358.0"),
        ("Version", "0.3.358.0"),
        ("Copyright", "Copyright (c) Claudius Network"),
    ];
    let got: Vec<(&str, &str)> = options.iter().map(|(k, v)| (*k, v.as_str())).collect();
    assert_eq!(got, want);
    // The keys are AppKit's option keys, and the dictionary holds them.
    // SAFETY: AppKit's extern constants, read on any thread.
    let appkit = unsafe {
        [
            objc2_app_kit::NSAboutPanelOptionApplicationName,
            objc2_app_kit::NSAboutPanelOptionApplicationVersion,
            objc2_app_kit::NSAboutPanelOptionVersion,
        ]
    };
    for (key, (want, _)) in appkit.iter().zip(want) {
        assert_eq!(key.to_string(), want);
    }
    let dict = menu_bar::about_panel_dictionary();
    assert_eq!(dict.count(), 4);
    for (k, v) in want {
        let key = objc2_foundation::NSString::from_str(k);
        let value = dict.objectForKey(&key).expect("the key");
        let value = value
            .downcast_ref::<objc2_foundation::NSString>()
            .expect("an NSString");
        assert_eq!(value.to_string(), v);
    }
}

#[test]
fn the_window_items_reach_the_window() {
    let mut app = app();
    let (_shell, cx) = open(&mut app);
    let full = |cx: &mut VisualTestContext| cx.update(|window, _| window.is_fullscreen());
    assert!(!full(cx));
    click(cx, &ToggleFullscreen);
    assert!(full(cx));
    keys(cx, "ctrl-cmd-f");
    assert!(!full(cx));
    // Minimize and Zoom are the window's (the test window can't do them).
    let available = |cx: &mut VisualTestContext, a: &dyn Action| {
        cx.update(|w, cx| w.is_action_available(a, cx))
    };
    assert!(available(cx, &Minimize));
    assert!(available(cx, &ZoomWindow));
    // The zoom items are the app's (U18a1): what AppKit's menu validation
    // reads (`App::is_action_available`) has them, and each zooms the
    // window as its chord does.
    for zoom in [&ResetZoom as &dyn Action, &ZoomIn, &ZoomOut] {
        assert!(cx.cx.update(|cx| cx.is_action_available(zoom)));
    }
    use claudius_app::zoom::factor;
    let zoom = |cx: &mut VisualTestContext| cx.update(|window, _| window.zoom_factor());
    assert_eq!(zoom(cx), 1.0);
    click(cx, &ZoomIn);
    assert_eq!(zoom(cx), factor(0.5));
    click(cx, &ZoomIn);
    assert_eq!(zoom(cx), factor(1.0));
    keys(cx, "cmd--");
    assert_eq!(zoom(cx), factor(0.5));
    click(cx, &ZoomOut);
    assert_eq!(zoom(cx), 1.0);
    click(cx, &ZoomOut);
    assert_eq!(zoom(cx), factor(-0.5));
    keys(cx, "cmd-=");
    assert_eq!(zoom(cx), 1.0);
    keys(cx, "cmd-= cmd-=");
    click(cx, &ResetZoom);
    assert_eq!(zoom(cx), 1.0);
    keys(cx, "cmd-- cmd--");
    assert_eq!(zoom(cx), factor(-1.0));
    keys(cx, "cmd-0");
    assert_eq!(zoom(cx), 1.0);
}

/// The Edit items act on the focused field, as the chords do.
#[test]
fn the_edit_items_reach_the_focused_field() {
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_composer::fixture::FixtureComposer;
    use gpui_kit::component::input::MoveHome;
    let mut app = app();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    let text = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let c = shell.read(cx).composer().unwrap();
            c.read(cx).editor().read(cx).value().to_string()
        })
    };
    let item = |c: Command| c.action().expect("an action");
    let available = |cx: &mut VisualTestContext, a: &dyn Action| {
        cx.update(|w, cx| w.is_action_available(a, cx))
    };
    for c in [
        Command::Undo,
        Command::Redo,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::PasteAndMatchStyle,
        Command::Delete,
        Command::SelectAll,
    ] {
        assert!(available(cx, item(c).as_ref()), "{c:?}");
    }
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    click(cx, item(Command::PasteAndMatchStyle).as_ref());
    assert_eq!(text(cx), "pasted");
    click(cx, item(Command::SelectAll).as_ref());
    click(cx, item(Command::Cut).as_ref());
    assert_eq!(text(cx), "");
    click(cx, item(Command::Paste).as_ref());
    click(cx, item(Command::Paste).as_ref());
    assert_eq!(text(cx), "pastedpasted");
    // Delete deletes forward from the caret.
    cx.update(|window, cx| window.dispatch_action(Box::new(MoveHome), cx));
    settle(cx);
    click(cx, item(Command::Delete).as_ref());
    assert_eq!(text(cx), "astedpasted");
    click(cx, item(Command::SelectAll).as_ref());
    click(cx, item(Command::Delete).as_ref());
    assert_eq!(text(cx), "");
}

/// A window without any of the shell's handlers, as a Git file window and the
/// in-app browser are.
struct Plain(Entity<gpui_kit::component::input::InputState>);

impl gpui::Render for Plain {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui_kit::component::input::Input::new(&self.0)
    }
}

/// GF571: the window items act on the window in front. (The test platform
/// has no Minimize and no Zoom.)
#[test]
fn the_window_items_act_on_a_window_of_any_kind() {
    use gpui::AppContext as _;
    let mut app = app();
    let (_shell, main) = open(&mut app);
    let (front, view) = main
        .update(|_, cx| {
            gpui_kit::open_window(gpui::WindowOptions::default(), cx, |window, cx| {
                let input = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx));
                cx.new(|_| Plain(input))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(front, main);
    let input = cx.read(|cx| view.read(cx).0.clone());
    cx.update(|window, cx| {
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    });
    settle(&mut cx);
    click(&mut cx, &ToggleFullscreen);
    assert!(cx.update(|window, _| window.is_fullscreen()));
    assert!(!main.update(|window, _| window.is_fullscreen()));
    click(&mut cx, &PasteAndMatchStyle);
    let text = |cx: &mut VisualTestContext| cx.read(|cx| input.read(cx).value().to_string());
    assert_eq!(text(&mut cx), "pasted");
    cx.simulate_keystrokes("home");
    click(&mut cx, &DeleteSelection);
    assert_eq!(text(&mut cx), "asted");
}

/// GF350: Close in the menu (⌘W) closes the in-app browser's window. Its page
/// has the keyboard, so nothing in the window has GPUI's focus.
#[test]
fn close_closes_the_browser_window() {
    use claudius_webview::browser::BrowserView;
    let mut app = app();
    let (_shell, cx) = open(&mut app);
    let close: [&dyn Action; 2] = [&menu_bar::CloseWindow, &shortcuts::CloseTab];
    for action in close {
        let browser = cx.update(|_, cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| BrowserView::blank_in(claudius_app::webview_host::chrome(), cx))
            })
            .expect("the window")
        });
        cx.run_until_parked();
        cx.cx.update(|cx| {
            browser
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    assert!(window.focused(cx).is_none());
                })
                .unwrap();
        });
        cx.run_until_parked();
        assert_eq!(cx.cx.update(|cx| cx.windows().len()), 2);
        cx.cx.update(|cx| cx.dispatch_action(action));
        cx.run_until_parked();
        assert_eq!(
            cx.cx.update(|cx| cx.windows().len()),
            1,
            "{}",
            action.name()
        );
    }
}
