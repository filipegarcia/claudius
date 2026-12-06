//! The dialogs in a headless window (`TestAppContext`, CoreText) over the
//! fixture: the directory picker (the listing, navigation, crumbs, the
//! empty / error / "Loading…" states, New folder, the TCC heads-up, Pick by
//! button and by double-click), the workspace form (typing, the derived
//! letter, the agents, Save disabled / "Saving…", the error, create with a
//! letter and with an image, a failed upload, Browse…, the model list,
//! Advanced, an edit's PATCH), the context menu (its items, rename,
//! colors, the letter switch, delete, settings, a click outside), the
//! welcome page (its steps, the sign-in, the two calls to action) and the
//! move-sessions prompt. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, sample_workspace};
use claudius_workspaces_ui::form::{Field, IconKind};
use claudius_workspaces_ui::move_sessions::MoveSessionsPreview;
use claudius_workspaces_ui::types::WorkspaceInfo;
use claudius_workspaces_ui::view::Colors;
use claudius_workspaces_ui::view::move_sessions::{MoveAnswer, move_sessions_prompt};
use claudius_workspaces_ui::{
    DirectoryPicker, FormEvent, MenuEvent, PickerEvent, WelcomeEvent, WelcomeScreen, WorkspaceForm,
    WorkspaceMenu, WorkspacesData,
};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Render, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowOptions, px, size,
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
    let d: Arc<dyn WorkspacesData> = Arc::new(data.clone());
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| make(d, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    // Tall enough for the form with Advanced open (its body scrolls).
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
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn center(&mut self, selector: &str) -> gpui::Point<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center()
    }

    fn click(&mut self, selector: &str) {
        let at = self.center(selector);
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn double_click(&mut self, selector: &str) {
        let at = self.center(selector);
        // A click, the listing it opens drawn, then the second press.
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
        self.cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
        });
        self.settle();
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

    fn requests(&self) -> Vec<String> {
        self.data.log().into_iter().map(|l| l.request).collect()
    }

    fn body_of(&self, request: &str) -> Value {
        self.data
            .log()
            .into_iter()
            .rev()
            .find(|l| l.request == request)
            .unwrap_or_else(|| panic!("no {request}"))
            .body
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

fn entries(ui: &mut PickerUi) -> Vec<String> {
    ui.read(|p| {
        p.model()
            .data
            .as_ref()
            .map(|d| d.entries.iter().map(|e| e.name.clone()).collect())
            .unwrap_or_default()
    })
}

fn listed(ui: &mut PickerUi) -> String {
    ui.read(|p| p.model().subtitle())
}

#[test]
fn the_picker_lists_home_then_walks_in_and_up() {
    let mut app = app();
    let app = &mut app;
    let mut ui = picker(app, FixtureWorkspacesData::demo(), None);
    assert_eq!(ui.requests(), ["GET /api/fs/dirs?"]);
    assert_eq!(listed(&mut ui), HOME);
    assert_eq!(
        entries(&mut ui),
        ["Desktop", "Documents", "Downloads", "Pictures", "projects"]
    );
    // The macOS folders are marked; the rest are plain rows.
    assert!(ui.drawn("directory-picker-protected-entry-0"));
    assert!(ui.drawn("dir-picker-entry-4"));
    assert!(ui.drawn("dir-picker-path"));
    assert!(!ui.drawn("dir-picker-loading"));
    ui.click("dir-picker-entry-4");
    assert_eq!(listed(&mut ui), "/Users/demo/projects");
    assert_eq!(entries(&mut ui), ["claudius", "notes", "website"]);
    assert_eq!(
        ui.requests().last().unwrap(),
        "GET /api/fs/dirs?path=%2FUsers%2Fdemo%2Fprojects"
    );
    ui.click("dir-picker-entry-0");
    assert_eq!(listed(&mut ui), "/Users/demo/projects/claudius");
    // The crumbs: "/", Users, demo, projects, claudius.
    assert!(ui.drawn("dir-picker-crumb-4"));
    ui.click("dir-picker-crumb-3");
    assert_eq!(listed(&mut ui), "/Users/demo/projects");
    ui.click("dir-picker-up");
    assert_eq!(listed(&mut ui), HOME);
    ui.click("dir-picker-entry-4");
    ui.click("dir-picker-home");
    assert_eq!(listed(&mut ui), HOME);
    assert!(ui.take_events().is_empty());
}

#[test]
fn the_picker_picks_by_button_and_by_double_click() {
    let mut app = app();
    let app = &mut app;
    let mut ui = picker(
        app,
        FixtureWorkspacesData::demo(),
        Some("/Users/demo/projects"),
    );
    assert_eq!(
        ui.requests(),
        ["GET /api/fs/dirs?path=%2FUsers%2Fdemo%2Fprojects"]
    );
    ui.click("dir-picker-pick");
    assert_eq!(
        ui.take_events(),
        [PickerEvent::Pick("/Users/demo/projects".into())]
    );
    // The first click opens the folder (empty: nothing is under the
    // pointer then); the second picks it.
    ui.double_click("dir-picker-entry-2");
    assert_eq!(
        ui.take_events(),
        [PickerEvent::Pick("/Users/demo/projects/website".into())]
    );
    assert_eq!(listed(&mut ui), "/Users/demo/projects/website");
    // A folder with rows: the row the opened listing put under the pointer
    // isn't the one picked.
    ui.click("dir-picker-up");
    ui.click("dir-picker-up");
    ui.double_click("dir-picker-entry-4");
    assert_eq!(listed(&mut ui), "/Users/demo/projects");
    assert_eq!(
        ui.take_events(),
        [PickerEvent::Pick("/Users/demo/projects".into())]
    );
    // A double-click on the list after navigating elsewhere picks nothing.
    ui.click("dir-picker-entry-0");
    ui.click("dir-picker-up");
    let at = ui.center("dir-picker-list");
    ui.cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    ui.cx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
    });
    ui.settle();
    assert!(ui.take_events().is_empty());
    ui.click("dir-picker-cancel");
    assert_eq!(ui.take_events(), [PickerEvent::Cancel]);
}

#[test]
fn a_double_click_whose_folder_shrank_the_panel_only_picks() {
    let mut app = app();
    let app = &mut app;
    // Twelve folders, then the last opened: the panel shrinks to the empty
    // note and the second press lands on the backdrop, which would cancel.
    let data = FixtureWorkspacesData::new("/h");
    for i in 1..=12 {
        data.add_dir(&format!("/h/f{i:02}"));
    }
    let mut ui = picker(app, data, None);
    assert_eq!(entries(&mut ui).len(), 12);
    let at = ui.center("dir-picker-entry-11");
    ui.double_click("dir-picker-entry-11");
    assert_eq!(listed(&mut ui), "/h/f12");
    let panel = ui.cx.debug_bounds("dir-picker").unwrap();
    assert!(!panel.contains(&at), "the press is off the shrunk panel");
    assert_eq!(ui.take_events(), [PickerEvent::Pick("/h/f12".into())]);
}

#[test]
fn the_picker_shows_empty_error_and_the_stuck_refresh() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = picker(app, data.clone(), Some("/Users/demo/projects/notes"));
    assert!(ui.drawn("dir-picker-empty"));
    assert!(!ui.drawn("dir-picker-error"));
    data.fail_list(Some("permission denied"));
    ui.click("dir-picker-up");
    assert!(ui.drawn("dir-picker-error"));
    // The last listing stays.
    assert_eq!(listed(&mut ui), "/Users/demo/projects/notes");
    data.fail_list(None);
    // Refresh on the same target: "Loading…" and no request (the TS's).
    let n = ui.requests().len();
    ui.with(|p, _, cx| p.act(|m| m.load(Some("/Users/demo/projects/notes".into())), cx));
    assert_eq!(listed(&mut ui), "/Users/demo/projects/notes");
    ui.click("dir-picker-refresh");
    assert!(ui.drawn("dir-picker-loading"));
    assert_eq!(ui.requests().len(), n + 1);
}

#[test]
fn new_folder_creates_and_enters_it() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = picker(app, data.clone(), Some("/Users/demo/projects"));
    ui.click("directory-picker-new-folder");
    assert!(ui.drawn("directory-picker-create-row"));
    assert!(ui.drawn("directory-picker-new-folder-name"));
    // An empty name: the Create button is disabled.
    ui.click("dir-picker-create");
    assert!(!ui.requests().iter().any(|r| r == "POST /api/fs/dirs"));
    ui.with(|p, w, cx| p.type_new_name("..", w, cx));
    ui.click("dir-picker-create");
    assert!(ui.drawn("dir-picker-create-error"));
    ui.with(|p, w, cx| p.type_new_name("demo", w, cx));
    assert!(!ui.drawn("dir-picker-create-error"));
    ui.click("dir-picker-create");
    assert_eq!(
        ui.body_of("POST /api/fs/dirs"),
        json!({"parent": "/Users/demo/projects", "name": "demo"})
    );
    assert!(!ui.drawn("directory-picker-create-row"));
    assert_eq!(listed(&mut ui), "/Users/demo/projects/demo");
    assert!(ui.drawn("dir-picker-empty"));
    // An existing name: the server's error under the row.
    ui.click("dir-picker-up");
    ui.click("directory-picker-new-folder");
    ui.with(|p, w, cx| p.type_new_name("demo", w, cx));
    ui.click("dir-picker-create");
    assert!(ui.drawn("dir-picker-create-error"));
    assert_eq!(
        ui.read(|p| p.model().create_error.clone()).as_deref(),
        Some("folder already exists")
    );
    ui.click("dir-picker-create-cancel");
    assert!(!ui.drawn("directory-picker-create-row"));
}

#[test]
fn a_protected_folder_asks_first() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = picker(app, data.clone(), None);
    let n = ui.requests().len();
    ui.click("directory-picker-protected-entry-0");
    assert!(ui.drawn("tcc-heads-up-modal"));
    assert!(ui.drawn("tcc-heads-up-title"));
    // Nothing is read before the answer.
    assert_eq!(ui.requests().len(), n);
    ui.click("tcc-heads-up-cancel");
    assert!(!ui.drawn("tcc-heads-up-modal"));
    assert_eq!(listed(&mut ui), HOME);
    ui.click("directory-picker-protected-entry-0");
    ui.click("tcc-heads-up-continue");
    assert!(!ui.drawn("tcc-heads-up-modal"));
    assert_eq!(
        ui.take_events(),
        [PickerEvent::Acked(vec!["Desktop".into()])]
    );
    assert_eq!(
        ui.requests().last().unwrap(),
        "GET /api/fs/dirs?path=%2FUsers%2Fdemo%2FDesktop&ack=1"
    );
    assert_eq!(listed(&mut ui), "/Users/demo/Desktop");
    // Escape on the heads-up cancels it.
    ui.click("dir-picker-home");
    ui.click("directory-picker-protected-entry-1");
    assert!(ui.drawn("tcc-heads-up-modal"));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("tcc-heads-up-modal"));
    assert_eq!(listed(&mut ui), HOME);
}

#[test]
fn a_stored_acknowledgment_skips_the_heads_up() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui: PickerUi = open(app, data, |d, cx| {
        DirectoryPicker::new(d, None, vec!["Documents".into()], ThemeName::Light, cx)
    });
    ui.click("directory-picker-protected-entry-1");
    assert!(!ui.drawn("tcc-heads-up-modal"));
    assert_eq!(listed(&mut ui), "/Users/demo/Documents");
    assert_eq!(entries(&mut ui), ["thesis"]);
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
fn a_new_workspace_is_named_rooted_and_created() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    assert!(ui.drawn("ws-form"));
    assert!(ui.drawn("ws-form-name"));
    assert!(ui.drawn("ws-form-root"));
    assert!(ui.drawn("icon-swatch"));
    assert!(!ui.drawn("ws-form-sandbox"));
    // Save is disabled while the name and the root are empty.
    ui.click("ws-form-save");
    assert!(ui.requests().is_empty());
    // Typing for real into the name field.
    ui.click("ws-form-name");
    ui.cx.simulate_input("rust port");
    ui.settle();
    assert_eq!(ui.read(|f| f.model().name.clone()), "rust port");
    assert_eq!(ui.read(|f| f.model().icon.letter.clone()), "R");
    ui.with(|f, w, cx| f.type_into(Field::RootPath, "/Users/demo/projects/claudius", w, cx));
    // The root's agents.
    assert_eq!(
        ui.requests(),
        ["GET /api/agents?cwd=%2FUsers%2Fdemo%2Fprojects%2Fclaudius"]
    );
    assert!(ui.drawn("ws-form-agent-2"));
    ui.click("ws-form-agent-2");
    assert_eq!(ui.read(|f| f.model().default_agent.clone()), "reviewer");
    ui.click("ws-form-mode-1");
    assert_eq!(ui.read(|f| f.model().default_mode.clone()), "default");
    ui.click("icon-color-2e9d8f");
    ui.click("ws-form-save");
    assert_eq!(
        ui.body_of("POST /api/workspaces"),
        json!({"name": "rust port", "rootPath": "/Users/demo/projects/claudius",
               "icon": {"kind": "letter", "letter": "R", "color": "#2e9d8f"},
               "defaults": {"permissionMode": "default", "agent": "reviewer"}})
    );
    let ev = ui.take_events();
    let [FormEvent::Created(ws)] = ev.as_slice() else {
        panic!("{ev:?}")
    };
    assert_eq!(ws["name"], json!("rust port"));
    assert_eq!(data.workspaces().len(), 1);
}

#[test]
fn a_refused_create_shows_the_servers_error() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.with(|f, w, cx| {
        f.type_into(Field::Name, "Gone", w, cx);
        f.type_into(Field::RootPath, "/Users/demo/gone", w, cx);
    });
    ui.click("ws-form-save");
    assert!(ui.drawn("ws-form-error"));
    assert_eq!(
        ui.read(|f| f.model().error.clone()).as_deref(),
        Some("rootPath does not exist")
    );
    assert!(!ui.read(|f| f.model().submitting));
    assert!(ui.take_events().is_empty());
    data.fail_create(Some("name taken"));
    ui.with(|f, w, cx| f.type_into(Field::RootPath, "/Users/demo/projects", w, cx));
    ui.click("ws-form-save");
    assert_eq!(
        ui.read(|f| f.model().error.clone()).as_deref(),
        Some("name taken")
    );
    ui.click("ws-form-cancel");
    assert_eq!(ui.take_events(), [FormEvent::Cancel]);
}

#[test]
fn an_image_icon_uploads_after_the_create() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    data.fail_upload(true);
    let mut ui = form(app, data.clone(), None);
    ui.click("icon-kind-image");
    assert!(ui.drawn("icon-empty"));
    assert!(ui.drawn("icon-choose"));
    ui.with(|f, _, cx| f.pick_image(png(), "logo.png", cx));
    assert!(ui.drawn("icon-pending"));
    assert!(ui.drawn("icon-remove"));
    ui.with(|f, w, cx| {
        f.type_into(Field::Name, "Img", w, cx);
        f.type_into(Field::RootPath, "/Users/demo/projects/website", w, cx);
    });
    ui.click("ws-form-save");
    let create = ui.body_of("POST /api/workspaces");
    assert!(create.get("icon").is_none(), "{create}");
    let id = data.workspaces()[0]["id"].as_str().unwrap().to_owned();
    assert!(
        ui.requests()
            .contains(&format!("POST /api/workspaces/{id}/icon"))
    );
    assert_eq!(
        ui.read(|f| f.model().error.clone()).as_deref(),
        Some("workspace saved, but icon upload failed")
    );
    assert!(ui.drawn("ws-form-error"));
    assert!(ui.take_events().is_empty());
    // The retry uploads only.
    data.fail_upload(false);
    ui.click("ws-form-save");
    assert_eq!(
        ui.requests()
            .iter()
            .filter(|r| *r == "POST /api/workspaces")
            .count(),
        1
    );
    assert_eq!(
        ui.body_of(&format!("PATCH /api/workspaces/{id}")),
        json!({"icon": {"kind": "image", "ext": "png"}})
    );
    assert!(matches!(
        ui.take_events().as_slice(),
        [FormEvent::Created(_)]
    ));
    // Remove drops the pending image.
    ui.click("icon-remove");
    assert!(ui.drawn("icon-empty"));
    assert_eq!(ui.read(|f| f.model().icon.kind), IconKind::Image);
}

#[test]
fn browse_opens_the_picker_and_its_pick_fills_the_root() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-browse");
    assert!(ui.drawn("dir-picker-list"));
    ui.click("dir-picker-entry-4");
    ui.click("dir-picker-pick");
    assert!(!ui.drawn("dir-picker-list"));
    assert_eq!(
        ui.read(|f| f.model().root_path.clone()),
        "/Users/demo/projects"
    );
    // The field shows it too.
    let shown = ui.with(|f, _, cx| {
        let _ = cx;
        f.model().field(Field::RootPath).to_owned()
    });
    assert_eq!(shown, "/Users/demo/projects");
    // Acknowledging a TCC category in the picker reaches the host.
    ui.click("ws-form-browse");
    ui.click("dir-picker-home");
    ui.click("directory-picker-protected-entry-0");
    ui.click("tcc-heads-up-continue");
    assert_eq!(ui.take_events(), [FormEvent::Acked(vec!["Desktop".into()])]);
    ui.click("dir-picker-cancel");
    assert!(!ui.drawn("dir-picker-list"));
    assert_eq!(
        ui.read(|f| f.model().root_path.clone()),
        "/Users/demo/projects"
    );
}

#[test]
fn the_model_list_and_advanced() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.click("ws-form-model");
    assert!(ui.drawn("ws-form-model-list"));
    assert_eq!(ui.requests(), ["GET /api/models"]);
    ui.click("ws-form-model-1");
    assert!(!ui.drawn("ws-form-model-list"));
    assert_eq!(ui.read(|f| f.model().model_label().to_owned()), "opus");
    // Read once.
    ui.click("ws-form-model");
    ui.click("ws-form-model-inherit");
    assert_eq!(ui.requests(), ["GET /api/models"]);
    assert_eq!(ui.read(|f| f.model().default_model.clone()), "");
    ui.click("ws-form-advanced");
    assert!(ui.drawn("ws-form-sandbox"));
    assert!(ui.drawn("ws-form-budget"));
    assert!(!ui.drawn("ws-form-sandbox-nofs"));
    ui.click("ws-form-sandbox");
    assert!(ui.drawn("ws-form-sandbox-nofs"));
    assert!(ui.drawn("workspace-sandbox-strict"));
    ui.click("ws-form-sandbox-nofs");
    ui.click("ws-form-sandbox");
    assert!(!ui.drawn("ws-form-sandbox-nofs"));
    assert!(!ui.read(|f| f.model().sandbox_no_fs));
    ui.click("workspace-restricted-mode");
    assert!(ui.read(|f| f.model().restricted));
    ui.click("ws-form-advanced");
    assert!(!ui.drawn("ws-form-sandbox"));
}

#[test]
fn an_edit_patches_and_reports_saved() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut w = sample_workspace(
        "wks_000000000001",
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    w["defaults"] = json!({"model": "opus", "mcpServerIds": ["m"], "maxTurns": 4});
    data.add_workspace(w.clone());
    let mut ui = form(app, data.clone(), Some(w));
    assert_eq!(ui.read(|f| f.model().title()), "Edit Claudius");
    // A saved advanced default opens Advanced.
    assert!(ui.drawn("ws-form-max-turns"));
    ui.with(|f, win, cx| f.type_into(Field::Name, "Claudius 2", win, cx));
    // An edit keeps its letter.
    assert_eq!(ui.read(|f| f.model().icon.letter.clone()), "C");
    ui.click("ws-form-save");
    assert_eq!(
        ui.body_of("PATCH /api/workspaces/wks_000000000001"),
        json!({"name": "Claudius 2", "rootPath": "/Users/demo/projects/claudius",
               "icon": {"kind": "letter", "letter": "C", "color": "#5588dd"},
               "defaults": {"model": "opus", "mcpServerIds": ["m"], "maxTurns": 4}})
    );
    let ev = ui.take_events();
    let [FormEvent::Saved(saved)] = ev.as_slice() else {
        panic!("{ev:?}")
    };
    assert_eq!(saved["id"], json!("wks_000000000001"));
    assert_eq!(data.workspaces()[0]["name"], json!("Claudius 2"));
}

#[test]
fn escape_closes_the_form() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.with(|f, w, cx| f.focus_handle().focus(w, cx));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.take_events(), [FormEvent::Cancel]);
}

// ---- the context menu --------------------------------------------------------------

type MenuUi = Ui<WorkspaceMenu, MenuEvent>;

const WS_ID: &str = "wks_000000000001";

fn menu(app: &mut TestAppContext, icon: Value, active: bool) -> MenuUi {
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
        WorkspaceMenu::new(d, info, (60., 120.), active, 0, ThemeName::Dark, cx)
    })
}

fn letter_icon() -> Value {
    json!({"kind": "letter", "letter": "C", "color": "#5588dd"})
}

#[test]
fn the_menu_lists_its_items() {
    let mut app = app();
    let app = &mut app;
    let mut ui = menu(app, letter_icon(), false);
    assert!(ui.drawn(&format!("workspace-context-menu-{WS_ID}")));
    for s in [
        "ws-menu-rename",
        "ws-menu-color-d97757",
        "ws-menu-color-5588dd",
        "ws-menu-settings",
        "ws-menu-delete",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    // A letter icon has no "Use letter"; no unread, no "Clear".
    assert!(!ui.drawn("ws-menu-letter"));
    assert!(!ui.drawn("ws-menu-clear"));
    let b = ui
        .cx
        .debug_bounds(Box::leak(
            format!("workspace-context-menu-{WS_ID}").into_boxed_str(),
        ))
        .unwrap();
    assert_eq!((b.origin.x, b.origin.y), (px(60.), px(120.)));
}

#[test]
fn rename_patches_the_name() {
    let mut app = app();
    let app = &mut app;
    let mut ui = menu(app, letter_icon(), false);
    ui.click("ws-menu-rename");
    assert!(ui.drawn("ws-menu-rename-prompt"));
    // Cancel keeps the menu open.
    ui.click("ws-menu-rename-cancel");
    assert!(!ui.drawn("ws-menu-rename-prompt"));
    assert!(ui.take_events().is_empty());
    ui.click("ws-menu-rename");
    ui.with(|m, w, cx| m.type_rename("  Renamed ", w, cx));
    ui.click("ws-menu-rename-ok");
    assert_eq!(
        ui.body_of(&format!("PATCH /api/workspaces/{WS_ID}")),
        json!({"name": "Renamed"})
    );
    assert_eq!(ui.take_events(), [MenuEvent::Changed, MenuEvent::Close]);
}

#[test]
fn a_color_patches_the_icon_and_an_image_can_go_back_to_a_letter() {
    let mut app = app();
    let app = &mut app;
    let mut ui = menu(app, letter_icon(), false);
    ui.click("ws-menu-color-2e9d8f");
    assert_eq!(
        ui.body_of(&format!("PATCH /api/workspaces/{WS_ID}")),
        json!({"icon": {"kind": "letter", "letter": "C", "color": "#2e9d8f"}})
    );
    assert_eq!(ui.take_events(), [MenuEvent::Changed, MenuEvent::Close]);
    let mut ui = menu(app, json!({"kind": "image", "ext": "png"}), false);
    assert!(ui.drawn("ws-menu-letter"));
    ui.click("ws-menu-letter");
    assert_eq!(
        ui.body_of(&format!("PATCH /api/workspaces/{WS_ID}")),
        json!({"icon": {"kind": "letter", "letter": "C", "color": "#d97757"}})
    );
}

#[test]
fn delete_asks_then_deletes() {
    let mut app = app();
    let app = &mut app;
    let mut ui = menu(app, letter_icon(), true);
    ui.click("ws-menu-delete");
    assert!(ui.drawn("ws-menu-confirm"));
    ui.click("ws-menu-confirm-cancel");
    assert_eq!(ui.take_events(), [MenuEvent::Close]);
    assert!(!ui.requests().iter().any(|r| r.starts_with("DELETE")));
    ui.click("ws-menu-delete");
    ui.click("ws-menu-confirm-ok");
    assert!(
        ui.requests()
            .contains(&format!("DELETE /api/workspaces/{WS_ID}"))
    );
    assert_eq!(
        ui.take_events(),
        [
            MenuEvent::Deleted {
                id: WS_ID.into(),
                was_active: true
            },
            MenuEvent::Close
        ]
    );
    assert!(ui.data.workspaces().is_empty());
}

#[test]
fn settings_and_a_click_outside() {
    let mut app = app();
    let app = &mut app;
    let mut ui = menu(app, letter_icon(), false);
    ui.click("ws-menu-settings");
    assert_eq!(
        ui.take_events(),
        [MenuEvent::OpenSettings(WS_ID.into()), MenuEvent::Close]
    );
    ui.cx
        .simulate_click(gpui::point(px(900.), px(700.)), Modifiers::none());
    ui.settle();
    assert_eq!(ui.take_events(), [MenuEvent::Close]);
}

// ---- welcome ---------------------------------------------------------------------

type WelcomeUi = Ui<WelcomeScreen, WelcomeEvent>;

fn welcome(app: &mut TestAppContext, accounts: bool) -> WelcomeUi {
    let data = FixtureWorkspacesData::new("/Users/demo");
    data.set_accounts(accounts);
    open(app, data, |d, cx| {
        WelcomeScreen::new(d, ThemeName::Dark, cx)
    })
}

#[test]
fn welcome_with_an_account() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome(app, true);
    assert_eq!(ui.requests(), ["GET /api/accounts"]);
    assert_eq!(ui.read(|w| w.has_accounts()), Some(true));
    assert!(ui.drawn("welcome-title"));
    assert!(ui.drawn("welcome-step-1"));
    assert!(ui.drawn("welcome-step-2"));
    assert!(!ui.drawn("welcome-step-3"));
    assert!(!ui.drawn("welcome-sign-in"));
    ui.click("welcome-create-workspace");
    assert_eq!(ui.take_events(), [WelcomeEvent::CreateWorkspace]);
    ui.click("welcome-community-link");
    assert_eq!(
        ui.take_events(),
        [WelcomeEvent::Navigate("/community".into())]
    );
}

#[test]
fn welcome_without_an_account_asks_to_sign_in_first() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome(app, false);
    assert!(ui.drawn("welcome-step-3"));
    assert!(ui.drawn("welcome-sign-in"));
    ui.click("welcome-login-btn");
    assert_eq!(ui.take_events(), [WelcomeEvent::Navigate("/usage".into())]);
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
            window,
            cx,
        )
    }
}

#[test]
fn the_move_prompt_answers() {
    let mut app = app();
    let app = &mut app;
    let answers = Arc::new(Mutex::new(Vec::new()));
    let sink = answers.clone();
    let mut ui: Ui<MoveHost, ()> = open(app, FixtureWorkspacesData::new("/h"), move |_, _| {
        MoveHost {
            preview: MoveSessionsPreview {
                count: Some(3),
                busy: 1,
                shared_with: vec!["Docs".into()],
                from: "/h/old".into(),
                to: "/h/new".into(),
            },
            answers: sink,
        }
    });
    assert!(ui.drawn("move-sessions-prompt"));
    assert!(ui.drawn("move-sessions-busy"));
    assert!(ui.drawn("move-sessions-shared"));
    ui.click("move-sessions-keep");
    ui.click("move-sessions-confirm");
    ui.click("move-sessions-cancel");
    assert_eq!(
        *answers.lock().unwrap(),
        [MoveAnswer::Keep, MoveAnswer::Move, MoveAnswer::Cancel]
    );
}
