//! The page's accessibility (U22j, U21k2) through claudius-a11y's probe and
//! the keyboard: the header's link and Clear, Browse…, Delete, the mode and
//! click radios (`role="radio"` + `aria-checked`, page.tsx:1022-1025,
//! :1058-1061), the checkboxes (named by their `<label>`), Save and its
//! `disabled`; Tab reaches them in the TS DOM order and Enter or Space
//! presses the focused one. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_status::modes::{MODE_META, PERMISSION_MODE_ORDER};
use claudius_workspace_page::fixture::{DEMO_ID, FixtureWorkspacePageData};
use claudius_workspace_page::page::{
    Field, MODE_UNSET_DESCRIPTION, MODE_UNSET_LABEL, default_kinds, kind_label, opt_in_kinds,
};
use claudius_workspace_page::{PageEvent, RouteInfo, WorkspacePageData, WorkspaceScreen};
use claudius_workspaces_ui::form::IconKind;
use gpui::{
    AppContext as _, Context, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    view: Entity<WorkspaceScreen>,
    data: FixtureWorkspacePageData,
    events: Arc<Mutex<Vec<PageEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    cx
}

fn open(app: &mut TestAppContext) -> Ui {
    probe::enable();
    let data = FixtureWorkspacePageData::demo();
    let d: Arc<dyn WorkspacePageData> = Arc::new(data.clone());
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| WorkspaceScreen::new(d, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(2600.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &PageEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    let mut ui = Ui {
        view,
        data,
        events,
        cx,
    };
    let ws = ui.data.workspace(DEMO_ID);
    let view = ui.view.clone();
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.sync(
                Some(RouteInfo {
                    workspace: ws,
                    ..Default::default()
                }),
                Some(DEMO_ID),
                ThemeName::Dark,
                cx,
            )
        });
    });
    ui.settle();
    ui
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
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

    fn click(&mut self, s: &str) {
        let at = self
            .cx
            .debug_bounds(sel(s))
            .unwrap_or_else(|| panic!("{s} isn't on screen"))
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// `n` presses of Tab. The headless window starts with no focus, and
    /// gpui-base binds Tab in its `Root` context, which a keystroke only
    /// reaches from a focus inside it: so the first Tab of a window with
    /// no focus is `Window::focus_next`, what that binding runs.
    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            let focused = self.cx.update(|window, cx| window.focused(cx).is_some());
            if focused {
                self.cx.simulate_keystrokes("tab");
            } else {
                self.cx.update(|window, cx| window.focus_next(cx));
            }
            self.settle();
        }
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

    fn found(&mut self, id: &str) -> bool {
        self.cx
            .update(|window, _| probe::find(window, id))
            .is_some()
    }

    fn with<T>(
        &mut self,
        f: impl FnOnce(&mut WorkspaceScreen, &mut Window, &mut Context<WorkspaceScreen>) -> T,
    ) -> T {
        let view = self.view.clone();
        let out = self
            .cx
            .update(|window, cx| view.update(cx, |v, cx| f(v, window, cx)));
        self.settle();
        out
    }

    fn read<T>(&mut self, f: impl FnOnce(&WorkspaceScreen) -> T) -> T {
        let view = self.view.clone();
        self.cx.read(|cx| f(view.read(cx)))
    }

    fn type_into(&mut self, field: Field, text: &str) {
        let t = text.to_owned();
        self.with(move |v, window, cx| v.type_into(field, &t, window, cx));
    }

    fn events(&self) -> Vec<PageEvent> {
        self.events.lock().unwrap().clone()
    }

    fn toggled(&mut self, id: &str) -> Option<Toggled> {
        self.find(id).toggled()
    }
}

/// The mode radios' ids with the name each has: its label, then its
/// description (the `<button>`'s whole text).
fn mode_radios() -> Vec<(String, String)> {
    let mut all = vec![(
        "ws-page-mode-unset".to_owned(),
        format!("{MODE_UNSET_LABEL} {MODE_UNSET_DESCRIPTION}"),
    )];
    for m in MODE_META.iter() {
        all.push((
            format!("ws-page-mode-{}", m.mode),
            format!("{} {}", m.label, m.description),
        ));
    }
    all
}

#[test]
fn the_header_and_identity_controls_have_their_roles_and_names() {
    let mut app = app();
    let mut ui = open(&mut app);
    // page.tsx:388: `<Link href="/">… Chat</Link>`.
    let chat = ui.find("ws-page-chat");
    assert_eq!((chat.role(), chat.name()), (Some(Role::Link), Some("Chat")));
    assert!(chat.focusable() && chat.clickable());
    // :409-412: only with a query; `aria-label="Clear search"`.
    assert!(!ui.found("ws-page-search-clear"));
    ui.type_into(Field::Search, "icon");
    let clear = ui.find("ws-page-search-clear");
    assert_eq!(
        (clear.role(), clear.name()),
        (Some(Role::Button), Some("Clear search"))
    );
    assert!(clear.focusable() && clear.clickable());
    ui.type_into(Field::Search, "");
    // :465-471: named by its text, the `title` its description.
    let browse = ui.find("ws-page-browse");
    assert_eq!(
        (browse.role(), browse.name(), browse.description()),
        (
            Some(Role::Button),
            Some("Browse\u{2026}"),
            Some("Browse for folder")
        )
    );
    assert!(browse.focusable() && browse.clickable());
    // :619-625.
    let delete = ui.find("ws-page-delete");
    assert_eq!(
        (delete.role(), delete.name(), delete.description()),
        (Some(Role::Button), Some("Delete workspace"), None)
    );
    assert!(delete.focusable() && delete.clickable());
}

#[test]
fn the_mode_radios_are_radios_that_say_which_is_checked() {
    let mut app = app();
    let mut ui = open(&mut app);
    // The demo workspace's mode.
    let mode = ui.read(|v| v.page().mode.clone());
    assert!(PERMISSION_MODE_ORDER.contains(&mode.as_str()), "{mode}");
    let radios = mode_radios();
    assert_eq!(radios.len(), 1 + PERMISSION_MODE_ORDER.len());
    for (id, name) in &radios {
        let r = ui.find(id);
        assert_eq!(r.role(), Some(Role::RadioButton), "{id}");
        assert_eq!(r.name(), Some(name.as_str()), "{id}");
        assert!(r.focusable() && r.clickable(), "{id}");
        let checked = *id == format!("ws-page-mode-{mode}");
        assert_eq!(r.toggled(), Some(Toggled::from(checked)), "{id}");
    }
    assert!(
        radios[0]
            .1
            .starts_with("Not set New chats start in Default")
    );
    // A press moves the checked state, and back.
    ui.click("ws-page-mode-unset");
    assert_eq!(ui.toggled("ws-page-mode-unset"), Some(Toggled::True));
    assert_eq!(
        ui.toggled(&format!("ws-page-mode-{mode}")),
        Some(Toggled::False)
    );
    ui.click("ws-page-mode-plan");
    assert_eq!(ui.toggled("ws-page-mode-plan"), Some(Toggled::True));
    assert_eq!(ui.toggled("ws-page-mode-unset"), Some(Toggled::False));
}

#[test]
fn the_click_radios_are_radios_that_say_which_is_checked() {
    let mut app = app();
    let mut ui = open(&mut app);
    // page.tsx:825-838.
    let jump = ui.find("ws-page-click-jump");
    assert_eq!(jump.role(), Some(Role::RadioButton));
    assert_eq!(
        jump.name(),
        Some("Jump to session Focus the tab and navigate to the originating session or run.")
    );
    let dismiss = ui.find("ws-page-click-dismiss");
    assert_eq!(dismiss.role(), Some(Role::RadioButton));
    assert_eq!(
        dismiss.name(),
        Some("Just notify Click only dismisses; you'll navigate manually from the inbox.")
    );
    let on = ui.read(|v| v.page().notify_on_click.clone());
    assert_eq!(
        (jump.toggled(), dismiss.toggled()),
        (
            Some(Toggled::from(on == "jump")),
            Some(Toggled::from(on == "dismiss"))
        )
    );
    let other = if on == "jump" { "dismiss" } else { "jump" };
    ui.click(&format!("ws-page-click-{other}"));
    assert_eq!(
        ui.toggled(&format!("ws-page-click-{other}")),
        Some(Toggled::True)
    );
    assert_eq!(
        ui.toggled(&format!("ws-page-click-{on}")),
        Some(Toggled::False)
    );
}

/// GF11: Windows and Linux.
#[test]
fn the_notifications_switch_says_when_this_os_shows_none() {
    let mut app = app();
    let mut ui = open(&mut app);
    let screen = ui.view.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.set_os_notifications(false, cx)));
    let notify = ui.find("ws-page-notify-enabled");
    assert_eq!(
        notify.name(),
        Some(
            "Enable notifications for this workspace This app can't show system notifications on Windows and Linux yet. They still arrive in the inbox."
        )
    );
}

#[test]
fn the_checkboxes_are_named_by_their_labels_and_say_whether_they_are_checked() {
    let mut app = app();
    let mut ui = open(&mut app);
    // page.tsx:716-730: the `<label>`'s whole text.
    let prefix = ui.find("ws-page-prefix-enabled");
    assert_eq!(prefix.role(), Some(Role::CheckBox));
    assert_eq!(
        prefix.name(),
        Some(
            "Enable for this workspace When the current branch matches the pattern, the empty commit textarea starts with the rendered prefix and the cursor is placed at the end."
        )
    );
    assert!(prefix.focusable() && prefix.clickable());
    let was = ui.read(|v| v.page().prefix_enabled);
    assert_eq!(prefix.toggled(), Some(Toggled::from(was)));
    ui.click("ws-page-prefix-enabled");
    assert_eq!(
        ui.toggled("ws-page-prefix-enabled"),
        Some(Toggled::from(!was))
    );
    // :804-820.
    let notify = ui.find("ws-page-notify-enabled");
    assert_eq!(notify.role(), Some(Role::CheckBox));
    assert_eq!(
        notify.name(),
        Some(
            "Enable notifications for this workspace Requires browser permission. The inbox writes rows even when this is off \u{2014} turning it off only suppresses OS notifications."
        )
    );
    let was = ui.read(|v| v.page().notify_enabled);
    assert_eq!(notify.toggled(), Some(Toggled::from(was)));
    ui.click("ws-page-notify-enabled");
    assert_eq!(
        ui.toggled("ws-page-notify-enabled"),
        Some(Toggled::from(!was))
    );
    // :827-844 (CC 2.1.353).
    let previews = ui.find("notify-show-previews");
    assert_eq!(previews.role(), Some(Role::CheckBox));
    assert_eq!(
        previews.name(),
        Some(
            "Show previews in notifications \u{201c}Long task finished\u{201d} notifications show the session name and the start of Claude's reply. Turn off to show only the session name \u{2014} in OS notifications and the inbox."
        )
    );
    assert!(previews.focusable() && previews.clickable());
    assert_eq!(previews.toggled(), Some(Toggled::True));
    ui.click("notify-show-previews");
    assert_eq!(ui.toggled("notify-show-previews"), Some(Toggled::False));
    // :975-1003: one per kind, named by its label.
    let kinds: Vec<&str> = default_kinds()
        .iter()
        .chain(opt_in_kinds())
        .copied()
        .collect();
    assert!(kinds.len() >= 2);
    for k in &kinds {
        let id = format!("ws-page-kind-{k}");
        let t = ui.find(&id);
        assert_eq!(t.role(), Some(Role::CheckBox), "{k}");
        assert_eq!(t.name(), Some(kind_label(k)), "{k}");
        assert!(t.focusable() && t.clickable(), "{k}");
        let was = ui.read(|v| v.page().kind_checked(k));
        assert_eq!(t.toggled(), Some(Toggled::from(was)), "{k}");
        ui.click(&id);
        assert_eq!(ui.toggled(&id), Some(Toggled::from(!was)), "{k}");
    }
}

#[test]
fn save_is_a_disabled_button_until_something_changes() {
    let mut app = app();
    let mut ui = open(&mut app);
    // page.tsx:905-912: `disabled={!dirty || saving}`.
    let save = ui.find("workspace-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled());
    assert!(!save.focusable() && !save.clickable());
    ui.type_into(Field::Name, "Renamed");
    let save = ui.find("workspace-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(!save.disabled());
    assert!(save.focusable() && save.clickable());
}

/// What a key on the `n`th tab stop did.
#[derive(Debug, PartialEq)]
enum Did {
    Navigated,
    OpenedPicker,
    Kind(IconKind),
    Color(&'static str),
    AskedToDelete,
    Mode(&'static str),
    Prefix(bool),
    Notify(bool),
    Previews(bool),
    Click(&'static str),
    KindOff(&'static str),
}

/// Tab `n` times from a fresh page, press `key`, and say what changed.
fn tabbed(app: &mut TestAppContext, n: usize, key: &'static str) -> (Ui, Vec<Did>) {
    let mut ui = open(app);
    let before = state(&mut ui);
    ui.tab(n);
    ui.press(key);
    let after = state(&mut ui);
    let did = after.into_iter().filter(|d| !before.contains(d)).collect();
    (ui, did)
}

/// The page's state as [`Did`]s, so a difference is what a press did.
fn state(ui: &mut Ui) -> Vec<Did> {
    let events = ui.events();
    ui.read(|v| {
        let p = v.page();
        let mut s = vec![
            Did::Kind(p.icon.kind),
            Did::Color(sel(&p.icon.color)),
            Did::Mode(sel(&p.mode)),
            Did::Prefix(p.prefix_enabled),
            Did::Notify(p.notify_enabled),
            Did::Previews(p.notify_show_previews),
            Did::Click(sel(&p.notify_on_click)),
        ];
        if events.contains(&PageEvent::Navigate("/".into())) {
            s.push(Did::Navigated);
        }
        if p.show_picker {
            s.push(Did::OpenedPicker);
        }
        if p.confirm_delete {
            s.push(Did::AskedToDelete);
        }
        for k in default_kinds().iter().chain(opt_in_kinds()) {
            if !p.kind_checked(k) {
                s.push(Did::KindOff(k));
            }
        }
        s
    })
}

/// The TS DOM order (page.tsx:388-912), with the text fields as the stops
/// between the controls: 1 the Chat link, 2 the search, 3 Name, 4 Root,
/// 5 Browse…, 6 Letter, 7 Image, 8 the letter, 9-16 the eight colors,
/// 17 Delete workspace, 18 Model, 19-25 the seven mode radios, 26 the
/// prefix checkbox, 27-29 its three fields, 30 the notifications checkbox,
/// 31 the previews checkbox (CC 2.1.353), 32-33 the click radios, 34-39 the
/// six kinds; Save is disabled, so the 40th is the Chat link again. Enter
/// or Space on a stop presses it.
#[test]
fn tab_reaches_the_controls_in_the_dom_order_and_enter_or_space_presses_them() {
    let mut app = app();
    let app = &mut app;
    let kinds: Vec<&'static str> = default_kinds()
        .iter()
        .chain(opt_in_kinds())
        .copied()
        .collect();
    assert_eq!(kinds.len(), 6);
    let stops: Vec<(usize, &'static str, Did)> = vec![
        (1, "enter", Did::Navigated),
        (5, "enter", Did::OpenedPicker),
        (7, "space", Did::Kind(IconKind::Image)),
        (9, "enter", Did::Color("#d97757")),
        (16, "space", Did::Color("#7d8a4c")),
        (17, "enter", Did::AskedToDelete),
        (19, "space", Did::Mode("")),
        (20, "enter", Did::Mode("default")),
        (25, "space", Did::Mode("bypassPermissions")),
        (26, "space", Did::Prefix(false)),
        (30, "enter", Did::Notify(false)),
        (31, "space", Did::Previews(false)),
        (33, "space", Did::Click("dismiss")),
        (34, "space", Did::KindOff(kinds[0])),
        (39, "enter", Did::KindOff(kinds[5])),
        (40, "enter", Did::Navigated),
    ];
    for (n, key, want) in stops {
        let (_, did) = tabbed(app, n, key);
        assert_eq!(did, [want], "{key} on tab stop {n}");
    }
    // The stops that change nothing here: the fields (a key types), and the
    // controls already in the pressed state (Letter, the demo's mode, Jump).
    for n in [2, 3, 4, 6, 8, 18, 21, 27, 28, 29, 32] {
        let (_, did) = tabbed(app, n, "enter");
        assert_eq!(did, [], "tab stop {n}");
    }
}

#[test]
fn a_key_on_a_radio_or_checkbox_moves_the_checked_state_its_node_reads() {
    let mut app = app();
    let app = &mut app;
    // Space on "Not set" (the 19th stop): it is the checked radio now.
    let (mut ui, did) = tabbed(app, 19, "space");
    assert_eq!(did, [Did::Mode("")]);
    assert_eq!(ui.toggled("ws-page-mode-unset"), Some(Toggled::True));
    assert_eq!(ui.toggled("ws-page-mode-acceptEdits"), Some(Toggled::False));
    // Tab, then Enter: "Default" takes it.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.toggled("ws-page-mode-default"), Some(Toggled::True));
    assert_eq!(ui.toggled("ws-page-mode-unset"), Some(Toggled::False));
    // Space on the prefix checkbox (the 26th) unchecks it, again checks it.
    let (mut ui, _) = tabbed(app, 26, "space");
    assert_eq!(ui.toggled("ws-page-prefix-enabled"), Some(Toggled::False));
    ui.press("space");
    assert_eq!(ui.toggled("ws-page-prefix-enabled"), Some(Toggled::True));
    // Enter on the first kind (the 34th).
    let kind = format!("ws-page-kind-{}", default_kinds()[0]);
    let (mut ui, _) = tabbed(app, 34, "enter");
    assert_eq!(ui.toggled(&kind), Some(Toggled::False));
    ui.press("enter");
    assert_eq!(ui.toggled(&kind), Some(Toggled::True));
}

#[test]
fn an_enabled_save_is_the_last_tab_stop_and_enter_saves() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.type_into(Field::Name, "Renamed");
    assert!(!ui.find("workspace-save").disabled());
    let patch = format!("PATCH /api/workspaces/{DEMO_ID}");
    let patches = |ui: &Ui| {
        ui.data
            .ws
            .log()
            .into_iter()
            .filter(|l| l.request == patch)
            .count()
    };
    // The 39 stops of the page, then Save.
    ui.tab(39);
    ui.press("enter");
    assert_eq!(patches(&ui), 0, "the 39th stop is the last kind, not Save");
    ui.tab(1);
    ui.press("enter");
    assert_eq!(patches(&ui), 1);
    assert!(ui.events().contains(&PageEvent::Refresh));
}

// ---- T07b2d6a: a disabled control's place ------------------------------------

impl Ui {
    fn focused(&mut self) -> Option<gpui::FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `s` leaves: GPUI focuses a
    /// focusable element on any button's press, and only a left press
    /// clicks.
    fn press_focus(&mut self, s: &str) -> Option<gpui::FocusHandle> {
        let at = self
            .cx
            .debug_bounds(sel(s))
            .unwrap_or_else(|| panic!("{s} isn't on screen"))
            .center();
        let none = Modifiers::none();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, none);
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, none);
        self.settle();
        self.focused()
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &gpui::FocusHandle) -> Option<gpui::FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }
}

/// `<button disabled={!dirty || saving}>` (page.tsx:905-912) is no Tab
/// stop while disabled (T07b2d6a): Tab from the last kind, the stop before
/// it, passes it by. Saved from the keyboard, it goes disabled under the
/// focus and keeps its place: Shift-Tab goes back to the last kind, as from
/// Chromium's starting point (a focus no frame paints never reaches
/// `Root`'s binding). A new change makes it a stop again.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app);
    let last_kind = format!("ws-page-kind-{}", opt_in_kinds().last().unwrap());
    let kind = ui.press_focus(&last_kind).expect("the kind is focusable");
    let after = ui.tab_from(&kind);
    assert!(
        after.is_some() && after != Some(kind.clone()),
        "clean: Tab goes past the disabled Save"
    );
    let n = ui.find("workspace-save");
    assert_eq!((n.role(), n.name()), (Some(Role::Button), Some("Save")));
    assert!(n.disabled() && !n.focusable() && !n.clickable());

    ui.type_into(Field::Name, "Renamed");
    let save = ui.tab_from(&kind).expect("a stop after the kind");
    assert_ne!(save, kind);
    // Tab put the focus on Save: Enter saves. The shell's refresh brings
    // the saved workspace back, and with nothing left to save Save is
    // disabled again under the focus.
    ui.press("enter");
    let patch = format!("PATCH /api/workspaces/{DEMO_ID}");
    assert_eq!(
        ui.data
            .ws
            .log()
            .into_iter()
            .filter(|l| l.request == patch)
            .count(),
        1
    );
    assert!(ui.events().contains(&PageEvent::Refresh));
    let ws = ui.data.workspace(DEMO_ID);
    ui.with(|v, _, cx| {
        v.sync(
            Some(RouteInfo {
                workspace: ws,
                ..Default::default()
            }),
            Some(DEMO_ID),
            ThemeName::Dark,
            cx,
        )
    });
    assert!(ui.find("workspace-save").disabled());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    assert_eq!(
        ui.focused(),
        Some(kind.clone()),
        "Shift-Tab goes on from it"
    );
    assert_ne!(ui.tab_from(&kind), Some(save.clone()), "and Tab skips it");

    // A new change: a stop again.
    ui.type_into(Field::Name, "Renamed again");
    assert!(!ui.find("workspace-save").disabled());
    assert_eq!(ui.tab_from(&kind), Some(save));
}

// ---- text fields (U22k4a) ---------------------------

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
}

const LINE: Role = Role::TextInput;

/// The search is named by its `aria-label` (page.tsx:405) and each field
/// by its `<label>`; the letter field has neither a label nor a
/// placeholder (WorkspaceForm.tsx:385 / page.tsx:513), so no name. The
/// page has no multi-line field.
#[test]
fn the_text_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app);
    let expected = [
        "Search settings",
        "Name",
        "Root folder (absolute path)",
        "",
        "Model",
        "Branch pattern",
        "Template",
        "Test against a branch",
    ];
    assert_eq!(
        ui.fields(),
        expected.map(|name| (LINE, name.to_owned())),
        "top to bottom"
    );
}

// ---- U22k2d1: the body follows Tab's focus ------------------------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        self.cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A window that ends just above what `selector` draws (measured in
    /// the tall one): it starts below the body's fold.
    fn cut_above(&mut self, selector: &str) {
        let top = self.bounds(selector).top();
        self.cx.simulate_resize(size(px(1280.), top - px(8.)));
        self.settle();
        let area = self.bounds("ws-page-scroll");
        assert!(
            self.bounds(selector).top() > area.bottom(),
            "below the fold"
        );
    }

    /// Tab to the `n`th stop (the DOM order above): the presses before it
    /// move the focus without a release, so nothing is scrolled until the
    /// last, which is pressed and released. What `selector` draws is still
    /// below the fold before it.
    fn tab_to(&mut self, n: usize, selector: &str) {
        self.tab(n - 1);
        let area = self.bounds("ws-page-scroll");
        assert!(self.bounds(selector).top() > area.bottom(), "still below");
        self.press("tab");
    }
}

/// page.tsx:423's `overflow-y-auto` body: the last notification kind's
/// checkbox (the 39th stop), below the fold, comes into view by its end
/// when Tab reaches it, and is the control Space then presses.
#[test]
fn tab_scrolls_the_focused_control_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app);
    let last = *opt_in_kinds().last().expect("an opt-in kind");
    let id = format!("ws-page-kind-{last}");
    ui.cut_above(&id);
    ui.tab_to(39, &id);
    let area = ui.bounds("ws-page-scroll");
    assert_eq!(ui.bounds(&id).bottom(), area.bottom());
    ui.press("space");
    let checked = ui.read(|v| v.page().kind_checked(last));
    assert!(!checked, "the checkbox Tab focused");
}

/// "Test against a branch" (page.tsx:768, in its frame, the 29th stop):
/// the same, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_field_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cut_above("ws-page-sample");
    ui.tab_to(29, "ws-page-sample");
    let area = ui.bounds("ws-page-scroll");
    assert_eq!(ui.bounds("ws-page-sample").bottom(), area.bottom());
    let (sample, template) = (ui.value(Field::Sample), ui.value(Field::Template));
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(
        ui.value(Field::Sample).len(),
        sample.len() + 1,
        "the field Tab focused"
    );
    assert_eq!(ui.value(Field::Template), template);
}

/// The icon's letter field (the 8th stop; `claudius-workspaces-ui` wraps
/// its frame, U22k2e), in a window that ends above it: the same.
#[test]
fn tab_scrolls_the_icon_s_letter_field_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cut_above("icon-letter");
    ui.tab_to(8, "icon-letter");
    let area = ui.bounds("ws-page-scroll");
    assert_eq!(ui.bounds("icon-letter").bottom(), area.bottom());
    let (letter, name) = (ui.value(Field::Letter), ui.value(Field::Name));
    ui.cx.simulate_input("x");
    ui.settle();
    assert_ne!(ui.value(Field::Letter), letter, "the field Tab focused");
    assert_eq!(ui.value(Field::Name), name);
}

impl Ui {
    fn value(&mut self, field: Field) -> String {
        let view = self.view.clone();
        self.cx
            .read(|cx| view.read(cx).field_value(field, cx))
            .unwrap_or_default()
    }
}
