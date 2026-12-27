//! The Assets page's accessibility (U22k) through claudius-a11y's probe and
//! the keyboard, over the fixture: every control of
//! `app/[workspaceId]/assets/page.tsx`, `components/nav/ScopeToggle.tsx`,
//! `components/files/FileGrid.tsx` and `components/files/FileDetail.tsx`
//! has the TS's role, name and state; Tab walks them in the DOM's order and
//! Enter or Space presses the focused one; a mouse press focuses the
//! control it lands on, as Chromium's does (U22j2). macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use chrono::Local;
use claudius_a11y::{Role, Toggled, probe};
use claudius_assets::AssetsData;
use claudius_assets::fixture::{Call, DEMO_CWD, FixtureAssetsData, Gate, demo_hash, demo_route};
use claudius_assets::page::AssetsPage;
use claudius_assets::types::{IaScope, TypeFilter, fmt_size};
use claudius_assets::view::{AssetsEvent, AssetsScreen, REINDEX_TITLE};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px,
    size,
};
use gpui_apple::AppleTextSystem;

/// The page in a host that tracks the focus, as the shell does: its root
/// has the focus on arrival (not a tab stop), and Tab starts from it.
struct Host {
    focus: FocusHandle,
    screen: Entity<AssetsScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.screen.clone())
    }
}

struct Ui {
    host: FocusHandle,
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
    probe::enable();
    let assets: Arc<dyn AssetsData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| AssetsScreen::new(assets, cx)),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    let (host, screen) = cx.read(|cx| {
        let h = host.read(cx);
        (h.focus.clone(), h.screen.clone())
    });
    cx.update(|window, cx| window.focus(&host, cx));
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
        host,
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

fn demo(app: &mut TestAppContext) -> Ui {
    open(app, FixtureAssetsData::demo())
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

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    /// The mouse's press alone (what moves the focus), then its release.
    fn press_at(&mut self, selector: &str) -> Option<FocusHandle> {
        let b = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx
            .simulate_mouse_down(b.center(), MouseButton::Left, Modifiers::none());
        self.settle();
        let focused = self.focused();
        self.cx
            .simulate_mouse_up(b.center(), MouseButton::Left, Modifiers::none());
        self.settle();
        focused
    }

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
    }

    /// A key's press and release (GPUI clicks on the release).
    fn key(&mut self, key: &'static str) {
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

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn page<T>(&mut self, f: impl FnOnce(&AssetsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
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

    fn detail_open(&mut self) -> bool {
        self.page(|p| p.detail.is_some())
    }
}

/// A control Tab reaches and Enter, Space or VoiceOver presses.
fn assert_control(s: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!(s.role(), Some(role), "{name}");
    assert_eq!(s.name(), Some(name));
    assert!(s.focusable() && s.clickable(), "{name}");
    assert!(!s.disabled(), "{name}");
}

// ---- roles, names and states ------------------------------------------------

#[test]
fn the_header_and_the_filters_are_named_as_in_ts() {
    let mut app = app();
    let mut ui = demo(&mut app);
    // page.tsx:40.
    let chat = ui.find("assets-chat-link");
    assert_control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    // page.tsx:53-59: named by its text, described by its `title`.
    let reindex = ui.find("assets-reindex");
    assert_control(&reindex, Role::Button, "Re-index");
    assert_eq!(reindex.description(), Some(REINDEX_TITLE));
    assert_eq!(REINDEX_TITLE, "Re-scan project JSONLs and refresh");
    // page.tsx:63-76: no pressed state in the TS, so none here.
    for t in ["all", "image", "file"] {
        let b = ui.find(&format!("assets-type-{t}"));
        assert_control(&b, Role::Button, t);
        assert_eq!(b.toggled(), None, "{t}");
        assert_eq!(b.description(), None, "{t}");
    }
}

#[test]
fn the_scope_toggle_is_a_radio_group() {
    let mut app = app();
    let mut ui = demo(&mut app);
    // ScopeToggle.tsx:32-42.
    let group = ui.find("assets-scope-toggle");
    assert_eq!(group.role(), Some(Role::RadioGroup));
    assert_eq!(group.name(), Some("Scope"));
    assert!(!group.focusable() && !group.clickable());
    // ScopeToggle.tsx:43-70.
    let ws = ui.find("assets-scope-workspace");
    let acc = ui.find("assets-scope-account");
    assert_control(&ws, Role::RadioButton, "Workspace");
    assert_control(&acc, Role::RadioButton, "Account");
    assert_eq!(ws.toggled(), Some(Toggled::True));
    assert_eq!(acc.toggled(), Some(Toggled::False));
    ui.click("assets-scope-account");
    assert_eq!(
        ui.find("assets-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        ui.find("assets-scope-account").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn a_tile_is_a_button_named_by_its_content() {
    let mut app = app();
    let mut ui = demo(&mut app);
    // FileGrid.tsx:33-63: the `<img alt>`, then the strip's hash and size.
    let image = ui.page(|p| p.items[0].clone());
    assert!(image.is_image());
    let h8 = &demo_hash(1)[..8];
    let name = format!("{h8} {h8} {}", fmt_size(image.size_bytes));
    assert_control(&ui.find("assets-tile-0"), Role::Button, &name);
    // A file: its media type instead of the image.
    let pdf = ui.page(|p| p.items[2].clone());
    let name = format!(
        "application/pdf {} {}",
        &demo_hash(10)[..8],
        fmt_size(pdf.size_bytes)
    );
    assert_control(&ui.find("assets-tile-2"), Role::Button, &name);
}

#[test]
fn load_more_is_a_button() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.set_page_size(4);
    let mut ui = open(&mut app, data);
    // page.tsx:100-105.
    assert_control(&ui.find("assets-load-more"), Role::Button, "Load more");
}

#[test]
fn the_detail_is_a_named_dialog_with_its_links_and_delete() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.click("assets-tile-0");
    // FileDetail.tsx:59-64: the Overlay, named by its title.
    let asset = ui.page(|p| p.detail.as_ref().unwrap().asset.clone());
    let dialog = ui.find("asset-detail");
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert_eq!(dialog.name(), Some(asset.title().as_str()));
    assert_eq!(asset.title(), format!("{}\u{2026}", &demo_hash(1)[..16]));
    assert!(dialog.modal());
    // FileDetail.tsx:113-122: each use is a link named by its two spans.
    let uses = ui.page(|p| p.detail.as_ref().unwrap().uses.clone().unwrap());
    assert_eq!(uses.len(), 3);
    for (i, u) in uses.iter().enumerate() {
        let name = format!("{} {}", u.short_session(), u.detail(&Local));
        assert!(
            name.starts_with("3fa85f6") && name.contains("\u{2026} #"),
            "{name}"
        );
        assert_control(&ui.find(&format!("asset-use-{i}")), Role::Link, &name);
    }
    // FileDetail.tsx:129-135.
    assert_control(
        &ui.find("asset-delete"),
        Role::Button,
        "Delete from gallery",
    );
    ui.click("asset-detail-close");

    // FileDetail.tsx:72-79: a file's "Open" is a link.
    ui.click("assets-tile-2");
    assert_control(&ui.find("asset-open"), Role::Link, "Open");
}

#[test]
fn delete_is_disabled_while_it_runs() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.hold(Gate::Delete);
    let mut ui = open(&mut app, data.clone());
    ui.click("assets-tile-0");
    ui.click("asset-delete");
    ui.click("assets-confirm-ok");
    assert!(ui.page(|p| p.detail.as_ref().unwrap().deleting));
    // FileDetail.tsx:131: `disabled={deleting}`, "Deleting…".
    let b = ui.find("asset-delete");
    assert_eq!(b.role(), Some(Role::Button));
    assert_eq!(b.name(), Some("Deleting\u{2026}"));
    assert!(b.disabled());
    assert!(!b.clickable());
    // A press on it asks nothing.
    ui.click("asset-delete");
    assert!(!ui.drawn("assets-confirm"));
    // Tab skips it: X, the three uses, then X again (Space closes).
    ui.tab(5);
    ui.key("space");
    assert!(!ui.detail_open(), "the fifth Tab is back on the X");
    data.release(Gate::Delete);
    ui.settle();
}

// ---- the keyboard -------------------------------------------------------------

/// The page after `n` Tabs and a press of `key`.
fn tabbed(app: &mut TestAppContext, n: usize, key: &'static str) -> Ui {
    let mut ui = demo(app);
    assert_eq!(ui.focused(), Some(ui.host.clone()), "the host's root");
    ui.tab(n);
    ui.key(key);
    ui
}

#[test]
fn tab_walks_the_page_in_the_dom_order() {
    // page.tsx:40: the Chat link.
    let ui = tabbed(&mut app(), 1, "space");
    assert_eq!(ui.events(), [AssetsEvent::Navigate("/".into())]);
    // ScopeToggle.tsx:43, :57: Workspace (already on), then Account.
    let mut ui = tabbed(&mut app(), 2, "space");
    assert_eq!(ui.page(|p| p.ia_scope()), IaScope::Workspace);
    assert!(ui.events().is_empty());
    let mut ui = tabbed(&mut app(), 3, "space");
    assert_eq!(ui.page(|p| p.ia_scope()), IaScope::Account);
    // page.tsx:53: Re-index reads again, with the backfill.
    let ui = tabbed(&mut app(), 4, "space");
    assert_eq!(ui.lists().len(), 2);
    assert!(ui.lists()[1].backfill && !ui.lists()[0].backfill);
    // page.tsx:63-76: all, image, file.
    let mut ui = tabbed(&mut app(), 5, "space");
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::All);
    assert_eq!(ui.lists().len(), 1);
    let mut ui = tabbed(&mut app(), 6, "space");
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::Image);
    let mut ui = tabbed(&mut app(), 7, "space");
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::File);
    // page.tsx:79: the search field takes what is typed.
    let mut app8 = app();
    let mut ui = demo(&mut app8);
    ui.tab(8);
    ui.cx.simulate_input("ab");
    ui.settle();
    assert_eq!(ui.page(|p| p.query.clone()), "ab");
    // FileGrid.tsx:33: the tiles, in order.
    let mut ui = tabbed(&mut app(), 9, "space");
    assert_eq!(
        ui.page(|p| p.detail.as_ref().map(|d| d.asset.hash.clone())),
        Some(demo_hash(1))
    );
    let mut ui = tabbed(&mut app(), 11, "space");
    assert_eq!(
        ui.page(|p| p.detail.as_ref().map(|d| d.asset.hash.clone())),
        Some(demo_hash(10))
    );
}

#[test]
fn enter_presses_the_focused_control_too() {
    let mut ui = tabbed(&mut app(), 3, "enter");
    assert_eq!(ui.page(|p| p.ia_scope()), IaScope::Account);
    let mut ui = tabbed(&mut app(), 9, "enter");
    assert!(ui.detail_open());
}

#[test]
fn load_more_comes_after_the_tiles() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.set_page_size(4);
    let mut ui = open(&mut app, data);
    // 8 header and filter stops, 4 tiles, then page.tsx:100.
    ui.tab(13);
    ui.key("space");
    assert_eq!(ui.page(|p| p.items.len()), 8);
    assert!(!ui.detail_open());
}

#[test]
fn tab_walks_the_detail_in_the_dom_order() {
    // Overlay.tsx:183: the X first.
    let mut app1 = app();
    let mut ui = demo(&mut app1);
    ui.click("assets-tile-0");
    ui.tab(1);
    ui.key("space");
    assert!(!ui.detail_open());
    // FileDetail.tsx:113: the uses.
    let mut app2 = app();
    let mut ui = demo(&mut app2);
    ui.click("assets-tile-0");
    ui.tab(3);
    ui.key("enter");
    let sid = format!("{:08x}-4e1c-4b8a-9d3f-{:012x}", 0x3fa8_5f65, 1);
    assert_eq!(
        ui.events(),
        [AssetsEvent::Navigate(format!("/?session={sid}&at=msg-1-1"))]
    );
    // FileDetail.tsx:129: Delete last; the Tab after it wraps to the X (the
    // page behind the modal is not reached).
    let mut app3 = app();
    let mut ui = demo(&mut app3);
    ui.click("assets-tile-0");
    ui.tab(5);
    ui.key("space");
    assert!(ui.drawn("assets-confirm"));
    ui.click("assets-confirm-cancel");
    let mut app4 = app();
    let mut ui = demo(&mut app4);
    ui.click("assets-tile-0");
    ui.tab(6);
    ui.key("space");
    assert!(!ui.detail_open(), "the sixth Tab wraps to the X");
    // FileDetail.tsx:72: a file's Open, between the X and Delete.
    let mut app5 = app();
    let mut ui = demo(&mut app5);
    ui.click("assets-tile-2");
    ui.tab(2);
    ui.key("space");
    assert_eq!(
        ui.events(),
        [AssetsEvent::Open {
            cwd: DEMO_CWD.into(),
            hash: demo_hash(10),
            media_type: "application/pdf".into()
        }]
    );
}

// ---- the mouse (U22j2) ------------------------------------------------------

/// The focus each of the first `n` Tabs from the host's root reaches, in
/// order (`[0]` is the Chat link); the root has the focus again after.
fn stops(ui: &mut Ui, n: usize) -> Vec<FocusHandle> {
    let host = ui.host.clone();
    ui.cx.update(|window, cx| window.focus(&host, cx));
    ui.settle();
    let mut out = Vec::new();
    for _ in 0..n {
        ui.tab(1);
        out.push(ui.focused().expect("a stop"));
    }
    ui.cx.update(|window, cx| window.focus(&host, cx));
    ui.settle();
    out
}

/// Chromium focuses a pressed `<button>` or `<a href>`, with the mouse's
/// press, before its click (claudius-a11y's rule for every page, U22j2),
/// and the next Tab goes on from it.
#[test]
fn a_press_on_a_page_control_gives_it_the_focus() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let stops = stops(&mut ui, 9);
    for (id, at) in [
        ("assets-chat-link", 0),
        ("assets-scope-account", 2),
        ("assets-reindex", 3),
        ("assets-type-image", 5),
    ] {
        assert_eq!(ui.press_at(id), Some(stops[at].clone()), "{id}");
    }
    assert_eq!(ui.page(|p| p.ia_scope()), IaScope::Account);
    assert_eq!(ui.page(|p| p.type_filter), TypeFilter::Image);
    // From "image", the next Tabs are "file" and the search field.
    ui.tab(2);
    let field = stops[7].clone();
    assert_eq!(ui.focused(), Some(field.clone()));
    // A press takes the focus out of the field too, as Chromium takes it
    // out of an `<input>`: what is typed after goes nowhere.
    for (id, at) in [
        ("assets-scope-workspace", 1),
        ("assets-type-file", 6),
        ("assets-type-all", 4),
    ] {
        assert_eq!(ui.press_at(id), Some(stops[at].clone()), "{id}");
    }
    ui.cx.simulate_input("ab");
    ui.settle();
    assert_eq!(ui.page(|p| p.query.clone()), "");
    // A tile's press focuses it; its click opens the detail, which takes
    // the focus (Escape closes it).
    assert_eq!(ui.press_at("assets-tile-0"), Some(stops[8].clone()));
    assert!(ui.detail_open());
    let panel = ui.focused().expect("the detail");
    assert!(!stops.contains(&panel));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.detail_open());
}

#[test]
fn a_press_on_load_more_gives_it_the_focus() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    data.set_page_size(4);
    let mut ui = open(&mut app, data);
    // 8 header and filter stops, 4 tiles, then Load more.
    let stops = stops(&mut ui, 13);
    ui.tab(8);
    assert_eq!(ui.focused(), Some(stops[7].clone()), "the search field");
    assert_eq!(ui.press_at("assets-load-more"), Some(stops[12].clone()));
    assert_eq!(ui.page(|p| p.items.len()), 8);
}

#[test]
fn a_press_in_the_detail_gives_the_focus_to_the_control() {
    let mut app = app();
    let mut ui = demo(&mut app);
    // A file's detail (FileDetail.tsx:72): the X, Open, its use, Delete.
    ui.click("assets-tile-2");
    let panel = ui.focused().expect("the detail");
    let mut stops = Vec::new();
    for _ in 0..3 {
        ui.tab(1);
        stops.push(ui.focused().expect("a stop"));
    }
    assert!(!stops.contains(&panel));
    let (open, delete) = (stops[1].clone(), stops.last().unwrap().clone());
    // From the X, a press on Open focuses it; its click opens the file.
    ui.cx.update(|window, cx| window.focus(&stops[0], cx));
    ui.settle();
    assert_eq!(ui.press_at("asset-open"), Some(open.clone()));
    assert_eq!(ui.events().len(), 1);
    // Delete's press focuses it; its click asks.
    assert_eq!(ui.press_at("asset-delete"), Some(delete));
    assert!(ui.drawn("assets-confirm"));
    ui.click("assets-confirm-cancel");
    // A press on the panel's text gives the focus to the panel, as a press
    // on a dialog's text in Chromium focuses the nearest focusable
    // ancestor (the Overlay's `tabIndex={-1}` panel).
    assert_eq!(ui.press_at("asset-hash"), Some(panel));
    ui.click("asset-detail-close");

    // A use's link too: the press focuses it, the click goes to it.
    ui.click("assets-tile-0");
    ui.tab(2);
    let link = ui.focused().expect("the first use");
    ui.tab(1);
    assert_eq!(ui.press_at("asset-use-0"), Some(link));
    assert!(!ui.detail_open());
}

// ---- U22k2a: the page's scroll areas follow Tab's focus ---------------------

/// Tab, pressed and released, until `id`'s end is at `area`'s end: how
/// many it took. Until then `id` stays below the area.
fn tab_until_shown(ui: &mut Ui, id: &str, area: gpui::Bounds<gpui::Pixels>) -> usize {
    let mut steps = 0;
    loop {
        let at = ui.find(id).bounds.unwrap();
        if at.bottom() == area.bottom() {
            return steps;
        }
        assert!(at.bottom() > area.bottom(), "step {steps}: {id} is above?");
        assert!(steps < 80, "{id} never came into view");
        ui.key("tab");
        steps += 1;
    }
}

/// The gallery (page.tsx's `overflow-auto` body): the first tile of the
/// last row, below the fold, comes into view by its end when Tab reaches
/// it (the tiles of a row end together, so the row's first shows them
/// all).
#[test]
fn tab_scrolls_the_focused_tile_into_the_gallery() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.cx.simulate_resize(size(px(1280.), px(330.)));
    ui.settle();
    let area = ui.find("assets-body").bounds.unwrap();
    let first = ui.find("assets-tile-0").bounds.unwrap();
    assert!(first.top() >= area.top());
    let last = ui.find("assets-tile-10").bounds.unwrap();
    assert!(
        last.bottom() > area.bottom() && last.size.height < area.size.height,
        "{last:?} {area:?}"
    );
    // The first tile of that row is the first one Tab reaches.
    let row_start = (0..=10)
        .find(|i| ui.find(&format!("assets-tile-{i}")).bounds.unwrap().top() == last.top())
        .unwrap();
    assert!(row_start > 0);
    let id = format!("assets-tile-{row_start}");
    let steps = tab_until_shown(&mut ui, &id, area);
    assert!(steps > 0);
    assert!(ui.find("assets-tile-0").bounds.unwrap().top() < first.top());
    let hash = ui.page(|p| p.items[row_start].hash.clone());
    ui.key("enter");
    assert_eq!(
        ui.page(|p| p.detail.as_ref().map(|d| d.asset.hash.clone())),
        Some(hash),
        "the tile Tab focused is the one that was shown"
    );
}

/// The detail's uses (FileDetail.tsx:106, `max-h-48 overflow-auto`).
#[test]
fn tab_scrolls_the_focused_use_into_the_uses_list() {
    let mut app = app();
    let data = FixtureAssetsData::demo();
    let uses = (0..20)
        .map(|i| claudius_assets::types::UseRow {
            session_id: format!("{:08x}-4e1c-4b8a-9d3f-{:012x}", 0x3fa8_5f64 + i, i),
            message_uuid: format!("msg-{i}"),
            ordinal: 1.0,
            occurred_ms: 1_700_000_000_000.0 + i as f64,
        })
        .collect();
    data.set_uses(&demo_hash(1), uses);
    let mut ui = open(&mut app, data);
    ui.click("assets-tile-0");
    let area = ui.find("asset-uses").bounds.unwrap();
    assert!(ui.find("asset-use-15").bounds.unwrap().top() > area.bottom());
    let steps = tab_until_shown(&mut ui, "asset-use-15", area);
    assert!(steps > 0);
    let href = ui.page(|p| p.detail.as_ref().unwrap().uses.as_ref().unwrap()[15].href());
    ui.key("enter");
    assert_eq!(
        ui.events(),
        [AssetsEvent::Navigate(href)],
        "the link Tab focused is the one that was shown"
    );
}
