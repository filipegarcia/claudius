//! The dialogs' accessibility (U22j) through claudius-a11y's probe and the
//! keyboard: the directory picker (its frame, the toolbar, the crumbs, the
//! rows, the create row, the footer, the TCC heads-up), the form (its
//! frame, Browse…, the icon section, the Model button and its list, the
//! selects' names, Advanced and its checkboxes, the footer), the context
//! menu (a Menu of MenuItems), the move-sessions prompt and the welcome
//! page. Names, roles and states are the React components'; Tab reaches the
//! controls in the TS DOM order and Enter or Space presses the focused one.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, sample_workspace};
use claudius_workspaces_ui::form::{Field, IconKind};
use claudius_workspaces_ui::menu::Dialog;
use claudius_workspaces_ui::move_sessions::MoveSessionsPreview;
use claudius_workspaces_ui::types::{PRESET_COLORS, WorkspaceInfo};
use claudius_workspaces_ui::view::Colors;
use claudius_workspaces_ui::view::form::FormSelect;
use claudius_workspaces_ui::view::move_sessions::{MoveAnswer, move_sessions_prompt};
use claudius_workspaces_ui::welcome::{Panel, Phase};
use claudius_workspaces_ui::{
    DirectoryPicker, FormEvent, MenuEvent, PickerEvent, WelcomeEvent, WelcomeScreen, WorkspaceForm,
    WorkspaceMenu, WorkspacesData,
};
use gpui::{
    AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, IntoElement, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const HOME: &str = "/Users/demo";

struct Ui<V, E> {
    view: Entity<V>,
    data: FixtureWorkspacesData,
    events: Arc<Mutex<Vec<E>>>,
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
        // Escape on an overlay (the app binds it).
        claudius_overlays::bind(cx);
    });
    cx
}

fn open<V, E>(
    app: &mut TestAppContext,
    data: FixtureWorkspacesData,
    make: impl FnOnce(Arc<dyn WorkspacesData>, &mut Context<V>) -> V + 'static,
) -> Ui<V, E>
where
    V: Render + EventEmitter<E> + 'static,
    E: Clone + 'static,
{
    probe::enable();
    let d: Arc<dyn WorkspacesData> = Arc::new(data.clone());
    let (handle, view) = app
        .update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    gpui::point(px(0.), px(0.)),
                    size(px(1280.), px(2400.)),
                ))),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |_window, cx| cx.new(|cx| make(d, cx)))
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(2400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &E, _| {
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
    ui.settle();
    ui
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl<V: 'static, E: Clone> Ui<V, E> {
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

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let at = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// `n` presses of Tab. gpui-base binds Tab in its `Root` context, which
    /// a keystroke only reaches from a focus inside it: so a Tab in a
    /// window with no focus is `Window::focus_next`, what that binding
    /// runs.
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

    /// A drawn element's role and name.
    fn named(&mut self, id: &str) -> (Option<Role>, Option<String>) {
        let s = self.find(id);
        (s.role(), s.name().map(str::to_owned))
    }

    /// An enabled Button with this name, reachable and pressable.
    fn assert_button(&mut self, id: &str, name: &str) {
        let s = self.find(id);
        assert_eq!(
            (s.role(), s.name()),
            (Some(Role::Button), Some(name)),
            "{id}"
        );
        assert!(s.focusable() && s.clickable(), "{id} is reachable");
        assert!(!s.disabled(), "{id} is enabled");
    }

    /// A `disabled` Button with this name: marked, and out of the Tab
    /// order with no click.
    fn assert_disabled_button(&mut self, id: &str, name: &str) {
        let s = self.find(id);
        assert_eq!(
            (s.role(), s.name()),
            (Some(Role::Button), Some(name)),
            "{id}"
        );
        assert!(s.disabled(), "{id} is disabled");
        assert!(!s.focusable() && !s.clickable(), "{id} is out of reach");
    }

    fn with<T>(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> T) -> T {
        let view = self.view.clone();
        let out = self
            .cx
            .update(|window, cx| view.update(cx, |v, cx| f(v, window, cx)));
        self.settle();
        out
    }

    fn read<T>(&mut self, f: impl FnOnce(&V) -> T) -> T {
        let view = self.view.clone();
        self.cx.read(|cx| f(view.read(cx)))
    }

    fn take_events(&mut self) -> Vec<E> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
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

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }
}

// ---- the directory picker ---------------------------------------------------------

type PickerUi = Ui<DirectoryPicker, PickerEvent>;

fn picker(app: &mut TestAppContext, data: FixtureWorkspacesData, at: Option<&str>) -> PickerUi {
    let at = at.map(str::to_owned);
    open(app, data, move |d, cx| {
        DirectoryPicker::new(d, at, Vec::new(), ThemeName::Dark, cx)
    })
}

fn listed(ui: &mut PickerUi) -> String {
    ui.read(|p| p.model().subtitle())
}

#[test]
fn the_picker_is_a_dialog_named_by_its_title() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), None);
    // DirectoryPicker.tsx:347: `<Overlay title="Pick a folder">`.
    let frame = ui.find("dir-picker");
    assert_eq!(
        (frame.role(), frame.name()),
        (Some(Role::Dialog), Some("Pick a folder"))
    );
    assert!(frame.modal());
}

#[test]
fn the_picker_s_toolbar_crumbs_rows_and_footer_are_named_buttons() {
    let mut app = app();
    let mut ui = picker(
        &mut app,
        FixtureWorkspacesData::demo(),
        Some("/Users/demo/projects"),
    );
    // DirectoryPicker.tsx:349-379: icon buttons named by their titles.
    ui.assert_button("dir-picker-home", "Home");
    ui.assert_button("dir-picker-up", "Up");
    ui.assert_button("dir-picker-refresh", "Refresh");
    ui.assert_button("directory-picker-new-folder", "New folder here");
    // :382-388: "/", Users, demo, projects.
    // Each is its path, as the TS's `key` (GF594).
    for (path, label) in [
        ("/", "/"),
        ("/Users", "Users"),
        ("/Users/demo", "demo"),
        ("/Users/demo/projects", "projects"),
    ] {
        ui.assert_button(&format!("dir-picker-crumb-{path}"), label);
    }
    // :455-477: a row is named by its folder.
    for name in ["claudius", "notes", "website"] {
        let id = format!("dir-picker-entry-/Users/demo/projects/{name}");
        ui.assert_button(&id, name);
        assert_eq!(ui.find(&id).description(), None);
    }
    // :486-498.
    ui.assert_button("dir-picker-cancel", "Cancel");
    ui.assert_button("dir-picker-pick", "Pick this folder");
    // A protected row: "macOS-protected" is part of its text, its `title`
    // the description.
    ui.click("dir-picker-home");
    assert_eq!(listed(&mut ui), HOME);
    ui.assert_button(
        "dir-picker-entry-/Users/demo/Desktop",
        "Desktop macOS-protected",
    );
    assert_eq!(
        ui.find("dir-picker-entry-/Users/demo/Desktop")
            .description(),
        Some("macOS-protected \u{2014} Claudius will ask before reading this folder")
    );
    ui.assert_button("dir-picker-entry-/Users/demo/projects", "projects");
}

#[test]
fn the_picker_s_disabled_buttons_are_marked_and_out_of_the_tab_order() {
    let mut app = app();
    // The fixture's home has no parent: Up is disabled (:358).
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), None);
    assert_eq!(listed(&mut ui), HOME);
    ui.assert_disabled_button("dir-picker-up", "Up");
    ui.assert_button("directory-picker-new-folder", "New folder here");
    // The create row: New folder is disabled while it shows (:373), Create
    // until there is a name (:433).
    ui.click("directory-picker-new-folder");
    assert!(ui.drawn("directory-picker-create-row"));
    ui.assert_disabled_button("directory-picker-new-folder", "New folder here");
    ui.assert_disabled_button("dir-picker-create", "Create");
    ui.assert_button("dir-picker-create-cancel", "Cancel");
    ui.with(|p, window, cx| p.type_new_name("fresh", window, cx));
    ui.assert_button("dir-picker-create", "Create");
    // Nothing loaded: "Pick this folder" is disabled (:494), and so is New
    // folder.
    let data = FixtureWorkspacesData::demo();
    data.fail_list(Some("permission denied"));
    let mut ui = picker(&mut app, data, None);
    assert!(ui.read(|p| p.model().data.is_none()));
    ui.assert_disabled_button("dir-picker-pick", "Pick this folder");
    ui.assert_disabled_button("directory-picker-new-folder", "New folder here");
    ui.assert_disabled_button("dir-picker-up", "Up");
    // Home and Refresh are not `disabled` in the TS (:349, :364).
    ui.assert_button("dir-picker-home", "Home");
    ui.assert_button("dir-picker-refresh", "Refresh");
}

/// Up is `disabled={!data?.parent}` (DirectoryPicker.tsx:359): out of the
/// Tab order at a folder without a parent, a stop again under one
/// (T07b2d6a). Pressed from the keyboard into the fixture's home, it goes
/// disabled under the focus: Chromium blurs it and Tab goes on after it;
/// natively it keeps its place, so the Tab key still works (a focus no
/// frame paints never reaches `Root`'s binding) and reaches Refresh.
#[test]
fn a_disabled_up_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
    // Close, Home, Up, Refresh.
    ui.tab(3);
    let up = ui.focused().expect("Up has the focus");
    ui.tab(1);
    let refresh = ui.focused().expect("Refresh has the focus");
    assert_ne!(up, refresh);
    assert_eq!(ui.back_tab_from(&refresh), Some(up.clone()));

    ui.cx.update(|window, cx| window.focus(&up, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(listed(&mut ui), HOME);
    ui.assert_disabled_button("dir-picker-up", "Up");
    assert_eq!(ui.focused(), Some(up.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(listed(&mut ui), HOME, "nothing to press");
    ui.tab(1);
    assert_eq!(ui.focused(), Some(refresh.clone()), "Tab goes on after it");
    let before = ui.back_tab_from(&refresh);
    assert!(
        before.is_some() && before != Some(up.clone()),
        "Shift-Tab passes it by"
    );

    // Under a folder with a parent again: a stop, with the handle it had.
    ui.click("dir-picker-entry-4");
    assert_eq!(listed(&mut ui), PROJECTS);
    ui.assert_button("dir-picker-up", "Up");
    assert_eq!(ui.back_tab_from(&refresh), Some(up));
}

#[test]
fn the_heads_up_s_buttons_are_named() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("directory-picker-protected-entry-0");
    assert!(ui.drawn("tcc-heads-up-modal"));
    // DirectoryPicker.tsx:573-587.
    ui.assert_button("tcc-heads-up-cancel", "Cancel");
    ui.assert_button("tcc-heads-up-continue", "Continue");
}

// ---- the form -------------------------------------------------------------------

type FormUi = Ui<WorkspaceForm, FormEvent>;

fn form(app: &mut TestAppContext, data: FixtureWorkspacesData, initial: Option<Value>) -> FormUi {
    let initial = initial.map(|v| WorkspaceInfo::from_json(&v).unwrap());
    open(app, data, move |d, cx| {
        WorkspaceForm::new(d, initial, Vec::new(), ThemeName::Dark, cx)
    })
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 80, 40, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn the_form_is_a_dialog_named_by_its_title() {
    let mut app = app();
    // WorkspaceForm.tsx:318: "New workspace", or "Edit <name>".
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    let frame = ui.find("ws-form");
    assert_eq!(
        (frame.role(), frame.name()),
        (Some(Role::Dialog), Some("New workspace"))
    );
    assert!(frame.modal());
    let w = sample_workspace(
        "wks_000000000001",
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), Some(w));
    assert_eq!(ui.find("ws-form").name(), Some("Edit Claudius"));
}

#[test]
fn the_form_s_buttons_have_their_names_and_states() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    // WorkspaceForm.tsx:340-347: its text, the `title` its description.
    ui.assert_button("ws-form-browse", "Browse\u{2026}");
    assert_eq!(
        ui.find("ws-form-browse").description(),
        Some("Browse for folder")
    );
    // :488-511: named by the "Model" `<label>`; `aria-expanded`.
    ui.assert_button("ws-form-model", "Model");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(false));
    ui.click("ws-form-model");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(true));
    ui.click("ws-form-model");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(false));
    // :551-563: "Advanced", `aria-expanded`.
    ui.assert_button("ws-form-advanced", "Advanced");
    assert_eq!(ui.find("ws-form-advanced").expanded(), Some(false));
    ui.click("ws-form-advanced");
    assert_eq!(ui.find("ws-form-advanced").expanded(), Some(true));
    // :779-791: Save is `disabled` without a name and a root.
    ui.assert_button("ws-form-cancel", "Cancel");
    ui.assert_disabled_button("ws-form-save", "Save");
    ui.with(|f, window, cx| f.type_into(Field::Name, "Demo", window, cx));
    ui.assert_disabled_button("ws-form-save", "Save");
    ui.with(|f, window, cx| f.type_into(Field::RootPath, "/Users/demo/projects", window, cx));
    ui.assert_button("ws-form-save", "Save");
}

#[test]
fn the_icon_section_s_buttons() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    // WorkspaceForm.tsx:353-374.
    ui.assert_button("icon-kind-letter", "Letter");
    ui.assert_button("icon-kind-image", "Image");
    // :392-400: the swatches are buttons the TS gives no name.
    assert_eq!(PRESET_COLORS.len(), 8);
    for col in PRESET_COLORS {
        ui.assert_button(&format!("icon-color-{}", &col[1..]), "");
    }
    // :455-461, :430-440 (an icon button named by its `title`).
    ui.click("icon-kind-image");
    assert_eq!(ui.read(|f| f.model().icon.kind), IconKind::Image);
    ui.assert_button("icon-choose", "Choose image\u{2026}");
    assert!(!ui.found("icon-remove"));
    ui.with(|f, _, cx| f.pick_image(png(), "logo.png", cx));
    ui.assert_button("icon-remove", "Remove");
}

#[test]
fn the_model_list_is_a_listbox_of_options_that_say_which_is_selected() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-model");
    // ModelPicker.tsx:366-367: floating dialog panel.
    assert_eq!(
        ui.named("model-picker-panel"),
        (
            Some(Role::Dialog),
            Some("Model and effort picker".to_owned())
        )
    );
    // ModelPicker.tsx:397.
    assert_eq!(
        ui.named("ws-form-model-list"),
        (Some(Role::ListBox), Some("Available models".to_owned()))
    );
    // :400-430: "Inherit machine default" (with its subtitle) is the
    // selected option while no model is set.
    let inherit = ui.find("ws-form-model-inherit");
    assert_eq!(
        (inherit.role(), inherit.name(), inherit.selected()),
        (
            Some(Role::ListBoxOption),
            Some(
                "Inherit machine default Use whatever the host CLI picks. New sessions can still override."
            ),
            Some(true)
        )
    );
    assert!(inherit.focusable() && inherit.clickable());
    // :439-445: a model's row is named by its text (the name, then the
    // description).
    let models = [
        "Default (recommended) Whichever model the SDK currently advertises as default.",
        "Opus Most capable for complex work",
        "Haiku Fastest for quick answers",
    ];
    for (i, name) in models.into_iter().enumerate() {
        let row = ui.find(&format!("ws-form-model-{i}"));
        assert_eq!(row.role(), Some(Role::ListBoxOption), "{i}");
        assert_eq!(row.name(), Some(name), "{i}");
        assert_eq!(row.selected(), Some(false), "{i}");
        assert!(row.focusable() && row.clickable(), "{i}");
    }
    // The picked one is the selected one when the list opens again.
    ui.click("ws-form-model-1");
    ui.click("ws-form-model");
    assert_eq!(ui.find("ws-form-model-1").selected(), Some(true));
    assert_eq!(ui.find("ws-form-model-0").selected(), Some(false));
    assert_eq!(ui.find("ws-form-model-inherit").selected(), Some(false));
}

#[test]
fn the_selects_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    // WorkspaceForm.tsx:513, :532 (`Field`'s `<label>`).
    assert_eq!(
        ui.named("ws-form-mode"),
        (Some(Role::ComboBox), Some("Permission mode".to_owned()))
    );
    assert_eq!(
        ui.named("ws-form-agent"),
        (Some(Role::ComboBox), Some("Agent".to_owned()))
    );
    assert_eq!(ui.read(|f| f.select_open()), None::<FormSelect>);
}

#[test]
fn the_advanced_checkboxes_are_named_by_their_labels_and_say_whether_they_are_checked() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    // WorkspaceForm.tsx:614-722: the `<label>`'s whole text.
    let boxes = [
        (
            "ws-form-sandbox",
            "Sandbox shell commands macOS (Seatbelt) and Linux (bubblewrap).",
        ),
        (
            "ws-form-1m",
            "1M context window Only needed for Sonnet 4/4.5; newer models include 1M by default. Significantly higher cost.",
        ),
        (
            "ws-form-ephemeral",
            "Ephemeral sessions Not saved to disk \u{2014} can't be resumed or shown in history.",
        ),
        (
            "workspace-restricted-mode",
            "Restricted mode Blocks command/code tools (Bash) and web fetch, and refuses bypass-permissions. File edits stay confined to the workspace.",
        ),
    ];
    for (id, name) in boxes {
        let b = ui.find(id);
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::CheckBox), Some(name)),
            "{id}"
        );
        assert_eq!(b.toggled(), Some(Toggled::False), "{id}");
        assert!(b.focusable() && b.clickable(), "{id}");
    }
    // Sandbox on shows its nested options.
    assert!(!ui.found("ws-form-sandbox-nofs"));
    assert!(!ui.found("workspace-sandbox-saved-logins"));
    assert!(!ui.found("workspace-sandbox-new-repos"));
    ui.click("ws-form-sandbox");
    assert_eq!(ui.find("ws-form-sandbox").toggled(), Some(Toggled::True));
    // Saved logins starts enabled and toggles cleanly.
    let logins_enabled_name = "Let sandboxed commands read saved logins For git over SSH and cloud CLIs: exposes ~/.ssh, ~/.aws, gcloud, GnuPG and Claude's own sign-in.";
    let logins_disabled_name =
        "Let sandboxed commands read saved logins Already readable without filesystem isolation.";
    let logins = ui.find("workspace-sandbox-saved-logins");
    assert_eq!(
        (logins.role(), logins.name()),
        (Some(Role::CheckBox), Some(logins_enabled_name))
    );
    assert_eq!(logins.toggled(), Some(Toggled::False));
    assert!(logins.focusable() && logins.clickable() && !logins.disabled());
    ui.click("workspace-sandbox-saved-logins");
    assert_eq!(
        ui.find("workspace-sandbox-saved-logins").toggled(),
        Some(Toggled::True)
    );
    let nested = [
        (
            "ws-form-sandbox-nofs",
            "Skip filesystem isolation Keeps network egress control; commands see the real filesystem.",
        ),
        (
            "workspace-sandbox-new-repos",
            "Let sandboxed commands create git repositories macOS: allows git clone / git init in the working directory. Existing repositories stay protected.",
        ),
        (
            "workspace-sandbox-strict",
            "Strict allow-list Shell commands only: deny every domain not listed above (instead of adding to the defaults).",
        ),
        (
            "workspace-sandbox-stay-in",
            "Keep every command in the sandbox Claude can't run one outside it. Otherwise it can ask to, and Bypass, Auto or an allow rule answers yes.",
        ),
    ];
    for (id, name) in nested {
        let b = ui.find(id);
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::CheckBox), Some(name)),
            "{id}"
        );
        assert_eq!(b.toggled(), Some(Toggled::False), "{id}");
        ui.click(id);
        assert_eq!(ui.find(id).toggled(), Some(Toggled::True), "{id}");
    }
    // With Skip filesystem isolation on, saved logins is disabled, unchecked,
    // out of the tab order, and explains why.
    let logins = ui.find("workspace-sandbox-saved-logins");
    assert_eq!(
        (logins.role(), logins.name()),
        (Some(Role::CheckBox), Some(logins_disabled_name))
    );
    assert_eq!(logins.toggled(), Some(Toggled::False));
    assert!(logins.disabled() && !logins.focusable() && !logins.clickable());
    // Turning Skip filesystem isolation back off re-enables saved logins.
    ui.click("ws-form-sandbox-nofs");
    let logins = ui.find("workspace-sandbox-saved-logins");
    assert_eq!(logins.name(), Some(logins_enabled_name));
    assert_eq!(logins.toggled(), Some(Toggled::True));
    assert!(!logins.disabled() && logins.focusable() && logins.clickable());
    ui.click("workspace-restricted-mode");
    assert_eq!(
        ui.find("workspace-restricted-mode").toggled(),
        Some(Toggled::True)
    );
    ui.click("workspace-restricted-mode");
    assert_eq!(
        ui.find("workspace-restricted-mode").toggled(),
        Some(Toggled::False)
    );
}

// ---- the context menu ---------------------------------------------------------------

type MenuUi = Ui<WorkspaceMenu, MenuEvent>;

const WS_ID: &str = "wks_000000000001";

fn menu(app: &mut TestAppContext, icon: Value, active: bool, unread: u32) -> MenuUi {
    let data = FixtureWorkspacesData::demo();
    let mut w = sample_workspace(
        WS_ID,
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    w["icon"] = icon;
    data.add_workspace(w.clone());
    let info = WorkspaceInfo::from_json(&w).unwrap();
    open(app, data, move |d, cx| {
        WorkspaceMenu::new(d, info, (60., 120.), active, unread, ThemeName::Dark, cx)
    })
}

fn letter_icon() -> Value {
    json!({"kind": "letter", "letter": "C", "color": "#5588dd"})
}

#[test]
fn the_menu_is_a_named_menu_of_menu_items() {
    let mut app = app();
    let mut ui = menu(&mut app, json!({"kind": "image"}), true, 3);
    // WorkspaceContextMenu.tsx:132-133.
    assert_eq!(
        ui.named("ws-menu"),
        (Some(Role::Menu), Some("Claudius options".to_owned()))
    );
    // :268-271: `MenuButton`s, named by their label then their sublabel.
    let items = [
        ("ws-menu-rename", "Rename\u{2026}"),
        ("ws-menu-letter", "Use letter icon"),
        (
            "ws-menu-settings",
            "Open settings\u{2026} Edit name, root, icon\u{2026}",
        ),
        (
            "ws-menu-clear",
            "Clear 3 notifications Marks them read \u{2014} the tile badge clears",
        ),
        (
            "ws-menu-delete",
            "Delete workspace Active \u{2014} Claudius will switch to another workspace",
        ),
    ];
    for (id, name) in items {
        let i = ui.find(id);
        assert_eq!(
            (i.role(), i.name()),
            (Some(Role::MenuItem), Some(name)),
            "{id}"
        );
        assert!(i.focusable() && i.clickable(), "{id}");
    }
    // :168-173: `aria-label="Use color #…"`, the `title` the color.
    for col in PRESET_COLORS {
        let s = ui.find(&format!("ws-menu-color-{}", &col[1..]));
        assert_eq!(s.role(), Some(Role::MenuItem), "{col}");
        assert_eq!(s.name(), Some(format!("Use color {col}").as_str()));
        assert_eq!(s.description(), Some(col));
        assert!(s.focusable() && s.clickable(), "{col}");
    }
    // A letter icon, not active: the other sublabels.
    let mut ui = menu(&mut app, letter_icon(), false, 0);
    assert!(!ui.found("ws-menu-letter"));
    assert!(!ui.found("ws-menu-clear"));
    assert_eq!(
        ui.find("ws-menu-settings").name(),
        Some("Open settings\u{2026} Edit name, root, image icon\u{2026}")
    );
    assert_eq!(
        ui.find("ws-menu-delete").name(),
        Some("Delete workspace Sessions and files on disk are untouched")
    );
}

// ---- the move-sessions prompt --------------------------------------------------------

struct MoveHost {
    preview: MoveSessionsPreview,
    answers: Arc<Mutex<Vec<MoveAnswer>>>,
}

impl EventEmitter<()> for MoveHost {}

impl Render for MoveHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let answers = self.answers.clone();
        let c = Colors::of(ThemeName::Dark);
        move_sessions_prompt(
            &self.preview,
            &c,
            std::rc::Rc::new(move |a, _, _| answers.lock().unwrap().push(a)),
            None,
            window,
            cx,
        )
    }
}

fn move_prompt(
    app: &mut TestAppContext,
    count: Option<u64>,
) -> (Ui<MoveHost, ()>, Arc<Mutex<Vec<MoveAnswer>>>) {
    let answers = Arc::new(Mutex::new(Vec::new()));
    let sink = answers.clone();
    let ui = open(app, FixtureWorkspacesData::new("/h"), move |_, _| {
        MoveHost {
            preview: MoveSessionsPreview {
                count,
                busy: 0,
                shared_with: Vec::new(),
                from: "/h/old".into(),
                to: "/h/new".into(),
            },
            answers: sink,
        }
    });
    (ui, answers)
}

#[test]
fn the_move_prompt_is_a_named_dialog_with_three_named_buttons() {
    let mut app = app();
    let (mut ui, _) = move_prompt(&mut app, Some(3));
    // MoveSessionsPrompt.tsx:33.
    let frame = ui.find("move-sessions");
    assert_eq!(
        (frame.role(), frame.name()),
        (
            Some(Role::Dialog),
            Some("Move sessions to the new root folder?")
        )
    );
    assert!(frame.modal());
    // :79-104.
    ui.assert_button("move-sessions-cancel", "Cancel");
    ui.assert_button("move-sessions-keep", "Don\u{2019}t move");
    ui.assert_button("move-sessions-confirm", "Move 3 sessions");
    let (mut ui, _) = move_prompt(&mut app, None);
    ui.assert_button("move-sessions-confirm", "Move sessions");
    let (mut ui, _) = move_prompt(&mut app, Some(1));
    ui.assert_button("move-sessions-confirm", "Move 1 session");
}

// ---- welcome ---------------------------------------------------------------------

type WelcomeUi = Ui<WelcomeScreen, WelcomeEvent>;

fn welcome(
    app: &mut TestAppContext,
    accounts: bool,
    setup: impl FnOnce(&FixtureWorkspacesData),
) -> WelcomeUi {
    let data = FixtureWorkspacesData::new("/Users/demo");
    data.set_accounts(accounts);
    setup(&data);
    open(app, data, |d, cx| {
        WelcomeScreen::new(d, ThemeName::Dark, cx)
    })
}

fn phase(ui: &mut WelcomeUi) -> (Panel, Phase) {
    ui.read(|w| (w.model().panel(), w.model().phase()))
}

#[test]
fn the_welcome_page_s_calls_to_action_are_a_button_and_a_link() {
    let mut app = app();
    let mut ui = welcome(&mut app, true, |_| {});
    // WelcomeSplash.tsx:218-226, :227-234.
    ui.assert_button("welcome-create-workspace", "Open a workspace");
    let link = ui.find("welcome-community-link");
    assert_eq!(
        (link.role(), link.name()),
        (Some(Role::Link), Some("Say hello in the community"))
    );
    assert!(link.focusable() && link.clickable());
    assert!(!ui.found("welcome-login-btn"));
}

#[test]
fn the_welcome_title_is_a_level_1_heading_under_the_mark() {
    let mut app = app();
    let mut ui = welcome(&mut app, true, |_| {});
    // WelcomeSplash.tsx:117-118: `<ClaudiusMark>` (`role="img"`, named by
    // its `title` prop, "Claudius") and the `<h1>`, as the splash's.
    let mark = ui.find("welcome-mark");
    assert_eq!(
        (mark.role(), mark.name()),
        (Some(Role::Image), Some("Claudius"))
    );
    let title = ui.find("welcome-title");
    assert_eq!(
        (title.role(), title.name()),
        (Some(Role::Heading), Some("Welcome to Claudius"))
    );
    assert_eq!(title.node().level(), Some(1));
    assert!(!title.focusable() && !title.clickable());
}

#[test]
fn the_sign_in_controls_have_their_names_and_disabled_states() {
    let mut app = app();
    let mut ui = welcome(&mut app, false, |d| {
        d.hold_oauth(true);
        d.set_oauth_complete(Some(Ok(())));
    });
    // WelcomeSplash.tsx:146-158: `disabled={loginBusy}`.
    ui.assert_button("welcome-login-btn", "Sign in with Claude");
    ui.click("welcome-login-btn");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Starting));
    ui.assert_disabled_button("welcome-login-btn", "Sign in with Claude");
    ui.data.release_oauth();
    ui.settle();
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    // :183-190: Confirm is `disabled` without a code.
    ui.assert_disabled_button("welcome-oauth-confirm", "Confirm");
    // :193-200 an `<a>`, :201-211 a button.
    let reopen = ui.find("welcome-oauth-reopen");
    assert_eq!(
        (reopen.role(), reopen.name()),
        (Some(Role::Link), Some("Re-open sign-in page"))
    );
    assert!(reopen.focusable() && reopen.clickable());
    ui.assert_button("welcome-oauth-cancel", "Cancel");
    ui.with(|w, window, cx| w.type_code("abc#xyz", window, cx));
    ui.assert_button("welcome-oauth-confirm", "Confirm");
    // While the request is out its only content is the spinner: disabled,
    // and the TS gives it no name then.
    ui.data.hold_oauth(true);
    ui.click("welcome-oauth-confirm");
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::Completing));
    ui.assert_disabled_button("welcome-oauth-confirm", "");
    ui.data.release_oauth();
    ui.settle();
    assert_eq!(phase(&mut ui), (Panel::None, Phase::Idle));
}

/// A keyboard press on Sign in makes it `disabled` while the sign-in
/// starts (WelcomeSplash.tsx:146-158). Chromium blurs it and Tab goes on
/// after it; natively it keeps its place in the Tab order (T07b2d6), so
/// the Tab key still works (a focus no frame paints never reaches `Root`'s
/// Tab binding) and goes on to the stop after it.
#[test]
fn a_keyboard_sign_in_keeps_its_place_while_busy() {
    let mut app = app();
    let mut ui = welcome(&mut app, false, |d| d.hold_oauth(true));
    let at = ui
        .cx
        .debug_bounds("welcome-login-btn")
        .expect("Sign in is drawn")
        .center();
    // A middle press focuses it without clicking it.
    ui.cx
        .simulate_mouse_down(at, gpui::MouseButton::Middle, Modifiers::none());
    ui.cx
        .simulate_mouse_up(at, gpui::MouseButton::Middle, Modifiers::none());
    ui.settle();
    let focused = |ui: &mut WelcomeUi| ui.cx.update(|window, cx| window.focused(cx));
    let sign_in = focused(&mut ui).expect("Sign in is focusable");
    ui.tab(1);
    let after = focused(&mut ui).expect("the stop after Sign in");
    assert_ne!(after, sign_in);

    ui.cx.update(|window, cx| window.focus(&sign_in, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Starting));
    ui.assert_disabled_button("welcome-login-btn", "Sign in with Claude");
    assert_eq!(focused(&mut ui), Some(sign_in.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Starting));
    ui.tab(1);
    assert_eq!(focused(&mut ui), Some(after), "Tab goes on after it");
    ui.data.release_oauth();
    ui.settle();
}

#[test]
fn the_on_hold_appeal_link_is_a_focusable_link_when_vetted() {
    use claudius_core::account_oauth::account_on_hold_sign_in_notice;
    use claudius_workspaces_ui::welcome::OAuthError;

    let appeal_url = "https://claude.ai/restricted?ref=TS-11111111-2222-3333-4444-555555555555";
    let notice = account_on_hold_sign_in_notice(appeal_url);

    let mut app = app();
    let mut ui = welcome(&mut app, false, |d| {
        d.set_oauth_complete(Some(Err(OAuthError::with_appeal(notice, appeal_url))));
    });
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.with(|w, window, cx| w.type_code("abc#xyz", window, cx));
    ui.click("welcome-oauth-confirm");

    let link = ui.find("account-on-hold-appeal");
    assert_eq!(
        (link.role(), link.name()),
        (Some(Role::Link), Some(appeal_url))
    );
    assert!(link.focusable() && link.clickable());
    ui.click("account-on-hold-appeal");
    assert_eq!(
        ui.take_events(),
        [WelcomeEvent::External(appeal_url.to_owned())]
    );
}

// ---- the keyboard -------------------------------------------------------------------
//
// Each row is a fresh view, `n` presses of Tab and one key: what the key
// did says which control the focus is on. The orders are the TS's DOM
// orders; an overlay's first stop is its frame's Close (Overlay.tsx).

const PROJECTS: &str = "/Users/demo/projects";

/// The listed path, the asked one, the create row, "Loading…", the events.
type PickerState = (String, Option<String>, bool, bool, Vec<PickerEvent>);

/// The Tabs, the control, and what a key on it leaves: the listed and the
/// asked path, the create row, "Loading…", the events.
type PickerRow = (
    usize,
    &'static str,
    (String, Option<String>),
    bool,
    bool,
    Vec<PickerEvent>,
);

/// The Tabs, the item, and what a key on it leaves: the open dialog, the
/// stored icon, the events.
type MenuRow = (usize, &'static str, Option<Dialog>, Value, Vec<MenuEvent>);

fn picker_state(ui: &mut PickerUi) -> PickerState {
    let (listed, target, creating, loading) = ui.read(|p| {
        let m = p.model();
        (m.subtitle(), m.target.clone(), m.creating, m.loading)
    });
    (listed, target, creating, loading, ui.take_events())
}

#[test]
fn tab_reaches_the_picker_s_controls_in_the_dom_order_and_space_presses_them() {
    let at = |p: &str| (p.to_owned(), Some(p.to_owned()));
    let rest = (PROJECTS.to_owned(), Some(PROJECTS.to_owned()));
    // DirectoryPicker.tsx:349-379 the toolbar, :382-388 the crumbs,
    // :455-477 the rows, :486-498 the footer.
    let rows: [PickerRow; 15] = [
        (
            1,
            "Close",
            rest.clone(),
            false,
            false,
            vec![PickerEvent::Cancel],
        ),
        (2, "Home", at(HOME), false, false, vec![]),
        (3, "Up", at(HOME), false, false, vec![]),
        // The same folder again: "Loading…" and no request (the TS's).
        (4, "Refresh", rest.clone(), false, true, vec![]),
        (5, "New folder here", rest.clone(), true, false, vec![]),
        // The fixture has no listing above its home: the ask is what shows.
        (
            6,
            "crumb /",
            (PROJECTS.to_owned(), Some("/".to_owned())),
            false,
            false,
            vec![],
        ),
        (
            7,
            "crumb Users",
            (PROJECTS.to_owned(), Some("/Users".to_owned())),
            false,
            false,
            vec![],
        ),
        (8, "crumb demo", at(HOME), false, false, vec![]),
        (9, "crumb projects", rest.clone(), false, true, vec![]),
        (
            10,
            "claudius",
            at("/Users/demo/projects/claudius"),
            false,
            false,
            vec![],
        ),
        (
            11,
            "notes",
            at("/Users/demo/projects/notes"),
            false,
            false,
            vec![],
        ),
        (
            12,
            "website",
            at("/Users/demo/projects/website"),
            false,
            false,
            vec![],
        ),
        (
            13,
            "Cancel",
            rest.clone(),
            false,
            false,
            vec![PickerEvent::Cancel],
        ),
        (
            14,
            "Pick this folder",
            rest.clone(),
            false,
            false,
            vec![PickerEvent::Pick(PROJECTS.to_owned())],
        ),
        // And around to Close.
        (
            15,
            "Close again",
            rest.clone(),
            false,
            false,
            vec![PickerEvent::Cancel],
        ),
    ];
    for (n, what, (listed, target), creating, loading, events) in rows {
        let mut app = app();
        let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
        ui.tab(n);
        ui.press("space");
        assert_eq!(
            picker_state(&mut ui),
            (listed, target, creating, loading, events),
            "space on tab stop {n} ({what})"
        );
    }
    // Home and Up are two stops: a folder deeper they part.
    for (n, listed) in [(2, HOME), (3, PROJECTS)] {
        let mut app = app();
        let mut ui = picker(
            &mut app,
            FixtureWorkspacesData::demo(),
            Some("/Users/demo/projects/claudius"),
        );
        ui.tab(n);
        ui.press("enter");
        assert_eq!(picker_state(&mut ui).0, listed, "enter on tab stop {n}");
    }
}

#[test]
fn the_create_row_sits_between_the_crumbs_and_the_rows_and_disabled_buttons_are_skipped() {
    // The create row's field has the focus when it opens (:414-420); Tab
    // goes on from there. Enter presses.
    let open_row = |app: &mut TestAppContext| {
        let mut ui = picker(app, FixtureWorkspacesData::demo(), Some(PROJECTS));
        ui.click("directory-picker-new-folder");
        ui.with(|p, window, cx| p.type_new_name("fresh", window, cx));
        ui.take_events();
        ui
    };
    let fresh = "/Users/demo/projects/fresh";
    // (tabs, what, the listed path, the asked one, the row is open, its name)
    let rows = [
        // :432-441 Create, :442-452 Cancel, then the rows.
        (1, "Create", fresh, fresh, false, "fresh"),
        (2, "create Cancel", PROJECTS, PROJECTS, false, ""),
        (
            3,
            "claudius",
            "/Users/demo/projects/claudius",
            "/Users/demo/projects/claudius",
            true,
            "fresh",
        ),
        // Past the footer and Close: Home, Up, Refresh, and then the
        // crumbs: "New folder here" is disabled while the row shows.
        (9, "Home", HOME, HOME, true, "fresh"),
        (10, "Up", HOME, HOME, true, "fresh"),
        (11, "Refresh", PROJECTS, PROJECTS, true, "fresh"),
        (12, "crumb /", PROJECTS, "/", true, "fresh"),
        (15, "crumb projects", PROJECTS, PROJECTS, true, "fresh"),
        // The field again: Enter in it creates (:424-427).
        (16, "the field", fresh, fresh, false, "fresh"),
    ];
    for (n, what, listed, target, creating, name) in rows {
        let mut app = app();
        let mut ui = open_row(&mut app);
        ui.tab(n);
        ui.press("enter");
        let got = ui.read(|p| {
            let m = p.model();
            (
                m.subtitle(),
                m.target.clone().unwrap_or_default(),
                m.creating,
                m.new_name.clone(),
            )
        });
        assert_eq!(
            got,
            (
                listed.to_owned(),
                target.to_owned(),
                creating,
                name.to_owned()
            ),
            "enter on tab stop {n} ({what})"
        );
    }
}

#[test]
fn the_heads_up_keeps_the_focus_and_its_buttons_answer_to_space() {
    let heads_up = |app: &mut TestAppContext| {
        let mut ui = picker(app, FixtureWorkspacesData::demo(), None);
        ui.click("directory-picker-protected-entry-0");
        assert!(ui.read(|p| p.model().pending_tcc.is_some()));
        ui.take_events();
        ui
    };
    let acked =
        |ui: &mut PickerUi| ui.read(|p| (p.model().pending_tcc.is_some(), p.model().acked.clone()));
    let desktop = vec!["Desktop".to_owned()];
    // DirectoryPicker.tsx:573-587: Cancel, Continue. A third Tab is back
    // on the heads-up itself, so the fifth is Continue again: the focus
    // doesn't reach the picker under it.
    for (n, open, list, what) in [
        (1, false, vec![], "Cancel"),
        (2, false, desktop.clone(), "Continue"),
        (4, false, vec![], "Cancel again"),
        (5, false, desktop.clone(), "Continue again"),
    ] {
        let mut app = app();
        let mut ui = heads_up(&mut app);
        ui.tab(n);
        ui.press("space");
        assert_eq!(
            acked(&mut ui),
            (open, list.clone()),
            "space on tab stop {n} ({what})"
        );
        let events = ui.take_events();
        if list.is_empty() {
            assert_eq!(events, vec![], "{what}");
            assert_eq!(listed(&mut ui), HOME, "{what}");
        } else {
            assert_eq!(events, vec![PickerEvent::Acked(list)], "{what}");
            assert_eq!(listed(&mut ui), "/Users/demo/Desktop", "{what}");
        }
    }
    // Enter continues wherever the focus is, on Cancel too (the TS's
    // window listener, :545-548).
    let mut app = app();
    let mut ui = heads_up(&mut app);
    ui.tab(1);
    ui.press("enter");
    assert_eq!(acked(&mut ui), (false, desktop));
}

/// What a key on the form did.
#[derive(Debug, PartialEq, Default, Clone)]
struct FormState {
    kind: Option<IconKind>,
    color: String,
    model_list: bool,
    model: String,
    select: Option<FormSelect>,
    advanced: bool,
    picker: bool,
    /// sandbox, its two nested ones, 1M, ephemeral, restricted.
    boxes: [bool; 6],
    events: Vec<FormEvent>,
}

fn form_state(ui: &mut FormUi) -> FormState {
    let mut s = ui.read(|f| {
        let m = f.model();
        FormState {
            kind: Some(m.icon.kind),
            color: m.icon.color.clone(),
            model_list: m.show_model_picker,
            model: m.default_model.clone(),
            select: f.select_open(),
            advanced: m.show_advanced,
            picker: m.show_picker,
            boxes: [
                m.sandbox,
                m.sandbox_no_fs,
                m.sandbox_strict,
                m.one_m,
                m.ephemeral,
                m.restricted,
            ],
            events: Vec::new(),
        }
    });
    s.events = ui.take_events();
    s
}

#[test]
fn tab_reaches_the_form_s_controls_in_the_dom_order_and_space_presses_them() {
    let mut first = app();
    let start = form_state(&mut form(&mut first, FixtureWorkspacesData::demo(), None));
    assert_eq!(start.kind, Some(IconKind::Letter));
    assert_eq!(start.color, PRESET_COLORS[0]);
    let with = |f: &dyn Fn(&mut FormState)| {
        let mut s = start.clone();
        f(&mut s);
        s
    };
    // WorkspaceForm.tsx:326-347 name, root, Browse…; :353-400 the icon
    // section; :488-548 Model, the two selects; :551 Advanced; :779-791
    // the footer (Save is disabled: no name, no root).
    let mut rows: Vec<(usize, &str, FormState)> = vec![
        (1, "Close", with(&|s| s.events = vec![FormEvent::Cancel])),
        (2, "Name", start.clone()),
        (3, "Root folder", start.clone()),
        (4, "Browse\u{2026}", with(&|s| s.picker = true)),
        (5, "Letter", start.clone()),
        (6, "Image", with(&|s| s.kind = Some(IconKind::Image))),
        (7, "the letter", start.clone()),
    ];
    for (i, col) in PRESET_COLORS.iter().enumerate() {
        rows.push((8 + i, "a color", with(&|s| s.color = (*col).to_owned())));
    }
    rows.extend([
        (16, "Model", with(&|s| s.model_list = true)),
        (
            17,
            "Permission mode",
            with(&|s| s.select = Some(FormSelect::Mode)),
        ),
        (18, "Agent", with(&|s| s.select = Some(FormSelect::Agent))),
        (19, "Advanced", with(&|s| s.advanced = true)),
        (20, "Cancel", with(&|s| s.events = vec![FormEvent::Cancel])),
        (
            21,
            "Close again",
            with(&|s| s.events = vec![FormEvent::Cancel]),
        ),
    ]);
    for (n, what, want) in rows {
        let mut app = app();
        let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
        ui.tab(n);
        ui.press("space");
        assert_eq!(form_state(&mut ui), want, "space on tab stop {n} ({what})");
    }
    // The fields take what is typed: the second stop is the name, the
    // third the root, the seventh the letter.
    for (n, field) in [(2, Field::Name), (3, Field::RootPath), (7, Field::Letter)] {
        let mut app = app();
        let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
        ui.tab(n);
        ui.cx.simulate_input("q");
        ui.settle();
        // (The letter field starts with a letter: the typed one joins it.)
        let got = ui.read(|f| f.model().field(field).to_owned());
        assert!(got.contains('q'), "{field:?}: {got:?}");
    }
}

#[test]
fn an_enabled_save_is_the_form_s_last_tab_stop_and_enter_saves() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.with(|f, window, cx| f.type_into(Field::Name, "Demo", window, cx));
    ui.with(|f, window, cx| f.type_into(Field::RootPath, PROJECTS, window, cx));
    ui.tab(21);
    ui.press("enter");
    let events = ui.take_events();
    assert!(
        matches!(events.as_slice(), [FormEvent::Created(_)]),
        "{events:?}"
    );
}

#[test]
fn the_open_model_list_and_the_advanced_boxes_are_in_the_tab_order() {
    let ready = |app: &mut TestAppContext, model_list: bool, sandbox: bool| {
        let mut ui = form(app, FixtureWorkspacesData::demo(), None);
        ui.click("ws-form-advanced");
        if sandbox {
            ui.click("ws-form-sandbox");
        }
        if model_list {
            ui.click("ws-form-model");
        }
        // The clicks left the focus where they were: start from none.
        ui.cx.update(|window, cx| window.blur(cx));
        ui.settle();
        ui.take_events();
        ui
    };
    // WorkspaceForm.tsx:804-820 / ModelPicker.tsx:400-445: the ModelPicker
    // overlay is a deferred dialog after the form's controls (stops 32..=35
    // with Advanced open and Sandbox off; stop 16 is the Model trigger).
    for (n, key, model, open) in [
        (16, "space", "", false),
        (32, "enter", "", false),
        (33, "space", "default", false),
        (34, "enter", "opus", false),
        (35, "space", "haiku", false),
    ] {
        let mut app = app();
        let mut ui = ready(&mut app, true, false);
        // A model that isn't "": "Inherit machine default" clears it.
        ui.with(|f, _, cx| {
            f.act(
                |m| {
                    m.default_model = "sonnet".into();
                    Vec::new()
                },
                cx,
            )
        });
        ui.tab(n);
        ui.press(key);
        let s = form_state(&mut ui);
        let want_model = if n == 16 { "sonnet" } else { model };
        assert_eq!(
            (s.model.as_str(), s.model_list),
            (want_model, open),
            "{key} on tab stop {n}"
        );
    }
    // WorkspaceForm.tsx:551 Advanced, :566-612 four fields, :614 the
    // sandbox box, :676-722 1M, ephemeral, restricted.
    let b = |i: usize| {
        let mut boxes = [false; 6];
        boxes[i] = true;
        boxes
    };
    for (n, key, advanced, boxes) in [
        (19, "space", false, [false; 6]),
        (24, "space", true, b(0)),
        (25, "enter", true, b(3)),
        (26, "space", true, b(4)),
        (27, "enter", true, b(5)),
    ] {
        let mut app = app();
        let mut ui = ready(&mut app, false, false);
        ui.tab(n);
        ui.press(key);
        let s = form_state(&mut ui);
        assert_eq!(
            (s.advanced, s.boxes),
            (advanced, boxes),
            "{key} on tab stop {n}"
        );
    }
    // :630-644: with the sandbox on, "Skip filesystem isolation" follows
    // it.
    let mut app = app();
    let mut ui = ready(&mut app, false, true);
    ui.tab(25);
    ui.press("space");
    assert_eq!(
        form_state(&mut ui).boxes,
        [true, true, false, false, false, false]
    );
}

#[test]
fn tab_reaches_the_menu_s_items_in_the_dom_order_and_enter_or_space_presses_them() {
    let icon_of = |ui: &mut MenuUi| ui.data.workspaces()[0]["icon"].clone();
    // WorkspaceContextMenu.tsx:148 Rename…, :167-186 the colors, :189 Use
    // letter icon, :198 settings, :211 clear, :229 delete.
    let mut rows: Vec<MenuRow> = vec![(
        1,
        "Rename\u{2026}",
        Some(Dialog::Rename),
        json!({"kind": "image"}),
        vec![],
    )];
    for (i, col) in PRESET_COLORS.iter().enumerate() {
        rows.push((
            2 + i,
            "a color",
            None,
            json!({"kind": "letter", "letter": "C", "color": col}),
            vec![MenuEvent::Changed, MenuEvent::Close],
        ));
    }
    let id = || WS_ID.to_owned();
    rows.extend([
        (
            10,
            "Use letter icon",
            None,
            // An image icon has no color: the letter icon takes the first
            // one (so this row and the first color's give the same icon).
            json!({"kind": "letter", "letter": "C", "color": PRESET_COLORS[0]}),
            vec![MenuEvent::Changed, MenuEvent::Close],
        ),
        (
            11,
            "Open settings\u{2026}",
            None,
            json!({"kind": "image"}),
            vec![MenuEvent::OpenSettings(id()), MenuEvent::Close],
        ),
        (
            12,
            "Clear notifications",
            None,
            json!({"kind": "image"}),
            vec![MenuEvent::ClearNotifications(id()), MenuEvent::Close],
        ),
        (
            13,
            "Delete workspace",
            Some(Dialog::ConfirmDelete),
            json!({"kind": "image"}),
            vec![],
        ),
        // And around to the first.
        (
            14,
            "Rename\u{2026} again",
            Some(Dialog::Rename),
            json!({"kind": "image"}),
            vec![],
        ),
    ]);
    for (n, what, dialog, icon, events) in rows {
        let key = if n % 2 == 0 { "space" } else { "enter" };
        let mut app = app();
        let mut ui = menu(&mut app, json!({"kind": "image"}), true, 3);
        ui.tab(n);
        ui.press(key);
        assert_eq!(
            (
                ui.read(|m| m.model().dialog.clone()),
                icon_of(&mut ui),
                ui.take_events()
            ),
            (dialog, icon, events),
            "{key} on tab stop {n} ({what})"
        );
    }
}

#[test]
fn tab_reaches_the_move_prompt_s_buttons_in_the_dom_order() {
    // The frame's Close, then MoveSessionsPrompt.tsx:79-104.
    for (n, key, answer) in [
        (1, "space", MoveAnswer::Cancel),
        (2, "enter", MoveAnswer::Cancel),
        (3, "space", MoveAnswer::Keep),
        (4, "enter", MoveAnswer::Move),
        (4, "space", MoveAnswer::Move),
    ] {
        let mut app = app();
        let (mut ui, answers) = move_prompt(&mut app, Some(3));
        // Which of the two Cancels: the second stop is the footer's.
        ui.tab(n);
        ui.press(key);
        assert_eq!(*answers.lock().unwrap(), [answer], "{key} on tab stop {n}");
    }
}

#[test]
fn tab_reaches_the_welcome_page_s_controls_in_the_dom_order() {
    let community = || WelcomeEvent::Navigate("/community".to_owned());
    // WelcomeSplash.tsx:218-234.
    for (n, key, events) in [
        (1, "enter", vec![WelcomeEvent::CreateWorkspace]),
        (1, "space", vec![WelcomeEvent::CreateWorkspace]),
        (2, "enter", vec![community()]),
        (3, "space", vec![WelcomeEvent::CreateWorkspace]),
    ] {
        let mut app = app();
        let mut ui = welcome(&mut app, true, |_| {});
        ui.tab(n);
        ui.press(key);
        assert_eq!(ui.take_events(), events, "{key} on tab stop {n}");
    }
    // :146-158: the sign-in button comes first.
    for (n, key, phase_after, events) in [
        (1, "space", Phase::Starting, vec![]),
        (2, "enter", Phase::Idle, vec![WelcomeEvent::CreateWorkspace]),
        (3, "space", Phase::Idle, vec![community()]),
    ] {
        let mut app = app();
        let mut ui = welcome(&mut app, false, |d| d.hold_oauth(true));
        ui.tab(n);
        ui.press(key);
        assert_eq!(
            phase(&mut ui),
            (Panel::SignIn, phase_after),
            "{key} on tab stop {n}"
        );
        assert_eq!(ui.take_events(), events, "{key} on tab stop {n}");
    }
}

#[test]
fn the_code_panel_s_controls_follow_its_field() {
    let panel = |app: &mut TestAppContext| {
        let mut ui = welcome(app, false, |d| {
            d.set_oauth_complete(Some(Ok(())));
            d.hold_oauth(true);
        });
        ui.click("welcome-login-btn");
        ui.data.release_oauth();
        ui.settle();
        assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
        ui.with(|w, window, cx| w.type_code("abc#xyz", window, cx));
        ui.take_events();
        ui
    };
    // WelcomeSplash.tsx:175-211: the field has the focus (`autoFocus`),
    // then Confirm, the re-open link, Cancel; then the page's two.
    for (n, key, after, events) in [
        (0, "enter", (Panel::None, Phase::Idle), 0),
        (1, "space", (Panel::None, Phase::Idle), 0),
        (2, "enter", (Panel::Code, Phase::WaitingForCode), 1),
        (3, "space", (Panel::SignIn, Phase::Idle), 0),
        (4, "enter", (Panel::Code, Phase::WaitingForCode), 2),
        (5, "space", (Panel::Code, Phase::WaitingForCode), 3),
    ] {
        let mut app = app();
        let mut ui = panel(&mut app);
        ui.tab(n);
        ui.press(key);
        assert_eq!(phase(&mut ui), after, "{key} on tab stop {n}");
        let got = ui.take_events();
        match events {
            0 => assert_eq!(got, vec![], "{n}"),
            1 => assert!(
                matches!(got.as_slice(), [WelcomeEvent::External(_)]),
                "{n}: {got:?}"
            ),
            2 => assert_eq!(got, vec![WelcomeEvent::CreateWorkspace], "{n}"),
            _ => assert_eq!(
                got,
                vec![WelcomeEvent::Navigate("/community".to_owned())],
                "{n}"
            ),
        }
    }
}

// ---- text fields (U22k4a) and the Tab ring (U22i1) ---------------------------

/// A stop of the Tab ring: its focus, and its text field's role and name
/// when it is one.
type Stop = (FocusHandle, Option<(Role, String)>);

impl<V: 'static, E: Clone> Ui<V, E> {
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
            self.settle();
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

fn named(fields: &[(Role, &str)]) -> Vec<(Role, String)> {
    fields.iter().map(|(r, n)| (*r, (*n).to_owned())).collect()
}

/// The network allow-list sits under a `<div>`, not a `<label>`
/// (WorkspaceForm.tsx:659): its placeholder names it.
const DOMAINS: &str = "api.github.com\nregistry.npmjs.org";

/// The form's fields with Advanced and the sandbox open, in the DOM's
/// order: each named by its `Field`'s `<label>` (WorkspaceForm.tsx:324,
/// :332, :567-601, :723-741); the letter field has neither a label nor a
/// placeholder (:385).
const FORM_FIELDS: [(Role, &str); 11] = [
    (LINE, "Name"),
    (LINE, "Root folder (absolute path)"),
    (LINE, ""),
    (LINE, "Spend cap (USD)"),
    (LINE, "Fallback model"),
    (LINE, "Token budget (soft)"),
    (LINE, "Max turns"),
    (AREA, DOMAINS),
    (AREA, "System prompt append"),
    (AREA, "Plan-mode instructions"),
    (AREA, "Additional directories"),
];

#[test]
fn the_form_s_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    assert_eq!(ui.fields(), named(&FORM_FIELDS[..3]), "Advanced is closed");
    ui.click("ws-form-advanced");
    let without: Vec<_> = FORM_FIELDS
        .iter()
        .filter(|(_, name)| *name != DOMAINS)
        .copied()
        .collect();
    assert_eq!(ui.fields(), named(&without), "no sandbox, no allow-list");
    ui.click("ws-form-sandbox");
    assert_eq!(ui.fields(), named(&FORM_FIELDS));
}

/// The picker's new-folder field (DirectoryPicker.tsx:414-420) and the
/// welcome page's code field (WelcomeSplash.tsx:171-173, a password box) have no label:
/// their placeholders name them.
#[test]
fn the_picker_s_and_the_welcome_page_s_fields_are_named_by_their_placeholders() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
    assert_eq!(ui.fields(), [], "no create row yet");
    ui.click("directory-picker-new-folder");
    assert_eq!(ui.fields(), named(&[(LINE, "Folder name")]));
    let mut app = self::app();
    let mut ui = welcome(&mut app, false, |d| {
        d.set_oauth_complete(Some(Ok(())));
        d.hold_oauth(true);
    });
    assert_eq!(ui.fields(), [], "no code panel yet");
    ui.click("welcome-login-btn");
    ui.data.release_oauth();
    ui.settle();
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    assert_eq!(
        ui.fields(),
        named(&[(
            Role::PasswordInput,
            claudius_workspaces_ui::welcome::CODE_PLACEHOLDER
        )]),
        "a password field"
    );
}

/// Tab and Shift-Tab leave the form's four textareas, as a browser's
/// `<textarea>` (WorkspaceForm.tsx:659, :724, :733, :742): the dialog's
/// whole ring is lapped both ways, through the fields in the DOM's order.
#[test]
fn tab_laps_the_form_s_ring_both_ways_through_its_textareas() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    ui.click("ws-form-sandbox");
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(starting_at(fields_of(&forth), "Name"), FORM_FIELDS);
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    // Neither key wrote into a field.
    let texts = ui.read(|f| {
        [
            Field::SandboxDomains,
            Field::SysAppend,
            Field::PlanInstr,
            Field::AddlDirs,
        ]
        .map(|field| f.model().field(field).to_owned())
    });
    assert_eq!(texts, ["", "", "", ""]);
}

// ---- U22k2e: overlay-body fields follow Tab's focus -------------------------

/// Tab, pressed and released, until what `at` finds has its end at
/// `area`'s end: how many it took. Until then it stays below the area.
fn tab_until_shown<V: 'static, E: Clone>(
    ui: &mut Ui<V, E>,
    area: Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui<V, E>) -> Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        if b.bottom() == area.bottom() {
            return steps;
        }
        assert!(
            b.bottom() > area.bottom(),
            "step {steps}: above the end? b={b:?} area={area:?}"
        );
        assert!(
            steps < 120,
            "never came into view: b={b:?} area={area:?} focused={:?}",
            ui.focused_field()
        );
        ui.press("tab");
        steps += 1;
    }
}

/// The form's single-line `Input` ("Token budget (soft)", under Advanced)
/// is below the overlay frame's fold in a short window: Tab scrolls its
/// frame into `ws-form-body` and gives it the keyboard (U22k2e).
#[test]
fn tab_scrolls_the_form_s_single_line_field_into_the_overlay() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    ui.cx.simulate_resize(size(px(1280.), px(260.)));
    ui.settle();
    let area = ui.cx.debug_bounds("ws-form-body").unwrap();
    let frame =
        |ui: &mut Ui<WorkspaceForm, FormEvent>| ui.cx.debug_bounds("ws-form-task-budget").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("7");
    ui.settle();
    assert_eq!(
        ui.read(|f| f.model().field(Field::TaskBudget).to_owned()),
        "7"
    );
}

/// The form's icon-letter `Input` (drawn by `icon_picker`) scrolls into
/// `ws-form-body` when Tab reaches it in a short window (U22k2e).
#[test]
fn tab_scrolls_the_form_s_letter_field_into_the_overlay() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    let root = ui.read(|f| f.focus_handle().clone());
    ui.cx.update(|window, cx| window.focus(&root, cx));
    ui.cx.simulate_resize(size(px(1280.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("ws-form-body").unwrap();
    let frame = |ui: &mut Ui<WorkspaceForm, FormEvent>| ui.cx.debug_bounds("icon-letter").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("Z");
    ui.settle();
    assert!(
        ui.read(|f| f.model().icon.letter.contains('Z')),
        "the letter field Tab focused"
    );
}

/// The form's multi-line `Textarea` ("Additional directories", under
/// Advanced) scrolls into `ws-form-body` when Tab reaches it (U22k2e).
#[test]
fn tab_scrolls_the_form_s_textarea_into_the_overlay() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    ui.cx.simulate_resize(size(px(1280.), px(260.)));
    ui.settle();
    let area = ui.cx.debug_bounds("ws-form-body").unwrap();
    let frame =
        |ui: &mut Ui<WorkspaceForm, FormEvent>| ui.cx.debug_bounds("ws-form-addl-dirs").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(
        ui.read(|f| f.model().field(Field::AddlDirs).to_owned()),
        "x"
    );
}

/// The directory picker's new-folder `Input` scrolls into `dir-picker-body`
/// when Tab reaches it in a short window (U22k2e).
#[test]
fn tab_scrolls_the_picker_s_new_folder_field_into_the_overlay() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
    ui.click("directory-picker-new-folder");
    // Move focus back to the frame so Tab walks down to the field.
    let root = ui.read(|p| p.focus_handle().clone());
    ui.cx.update(|window, cx| window.focus(&root, cx));
    ui.cx.simulate_resize(size(px(1280.), px(140.)));
    ui.settle();
    let area = ui.cx.debug_bounds("dir-picker-body").unwrap();
    let frame = |ui: &mut Ui<DirectoryPicker, PickerEvent>| {
        ui.cx
            .debug_bounds("directory-picker-new-folder-name")
            .unwrap()
    };
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.read(|p| p.model().new_name.clone()), "x");
}

/// The new-folder name is `<input disabled={createBusy}>`
/// (DirectoryPicker.tsx:429): while the create runs the focused field takes
/// no text, and takes it again once the create settles.
#[test]
fn the_new_folder_name_takes_no_text_while_the_create_runs() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
    // The row opens with its field focused (DirectoryPicker.tsx:275).
    ui.click("directory-picker-new-folder");
    ui.cx.simulate_input("demo");
    ui.settle();
    let name = |ui: &mut PickerUi| ui.read(|p| p.model().new_name.clone());
    assert_eq!(name(&mut ui), "demo");
    let busy = |ui: &mut PickerUi, on: bool| {
        ui.with(|p, _, cx| {
            p.act(
                |m| {
                    m.create_busy = on;
                    Vec::new()
                },
                cx,
            )
        });
        ui.settle();
    };
    busy(&mut ui, true);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(name(&mut ui), "demo", "the disabled field takes no text");
    busy(&mut ui, false);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(name(&mut ui), "demox");
}

/// The disabled new-folder name is out of the Tab order too (T07b2d6f):
/// while the create runs, Tab from the field (the focus it had when the
/// create began) and Shift-Tab back pass it by, and it is a stop again
/// once the create settles.
#[test]
fn the_new_folder_name_leaves_the_tab_order_while_the_create_runs() {
    let mut app = app();
    let mut ui = picker(&mut app, FixtureWorkspacesData::demo(), Some(PROJECTS));
    ui.click("directory-picker-new-folder");
    ui.cx.simulate_input("demo");
    ui.settle();
    let field = ui.focused().expect("the field is focused on open");
    let busy = |ui: &mut PickerUi, on: bool| {
        ui.with(|p, _, cx| {
            p.act(
                |m| {
                    m.create_busy = on;
                    Vec::new()
                },
                cx,
            )
        });
        ui.settle();
    };
    let next = ui.tab_from(&field).expect("a stop after the field");
    assert_eq!(ui.back_tab_from(&next), Some(field.clone()));
    let before = ui.back_tab_from(&field).expect("a stop before the field");

    busy(&mut ui, true);
    let after = ui.tab_from(&field).expect("a stop after the field");
    assert_ne!(after, field);
    assert_eq!(
        ui.back_tab_from(&after),
        Some(before.clone()),
        "Shift-Tab passes the field by"
    );
    assert_eq!(
        ui.tab_from(&before),
        Some(after.clone()),
        "Tab passes it by"
    );

    busy(&mut ui, false);
    assert_eq!(ui.tab_from(&before), Some(field.clone()), "a stop again");
    assert_eq!(ui.tab_from(&field), Some(next));
}

#[test]
fn model_picker_overlay_keyboard_navigation_and_escape() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    // Tab to the Model button (stop 16) and open with Space.
    ui.tab(16);
    ui.press("space");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(true));
    assert_eq!(
        ui.named("model-picker-panel"),
        (
            Some(Role::Dialog),
            Some("Model and effort picker".to_owned())
        )
    );
    // Escape closes the ModelPicker overlay and returns focus to the Model button,
    // without closing the WorkspaceForm.
    ui.press("escape");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(false));
    assert!(!ui.found("model-picker-panel"));
    assert!(ui.take_events().is_empty());
    // Space on the focused Model button re-opens the overlay.
    ui.press("space");
    assert_eq!(ui.find("ws-form-model").expanded(), Some(true));
    // Tab from Model button (16) -> Permission mode (17), Agent (18), Advanced (19),
    // Cancel (20), Inherit (21), Default (22), Opus (23) -> Enter picks Opus.
    ui.tab(7);
    ui.press("enter");
    assert!(!ui.found("model-picker-panel"));
    assert_eq!(ui.read(|f| f.model().default_model.clone()), "opus");

    // A `[1m]`-tagged model still highlights its matching option via `find_model_entry`.
    ui.with(|f, _, cx| {
        f.act(
            |m| {
                m.default_model = "opus[1m]".into();
                Vec::new()
            },
            cx,
        )
    });
    ui.click("ws-form-model");
    assert_eq!(ui.find("ws-form-model-1").selected(), Some(true));
    assert_eq!(ui.find("ws-form-model-inherit").selected(), Some(false));
}

// ---- U22k2d: the remaining workspaces-ui scroll areas follow Tab's focus ----

/// `DirectoryPicker`'s `dir-picker-list` (`overflow-y-auto`): the last folder
/// row, below the fold in a short window, scrolls into `dir-picker-list` when
/// Tab reaches it (U22k2d).
#[test]
fn tab_scrolls_the_picker_s_directory_entry_into_the_list() {
    let mut app = app();
    let data = FixtureWorkspacesData::demo();
    for i in 0..16 {
        data.add_dir(&format!("/Users/demo/folder-{i:02}"));
    }
    let mut ui = picker(&mut app, data, Some("/Users/demo"));
    let root = ui.read(|p| p.focus_handle().clone());
    ui.cx.update(|window, cx| window.focus(&root, cx));
    ui.cx.simulate_resize(size(px(1280.), px(520.)));
    ui.settle();
    let area = ui.cx.debug_bounds("dir-picker-list").unwrap();
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| {
            s.path
                .last()
                .is_some_and(|id| id.starts_with("dir-picker-entry-"))
        })
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("a directory entry");
    let row = |ui: &mut Ui<DirectoryPicker, PickerEvent>| ui.find(&id).bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, row);
    assert!(steps > 0);
}

/// `WelcomeSplash`'s `overflow-y-auto` root: "Open a workspace", below the
/// fold in a short window, scrolls into `welcome-splash` when Tab reaches it
/// and activates on Enter (U22k2d).
#[test]
fn tab_scrolls_the_welcome_splash_control_into_view() {
    let mut app = app();
    let mut ui = welcome(&mut app, false, |_| {});
    // Give the window a focused control above the target (at full height, so
    // nothing scrolls yet), then shrink so "Open a workspace" sits below the fold.
    ui.cx.update(|window, cx| window.focus_next(cx));
    ui.settle();
    ui.cx.simulate_resize(size(px(1280.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("welcome-splash").unwrap();
    let btn = |ui: &mut WelcomeUi| ui.find("welcome-create-workspace").bounds.unwrap();
    assert!(btn(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, btn);
    assert!(steps > 0);
    ui.press("enter");
    assert_eq!(ui.take_events(), [WelcomeEvent::CreateWorkspace]);
}

/// `WelcomeSplash`'s OAuth code `Input` (wrapped in `scroll::field`): below
/// the fold in a short window, Tab scrolls it into `welcome-splash` and gives
/// it the keyboard (U22k2d).
#[test]
fn tab_scrolls_the_welcome_oauth_code_field_into_view() {
    let mut app = app();
    let mut ui = welcome(&mut app, false, |_| {});
    ui.click("welcome-login-btn");
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    // Move focus to the last control (at full height, so nothing scrolls yet)
    // so the next Tab wraps back around to the code input in the short window.
    ui.tab(4);
    ui.cx.simulate_resize(size(px(1280.), px(220.)));
    ui.settle();
    let area = ui.cx.debug_bounds("welcome-splash").unwrap();
    let frame = |ui: &mut WelcomeUi| ui.cx.debug_bounds("welcome-oauth-code").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("abc");
    ui.settle();
    assert_eq!(ui.read(|w| w.model().code.clone()), "abc");
}
