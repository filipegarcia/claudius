//! The Cost page's accessibility (U22i) through claudius-a11y's probe and the
//! keyboard, over the fixture: the roles and names the TS gives its controls
//! (app/[workspaceId]/cost/page.tsx, components/nav/ScopeToggle.tsx,
//! components/cost/{SessionCostTable,LoopsBreakdown,LimitsPanel}.tsx), the
//! scope radios' checked state, the two tables' rows, headers and cells,
//! the headings, the disabled buttons, and the Tab order against the DOM's
//! with Enter / Space pressing the focused control; the tables' indices,
//! counts, spans and the sort direction (U22i4). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::table::{self, SortDirection, TableNode as _};
use claudius_a11y::{Role, Toggled, probe};
use claudius_cost::data::CostData;
use claudius_cost::fixture::{Answer, Call, DEMO_CWD, FixtureCostData, demo_loops, demo_report};
use claudius_cost::page::{CostPage, Scope, SortKey, View};
use claudius_cost::view::{ACCOUNT_USAGE_URL, CostEvent, CostScreen, RouteInfo};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

fn now() -> f64 {
    NOW
}

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<CostScreen>,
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

fn open(app: &mut TestAppContext, data: FixtureCostData) -> Ui {
    probe::enable();
    let cost: Arc<dyn CostData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| {
                        let mut s = CostScreen::new(cost, cx);
                        s.set_clock(now);
                        s
                    }),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(3000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &CostEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.sync(
                Some(RouteInfo {
                    workspace: WS.into(),
                    cwd: Some(DEMO_CWD.into()),
                }),
                ThemeName::Dark,
                cx,
            )
        });
        screen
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

/// The demo with two sessions and the demo's three loops: few enough stops
/// to walk.
fn small() -> FixtureCostData {
    let data = FixtureCostData::demo_at(NOW);
    let mut report = demo_report(NOW);
    report.by_session.truncate(2);
    data.set_cost(Answer::Ready(Ok(report)));
    data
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

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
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

    /// The page's own state change, without a click (a click would move
    /// the focus).
    fn act(&mut self, f: impl FnOnce(&mut CostPage) -> Vec<claudius_cost::page::Req>) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.act(f, cx)));
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    /// The table drawn with the id `id`, read back row by row.
    fn table(&mut self, id: &str) -> table::Drawn {
        self.cx
            .update(|window, _| table::drawn(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    /// A pointer click on the probed element `id`.
    fn click(&mut self, id: &str) {
        let b = self.find(id).bounds.expect("drawn");
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn probed(&mut self, id: &str) -> bool {
        self.cx
            .update(|window, _| probe::find(window, id))
            .is_some()
    }

    fn page<T>(&mut self, f: impl FnOnce(&CostPage) -> T) -> T {
        self.cx
            .update(|_, cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn fields(&mut self) -> Vec<String> {
        self.cx
            .update(|_, cx| self.screen.read(cx).field_values(cx))
    }

    fn events(&self) -> Vec<CostEvent> {
        self.events.lock().unwrap().clone()
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.count(f)
    }

    fn sort(&mut self) -> (SortKey, i8) {
        self.page(|p| {
            let t = &p.spend.as_ref().expect("the spend view").table;
            (t.sort_key, t.dir)
        })
    }

    /// The sessions as the table shows them.
    fn shown(&mut self) -> Vec<(String, Option<String>)> {
        self.page(|p| {
            p.spend
                .as_ref()
                .unwrap()
                .table
                .slice(&p.data.as_ref().unwrap().by_session)
                .into_iter()
                .map(|s| (s.session_id.clone(), s.title.clone()))
                .collect()
        })
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

/// A `disabled` button: named, in the tree, out of the Tab order.
#[track_caller]
fn disabled(n: &probe::Snapshot, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Button), Some(name)));
    assert!(n.in_tree() && n.disabled() && !n.focusable(), "{name}");
}

#[track_caller]
fn heading(n: &probe::Snapshot, level: usize, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Heading), Some(name)));
    assert_eq!(n.node().level(), Some(level), "{name}");
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name}");
}

/// A table part that is not a control: its role and name.
#[track_caller]
fn part(n: &probe::Snapshot, role: Role, name: Option<&str>) {
    assert_eq!((n.role(), n.name()), (Some(role), name));
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name:?}");
}

fn short(id: &str) -> &str {
    &id[..8]
}

#[test]
fn the_header_s_controls_are_named_as_the_ts_names_them() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    let back = ui.find("cost-back");
    control(&back, Role::Link, "Chat");
    assert_eq!(back.description(), None);
    heading(&ui.find("cost-title"), 1, "Cost");
    // Two plain buttons: the TS gives them no pressed state.
    for (id, name) in [("cost-view-spend", "Spend"), ("cost-view-limits", "Limits")] {
        let b = ui.find(id);
        control(&b, Role::Button, name);
        assert_eq!(b.toggled(), None, "{name}");
    }
    let usage = ui.find("cost-account-usage");
    control(&usage, Role::Link, "View account usage");
    assert_eq!(
        usage.description(),
        Some("Open Anthropic account usage in a new tab")
    );
    let refresh = ui.find("cost-refresh");
    control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), None);
}

#[test]
fn the_scope_toggle_is_a_radio_group_with_its_checked_radio() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    let group = ui.find("cost-scope");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(group.in_tree() && !group.focusable() && !group.clickable());
    let workspace = ui.find("cost-scope-workspace");
    control(&workspace, Role::RadioButton, "Workspace");
    assert_eq!(workspace.toggled(), Some(Toggled::True));
    let account = ui.find("cost-scope-account");
    control(&account, Role::RadioButton, "Account");
    assert_eq!(account.toggled(), Some(Toggled::False));

    ui.act(|p| p.set_scope(Scope::Account));
    assert_eq!(
        ui.find("cost-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(ui.find("cost-scope-account").toggled(), Some(Toggled::True));
    // The account card: its `<h2>` and its link.
    heading(&ui.find("cost-account-heading"), 2, "Account-wide usage");
    let open = ui.find("cost-account-open");
    control(&open, Role::Link, "Open Anthropic usage dashboard");
    assert_eq!(open.description(), None);

    // The limits view has no scope toggle.
    ui.act(|p| p.set_view(View::Limits));
    assert!(!ui.probed("cost-scope"));
    assert!(!ui.probed("cost-scope-workspace"));
}

#[test]
fn the_spend_sections_are_level_two_headings() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    for (id, name) in [
        ("cost-heading-daily", "Daily spend (last 60 days)"),
        ("cost-heading-sessions", "Per session"),
        ("cost-heading-models", "Per model"),
        ("cost-heading-loops", "Loops"),
    ] {
        heading(&ui.find(id), 2, name);
    }
}

#[test]
fn the_sessions_are_a_table_of_rows_headers_and_cells() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    part(&ui.find("cost-sessions-table"), Role::Table, None);
    part(&ui.find("cost-sessions-head"), Role::Row, None);
    part(
        &ui.find("cost-sessions-th-session"),
        Role::ColumnHeader,
        Some("Session"),
    );
    part(
        &ui.find("cost-sessions-th-model"),
        Role::ColumnHeader,
        Some("Model"),
    );
    // One account profile: no Account column.
    assert!(!ui.probed("cost-sessions-th-account"));
    // The sortable headers are headers the keyboard presses.
    for (key, name) in [
        ("lastSeenMs", "Last activity"),
        ("firstSeenMs", "First seen"),
        ("numTurns", "Turns"),
        ("totalUsd", "Cost"),
    ] {
        control(
            &ui.find(&format!("cost-sort-{key}")),
            Role::ColumnHeader,
            name,
        );
    }
    // By cost, highest first: the second session, then the first.
    let shown = ui.shown();
    assert_eq!(shown.len(), 2);
    part(&ui.find("cost-sessions-row-0"), Role::Row, None);
    part(&ui.find("cost-sessions-row-1"), Role::Row, None);
    part(&ui.find("cost-sessions-0-session"), Role::Cell, None);
    for (key, text) in [
        ("model", "claude-sonnet-4-5"),
        ("last", "31m ago"),
        ("first", "2h ago"),
        ("turns", "10"),
        ("cost", "$9.173"),
    ] {
        part(
            &ui.find(&format!("cost-sessions-0-{key}")),
            Role::Cell,
            Some(text),
        );
    }
    part(
        &ui.find("cost-sessions-1-model"),
        Role::Cell,
        Some("claude-opus-4-5"),
    );
    part(&ui.find("cost-sessions-1-cost"), Role::Cell, Some("$0.00"));
    assert!(!ui.probed("cost-sessions-0-account"));
    // The session's link: named by its text, described by its `title`.
    let (id, title) = shown[0].clone();
    let title = title.expect("the demo's second session has a title");
    assert_eq!(title, "Fix the flaky sessions search test");
    let link = ui.find(&format!("cost-session-{id}"));
    control(&link, Role::Link, &format!("{title} {}", short(&id)));
    assert_eq!(link.description(), Some(title.as_str()));
}

#[test]
fn an_untitled_session_and_the_account_column() {
    let mut app = app();
    let data = FixtureCostData::demo_at(NOW);
    let mut report = demo_report(NOW);
    // The demo's third session has no title.
    report.by_session = vec![report.by_session.swap_remove(2)];
    report.by_session[0].account_label = Some("Work".into());
    report.accounts_configured = 2.0;
    let id = report.by_session[0].session_id.clone();
    data.set_cost(Answer::Ready(Ok(report)));
    let mut ui = open(&mut app, data);
    let link = ui.find(&format!("cost-session-{id}"));
    control(&link, Role::Link, short(&id));
    assert_eq!(link.description(), Some(id.as_str()));
    part(
        &ui.find("cost-sessions-th-account"),
        Role::ColumnHeader,
        Some("Account"),
    );
    part(
        &ui.find("cost-sessions-0-account"),
        Role::Cell,
        Some("Work"),
    );
}

#[test]
fn the_loops_are_a_table_too() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    part(&ui.find("loops-table"), Role::Table, None);
    part(&ui.find("loops-head"), Role::Row, None);
    for (key, name) in [
        ("session", "Session"),
        ("runs", "Runs"),
        ("total", "Total tokens"),
        ("per-run", "Tokens / run"),
        ("last", "Last run"),
    ] {
        part(
            &ui.find(&format!("loops-th-{key}")),
            Role::ColumnHeader,
            Some(name),
        );
    }
    let loops = demo_loops(NOW);
    for i in 0..loops.len() {
        part(&ui.find(&format!("loops-row-{i}")), Role::Row, None);
        part(&ui.find(&format!("loops-{i}-session")), Role::Cell, None);
    }
    for (key, text) in [
        ("runs", "46"),
        ("total", "1.87M"),
        ("per-run", "40.7K"),
        ("last", "4m ago"),
    ] {
        part(&ui.find(&format!("loops-0-{key}")), Role::Cell, Some(text));
    }
    part(&ui.find("loops-1-runs"), Role::Cell, Some("12"));
    // Titled: the title and the short id, described by the last prompt.
    let titled = ui.find(&format!("loops-session-{}", loops[0].session_id));
    control(&titled, Role::Link, "Babysit the release PRs 8c1e5f02");
    assert_eq!(
        titled.description(),
        Some("/loop 10m check the release PRs")
    );
    // Untitled: the short id.
    let bare = ui.find(&format!("loops-session-{}", loops[1].session_id));
    control(&bare, Role::Link, "1d9b0a77");
    assert_eq!(bare.description(), Some("/loop watch the CI run"));
}

#[test]
fn the_empty_and_loading_tables_keep_one_cell_rows() {
    let mut app = app();
    let data = FixtureCostData::empty();
    data.set_loops(Answer::Pending);
    let mut ui = open(&mut app, data);
    part(&ui.find("cost-sessions-table"), Role::Table, None);
    part(&ui.find("cost-sessions-empty-row"), Role::Row, None);
    part(
        &ui.find("cost-sessions-empty-cell"),
        Role::Cell,
        Some("No sessions."),
    );
    assert!(!ui.probed("cost-sessions-row-0"));
    part(&ui.find("loops-table"), Role::Table, None);
    part(&ui.find("loops-loading-row"), Role::Row, None);
    part(
        &ui.find("loops-loading-cell"),
        Role::Cell,
        Some("Loading\u{2026}"),
    );
    assert!(!ui.probed("loops-row-0"));
}

#[test]
fn the_footer_s_link_and_refresh_prices() {
    let mut app = app();
    let data = small();
    let mut ui = open(&mut app, data.clone());
    let link = ui.find("cost-footer-link");
    control(&link, Role::Link, "your Anthropic usage dashboard \u{2197}");
    assert_eq!(link.description(), None);
    // The pointer still only opens it on the link's words: a click on the
    // paragraph's first words does nothing.
    let b = link.bounds.expect("drawn");
    ui.cx.simulate_click(
        point(b.origin.x + px(4.), b.origin.y + px(4.)),
        Modifiers::none(),
    );
    ui.settle();
    assert_eq!(ui.events(), vec![]);

    let prices = ui.find("cost-refresh-prices");
    control(&prices, Role::Button, "Refresh prices");
    assert_eq!(
        prices.description(),
        Some("Fetch the latest model list prices from LiteLLM")
    );
    // While the fetch is out: disabled, out of the Tab order, renamed.
    data.set_refresh(Answer::Pending);
    ui.act(CostPage::refresh_prices);
    let busy = ui.find("cost-refresh-prices");
    disabled(&busy, "Fetching\u{2026}");
    assert_eq!(
        busy.description(),
        Some("Fetch the latest model list prices from LiteLLM")
    );
}

#[test]
fn the_pager_s_buttons_are_disabled_at_the_ends() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureCostData::demo_at(NOW));
    disabled(&ui.find("cost-page-prev"), "Prev");
    control(&ui.find("cost-page-next"), Role::Button, "Next");
    // Chat, Spend, Limits, the two radios, the two header buttons, the four
    // sortable headers, the page's 25 sessions, then Next (Prev is
    // disabled).
    ui.tab(7 + 4 + 25 + 1);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 1);
    control(&ui.find("cost-page-prev"), Role::Button, "Prev");
    disabled(&ui.find("cost-page-next"), "Next");
}

#[test]
fn the_limits_panel_s_headings_and_save() {
    let mut app = app();
    let data = small();
    let mut ui = open(&mut app, data.clone());
    ui.act(|p| p.set_view(View::Limits));
    heading(&ui.find("limits-heading"), 2, "Spending limits");
    heading(&ui.find("limits-audit-heading"), 3, "Audit log");
    let save = ui.find("limits-save");
    control(&save, Role::Button, "Save");
    assert_eq!(save.description(), None);
    // While the save is out: disabled, renamed.
    data.set_save(Some(Answer::Pending));
    ui.act(CostPage::save_limits);
    disabled(&ui.find("limits-save"), "Saving\u{2026}");
}

/// The `n`th Tab stop of the spend view pressed with `key`, after `setup`.
fn nth(app: &mut TestAppContext, setup: impl FnOnce(&mut Ui), n: usize, key: &'static str) -> Ui {
    let mut ui = open(app, small());
    setup(&mut ui);
    ui.tab(n);
    ui.press(key);
    ui
}

#[test]
fn tab_visits_the_spend_view_in_the_dom_s_order() {
    let nav = |href: String| vec![CostEvent::Navigate(href)];
    let external = vec![CostEvent::External(ACCOUNT_USAGE_URL.into())];
    {
        let key = "enter";
        let app = &mut app();
        // No stop yet: the key presses nothing.
        let mut ui = nth(app, |_| {}, 0, key);
        assert_eq!(ui.events(), vec![], "{key}");
        assert_eq!(ui.count(|c| matches!(c, Call::Cost(_))), 1);
        assert_eq!(
            ui.page(|p| (p.view, p.scope)),
            (View::Spend, Scope::Workspace)
        );
        assert_eq!(ui.sort(), (SortKey::TotalUsd, -1));

        // page.tsx:76 Chat.
        let ui = nth(app, |_| {}, 1, key);
        assert_eq!(ui.events(), nav("/".into()), "{key}");
        // :84 Spend (from the limits view), :96 Limits.
        let mut ui = nth(app, |ui| ui.act(|p| p.set_view(View::Limits)), 2, key);
        assert_eq!(ui.page(|p| p.view), View::Spend, "{key}");
        let mut ui = nth(app, |_| {}, 3, key);
        assert_eq!(ui.page(|p| p.view), View::Limits, "{key}");
        // ScopeToggle: Workspace (from the account scope), Account.
        let mut ui = nth(app, |ui| ui.act(|p| p.set_scope(Scope::Account)), 4, key);
        assert_eq!(ui.page(|p| p.scope), Scope::Workspace, "{key}");
        let mut ui = nth(app, |_| {}, 5, key);
        assert_eq!(ui.page(|p| p.scope), Scope::Account, "{key}");
        // :110 View account usage, :119 Refresh.
        let ui = nth(app, |_| {}, 6, key);
        assert_eq!(ui.events(), external, "{key}");
        let ui = nth(app, |_| {}, 7, key);
        assert_eq!(ui.count(|c| matches!(c, Call::Cost(_))), 2, "{key}");
        assert_eq!(ui.events(), vec![], "{key}");
        // SessionCostTable: the sortable headers, left to right.
        for (i, want) in [
            (SortKey::LastSeenMs, -1),
            (SortKey::FirstSeenMs, -1),
            (SortKey::NumTurns, -1),
            (SortKey::TotalUsd, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let mut ui = nth(app, |_| {}, 8 + i, key);
            assert_eq!(ui.sort(), want, "{key}");
        }
        // Its rows' links, top to bottom.
        let mut ui = nth(app, |_| {}, 12, key);
        let shown = ui.shown();
        assert_eq!(
            ui.events(),
            nav(format!("/?session={}", shown[0].0)),
            "{key}"
        );
        let ui = nth(app, |_| {}, 13, key);
        assert_eq!(
            ui.events(),
            nav(format!("/?session={}", shown[1].0)),
            "{key}"
        );
        // LoopsBreakdown's first link (two sessions: no pager).
        let ui = nth(app, |_| {}, 14, key);
        assert_eq!(
            ui.events(),
            nav(format!("/?session={}", demo_loops(NOW)[0].session_id)),
            "{key}"
        );
        // The footer: page.tsx:207 the dashboard link, :238 Refresh prices.
        let ui = nth(app, |_| {}, 17, key);
        assert_eq!(ui.events(), external, "{key}");
        assert_eq!(ui.count(|c| matches!(c, Call::RefreshPrices)), 0);
        let ui = nth(app, |_| {}, 18, key);
        assert_eq!(ui.count(|c| matches!(c, Call::RefreshPrices)), 1, "{key}");
        assert_eq!(ui.events(), vec![], "{key}");
        // Past the last one, Tab is back on Chat.
        let ui = nth(app, |_| {}, 19, key);
        assert_eq!(ui.events(), nav("/".into()), "{key}");
    }
    // Space presses as Enter does: a link, a radio, a button.
    let app = &mut app();
    let ui = nth(app, |_| {}, 1, "space");
    assert_eq!(ui.events(), nav("/".into()));
    let mut ui = nth(app, |_| {}, 5, "space");
    assert_eq!(ui.page(|p| p.scope), Scope::Account);
    let ui = nth(app, |_| {}, 7, "space");
    assert_eq!(ui.count(|c| matches!(c, Call::Cost(_))), 2);
}

#[test]
fn tab_visits_the_account_card_and_the_limits_panel_in_order() {
    let app = &mut app();
    // The account scope: the header's seven, then the card's link.
    let ui = nth(
        app,
        |ui| ui.act(|p| p.set_scope(Scope::Account)),
        8,
        "enter",
    );
    assert_eq!(
        ui.events(),
        vec![CostEvent::External(ACCOUNT_USAGE_URL.into())]
    );
    assert_eq!(ui.count(|c| matches!(c, Call::Cost(_))), 1, "not Refresh");

    // The limits view: Chat, Spend, Limits, View account usage, Refresh,
    // the four fields in LimitsPanel's order, Save.
    for field in 0..4 {
        let mut ui = open(app, small());
        ui.act(|p| p.set_view(View::Limits));
        let before = ui.fields();
        ui.tab(6 + field);
        ui.cx.simulate_input("7");
        ui.settle();
        let after = ui.fields();
        for i in 0..4 {
            assert_eq!(after[i] != before[i], i == field, "field {field}: {i}");
        }
    }
    let ui = nth(app, |ui| ui.act(|p| p.set_view(View::Limits)), 10, "enter");
    assert_eq!(ui.count(|c| matches!(c, Call::SaveLimits(..))), 1);
    let ui = nth(app, |ui| ui.act(|p| p.set_view(View::Limits)), 9, "enter");
    assert_eq!(ui.count(|c| matches!(c, Call::SaveLimits(..))), 0);
}

/// The text fields drawn, top to bottom, as the editors gpui-component
/// draws name them (U22k4, through U22h5's probe).
fn field_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    })
}

/// The four limits are named by their `<label>`s (LimitsPanel.tsx:90-146);
/// their placeholders ("0 (disabled)") say nothing of what they cap.
#[test]
fn the_limits_panel_s_fields_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "the spend view has none"
    );
    ui.act(|p| p.set_view(View::Limits));
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Project daily cap (USD)",
            "Per-session cap (USD)",
            "Max web searches per session",
            "Max subagent spawns per session",
        ]
    );
}

// ---- U22k2a, U22k2c: the page's scroll area follows Tab's focus -------------

/// Tab, pressed and released, until what `at` finds has its end at
/// `area`'s end: how many it took. Until then it stays below the area.
fn tab_until_shown(
    ui: &mut Ui,
    area: gpui::Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui) -> gpui::Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        if b.bottom() == area.bottom() {
            return steps;
        }
        assert!(b.bottom() > area.bottom(), "step {steps}: above the end?");
        assert!(steps < 120, "never came into view");
        ui.press("tab");
        steps += 1;
    }
}

/// The spend view (page.tsx's `overflow-auto` body): "Refresh prices", at
/// the page's end, comes into view by its end when Tab reaches it, and is
/// the control Enter then presses.
#[test]
fn tab_scrolls_the_focused_control_into_the_page() {
    let mut app = app();
    let data = small();
    let mut ui = open(&mut app, data.clone());
    ui.cx.simulate_resize(size(px(1440.), px(400.)));
    ui.settle();
    let area = ui.find("cost-scroll").bounds.unwrap();
    let prices = |ui: &mut Ui| ui.find("cost-refresh-prices").bounds.unwrap();
    assert!(prices(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, prices);
    assert!(steps > 0);
    data.set_refresh(Answer::Pending);
    ui.press("enter");
    disabled(&ui.find("cost-refresh-prices"), "Fetching\u{2026}");
}

/// The limits view: its last field, a gpui-component `Input` in its frame
/// (U22k2c), comes into view the same way, and takes what is typed.
#[test]
fn tab_scrolls_the_focused_field_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    ui.act(|p| p.set_view(View::Limits));
    ui.cx.simulate_resize(size(px(1440.), px(260.)));
    ui.settle();
    let area = ui.find("cost-scroll").bounds.unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("limits-max-subagents").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let before = ui.fields();
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("7");
    ui.settle();
    let after = ui.fields();
    assert_eq!(after[..3], before[..3]);
    assert_eq!(after[3], format!("{}7", before[3]), "the field Tab focused");
}

// ---- table semantics (U22i4) ----------------------------------------------

/// `t` is a grid: `rows` rows (the header row first) of `columns` cells,
/// the Table's counts say so, each Row its place from 0 and each cell its
/// column from 0; the header row holds ColumnHeaders and the others Cells.
#[track_caller]
fn grid(t: &table::Drawn, rows: usize, columns: usize) {
    assert_eq!(
        (t.table.row_count(), t.table.column_count()),
        (Some(rows), Some(columns))
    );
    assert_eq!(t.rows.len(), rows);
    for (r, row) in t.rows.iter().enumerate() {
        assert_eq!(row.row.row_index(), Some(r), "{:?}", row.row.path);
        assert_eq!(row.cells.len(), columns, "{:?}", row.row.path);
        let role = if r == 0 {
            Role::ColumnHeader
        } else {
            Role::Cell
        };
        for (k, cell) in row.cells.iter().enumerate() {
            assert_eq!(cell.column_index(), Some(k), "{:?}", cell.path);
            assert_eq!(cell.role(), Some(role), "{:?}", cell.path);
            assert_eq!(cell.column_span(), None, "{:?}", cell.path);
        }
    }
}

/// The header row's names and sort directions.
fn headers(t: &table::Drawn) -> Vec<(String, Option<SortDirection>)> {
    t.rows[0]
        .cells
        .iter()
        .map(|c| (c.name().unwrap_or_default().to_owned(), c.sort()))
        .collect()
}

fn name(t: &table::Drawn, row: usize, col: usize) -> Option<String> {
    t.rows[row].cells[col].name().map(str::to_owned)
}

const ASC: Option<SortDirection> = Some(SortDirection::Ascending);
const DESC: Option<SortDirection> = Some(SortDirection::Descending);

#[test]
fn the_sessions_table_has_its_indices_counts_and_sort_direction() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    let t = ui.table("cost-sessions-table");
    // The header row and the two sessions; Session, Model and the four
    // sortable columns (one account profile: no Account column).
    grid(&t, 3, 6);
    // By cost, highest first (SessionCostTable.tsx:46-47): the Cost
    // column's arrow points down; no other column is sorted.
    assert_eq!(
        headers(&t),
        [
            ("Session".to_owned(), None),
            ("Model".to_owned(), None),
            ("Last activity".to_owned(), None),
            ("First seen".to_owned(), None),
            ("Turns".to_owned(), None),
            ("Cost".to_owned(), DESC),
        ]
    );
    // The rows in the order shown, each its session's cells.
    let shown = ui.shown();
    for (r, (id, _)) in shown.iter().enumerate() {
        let row = &t.rows[r + 1];
        assert_eq!(
            row.row.path.last().cloned(),
            Some(format!("cost-sessions-row-{r}"))
        );
        // The session's link is in the first cell (which leaves the name
        // to it), not a cell of its own.
        let link = ui.find(&format!("cost-session-{id}"));
        assert!(link.path.starts_with(&row.cells[0].path), "{id}");
        assert_eq!(name(&t, r + 1, 0), None);
    }
    assert_eq!(name(&t, 1, 1).as_deref(), Some("claude-sonnet-4-5"));
    assert_eq!(name(&t, 1, 5).as_deref(), Some("$9.173"));
    assert_eq!(name(&t, 2, 5).as_deref(), Some("$0.00"));
    // The pager is under the table, outside it.
    assert!(!ui.probed("cost-page-next"));
}

#[test]
fn the_sort_direction_follows_the_header_clicks() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    let sorts = |ui: &mut Ui| -> Vec<Option<SortDirection>> {
        headers(&ui.table("cost-sessions-table"))
            .into_iter()
            .map(|(_, s)| s)
            .collect()
    };
    // A new column sorts descending first (SessionCostTable.tsx:60-65).
    ui.click("cost-sort-numTurns");
    assert_eq!(ui.sort(), (SortKey::NumTurns, -1));
    assert_eq!(sorts(&mut ui), [None, None, None, None, DESC, None]);
    // Again: ascending (`dir` 1, `(a - b) * dir`, the up arrow).
    ui.click("cost-sort-numTurns");
    assert_eq!(ui.sort(), (SortKey::NumTurns, 1));
    assert_eq!(sorts(&mut ui), [None, None, None, None, ASC, None]);
    // The rows follow, and keep their places from 1.
    let t = ui.table("cost-sessions-table");
    grid(&t, 3, 6);
    let turns: Vec<f64> = (1..3)
        .map(|r| name(&t, r, 4).unwrap().parse().unwrap())
        .collect();
    assert!(turns[0] <= turns[1], "{turns:?}");
    // Another column.
    ui.click("cost-sort-firstSeenMs");
    assert_eq!(sorts(&mut ui), [None, None, None, DESC, None, None]);
    // A click focuses the header (U22i), and Enter on it sorts too.
    ui.click("cost-sort-firstSeenMs");
    assert_eq!(sorts(&mut ui), [None, None, None, ASC, None, None]);
    ui.press("enter");
    assert_eq!(sorts(&mut ui), [None, None, None, DESC, None, None]);
}

#[test]
fn the_account_column_moves_the_sortable_columns_along() {
    let mut app = app();
    let data = FixtureCostData::demo_at(NOW);
    let mut report = demo_report(NOW);
    report.by_session.truncate(2);
    report.by_session[0].account_label = Some("Work".into());
    report.accounts_configured = 2.0;
    data.set_cost(Answer::Ready(Ok(report)));
    let mut ui = open(&mut app, data);
    let t = ui.table("cost-sessions-table");
    grid(&t, 3, 7);
    assert_eq!(
        headers(&t)
            .into_iter()
            .map(|(n, s)| (n, s.is_some()))
            .collect::<Vec<_>>(),
        [
            ("Session".to_owned(), false),
            ("Model".to_owned(), false),
            ("Account".to_owned(), false),
            ("Last activity".to_owned(), false),
            ("First seen".to_owned(), false),
            ("Turns".to_owned(), false),
            ("Cost".to_owned(), true),
        ]
    );
    assert_eq!(ui.find("cost-sort-totalUsd").column_index(), Some(6));
    assert_eq!(ui.find("cost-sort-lastSeenMs").column_index(), Some(3));
}

#[test]
fn a_page_of_sessions_counts_its_own_rows() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureCostData::demo_at(NOW));
    // 32 sessions, 25 a page: the DOM's table holds the page's.
    grid(&ui.table("cost-sessions-table"), 1 + 25, 6);
    ui.act(|p| {
        p.table(|t, n| t.next(n));
        Vec::new()
    });
    grid(&ui.table("cost-sessions-table"), 1 + 7, 6);
}

#[test]
fn the_empty_and_loading_rows_span_every_column() {
    let mut app = app();
    let data = FixtureCostData::empty();
    data.set_loops(Answer::Pending);
    let mut ui = open(&mut app, data);
    let t = ui.table("cost-sessions-table");
    assert_eq!(
        (t.table.row_count(), t.table.column_count()),
        (Some(2), Some(6))
    );
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.rows[1].row.row_index(), Some(1));
    let empty = &t.rows[1].cells;
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].name(), Some("No sessions."));
    assert_eq!(
        (empty[0].column_index(), empty[0].column_span()),
        (Some(0), Some(6))
    );
    let loops = ui.table("loops-table");
    assert_eq!(
        (loops.table.row_count(), loops.table.column_count()),
        (Some(2), Some(5))
    );
    assert_eq!(loops.rows[1].row.row_index(), Some(1));
    let loading = &loops.rows[1].cells;
    assert_eq!(loading.len(), 1);
    assert_eq!(loading[0].name(), Some("Loading\u{2026}"));
    assert_eq!(
        (loading[0].column_index(), loading[0].column_span()),
        (Some(0), Some(5))
    );
}

#[test]
fn the_empty_row_spans_the_account_column_too() {
    let mut app = app();
    let data = FixtureCostData::demo_at(NOW);
    let mut report = demo_report(NOW);
    report.by_session.clear();
    report.accounts_configured = 2.0;
    data.set_cost(Answer::Ready(Ok(report)));
    let mut ui = open(&mut app, data);
    let t = ui.table("cost-sessions-table");
    assert_eq!(t.table.column_count(), Some(7));
    assert_eq!(t.rows[1].cells[0].column_span(), Some(7));
}

#[test]
fn the_loops_table_has_its_indices_and_counts_and_no_sort() {
    let mut app = app();
    let mut ui = open(&mut app, small());
    let t = ui.table("loops-table");
    let loops = demo_loops(NOW);
    grid(&t, 1 + loops.len(), 5);
    assert_eq!(
        headers(&t),
        [
            ("Session".to_owned(), None),
            ("Runs".to_owned(), None),
            ("Total tokens".to_owned(), None),
            ("Tokens / run".to_owned(), None),
            ("Last run".to_owned(), None),
        ]
    );
    for (r, l) in loops.iter().enumerate() {
        let link = ui.find(&format!("loops-session-{}", l.session_id));
        assert!(link.path.starts_with(&t.rows[r + 1].cells[0].path));
    }
    assert_eq!(name(&t, 1, 1).as_deref(), Some("46"));
    assert_eq!(name(&t, 1, 4).as_deref(), Some("4m ago"));
}

// ---- T07b2d6a: a disabled control leaves the Tab order ------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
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

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }
}

/// The pager's Prev and Next are `<button disabled={page === 0}>` and
/// `disabled={page >= totalPages - 1}` (SessionCostTable.tsx:149, :156): no
/// Tab stop at their end, a stop again off it (T07b2d6a). A keyboard press
/// that takes the page to the end leaves the focus on the button, in its
/// place: Tab and Shift-Tab go on from it, as from Chromium's starting
/// point, where a focus with no place left the keys stranded.
#[test]
fn a_disabled_pager_button_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureCostData::demo_at(NOW));
    // The first page: Prev is no stop, so the stop before Next is the
    // page's last session.
    ui.tab(7 + 4 + 25 + 1);
    let next = ui.focused().expect("Next is a stop");
    let last_row = ui.back_tab_from(&next).expect("the stop before the pager");
    assert_ne!(last_row, next);
    disabled(&ui.find("cost-page-prev"), "Prev");
    assert!(!ui.find("cost-page-prev").clickable());

    // Enter on Next: the last page, Next `disabled` under the focus, which
    // keeps its place; Shift-Tab goes on to Prev, a stop again.
    ui.cx.update(|window, cx| window.focus(&next, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 1);
    disabled(&ui.find("cost-page-next"), "Next");
    assert_eq!(ui.focused(), Some(next.clone()), "Next keeps its place");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 1);
    ui.keys("shift-tab");
    let prev = ui.focused().expect("Prev, enabled");
    assert!(
        prev != next && prev != last_row,
        "Shift-Tab goes on to Prev"
    );
    control(&ui.find("cost-page-prev"), Role::Button, "Prev");

    // Enter on Prev: the first page again, Prev `disabled` under the focus;
    // Tab goes on to Next, and Shift-Tab from Next skips Prev.
    ui.press("enter");
    assert_eq!(ui.page(|p| p.spend.as_ref().unwrap().table.page), 0);
    disabled(&ui.find("cost-page-prev"), "Prev");
    assert_eq!(ui.focused(), Some(prev.clone()), "Prev keeps its place");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(next.clone()), "Tab goes on to Next");
    let before = ui.back_tab_from(&next);
    assert!(
        before.is_some() && before != Some(prev),
        "Shift-Tab from Next skips Prev"
    );
}

/// GF927: the error is spoken, as macOS reads an alert's value.
#[test]
fn a_failed_load_is_spoken() {
    let data = FixtureCostData::empty();
    data.set_limits(Answer::Ready(Err("HTTP 500".into())));
    let app = &mut app();
    let mut ui = open(app, data);
    ui.click("cost-view-limits");
    let error = ui.find("limits-error");
    assert_eq!(error.role(), Some(Role::Alert));
    assert_eq!(error.value(), Some("HTTP 500"));
}
