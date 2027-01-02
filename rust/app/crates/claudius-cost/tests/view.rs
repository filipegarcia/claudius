//! The Cost page in a headless window (`TestAppContext`, CoreText) over the
//! fixture: what each state draws (loading, data, empty, errors, the
//! account scope, the limits panel), the clicks (the toggles, the sort and
//! the pager, Refresh, Refresh prices, the links), the 30 s poll, typing
//! and saving the limits (the `cc-parity-2.1.214-tool-caps` and
//! `cc-parity-2.1.245-loops-breakdown` e2e specs), the unmount, and the
//! header's two toggles on the TS's lines (U14a1). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_cost::data::CostData;
use claudius_cost::fixture::{Answer, Call, DEMO_CWD, FixtureCostData};
use claudius_cost::page::{Scope, SortKey, View};
use claudius_cost::types::{LimitsInput, LimitsState, LoopRow};
use claudius_cost::view::{ACCOUNT_USAGE_URL, CostEvent, CostScreen, RouteInfo};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

fn now() -> f64 {
    NOW
}

struct Ui {
    screen: Entity<CostScreen>,
    data: FixtureCostData,
    events: Arc<Mutex<Vec<CostEvent>>>,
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
    });
    cx
}

fn route(cwd: Option<&str>) -> Option<RouteInfo> {
    Some(RouteInfo {
        workspace: WS.into(),
        cwd: cwd.map(str::to_owned),
    })
}

fn open(app: &mut TestAppContext, data: FixtureCostData) -> Ui {
    let cost: Arc<dyn CostData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut s = CostScreen::new(cost, cx);
                    s.set_clock(now);
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(3000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &CostEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.sync(route(Some(DEMO_CWD)), ThemeName::Dark, cx)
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

    fn type_into(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_keystrokes("cmd-a backspace");
        self.cx.simulate_input(text);
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&claudius_cost::page::CostPage) -> T) -> T {
        self.cx
            .update(|_, cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn events(&self) -> Vec<CostEvent> {
        self.events.lock().unwrap().clone()
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.count(f)
    }
}

#[test]
fn the_spend_view_draws_the_report() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Cost(DEMO_CWD.into()),
            Call::PriceStatus,
            Call::Loops(DEMO_CWD.into()),
        ]
    );
    assert!(ui.page(|p| !p.loading && p.data.is_some() && p.price_status.is_some()));
    for s in [
        "cost-tile-total",
        "cost-tile-today",
        "cost-tile-week",
        "cost-tile-month",
        "cost-chart-box",
        "cost-sessions",
        "cost-pager",
        "cost-models",
        "loops-breakdown-table",
        "cost-price-line",
        "cost-refresh-prices",
        "cost-footer-note",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    for s in [
        "cost-refreshing",
        "cost-error",
        "cost-chart-pending",
        "cost-chart-empty",
        "cost-sessions-empty",
        "loops-breakdown-loading",
        "cost-pricing-override-badge",
        "limits-panel",
    ] {
        assert!(!ui.drawn(s), "{s}");
    }
    // 25 rows of 32 on the first page; the 3 loops.
    assert!(ui.drawn("loops-breakdown-row"));
    assert_eq!(
        ui.page(|p| p.spend.as_ref().unwrap().loops.rows.as_ref().map(Vec::len)),
        Some(3)
    );
    // The chart pinned its "today".
    assert_eq!(
        ui.page(|p| p.spend.as_ref().unwrap().chart_today),
        Some(NOW)
    );
}

#[test]
fn loading_then_the_states_of_an_empty_project() {
    let app = &mut app();
    let data = FixtureCostData::empty();
    data.set_cost(Answer::Pending);
    data.set_loops(Answer::Pending);
    let mut ui = open(app, data.clone());
    for s in [
        "cost-refreshing",
        "cost-chart-pending",
        "cost-sessions-empty",
        "cost-models-empty",
        "loops-breakdown-loading",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    // The answers land on the next request (Refresh).
    data.set_cost(Answer::Ready(Ok(Default::default())));
    data.set_loops(Answer::Ready(Ok(Some(Vec::new()))));
    ui.click("cost-refresh");
    assert!(!ui.drawn("cost-refreshing"));
    assert!(ui.drawn("cost-chart-empty"));
    assert!(ui.drawn("cost-sessions-empty"));
    assert!(!ui.drawn("cost-pager"));
    // The loops' fetch was the mount's, still pending.
    assert!(ui.drawn("loops-breakdown-loading"));
    ui.click("cost-scope-account");
    ui.click("cost-scope-workspace");
    assert!(ui.drawn("loops-breakdown-empty"));
}

#[test]
fn errors_show_where_the_ts_shows_them() {
    let app = &mut app();
    let data = FixtureCostData::empty();
    data.set_cost(Answer::Ready(Err("HTTP 500".into())));
    data.set_loops(Answer::Ready(Err("HTTP 400".into())));
    data.set_limits(Answer::Ready(Err("Failed to fetch".into())));
    let mut ui = open(app, data);
    assert!(ui.drawn("cost-error"));
    assert!(ui.drawn("loops-breakdown-error"));
    assert!(
        ui.drawn("cost-chart-pending"),
        "no data yet: the empty chart box"
    );
    assert_eq!(ui.page(|p| p.error.clone()), Some("HTTP 500".into()));
    ui.click("cost-view-limits");
    assert!(ui.drawn("limits-error"));
    assert!(ui.drawn("limits-audit-empty"));
}

#[test]
fn the_account_scope_and_its_links() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.click("cost-scope-account");
    assert!(ui.drawn("cost-account-card"));
    assert!(!ui.drawn("cost-sessions"));
    assert_eq!(ui.page(|p| p.scope), Scope::Account);
    ui.click("cost-account-open");
    ui.click("cost-account-usage");
    ui.click("cost-back");
    assert_eq!(
        ui.events(),
        vec![
            CostEvent::External(ACCOUNT_USAGE_URL.into()),
            CostEvent::External(ACCOUNT_USAGE_URL.into()),
            CostEvent::Navigate("/".into()),
        ]
    );
    // The scope toggle hides on Limits.
    ui.click("cost-view-limits");
    assert!(!ui.drawn("cost-scope-workspace"));
    assert!(ui.drawn("limits-panel"));
}

#[test]
fn the_session_and_loop_links_open_the_chat() {
    let app = &mut app();
    let data = FixtureCostData::demo_at(NOW);
    data.set_loops(Answer::Ready(Ok(Some(vec![LoopRow {
        session_id: "11111111-2222".into(),
        session_title: Some("Watch CI until green".into()),
        run_count: 14.0,
        total_tokens: 182_000.0,
        tokens_per_run: 13_000.0,
        last_run: NOW - 60_000.0,
        last_prompt: "/loop watch".into(),
    }]))));
    let mut ui = open(app, data);
    ui.click("loops-session-11111111-2222");
    let first = ui.page(|p| {
        p.spend
            .as_ref()
            .unwrap()
            .table
            .slice(&p.data.as_ref().unwrap().by_session)[0]
            .session_id
            .clone()
    });
    ui.click(&format!("cost-session-{first}"));
    assert_eq!(
        ui.events(),
        vec![
            CostEvent::Navigate("/?session=11111111-2222".into()),
            CostEvent::Navigate(format!("/?session={first}")),
        ]
    );
}

#[test]
fn sorting_and_paging_the_sessions() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.click("cost-sort-numTurns");
    assert_eq!(
        ui.page(|p| p.spend.as_ref().map(|b| (b.table.sort_key, b.table.dir))),
        Some((SortKey::NumTurns, -1))
    );
    ui.click("cost-sort-numTurns");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.dir), 1);
    ui.click("cost-page-next");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 1);
    ui.click("cost-page-next");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 1);
    ui.click("cost-page-prev");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 0);
}

#[test]
fn refresh_and_the_poll() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    let costs = |ui: &Ui| ui.count(|c| matches!(c, Call::Cost(_)));
    assert_eq!(costs(&ui), 1);
    ui.click("cost-refresh");
    assert_eq!(costs(&ui), 2);
    ui.cx.executor().advance_clock(Duration::from_secs(29));
    ui.settle();
    assert_eq!(costs(&ui), 2);
    ui.cx.executor().advance_clock(Duration::from_secs(1));
    ui.settle();
    assert_eq!(costs(&ui), 3);
    ui.cx.executor().advance_clock(Duration::from_secs(30));
    ui.settle();
    assert_eq!(costs(&ui), 4);
    // Leaving the route unmounts the page and stops the poll.
    ui.cx.update(|_, cx| {
        ui.screen
            .update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx))
    });
    ui.settle();
    assert!(!ui.drawn("cost-tile-total"));
    assert!(ui.cx.update(|_, cx| ui.screen.read(cx).page().is_none()));
    ui.cx.executor().advance_clock(Duration::from_secs(90));
    ui.settle();
    assert_eq!(costs(&ui), 4);
    // Coming back mounts a fresh page (Spend, Workspace, loading).
    ui.cx.update(|_, cx| {
        ui.screen.update(cx, |s, cx| {
            s.sync(route(Some(DEMO_CWD)), ThemeName::Dark, cx)
        })
    });
    ui.settle();
    assert_eq!(costs(&ui), 5);
    assert_eq!(
        ui.page(|p| (p.view, p.scope)),
        (View::Spend, Scope::Workspace)
    );
}

#[test]
fn a_new_workspace_remounts_and_a_new_cwd_refetches() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.click("cost-view-limits");
    ui.type_into("limits-max-subagents", "77");
    ui.data
        .set_limits(Answer::Ready(Ok(Some(LimitsState::default()))));
    ui.cx.update(|_, cx| {
        ui.screen.update(cx, |s, cx| {
            s.sync(route(Some("/moved")), ThemeName::Dark, cx)
        })
    });
    ui.settle();
    // The fields are the new folder's, without the old one's text (GF205).
    let fields = ui.cx.update(|_, cx| ui.screen.read(cx).field_values(cx));
    assert_eq!(fields, [""; 4]);
    // The same workspace: the hooks follow the cwd, the view stays.
    assert_eq!(ui.page(|p| p.view), View::Limits);
    assert!(ui.data.calls().contains(&Call::Cost("/moved".into())));
    assert!(ui.data.calls().contains(&Call::Limits("/moved".into())));
    ui.cx.update(|_, cx| {
        ui.screen.update(cx, |s, cx| {
            s.sync(
                Some(RouteInfo {
                    workspace: "wks_other".into(),
                    cwd: Some("/other".into()),
                }),
                ThemeName::Light,
                cx,
            )
        })
    });
    ui.settle();
    assert_eq!(ui.page(|p| p.view), View::Spend);
    assert!(ui.data.calls().contains(&Call::Loops("/other".into())));
}

/// Coming back to the route, or onto another workspace's Cost page, opens
/// the body at the top, as the browser's new page (page.tsx:128; the TS's
/// workspace switch loads a new document, useWorkspaces.ts:157-181),
/// though the screen's scroll handle outlives the page it scrolled
/// (U21p6c). The host's frames of the shown page, a new cwd's included,
/// keep the reader's offset.
#[test]
fn coming_back_to_the_page_opens_its_body_at_the_top() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.cx.simulate_resize(size(px(1440.), px(500.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("cost-tile-total").unwrap().origin.y;
    let screen = ui.screen.clone();
    let scroll = |ui: &mut Ui, y: f32| {
        ui.cx
            .update(|_, cx| screen.update(cx, |s, _| s.scroll_to(y)));
        ui.settle();
    };
    let sync = |ui: &mut Ui, info: Option<RouteInfo>| {
        ui.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.sync(info, ThemeName::Dark, cx)));
        ui.settle();
    };
    let mounts = |ui: &Ui| ui.count(|c| *c == Call::PriceStatus);
    let at_top = top(&mut ui);

    // The shown page, scrolled: the host's frames keep the offset, and so
    // does a new cwd (the same page; its hooks refetch).
    scroll(&mut ui, 300.);
    sync(&mut ui, route(Some(DEMO_CWD)));
    sync(&mut ui, route(Some("/moved")));
    assert!(ui.data.calls().contains(&Call::Cost("/moved".into())));
    assert_eq!(mounts(&ui), 1);
    assert_eq!(top(&mut ui), at_top - px(300.));

    // Leave, then come back: a new page, at the top.
    sync(&mut ui, None);
    assert!(!ui.drawn("cost-tile-total"));
    sync(&mut ui, route(Some(DEMO_CWD)));
    assert_eq!(mounts(&ui), 2);
    assert_eq!(top(&mut ui), at_top);

    // Onto another workspace's Cost page: a new page, at the top too.
    let other = || {
        Some(RouteInfo {
            workspace: "wks_other".into(),
            cwd: Some(DEMO_CWD.into()),
        })
    };
    scroll(&mut ui, 300.);
    sync(&mut ui, other());
    assert_eq!(mounts(&ui), 3);
    assert_eq!(top(&mut ui), at_top);

    // It scrolls, and its frames keep the offset.
    scroll(&mut ui, 300.);
    sync(&mut ui, other());
    assert_eq!(top(&mut ui), at_top - px(300.));
}

#[test]
fn refresh_prices_shows_its_message() {
    let app = &mut app();
    let data = FixtureCostData::demo_at(NOW);
    let mut ui = open(app, data.clone());
    assert!(!ui.drawn("cost-refresh-prices-spin"));
    ui.click("cost-refresh-prices");
    assert!(ui.drawn("cost-price-msg"));
    assert!(!ui.drawn("cost-refresh-prices-spin"));
    assert_eq!(
        ui.page(|p| p.price_msg.clone()),
        Some("Updated 87 prices".into())
    );
    // The status again, and the report repriced.
    assert_eq!(ui.count(|c| matches!(c, Call::PriceStatus)), 2);
    assert_eq!(ui.count(|c| matches!(c, Call::Cost(_))), 2);
    // While the POST is out: busy, and a second click does nothing.
    data.set_refresh(Answer::Pending);
    ui.click("cost-refresh-prices");
    assert!(ui.page(|p| p.price_busy && p.price_msg.is_none()));
    // The icon turns while it's out (`animate-spin`).
    assert!(ui.drawn("cost-refresh-prices-spin"));
    ui.click("cost-refresh-prices");
    assert_eq!(ui.count(|c| matches!(c, Call::RefreshPrices)), 2);
}

#[test]
fn the_limits_panel_saves_the_tool_caps() {
    let app = &mut app();
    // cc-parity-2.1.214-tool-caps.spec.ts: empty caps, type 50 and 10,
    // Save, "Saved.", and the values come back on a fresh panel.
    let data = FixtureCostData::demo_at(NOW);
    data.set_limits(Answer::Ready(Ok(Some(LimitsState::default()))));
    let mut ui = open(app, data.clone());
    ui.click("cost-view-limits");
    assert_eq!(ui.data.calls().last(), Some(&Call::Limits(DEMO_CWD.into())));
    assert!(ui.drawn("limits-panel"));
    assert!(ui.drawn("limits-audit-empty"));
    assert!(!ui.drawn("limits-saved"));
    assert!(!ui.drawn("limits-breach"));
    assert_eq!(
        ui.page(|p| p.limits.as_ref().unwrap().inputs.clone()),
        ["", "", "", ""].map(String::from)
    );
    ui.type_into("limits-max-web-searches", "50");
    ui.type_into("limits-max-subagents", "10");
    assert_eq!(
        ui.page(|p| p.limits.as_ref().unwrap().inputs.clone()),
        ["", "", "50", "10"].map(String::from)
    );
    ui.click("limits-save");
    assert!(ui.drawn("limits-saved"));
    assert_eq!(
        ui.data.calls().last(),
        Some(&Call::SaveLimits(
            DEMO_CWD.into(),
            LimitsInput {
                project_daily_usd: 0.0,
                session_usd: 0.0,
                max_web_searches: 50.0,
                max_subagents: 10.0,
                base: Some([0.0; 4]),
            }
        ))
    );
    // A fresh panel reads the saved caps back into its fields.
    ui.click("cost-view-spend");
    ui.click("cost-view-limits");
    assert!(!ui.drawn("limits-saved"));
    assert_eq!(
        ui.page(|p| p.limits.as_ref().unwrap().inputs.clone()),
        ["", "", "50", "10"].map(String::from)
    );
    let shown: Vec<String> = ui.cx.update(|_, cx| ui.screen.read(cx).field_values(cx));
    assert_eq!(shown, ["", "", "50", "10"]);
}

#[test]
fn the_breach_banner_and_the_audit_log() {
    let app = &mut app();
    let data = FixtureCostData::demo_at(NOW);
    let mut l = claudius_cost::fixture::demo_limits(NOW);
    l.limits.project_daily_usd = Some(1.0);
    data.set_limits(Answer::Ready(Ok(Some(l))));
    let mut ui = open(app, data);
    ui.click("cost-view-limits");
    assert!(ui.drawn("limits-breach"));
    assert!(ui.drawn("limits-audit"));
    let shown: Vec<String> = ui.cx.update(|_, cx| ui.screen.read(cx).field_values(cx));
    assert_eq!(shown, ["1", "5", "", "40"]);
}

#[test]
fn without_a_cwd_the_limits_say_so() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.cx.update(|_, cx| {
        ui.screen
            .update(cx, |s, cx| s.sync(route(None), ThemeName::Dark, cx))
    });
    ui.settle();
    ui.click("cost-view-limits");
    assert!(ui.drawn("limits-no-workspace"));
    assert_eq!(ui.count(|c| matches!(c, Call::Limits(_))), 0);
}

// ---- U14a1: the header's two toggles on the TS's lines ---------------------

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

/// U14a1: the header's two segmented toggles, the view toggle (page.tsx:82,
/// `ml-2 inline-flex items-center rounded-md border p-0.5 text-[10px]`) and
/// the ScopeToggle (:108, ScopeToggle.tsx:36, the same classes), every
/// number Chromium's (headless Chromium over the classes, Tailwind v4's
/// preflight and Geist; `par/cl-MEM3/scratch/measure/header.out` frame C,
/// `par/cl-TOGGLE/scratch/measure/headers.out`):
/// - `text-[10px]` sets no line, so both keep the header's `text-xs`
///   unitless `calc(1 / 0.75)`, 13.33 px at 10 px (not 14). Their buttons
///   (:83-105, ScopeToggle.tsx:49, :63, `px-2 py-0.5 font-medium`) are
///   17.33 px, 8.83 down the 36 px header (page.tsx:75); the toggles 23.33
///   px, 5.83 down. Both where GPUI's 2x snap puts Chromium's edges: 9..26
///   and 6..29.
/// - the rest of the header was already on the TS's lines (`text-xs`, 16
///   px): Chat (:76) 9.5 px down; Refresh (:121, `border px-2 py-0.5`) 22
///   px, 6.5 down.
/// - across: `gap-3` and `ml-2` between the toggles; each toggle's buttons
///   3 px inside it (its border and `p-0.5`) and side by side, each its
///   text and `px-2`; a text's box +1 px at most (GPUI rounds a text's
///   width up).
#[test]
fn the_headers_toggles_are_on_the_ts_s_lines() {
    let head = "cost-header";
    let view = [
        ("cost-view", 5.828_125, 23.328_125),
        ("cost-view-spend", 8.828_125, 17.328_125),
        ("cost-view-limits", 8.828_125, 17.328_125),
        ("cost-back", 9.5, 16.),
        ("cost-refresh", 6.5, 22.),
    ];
    let scope = [
        ("cost-scope", 5.828_125, 23.328_125),
        ("cost-scope-workspace", 8.828_125, 17.328_125),
        ("cost-scope-account", 8.828_125, 17.328_125),
    ];
    let mut wrong = Vec::new();
    // Spend, Workspace picked; then Account; then Limits (no ScopeToggle).
    for step in 0..3 {
        let mut app = app();
        let mut ui = open(&mut app, FixtureCostData::demo());
        match step {
            1 => ui.click("cost-scope-account"),
            2 => ui.click("cost-view-limits"),
            _ => {}
        }
        let mut b = Boxes {
            ui: &mut ui,
            wrong: Vec::new(),
        };
        b.at(head, "cost-screen", 0., 36.);
        let boxes = if step == 2 { &[][..] } else { &scope[..] };
        for &(sel, top, height) in view.iter().chain(boxes) {
            b.at(sel, head, top, height);
        }
        if step == 0 {
            b.left("cost-view-spend", "cost-view", 3.);
            b.after("cost-view-limits", "cost-view-spend", 0.);
            b.right("cost-view-limits", "cost-view", 3.);
            b.width("cost-view-spend", 46.062_5);
            b.width("cost-view-limits", 44.328_125);
            b.after("cost-scope", "cost-view", 12. + 8.);
            b.left("cost-scope-workspace", "cost-scope", 3.);
            b.after("cost-scope-account", "cost-scope-workspace", 0.);
            b.right("cost-scope-account", "cost-scope", 3.);
            b.width("cost-scope-workspace", 68.437_5);
            b.width("cost-scope-account", 55.031_25);
        }
        wrong.append(&mut b.wrong);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

/// U21p13n: the limits are the TS's `px-2 py-1 font-mono text-sm` boxes
/// (LimitsPanel.tsx:100-152): 30 px, the text 9 px in on a 20 px line 5 px
/// down; not 42 px around gpui-component's 32 px input.
#[test]
fn the_limits_are_the_ts_s_boxes() {
    let app = &mut app();
    let mut ui = open(app, FixtureCostData::demo_at(NOW));
    ui.click("cost-view-limits");
    for sel in [
        "limits-project-daily-usd",
        "limits-session-usd",
        "limits-max-web-searches",
        "limits-max-subagents",
    ] {
        ui.assert_text_box(sel, 30., 9., 5., 20.);
    }
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureCostData::empty();
    data.set_cost(Answer::Ready(Err(fits::long_text())));
    let mut ui = open(&mut app, data);
    fits::check(
        &mut ui.cx,
        "cost-error",
        &["cost-account-usage", "cost-refresh"],
    );
}

/// GF601: in a narrow window both tables scroll sideways, so the session's
/// link and the last column are reached.
#[test]
fn the_tables_scroll_sideways_in_a_narrow_window() {
    let mut app = app();
    let data = FixtureCostData::demo_at(NOW);
    let mut report = claudius_cost::fixture::demo_report(NOW);
    report.accounts_configured = 2.0;
    report.by_session.truncate(3);
    let link: &'static str =
        Box::leak(format!("cost-session-{}", report.by_session[0].session_id).into_boxed_str());
    data.set_cost(claudius_cost::fixture::Answer::Ready(Ok(report)));
    let mut ui = open(&mut app, data);
    let wheel = |ui: &mut Ui, frame: gpui::Bounds<gpui::Pixels>, x: f32| {
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: frame.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(x), px(0.))),
            ..Default::default()
        });
        ui.settle();
    };
    for w in [800., 617.] {
        ui.cx.simulate_resize(size(px(w), px(3000.)));
        ui.settle();
        // The session's link has room, and the Cost column is reached.
        let frame = ui.cx.debug_bounds("cost-sessions-scroll").unwrap();
        let session = ui.cx.debug_bounds(link).unwrap();
        assert!(session.size.width >= px(130.), "{w}: {session:?}");
        let cost = |ui: &mut Ui| ui.cx.debug_bounds("cost-sort-totalUsd").unwrap();
        assert!(cost(&mut ui).right() > frame.right(), "{w}");
        wheel(&mut ui, frame, -2000.);
        let end = cost(&mut ui).right();
        assert!(end <= frame.right() + px(0.5), "{w}: {end:?} in {frame:?}");
        wheel(&mut ui, frame, 2000.);

        let frame = ui.cx.debug_bounds("loops-scroll").unwrap();
        wheel(&mut ui, frame, -2000.);
        let row = ui.cx.debug_bounds("loops-breakdown-row").unwrap();
        assert!(row.size.width >= px(590.), "{w}: {row:?}");
        assert!(row.right() <= frame.right() + px(0.5), "{w}: {row:?}");
        wheel(&mut ui, frame, 2000.);
    }
}

/// GF586: `grid-cols-1 sm:grid-cols-2`, and the tiles' `grid-cols-2
/// sm:grid-cols-4`.
#[test]
fn the_models_and_tiles_take_half_the_columns_below_640_px() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureCostData::demo_at(NOW));
    let mut heights = Vec::new();
    for w in [640., 617.] {
        ui.cx.simulate_resize(size(px(w), px(3000.)));
        ui.settle();
        heights.push((
            ui.cx.debug_bounds("cost-models").unwrap().size.height,
            ui.cx.debug_bounds("cost-chart-box").unwrap().top(),
        ));
    }
    assert!(heights[1].0 > heights[0].0 * 1.5, "{heights:?}");
    assert!(heights[1].1 > heights[0].1 + px(40.), "{heights:?}");
}
