//! The shell for VoiceOver and the keyboard (U22d), over the bundled
//! fixture in a headless window under gpui-kit's `Root` (its Tab, as the
//! app's window): the landmarks (the rails a Navigation each, the page
//! Main), the session tabs as a TabList of Tabs with the active one
//! selected, the close buttons named by their tab with ⌘W on the active
//! one, the workspace rail's buttons and the side nav's links by name with
//! their chords, the Tab order (workspace rail → side nav → tabs → page →
//! composer → the title bar's own buttons), Escape on the hidden tabs' menu
//! (SessionTabs.tsx:691), and ⌘⌥T (`session.focusTitle`). And the unread
//! notifications (U15a3): a hidden tab's badge in the menu's row
//! (SessionTabs.tsx:967-974), and a click on the active tab marking it read
//! (ChatSurface.tsx:2366-2373).
//! The AccessKit nodes are read through `claudius-a11y`'s probe. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, Toggled, probe};
use claudius_app::data::{ShellData, TabStatus};
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts::{self, Binding, Overrides};
use claudius_app::status::FixtureShellStatus;
use claudius_app::tabs::{TabView, close_tab_label, current_year, number_chord, tab_description};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_notifications::NotificationsData;
use claudius_notifications::fixture::{Call, FixtureNotificationsData, row};
use gpui::{
    AppContext as _, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W3: &str = "wks_c09d4e7f1b36";
const PINNED: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const UNTITLED: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
const LEAK: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
const NO_ROW: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    cx
}

/// The fixture shell under `Root`, `width` wide, with the composer (and the
/// status line it sits under) when `composer`.
fn open(
    app: &mut TestAppContext,
    width: f32,
    composer: bool,
) -> (Entity<Shell>, VisualTestContext) {
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut shell = Shell::with_transcripts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    );
                    if composer {
                        shell.set_status_target(status, cx);
                    }
                    shell
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(width), px(900.)));
    if composer {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.set_composer_target(fx, cx)));
    }
    settle(&mut cx);
    (shell, cx)
}

/// Runs the tasks, then draws (the strip measures, then fits).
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

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    settle(cx);
}

/// A key's press and release (GPUI clicks a focused control on the
/// release).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn node(cx: &mut VisualTestContext, id: &str) -> probe::Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("{id} isn't drawn (or isn't probed)"))
}

fn drawn(cx: &mut VisualTestContext, id: &str) -> bool {
    cx.update(|window, _| probe::find(window, id)).is_some()
}

/// A keyboard control: in the tree, focusable and clickable.
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!(n.role(), Some(role), "{:?}", n.path);
    assert_eq!(n.name(), Some(name), "{:?}", n.path);
    assert!(n.in_tree(), "{name}");
    assert!(n.focusable(), "{name} is a tab stop");
    assert!(n.clickable(), "{name} clicks");
}

fn active_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace()?.id.clone();
        s.strip(&ws)?.active().map(str::to_owned)
    })
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn nonce(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> u64 {
    cx.read(|cx| shell.read(cx).title_edit_nonce())
}

/// Where the keyboard focus is: the composer's box, or the innermost
/// landmark's key context around the focused element.
fn region(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> &'static str {
    cx.update(|window, cx| {
        let editor = shell
            .read(cx)
            .composer()
            .map(|c| c.read(cx).editor().read(cx).focus_handle(cx));
        if editor.is_some_and(|e| e.is_focused(window)) {
            return "composer";
        }
        let stack = window.context_stack();
        let has = |n: &str| stack.iter().any(|c| c.contains(n));
        // The composer's own controls are tab stops too (U22g).
        if has(claudius_composer::view::KEY_CONTEXT) {
            return "composer";
        }
        if has(nav::HIDDEN_TABS_CONTEXT) {
            "hidden-tabs"
        } else if has(nav::SESSION_TABS_CONTEXT) {
            "tabs"
        } else if has(nav::WORKSPACE_RAIL_CONTEXT) {
            "workspace-rail"
        } else if has(nav::SIDE_NAV_CONTEXT) {
            "side-nav"
        } else if has(nav::MAIN_CONTEXT) {
            "page"
        } else if window.focused(cx).is_some() {
            "other"
        } else {
            "none"
        }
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

// ---- the pure helpers -------------------------------------------------------

#[test]
fn the_helpers_name_tabs_as_the_ts_labels_them() {
    let t = |label: &str| TabView {
        id: "0123456789abcdef".into(),
        label: label.into(),
        status: TabStatus::Idle,
        pinned: false,
        split: false,
        active: false,
    };
    assert_eq!(t("Port the shell").a11y_name(), "Port the shell");
    assert_eq!(t("Port the shell").strip_a11y_name(), "Port the shell");
    // U40a: the split pane's tab, in the strip, after its indicator's
    // `aria-label` (Chromium 147 names the TS select button "In split view
    // Second pane"); its label elsewhere (pane header, close, menu row).
    let split = TabView {
        split: true,
        ..t("Second pane")
    };
    assert_eq!(split.a11y_name(), "Second pane");
    assert_eq!(split.strip_a11y_name(), "In split view Second pane");
    // `t.id.slice(0, 8)` while it has no label.
    assert_eq!(t("").a11y_name(), "01234567");
    assert_eq!(
        close_tab_label("Port the shell"),
        "Close tab Port the shell"
    );
    // The status, then the badge's `aria-label`, singular or plural.
    assert_eq!(tab_description(TabStatus::Running, 0), "running");
    assert_eq!(
        tab_description(TabStatus::NeedsInput, 1),
        "needs_input, 1 unread notification"
    );
    assert_eq!(
        tab_description(TabStatus::Idle, 12),
        "idle, 12 unread notifications"
    );
    // `${modHint}${n}`: the binding's modifiers, then the tab's digit.
    let by_number = Binding {
        code: None,
        ..chord(true, false, true, "Digit1")
    };
    assert_eq!(
        number_chord(Some(3), Some(by_number), true).as_deref(),
        Some("⌘⇧3")
    );
    assert_eq!(
        number_chord(Some(9), Some(by_number), false).as_deref(),
        Some("Ctrl+Shift+9")
    );
    // A keyed override keeps its modifiers; no number, or no binding: none.
    assert_eq!(
        number_chord(Some(2), Some(chord(false, true, false, "KeyA")), true).as_deref(),
        Some("⌥2")
    );
    assert_eq!(number_chord(None, Some(by_number), true), None);
    assert_eq!(number_chord(Some(1), None, true), None);
}

#[test]
fn focus_title_matches_its_effective_chord_as_match_binding() {
    let k = |s: &'static str| Keystroke::parse(s).unwrap();
    let none = Overrides::default();
    assert!(shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-t"),
        &none
    ));
    // `mod` is ⌘ or Ctrl.
    assert!(shortcuts::matches(
        "session.focusTitle",
        &k("ctrl-alt-t"),
        &none
    ));
    for other in [
        "cmd-t",
        "alt-t",
        "cmd-alt-shift-t",
        "cmd-alt-y",
        "t",
        "cmd",
        "alt",
    ] {
        assert!(
            !shortcuts::matches("session.focusTitle", &k(other), &none),
            "{other}"
        );
    }
    // A rebind moves it; disabled, nothing matches.
    let mut o = Overrides::default();
    o.set("session.focusTitle", Some(chord(true, true, false, "KeyY")));
    assert!(shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-y"),
        &o
    ));
    assert!(!shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-t"),
        &o
    ));
    o.set("session.focusTitle", None);
    assert!(!shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-t"),
        &o
    ));
    // A modifier-only binding matches any key under its modifiers.
    let mut o = Overrides::default();
    o.set(
        "session.focusTitle",
        Some(Binding {
            code: None,
            ..chord(true, true, false, "KeyT")
        }),
    );
    assert!(shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-q"),
        &o
    ));
    assert!(!shortcuts::matches("session.focusTitle", &k("cmd-q"), &o));
    // Also a key the keymap has no code for.
    assert!(shortcuts::matches(
        "session.focusTitle",
        &k("cmd-alt-f19"),
        &o
    ));
    assert!(!shortcuts::matches("session.focusTitle", &k("cmd-f19"), &o));
    // An unknown action never matches; the listener's action is rebindable.
    assert!(!shortcuts::matches("nope", &k("cmd-alt-t"), &none));
    assert!(shortcuts::rebindable("session.focusTitle"));
    assert!(!shortcuts::rebindable("window.minimize"));
}

// ---- the probe over the fixture shell ---------------------------------------

#[test]
fn the_rails_are_navigation_landmarks_and_the_page_is_main() {
    let mut app = app();
    let (_shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    let rail = node(cx, "workspace-rail");
    assert_eq!(rail.role(), Some(Role::Navigation));
    assert_eq!(rail.name(), Some("Workspace switcher"));
    assert!(rail.in_tree() && !rail.focusable());
    let nav = node(cx, "nav-rail");
    assert_eq!(nav.role(), Some(Role::Navigation));
    assert_eq!(nav.name(), Some("Left nav"));
    let main = node(cx, "main");
    assert_eq!(main.role(), Some(Role::Main));
    assert!(main.in_tree() && !main.focusable() && !main.clickable());
    // Side by side: the rails, then the page.
    let x = |n: &probe::Snapshot| n.bounds.unwrap().origin.x;
    assert!(x(&rail) < x(&nav) && x(&nav) < x(&main));
}

#[test]
fn the_first_tab_lands_on_the_workspace_rail() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    // The shell's own focus (it takes it back from a blur), in no landmark.
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    assert_eq!(region(&shell, cx), "other");
    // The title bar's own buttons come after the page, so the first Tab
    // lands where the React app's does: the workspace rail's first tile.
    keys(cx, "tab");
    assert_eq!(region(&shell, cx), "workspace-rail");
}

#[test]
fn the_tab_strip_is_a_tab_list_with_the_active_tab_selected() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    let list = node(cx, "session-tab-list");
    assert_eq!(list.role(), Some(Role::TabList));
    assert_eq!(list.name(), Some("Session tabs"));
    assert!(!list.focusable());
    // Every tab, in the strip's order, with its number's chord (⌘⇧n).
    let tabs = [
        (PINNED, "Release checklist", "idle"),
        (RUNNING, "Port the app shell to GPUI", "running"),
        (NEEDS, "Fix flaky e2e: session tabs", "needs_input"),
        (LEAK, "Investigate the SSE memory leak", "background"),
        (NO_ROW, "0f4b8c2a", "background"),
    ];
    for (i, (id, label, _)) in tabs.iter().enumerate() {
        let n = node(cx, &format!("tab-{id}"));
        control(&n, Role::Tab, label);
        assert_eq!(n.selected(), Some(*id == RUNNING), "{label}");
        let digit = [1, 2, 3, 5, 6][i];
        assert_eq!(
            n.keyboard_shortcut(),
            Some(format!("⌘⇧{digit}").as_str()),
            "{label}"
        );
    }
    let running = node(cx, &format!("tab-{RUNNING}"));
    assert_eq!(running.description(), Some("running"));
    let needs = node(cx, &format!("tab-{NEEDS}"));
    assert_eq!(needs.description(), Some("needs_input"));
    // The untitled tab is named by its date label, as drawn.
    let untitled = node(cx, &format!("tab-{UNTITLED}"));
    assert_eq!(untitled.role(), Some(Role::Tab));
    assert_eq!(untitled.selected(), Some(false));
    let label = cx.read(|cx| {
        let s = shell.read(cx);
        let state = s.state();
        let views = state.tab_views(s.bound_state(W1), current_year());
        views
            .iter()
            .find(|t| t.id == UNTITLED)
            .unwrap()
            .label
            .clone()
    });
    assert_eq!(untitled.name(), Some(label.as_str()));
    // New tab, close all; no chevron while everything fits.
    let new = node(cx, "tabs-new");
    control(&new, Role::Button, "New session tab");
    assert_eq!(new.keyboard_shortcut(), Some("⌘T"));
    control(&node(cx, "tabs-close-all"), Role::Button, "Close all tabs");
    assert!(!drawn(cx, "tabs-overflow"));

    // Selecting another tab moves the selection; the press leaves the
    // focus to the shell, not to the tab.
    click(cx, "tab-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    assert_eq!(region(&shell, cx), "other");
    assert_eq!(node(cx, &format!("tab-{NEEDS}")).selected(), Some(true));
    assert_eq!(node(cx, &format!("tab-{RUNNING}")).selected(), Some(false));
}

/// U40a. The tab shown in the split pane keeps its tab role, selection
/// and chord, and is named as Chromium names the TS select button: the
/// split indicator's `aria-label`, then the label. Its close button and
/// the pane's header name it by its label.
#[test]
fn the_split_pane_s_tab_is_named_by_its_indicator_then_its_label() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    let label = "Fix flaky e2e: session tabs";
    control(&node(cx, &format!("tab-{NEEDS}")), Role::Tab, label);
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(NEEDS, cx)));
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).split_session_id()).as_deref(),
        Some(NEEDS)
    );
    let n = node(cx, &format!("tab-{NEEDS}"));
    control(&n, Role::Tab, &format!("In split view {label}"));
    assert_eq!(
        n.selected(),
        Some(false),
        "the primary pane's tab is selected"
    );
    assert_eq!(n.keyboard_shortcut(), Some("⌘⇧3"));
    assert_eq!(n.description(), Some("needs_input"));
    assert!(cx.debug_bounds("tab-split-indicator-2").is_some());
    let close = node(cx, &format!("tab-close-{NEEDS}"));
    control(&close, Role::Button, &format!("Close tab {label}"));
    // The other tabs keep their labels.
    control(
        &node(cx, &format!("tab-{RUNNING}")),
        Role::Tab,
        "Port the app shell to GPUI",
    );
    // Closing the split view names it by its label again.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.toggle_split(cx)));
    settle(cx);
    control(&node(cx, &format!("tab-{NEEDS}")), Role::Tab, label);
}

#[test]
fn close_buttons_name_their_tab_and_the_active_one_carries_close_s_chord() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    for (id, label) in [
        (RUNNING, "Port the app shell to GPUI"),
        (NEEDS, "Fix flaky e2e: session tabs"),
        (LEAK, "Investigate the SSE memory leak"),
    ] {
        let close = node(cx, &format!("tab-close-{id}"));
        control(&close, Role::Button, &format!("Close tab {label}"));
        // ⌘W closes the active tab only.
        let want = (id == RUNNING).then_some("⌘W");
        assert_eq!(close.keyboard_shortcut(), want, "{label}");
        let pin = node(cx, &format!("tab-pin-{id}"));
        control(&pin, Role::Button, "Pin tab");
        assert_eq!(pin.toggled(), Some(Toggled::False));
    }
    // The compact pinned tab has neither; the separator is pointer-only.
    assert!(!drawn(cx, &format!("tab-close-{PINNED}")));
    assert!(!drawn(cx, &format!("tab-pin-{PINNED}")));
    let resize = node(cx, &format!("tab-resize-{RUNNING}"));
    assert_eq!(resize.role(), Some(Role::Splitter));
    assert_eq!(resize.name(), Some("Resize tab labels"));
    assert!(!resize.focusable());

    // Pinning flips the pin's state and name.
    click(cx, "tab-pin-1");
    let pin = node(cx, &format!("tab-pin-{RUNNING}"));
    assert_eq!(pin.name(), Some("Unpin tab"));
    assert_eq!(pin.toggled(), Some(Toggled::True));

    // Another tab active: the chord moves with it.
    click(cx, "tab-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    let close = |cx: &mut VisualTestContext, id: &str| {
        node(cx, &format!("tab-close-{id}"))
            .keyboard_shortcut()
            .map(str::to_owned)
    };
    assert_eq!(close(cx, NEEDS).as_deref(), Some("⌘W"));
    assert_eq!(close(cx, LEAK), None);
}

#[test]
fn the_rails_name_their_controls() {
    let mut app = app();
    let (_shell, mut cx) = open(&mut app, 1440., false);
    let cx = &mut cx;
    // Workspace buttons: named by the workspace, `workspace.go<n>`'s chord,
    // the tile's title as the description.
    for (i, (id, name, root)) in [
        (W1, "claudius", "/Users/demo/src/claudius"),
        (W2, "rust-port", "/Users/demo/src/claudius-rust"),
        (W3, "docs-site", "/Users/demo/src/docs-site"),
    ]
    .into_iter()
    .enumerate()
    {
        let n = node(cx, &format!("ws-tile-{id}"));
        control(&n, Role::Button, name);
        assert_eq!(n.keyboard_shortcut(), Some(format!("⌘⌥{}", i + 1).as_str()));
        let active = if i == 0 { " (active)" } else { "" };
        assert_eq!(
            n.description(),
            Some(
                format!(
                    "{name}{active}\n{root}\nShortcut: ⌘⌥{}\nDrag to reorder",
                    i + 1
                )
                .as_str()
            )
        );
    }
    control(&node(cx, "new-workspace"), Role::Button, "New workspace");
    // The system tiles are links, named by their title.
    for name in ["Community", "Plugins", "Settings", "Account"] {
        let n = node(cx, &format!("sys-{name}"));
        control(&n, Role::Link, name);
        assert_eq!(n.keyboard_shortcut(), None);
    }
    // Last, the version label: a button (WorkspaceSwitcher.tsx:618) named
    // by its two lines, its `title` the description.
    let version = claudius_app::VERSION_DISPLAY;
    let n = node(cx, "claudius-version");
    control(&n, Role::Button, &format!("claudius {version}"));
    assert_eq!(
        n.description(),
        Some(format!("Claudius {version} · What's new").as_str())
    );
    // The side nav's links: the tooltip's label, its chord apart.
    for (action, name, key) in [
        ("nav.chat", "Chat", "⌘⌥C"),
        ("nav.git", "Git", "⌘⌥G"),
        ("nav.sessions", "Sessions", "⌘⌥S"),
        ("nav.permissions", "Permissions", "⌘⌥P"),
        ("nav.workspace", "Workspace", "⌘⌥W"),
    ] {
        let n = node(cx, &format!("nav-{action}"));
        control(&n, Role::Link, name);
        assert_eq!(n.keyboard_shortcut(), Some(key), "{name}");
    }
    // The title bar's own buttons, after the page in Tab order.
    for (id, name, key) in [
        ("history-back", "Back", Some("⌘[")),
        ("history-forward", "Forward", Some("⌘]")),
        ("appearance", "Dark (click to switch)", Some("⌘⌥⇧L")),
    ] {
        let n = node(cx, id);
        control(&n, Role::Button, name);
        assert_eq!(n.keyboard_shortcut(), key, "{name}");
    }
    // No hamburger in a wide window.
    assert!(!drawn(cx, "sidenav-workspaces-toggle"));
}

#[test]
fn the_narrow_window_s_drawer_names_its_toggle_and_backdrop() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 900., false);
    let cx = &mut cx;
    let toggle = node(cx, "sidenav-workspaces-toggle");
    control(&toggle, Role::Button, "Show workspaces");
    assert_eq!(toggle.expanded(), Some(false));
    assert!(!drawn(cx, "workspace-drawer-backdrop"));
    // From the keyboard: the hamburger is the first control (the drawer's
    // rail isn't drawn while it is closed).
    cx.update(|window, cx| window.blur(cx));
    keys(cx, "tab");
    assert_eq!(region(&shell, cx), "side-nav");
    press(cx, "enter");
    assert!(cx.read(|cx| shell.read(cx).drawer_open()));
    assert_eq!(node(cx, "sidenav-workspaces-toggle").expanded(), Some(true));
    control(
        &node(cx, "workspace-drawer-backdrop"),
        Role::Button,
        "Close workspace switcher",
    );
    // The drawer's rail is the same landmark.
    let rail = node(cx, "workspace-rail");
    assert_eq!(rail.role(), Some(Role::Navigation));
    control(
        &node(cx, &format!("ws-tile-{W2}")),
        Role::Button,
        "rust-port",
    );
    // Its controls come before the side nav's in Tab order, as the
    // drawer's DOM does: Shift-Tab from the hamburger (still focused)
    // reaches the drawer's last tile.
    assert_eq!(region(&shell, cx), "side-nav");
    // Back through the drawer's rail: its 3 workspaces, "New workspace", the
    // 4 system tiles and the version label, then the backdrop, whose Enter
    // closes it.
    let mut rail = 0;
    for _ in 0..20 {
        keys(cx, "shift-tab");
        if region(&shell, cx) != "workspace-rail" {
            break;
        }
        rail += 1;
    }
    assert_eq!(rail, 9);
    assert_eq!(region(&shell, cx), "other");
    press(cx, "enter");
    assert!(!cx.read(|cx| shell.read(cx).drawer_open()));
}

// ---- the keyboard -------------------------------------------------------------

/// Gives the composer's box the focus.
fn focus_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
}

/// Tab until the focus leaves `from`, at most `max` times.
fn tab_from(shell: &Entity<Shell>, cx: &mut VisualTestContext, from: &str, max: usize) {
    for _ in 0..max {
        if region(shell, cx) != from {
            return;
        }
        keys(cx, "tab");
    }
    assert_ne!(region(shell, cx), from, "Tab never left {from}");
}

/// Tab until the focus is in `want`, at most `max` times.
fn tab_to(shell: &Entity<Shell>, cx: &mut VisualTestContext, want: &str, max: usize) {
    for _ in 0..max {
        if region(shell, cx) == want {
            return;
        }
        keys(cx, "tab");
    }
    assert_eq!(region(shell, cx), want, "Tab never reached {want}");
}

/// Whether the composer's box has the focus.
fn in_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).focus_handle(cx).is_focused(window)
    })
}

/// The composer's focusable controls by id, the box aside (gpui-component's
/// input isn't in the probe's tree: U22h5).
fn composer_stops(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        let mut ids: Vec<String> = probe::all(window)
            .into_iter()
            .filter(|s| s.focusable())
            .filter_map(|s| s.path.last().cloned())
            .filter(|id| id.starts_with("composer-"))
            .collect();
        ids.sort();
        ids.dedup();
        ids
    })
}

#[test]
fn tab_walks_rail_then_side_nav_then_tabs_then_page_then_composer() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1800., true);
    let cx = &mut cx;
    assert_eq!(region(&shell, cx), "composer", "the box takes the focus");
    // The bubbles transcript's tab: its peer header and reminder pills are
    // controls (U22e).
    click(cx, "tab-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    focus_box(&shell, cx);
    assert_eq!(region(&shell, cx), "composer");
    // One lap, from the composer back to it.
    let mut lap = Vec::new();
    for _ in 0..120 {
        keys(cx, "tab");
        let r = region(&shell, cx);
        lap.push(r);
        if in_box(&shell, cx) {
            break;
        }
    }
    assert_eq!(lap.last(), Some(&"composer"), "Tab came back: {lap:?}");
    // Rotate the lap to start at the workspace rail.
    let start = lap.iter().position(|r| *r == "workspace-rail").unwrap();
    lap.rotate_left(start);
    let mut runs: Vec<(&str, usize)> = Vec::new();
    for r in &lap {
        match runs.last_mut() {
            Some((last, n)) if last == r => *n += 1,
            _ => runs.push((r, 1)),
        }
    }
    let order: Vec<&str> = runs.iter().map(|(r, _)| *r).collect();
    assert_eq!(
        order,
        [
            "workspace-rail",
            "side-nav",
            "tabs",
            "page",
            "composer",
            "other"
        ],
        "{runs:?}"
    );
    // Each block holds exactly its drawn keyboard controls.
    let stops = |cx: &mut VisualTestContext, landmark: &str| {
        cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.focusable() && s.path.iter().any(|p| p == landmark))
                .count()
        })
    };
    let count = |r: &str| runs.iter().find(|(x, _)| *x == r).unwrap().1;
    // 3 workspaces, "New workspace", 4 system tiles, the version label.
    assert_eq!(count("workspace-rail"), 9);
    assert_eq!(count("workspace-rail"), stops(cx, "workspace-rail"));
    assert_eq!(count("side-nav"), 14, "the built-in tiles");
    assert_eq!(count("side-nav"), stops(cx, "nav-rail"));
    // The compact pinned tab, five tabs with their pin and close, "+",
    // the split toggle and "Close all".
    control(
        &node(cx, "tabs-split-toggle"),
        Role::Button,
        "Split view \u{2014} two chats side by side",
    );
    assert_eq!(count("tabs"), 1 + 5 * 3 + 3);
    assert_eq!(count("tabs"), stops(cx, "session-tabs"));
    // The peer header and the two reminders, and since U22e1 each
    // prompt's footer buttons (Copy, Rewind here: tab stops also while
    // hidden, as the web's `opacity-0` buttons are) and the working
    // row's tip: its "x", and its command when the tip the app rolled
    // names one (13 or 14), plus since U22l the 11 focusable controls
    // in the right-rail panels (section toggles, plan usage, etc.),
    // plus since U26 RecapBanner's title and rename buttons (+2),
    // plus since U21p5 the peer message's open-sender link (+1),
    // plus since U28b the status line's cost chip (+1),
    // so 28 or 29.
    assert!(matches!(count("page"), 28 | 29), "{runs:?}");
    // The resize handle over the frame (U21c2l: `tabIndex={0}`,
    // PromptInput.tsx:2028), the paperclip, the box, and Stop: this tab's
    // turn is running (U22g).
    assert_eq!(count("composer"), 4, "{:?}", composer_stops(cx));
    assert_eq!(
        composer_stops(cx),
        [
            "composer-attach",
            "composer-interrupt",
            "composer-resize-handle"
        ]
    );
    // Back, forward, appearance.
    assert_eq!(count("other"), 3);
}

#[test]
fn enter_and_space_on_the_focused_controls_click_them() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., true);
    let cx = &mut cx;
    // Into the tabs: the compact pinned tab first; Enter selects it.
    tab_to(&shell, cx, "tabs", 40);
    press(cx, "enter");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(PINNED));
    // On round to the side nav (Shift-Tab is the chat's permission mode):
    // its first link is Chat, the next Git; Space opens Git.
    tab_to(&shell, cx, "side-nav", 80);
    keys(cx, "tab");
    press(cx, "space");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    // A workspace button: Enter switches to it.
    tab_to(&shell, cx, "workspace-rail", 80);
    keys(cx, "tab");
    press(cx, "enter");
    let active = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .map(|w| w.id.clone())
    });
    assert_eq!(active.as_deref(), Some(W2));
}

// U39 keeps all six tabs in the scroll strip. Use a viewport narrow
// enough to leave at least two outside the visible portion.
const OVERFLOW_WIDTH: f32 = 480.;

#[test]
fn escape_closes_the_hidden_tabs_menu() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, OVERFLOW_WIDTH, false);
    let cx = &mut cx;
    let open = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).overflow_open());
    let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!hidden.is_empty());
    let chevron = node(cx, "tabs-overflow");
    let n = hidden.len();
    control(&chevron, Role::Button, &format!("{n} tabs out of view"));
    assert_eq!(chevron.expanded(), Some(false));

    // A click opens it (the press leaves the focus to the shell); Escape
    // closes it.
    click(cx, "tabs-overflow");
    assert!(open(cx));
    assert_eq!(node(cx, "tabs-overflow").expanded(), Some(true));
    let menu = node(cx, "tabs-overflow-menu");
    assert_eq!(menu.role(), Some(Role::Group));
    assert_eq!(
        menu.name(),
        Some(format!("Tabs out of view ({n})").as_str())
    );
    let first = hidden[0].clone();
    let row = node(cx, &format!("overflow-{first}"));
    assert_eq!(row.role(), Some(Role::Button));
    assert!(row.focusable() && row.clickable());
    assert!(
        node(cx, &format!("overflow-close-{first}"))
            .name()
            .is_some_and(|s| s.starts_with("Close tab "))
    );
    assert_eq!(region(&shell, cx), "other", "the shell keeps the focus");
    keys(cx, "escape");
    assert!(!open(cx));
    assert!(!drawn(cx, "tabs-overflow-menu"));
    assert_eq!(region(&shell, cx), "other");

    // From the keyboard: the chevron is the strip's last control but one
    // ("Close all tabs" follows it). Enter on it opens the menu and moves
    // into it; Escape closes it and gives the focus back to the chevron.
    tab_to(&shell, cx, "tabs", 60);
    tab_from(&shell, cx, "tabs", 40);
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    assert_eq!(region(&shell, cx), "tabs");
    assert!(!open(cx));
    press(cx, "enter");
    assert!(open(cx));
    assert_eq!(region(&shell, cx), "hidden-tabs");
    keys(cx, "escape");
    assert!(!open(cx));
    assert_eq!(region(&shell, cx), "tabs");
    // The chevron again: Enter reopens, Enter on the first row selects it.
    press(cx, "enter");
    assert!(open(cx));
    press(cx, "enter");
    assert!(!open(cx));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(first.as_str()));
}

#[test]
fn a_press_on_a_control_focuses_the_shell_not_the_control() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, OVERFLOW_WIDTH, true);
    let cx = &mut cx;
    assert_eq!(region(&shell, cx), "composer");
    // As every press in the window did before the controls took the focus:
    // the shell's own, not the control's (Tab alone moves into them).
    click(cx, "tabs-overflow");
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    assert_eq!(region(&shell, cx), "other");
    keys(cx, "escape");
    assert!(!cx.read(|cx| shell.read(cx).overflow_open()));
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
    });
    // "Close all tabs"' confirm gives the focus back to the shell.
    focus_box(&shell, cx);
    click(cx, "tabs-close-all");
    keys(cx, "escape");
    assert_eq!(region(&shell, cx), "other");
}

#[test]
fn cmd_alt_t_asks_for_the_rename_editor_on_the_chat() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440., true);
    let cx = &mut cx;
    assert_eq!(nonce(&shell, cx), 0);
    // From the composer: U26's RecapBanner opens its inline rename input
    // inside the page region and focuses it.
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 1);
    assert_eq!(region(&shell, cx), "page");
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 2);
    // Not another chord.
    keys(cx, "cmd-alt-y");
    assert_eq!(nonce(&shell, cx), 2);

    // Rebound, the new chord; off, nothing.
    let mut o = Overrides::default();
    o.set("session.focusTitle", Some(chord(true, true, false, "KeyY")));
    cx.update(|_, cx| shortcuts::apply(o.clone(), cx));
    settle(cx);
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 2);
    keys(cx, "cmd-alt-y");
    assert_eq!(nonce(&shell, cx), 3);
    o.set("session.focusTitle", None);
    cx.update(|_, cx| shortcuts::apply(o, cx));
    settle(cx);
    keys(cx, "cmd-alt-y");
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 3);
    cx.update(|_, cx| shortcuts::apply(Overrides::default(), cx));
    settle(cx);

    // Off the chat page (ChatSurface isn't mounted): nothing.
    keys(cx, "cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 3);
    // Back on the chat: again.
    keys(cx, "cmd-alt-c");
    keys(cx, "cmd-alt-t");
    assert_eq!(nonce(&shell, cx), 4);
    // The key stops there when it asked (the TS's `preventDefault`), and
    // goes on when it didn't.
    let handled = |cx: &mut VisualTestContext, key: &'static str| {
        let k = Keystroke::parse(key).unwrap();
        let handled = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
        settle(cx);
        handled
    };
    assert!(handled(cx, "cmd-alt-t"));
    assert_eq!(nonce(&shell, cx), 5);
    assert!(!handled(cx, "cmd-alt-f19"));
    assert_eq!(nonce(&shell, cx), 5);
}

#[test]
fn unread_counts_are_read_with_the_tab_and_the_workspace() {
    let mut app = app();
    // Wide enough for every tab with its badge.
    let (shell, mut cx) = open(&mut app, 1800., false);
    let cx = &mut cx;
    let idle = |id: &str, ws: &str, session: &str, at: f64| {
        row(
            id,
            ws,
            Some(session),
            "session_idle",
            "Claude finished a turn",
            None,
            at,
        )
    };
    let data: Arc<dyn NotificationsData> = Arc::new(FixtureNotificationsData::new(vec![
        idle("n1", W1, LEAK, 1.),
        idle("n2", W1, NO_ROW, 2.),
        idle("n3", W1, NO_ROW, 3.),
        idle("n4", W2, "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f", 4.),
    ]));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(data, cx)));
    settle(cx);
    // The badge's `aria-label` after the status (SessionTabs.tsx:835).
    let description = |cx: &mut VisualTestContext, id: &str| {
        node(cx, &format!("tab-{id}"))
            .description()
            .map(str::to_owned)
    };
    assert_eq!(
        description(cx, LEAK).as_deref(),
        Some("background, 1 unread notification")
    );
    assert_eq!(
        description(cx, NO_ROW).as_deref(),
        Some("background, 2 unread notifications")
    );
    assert_eq!(description(cx, NEEDS).as_deref(), Some("needs_input"));
    // The tile's badge, always plural (WorkspaceSwitcher.tsx:458), then its
    // title.
    let tile = node(cx, &format!("ws-tile-{W2}"));
    assert_eq!(
        tile.description(),
        Some(
            "1 unread notifications\nrust-port\n/Users/demo/src/claudius-rust\nShortcut: \u{2318}\u{2325}2\nDrag to reorder"
        )
    );
    let tile = node(cx, &format!("ws-tile-{W1}"));
    assert!(
        tile.description()
            .is_some_and(|d| d.starts_with("3 unread notifications\nclaudius (active)\n"))
    );
}

// ---- unread in the hidden tabs' menu, and the active tab's re-click (U15a3) ----

/// The fixture's tabs in the strip's order (a selector's index).
const ORDER: [&str; 6] = [PINNED, RUNNING, NEEDS, UNTITLED, LEAK, NO_ROW];

fn index(id: &str) -> usize {
    ORDER
        .iter()
        .position(|t| *t == id)
        .unwrap_or_else(|| panic!("{id} isn't a fixture tab"))
}

fn sel(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn idle(id: &str, session: &str, at: f64) -> claudius_notifications::types::NotificationRow {
    row(
        id,
        W1,
        Some(session),
        "session_idle",
        "Claude finished a turn",
        None,
        at,
    )
}

/// The `read-by-session` requests so far, as (workspace, session).
fn session_reads(data: &FixtureNotificationsData) -> Vec<(String, String)> {
    data.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::MarkSession { workspace, session } => Some((workspace, session)),
            _ => None,
        })
        .collect()
}

fn start_notifications(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    rows: Vec<claudius_notifications::types::NotificationRow>,
) -> FixtureNotificationsData {
    let fixture = FixtureNotificationsData::new(rows);
    let data: Arc<dyn NotificationsData> = Arc::new(fixture.clone());
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(data, cx)));
    settle(cx);
    fixture
}

#[test]
fn a_hidden_tab_s_menu_row_carries_its_unread_badge() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, OVERFLOW_WIDTH, false);
    let cx = &mut cx;
    let hidden = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    let before = hidden(cx);
    assert!(before.len() >= 2, "two hidden tabs: {before:?}");
    let (a, b) = (before[0].clone(), before[1].clone());
    let (ia, ib) = (index(&a), index(&b));
    let badge = |i: usize| sel(format!("overflow-unread-{i}"));

    // No notifications yet: the rows as U22d left them, with no badge.
    click(cx, "tabs-overflow");
    let plain = node(cx, &format!("overflow-{a}"));
    assert_eq!(plain.role(), Some(Role::Button));
    assert_eq!(plain.description(), None);
    assert!(cx.debug_bounds(badge(ia)).is_none());
    assert!(cx.debug_bounds(badge(ib)).is_none());

    // Two unread rows for the first hidden tab: its badge appears, in the
    // open menu.
    let fixture = start_notifications(&shell, cx, vec![idle("n1", &a, 1.), idle("n2", &a, 2.)]);
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    assert_eq!(hidden(cx), before, "the same tabs are hidden");
    let with = node(cx, &format!("overflow-{a}"));
    // The badge's `aria-label` (SessionTabs.tsx:969); the name, the role
    // and the chord are the row's own, as before.
    assert_eq!(with.description(), Some("2 unread notifications"));
    assert_eq!(with.name(), plain.name());
    assert_eq!(with.role(), Some(Role::Button));
    assert_eq!(with.keyboard_shortcut(), plain.keyboard_shortcut());
    assert!(with.focusable() && with.clickable());
    // Drawn in the row, between the label and the number (:964-982), which
    // the pin and the close follow.
    let pill = cx.debug_bounds(badge(ia)).expect("the first row's badge");
    let row_box = cx.debug_bounds(sel(format!("overflow-{ia}"))).unwrap();
    // The row's dot pulses for exactly `running` and `needs_input`
    // (StatusDot, SessionTabs.tsx:1104-1109); a pulsing dot's selector ends
    // in `-pulse`, and the other one isn't drawn.
    let status = cx.read(|cx| {
        let s = shell.read(cx);
        let views = s.state().tab_views(s.bound_state(W1), current_year());
        views.iter().find(|t| t.id == a).unwrap().status
    });
    let pulses = match status {
        TabStatus::Running | TabStatus::NeedsInput => true,
        TabStatus::Idle | TabStatus::Starting | TabStatus::Error | TabStatus::Background => false,
    };
    let (shown, absent) = if pulses {
        (
            format!("overflow-dot-{ia}-pulse"),
            format!("overflow-dot-{ia}"),
        )
    } else {
        (
            format!("overflow-dot-{ia}"),
            format!("overflow-dot-{ia}-pulse"),
        )
    };
    assert!(cx.debug_bounds(sel(absent)).is_none(), "{status:?}");
    let dot = cx
        .debug_bounds(sel(shown))
        .unwrap_or_else(|| panic!("the row's {status:?} dot"));
    let number = cx
        .debug_bounds(sel(format!("overflow-number-{ia}")))
        .unwrap();
    let pin = cx.debug_bounds(sel(format!("overflow-pin-{ia}"))).unwrap();
    assert!(row_box.top() <= pill.top() && pill.bottom() <= row_box.bottom());
    assert!(dot.right() < pill.left(), "after the dot and the label");
    assert!(pill.right() <= number.left(), "before the number");
    assert!(number.right() <= pin.left());
    assert!(pill.size.width > px(0.) && pill.size.height > px(0.));
    // The other row has none.
    assert!(cx.debug_bounds(badge(ib)).is_none());
    assert_eq!(node(cx, &format!("overflow-{b}")).description(), None);
    // No tooltip element and no node of its own: the row says it.
    assert!(!drawn(cx, &format!("overflow-unread-{a}")));

    // A row arrives for the other hidden tab: one, singular.
    fixture.push(idle("n3", &b, 3.));
    settle(cx);
    assert!(cx.debug_bounds(badge(ib)).is_some());
    assert_eq!(
        node(cx, &format!("overflow-{b}")).description(),
        Some("1 unread notification")
    );
    assert_eq!(
        node(cx, &format!("overflow-{a}")).description(),
        Some("2 unread notifications")
    );
    assert_eq!(session_reads(&fixture), [], "nothing read so far");

    // The row's click selects its tab (:955-958), which reads it: the
    // badge clears there, and stays on the other one.
    click(cx, sel(format!("overflow-{ia}")));
    assert!(!cx.read(|cx| shell.read(cx).overflow_open()));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(a.as_str()));
    settle(cx);
    assert_eq!(session_reads(&fixture), [(W1.to_owned(), a.clone())]);
    assert!(
        fixture
            .rows()
            .iter()
            .all(|r| r.unread() == (r.session_id.as_deref() == Some(b.as_str())))
    );
    let tab = node(cx, &format!("tab-{a}"));
    assert_eq!(tab.selected(), Some(true));
    assert!(
        !tab.description().unwrap_or_default().contains("unread"),
        "{:?}",
        tab.description()
    );
    // The menu again: the other tab's badge is still there, if it is still
    // hidden; the read one's is gone wherever it is.
    let after = hidden(cx);
    assert!(!after.contains(&a), "the active tab is never hidden");
    if after.contains(&b) {
        click(cx, "tabs-overflow");
        assert!(cx.debug_bounds(badge(ib)).is_some());
        assert!(cx.debug_bounds(badge(ia)).is_none());
    } else {
        assert!(
            node(cx, &format!("tab-{b}"))
                .description()
                .is_some_and(|d| d.ends_with(", 1 unread notification"))
        );
    }
}

#[test]
fn a_click_on_the_active_tab_marks_it_read() {
    let mut app = app();
    // Wide enough for every tab with its badge.
    let (shell, mut cx) = open(&mut app, 1800., false);
    let cx = &mut cx;
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    // Unread rows for the tab on screen and for another one, there before
    // the center's first counts (so the mount's read found nothing).
    let fixture = start_notifications(
        &shell,
        cx,
        vec![
            idle("n1", RUNNING, 1.),
            idle("n2", RUNNING, 2.),
            idle("n3", LEAK, 3.),
        ],
    );
    let description = |cx: &mut VisualTestContext, id: &str| {
        node(cx, &format!("tab-{id}"))
            .description()
            .map(str::to_owned)
    };
    let unread_of = |fixture: &FixtureNotificationsData, id: &str| {
        fixture
            .rows()
            .iter()
            .filter(|r| r.session_id.as_deref() == Some(id) && r.unread())
            .count()
    };
    assert_eq!(
        description(cx, RUNNING).as_deref(),
        Some("running, 2 unread notifications")
    );
    assert!(
        cx.debug_bounds(sel(format!("tab-unread-{}", index(RUNNING))))
            .is_some()
    );
    assert_eq!(session_reads(&fixture), [], "the badge stays until a click");

    // The click on the tab already on screen (`onSelect` runs for it too,
    // SessionTabs.tsx:776): `read-by-session` for it, in its workspace.
    click(cx, sel(format!("tab-{}", index(RUNNING))));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    assert_eq!(
        session_reads(&fixture),
        [(W1.to_owned(), RUNNING.to_owned())]
    );
    assert_eq!(unread_of(&fixture, RUNNING), 0);
    assert_eq!(unread_of(&fixture, LEAK), 1, "only the clicked tab");
    assert_eq!(description(cx, RUNNING).as_deref(), Some("running"));
    assert!(
        cx.debug_bounds(sel(format!("tab-unread-{}", index(RUNNING))))
            .is_none()
    );
    assert_eq!(
        description(cx, LEAK).as_deref(),
        Some("background, 1 unread notification")
    );
    // Again, with nothing left to clear: the cheap exit, no request.
    click(cx, sel(format!("tab-{}", index(RUNNING))));
    assert_eq!(session_reads(&fixture).len(), 1);

    // A click on another tab still switches, and reads that one once.
    click(cx, sel(format!("tab-{}", index(LEAK))));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(LEAK));
    assert_eq!(
        session_reads(&fixture),
        [
            (W1.to_owned(), RUNNING.to_owned()),
            (W1.to_owned(), LEAK.to_owned())
        ]
    );
    assert_eq!(unread_of(&fixture, LEAK), 0);
    // Bound now, its dot reads its transcript (T07b2f: the recorded hooks
    // session, mid-turn), no longer its row's (none: "background").
    assert_eq!(description(cx, LEAK).as_deref(), Some("running"));
    assert_eq!(node(cx, &format!("tab-{LEAK}")).selected(), Some(true));
    assert_eq!(node(cx, &format!("tab-{RUNNING}")).selected(), Some(false));
}

#[test]
fn overflow_number_hint_hides_when_select_by_number_is_unbound() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, OVERFLOW_WIDTH, false);
    let cx = &mut cx;
    let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!hidden.is_empty(), "narrow window has hidden tabs");
    let id = hidden[0].clone();
    let i = index(&id);
    let number = sel(format!("overflow-number-{i}"));

    click(cx, "tabs-overflow");
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    // Default binding: the row shows its number hint and announces the chord.
    assert!(cx.debug_bounds(number).is_some());
    assert!(
        node(cx, &format!("overflow-{id}"))
            .keyboard_shortcut()
            .is_some()
    );

    // Unbinding `tab.selectByNumber` hides the row's number hint (SessionTabs.tsx:975).
    let mut o = Overrides::default();
    o.set("tab.selectByNumber", None);
    cx.update(|_, cx| shortcuts::apply(o, cx));
    settle(cx);
    assert!(cx.debug_bounds(number).is_none());
    assert_eq!(
        node(cx, &format!("overflow-{id}")).keyboard_shortcut(),
        None
    );

    // Restoring the binding shows the number hint again.
    cx.update(|_, cx| shortcuts::apply(Overrides::default(), cx));
    settle(cx);
    assert!(cx.debug_bounds(number).is_some());
    assert!(
        node(cx, &format!("overflow-{id}"))
            .keyboard_shortcut()
            .is_some()
    );
}

#[test]
fn empty_chat_new_session_button_is_pressable_and_keyboard_activatable() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1200., false);
    let cx = &mut cx;

    // Close every open tab so the empty chat screen renders `+ New session`.
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            let ids: Vec<String> = s
                .state()
                .active_workspace()
                .and_then(|w| s.state().strip(&w.id))
                .map(|st| st.tabs().to_vec())
                .unwrap_or_default();
            for id in ids {
                s.update_state(cx, |st| st.close_tab(&id));
            }
        });
    });
    settle(cx);
    assert!(active_tab(&shell, cx).is_none());

    let btn = node(cx, "chat-new-session");
    control(&btn, Role::Button, "+ New session");

    // Tab until focus lands in the page landmark on `+ New session`, then
    // press Enter to open a new session tab.
    let mut reached = false;
    for _ in 0..60 {
        keys(cx, "tab");
        if region(&shell, cx) == "page" {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches + New session inside page");
    press(cx, "enter");
    assert!(
        active_tab(&shell, cx).is_some(),
        "Enter on + New session opens a new tab"
    );
}
