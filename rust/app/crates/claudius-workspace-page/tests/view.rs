//! The page in a headless window (`TestAppContext`, CoreText) over the
//! fixture: "No active workspace.", the sections and their fields, the
//! search and its Clear, Save disabled / enabled / "Saved." / an error,
//! the move-sessions prompt's three answers, Browse…, the mode radios,
//! the notification kinds and their mark-read calls, the image upload, the
//! pattern error and preview, Delete with its confirm, the Chat link,
//! leaving the route, another workspace's page starting over (U21p6b1), a
//! page the route left running its save or delete on off screen
//! (U21p6b2) until a switch (U21p6b3) or a document load (U21p6b4) stops
//! it. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_workspace_page::fixture::{DEMO_ID, FixtureWorkspacePageData, demo_workspace};
use claudius_workspace_page::page::{Field, MoveReply};
use claudius_workspace_page::{PageEvent, RouteInfo, WorkspacePageData, WorkspaceScreen};
use claudius_workspaces_ui::form::IconKind;
use claudius_workspaces_ui::move_sessions::PreviewCounts;
use claudius_workspaces_ui::view::move_sessions::MoveAnswer;
use gpui::{
    AppContext as _, Context, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Ui {
    view: Entity<WorkspaceScreen>,
    data: FixtureWorkspacePageData,
    events: Arc<Mutex<Vec<PageEvent>>>,
    cx: VisualTestContext,
    /// The app's selected workspace, as [`Ui::sync`] last told the screen.
    selected: Option<String>,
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

fn open(app: &mut TestAppContext, data: FixtureWorkspacePageData) -> Ui {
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
        selected: None,
    };
    ui.resync();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                gpui_kit::base::test_support::begin_frame(window);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    /// The host's frame: the route's workspace as the store holds it now.
    fn resync(&mut self) {
        let ws = self.data.workspace(DEMO_ID);
        self.sync(Some(RouteInfo {
            workspace: ws,
            ..Default::default()
        }));
    }

    /// The host's frame: `info` on the route, `None` off it. The app's
    /// selection is the workspace the route shows; it stays on the page's
    /// workspace off the route (a plain leave) and while the list loads,
    /// as the shell's does.
    fn sync(&mut self, info: Option<RouteInfo>) {
        let view = self.view.clone();
        let shown = self
            .cx
            .read(|cx| view.read(cx).page().hydrated_for().map(str::to_owned));
        if let Some(id) = info.as_ref().and_then(id_of).or(shown) {
            self.selected = Some(id);
        }
        let selected = self.selected.clone();
        self.cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.sync(info, selected.as_deref(), ThemeName::Dark, cx)
            });
        });
        self.settle();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn drawn_texts(&mut self, selector: &str) -> Vec<String> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let within = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|t| t.visible() && !t.is_alternative())
                .filter(|t| within.contains(&t.bounds().center()))
                .map(|t| t.text().to_owned())
                .collect()
        })
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let at = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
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

    fn shown(&mut self, field: Field) -> String {
        let view = self.view.clone();
        self.cx
            .read(|cx| view.read(cx).field_value(field, cx))
            .unwrap_or_default()
    }

    fn take_events(&mut self) -> Vec<PageEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    /// The workspace requests (U24's log).
    fn ws_requests(&self) -> Vec<String> {
        self.data.ws.log().into_iter().map(|l| l.request).collect()
    }

    fn last_patch(&self) -> Value {
        self.data
            .ws
            .log()
            .into_iter()
            .rev()
            .find(|l| l.request == format!("PATCH /api/workspaces/{DEMO_ID}"))
            .expect("a PATCH")
            .body
    }

    fn page_requests(&self) -> Vec<(String, Value)> {
        self.data.log()
    }
}

/// The id of the workspace a route shows.
fn id_of(info: &RouteInfo) -> Option<String> {
    info.workspace.as_ref()?["id"].as_str().map(str::to_owned)
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn demo(app: &mut TestAppContext) -> Ui {
    open(app, FixtureWorkspacePageData::demo())
}

#[test]
fn no_workspace_says_so() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.sync(Some(RouteInfo::default()));
    assert!(ui.drawn("ws-page-empty"));
    assert!(!ui.drawn("ws-page-search"));
    assert!(!ui.drawn("workspace-save"));
    assert!(!ui.drawn("ws-page-section-identity"));
}

#[test]
fn the_sections_and_their_fields() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    for s in [
        "ws-page-name",
        "ws-page-search",
        "ws-page-section-identity",
        "ws-page-section-defaults",
        "ws-page-section-commit",
        "ws-page-section-notify",
        "ws-page-browse",
        "ws-page-delete",
        "icon-swatch",
        "icon-color-5588dd",
        "ws-page-mode-unset",
        "ws-page-mode-acceptEdits",
        "ws-page-mode-dontAsk",
        "ws-page-click-jump",
        "ws-page-click-dismiss",
        "ws-page-kind-permission_request",
        "ws-page-kind-session_error",
        "ws-page-prefix-preview",
        "workspace-save",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    assert!(!ui.drawn("ws-page-empty"));
    assert!(!ui.drawn("ws-page-search-clear"));
    assert!(!ui.drawn("ws-page-saved"));
    assert!(!ui.drawn("ws-page-error"));
    assert!(!ui.drawn("ws-page-pattern-error"));
    assert_eq!(ui.shown(Field::Name), "Claudius");
    assert_eq!(ui.shown(Field::Root), "/Users/demo/projects/claudius");
    assert_eq!(ui.shown(Field::Model), "claude-opus-4-7");
    assert_eq!(ui.shown(Field::Pattern), "{type}/{id}-{rest}");
    assert_eq!(ui.shown(Field::Template), "{type} #{id} - ");
    assert_eq!(ui.shown(Field::Letter), "C");
    assert!(ui.read(|v| v.page().save_disabled()));
    // A click on the disabled Save does nothing.
    ui.click("workspace-save");
    assert!(ui.ws_requests().is_empty());
}

#[test]
fn the_search_filters_and_clears() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.type_into(Field::Search, "icon");
    assert!(ui.drawn("ws-page-section-identity"));
    assert!(!ui.drawn("ws-page-section-defaults"));
    assert!(!ui.drawn("ws-page-section-commit"));
    assert!(!ui.drawn("ws-page-section-notify"));
    assert!(ui.drawn("ws-page-search-clear"));
    ui.type_into(Field::Search, "nothing here");
    assert!(ui.drawn("ws-page-no-matches"));
    assert!(!ui.drawn("ws-page-section-identity"));
    ui.click("ws-page-search-clear");
    assert_eq!(ui.shown(Field::Search), "");
    assert!(!ui.drawn("ws-page-no-matches"));
    assert!(!ui.drawn("ws-page-search-clear"));
    assert!(ui.drawn("ws-page-section-notify"));
}

#[test]
fn save_patches_then_shows_saved() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.type_into(Field::Name, "Claudius 2");
    ui.click("ws-page-mode-plan");
    assert_eq!(ui.read(|v| v.page().mode.clone()), "plan");
    ui.type_into(Field::Model, "  ");
    assert!(!ui.read(|v| v.page().save_disabled()));
    ui.click("workspace-save");
    let patch = ui.last_patch();
    assert_eq!(patch["name"], "Claudius 2");
    assert_eq!(patch["defaults"]["permissionMode"], "plan");
    assert!(patch["defaults"].get("model").is_none());
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    // Not dirty once the list holds the save.
    ui.resync();
    assert!(ui.drawn("ws-page-saved"));
    assert!(ui.read(|v| v.page().save_disabled()));
    // The form kept its own text (no re-hydrate for the same workspace).
    assert_eq!(ui.shown(Field::Name), "Claudius 2");
    ui.type_into(Field::Name, "Claudius 3");
    assert!(!ui.drawn("ws-page-saved"));
}

#[test]
fn a_failed_save_shows_the_error() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    // The store lost the workspace: the PATCH answers not ok.
    let ws = ui.data.workspace(DEMO_ID);
    // (The fixture's DELETE lands as it's called.)
    drop(claudius_workspaces_ui::WorkspacesData::remove(
        &ui.data.ws,
        DEMO_ID,
    ));
    ui.sync(Some(RouteInfo {
        workspace: ws,
        ..Default::default()
    }));
    ui.type_into(Field::Name, "X");
    ui.click("workspace-save");
    assert!(ui.drawn("ws-page-error"));
    assert_eq!(
        ui.read(|v| v.page().error.clone()).as_deref(),
        Some("Save failed.")
    );
    assert!(ui.take_events().is_empty());
    // An empty name never reaches the store.
    ui.type_into(Field::Name, "  ");
    ui.click("workspace-save");
    assert_eq!(
        ui.read(|v| v.page().error.clone()).as_deref(),
        Some("Name is required.")
    );
}

#[test]
fn a_new_root_asks_and_moves_the_sessions() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.data.ws.add_dir("/Users/demo/projects/claudius-next");
    ui.type_into(Field::Root, "/Users/demo/projects/claudius-next");
    ui.click("workspace-save");
    assert!(
        ui.ws_requests()
            .contains(&format!("GET /api/workspaces/{DEMO_ID}/move-sessions"))
    );
    assert!(ui.drawn("move-sessions-prompt"));
    assert!(!ui.read(|v| v.page().saving));
    ui.click("move-sessions-confirm");
    assert!(!ui.drawn("move-sessions-prompt"));
    let reqs = ui.page_requests();
    assert_eq!(
        reqs[0],
        (
            format!("POST /api/workspaces/{DEMO_ID}/move-sessions"),
            json!({"to": "/Users/demo/projects/claudius-next"})
        )
    );
    assert_eq!(
        ui.last_patch()["rootPath"],
        "/Users/demo/projects/claudius-next"
    );
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    assert_eq!(ui.read(|v| v.page().saved_tick), 1);
}

#[test]
fn dont_move_and_cancel() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    ui.click("move-sessions-cancel");
    assert!(!ui.drawn("move-sessions-prompt"));
    assert!(!ui.ws_requests().iter().any(|r| r.starts_with("PATCH")));
    ui.click("workspace-save");
    ui.click("move-sessions-keep");
    assert!(ui.page_requests().is_empty(), "no move");
    assert_eq!(ui.last_patch()["rootPath"], "/Users/demo/projects/website");
}

#[test]
fn a_refused_move_shows_its_error() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.data.set_move_answer(Some(MoveReply::Answered {
        ok: false,
        status: 409,
        body: json!({"error": "1 chat is still working in this workspace. Wait for it to finish (or stop it), then save again."}),
    }));
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    ui.click("move-sessions-confirm");
    assert!(ui.drawn("ws-page-error"));
    assert!(!ui.ws_requests().iter().any(|r| r.starts_with("PATCH")));
    assert!(
        ui.read(|v| v.page().error.clone())
            .unwrap()
            .starts_with("1 chat is still working")
    );
}

#[test]
fn browse_picks_the_root() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.click("ws-page-browse");
    assert!(ui.read(|v| v.picker().is_some()));
    assert!(
        ui.ws_requests()
            .iter()
            .any(|r| r.starts_with("GET /api/fs/dirs?path=%2FUsers%2Fdemo%2Fprojects%2Fclaudius"))
    );
    // Into `app`, then Pick: the root field takes it.
    ui.click("dir-picker-entry-0");
    ui.click("dir-picker-pick");
    assert!(ui.read(|v| v.picker().is_none()));
    assert_eq!(ui.shown(Field::Root), "/Users/demo/projects/claudius/app");
    assert!(ui.read(|v| v.page().dirty()));
    ui.click("ws-page-browse");
    ui.click("dir-picker-cancel");
    assert!(ui.read(|v| v.picker().is_none()));
    assert!(!ui.read(|v| v.page().show_picker));
}

/// `cc-parity-2.1.353-notification-previews`: "Show previews in
/// notifications" is a checkbox, on by default (:38-40), named by its
/// label's text (:41-43); turning it off enables Save (:46-51) and the save
/// carries `showPreviews: false` (:59-64). The hydrate is in `rules.rs`.
#[test]
fn cc_parity_2_1_353_notification_previews() {
    probe::enable();
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    let node = ui
        .cx
        .update(|window, _| probe::find(window, "notify-show-previews"))
        .expect("the previews toggle is drawn");
    assert_eq!(node.role(), Some(Role::CheckBox));
    assert_eq!(node.toggled(), Some(Toggled::True));
    assert!(node.name().is_some_and(|n| {
        n.starts_with("Show previews in notifications ")
            && n.contains("the session name and the start of Claude's reply")
    }));
    assert!(ui.drawn("notify-show-previews"));
    assert!(!ui.read(|v| v.page().dirty()));
    ui.click("notify-show-previews");
    assert!(!ui.read(|v| v.page().notify_show_previews));
    assert!(ui.read(|v| v.page().dirty()));
    ui.click("workspace-save");
    assert_eq!(
        ui.last_patch()["defaults"]["notifications"]["showPreviews"],
        false
    );
}

#[test]
fn kinds_turned_off_are_marked_read() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.click("ws-page-kind-session_idle");
    ui.click("ws-page-kind-session_error");
    ui.click("ws-page-click-dismiss");
    ui.click("ws-page-notify-enabled");
    ui.click("workspace-save");
    let n = &ui.last_patch()["defaults"]["notifications"];
    assert_eq!(n["enabled"], false);
    assert_eq!(n["onClick"], "dismiss");
    assert_eq!(
        n["enabledKinds"],
        json!([
            "permission_request",
            "ask_user_question",
            "plan_approval_request",
            "scheduled_run_finished"
        ])
    );
    let reads: Vec<Value> = ui.page_requests().into_iter().map(|(_, b)| b).collect();
    assert_eq!(
        reads,
        vec![
            json!({"workspaceId": DEMO_ID, "kind": "session_idle"}),
            json!({"workspaceId": DEMO_ID, "kind": "session_error"}),
        ]
    );
}

#[test]
fn the_commit_prefix_fields() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.type_into(Field::Pattern, "{a}/{a}");
    assert!(ui.drawn("ws-page-pattern-error"));
    ui.type_into(Field::Pattern, "{type}/{id}-{rest}");
    assert!(!ui.drawn("ws-page-pattern-error"));
    ui.type_into(Field::Sample, "fix/12-crash");
    assert_eq!(
        ui.read(|v| v.page().prefix_preview()),
        claudius_workspace_page::page::PrefixPreview::Prefix("fix #12 - ".into())
    );
    ui.click("ws-page-prefix-enabled");
    ui.click("workspace-save");
    assert_eq!(
        ui.last_patch()["commitPrefix"],
        json!({"enabled": false, "branchPattern": "{type}/{id}-{rest}", "template": "{type} #{id} - "})
    );
}

#[test]
fn the_icon_letter_colors_and_image() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.type_into(Field::Letter, "XYZ");
    assert_eq!(ui.shown(Field::Letter), "XY");
    ui.click("icon-color-cc5577");
    ui.click("workspace-save");
    assert_eq!(
        ui.last_patch()["icon"],
        json!({"kind": "letter", "letter": "XY", "color": "#cc5577"})
    );
    // An image: the preview, then the upload after the PATCH.
    ui.click("icon-kind-image");
    assert!(ui.drawn("icon-empty"));
    ui.with(move |v, _, cx| v.pick_image(png(), "logo.png", cx));
    assert!(ui.drawn("icon-pending"));
    ui.click("workspace-save");
    assert!(
        ui.ws_requests()
            .contains(&format!("POST /api/workspaces/{DEMO_ID}/icon"))
    );
    assert!(ui.read(|v| v.page().icon.pending.is_none()));
    assert_eq!(ui.read(|v| v.page().icon.kind), IconKind::Image);
    // The pending preview's ✕.
    ui.with(|v, _, cx| v.pick_image(png(), "a.png", cx));
    assert!(ui.drawn("icon-pending"));
    ui.click("icon-remove");
    assert!(ui.read(|v| v.page().icon.pending.is_none()));
}

#[test]
fn delete_confirms_then_leaves() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.click("ws-page-delete");
    assert!(ui.drawn("ws-page-confirm"));
    ui.click("ws-page-confirm-cancel");
    assert!(!ui.drawn("ws-page-confirm"));
    assert!(!ui.ws_requests().iter().any(|r| r.starts_with("DELETE")));
    ui.click("ws-page-delete");
    ui.click("ws-page-confirm-ok");
    assert!(
        ui.ws_requests()
            .contains(&format!("DELETE /api/workspaces/{DEMO_ID}"))
    );
    assert_eq!(ui.take_events(), vec![PageEvent::Deleted]);
    // Deleting it again fails: "Delete failed."
    ui.click("ws-page-delete");
    ui.click("ws-page-confirm-ok");
    assert_eq!(
        ui.read(|v| v.page().error.clone()).as_deref(),
        Some("Delete failed.")
    );
    assert!(ui.take_events().is_empty());
}

#[test]
fn the_chat_link_and_leaving_the_route() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.click("ws-page-chat");
    assert_eq!(ui.take_events(), vec![PageEvent::Navigate("/".into())]);
    ui.type_into(Field::Name, "Unsaved");
    ui.sync(None);
    assert!(ui.read(|v| v.page().active.is_none()));
    ui.resync();
    // Back on the route: hydrated afresh.
    assert_eq!(ui.shown(Field::Name), "Claudius");
    assert!(ui.read(|v| v.page().save_disabled()));
}

/// Coming back to the route, or another workspace's page, opens the body
/// at the top, as the browser's new page (page.tsx:423; the TS's
/// workspace switch loads a new document, useWorkspaces.ts:157-181),
/// though the screen's scroll handle outlives the page it scrolled
/// (U21p6b). The host's frames of the shown page keep the reader's
/// offset.
#[test]
fn coming_back_to_the_page_opens_its_body_at_the_top() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.cx.simulate_resize(size(px(1280.), px(500.)));
    ui.settle();
    let top = |ui: &mut Ui| {
        ui.cx
            .debug_bounds("ws-page-section-identity")
            .unwrap()
            .origin
            .y
    };
    let scroll = |ui: &mut Ui, y: f32| ui.with(move |v, _, _| v.scroll_to(y));
    let at_top = top(&mut ui);

    // The shown page, scrolled: the host's frames keep the offset.
    scroll(&mut ui, 300.);
    ui.resync();
    ui.resync();
    assert_eq!(top(&mut ui), at_top - px(300.));

    // Leave, then come back: a new page, at the top. The host draws the
    // page on its route only (a frame of the unmounted, empty page would
    // clamp the offset by itself), so none is drawn in between.
    let view = ui.view.clone();
    let ws = ui.data.workspace(DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
            assert!(v.page().active.is_none());
            let route = RouteInfo {
                workspace: ws,
                ..Default::default()
            };
            v.sync(Some(route), Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(top(&mut ui), at_top);

    // Another workspace's page: a new page too.
    scroll(&mut ui, 300.);
    let mut other = demo_workspace();
    other["id"] = json!("wks_00000000d2b1");
    other["name"] = json!("Other");
    let other = || {
        Some(RouteInfo {
            workspace: Some(other.clone()),
            ..Default::default()
        })
    };
    ui.sync(other());
    assert_eq!(ui.shown(Field::Name), "Other");
    assert_eq!(top(&mut ui), at_top);

    // It scrolls, and its frames keep the offset.
    scroll(&mut ui, 300.);
    ui.sync(other());
    assert_eq!(top(&mut ui), at_top - px(300.));
}

/// A second workspace in the demo store: "Other", on a folder of its own.
const OTHER_ID: &str = "wks_00000000d2b1";
const OTHER_ROOT: &str = "/Users/demo/projects/other";

fn add_other(ui: &mut Ui) {
    let mut w = demo_workspace();
    w["id"] = json!(OTHER_ID);
    w["name"] = json!("Other");
    w["rootPath"] = json!(OTHER_ROOT);
    ui.data.ws.add_workspace(w);
    ui.data.ws.add_dir(OTHER_ROOT);
}

/// The host's frame on `/<id>/workspace`: the workspace as the store holds
/// it now.
fn route(ui: &Ui, id: &str) -> Option<RouteInfo> {
    Some(RouteInfo {
        workspace: ui.data.workspace(id),
        ..Default::default()
    })
}

/// GF202: the dialog doesn't block the window.
#[test]
fn a_picture_chosen_for_one_workspace_isnt_another_s() {
    let app = &mut app();
    let mut ui = demo(app);
    add_other(&mut ui);
    let logo = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("gf202-logo.png");
    std::fs::write(&logo, png()).unwrap();
    ui.click("icon-kind-image");
    ui.click("icon-choose");
    // By way of another page, which leaves nothing asked.
    ui.sync(None);
    ui.sync(route(&ui, OTHER_ID));
    let at = logo.clone();
    ui.cx.simulate_path_prompt_response(move |_| Some(vec![at]));
    ui.settle();
    assert!(ui.read(|v| v.page().icon.pending.is_none()));
    ui.click("icon-kind-image");
    ui.click("icon-choose");
    ui.cx
        .simulate_path_prompt_response(move |_| Some(vec![logo]));
    ui.settle();
    assert!(ui.drawn("icon-pending"));
}

/// Another workspace's page starts over (U21p6b1), as leaving the route and
/// a new mount would: the TS's switch loads a new document (`select`,
/// useWorkspaces.ts:157-181), whose page has none of the old one's state
/// (page.tsx:68-91). The search, "Saved.", the error, the sample branch
/// and the delete confirm go; then the move prompt, the picker and a
/// picked image; the form hydrates from the new workspace. The same
/// workspace's re-reads (a save's) keep every one, and so does a frame
/// while the list loads; one between two workspaces doesn't hide the
/// switch.
#[test]
fn another_workspace_s_page_starts_over() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    add_other(&mut ui);
    let claudius = "/Users/demo/projects/claudius";

    // On claudius: "Saved." (a save the list holds), an error (a refused
    // move, the root then typed back), the sample branch, the search, and
    // the delete confirm (its button is under the search: pressed as it
    // would be).
    ui.type_into(Field::Model, "claude-sonnet-4-6");
    ui.click("workspace-save");
    ui.resync();
    assert!(ui.drawn("ws-page-saved"));
    ui.data.set_move_answer(Some(MoveReply::Answered {
        ok: false,
        status: 409,
        body: json!({"error": "1 chat is still working in this workspace."}),
    }));
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    ui.click("move-sessions-confirm");
    ui.type_into(Field::Root, claudius);
    ui.type_into(Field::Sample, "fix/12-crash");
    ui.type_into(Field::Search, "commit");
    ui.with(|v, _, cx| v.delete(cx));
    let carried = |ui: &mut Ui| {
        assert!(ui.drawn("ws-page-saved"), "Saved.");
        assert!(ui.drawn("ws-page-error"), "the error");
        assert_eq!(
            ui.read(|v| v.page().error.clone()).as_deref(),
            Some("1 chat is still working in this workspace.")
        );
        assert_eq!(ui.shown(Field::Sample), "fix/12-crash");
        assert_eq!(ui.shown(Field::Search), "commit");
        assert!(!ui.drawn("ws-page-section-identity"), "the search");
        assert!(ui.drawn("ws-page-confirm"), "the confirm");
    };
    carried(&mut ui);
    // The same workspace again, and a frame while the list loads: the
    // same page.
    ui.resync();
    carried(&mut ui);
    ui.sync(Some(RouteInfo::default()));
    ui.resync();
    carried(&mut ui);

    // Another workspace's page: nothing of claudius's.
    ui.sync(route(&ui, OTHER_ID));
    assert_eq!(ui.shown(Field::Name), "Other");
    assert_eq!(ui.shown(Field::Root), OTHER_ROOT);
    assert!(!ui.drawn("ws-page-saved"), "Saved.");
    assert_eq!(ui.read(|v| v.page().saved_tick), 0);
    assert!(!ui.drawn("ws-page-error"), "the error");
    assert_eq!(ui.read(|v| v.page().error.clone()), None);
    assert_eq!(ui.shown(Field::Sample), "");
    assert_eq!(
        ui.read(|v| v.page().prefix_preview()),
        claudius_workspace_page::page::PrefixPreview::Empty
    );
    assert_eq!(ui.shown(Field::Search), "");
    assert_eq!(ui.read(|v| v.page().query.clone()), "");
    assert!(ui.drawn("ws-page-section-identity"), "the search");
    assert!(!ui.drawn("ws-page-confirm"), "the confirm");
    assert!(!ui.read(|v| v.page().confirm_delete));
    assert!(ui.read(|v| v.page().save_disabled()));

    // On Other: a picked image, the move prompt and the picker.
    ui.with(|v, _, cx| v.pick_image(png(), "logo.png", cx));
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    ui.with(|v, _, cx| v.open_picker(cx));
    let carried = |ui: &mut Ui| {
        assert!(ui.drawn("icon-pending"), "the image");
        assert!(ui.drawn("move-sessions-prompt"), "the prompt");
        assert!(ui.read(|v| v.picker().is_some()), "the picker");
        assert!(ui.drawn("dir-picker-pick"), "the picker");
    };
    carried(&mut ui);
    ui.sync(route(&ui, OTHER_ID));
    carried(&mut ui);

    // Back on claudius's page, through a frame while the list loads (the
    // page is still Other's then): a new one again.
    ui.sync(Some(RouteInfo::default()));
    assert!(ui.drawn("ws-page-empty"));
    ui.sync(route(&ui, DEMO_ID));
    assert_eq!(ui.shown(Field::Root), claudius);
    assert_eq!(ui.shown(Field::Model), "claude-sonnet-4-6");
    assert!(!ui.drawn("move-sessions-prompt"), "the prompt");
    assert_eq!(ui.read(|v| v.page().move_prompt.clone()), None);
    assert!(ui.read(|v| v.picker().is_none()), "the picker");
    assert!(!ui.read(|v| v.page().show_picker));
    assert!(!ui.drawn("dir-picker-pick"), "the picker");
    assert!(ui.read(|v| v.page().icon.pending.is_none()), "the image");
    assert!(!ui.drawn("icon-pending"), "the image");
    assert!(ui.read(|v| v.page().save_disabled()));

    // A focused field keeps the keyboard through the same workspace's
    // frames, and isn't on the new page: the new document focuses nothing
    // (the page has no `autoFocus`), so typing reaches no field.
    ui.click("ws-page-search");
    ui.resync();
    ui.cx.simulate_input("a");
    ui.settle();
    assert_eq!(ui.read(|v| v.page().query.clone()), "a", "the same page");
    ui.sync(route(&ui, OTHER_ID));
    ui.cx.simulate_input("b");
    ui.settle();
    assert_eq!(ui.read(|v| v.page().query.clone()), "", "the new page");
    assert_eq!(ui.shown(Field::Search), "");
}

/// A reply to a request of a workspace's page doesn't land on the page
/// that replaced it (U21p6b1): the TS's new document runs none of the old
/// page's code. A write that went through has the list re-read (as the new
/// document reads it, and as `update`, `remove` and `uploadIcon` refresh
/// it themselves); a read, and a write that failed, ask for nothing. The
/// requests are made and the route moves in one update, so the replies
/// come after.
#[test]
fn another_workspace_s_page_drops_the_old_page_s_replies() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    add_other(&mut ui);
    let view = ui.view.clone();
    let untouched = |ui: &mut Ui, name: &str| {
        assert_eq!(ui.shown(Field::Name), name);
        assert!(!ui.read(|v| v.page().saving));
        assert_eq!(ui.read(|v| v.page().saved_tick), 0);
        assert_eq!(ui.read(|v| v.page().error.clone()), None);
        assert_eq!(ui.read(|v| v.page().move_prompt.clone()), None);
        assert!(!ui.drawn("ws-page-saved"));
    };

    // claudius's save (its PATCH, then the image's upload, the save's next
    // step) in flight; Other's page picks an image of its own.
    ui.type_into(Field::Name, "Claudius 2");
    ui.with(|v, _, cx| v.pick_image(png(), "a.png", cx));
    ui.take_events();
    let other = route(&ui, OTHER_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.save(cx);
            v.act(|p| p.reads_settled(), cx);
            v.sync(other, Some(OTHER_ID), ThemeName::Dark, cx);
            v.pick_image(png(), "b.png", cx);
        })
    });
    ui.settle();
    assert_eq!(ui.data.workspace(DEMO_ID).unwrap()["name"], "Claudius 2");
    assert!(
        ui.ws_requests()
            .contains(&format!("POST /api/workspaces/{DEMO_ID}/icon"))
    );
    assert_eq!(
        ui.take_events(),
        vec![PageEvent::Refresh, PageEvent::Refresh]
    );
    untouched(&mut ui, "Other");
    assert!(ui.drawn("icon-pending"), "Other's image");

    // Other's move preview (a read) in flight: nothing asked.
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    let claudius = route(&ui, DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.save(cx);
            v.sync(claudius, Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert!(
        ui.ws_requests()
            .contains(&format!("GET /api/workspaces/{OTHER_ID}/move-sessions"))
    );
    assert_eq!(ui.take_events(), vec![]);
    untouched(&mut ui, "Claudius 2");
    assert!(!ui.drawn("move-sessions-prompt"));

    // claudius's move (it re-points the root) in flight: the list re-read.
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
    let other = route(&ui, OTHER_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.sync(other, Some(OTHER_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(
        ui.data.workspace(DEMO_ID).unwrap()["rootPath"],
        "/Users/demo/projects/website"
    );
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Other");
    assert!(!ui.drawn("move-sessions-prompt"));

    // A refused move asks for nothing.
    ui.data.set_move_answer(Some(MoveReply::Answered {
        ok: false,
        status: 409,
        body: json!({"error": "busy"}),
    }));
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    let claudius = route(&ui, DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.sync(claudius, Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.take_events(), vec![]);
    untouched(&mut ui, "Claudius 2");

    // claudius's delete in flight: the list re-read, and Other's page
    // isn't left for `/`.
    let other = route(&ui, OTHER_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.delete(cx);
            v.delete_answered(true, cx);
            v.sync(other, Some(OTHER_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert!(
        ui.ws_requests()
            .contains(&format!("DELETE /api/workspaces/{DEMO_ID}"))
    );
    assert_eq!(ui.data.workspace(DEMO_ID), None);
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Other");
    assert!(!ui.drawn("ws-page-confirm"));
}

type Step = Box<dyn FnOnce(&mut WorkspaceScreen, &mut Window, &mut Context<WorkspaceScreen>)>;

/// In one update: `ask` makes a request, the route leaves the page (the
/// "← Chat" link, page.tsx:388: a client-side unmount) and comes back to
/// `back`, a new page, then `then` runs on that page. The replies come
/// after, while the new page is shown. `back` is the host's list from
/// before the request (it re-reads on `Refresh`).
fn leave_mid_request(ui: &mut Ui, back: Option<RouteInfo>, ask: Step, then: Step) {
    let view = ui.view.clone();
    ui.cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            // A plain leave: the app stays on the page's workspace.
            let selected = v.page().hydrated_for().map(str::to_owned);
            ask(v, window, cx);
            v.sync(None, selected.as_deref(), ThemeName::Dark, cx);
            assert_eq!(v.pages_running_off_screen(), 1);
            v.sync(back, selected.as_deref(), ThemeName::Dark, cx);
            then(v, window, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.read(|v| v.pages_running_off_screen()), 0, "none left");
}

fn nothing() -> Step {
    Box::new(|_, _, _| {})
}

fn save() -> Step {
    Box::new(|v, _, cx| v.save(cx))
}

fn move_them() -> Step {
    Box::new(|v, _, cx| v.move_answer(MoveAnswer::Move, cx))
}

/// The new page shows `name` and none of the left page's run: not saving,
/// no "Saved.", no error, no move prompt.
fn untouched(ui: &mut Ui, name: &str) {
    assert_eq!(ui.shown(Field::Name), name);
    assert!(!ui.read(|v| v.page().saving));
    assert_eq!(ui.read(|v| v.page().saved_tick), 0);
    assert_eq!(ui.read(|v| v.page().error.clone()), None);
    assert_eq!(ui.read(|v| v.page().move_prompt.clone()), None);
    assert!(!ui.drawn("ws-page-saved"));
    assert!(!ui.drawn("ws-page-error"));
    assert!(!ui.drawn("move-sessions-prompt"));
}

fn patches(ui: &Ui) -> usize {
    let url = format!("PATCH /api/workspaces/{DEMO_ID}");
    ui.ws_requests().iter().filter(|r| **r == url).count()
}

/// A save the route left mid-request runs on off screen (U21p6b2). The
/// TS's leave is a client-side unmount, and `onSave` (page.tsx:168) runs
/// on: its `setState`s are no-ops, but its next requests and the store's
/// refreshes aren't. A PATCH that went through goes on to the mark-read
/// calls and the icon upload (:286-304), each `update` re-reading the list
/// (useWorkspaces.ts:213, :257); a preview with no sessions goes on to the
/// PATCH (:189-201, :277), and so does a move that went through
/// (:203-228); a preview that would ask, a refused move and a rejected one
/// end it (:193-200, :216-219). None of it lands on the page shown after.
#[test]
fn a_page_the_route_left_runs_its_save_on_off_screen() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    let website = "/Users/demo/projects/website";
    let fresh = |ui: &mut Ui| {
        ui.sync(None);
        ui.resync();
        ui.take_events();
    };

    // The PATCH in flight (a kind turned off, an image picked); the new
    // page picks an image of its own.
    ui.type_into(Field::Name, "Claudius 2");
    ui.with(|v, _, cx| v.toggle_kind("session_idle", cx));
    ui.with(|v, _, cx| v.pick_image(png(), "a.png", cx));
    ui.take_events();
    let back = route(&ui, DEMO_ID);
    leave_mid_request(
        &mut ui,
        back,
        save(),
        Box::new(|v, _, cx| v.pick_image(png(), "b.png", cx)),
    );
    assert_eq!(ui.data.workspace(DEMO_ID).unwrap()["name"], "Claudius 2");
    assert!(ui.page_requests().contains(&(
        "POST /api/notifications/read-by-kind".into(),
        json!({"workspaceId": DEMO_ID, "kind": "session_idle"}),
    )));
    assert!(
        ui.ws_requests()
            .contains(&format!("POST /api/workspaces/{DEMO_ID}/icon"))
    );
    assert_eq!(ui.data.workspace(DEMO_ID).unwrap()["icon"]["kind"], "image");
    assert_eq!(
        ui.take_events(),
        vec![PageEvent::Refresh, PageEvent::Refresh],
        "the PATCH's and the upload's re-reads"
    );
    untouched(&mut ui, "Claudius");
    assert!(ui.drawn("icon-pending"), "the new page's image");
    // The host's re-read: the form, filled once per workspace
    // (`hydratedFor`, page.tsx:101-102), keeps what it showed.
    ui.resync();
    assert_eq!(ui.shown(Field::Name), "Claudius");

    // The preview in flight, the old root with sessions: the left page
    // would ask, so its save ends there.
    fresh(&mut ui);
    let before = patches(&ui);
    ui.type_into(Field::Root, website);
    let back = route(&ui, DEMO_ID);
    leave_mid_request(&mut ui, back, save(), nothing());
    assert!(
        ui.ws_requests()
            .contains(&format!("GET /api/workspaces/{DEMO_ID}/move-sessions"))
    );
    assert_eq!(patches(&ui), before, "no PATCH");
    assert_eq!(ui.take_events(), vec![]);
    untouched(&mut ui, "Claudius 2");

    // The preview in flight, no sessions under the old root: the save goes
    // on to its PATCH.
    fresh(&mut ui);
    ui.data.ws.set_preview(Some(PreviewCounts {
        count: Some(0),
        busy: 0,
        shared_with: Vec::new(),
    }));
    ui.type_into(Field::Name, "Claudius 3");
    ui.type_into(Field::Root, website);
    let back = route(&ui, DEMO_ID);
    leave_mid_request(&mut ui, back, save(), nothing());
    let stored = ui.data.workspace(DEMO_ID).unwrap();
    assert_eq!(stored["name"], "Claudius 3");
    assert_eq!(stored["rootPath"], website);
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Claudius 2");
    ui.data.ws.set_preview(Some(PreviewCounts {
        count: Some(3),
        busy: 0,
        shared_with: Vec::new(),
    }));

    // The move in flight: it went through, so the save goes on to its
    // PATCH (the name typed with it).
    fresh(&mut ui);
    ui.type_into(Field::Name, "Claudius 4");
    ui.type_into(Field::Root, "/Users/demo/projects/claudius");
    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
    let back = route(&ui, DEMO_ID);
    leave_mid_request(&mut ui, back, move_them(), nothing());
    let stored = ui.data.workspace(DEMO_ID).unwrap();
    assert_eq!(stored["rootPath"], "/Users/demo/projects/claudius");
    assert_eq!(stored["name"], "Claudius 4");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Claudius 3");

    // A refused move: its error isn't on the new page, and nothing more.
    fresh(&mut ui);
    ui.data.set_move_answer(Some(MoveReply::Answered {
        ok: false,
        status: 409,
        body: json!({"error": "busy"}),
    }));
    ui.type_into(Field::Root, website);
    ui.click("workspace-save");
    let before = patches(&ui);
    let back = route(&ui, DEMO_ID);
    leave_mid_request(&mut ui, back, move_them(), nothing());
    assert_eq!(patches(&ui), before, "no PATCH");
    assert_eq!(ui.take_events(), vec![]);
    untouched(&mut ui, "Claudius 4");

    // A rejected move doesn't end the new page's own save: that one asks
    // its own move question.
    fresh(&mut ui);
    ui.data.set_move_answer(Some(MoveReply::Rejected));
    ui.type_into(Field::Root, website);
    ui.click("workspace-save");
    let back = route(&ui, DEMO_ID);
    leave_mid_request(
        &mut ui,
        back,
        move_them(),
        Box::new(move |v, window, cx| {
            v.type_into(Field::Root, website, window, cx);
            v.save(cx);
        }),
    );
    assert!(ui.drawn("move-sessions-prompt"), "the new page's question");
    assert_eq!(ui.read(|v| v.page().error.clone()), None);
    assert_eq!(ui.take_events(), vec![]);
}

/// A delete the route left mid-request runs on off screen (U21p6b2): the
/// TS's `onDelete` (page.tsx:313) runs on after the client-side unmount.
/// One that went through still has the list re-read (`remove`,
/// useWorkspaces.ts:221-224) and still goes to `/` (`router.push("/")`,
/// page.tsx:331, the app router's module-level instance): `Deleted`, from
/// wherever the user is. One that failed sets "Delete failed." (:324) on a
/// page no longer shown.
#[test]
fn a_delete_the_route_left_still_goes_to_the_chat() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    add_other(&mut ui);

    // Other's delete in flight, the route gone elsewhere.
    ui.sync(route(&ui, OTHER_ID));
    ui.take_events();
    let view = ui.view.clone();
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.delete(cx);
            v.delete_answered(true, cx);
            v.sync(None, Some(OTHER_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.data.workspace(OTHER_ID), None);
    assert_eq!(ui.take_events(), vec![PageEvent::Deleted]);
    assert_eq!(ui.read(|v| v.pages_running_off_screen()), 0);

    // claudius's, then its page again (the host's list from before).
    ui.resync();
    ui.take_events();
    let back = route(&ui, DEMO_ID);
    leave_mid_request(
        &mut ui,
        back,
        Box::new(|v, _, cx| {
            v.delete(cx);
            v.delete_answered(true, cx);
        }),
        nothing(),
    );
    assert_eq!(ui.data.workspace(DEMO_ID), None);
    assert_eq!(ui.take_events(), vec![PageEvent::Deleted]);
    untouched(&mut ui, "Claudius");
    assert!(!ui.drawn("ws-page-confirm"));

    // On that page, deleting it again fails: "Delete failed." isn't on the
    // page shown after.
    let back = Some(RouteInfo {
        workspace: Some(demo_workspace()),
        ..Default::default()
    });
    leave_mid_request(
        &mut ui,
        back,
        Box::new(|v, _, cx| {
            v.delete(cx);
            v.delete_answered(true, cx);
        }),
        nothing(),
    );
    assert_eq!(
        ui.ws_requests()
            .iter()
            .filter(|r| **r == format!("DELETE /api/workspaces/{DEMO_ID}"))
            .count(),
        2
    );
    assert_eq!(ui.take_events(), vec![]);
    untouched(&mut ui, "Claudius");
}

/// A switch stops the pages the route left (U21p6b2 over U21p6b1): the
/// TS's `select` loads a new document, where the left `onSave` doesn't run
/// on. A move of the left page that went through has the list re-read, as
/// the new document reads it, but its save sends no PATCH.
#[test]
fn a_switch_stops_the_pages_the_route_left() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    add_other(&mut ui);
    ui.type_into(Field::Name, "Claudius 2");
    ui.type_into(Field::Root, "/Users/demo/projects/website");
    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
    ui.take_events();
    let before = patches(&ui);
    let back = route(&ui, DEMO_ID);
    let other = route(&ui, OTHER_ID);
    let view = ui.view.clone();
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
            v.sync(back, Some(DEMO_ID), ThemeName::Dark, cx);
            v.sync(other, Some(OTHER_ID), ThemeName::Dark, cx);
            assert_eq!(v.pages_running_off_screen(), 0);
        })
    });
    ui.settle();
    let stored = ui.data.workspace(DEMO_ID).unwrap();
    assert_eq!(stored["rootPath"], "/Users/demo/projects/website");
    assert_eq!(stored["name"], "Claudius", "the save's PATCH not sent");
    assert_eq!(patches(&ui), before + 1, "the move's own root write only");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Other");

    // Other's own save in flight across a switch back to claudius: the
    // reply of a page a switch replaced counts for no page, so leaving
    // claudius's page after leaves nothing running.
    ui.type_into(Field::Name, "Other 2");
    let claudius = route(&ui, DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.save(cx);
            v.sync(claudius, Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.data.workspace(OTHER_ID).unwrap()["name"], "Other 2");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    ui.sync(None);
    assert_eq!(ui.read(|v| v.pages_running_off_screen()), 0);
}

/// A workspace the TS's create makes and hard-navigates to.
const NEW_ID: &str = "wks_00000000f1c7";

/// claudius's page, new, with `name` typed and a root whose sessions it
/// asks to move: answering Move is the request a leave leaves in flight.
fn ask_to_move(ui: &mut Ui, name: &str, root: &str) {
    ui.sync(None);
    ui.resync();
    ui.take_events();
    ui.type_into(Field::Name, name);
    ui.type_into(Field::Root, root);
    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
}

/// In one update: `ask` makes a request, then the host's frames, each a
/// route (`None` off the page) and the app's selected workspace, with the
/// pages left running after each; the replies come after.
fn frames(ui: &mut Ui, ask: Step, each: Vec<(Option<RouteInfo>, &str, usize)>) {
    let view = ui.view.clone();
    ui.cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            ask(v, window, cx);
            for (i, (route, selected, left)) in each.into_iter().enumerate() {
                v.sync(route, Some(selected), ThemeName::Dark, cx);
                assert_eq!(v.pages_running_off_screen(), left, "after frame {i}");
            }
        })
    });
    ui.settle();
    assert_eq!(ui.read(|v| v.pages_running_off_screen()), 0, "none left");
}

/// A switch while the page is off the route stops the pages the route left
/// (U21p6b3): the TS selects another workspace only on its way to a new
/// document (`select`, useWorkspaces.ts:157-181, from the rail, the keys,
/// the tile menu and the status line; a create's hard navigation,
/// WorkspaceSwitcher.tsx:636-643; the tile menu's delete of the active
/// workspace, :691-702), and none of the left `onSave` / `onDelete` runs
/// there: no PATCH after the move, no mark-read calls or upload after the
/// PATCH, no `/` after the delete. A write among them that went through
/// still has the list re-read, as the new document reads it. A plain leave
/// keeps the app on the page's workspace, and the left page runs on
/// across any number of frames (U21p6b2).
#[test]
fn a_switch_off_the_route_stops_the_pages_the_route_left() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    add_other(&mut ui);
    let name = |ui: &Ui| ui.data.workspace(DEMO_ID).unwrap()["name"].clone();
    let root = |ui: &Ui| ui.data.workspace(DEMO_ID).unwrap()["rootPath"].clone();

    // A plain leave, frames off the route: the move's PATCH goes out.
    ask_to_move(&mut ui, "Claudius 2", "/Users/demo/projects/a");
    let before = patches(&ui);
    frames(
        &mut ui,
        move_them(),
        vec![(None, DEMO_ID, 1), (None, DEMO_ID, 1), (None, DEMO_ID, 1)],
    );
    assert_eq!(name(&ui), "Claudius 2");
    assert_eq!(root(&ui), "/Users/demo/projects/a");
    assert_eq!(patches(&ui), before + 2, "the move's root, then the save's");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // The rail's tile while off the route: the move went through (its
    // re-read), the save's PATCH doesn't follow.
    ask_to_move(&mut ui, "Claudius 3", "/Users/demo/projects/b");
    let before = patches(&ui);
    frames(
        &mut ui,
        move_them(),
        vec![(None, DEMO_ID, 1), (None, OTHER_ID, 0)],
    );
    assert_eq!(root(&ui), "/Users/demo/projects/b");
    assert_eq!(name(&ui), "Claudius 2", "the save's PATCH not sent");
    assert_eq!(patches(&ui), before + 1, "the move's own root write only");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // A create's hard navigation straight from the page: the leave and the
    // switch in one frame.
    ask_to_move(&mut ui, "Claudius 4", "/Users/demo/projects/c");
    frames(&mut ui, move_them(), vec![(None, NEW_ID, 0)]);
    assert_eq!(root(&ui), "/Users/demo/projects/c");
    assert_eq!(name(&ui), "Claudius 2");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // Off the route, then onto Other's page (the tile menu's "Workspace
    // settings"): its page is a new mount, not a switch from claudius's,
    // and the left page stops all the same. Other's page is untouched.
    ask_to_move(&mut ui, "Claudius 5", "/Users/demo/projects/d");
    let other = route(&ui, OTHER_ID);
    frames(
        &mut ui,
        move_them(),
        vec![(None, DEMO_ID, 1), (other, OTHER_ID, 0)],
    );
    assert_eq!(name(&ui), "Claudius 2");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Other");

    // Away and back before the reply: the new document is gone for good.
    ask_to_move(&mut ui, "Claudius 6", "/Users/demo/projects/e");
    frames(
        &mut ui,
        move_them(),
        vec![(None, DEMO_ID, 1), (None, OTHER_ID, 0), (None, DEMO_ID, 0)],
    );
    assert_eq!(name(&ui), "Claudius 2");

    // The PATCH in flight: it lands, but no mark-read calls or upload.
    ui.sync(None);
    ui.resync();
    ui.type_into(Field::Name, "Claudius 7");
    ui.with(|v, _, cx| v.toggle_kind("session_idle", cx));
    ui.with(|v, _, cx| v.pick_image(png(), "a.png", cx));
    ui.take_events();
    let reads = ui.page_requests().len();
    frames(
        &mut ui,
        save(),
        vec![(None, DEMO_ID, 1), (None, OTHER_ID, 0)],
    );
    assert_eq!(name(&ui), "Claudius 7");
    assert_eq!(ui.page_requests().len(), reads, "no mark-read calls");
    assert!(
        !ui.ws_requests()
            .contains(&format!("POST /api/workspaces/{DEMO_ID}/icon"))
    );
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // Other's delete in flight, then claudius selected: the list re-read,
    // and no `/`.
    ui.sync(route(&ui, OTHER_ID));
    ui.take_events();
    frames(
        &mut ui,
        Box::new(|v, _, cx| {
            v.delete(cx);
            v.delete_answered(true, cx);
        }),
        vec![(None, OTHER_ID, 1), (None, DEMO_ID, 0)],
    );
    assert_eq!(ui.data.workspace(OTHER_ID), None);
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
}

/// A document load that keeps the workspace stops the page and the pages
/// the route left (U21p6b4, `WorkspaceScreen::document_loaded`): a
/// finished run's notification (`location.assign`,
/// notification-jump.ts:73), a community toast
/// (use-community-notifications.ts:559, :695), the chat's "Open anyway"
/// (use-session.ts:5650) or the long-context panel's Restart
/// (LongContextCreditsPanel.tsx:64). None of the old document's code runs
/// in the new one: the move went through (the list is re-read), but the
/// save's PATCH doesn't follow, whether the route had left the page or the
/// load leaves straight from it. Landing back on the page is a new mount:
/// a fresh form, at the top, with no request of the old page counted out.
#[test]
fn a_document_load_stops_the_page_and_the_pages_it_left() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    let name = |ui: &Ui| ui.data.workspace(DEMO_ID).unwrap()["name"].clone();
    let root = |ui: &Ui| ui.data.workspace(DEMO_ID).unwrap()["rootPath"].clone();
    let view = ui.view.clone();

    // A page the route left (a plain leave), then the load.
    ask_to_move(&mut ui, "Claudius 2", "/Users/demo/projects/a");
    let before = patches(&ui);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
            assert_eq!(v.pages_running_off_screen(), 1);
            v.document_loaded(cx);
            assert_eq!(v.pages_running_off_screen(), 0);
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(root(&ui), "/Users/demo/projects/a");
    assert_eq!(name(&ui), "Claudius", "the save's PATCH not sent");
    assert_eq!(patches(&ui), before + 1, "the move's own root write only");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // The load straight from the page: nothing is left to run on.
    ask_to_move(&mut ui, "Claudius 3", "/Users/demo/projects/b");
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.document_loaded(cx);
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
            assert_eq!(v.pages_running_off_screen(), 0);
        })
    });
    ui.settle();
    assert_eq!(root(&ui), "/Users/demo/projects/b");
    assert_eq!(name(&ui), "Claudius");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);

    // A load back onto the page itself: a new mount, at the top, with none
    // of the old page's run on it.
    ui.cx.simulate_resize(size(px(1280.), px(500.)));
    ask_to_move(&mut ui, "Claudius 4", "/Users/demo/projects/c");
    let top = |ui: &mut Ui| {
        ui.cx
            .debug_bounds("ws-page-section-identity")
            .unwrap()
            .origin
            .y
    };
    let at_top = top(&mut ui);
    ui.with(|v, _, _| v.scroll_to(300.));
    assert_eq!(top(&mut ui), at_top - px(300.));
    let back = route(&ui, DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_answer(MoveAnswer::Move, cx);
            v.document_loaded(cx);
            v.sync(back, Some(DEMO_ID), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(top(&mut ui), at_top);
    assert_eq!(root(&ui), "/Users/demo/projects/c");
    assert_eq!(name(&ui), "Claudius");
    assert_eq!(ui.take_events(), vec![PageEvent::Refresh]);
    untouched(&mut ui, "Claudius");
    // The new page has no request out: leaving it leaves nothing running.
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.sync(None, Some(DEMO_ID), ThemeName::Dark, cx);
            assert_eq!(v.pages_running_off_screen(), 0);
        })
    });
}

#[test]
fn both_themes_draw() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    let view = ui.view.clone();
    let ws = ui.data.workspace(DEMO_ID);
    ui.cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.sync(
                Some(RouteInfo {
                    workspace: ws,
                    ..Default::default()
                }),
                Some(DEMO_ID),
                ThemeName::Light,
                cx,
            )
        })
    });
    ui.settle();
    assert!(ui.drawn("ws-page-section-identity"));
}

/// The header's search box is as tall as the TS's (`py-1 text-xs` and a
/// 1 px border: 26 px) and sits inside the 36 px header (U36: it filled
/// the header in the shell's shots), its Clear button centred in it.
#[test]
fn the_search_box_fits_the_header() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    let search = ui.cx.debug_bounds("ws-page-search").unwrap();
    assert_eq!(search.size.height, px(26.));
    ui.type_into(Field::Search, "icon");
    let search = ui.cx.debug_bounds("ws-page-search").unwrap();
    assert_eq!(search.size.height, px(26.));
    let clear = ui.cx.debug_bounds("ws-page-search-clear").unwrap();
    assert_eq!(clear.top() - search.top(), search.bottom() - clear.bottom());
}

/// The demo workspace with its default permission mode replaced (`None`:
/// no mode at all).
fn with_mode(app: &mut TestAppContext, mode: Option<&str>) -> Ui {
    let ws = claudius_workspaces_ui::fixture::FixtureWorkspacesData::demo();
    let mut w = claudius_workspace_page::fixture::demo_workspace();
    match mode {
        Some(m) => w["defaults"]["permissionMode"] = m.into(),
        None => {
            w["defaults"]
                .as_object_mut()
                .unwrap()
                .remove("permissionMode");
        }
    }
    ws.add_workspace(w);
    open(app, FixtureWorkspacePageData::new(ws))
}

/// A mode radio's accessibility node (`role="radio"`, page.tsx:1058-1061).
fn mode_radio(ui: &mut Ui, mode: &str) -> probe::Snapshot {
    let id = format!("ws-page-mode-{mode}");
    let node = ui
        .cx
        .update(|window, _| probe::find(window, &id))
        .unwrap_or_else(|| panic!("{id} wasn't drawn"));
    assert_eq!(node.role(), Some(Role::RadioButton), "{id}");
    node
}

/// Which mode radios say they are checked (`aria-checked`, read from their
/// accessibility nodes: each says true or false). The drawn dot agrees.
fn checked_modes(ui: &mut Ui) -> Vec<&'static str> {
    let mut all = vec!["unset"];
    all.extend(claudius_status::modes::PERMISSION_MODE_ORDER);
    all.into_iter()
        .filter(|m| {
            let checked = match mode_radio(ui, m).toggled() {
                Some(Toggled::True) => true,
                Some(Toggled::False) => false,
                other => panic!("{m}'s radio has no checked state: {other:?}"),
            };
            assert_eq!(
                ui.drawn(&format!("ws-page-mode-{m}-checked")),
                checked,
                "{m}'s dot"
            );
            checked
        })
        .collect()
}

/// `cc-parity-2.1.321-default-permission-mode`, test 2: for a workspace
/// stamped `auto` (what an unset create form gives), the "Not set" radio
/// is there and unchecked, Auto is the checked one, and there is a radio
/// per mode and no other. The radios and their checked state are read
/// from their accessibility nodes, as the spec's `getByRole("radio", …)`
/// and `aria-checked` (:57, :64-65).
#[test]
fn an_auto_workspace_checks_auto_and_not_the_unset_radio() {
    probe::enable();
    let mut app = app();
    let app = &mut app;
    let mut ui = with_mode(app, Some("auto"));
    assert_eq!(ui.read(|v| v.page().mode.clone()), "auto");
    assert!(ui.drawn("ws-page-mode-unset"));
    assert!(ui.drawn("ws-page-mode-auto"));
    // "Not set" and its description as drawn (U21k3).
    assert_eq!(
        ui.drawn_texts("ws-page-mode-unset"),
        [
            "Not set",
            "New chats start in Default; settings.json defaultMode isn't used",
        ]
    );
    assert_eq!(ui.drawn_texts("ws-page-mode-auto")[0], "Auto");
    // :57 `{ name: /^Not set/ }`, :64 `{ name: /^Auto/ }`: the label comes
    // first, then a space and the description.
    let unset = mode_radio(&mut ui, "unset");
    assert!(unset.name().is_some_and(|n| n.starts_with("Not set ")));
    assert_eq!(unset.toggled(), Some(Toggled::False));
    let auto = mode_radio(&mut ui, "auto");
    assert!(auto.name().is_some_and(|n| n.starts_with("Auto ")));
    assert_eq!(auto.toggled(), Some(Toggled::True));
    assert_eq!(checked_modes(&mut ui), ["auto"]);
    // The dot sits inside its own radio.
    let radio = ui.cx.debug_bounds("ws-page-mode-auto").unwrap();
    let dot = ui.cx.debug_bounds("ws-page-mode-auto-checked").unwrap();
    assert!(radio.contains(&dot.center()));
    // "Not set" comes first, then the six modes: seven radios, no eighth
    // ("Inherit (default)" is gone).
    for m in claudius_status::modes::PERMISSION_MODE_ORDER {
        assert!(ui.drawn(&format!("ws-page-mode-{m}")), "{m}");
    }
    let unset = ui.cx.debug_bounds("ws-page-mode-unset").unwrap();
    let first = ui.cx.debug_bounds("ws-page-mode-default").unwrap();
    assert_eq!(unset.top(), first.top());
    assert!(unset.right() <= first.left());
    assert!(!ui.drawn("ws-page-mode-inherit"));
    // Nothing is dirty: the stamped mode is the stored one.
    assert!(ui.read(|v| v.page().save_disabled()));

    // No mode stored: "Not set" is the checked one.
    let mut ui = with_mode(app, None);
    assert_eq!(ui.read(|v| v.page().mode.clone()), "");
    assert_eq!(checked_modes(&mut ui), ["unset"]);
    // A click moves the checked state (and the dot), and back.
    ui.click("ws-page-mode-auto");
    assert_eq!(checked_modes(&mut ui), ["auto"]);
    ui.click("ws-page-mode-unset");
    assert_eq!(checked_modes(&mut ui), ["unset"]);
    assert_eq!(ui.read(|v| v.page().mode.clone()), "");
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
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

/// U21p13n: the page's text boxes are the TS's (page.tsx): the search `py-1
/// pl-8 pr-7 text-xs` (:401-406), 26 px, its icon 10 px and its text 33 px
/// in on a 16 px line 5 px down; the name `px-2 py-1.5 text-sm` (:447-451),
/// 34 px on a 20 px line; the root, the model and the branch fields `px-2
/// py-1.5 font-mono text-xs` (:458-463, :645-649, :732-772), 30 px on a
/// 16 px line, the text 9 px in, 7 px down. Not a frame around
/// gpui-component's own bordered 32 px input.
#[test]
fn the_text_boxes_are_the_ts_s() {
    let mut app = app();
    let app = &mut app;
    let mut ui = demo(app);
    ui.assert_text_box("ws-page-search", 26., 33., 5., 16.);
    ui.assert_text_box("ws-page-name", 34., 9., 7., 20.);
    for sel in [
        "workspace-root-input",
        "ws-page-model",
        "ws-page-pattern",
        "ws-page-template",
        "ws-page-sample",
    ] {
        ui.assert_text_box(sel, 30., 9., 7., 16.);
    }
}

/// GF319: the picker and the move prompt take the keys as they open.
#[test]
fn the_picker_and_the_move_prompt_take_the_keyboard_as_they_open() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.click("ws-page-browse");
    assert!(ui.read(|v| v.picker().is_some()));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.read(|v| v.picker().is_none()));

    ui.data.ws.add_dir("/Users/demo/projects/claudius-next");
    ui.type_into(Field::Root, "/Users/demo/projects/claudius-next");
    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("move-sessions-prompt"));
    assert!(ui.page_requests().is_empty());

    ui.click("workspace-save");
    assert!(ui.drawn("move-sessions-prompt"));
    let enter = gpui::Keystroke::parse("enter").unwrap();
    ui.cx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    ui.settle();
    assert!(!ui.drawn("move-sessions-prompt"));
    assert_eq!(
        ui.page_requests()[0].0,
        format!("POST /api/workspaces/{DEMO_ID}/move-sessions")
    );
}

/// GF320: a file Save would refuse is refused as it is picked.
#[test]
fn a_file_that_is_no_icon_is_refused_and_the_old_one_stays() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.click("icon-kind-image");
    ui.with(|v, _, cx| v.pick_image(png(), "logo.png", cx));
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let gif = dir.join("gf320.gif");
    std::fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    for (file, why) in [
        (gif, "unsupported image (PNG/JPEG/WebP only)".to_owned()),
        (
            dir.join("gf320-gone.png"),
            "couldn\u{2019}t read gf320-gone.png".to_owned(),
        ),
    ] {
        ui.click("icon-choose");
        ui.cx
            .simulate_path_prompt_response(move |_| Some(vec![file]));
        ui.settle();
        let error = ui.read(|v| v.page().error.clone()).unwrap_or_default();
        assert!(error.starts_with(&why), "{error:?}");
        let kept = ui.read(|v| v.page().icon.pending.clone()).expect("kept");
        assert_eq!(kept.name, "logo.png");
    }
    ui.with(|v, _, cx| v.pick_image(png(), "b.png", cx));
    assert_eq!(ui.read(|v| v.page().error.clone()), None);
}

/// GF772: a name with a line break, which a one-line field can't hold, isn't
/// set again at each draw: the selection stays. Unedited, it is saved whole.
#[test]
fn a_name_with_a_line_break_can_be_edited_and_is_kept() {
    let mut app = app();
    let mut ui = demo(&mut app);
    add_other(&mut ui);
    let mut w = ui.data.workspace(OTHER_ID).unwrap();
    w["name"] = json!("One\nTwo");
    ui.sync(Some(RouteInfo {
        workspace: Some(w),
        ..Default::default()
    }));
    assert_eq!(ui.shown(Field::Name), "OneTwo");
    assert!(!ui.read(|v| v.page().dirty()));
    assert_eq!(ui.read(|v| v.page().name.clone()), "One\nTwo");
    ui.click("ws-page-name");
    ui.cx.simulate_keystrokes("cmd-a");
    ui.settle();
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.shown(Field::Name), "x");
    assert_eq!(ui.read(|v| v.page().name.clone()), "x");
}
