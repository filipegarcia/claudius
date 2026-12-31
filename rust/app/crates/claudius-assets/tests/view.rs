//! The Assets page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the read on mount, the grid and its thumbnails, the count,
//! the type filter, the scope toggle (the Account note and its broken
//! thumbnails), the search, Re-index, Load more, the detail (its uses, a
//! use's link, Escape), the delete with its confirm (ok, cancelled and
//! failed; `claudius-dialog`'s keys: Escape, Enter, Tab, Space), a file's
//! Open, loading, empty, the error, the Chat link, the unmount, the mono
//! family wherever the TS has `font-mono`, and the header and its scope
//! toggle on the TS's lines (U12d4). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_assets::AssetsData;
use claudius_assets::RouteInfo;
use claudius_assets::fixture::{
    Call, DEMO_CWD, DEMO_WORKSPACE, FixtureAssetsData, Gate, demo_hash, demo_route, file_row,
    image_row, png,
};
use claudius_assets::page::AssetsPage;
use claudius_assets::types::{Scope, TypeFilter};
use claudius_assets::view::{AssetsEvent, AssetsScreen, Thumb, columns};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    screen: Entity<AssetsScreen>,
    data: FixtureAssetsData,
    events: Arc<Mutex<Vec<AssetsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureAssetsData) -> Ui {
    let assets: Arc<dyn AssetsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| AssetsScreen::new(assets, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1600.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &AssetsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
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

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&AssetsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut AssetsScreen, &mut gpui::Window, &mut gpui::Context<AssetsScreen>),
    ) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn thumb(&mut self, cwd: &str, hash: &str) -> Option<Thumb> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).thumb(cwd, hash).cloned())
    }

    fn lists(&self) -> Vec<claudius_assets::page::ListQuery> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::List(q) => Some(q),
                _ => None,
            })
            .collect()
    }

    fn events(&self) -> Vec<AssetsEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[test]
fn the_grid_breakpoints() {
    assert_eq!(columns(500.), 2);
    assert_eq!(columns(640.), 3);
    assert_eq!(columns(767.), 3);
    assert_eq!(columns(768.), 4);
    assert_eq!(columns(1024.), 5);
    assert_eq!(columns(1279.), 5);
    assert_eq!(columns(1280.), 6);
}

#[test]
fn mounting_reads_the_project_and_draws_the_grid() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    let q = ui.lists();
    assert_eq!(q.len(), 1);
    assert_eq!(
        q[0].url(),
        "/api/assets?scope=project&type=all&q=&limit=60&cwd=%2FUsers%2Fdemo%2Fsrc%2Fclaudius"
    );
    assert_eq!(ui.page(|p| (p.items.len(), p.loading)), (11, false));
    assert!(ui.drawn("assets-header"));
    assert!(ui.drawn("assets-count"));
    assert!(!ui.drawn("assets-loading"));
    assert!(!ui.drawn("assets-account-note"));
    for i in 0..11 {
        assert!(ui.drawn(&format!("assets-tile-{i}")), "tile {i}");
    }
    // The image tiles' thumbnails came over the data, the files' didn't.
    let first = demo_hash(1);
    assert!(matches!(ui.thumb(DEMO_CWD, &first), Some(Thumb::Ready(_))));
    let images = ui
        .data
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::Image { .. }))
        .count();
    assert_eq!(images, 9);
    assert!(ui.thumb(DEMO_CWD, &demo_hash(10)).is_none(), "the PDF");
    // Six columns at 1280: the seventh tile starts the second row.
    let b0 = ui.cx.debug_bounds("assets-tile-0").unwrap();
    let b5 = ui.cx.debug_bounds("assets-tile-5").unwrap();
    let b6 = ui.cx.debug_bounds("assets-tile-6").unwrap();
    assert_eq!(b0.origin.y, b5.origin.y);
    assert!(b6.origin.y > b0.origin.y);
    assert_eq!(b6.origin.x, b0.origin.x);
    // Square tiles.
    assert!((b0.size.width - b0.size.height).abs() < px(1.));
    assert!(!ui.drawn("assets-load-more"));
}

#[test]
fn loading_empty_and_the_error() {
    let mut app = app();
    let data = FixtureAssetsData::empty();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("assets-loading"));
    assert!(
        ui.drawn("assets-empty"),
        "the grid's empty line shows meanwhile"
    );
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("assets-loading"));
    assert!(ui.drawn("assets-empty"));

    let mut app2 = self::app();
    let failing = FixtureAssetsData::demo();
    failing.fail_list(Some("HTTP 400"));
    let mut ui = open(&mut app2, failing.clone());
    assert!(ui.drawn("assets-error"));
    assert_eq!(ui.page(|p| p.error.clone()), Some("HTTP 400".into()));
    // Re-index: loading again, the error stays until a read lands.
    failing.fail_list(None);
    failing.hold(Gate::List);
    ui.click("assets-reindex");
    assert!(ui.drawn("assets-loading") && ui.drawn("assets-error"));
    failing.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("assets-error") && !ui.drawn("assets-loading"));
    assert_eq!(ui.page(|p| p.items.len()), 11);
}

#[test]
fn the_filters_the_scope_and_the_search_read_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    ui.click("assets-type-image");
    assert_eq!(ui.lists().last().unwrap().type_filter, TypeFilter::Image);
    assert_eq!(ui.page(|p| p.items.len()), 9);
    ui.click("assets-type-file");
    assert_eq!(ui.page(|p| p.items.len()), 2);
    ui.click("assets-type-file");
    assert_eq!(ui.lists().len(), 3, "the same filter reads nothing");
    ui.click("assets-type-all");

    // The search: a session id finds the rows it appears in.
    ui.screen(|s, w, cx| s.search("3fa85f66", w, cx));
    assert_eq!(ui.lists().last().unwrap().q, "3fa85f66");
    assert_eq!(ui.page(|p| p.items.len()), 2);
    ui.screen(|s, w, cx| s.search("", w, cx));
    assert_eq!(ui.page(|p| p.items.len()), 11);

    // Account: the note, and another project's rows whose thumbnails the
    // route refuses (their cwd is a folder name).
    ui.click("assets-scope-account");
    assert_eq!(ui.lists().last().unwrap().scope, Scope::Account);
    assert!(ui.drawn("assets-account-note"));
    let rows = ui.page(|p| p.items.clone());
    assert_eq!(rows.len(), 2);
    let cwd = rows[0].cwd.clone().unwrap();
    assert!(matches!(ui.thumb(&cwd, &rows[0].hash), Some(Thumb::Broken)));
    ui.click("assets-scope-workspace");
    assert!(!ui.drawn("assets-account-note"));
    assert_eq!(ui.page(|p| p.scope), Scope::Project);

    // Re-index backfills, and the next filter read does too.
    ui.click("assets-reindex");
    assert!(ui.lists().last().unwrap().backfill);
    ui.click("assets-type-image");
    assert!(ui.lists().last().unwrap().backfill);
}

#[test]
fn load_more_appends_the_next_page() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.set_page_size(4);
    let mut ui = open(&mut app, data.clone());
    assert_eq!(ui.page(|p| p.items.len()), 4);
    ui.click("assets-load-more");
    let more = data
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::More(q) => Some(q),
            _ => None,
        })
        .unwrap();
    assert!(more.cursor.is_some());
    assert_eq!(ui.page(|p| p.items.len()), 8);
    ui.click("assets-load-more");
    ui.settle();
    assert_eq!(ui.page(|p| p.items.len()), 11);
    assert!(!ui.drawn("assets-load-more"), "the last page has no cursor");
}

#[test]
fn a_tile_opens_the_detail_with_its_uses() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.hold(Gate::Uses);
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    assert!(ui.drawn("asset-detail"));
    assert!(ui.drawn("asset-uses-loading"));
    assert!(ui.drawn("asset-row-dimensions"));
    assert!(ui.drawn("asset-row-first-seen"));
    data.release(Gate::Uses);
    ui.settle();
    assert!(ui.drawn("asset-uses"));
    assert_eq!(
        ui.page(|p| p.detail.as_ref().unwrap().uses.as_ref().unwrap().len()),
        3
    );
    assert!(data.calls().contains(&Call::Uses {
        cwd: DEMO_CWD.into(),
        hash: demo_hash(1)
    }));
    // A use's link: the chat at that message, and the detail closes.
    ui.click("asset-use-1");
    let sid = format!("{:08x}-4e1c-4b8a-9d3f-{:012x}", 0x3fa8_5f65, 1);
    assert_eq!(
        ui.events(),
        [AssetsEvent::Navigate(format!("/?session={sid}&at=msg-1-1"))]
    );
    assert!(ui.page(|p| p.detail.is_none()));
    assert!(!ui.drawn("asset-detail"));

    // The X closes; so does Escape.
    ui.click("assets-tile-1");
    ui.click("asset-detail-close");
    assert!(ui.page(|p| p.detail.is_none()));
    ui.click("assets-tile-1");
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.page(|p| p.detail.is_none()));
}

#[test]
fn a_file_without_uses_offers_open() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    ui.click("assets-tile-2");
    assert!(ui.drawn("asset-uses-empty"));
    assert!(!ui.drawn("asset-row-dimensions"));
    ui.click("asset-open");
    assert_eq!(
        ui.events(),
        [AssetsEvent::Open {
            cwd: DEMO_CWD.into(),
            hash: demo_hash(10),
            media_type: "application/pdf".into()
        }]
    );
}

#[test]
fn delete_confirms_then_refreshes_and_closes() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    ui.click("asset-delete");
    assert!(ui.drawn("assets-confirm"));
    ui.click("assets-confirm-cancel");
    assert!(!ui.drawn("assets-confirm"));
    assert!(
        !data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Delete { .. }))
    );
    assert!(ui.drawn("asset-detail"));

    // A failed delete: the button is enabled again, the detail stays.
    data.fail_delete(true);
    ui.click("asset-delete");
    ui.click("assets-confirm-ok");
    assert!(ui.drawn("asset-detail"));
    assert!(ui.page(|p| !p.detail.as_ref().unwrap().deleting));
    let lists = ui.lists().len();
    assert_eq!(ui.page(|p| p.items.len()), 11);

    // "Deleting…" while it runs; ok refreshes (no backfill) and closes.
    data.fail_delete(false);
    data.hold(Gate::Delete);
    ui.click("asset-delete");
    ui.click("assets-confirm-ok");
    assert!(ui.page(|p| p.detail.as_ref().unwrap().deleting));
    data.release(Gate::Delete);
    ui.settle();
    assert!(ui.page(|p| p.detail.is_none()));
    assert_eq!(ui.lists().len(), lists + 1);
    assert!(!ui.lists().last().unwrap().backfill);
    assert_eq!(ui.page(|p| p.items.len()), 10);
    assert!(!ui.data.rows().iter().any(|r| r.hash == demo_hash(1)));
}

#[test]
fn the_chat_link_and_the_unmount() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    ui.click("assets-chat-link");
    assert_eq!(ui.events(), [AssetsEvent::Navigate("/".into())]);
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("assets-header"));
    // Coming back reads again.
    ui.screen(|s, _, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    assert_eq!(ui.lists().len(), 2);
    assert!(ui.drawn("assets-header"));
}

// U21p6i4: the page is keyed by the route's workspace; the same workspace
// over a new root keeps it and reads the list again.

/// A second workspace over the demo's root (`createWorkspace` allows it).
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";
/// The demo workspace's root after another client moved it.
const MOVED_CWD: &str = "/Users/demo/projects/claudius";

fn route(workspace: &str, cwd: &str) -> Option<RouteInfo> {
    Some(RouteInfo {
        workspace: workspace.into(),
        cwd: cwd.into(),
    })
}

#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-type-image");
    ui.screen(|s, w, cx| s.search("3fa85f66", w, cx));
    ui.click("assets-tile-0");
    assert!(ui.drawn("asset-detail"));
    let lists = ui.lists().len();

    ui.screen(|s, _, cx| s.sync(route(TWIN_WORKSPACE, DEMO_CWD), ThemeName::Dark, cx));
    // A new page: its state from scratch and its first read, over the same
    // root.
    assert_eq!(ui.lists().len(), lists + 1);
    let q = ui.lists().last().unwrap().clone();
    assert_eq!(q.cwd, DEMO_CWD);
    assert_eq!((q.type_filter, q.q.as_str()), (TypeFilter::All, ""));
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::All);
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert!(ui.page(|p| p.detail.is_none()));
    assert!(!ui.drawn("asset-detail"));
    assert_eq!(ui.page(|p| p.items.len()), 11);

    // The same workspace again keeps it.
    ui.click("assets-type-file");
    let lists = ui.lists().len();
    ui.screen(|s, _, cx| s.sync(route(TWIN_WORKSPACE, DEMO_CWD), ThemeName::Dark, cx));
    assert_eq!(ui.lists().len(), lists);
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::File);
}

#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-type-image");
    ui.click("assets-reindex");
    ui.screen(|s, w, cx| s.search("3fa85f66", w, cx));
    ui.click("assets-tile-0");
    assert!(ui.drawn("asset-detail"));
    let lists = ui.lists().len();

    ui.screen(|s, _, cx| s.sync(route(DEMO_WORKSPACE, MOVED_CWD), ThemeName::Dark, cx));
    // The detail closes (page.tsx:27-30); the effect reads the new root
    // with the filters, the search and the trigger's backfill.
    assert!(ui.page(|p| p.detail.is_none()));
    assert!(!ui.drawn("asset-detail"));
    assert_eq!(ui.lists().len(), lists + 1);
    let q = ui.lists().last().unwrap().clone();
    assert_eq!(q.cwd, MOVED_CWD);
    assert_eq!(q.type_filter, TypeFilter::Image);
    assert_eq!(q.q, "3fa85f66");
    assert!(q.backfill);
    assert_eq!(ui.page(|p| p.cwd().to_owned()), MOVED_CWD);
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::Image);
    assert_eq!(ui.page(|p| p.query.clone()), "3fa85f66");
    assert!(!ui.page(|p| p.loading));
    assert!(ui.drawn("assets-header"));

    // A tile opens over the new root now.
    ui.click("assets-tile-0");
    let rows = ui.page(|p| p.items.clone());
    assert!(ui.data.calls().contains(&Call::Uses {
        cwd: rows[0].cwd.clone().unwrap(),
        hash: rows[0].hash.clone()
    }));

    // The same root again reads nothing.
    let lists = ui.lists().len();
    ui.screen(|s, _, cx| s.sync(route(DEMO_WORKSPACE, MOVED_CWD), ThemeName::Dark, cx));
    assert_eq!(ui.lists().len(), lists);
    assert!(ui.page(|p| p.detail.is_some()));
}

#[test]
fn a_load_more_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.set_page_size(4);
    let mut ui = open(&mut app, data.clone());
    data.hold(Gate::More);
    ui.click("assets-load-more");
    data.hold(Gate::List);
    ui.screen(|s, _, cx| s.sync(route(DEMO_WORKSPACE, MOVED_CWD), ThemeName::Dark, cx));
    data.release(Gate::More);
    ui.settle();
    assert_eq!(ui.page(|p| p.items.len()), 4, "the old root's page");
    data.release(Gate::List);
    ui.settle();
    assert_eq!(ui.page(|p| p.items.len()), 4);
    // The new root's Load more appends.
    ui.click("assets-load-more");
    ui.settle();
    assert_eq!(ui.page(|p| p.items.len()), 8);
    let mores: Vec<String> = data
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::More(q) => Some(q.cwd),
            _ => None,
        })
        .collect();
    assert_eq!(mores, [DEMO_CWD, MOVED_CWD]);
}

#[test]
fn a_new_root_waits_for_the_delete_confirm() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    ui.click("asset-delete");
    assert!(ui.drawn("assets-confirm-ok"));
    ui.screen(|s, _, cx| s.sync(route(DEMO_WORKSPACE, MOVED_CWD), ThemeName::Dark, cx));
    // The TS's `confirm()` blocks the page: it stays up, over its detail.
    assert!(ui.drawn("assets-confirm-ok"));
    assert!(ui.drawn("asset-detail"));
    ui.click("assets-confirm-ok");
    assert!(ui.page(|p| p.detail.is_none()));
    assert!(!ui.drawn("asset-detail"));
    assert!(data.calls().contains(&Call::Delete {
        cwd: DEMO_CWD.into(),
        hash: demo_hash(1)
    }));
    // The answer refreshes over the new root.
    assert_eq!(ui.lists().last().unwrap().cwd, MOVED_CWD);
    assert!(!ui.lists().last().unwrap().backfill);
}

// U12d3: the delete `confirm()` is `claudius-dialog`'s, with the browser's
// keys.

fn deletes(data: &FixtureAssetsData) -> usize {
    data.calls()
        .iter()
        .filter(|c| matches!(c, Call::Delete { .. }))
        .count()
}

#[test]
fn escape_cancels_the_delete_confirm_and_leaves_the_detail_open() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    ui.click("asset-delete");
    assert!(ui.drawn("assets-confirm"));
    assert!(ui.drawn("assets-confirm-message"));
    // Escape is Cancel (`confirm()` returns false): only the dialog closes.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("assets-confirm"));
    assert!(ui.drawn("asset-detail"));
    assert!(ui.page(|p| p.detail.as_ref().is_some_and(|d| !d.confirm)));
    assert_eq!(deletes(&data), 0);
    // The focus went back to the detail: Escape closes it now.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.page(|p| p.detail.is_none()));
    assert!(!ui.drawn("asset-detail"));
    assert_eq!(deletes(&data), 0);
}

#[test]
fn enter_confirms_the_delete_and_the_focus_starts_on_ok() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    // Cancel, OK in that order, as the browser's `confirm()`.
    ui.click("asset-delete");
    let cancel = ui.cx.debug_bounds("assets-confirm-cancel").unwrap();
    let ok = ui.cx.debug_bounds("assets-confirm-ok").unwrap();
    assert!(cancel.right() <= ok.left());
    assert_eq!(cancel.origin.y, ok.origin.y);
    // Tab from OK (the default button, focused on open) reaches Cancel;
    // Space presses it.
    ui.cx.simulate_keystrokes("tab space");
    ui.settle();
    assert!(!ui.drawn("assets-confirm"));
    assert_eq!(deletes(&data), 0);
    assert!(ui.drawn("asset-detail"));

    // Space on the focus as it opens presses OK. A refused delete keeps
    // the detail, with its focus back.
    data.fail_delete(true);
    ui.click("asset-delete");
    ui.cx.simulate_keystrokes("space");
    ui.settle();
    assert!(!ui.drawn("assets-confirm"));
    assert_eq!(deletes(&data), 1);
    assert!(ui.page(|p| p.detail.is_some()));
    // Enter is OK wherever the focus is in the dialog (Cancel too), as on
    // macOS.
    ui.click("asset-delete");
    ui.cx.simulate_keystrokes("tab enter");
    ui.settle();
    assert_eq!(deletes(&data), 2);

    // Enter deletes: the list refreshes and the detail closes.
    data.fail_delete(false);
    ui.click("asset-delete");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(deletes(&data), 3);
    assert!(!ui.drawn("assets-confirm"));
    assert!(ui.page(|p| p.detail.is_none()));
    assert_eq!(ui.page(|p| p.items.len()), 10);
}

// U12d1: every `font-mono` on the page (FileGrid.tsx:56 and :60,
// FileDetail.tsx:85 and :118, page.tsx:91) is the theme's mono family,
// Geist Mono, and the text around it stays the page's sans. The two are
// told apart by width (Geist's `f`, `1`, `/` and `.` are narrower).

/// How wide `text` shapes at `size` in `family` (CoreText, the bundled
/// faces).
fn shaped_width(ui: &mut Ui, family: &'static str, size: f32, text: &str) -> f32 {
    let text: gpui::SharedString = text.to_owned().into();
    ui.cx.update(|window, _| {
        let run = gpui::TextRun {
            len: text.len(),
            font: gpui::font(family),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f32::from(
            window
                .text_system()
                .shape_line(text.clone(), px(size), &[run], None)
                .width(),
        )
    })
}

/// `selector` is one line of `text` at `size` in `family`, and not in the
/// other family.
fn assert_family(ui: &mut Ui, selector: &str, text: &str, size: f32, mono: bool) {
    let want = shaped_width(ui, if mono { fonts::MONO } else { fonts::SANS }, size, text);
    let other = shaped_width(ui, if mono { fonts::SANS } else { fonts::MONO }, size, text);
    assert!(
        (want - other).abs() > 4.,
        "{text:?} tells the families apart: {want} vs {other}"
    );
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let drawn = f32::from(ui.cx.debug_bounds(s).unwrap().size.width);
    assert!(
        (drawn - want).abs() < 1.,
        "{selector} ({text:?}) is {drawn}px wide: {want}px in the {} family, {other}px in the other",
        if mono { "mono" } else { "sans" }
    );
}

#[test]
fn the_hover_strip_draws_the_hash_in_the_mono_font() {
    let mut app = app();
    // A hash whose `f`s and `1`s are narrower in Geist than in Geist Mono
    // (the demo's hex is about as wide in either, so the hover shot can't
    // tell).
    let data = FixtureAssetsData::empty();
    let mut row = file_row(1, "application/pdf", 2_048., 0.);
    row.hash = "f1".repeat(32);
    data.put_row(row.clone());
    let mut ui = open(&mut app, data);
    assert!(!ui.drawn("assets-strip-0"));
    ui.screen(|s, _, cx| s.set_hovered(Some(row.key()), cx));
    assert!(ui.drawn("assets-strip-0"));
    assert_family(&mut ui, "assets-strip-hash-0", "f1f1f1f1", 10., true);
    // The size beside it has no `font-mono`.
    assert_family(&mut ui, "assets-strip-size-0", "2.0 KB", 10., false);
    // The file tile's type.
    assert_family(&mut ui, "assets-tile-type-0", "application/pdf", 10., true);

    // The detail's hash (`block break-all`): Geist Mono's 6.6px a
    // character at 11px fits 20 in the 132px cell, so the 64 wrap to 4
    // lines (Geist's narrower `f1` would take 3).
    ui.click("assets-tile-0");
    let line = ui.cx.debug_bounds("asset-row-type").unwrap().size.height;
    let hash = ui.cx.debug_bounds("asset-hash").unwrap().size;
    assert!(
        (hash.height - line * 4.).abs() < px(1.),
        "the hash is {hash:?}, a line {line:?}"
    );
}

#[test]
fn the_uses_and_the_account_note_draw_their_mono_parts() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    ui.click("assets-tile-0");
    let session = ui.page(|p| p.detail.as_ref().unwrap().uses.as_ref().unwrap()[0].short_session());
    assert_family(&mut ui, "asset-use-session-0", &session, 11., true);
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    ui.click("assets-scope-account");
    assert_family(
        &mut ui,
        "assets-account-note-path",
        "~/.claude/projects/",
        11.,
        true,
    );
}

// ---- U12d4: the header and its ScopeToggle on the TS's lines ----------------

/// Where GPUI's 2x edge snap puts an absolute `y` (gpui-pre `taffy.rs`:
/// each box's edges are rounded to device pixels, midpoints toward zero).
fn snap(y: f32) -> f32 {
    let d = y * 2.;
    let r = if d.fract() == 0.5 {
        d.trunc()
    } else {
        d.round()
    };
    r / 2.
}

/// The header's boxes against Chromium's; each miss is a line in `wrong`.
struct Boxes<'a> {
    ui: &'a mut Ui,
    wrong: Vec<String>,
}

impl Boxes<'_> {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.ui
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// `selector`'s top below `parent`'s and its height: Chromium's
    /// (fractional, a line or a box centered in the header) where GPUI's
    /// 2x snap puts its edges.
    fn at(&mut self, selector: &str, parent: &str, top: f32, height: f32) {
        let (b, p) = (self.bounds(selector), self.bounds(parent));
        let p_top = f32::from(p.top());
        let (y0, y1) = (snap(p_top + top), snap(p_top + top + height));
        let want = (y0 - p_top, y1 - y0);
        let got = (f32::from(b.top() - p.top()), f32::from(b.size.height));
        if got != want {
            self.wrong.push(format!(
                "{selector} in {parent}: top {}, h {}; want top {}, h {} (Chromium {top}, {height})",
                got.0, got.1, want.0, want.1
            ));
        }
    }

    /// `selector`'s left edge `gap` px right of `prev`'s right edge.
    fn after(&mut self, selector: &str, prev: &str, gap: f32) {
        let got = f32::from(self.bounds(selector).left() - self.bounds(prev).right());
        if got != gap {
            self.wrong
                .push(format!("{selector} after {prev}: {got}; want {gap}"));
        }
    }

    /// `selector`'s left edge `left` px right of `parent`'s.
    fn left(&mut self, selector: &str, parent: &str, left: f32) {
        let got = f32::from(self.bounds(selector).left() - self.bounds(parent).left());
        if got != left {
            self.wrong
                .push(format!("{selector} in {parent}: left {got}; want {left}"));
        }
    }

    /// `selector`'s right edge `right` px left of `parent`'s.
    fn right(&mut self, selector: &str, parent: &str, right: f32) {
        let got = f32::from(self.bounds(parent).right() - self.bounds(selector).right());
        if got != right {
            self.wrong
                .push(format!("{selector} in {parent}: right {got}; want {right}"));
        }
    }

    /// `selector`'s width, at most 1 px over Chromium's (a text's box:
    /// CoreText's shaping, rounded up to the device pixel and snapped).
    fn width(&mut self, selector: &str, width: f32) {
        let got = f32::from(self.bounds(selector).size.width);
        if !(width..width + 1.).contains(&got) {
            self.wrong
                .push(format!("{selector}: w {got}; want {width} (+1)"));
        }
    }
}

/// U12d4: the header (page.tsx:39-60, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist; `par/cl-TOGGLE/scratch/measure/headers.out`),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:40, its icon and text `gap-1`), the `·`
///   (:43), "Assets" (:45), the count (:50), "loading…" (:51) and the
///   error (:52) are `text-xs`'s 16 px lines, 9.5 px down; Re-index (:56,
///   `border px-2 py-0.5`) 22 px, 6.5 down.
/// - the ScopeToggle (:46, ScopeToggle.tsx:36, `ml-2 inline-flex
///   items-center rounded-md border p-0.5 text-[10px]`): `text-[10px]`
///   sets no line, so it keeps `text-xs`'s unitless `calc(1 / 0.75)`,
///   13.33 px at 10 px. Its radios (:49, :63, `px-2 py-0.5 font-medium`)
///   are 17.33 px, 8.83 down; the toggle 23.33 px, 5.83 down. Both where
///   GPUI's 2x snap puts Chromium's edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`); `gap-3` between the pieces, 8 px more
///   before the toggle (`ml-2`); the radios 3 px inside the toggle (its
///   border and `p-0.5`) and side by side, each its text and `px-2`;
///   Re-index 16 px from the end (`ml-auto`, `px-4`); a text's box +1 px
///   at most (GPUI rounds a text's width up).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let (toggle, ws, acct) = (
        "assets-scope-toggle",
        "assets-scope-workspace",
        "assets-scope-account",
    );
    // Workspace picked.
    let mut wrong = header_boxes(FixtureAssetsData::demo(), |_| {}, &[]);
    // Account picked.
    wrong.extend(header_boxes(
        FixtureAssetsData::demo(),
        |ui| ui.click(acct),
        &[],
    ));
    // A failed read, then Re-index: "loading…" and the error.
    let data = FixtureAssetsData::demo();
    data.fail_list(Some("HTTP 400"));
    let held = data.clone();
    wrong.extend(header_boxes(
        data,
        move |ui| {
            held.fail_list(None);
            held.hold(Gate::List);
            ui.click("assets-reindex");
        },
        &[("assets-loading", 9.5, 16.), ("assets-error", 9.5, 16.)],
    ));

    // Across, in the demo.
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.left("assets-chat-link", "assets-header", 16.);
    b.width("assets-chat-link", 44.031_25);
    b.width("assets-dot", 2.421_875);
    b.width("assets-title", 38.437_5);
    b.after("assets-dot", "assets-chat-link", 12.);
    // The `Image` icon (14 px) between them.
    b.after("assets-title", "assets-dot", 12. + 14. + 12.);
    b.after(toggle, "assets-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.right(acct, toggle, 3.);
    b.width(ws, 68.437_5);
    b.width(acct, 55.031_25);
    b.after("assets-count", toggle, 12.);
    b.width("assets-count", 15.312_5);
    b.right("assets-reindex", "assets-header", 16.);
    b.width("assets-reindex", 83.687_5);
    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The header's boxes on the page over `data` after `act`: every piece's
/// top and height against Chromium's, and `more`'s.
fn header_boxes(
    data: FixtureAssetsData,
    act: impl FnOnce(&mut Ui),
    more: &[(&str, f32, f32)],
) -> Vec<String> {
    let head = "assets-header";
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("assets-chat-link", 9.5, 16.),
        ("assets-dot", 9.5, 16.),
        ("assets-title", 9.5, 16.),
        ("assets-scope-toggle", 5.828_125, 23.328_125),
        ("assets-scope-workspace", 8.828_125, 17.328_125),
        ("assets-scope-account", 8.828_125, 17.328_125),
        ("assets-count", 9.5, 16.),
        ("assets-reindex", 6.5, 22.),
    ];
    let mut app = app();
    let mut ui = open(&mut app, data);
    act(&mut ui);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at(head, "assets-screen", 0., 36.);
    for &(sel, top, height) in lines.iter().chain(more) {
        b.at(sel, head, top, height);
    }
    b.wrong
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

/// U21p13n: the search is the TS's `px-2 py-0.5` box around a bare `w-56`
/// input on the bar's `text-xs` line (page.tsx:77-84): 22 px, the text
/// 27 px in (the border, `px-2`, the 12 px icon and `gap-1.5`) on a 16 px
/// line 3 px down; not gpui-component's 32 px input spilling out of it.
#[test]
fn the_search_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAssetsData::demo());
    ui.assert_text_box("assets-search", 22., 27., 3., 16.);
}

/// GF669: only the images near the visible rows are loaded, and leaving the page
/// forgets them.
#[test]
fn only_the_images_near_the_visible_rows_are_kept() {
    let data = FixtureAssetsData::empty();
    data.set_page_size(200);
    for seed in 1..=200 {
        let row = image_row(seed, 80., 80., 900., f64::from(seed) * 1000., 1.);
        data.put_image(row, png(8, 8, |_, _| [seed as u8, 0, 0]));
    }
    let mut app = app();
    let mut ui = open(&mut app, data);
    assert_eq!(ui.page(|p| p.items.len()), 200);
    let loads = |ui: &Ui| {
        let calls = ui.data.calls();
        let images = calls.iter().filter(|c| matches!(c, Call::Image { .. }));
        images.count()
    };
    // Two windows' heights of six columns.
    assert!((60..=120).contains(&loads(&ui)), "{}", loads(&ui));
    let hashes: Vec<String> = ui.page(|p| p.items.iter().map(|a| a.hash.clone()).collect());
    assert!(ui.thumb(DEMO_CWD, &hashes[199]).is_none());
    let Some(Thumb::Ready(first)) = ui.thumb(DEMO_CWD, &hashes[0]) else {
        panic!("the first image is shown");
    };
    let drawn = first.drawn().expect("it is drawn");
    drop(first);

    // At the end, the last one is there and the first is gone.
    let at = ui.cx.debug_bounds("assets-body").unwrap().center();
    ui.cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        ..Default::default()
    });
    ui.settle();
    assert!(matches!(
        ui.thumb(DEMO_CWD, &hashes[199]),
        Some(Thumb::Ready(_))
    ));
    assert!(ui.thumb(DEMO_CWD, &hashes[0]).is_none());
    let tile = ui
        .cx
        .update(|window, _| window.has_image_atlas_entry(&drawn));
    assert!(!tile, "its texture is freed");

    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    assert!(ui.thumb(DEMO_CWD, &hashes[199]).is_none());
}
