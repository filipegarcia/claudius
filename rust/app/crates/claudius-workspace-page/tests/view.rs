//! The page in a headless window (`TestAppContext`, CoreText) over the
//! fixture: "No active workspace.", the sections and their fields, the
//! search and its Clear, Save disabled / enabled / "Saved." / an error,
//! the move-sessions prompt's three answers, Browse…, the mode radios,
//! the notification kinds and their mark-read calls, the image upload, the
//! pattern error and preview, Delete with its confirm, the Chat link, and
//! leaving the route. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_workspace_page::fixture::{DEMO_ID, FixtureWorkspacePageData, demo_workspace};
use claudius_workspace_page::page::{Field, MoveReply};
use claudius_workspace_page::{PageEvent, RouteInfo, WorkspacePageData, WorkspaceScreen};
use claudius_workspaces_ui::form::IconKind;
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

    fn sync(&mut self, info: Option<RouteInfo>) {
        let view = self.view.clone();
        self.cx.update(|_, cx| {
            view.update(cx, |v, cx| v.sync(info, ThemeName::Dark, cx));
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
            v.sync(None, ThemeName::Dark, cx);
            assert!(v.page().active.is_none());
            let route = RouteInfo {
                workspace: ws,
                ..Default::default()
            };
            v.sync(Some(route), ThemeName::Dark, cx);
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
