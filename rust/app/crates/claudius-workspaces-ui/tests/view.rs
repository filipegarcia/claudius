//! The dialogs in a headless window (`TestAppContext`, CoreText) over the
//! fixture: the directory picker (the listing, navigation, crumbs, the
//! empty / error / "Loading…" states, New folder, the TCC heads-up, Pick by
//! button and by double-click), the workspace form (typing, the derived
//! letter, the agents, Save disabled / "Saving…", the error, create with a
//! letter and with an image, a failed upload, Browse…, the model list,
//! Advanced, an edit's PATCH), the context menu (its items, rename,
//! colors, the letter switch, delete, settings, a click outside, the clamp
//! by its measured size near the window's edges), the welcome page (its
//! steps, the sign-in in place: start, the page in the browser, the code
//! box, complete, the busy and error states, Cancel; the two calls to
//! action) and the move-sessions prompt. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::fixture::{
    DEMO_FLOW_ID, FIELDS_REQUIRED, FixtureWorkspacesData, sample_workspace,
};
use claudius_workspaces_ui::form::{Field, IconKind, Toggle};
use claudius_workspaces_ui::move_sessions::MoveSessionsPreview;
use claudius_workspaces_ui::types::{ModelOption, WorkspaceInfo};
use claudius_workspaces_ui::view::Colors;
use claudius_workspaces_ui::view::form::FormSelect;
use claudius_workspaces_ui::view::move_sessions::{MoveAnswer, move_sessions_prompt};
use claudius_workspaces_ui::welcome::{OAuthFlow, Panel, Phase};
use claudius_workspaces_ui::{
    DirectoryPicker, FormEvent, MenuEvent, PickerEvent, WelcomeEvent, WelcomeScreen, WorkspaceForm,
    WorkspaceMenu, WorkspacesData,
};
use gpui::{
    AppContext as _, Bounds, Context, Entity, EventEmitter, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Render, TestAppContext, TestDispatcher, VisualTestContext,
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
    let d: Arc<dyn WorkspacesData> = Arc::new(data.clone());
    let (handle, view) = app
        .update(|cx| {
            // The size from the start: the context menu places itself on
            // its first frame.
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
    ui.click("ws-form-agent");
    assert!(ui.drawn("ws-form-agent-2"));
    ui.click("ws-form-agent-2");
    assert_eq!(ui.read(|f| f.model().default_agent.clone()), "reviewer");
    ui.click("ws-form-mode");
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
    assert_eq!(ui.take_events(), [FormEvent::Failed]);
    data.fail_create(Some("name taken"));
    ui.with(|f, w, cx| f.type_into(Field::RootPath, "/Users/demo/projects", w, cx));
    ui.click("ws-form-save");
    assert_eq!(
        ui.read(|f| f.model().error.clone()).as_deref(),
        Some("name taken")
    );
    ui.click("ws-form-cancel");
    assert_eq!(ui.take_events(), [FormEvent::Failed, FormEvent::Cancel]);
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
    assert_eq!(ui.take_events(), [FormEvent::Failed]);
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
fn sandbox_saved_logins_toggles_disables_without_fs_and_saves() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.click("ws-form-advanced");
    assert!(!ui.drawn("workspace-sandbox-saved-logins"));
    ui.click("ws-form-sandbox");
    assert!(ui.drawn("workspace-sandbox-saved-logins"));
    assert!(!ui.read(|f| f.model().toggle(Toggle::SandboxLogins)));

    // Enable saved logins.
    ui.click("workspace-sandbox-saved-logins");
    assert!(ui.read(|f| f.model().toggle(Toggle::SandboxLogins)));

    // Skip filesystem isolation disables saved logins and unchecks it; clicking does nothing.
    ui.click("ws-form-sandbox-nofs");
    assert!(!ui.read(|f| f.model().toggle(Toggle::SandboxLogins)));
    ui.click("workspace-sandbox-saved-logins");
    assert!(!ui.read(|f| f.model().toggle(Toggle::SandboxLogins)));

    // Re-enabling filesystem isolation restores saved logins.
    ui.click("ws-form-sandbox-nofs");
    assert!(ui.read(|f| f.model().toggle(Toggle::SandboxLogins)));

    // Saving sends sandboxAllowSavedLogins: true.
    ui.with(|f, w, cx| {
        f.type_into(Field::Name, "Logins", w, cx);
        f.type_into(Field::RootPath, "/Users/demo/projects/claudius", w, cx);
    });
    ui.click("ws-form-save");
    let created = ui.body_of("POST /api/workspaces");
    assert_eq!(created["defaults"]["sandboxEnabled"], json!(true));
    assert_eq!(created["defaults"]["sandboxAllowSavedLogins"], json!(true));
    assert!(
        created["defaults"]
            .get("sandboxFilesystemDisabled")
            .is_none()
    );
}

#[test]
fn sandbox_new_repositories_toggles_clears_with_sandbox_and_saves() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.click("ws-form-advanced");
    // Nested: only offered while the sandbox is on.
    assert!(!ui.drawn("workspace-sandbox-new-repos"));
    ui.click("ws-form-sandbox");
    assert!(ui.drawn("workspace-sandbox-new-repos"));
    assert!(!ui.read(|f| f.model().toggle(Toggle::SandboxNewRepos)));

    // Enable creating git repositories.
    ui.click("workspace-sandbox-new-repos");
    assert!(ui.read(|f| f.model().toggle(Toggle::SandboxNewRepos)));

    // Turning the sandbox off clears the nested option.
    ui.click("ws-form-sandbox");
    assert!(!ui.drawn("workspace-sandbox-new-repos"));
    ui.click("ws-form-sandbox");
    assert!(ui.drawn("workspace-sandbox-new-repos"));
    assert!(!ui.read(|f| f.model().toggle(Toggle::SandboxNewRepos)));

    // Re-check and save: sends sandboxEnabled and sandboxAllowNewRepositories.
    ui.click("workspace-sandbox-new-repos");
    assert!(ui.read(|f| f.model().toggle(Toggle::SandboxNewRepos)));
    ui.with(|f, w, cx| {
        f.type_into(Field::Name, "NewRepos", w, cx);
        f.type_into(Field::RootPath, "/Users/demo/projects/claudius", w, cx);
    });
    ui.click("ws-form-save");
    let created = ui.body_of("POST /api/workspaces");
    assert_eq!(created["defaults"]["sandboxEnabled"], json!(true));
    assert_eq!(
        created["defaults"]["sandboxAllowNewRepositories"],
        json!(true)
    );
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

/// CC 2.1.354 (`tests/unit/cc-parity-2.1.354-model-repick.test.ts`): a
/// saved `opus[1m]` checks the `opus` row, and clicking that row closes the
/// picker without overwriting the saved spelling (WorkspaceForm's
/// `onRepick`). A row checked only through its `resolvedModel` still picks
/// the alias.
#[test]
fn cc_2_1_354_re_picking_the_current_row_keeps_a_saved_one_m_alias() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut w = sample_workspace(
        "wks_000000000001",
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    w["defaults"] = json!({"model": "opus[1m]"});
    data.add_workspace(w.clone());
    let mut ui = form(app, data.clone(), Some(w));
    ui.click("ws-form-model");
    // `opus[1m]` checks row 1, `opus`.
    ui.click("ws-form-model-1");
    assert!(!ui.drawn("ws-form-model-list"), "a re-pick closes");
    assert_eq!(
        ui.read(|f| f.model().default_model.clone()),
        "opus[1m]",
        "and keeps the saved spelling"
    );
    ui.click("ws-form-save");
    assert_eq!(
        ui.body_of("PATCH /api/workspaces/wks_000000000001")["defaults"],
        json!({"model": "opus[1m]"})
    );

    // A pinned id checks the alias row it resolves to; clicking it picks
    // the alias.
    let mut w = sample_workspace(
        "wks_000000000002",
        "Pinned",
        "/Users/demo/projects/pinned",
        "#5588dd",
    );
    w["defaults"] = json!({"model": "claude-opus-4-6[1m]"});
    data.add_workspace(w.clone());
    let mut ui = form(app, data.clone(), Some(w));
    ui.click("ws-form-model");
    // `claude-opus-4-6[1m]` checks row 1 through its `resolvedModel`.
    ui.click("ws-form-model-1");
    assert!(!ui.drawn("ws-form-model-list"));
    assert_eq!(ui.read(|f| f.model().default_model.clone()), "opus");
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
    menu_at(app, icon, active, (60., 120.))
}

fn menu_at(app: &mut TestAppContext, icon: Value, active: bool, at: (f32, f32)) -> MenuUi {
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
        WorkspaceMenu::new(d, info, at, active, 0, ThemeName::Dark, cx)
    })
}

fn menu_bounds(ui: &mut MenuUi) -> gpui::Bounds<gpui::Pixels> {
    ui.cx
        .debug_bounds(Box::leak(
            format!("workspace-context-menu-{WS_ID}").into_boxed_str(),
        ))
        .unwrap()
}

#[test]
fn the_measured_menu_shows_on_the_next_frame_by_itself() {
    // No `window.refresh()` here: the measurement itself asks for the
    // frame that draws the panel (the first one draws it transparent).
    let app = app();
    let data = FixtureWorkspacesData::demo();
    let w = sample_workspace(
        WS_ID,
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    data.add_workspace(w.clone());
    let info = WorkspaceInfo::from_json(&w).unwrap();
    let d: Arc<dyn WorkspacesData> = Arc::new(data);
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| WorkspaceMenu::new(d, info, (60., 120.), false, 0, ThemeName::Dark, cx))
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).model().measured));
    assert!(cx.read(|cx| view.read(cx).shown()));
}

#[test]
fn the_menu_clamps_by_its_measured_size_near_the_edges() {
    // WorkspaceContextMenu.tsx:84-92 and :296: the 8px gutter, by the drawn
    // rect (not the 240 x 260 estimate). The window is 1280 x 2400.
    let mut app = app();
    let app = &mut app;
    let mut ui = menu_at(app, letter_icon(), false, (1279., 2399.));
    let b = menu_bounds(&mut ui);
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    assert_eq!(w, 240.);
    assert!(h > 100. && h < 260., "a letter icon's menu is shorter: {h}");
    assert_eq!(f32::from(b.origin.x), 1280. - 240. - 8.);
    assert_eq!(f32::from(b.origin.y), (2400. - h - 8.).round());
    assert!(ui.read(|m| m.model().measured));
    // An image icon adds "Use letter icon": measured taller, placed higher.
    let mut ui = menu_at(
        app,
        json!({"kind": "image", "ext": "png"}),
        false,
        (1279., 2399.),
    );
    let b2 = menu_bounds(&mut ui);
    assert!(b2.size.height > b.size.height);
    assert_eq!(
        f32::from(b2.origin.y),
        (2400. - f32::from(b2.size.height) - 8.).round()
    );
    // The top-left corner: the gutter.
    let mut ui = menu_at(app, letter_icon(), false, (2., 3.));
    let b = menu_bounds(&mut ui);
    assert_eq!((b.origin.x, b.origin.y), (px(8.), px(8.)));
    // A resize doesn't move the open menu (the TS has no resize handler).
    let mut ui = menu_at(app, letter_icon(), false, (1279., 2399.));
    let before = menu_bounds(&mut ui).origin;
    ui.cx.simulate_resize(size(px(900.), px(700.)));
    ui.settle();
    assert_eq!(menu_bounds(&mut ui).origin, before);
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
    welcome_over(app, accounts, |_| {})
}

fn welcome_over(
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

const OAUTH: &str = "POST /api/accounts/oauth";

fn phase(ui: &mut WelcomeUi) -> (Panel, Phase) {
    ui.read(|w| (w.model().panel(), w.model().phase()))
}

fn oauth_bodies(ui: &WelcomeUi) -> Vec<Value> {
    ui.data
        .log()
        .into_iter()
        .filter(|l| l.request == OAUTH)
        .map(|l| l.body)
        .collect()
}

fn demo_url() -> String {
    FixtureWorkspacesData::demo_flow().auth_url
}

/// T07b2d2: the title's `tracking-tight` (-0.025em), against Chromium's
/// WelcomeSplash (`rust/scripts/tracking-chromium.test.mjs`): 288.78125 px
/// on one line (303.03 untracked), its box that rounded up and centred, so
/// the text starts where Chromium's does (495.609375 in a 1280 px window).
#[test]
fn the_welcome_title_is_tracked_tight() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome(app, true);
    let title = ui.cx.debug_bounds("welcome-title").expect("the title");
    assert_eq!(
        (f32::from(title.size.width), f32::from(title.size.height)),
        (289., 36.)
    );
    let start = f32::from(title.origin.x) + (289. - 288.78125) / 2.;
    assert!((start - 495.60938).abs() < 0.02, "{start}");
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
    assert!(ui.drawn("welcome-login-btn"));
    assert!(!ui.drawn("welcome-oauth"));
    assert!(!ui.drawn("welcome-login-error"));
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Idle));
}

#[test]
fn sign_in_opens_the_page_then_the_code_box_sends_the_code() {
    // WelcomeSplash.tsx:51-102 over the fixture (the route's checks).
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome(app, false);
    ui.click("welcome-login-btn");
    assert_eq!(oauth_bodies(&ui), [json!({"action": "start"})]);
    // The authorize page, in the browser (the host opens it).
    assert_eq!(ui.take_events(), [WelcomeEvent::External(demo_url())]);
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    assert!(!ui.drawn("welcome-sign-in"));
    for s in [
        "welcome-oauth",
        "welcome-oauth-code",
        "welcome-oauth-confirm",
        "welcome-oauth-reopen",
        "welcome-oauth-cancel",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    // The steps keep the sign-in step.
    assert!(ui.drawn("welcome-step-3"));
    // Confirm is disabled without a code.
    ui.click("welcome-oauth-confirm");
    assert_eq!(oauth_bodies(&ui).len(), 1);
    // "Re-open sign-in page".
    ui.click("welcome-oauth-reopen");
    assert_eq!(ui.take_events(), [WelcomeEvent::External(demo_url())]);
    ui.with(|w, win, cx| w.type_code("  abc123#xyz ", win, cx));
    ui.click("welcome-oauth-confirm");
    // The trimmed code and the empty label (WelcomeSplash.tsx:84), which
    // the route takes (U24a2: it names the account `Claude (<email>)`):
    // signed in, no sign-in step, no panel, no error.
    assert_eq!(
        oauth_bodies(&ui)[1],
        json!({"action": "complete", "flowId": DEMO_FLOW_ID, "code": "abc123#xyz", "label": ""})
    );
    assert_eq!(phase(&mut ui), (Panel::None, Phase::Idle));
    assert_eq!(ui.read(|w| w.has_accounts()), Some(true));
    assert!(!ui.drawn("welcome-login-error"));
    assert!(!ui.drawn("welcome-oauth"));
    assert!(!ui.drawn("welcome-step-3"));
    assert_eq!(ui.read(|w| w.model().error.clone()), None);
    assert!(ui.take_events().is_empty());
}

#[test]
fn a_refused_complete_goes_back_to_sign_in_and_signing_in_again_clears_it() {
    // The route's refusal (`flowId, code, label required`, here for a
    // complete the fixture is told to refuse): back to "Sign in" with its
    // message; the next sign-in clears it and opens a fresh code box.
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome_over(app, false, |d| {
        d.set_oauth_complete(Some(Err(FIELDS_REQUIRED.into())));
    });
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.with(|w, win, cx| w.type_code("abc123#xyz", win, cx));
    ui.click("welcome-oauth-confirm");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Failed));
    assert!(ui.drawn("welcome-login-error"));
    assert!(!ui.drawn("welcome-oauth"));
    assert_eq!(
        ui.read(|w| w.model().error.clone()).as_deref(),
        Some(FIELDS_REQUIRED)
    );
    assert!(ui.take_events().is_empty());
    // Signing in again clears the error.
    ui.click("welcome-login-btn");
    assert!(!ui.drawn("welcome-login-error"));
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    // A fresh, empty code box.
    let view = ui.view.clone();
    let code = ui.cx.read(|cx| view.read(cx).code_text(cx));
    assert_eq!(code.as_deref(), Some(""));
}

#[test]
fn the_sign_in_is_busy_while_its_requests_are_out() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome_over(app, false, |d| {
        d.hold_oauth(true);
        d.set_oauth_complete(Some(Ok(())));
    });
    ui.click("welcome-login-btn");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Starting));
    // Disabled: a second click sends nothing.
    ui.click("welcome-login-btn");
    assert_eq!(oauth_bodies(&ui).len(), 1);
    assert!(ui.take_events().is_empty());
    ui.data.release_oauth();
    ui.settle();
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    assert_eq!(ui.take_events(), [WelcomeEvent::External(demo_url())]);
    ui.data.hold_oauth(true);
    ui.with(|w, win, cx| w.type_code("abc#xyz", win, cx));
    ui.click("welcome-oauth-confirm");
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::Completing));
    // Confirm is disabled while busy.
    ui.click("welcome-oauth-confirm");
    assert_eq!(oauth_bodies(&ui).len(), 2);
    ui.data.release_oauth();
    ui.settle();
    // Signed in: no sign-in step, no panel.
    assert_eq!(phase(&mut ui), (Panel::None, Phase::Idle));
    assert_eq!(ui.read(|w| w.has_accounts()), Some(true));
    assert!(!ui.drawn("welcome-step-3"));
    assert!(!ui.drawn("welcome-sign-in"));
    assert!(!ui.drawn("welcome-oauth"));
}

#[test]
fn enter_in_the_code_box_confirms_and_cancel_starts_over() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome_over(app, false, |d| d.set_oauth_complete(Some(Ok(()))));
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.click("welcome-oauth-cancel");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Idle));
    assert!(ui.take_events().is_empty());
    ui.click("welcome-login-btn");
    // `autoFocus`: typing goes into the code box, Enter confirms.
    ui.cx.simulate_input("abc#xyz");
    ui.settle();
    assert_eq!(ui.read(|w| w.model().code.clone()), "abc#xyz");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(oauth_bodies(&ui).last().unwrap()["code"], json!("abc#xyz"));
    assert_eq!(phase(&mut ui), (Panel::None, Phase::Idle));
}

#[test]
fn a_failed_start_shows_its_message() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome_over(app, false, |d| {
        d.set_oauth_start(Some(Err("Failed to fetch".into())))
    });
    ui.click("welcome-login-btn");
    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Failed));
    assert!(ui.drawn("welcome-login-error"));
    assert!(ui.take_events().is_empty());
    // A start answer without a page: the code box, nothing opened.
    ui.data.set_oauth_start(Some(Ok(OAuthFlow::default())));
    ui.click("welcome-login-btn");
    assert_eq!(phase(&mut ui), (Panel::Code, Phase::WaitingForCode));
    assert!(ui.take_events().is_empty());
}

#[test]
fn an_on_hold_error_renders_the_clickable_appeal_link_and_plain_errors_do_not() {
    use claudius_core::account_oauth::account_on_hold_sign_in_notice;
    use claudius_workspaces_ui::welcome::OAuthError;

    let appeal_url = "https://claude.ai/restricted?ref=TS-01234567-89ab-cdef-0123-456789abcdef";
    let notice = account_on_hold_sign_in_notice(appeal_url);

    let mut app = app();
    let app = &mut app;
    let mut ui = welcome_over(app, false, |d| {
        d.set_oauth_complete(Some(Err(OAuthError::with_appeal(
            notice.clone(),
            appeal_url,
        ))));
    });
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.with(|w, win, cx| w.type_code("abc#xyz", win, cx));
    ui.click("welcome-oauth-confirm");

    assert_eq!(phase(&mut ui), (Panel::SignIn, Phase::Failed));
    assert!(ui.drawn("welcome-login-error"));
    assert!(ui.drawn("account-on-hold-appeal"));
    assert_eq!(ui.read(|w| w.model().error.clone()), Some(notice));
    assert_eq!(
        ui.read(|w| w.model().appeal_url.clone()).as_deref(),
        Some(appeal_url)
    );

    // Clicking the appeal link opens the vetted URL externally.
    ui.click("account-on-hold-appeal");
    assert_eq!(
        ui.take_events(),
        [WelcomeEvent::External(appeal_url.to_owned())]
    );

    // Plain error (no appealUrl) renders welcome-login-error without a link.
    ui.data
        .set_oauth_complete(Some(Err(OAuthError::new("Sign-in failed"))));
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.with(|w, win, cx| w.type_code("abc#xyz", win, cx));
    ui.click("welcome-oauth-confirm");
    assert!(ui.drawn("welcome-login-error"));
    assert!(!ui.drawn("account-on-hold-appeal"));

    // Untrusted appealUrl is rejected by SignInErrorText and renders plain text.
    let untrusted = "https://evil.example/appeal";
    ui.data.set_oauth_complete(Some(Err(OAuthError::with_appeal(
        format!("Visit {untrusted}"),
        untrusted,
    ))));
    ui.click("welcome-login-btn");
    ui.take_events();
    ui.with(|w, win, cx| w.type_code("abc#xyz", win, cx));
    ui.click("welcome-oauth-confirm");
    assert!(ui.drawn("welcome-login-error"));
    assert!(!ui.drawn("account-on-hold-appeal"));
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
    // GF282: a path cut short is whole in its tooltip.
    for (selector, path) in [
        ("move-sessions-from", "/h/old"),
        ("move-sessions-to", "/h/new"),
    ] {
        let at = ui.cx.debug_bounds(selector).unwrap().center();
        ui.cx.simulate_mouse_move(at, None, Modifiers::none());
        ui.settle();
        ui.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        ui.settle();
        assert!(ui.drawn(&format!("tooltip: {path}")), "{selector}");
    }
    ui.click("move-sessions-keep");
    ui.click("move-sessions-confirm");
    ui.click("move-sessions-cancel");
    assert_eq!(
        *answers.lock().unwrap(),
        [MoveAnswer::Keep, MoveAnswer::Move, MoveAnswer::Cancel]
    );
}

#[test]
fn the_mode_and_agent_selects_take_the_browsers_keys() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.with(|f, w, cx| f.type_into(Field::Name, "port", w, cx));
    ui.with(|f, w, cx| f.type_into(Field::RootPath, "/Users/demo/projects/claudius", w, cx));
    let open = |ui: &mut FormUi| ui.read(|f| f.select_open());
    let mode = |ui: &mut FormUi| ui.read(|f| f.model().default_mode.clone());
    let agent = |ui: &mut FormUi| ui.read(|f| f.model().default_agent.clone());
    // A new workspace starts on bypassPermissions (the last option); a
    // press opens the list on it, in the TS's order.
    assert_eq!(mode(&mut ui), "bypassPermissions");
    ui.click("ws-form-mode");
    assert_eq!(open(&mut ui), Some(FormSelect::Mode));
    for i in 0..5 {
        assert!(ui.drawn(&format!("ws-form-mode-{i}")), "{i}");
    }
    // On the Model button's line, 2 px taller than it, as Chromium draws
    // a `<select>` beside a `<button>` with its classes (U21p13n1).
    let trigger = ui.cx.debug_bounds("ws-form-mode").unwrap();
    let model = ui.cx.debug_bounds("ws-form-model").unwrap();
    assert_eq!(
        (trigger.top(), trigger.size.height),
        (model.top(), model.size.height + px(2.))
    );
    // Escape closes the list, not the form.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(open(&mut ui), None);
    assert!(ui.drawn("ws-form"));
    assert!(ui.take_events().is_empty());
    // Down opens it on the last; Down stays there; Up Up Enter picks
    // `acceptEdits`; Home Enter the unset mode.
    ui.cx.simulate_keystrokes("down down up up enter");
    ui.settle();
    assert_eq!(mode(&mut ui), "acceptEdits");
    ui.cx.simulate_keystrokes("space home enter");
    ui.settle();
    assert_eq!(mode(&mut ui), "");
    assert_eq!(open(&mut ui), None);
    // Typing on the closed select picks: `p` is `plan`.
    ui.cx.simulate_keystrokes("p");
    ui.settle();
    assert_eq!(mode(&mut ui), "plan");
    // Enter on it does nothing: the form is no `<form>`.
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert!(!ui.requests().iter().any(|r| r.starts_with("POST")));
    assert!(ui.take_events().is_empty());
    assert_eq!(open(&mut ui), None);
    // The agent: the root's agents after "(default agent)"; a click picks.
    ui.click("ws-form-agent");
    assert_eq!(open(&mut ui), Some(FormSelect::Agent));
    for i in 0..3 {
        assert!(ui.drawn(&format!("ws-form-agent-{i}")), "{i}");
    }
    ui.click("ws-form-agent-1");
    assert_eq!(open(&mut ui), None);
    let first = agent(&mut ui);
    assert!(!first.is_empty());
    // End Enter from the keyboard: the last agent; Home Enter: none.
    ui.with(|f, w, cx| f.focus_select(FormSelect::Agent, w, cx));
    ui.cx.simulate_keystrokes("alt-down end enter");
    ui.settle();
    let last = agent(&mut ui);
    assert!(!last.is_empty() && last != first, "{last}");
    ui.cx.simulate_keystrokes("alt-down home enter");
    ui.settle();
    assert_eq!(agent(&mut ui), "");
    // What was picked is what's saved.
    ui.click("ws-form-agent");
    ui.click("ws-form-agent-1");
    ui.click("ws-form-save");
    assert_eq!(
        ui.body_of("POST /api/workspaces")["defaults"],
        json!({"permissionMode": "plan", "agent": first})
    );
}

/// `cc-parity-2.1.321-default-permission-mode`, test 1: the create form's
/// Permission mode select names its unset option "(auto — Claudius
/// default)" (WorkspaceForm.tsx:524), and no option says "(inherit)". The
/// names are read from the options' accessibility nodes.
#[test]
fn the_unset_mode_option_says_auto_claudius_default() {
    use claudius_a11y::probe;
    probe::enable();
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-mode");
    assert_eq!(ui.read(|f| f.select_open()), Some(FormSelect::Mode));
    let mut names = Vec::new();
    for i in 0.. {
        let id = format!("ws-form-mode-{i}");
        if !ui.drawn(&id) {
            break;
        }
        let name = ui
            .cx
            .update(|window, _| probe::find(window, &id))
            .and_then(|n| n.name().map(str::to_owned))
            .unwrap_or_else(|| panic!("{id} has no name"));
        names.push(name);
    }
    assert_eq!(
        names,
        [
            "(auto \u{2014} Claudius default)",
            "default",
            "acceptEdits",
            "plan",
            "bypassPermissions",
        ]
    );
    assert!(!names.iter().any(|n| n.to_lowercase().contains("inherit")));
    // Picking it leaves the mode unset, and the closed select shows it.
    ui.click("ws-form-mode-0");
    assert_eq!(ui.read(|f| f.select_open()), None);
    assert_eq!(ui.read(|f| f.model().default_mode.clone()), "");
    let shown = ui
        .cx
        .update(|window, _| probe::find(window, "ws-form-mode"))
        .and_then(|n| n.value().map(str::to_owned));
    assert_eq!(shown.as_deref(), Some("(auto \u{2014} Claudius default)"));
}

#[test]
fn model_picker_overlay_selects_clears_and_saves() {
    let mut app = app();
    let app = &mut app;
    let data = FixtureWorkspacesData::demo();
    let mut ui = form(app, data.clone(), None);
    ui.with(|f, w, cx| f.type_into(Field::Name, "Atlas", w, cx));
    ui.with(|f, w, cx| f.type_into(Field::RootPath, "/Users/demo/projects/claudius", w, cx));

    // Open the floating ModelPicker overlay from the Model button.
    assert!(!ui.drawn("model-picker-panel"));
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
    assert!(ui.drawn("ws-form-model-list"));
    assert!(ui.read(|f| f.model().show_model_picker));

    // Selecting a model updates the trigger label, closes the overlay, and saves in defaults.model.
    ui.click("ws-form-model-1");
    assert!(!ui.drawn("model-picker-panel"));
    assert_eq!(ui.read(|f| f.model().default_model.clone()), "opus");
    assert_eq!(ui.read(|f| f.model().model_label().to_owned()), "opus");
    ui.click("ws-form-save");
    assert_eq!(
        ui.body_of("POST /api/workspaces")["defaults"]["model"],
        json!("opus")
    );

    // Editing a workspace with a saved model and clearing via "Inherit machine default" omits defaults.model.
    let mut w = sample_workspace(
        "wks_000000000002",
        "Atlas",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    w["defaults"] = json!({"model": "opus"});
    data.add_workspace(w.clone());
    let mut edit_ui = form(app, data.clone(), Some(w));
    assert_eq!(edit_ui.read(|f| f.model().default_model.clone()), "opus");
    edit_ui.click("ws-form-model");
    assert!(edit_ui.drawn("model-picker-panel"));
    edit_ui.click("ws-form-model-inherit");
    assert!(!edit_ui.drawn("model-picker-panel"));
    assert_eq!(edit_ui.read(|f| f.model().default_model.clone()), "");
    assert_eq!(
        edit_ui.read(|f| f.model().model_label().to_owned()),
        "(inherit machine default)"
    );
    edit_ui.click("ws-form-save");
    assert!(
        edit_ui.body_of("PATCH /api/workspaces/wks_000000000002")["defaults"]
            .get("model")
            .is_none()
    );
}

/// GF102: more than 25 models get a search box.
#[test]
fn a_long_model_list_has_a_search_box() {
    let mut app = app();
    let model = |i: usize| ModelOption {
        value: format!("model-{i}"),
        display_name: format!("Name {i}"),
        resolved_model: Some(format!("claude-full-{i}")),
        description: String::new(),
        supports_effort: false,
        supports_fast_mode: false,
    };
    let data = FixtureWorkspacesData::demo();
    data.set_models((0..25).map(model).collect());
    let mut ui = form(&mut app, data, None);
    ui.click("ws-form-model");
    assert!(ui.drawn("ws-form-model-24"));
    assert!(!ui.drawn("model-picker-search"));

    let data = FixtureWorkspacesData::demo();
    data.set_models((0..26).map(model).collect());
    let mut ui = form(&mut app, data, None);
    for query in ["name 17", "MODEL-17", "full-17"] {
        // Focused and empty each time it opens.
        ui.click("ws-form-model");
        assert!(ui.drawn("model-picker-search"));
        assert!(ui.drawn("ws-form-model-3"));
        ui.cx.simulate_input(query);
        ui.settle();
        assert!(ui.drawn("ws-form-model-17"), "{query}");
        assert!(!ui.drawn("ws-form-model-3"), "{query}");
        assert!(ui.drawn("ws-form-model-inherit"));
        ui.cx.simulate_input("zz");
        ui.settle();
        assert!(ui.drawn("model-picker-no-match"));
        assert!(ui.drawn("ws-form-model-inherit"));
        ui.cx.simulate_keystrokes("escape");
        ui.settle();
        assert!(!ui.drawn("model-picker-panel"));
        assert!(ui.take_events().is_empty());
    }
    // The form still has the keyboard.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.take_events(), [FormEvent::Cancel]);
}

#[test]
fn model_picker_overlay_escape_and_click_outside() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);

    // Open overlay and press Escape: closes ONLY the ModelPicker overlay, not the form.
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("model-picker-panel"));
    assert!(ui.drawn("ws-form"));
    assert!(ui.take_events().is_empty());

    // A second Escape now closes the WorkspaceForm itself.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert_eq!(ui.take_events(), [FormEvent::Cancel]);

    // Clicking outside the overlay closes it without closing the form, and the trigger re-opens it.
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
    ui.click("ws-form-name");
    assert!(!ui.drawn("model-picker-panel"));
    assert!(ui.drawn("ws-form"));
    assert!(ui.take_events().is_empty());
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
}

#[test]
fn model_picker_overlay_error_empty_and_more_models() {
    use claudius_workspaces_ui::types::ProbeOption;

    let mut app = app();
    let app = &mut app;

    // Error state from GET /api/models.
    let err_data = FixtureWorkspacesData::demo();
    err_data.fail_models(Some("API offline"));
    let mut ui = form(app, err_data, None);
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
    assert!(ui.drawn("ws-form-model-error"));
    assert!(!ui.drawn("ws-form-model-list"));

    // Empty state from GET /api/models.
    let empty_data = FixtureWorkspacesData::demo();
    empty_data.set_models(Vec::new());
    let mut ui = form(app, empty_data, None);
    ui.click("ws-form-model");
    assert!(ui.drawn("model-picker-panel"));
    assert!(ui.drawn("model-picker-empty"));
    assert!(!ui.drawn("ws-form-model-list"));

    // "More models" probe: deduplicates main models, disables unavailable ones, picks available ones.
    let data = FixtureWorkspacesData::demo();
    data.set_probe_models(vec![
        ProbeOption {
            value: "opus".into(),
            display_name: "Opus".into(),
            description: String::new(),
            ok: true,
            error: None,
        },
        ProbeOption {
            value: "claude-opus-4-5-20251101".into(),
            display_name: "Opus 4.5 (pinned)".into(),
            description: String::new(),
            ok: true,
            error: None,
        },
        ProbeOption {
            value: "claude-unavailable".into(),
            display_name: "Unavailable".into(),
            description: String::new(),
            ok: false,
            error: Some("Not on your plan".into()),
        },
    ]);
    let mut ui = form(app, data, None);
    ui.click("ws-form-model");
    assert!(ui.drawn("ws-form-model-more"));
    ui.click("ws-form-model-more");
    assert!(ui.requests().contains(&"GET /api/models/probe".to_owned()));
    // "opus" was deduped; index 0 is the pinned available model, index 1 is unavailable.
    assert!(ui.drawn("ws-form-model-probe-0"));
    assert!(ui.drawn("ws-form-model-probe-1"));
    assert!(!ui.drawn("ws-form-model-probe-2"));
    // Clicking the unavailable row does nothing.
    ui.click("ws-form-model-probe-1");
    assert!(ui.drawn("model-picker-panel"));
    assert_eq!(ui.read(|f| f.model().default_model.clone()), "");
    // Clicking the available pinned row picks it and closes the overlay.
    ui.click("ws-form-model-probe-0");
    assert!(!ui.drawn("model-picker-panel"));
    assert_eq!(
        ui.read(|f| f.model().default_model.clone()),
        "claude-opus-4-5-20251101"
    );
}

impl<V: 'static, E: Clone> Ui<V, E> {
    fn height(&mut self, selector: &str) -> f32 {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        f32::from(b.size.height)
    }

    /// A left-button drag from the centre of `selector` by `dy`, in steps.
    fn drag_by(&mut self, selector: &str, dy: f32) {
        let from = self.center(selector);
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        for step in 1..=4 {
            let at = from + gpui::point(px(0.), px(dy * step as f32 / 4.));
            self.cx
                .simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
            self.settle();
        }
        let to = from + gpui::point(px(0.), px(dy));
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        self.settle();
    }
}

/// The form's four textareas: their selectors, their height until a drag
/// (WorkspaceForm.tsx's `rows`, padding and 1 px border; the allow-list's
/// 11 px text has the 4/3 lines of the `text-xs` around it, 14.67 px) and
/// their drawn line height (GPUI's editor lays lines out on whole pixels:
/// 15 px for the allow-list's).
const AREAS: [(Field, &str, f32, f32); 4] = [
    (Field::SandboxDomains, "ws-form-sandbox-domains", 54., 15.),
    (Field::SysAppend, "ws-form-sys-append", 62., 16.),
    (Field::PlanInstr, "ws-form-plan-instr", 62., 16.),
    (Field::AddlDirs, "ws-form-addl-dirs", 46., 16.),
];

fn area_heights(ui: &mut FormUi) -> Vec<f32> {
    AREAS.iter().map(|(_, s, _, _)| ui.height(s)).collect()
}

#[test]
fn the_textareas_corners_drag_their_heights() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    ui.click("ws-form-sandbox");
    let view = ui.view.clone();
    for (field, sel, height, line) in AREAS {
        assert_eq!(ui.height(sel), height, "{sel}");
        assert_eq!(ui.read(|f| f.area_height(field)), height, "{sel}");
        let lh = ui.cx.read(|cx| {
            let i = view.read(cx).area(field).unwrap();
            i.read(cx).line_height().map(f32::from)
        });
        assert_eq!(lh, Some(line), "{sel}");
        // The browser's 15 px resizer, in the box's bottom right (inside
        // its 1 px border).
        let area = ui
            .cx
            .debug_bounds(Box::leak(sel.to_owned().into_boxed_str()))
            .unwrap();
        let corner_sel = format!("{sel}-resize");
        let corner = ui
            .cx
            .debug_bounds(Box::leak(corner_sel.into_boxed_str()))
            .unwrap();
        assert_eq!(f32::from(corner.size.width), 15., "{sel}");
        assert_eq!(f32::from(corner.size.height), 15., "{sel}");
        assert_eq!(
            corner.bottom_right(),
            area.bottom_right() - gpui::point(px(1.), px(1.)),
            "{sel}"
        );
    }
    let before = ui.read(|f| f.model().clone());
    // Down 40, then far up (Chromium's 15 px floor), then down again: only
    // that box moves.
    ui.drag_by("ws-form-sys-append-resize", 40.);
    assert_eq!(area_heights(&mut ui), [54., 102., 62., 46.]);
    ui.drag_by("ws-form-sys-append-resize", -500.);
    assert_eq!(area_heights(&mut ui), [54., 15., 62., 46.]);
    ui.drag_by("ws-form-sys-append-resize", 20.);
    assert_eq!(area_heights(&mut ui), [54., 35., 62., 46.]);
    ui.drag_by("ws-form-addl-dirs-resize", 10.);
    ui.drag_by("ws-form-sandbox-domains-resize", 6.);
    ui.drag_by("ws-form-plan-instr-resize", -7.);
    assert_eq!(area_heights(&mut ui), [60., 35., 55., 56.]);
    // A drag types nothing.
    assert_eq!(ui.read(|f| f.model().clone()), before);
    // Sandbox off and on: a new allow-list, at its own height; the others
    // keep theirs.
    ui.click("ws-form-sandbox");
    ui.click("ws-form-sandbox");
    assert_eq!(area_heights(&mut ui), [54., 35., 55., 56.]);
    // Advanced closed and opened: new textareas.
    ui.drag_by("ws-form-sandbox-domains-resize", 6.);
    ui.click("ws-form-advanced");
    ui.click("ws-form-advanced");
    assert_eq!(area_heights(&mut ui), [54., 62., 62., 46.]);
}

/// The allow-list's `text-[11px]` against Additional directories'
/// `text-xs` (both monospace): the same text, 11/12 as wide.
#[test]
fn the_allow_list_s_text_is_11_px() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.click("ws-form-advanced");
    ui.click("ws-form-sandbox");
    let view = ui.view.clone();
    let width = |ui: &mut FormUi, field: Field, sel: &str| {
        ui.click(sel);
        ui.cx.simulate_input("abcdefghij");
        ui.settle();
        ui.cx.read(|cx| {
            let i = view.read(cx).area(field).unwrap();
            f32::from(i.read(cx).range_to_bounds(&(0..10)).unwrap().size.width)
        })
    };
    let small = width(&mut ui, Field::SandboxDomains, "ws-form-sandbox-domains");
    let xs = width(&mut ui, Field::AddlDirs, "ws-form-addl-dirs");
    assert!(xs > 0., "{xs}");
    assert!((small * 12. - xs * 11.).abs() < 1., "{small} vs {xs}");
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl<V: 'static, E: Clone> Ui<V, E> {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the form's text boxes are the TS's (WorkspaceForm.tsx): the
/// name `px-2 py-1.5 text-sm` (:343-347), 34 px on a 20 px line; the root,
/// the budgets, the fallback model and the turn cap `px-2 py-1.5
/// [font-mono] text-xs` (:352-356, :586-628), 30 px on a 16 px line; the
/// text 9 px in, 7 px down; the icon's letter `w-16 px-2 py-1 font-mono
/// text-xs` (:403-406), 26 px. Not a frame around gpui-component's own
/// bordered 32 px input.
#[test]
fn the_form_s_text_boxes_are_the_ts_s() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    ui.assert_text_box("ws-form-name", 34., 9., 7., 20.);
    ui.assert_text_box("ws-form-root", 30., 9., 7., 16.);
    ui.assert_text_box("icon-letter", 26., 9., 5., 16.);
    ui.click("ws-form-advanced");
    for sel in [
        "ws-form-budget",
        "ws-form-fallback",
        "ws-form-task-budget",
        "ws-form-max-turns",
    ] {
        ui.assert_text_box(sel, 30., 9., 7., 16.);
    }
}

/// U21p13n: the picker's new-folder field is the TS's `rounded-sm px-2 py-1
/// font-mono text-xs` box (DirectoryPicker.tsx:411-430): 26 px, the text
/// 9 px in on a 16 px line 5 px down.
#[test]
fn the_new_folder_field_is_the_ts_s_box() {
    let mut app = app();
    let app = &mut app;
    let mut ui = picker(
        app,
        FixtureWorkspacesData::demo(),
        Some("/Users/demo/projects"),
    );
    ui.click("directory-picker-new-folder");
    ui.assert_text_box("directory-picker-new-folder-name", 26., 9., 5., 16.);
}

/// U21p13n: the sign-in code field is the TS's `px-3 py-1.5 text-sm` box
/// (WelcomeSplash.tsx:181-189): 34 px, the text 13 px in on a 20 px line
/// 7 px down: gpui-component's 32 px box (a 20 px line between `py-1.5`)
/// and the frame's border.
#[test]
fn the_sign_in_code_field_is_the_ts_s_box() {
    let mut app = app();
    let app = &mut app;
    let mut ui = welcome(app, false);
    ui.click("welcome-login-btn");
    ui.assert_text_box("welcome-oauth-code", 34., 13., 7., 20.);
}

/// U21p13n1: the Permission mode and Agent selects are the TS's `px-2
/// py-1.5 text-xs` `<select>`s (WorkspaceForm.tsx:535, :554) as headless
/// Chromium draws them (`rust/scripts/text-inputs-chromium.test.mjs`):
/// 32 px, the text 13 px in on Geist's 16 px `normal` line 8 px down; the
/// mode on the Model button's line, the button 30 px. Not gpui-kit's
/// default line (about 33 px, the text 8 px in) beside a 33.5 px button.
#[test]
fn the_mode_and_agent_selects_are_the_ts_s() {
    let mut app = app();
    let app = &mut app;
    let mut ui = form(app, FixtureWorkspacesData::demo(), None);
    let model = ui.cx.debug_bounds("ws-form-model").unwrap();
    for sel in ["ws-form-mode", "ws-form-agent"] {
        let t = ui.cx.debug_bounds(sel).unwrap();
        let text_sel: &'static str = Box::leak(format!("{sel}-text").into_boxed_str());
        let text = ui.cx.debug_bounds(text_sel).unwrap();
        let at = |v: gpui::Pixels| f32::from(v);
        assert_eq!(
            (
                at(t.size.height),
                at(text.left() - t.left()),
                at(text.top() - t.top()),
                at(text.size.height),
            ),
            (32., 13., 8., 16.),
            "{sel}"
        );
    }
    let mode = ui.cx.debug_bounds("ws-form-mode").unwrap();
    assert_eq!(mode.top(), model.top(), "the mode is on the Model's line");
    // The Model button is `px-2 py-1.5 font-mono text-xs`, 30 px on
    // `text-xs`'s 16 px line (WorkspaceForm.tsx:512), not the page's.
    assert_eq!(f32::from(model.size.height), 30.);
}

/// GF320: a file the create would fail on is refused as it is picked.
#[test]
fn a_file_that_is_no_icon_is_refused() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    ui.with(|f, _, cx| f.pick_image(png(), "logo.png", cx));
    let mut big = png();
    big.resize(2 * 1024 * 1024 + 1, 0);
    for (bytes, why) in [
        (
            b"%PDF-1.7".to_vec(),
            "unsupported image (PNG/JPEG/WebP only)",
        ),
        (big, "image too large (>2MB)"),
    ] {
        ui.with(|f, _, cx| f.pick_image(bytes, "x", cx));
        assert_eq!(ui.read(|f| f.model().error.clone()).as_deref(), Some(why));
        let kept = ui.read(|f| f.model().icon.pending.clone()).expect("kept");
        assert_eq!(kept.name, "logo.png");
    }
}

/// GF583: in a short window the model picker's last row is reached.
#[test]
fn the_model_picker_s_end_is_reached_in_a_short_window() {
    for (w, h) in [(800., 600.), (617., 395.)] {
        let mut app = app();
        let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
        // `Math.max(rect.width, 280)` is 280, in a wide window too.
        let field = ui.cx.debug_bounds("ws-form-model").unwrap();
        assert!(field.size.width <= px(280.), "{field:?}");
        ui.cx.simulate_resize(size(px(w), px(h)));
        ui.settle();
        let wheel = |ui: &mut FormUi, at: gpui::Point<gpui::Pixels>, by: gpui::Pixels| {
            ui.cx.simulate_event(gpui::ScrollEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), -by)),
                ..Default::default()
            });
            ui.settle();
        };
        let body = gpui::point(px(w / 2.), px(h / 2.));
        // The field at the window's middle.
        let field = ui.cx.debug_bounds("ws-form-model").unwrap();
        wheel(&mut ui, body, field.center().y - body.y);
        ui.click("ws-form-model");
        let panel = ui.cx.debug_bounds("model-picker-panel").unwrap();
        assert!(panel.size.height <= px(h * 0.7 + 1.), "{panel:?}");
        wheel(
            &mut ui,
            gpui::point(panel.center().x, panel.top() + px(20.)),
            px(5000.),
        );
        let last = ui.cx.debug_bounds("model-picker-panel").unwrap();
        assert!(last.bottom() <= px(h), "{w}x{h}: {last:?}");
    }
}

/// GF321: a failed model list is asked for again when the picker opens
/// again; a loaded one isn't.
#[test]
fn a_failed_model_list_is_asked_for_again() {
    let mut app = app();
    let data = FixtureWorkspacesData::demo();
    data.fail_models(Some("offline"));
    let mut ui = form(&mut app, data.clone(), None);
    ui.click("ws-form-model");
    assert!(ui.drawn("ws-form-model-error"));
    ui.with(|f, _, cx| f.close_model_picker(cx));
    data.fail_models(None);
    ui.click("ws-form-model");
    assert!(!ui.drawn("ws-form-model-error"));
    assert!(ui.drawn("ws-form-model-list"));
    ui.with(|f, _, cx| f.close_model_picker(cx));
    data.fail_models(Some("offline"));
    ui.click("ws-form-model");
    assert!(ui.drawn("ws-form-model-list"), "read once");
}

/// GF323: the letter box shows the two characters it keeps.
#[test]
fn the_letter_box_shows_what_it_keeps() {
    let mut app = app();
    let mut ui = form(&mut app, FixtureWorkspacesData::demo(), None);
    for (typed, kept) in [("abc", "ab"), ("a\u{1F600}", "a"), ("xy", "xy")] {
        ui.with(|f, w, cx| f.type_into(Field::Letter, typed, w, cx));
        assert_eq!(ui.read(|f| f.model().icon.letter.clone()), kept);
        let shown = ui.with(|f, _, cx| f.line_text(Field::Letter, cx));
        assert_eq!(shown.as_deref(), Some(kept), "{typed:?}");
    }
}
