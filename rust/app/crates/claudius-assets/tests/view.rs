//! The Assets page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the read on mount, the grid and its thumbnails, the count,
//! the type filter, the scope toggle (the Account note and its broken
//! thumbnails), the search, Re-index, Load more, the detail (its uses, a
//! use's link, Escape), the delete with its confirm (ok, cancelled and
//! failed; `claudius-dialog`'s keys: Escape, Enter, Tab, Space), a file's
//! Open, loading, empty, the error, the Chat link, the unmount, and the
//! mono family wherever the TS has `font-mono`. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_assets::AssetsData;
use claudius_assets::fixture::{Call, DEMO_CWD, FixtureAssetsData, Gate, demo_hash, file_row};
use claudius_assets::page::AssetsPage;
use claudius_assets::types::{Scope, TypeFilter};
use claudius_assets::view::{AssetsEvent, AssetsScreen, Thumb, columns};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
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
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx)
        });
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
    ui.screen(|s, _, cx| s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx));
    assert_eq!(ui.lists().len(), 2);
    assert!(ui.drawn("assets-header"));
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
