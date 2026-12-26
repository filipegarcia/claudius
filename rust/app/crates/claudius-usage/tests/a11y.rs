//! The Usage page's accessibility (U22i) through claudius-a11y's probe and
//! the keyboard, over the fixture: the roles and names app/usage/page.tsx
//! and components/cost/SpendOverview.tsx give their controls (`<Link>`s,
//! `<button>`s, the auto-rotate checkbox, `Segmented`'s `aria-pressed`
//! buttons in their named groups, the `disabled` ones), the headings'
//! levels, the selects' names, the Tab order against the DOM's, and Enter /
//! Space pressing the focused control; the By project / By account tables'
//! roles, names, indices and counts (U22i4). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::table::{self, TableNode as _};
use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_usage::data::UsageData;
use claudius_usage::fixture::{Answer, Call, DEMO_AUTH_URL, FixtureUsageData};
use claudius_usage::format::fmt_usd;
use claudius_usage::overview::{self, ACCOUNT_USAGE_URL, Mode};
use claudius_usage::page::UsagePage;
use claudius_usage::sign_in::OAuthError;
use claudius_usage::types::AccountsState;
use claudius_usage::view::{UsageEvent, UsageScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

fn now() -> f64 {
    NOW
}

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<UsageScreen>,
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
    screen: Entity<UsageScreen>,
    data: FixtureUsageData,
    events: Arc<Mutex<Vec<UsageEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureUsageData) -> Ui {
    probe::enable();
    let usage: Arc<dyn UsageData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| {
                        let mut s = UsageScreen::new(usage, cx);
                        s.set_clock(now);
                        s
                    }),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1100.), px(4000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &UsageEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx));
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

fn demo(app: &mut TestAppContext) -> Ui {
    open(app, FixtureUsageData::demo_at(NOW))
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

    fn keys(&mut self, keys: &str, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes(keys);
            self.settle();
        }
    }

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
        }
        self.settle();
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

    fn page<T>(&mut self, f: impl FnOnce(&UsagePage) -> T) -> T {
        self.cx
            .update(|_, cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn events(&self) -> Vec<UsageEvent> {
        self.events.lock().unwrap().clone()
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.count(f)
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

/// A `disabled` control: named, in the tree, out of the Tab order.
#[track_caller]
fn disabled(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.disabled() && !n.focusable(), "{name}");
}

#[track_caller]
fn heading(n: &probe::Snapshot, level: usize, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Heading), Some(name)));
    assert_eq!(n.node().level(), Some(level), "{name}");
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name}");
}

#[test]
fn the_header_and_the_headings() {
    let app = &mut app();
    let mut ui = demo(app);
    control(&ui.find("usage-back"), Role::Link, "Chat");
    heading(&ui.find("usage-title"), 1, "Usage & account");
    control(&ui.find("usage-refresh"), Role::Button, "Refresh");
    assert_eq!(ui.find("usage-refresh").description(), None);
    for (id, name) in [
        ("accounts-heading", "Accounts"),
        ("spend-overview-title", "Spend across all projects"),
        ("usage-account-heading", "Account"),
        ("usage-providers-heading", "Provider switcher"),
        ("usage-logout-heading", "Logout / clear credentials"),
        ("usage-counters-heading", "Live session counters"),
    ] {
        heading(&ui.find(id), 2, name);
    }
    heading(
        &ui.find("spend-overview-heading"),
        3,
        "Daily spend by project \u{b7} last 30 days",
    );
    heading(&ui.find("spend-overview-projects-heading"), 3, "By project");
    heading(&ui.find("spend-overview-accounts-heading"), 3, "By account");
    // The chart's heading follows the toggles.
    ui.click("spend-range-90");
    ui.click("spend-mode-account");
    heading(
        &ui.find("spend-overview-heading"),
        3,
        "Daily spend by account \u{b7} last 90 days",
    );
}

#[test]
fn the_accounts_controls() {
    let app = &mut app();
    let mut ui = demo(app);
    let auto = ui.find("accounts-auto-rotate-toggle");
    control(&auto, Role::CheckBox, "Auto-rotate on rate limit");
    assert_eq!(auto.toggled(), Some(Toggled::False));
    ui.click("accounts-auto-rotate-toggle");
    assert_eq!(
        ui.find("accounts-auto-rotate-toggle").toggled(),
        Some(Toggled::True)
    );
    control(&ui.find("accounts-add-btn"), Role::Button, "Add account");
    control(
        &ui.find("account-switch-acc_51d0e9a2"),
        Role::Button,
        "Switch",
    );
    // Icon buttons, named by their `aria-label`.
    for (id, label) in [
        ("acc_3f2a9c81", "Personal Max"),
        ("acc_51d0e9a2", "Work API"),
        ("acc_7c1e0b44", "AWS Bedrock (us-east-1)"),
    ] {
        control(
            &ui.find(&format!("account-delete-{id}")),
            Role::Button,
            &format!("Delete {label}"),
        );
    }
}

#[test]
fn the_disabled_controls_leave_the_tab_order() {
    let app = &mut app();
    // Under two profiles the checkbox is `disabled`.
    let data = FixtureUsageData::demo_at(NOW);
    let mut one = data.state();
    one.profiles.truncate(1);
    data.set_state(AccountsState { ..one });
    let mut ui = open(app, data);
    let auto = ui.find("accounts-auto-rotate-toggle");
    disabled(&auto, Role::CheckBox, "Auto-rotate on rate limit");
    assert_eq!(auto.toggled(), Some(Toggled::False));
    // Chat, Refresh, then Add account: the checkbox is skipped.
    ui.tab(3);
    ui.press("enter");
    assert!(ui.page(|p| p.adding));
    assert_eq!(ui.count(|c| matches!(c, Call::AutoRotate(_))), 0);

    // A pending switch disables the row's buttons.
    let data = FixtureUsageData::demo_at(NOW);
    data.set_mutation(Some(Answer::Pending));
    let mut ui = open(app, data);
    ui.click("account-switch-acc_51d0e9a2");
    assert_eq!(
        ui.page(|p| p.pending_id.clone()),
        Some("acc_51d0e9a2".into())
    );
    disabled(
        &ui.find("account-switch-acc_51d0e9a2"),
        Role::Button,
        "\u{2026}",
    );
    disabled(
        &ui.find("account-delete-acc_51d0e9a2"),
        Role::Button,
        "Delete Work API",
    );
    // The other rows' stay controls.
    control(
        &ui.find("account-switch-acc_7c1e0b44"),
        Role::Button,
        "Switch",
    );
    control(
        &ui.find("account-delete-acc_7c1e0b44"),
        Role::Button,
        "Delete AWS Bedrock (us-east-1)",
    );
}

#[test]
fn the_add_form_s_controls() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.click("accounts-add-btn");
    // The selects are named by their `<label>`s.
    let kind = ui.find("account-add-kind");
    assert_eq!(
        (kind.role(), kind.name()),
        (Some(Role::ComboBox), Some("Kind"))
    );
    control(
        &ui.find("account-oauth-start"),
        Role::Button,
        "Sign in with browser",
    );
    control(
        &ui.find("account-oauth-paste-fallback"),
        Role::Button,
        "Or paste an existing token",
    );
    control(&ui.find("account-add-cancel"), Role::Button, "Cancel");

    // The browser flow: the URL is a link, the submit waits for a code.
    ui.type_into("account-add-label", "Second Max");
    ui.click("account-oauth-start");
    control(&ui.find("account-oauth-authurl"), Role::Link, DEMO_AUTH_URL);
    disabled(
        &ui.find("account-oauth-submit"),
        Role::Button,
        "Complete sign-in",
    );
    control(&ui.find("account-oauth-restart"), Role::Button, "Restart");
    ui.type_into("account-oauth-code", "good-code#state");
    control(
        &ui.find("account-oauth-submit"),
        Role::Button,
        "Complete sign-in",
    );
    ui.click("account-oauth-restart");

    // The paste form.
    ui.click("account-oauth-paste-fallback");
    disabled(&ui.find("account-add-submit"), Role::Button, "Add");
    control(
        &ui.find("account-use-browser"),
        Role::Button,
        "Use browser sign-in instead",
    );
    ui.type_into("account-add-secret", "fake-token");
    control(&ui.find("account-add-submit"), Role::Button, "Add");

    // Bedrock.
    ui.click("account-add-kind");
    ui.click("account-add-kind-bedrock");
    let auth = ui.find("account-bedrock-auth");
    assert_eq!(
        (auth.role(), auth.name()),
        (Some(Role::ComboBox), Some("AWS auth"))
    );
    let advanced = ui.find("account-bedrock-advanced-toggle");
    control(
        &advanced,
        Role::Button,
        "Advanced (inference prefix, custom endpoint)",
    );
    // The TS sets no `aria-expanded`.
    assert_eq!(advanced.expanded(), None);
    ui.click("account-bedrock-advanced-toggle");
    control(
        &ui.find("account-bedrock-advanced-toggle"),
        Role::Button,
        "Hide advanced",
    );
    let prefix = ui.find("account-bedrock-prefix");
    assert_eq!(
        (prefix.role(), prefix.name()),
        (Some(Role::ComboBox), Some("Inference-profile prefix"))
    );
    // aws-profile needs its profile name.
    disabled(&ui.find("account-add-submit"), Role::Button, "Add");
    ui.type_into("account-bedrock-aws-profile", "work-sso");
    control(&ui.find("account-add-submit"), Role::Button, "Add");
}

#[test]
fn a_sign_in_in_flight_disables_its_button() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    data.set_oauth_start(Answer::Pending);
    let mut ui = open(app, data);
    ui.click("accounts-add-btn");
    ui.type_into("account-add-label", "Second Max");
    ui.click("account-oauth-start");
    assert!(ui.page(|p| p.form.busy));
    disabled(
        &ui.find("account-oauth-start"),
        Role::Button,
        "Opening\u{2026}",
    );
}

#[test]
fn the_overview_s_toggles_are_pressed_buttons_in_named_groups() {
    let app = &mut app();
    let mut ui = demo(app);
    for (id, name) in [
        ("spend-overview-range-group", "Range"),
        ("spend-overview-mode-group", "Group by"),
    ] {
        let g = ui.find(id);
        assert_eq!((g.role(), g.name()), (Some(Role::Group), Some(name)));
        assert!(!g.focusable() && !g.clickable());
    }
    let pressed = |ui: &mut Ui| {
        [
            "spend-range-30",
            "spend-range-60",
            "spend-range-90",
            "spend-mode-project",
            "spend-mode-account",
        ]
        .map(|id| ui.find(id).toggled() == Some(Toggled::True))
    };
    for (id, name) in [
        ("spend-range-30", "30d"),
        ("spend-range-60", "60d"),
        ("spend-range-90", "90d"),
        ("spend-mode-project", "Project"),
        ("spend-mode-account", "Account"),
    ] {
        let b = ui.find(id);
        control(&b, Role::Button, name);
        assert!(b.toggled().is_some(), "{name} has `aria-pressed`");
    }
    assert_eq!(pressed(&mut ui), [true, false, false, true, false]);
    ui.click("spend-range-60");
    ui.click("spend-mode-account");
    assert_eq!(pressed(&mut ui), [false, true, false, false, true]);
}

#[test]
fn the_tables_links_and_show_all() {
    let app = &mut app();
    let mut ui = demo(app);
    let link = ui.find("spend-project-link--Users-demo-src-claudius");
    let label = ui.page(|p| {
        let d = p.overview.data.as_ref().unwrap();
        d.projects
            .iter()
            .find(|p| p.key == "-Users-demo-src-claudius")
            .unwrap()
            .label
            .clone()
    });
    control(&link, Role::Link, &label);
    assert_eq!(
        link.description(),
        Some("/Users/demo/src/claudius \u{2014} open its Cost page")
    );
    let n = ui.page(|p| p.overview.data.as_ref().unwrap().projects.len());
    let more = ui.find("spend-overview-projects-show-all");
    control(&more, Role::Button, &format!("Show all {n}"));
    assert_eq!(more.expanded(), None);
    ui.click("spend-overview-projects-show-all");
    control(
        &ui.find("spend-overview-projects-show-all"),
        Role::Button,
        "Show fewer",
    );
}

#[test]
fn the_footer_s_dashboard_link_opens_from_the_keyboard_only_on_its_words() {
    let app = &mut app();
    let mut ui = demo(app);
    let link = ui.find("spend-overview-dashboard-link");
    control(&link, Role::Link, "your Anthropic usage dashboard");
    // Second-to-last tab stop (before the Logout section's Accounts link):
    // Shift-Tab twice from the root, then Enter.
    ui.keys("shift-tab", 2);
    ui.press("enter");
    let opened = [UsageEvent::External(ACCOUNT_USAGE_URL.into())];
    assert_eq!(ui.events(), opened);
    // A pointer click on the paragraph's other words opens nothing.
    let b = link.bounds.expect("drawn");
    ui.cx
        .simulate_click(b.origin + point(px(6.), px(6.)), Modifiers::none());
    ui.settle();
    assert_eq!(ui.events(), opened);
}

#[test]
fn the_logout_section_recommends_claude_auth_logout_and_links_to_accounts() {
    let app = &mut app();
    let mut ui = demo(app);
    // CC 2.1.347 (`43eabf47`, `7c9af291`): snippet leads with `claude auth logout`
    // and keeps `rm ~/.claude/.credentials.json` as a labelled fallback.
    let snippet = claudius_usage::types::LOGOUT_SNIPPET;
    assert!(
        snippet.find("claude auth logout").unwrap()
            < snippet.find("rm ~/.claude/.credentials.json").unwrap()
    );
    let link = ui.find("usage-logout-accounts-link");
    control(&link, Role::Link, "Accounts");
    // The page's last tab stop: Shift-Tab once from the root, then Enter.
    ui.keys("shift-tab", 1);
    ui.press("enter");
    assert_eq!(ui.events(), Vec::<UsageEvent>::new());
}

/// CC 2.1.330: the on-hold notice's appeal link (SignInErrorText's `<a
/// href={appealUrl} target="_blank">`) is a Link named by its URL, a tab
/// stop in the DOM's place, after the form's buttons and before Cancel, and
/// Enter opens it in the browser.
#[test]
fn cc_2_1_330_the_on_hold_appeal_link_is_a_link_enter_opens() {
    let appeal = "https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666";
    let notice = claudius_core::account_oauth::account_on_hold_sign_in_notice(appeal);
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    data.set_oauth_complete(Some(Answer::Ready(Err(OAuthError::with_appeal(
        notice, appeal,
    )))));
    let mut ui = open(app, data);
    ui.click("accounts-add-btn");
    ui.type_into("account-add-label", "Work");
    ui.click("account-oauth-start");
    ui.type_into("account-oauth-code", "code#x");
    ui.click("account-oauth-submit");
    control(&ui.find("account-on-hold-appeal"), Role::Link, appeal);
    let opened = ui.events().len();
    // From the Label field: Kind, "Sign in with browser", "Or paste an
    // existing token", then the link.
    ui.click("account-add-label");
    ui.tab(4);
    ui.press("enter");
    assert_eq!(ui.events()[opened..], [UsageEvent::External(appeal.into())]);
    assert!(ui.page(|p| p.adding));
    // The next stop is Cancel.
    ui.tab(1);
    ui.press("enter");
    assert!(!ui.page(|p| p.adding));
}

/// What pressing the `n`th Tab stop with `key` does on the demo machine.
struct Pressed {
    events: Vec<UsageEvent>,
    calls: Vec<Call>,
    adding: bool,
    confirm: Option<String>,
    range: u32,
    mode: Mode,
}

fn nth_stop(n: usize, key: &'static str) -> Pressed {
    let app = &mut app();
    let mut ui = demo(app);
    let before = ui.data.calls().len();
    ui.tab(n);
    ui.press(key);
    Pressed {
        events: ui.events(),
        calls: ui.data.calls().split_off(before),
        adding: ui.page(|p| p.adding),
        confirm: ui.page(|p| p.confirm.as_ref().map(|c| c.id.clone())),
        range: ui.page(|p| p.overview.range),
        mode: ui.page(|p| p.overview.mode),
    }
}

/// The `n`th Tab stop is the DOM's `n`th control: `key` presses it.
fn check_stop(n: usize, key: &'static str) {
    let p = nth_stop(n, key);
    match n {
        // No stop yet: the key presses nothing.
        0 => assert_eq!((p.events, p.calls, p.adding), (vec![], vec![], false)),
        // page.tsx:329 Chat, :337 Refresh.
        1 => assert_eq!(p.events, [UsageEvent::Navigate("/".into())], "{key}"),
        2 => assert!(p.calls.contains(&Call::Overview), "{key}: {:?}", p.calls),
        // :800 the auto-rotate checkbox, :811 Add account.
        3 => assert_eq!(p.calls, [Call::AutoRotate(true)], "{key}"),
        4 => assert!(p.adding && p.calls.is_empty(), "{key}"),
        // The rows: the active one has only its delete (:885), the others
        // Switch (:875) then delete.
        5 => assert_eq!(p.confirm.as_deref(), Some("acc_3f2a9c81"), "{key}"),
        6 => assert_eq!(p.calls[0], Call::Switch("acc_51d0e9a2".into()), "{key}"),
        7 => assert_eq!(p.confirm.as_deref(), Some("acc_51d0e9a2"), "{key}"),
        8 => assert_eq!(p.calls[0], Call::Switch("acc_7c1e0b44".into()), "{key}"),
        9 => assert_eq!(p.confirm.as_deref(), Some("acc_7c1e0b44"), "{key}"),
        // SpendOverview: Range's three, then Group by's two.
        10..=14 => {
            let (range, mode) = [
                (30, Mode::Project),
                (60, Mode::Project),
                (90, Mode::Project),
                (30, Mode::Project),
                (30, Mode::Account),
            ][n - 10];
            assert_eq!((p.range, p.mode), (range, mode), "{key} {n}");
            assert!(p.calls.is_empty() && p.confirm.is_none(), "{key} {n}");
            assert!(p.events.is_empty() && !p.adding, "{key} {n}");
        }
        // Then the By project table's first link.
        15 => {
            assert_eq!(p.events.len(), 1, "{key}");
            assert!(
                matches!(&p.events[0], UsageEvent::Navigate(to) if to.ends_with("/cost")),
                "{key}: {:?}",
                p.events
            );
        }
        _ => unreachable!(),
    }
}

#[test]
fn tab_visits_the_controls_in_the_dom_s_order_and_enter_presses() {
    for n in 0..=15 {
        check_stop(n, "enter");
    }
}

#[test]
fn space_presses_the_focused_control_too() {
    // A link, the checkbox, a pressed button, a row's button.
    for n in [1, 3, 6, 11] {
        check_stop(n, "space");
    }
}

#[test]
fn the_empty_machine_has_its_few_controls() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::empty());
    control(&ui.find("usage-back"), Role::Link, "Chat");
    control(&ui.find("accounts-add-btn"), Role::Button, "Add account");
    disabled(
        &ui.find("accounts-auto-rotate-toggle"),
        Role::CheckBox,
        "Auto-rotate on rate limit",
    );
    assert!(!ui.drawn("spend-overview-projects-show-all"));
}

#[test]
fn the_chart_is_a_named_image_and_the_legend_a_named_list() {
    let app = &mut app();
    let mut ui = demo(app);
    // SpendOverview.tsx:375-376.
    let chart = ui.find("spend-overview-chart");
    assert_eq!(chart.role(), Some(Role::Image));
    assert_eq!(
        chart.name(),
        Some(
            "Daily spend over the last 30 days, stacked by Claudius, api-gateway, design-system, ~/src/infra-terraform, ~/notebooks/ml, docs-site, Other (4 projects). The tables below list the same values."
        )
    );
    assert!(chart.in_tree() && !chart.focusable() && !chart.clickable());
    // SpendOverview.tsx:273.
    let legend = ui.find("spend-overview-legend");
    assert_eq!(
        (legend.role(), legend.name()),
        (Some(Role::List), Some("Legend"))
    );
    assert!(!legend.focusable() && !legend.clickable());
    // The name follows the range and the grouping.
    ui.click("spend-range-60");
    ui.click("spend-mode-account");
    let chart = ui.find("spend-overview-chart");
    let name = chart.name().unwrap();
    assert!(
        name.starts_with("Daily spend over the last 60 days, stacked by ")
            && name.ends_with(". The tables below list the same values.")
            && !name.contains("api-gateway"),
        "{name}"
    );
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

/// Each field is named by its `<label>` (page.tsx:916-1271), in every
/// shape the add-account form takes.
#[test]
fn the_add_form_s_fields_are_named() {
    let app = &mut app();
    let mut ui = demo(app);
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "no field until the form"
    );
    ui.click("accounts-add-btn");
    assert_eq!(field_names(&mut ui.cx), ["Label"], "OAuth, by the browser");
    ui.click("account-oauth-paste-fallback");
    assert_eq!(
        field_names(&mut ui.cx),
        ["Label", "Secret"],
        "a pasted token"
    );
    ui.click("account-add-kind");
    ui.click("account-add-kind-api-key");
    assert_eq!(field_names(&mut ui.cx), ["Label", "Secret"], "an API key");
    ui.click("account-add-kind");
    ui.click("account-add-kind-bedrock");
    ui.click("account-bedrock-advanced-toggle");
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Label",
            "AWS region (optional)",
            "AWS profile name",
            "Default model (optional)",
            "Bedrock endpoint URL",
        ],
        "Bedrock by an AWS profile, advanced open"
    );
    ui.click("account-bedrock-auth");
    ui.click("account-bedrock-auth-access-keys");
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Label",
            "AWS region (optional)",
            "Access key id",
            "Secret access key",
            "Session token (optional, temporary credentials)",
            "Default model (optional)",
            "Bedrock endpoint URL",
        ],
        "Bedrock by access keys"
    );
    ui.click("account-bedrock-auth");
    ui.click("account-bedrock-auth-bearer-token");
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Label",
            "AWS region (optional)",
            "Bedrock API key",
            "Default model (optional)",
            "Bedrock endpoint URL",
        ],
        "Bedrock by an API key"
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

/// page.tsx's `overflow-auto` body: the "By project" table's first link,
/// below the fold, comes into view by its end when Tab reaches it, and is
/// the control Enter then presses.
#[test]
fn tab_scrolls_the_focused_control_into_the_page() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.cx.simulate_resize(size(px(1100.), px(250.)));
    ui.settle();
    let area = ui.find("usage-scroll").bounds.unwrap();
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter_map(|s| s.path.last().cloned())
        .find(|id| id.starts_with("spend-project-link-"))
        .expect("a project link");
    let link = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(link(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, link);
    assert!(steps > 0);
    assert_eq!(ui.events(), []);
    ui.press("enter");
    assert!(
        matches!(ui.events().as_slice(), [UsageEvent::Navigate(to)] if to.ends_with("/cost")),
        "{:?}",
        ui.events()
    );
}

/// The add-account form's "Label", a gpui-component `Input` in its frame
/// (U22k2c): scrolled out above the area, it comes back by its start when
/// Shift-Tab reaches it.
#[test]
fn tab_scrolls_the_focused_field_into_the_page() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.click("accounts-add-btn");
    ui.cx.simulate_resize(size(px(1100.), px(150.)));
    ui.settle();
    let area = ui.find("usage-scroll").bounds.unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("account-add-label").unwrap();
    let value = |ui: &mut Ui| {
        let label = ui
            .cx
            .update(|window, _| probe::field(window, "Label"))
            .expect("the Label field");
        label.value().unwrap_or_default().to_owned()
    };
    // Tab to the field: the stop where typing lands in it.
    let mut steps = 0;
    while value(&mut ui) != "w" {
        assert!(steps < 30, "Tab never reached the Label field");
        ui.press("tab");
        ui.cx.simulate_input("w");
        ui.settle();
        steps += 1;
    }
    // The page scrolled to its end by hand: the field is above the area,
    // and so is the stop after it, which Tab shows by its start.
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, _| s.scroll_to(100_000.)));
    ui.settle();
    assert!(frame(&mut ui).bottom() < area.top(), "above the fold");
    ui.press("tab");
    assert!(frame(&mut ui).bottom() <= area.top(), "still out, above");
    ui.press("shift-tab");
    assert_eq!(frame(&mut ui).top(), area.top(), "its start at the area's");
    ui.cx.simulate_input("ork");
    ui.settle();
    assert_eq!(value(&mut ui), "work", "the field Shift-Tab focused");
}

// ---- the breakdown tables (U22i4) -----------------------------------------

/// `t` is a grid of `rows` rows (the header row first) and four columns:
/// the counts, each Row's place from 0, each cell's column from 0, the
/// header row's ColumnHeaders (none sorted: no column sorts) and the
/// others' Cells.
#[track_caller]
fn grid(t: &table::Drawn, rows: usize) {
    assert_eq!(t.table.role(), Some(Role::Table));
    // No caption or label in the TS.
    assert_eq!(t.table.name(), None);
    assert_eq!(
        (t.table.row_count(), t.table.column_count()),
        (Some(rows), Some(4))
    );
    assert_eq!(t.rows.len(), rows);
    for (r, row) in t.rows.iter().enumerate() {
        assert_eq!(row.row.role(), Some(Role::Row));
        assert_eq!(row.row.row_index(), Some(r), "{:?}", row.row.path);
        assert_eq!(row.cells.len(), 4, "{:?}", row.row.path);
        let role = if r == 0 {
            Role::ColumnHeader
        } else {
            Role::Cell
        };
        for (k, cell) in row.cells.iter().enumerate() {
            assert_eq!(cell.column_index(), Some(k), "{:?}", cell.path);
            assert_eq!(cell.role(), Some(role), "{:?}", cell.path);
            assert_eq!(cell.sort(), None, "{:?}", cell.path);
            assert!(cell.in_tree() && !cell.focusable() && !cell.clickable());
        }
    }
}

fn header_names(t: &table::Drawn) -> Vec<String> {
    t.rows[0]
        .cells
        .iter()
        .map(|c| c.name().unwrap_or_default().to_owned())
        .collect()
}

/// The body rows' entities as the table orders them (BreakdownTable's
/// `sorted`), with their range totals.
fn ordered(ui: &mut Ui, mode: Mode, range: u32) -> Vec<(overview::Entity, f64)> {
    let data = ui.page(|p| p.overview.data.clone().expect("loaded"));
    let totals = overview::range_totals_for(&data, NOW, range, mode, &chrono::Local);
    let rows = overview::entities(&data, mode);
    overview::breakdown_order(&rows, &totals)
        .into_iter()
        .map(|i| {
            let total = overview::total_of(&totals, &rows[i].key);
            (rows[i].clone(), total)
        })
        .collect()
}

/// Each body row is its entity's, in the table's order: the Row's id, the
/// three number cells named by their text.
#[track_caller]
fn rows_match(t: &table::Drawn, test_id: &str, want: &[(overview::Entity, f64)]) {
    assert_eq!(t.rows.len(), want.len() + 1);
    for (row, (e, in_range)) in t.rows[1..].iter().zip(want) {
        assert_eq!(
            row.row.path.last().cloned(),
            Some(format!("{test_id}-row-{}", e.key))
        );
        let names: Vec<Option<String>> = row.cells[1..]
            .iter()
            .map(|c| c.name().map(str::to_owned))
            .collect();
        assert_eq!(
            names,
            [
                Some(fmt_usd(*in_range)),
                Some(fmt_usd(e.usd)),
                Some(claudius_agent::js::number_to_string(e.sessions)),
            ],
            "{}",
            e.key
        );
    }
}

#[test]
fn the_project_table_is_a_table_of_named_cells_with_their_indices() {
    let app = &mut app();
    let mut ui = demo(app);
    let t = ui.table("spend-overview-projects-table");
    // The header row and the first eight of the ten projects.
    grid(&t, 1 + 8);
    assert_eq!(header_names(&t), ["Name", "30d", "All time", "Sess."]);
    // `<th title="Sessions">`.
    assert_eq!(t.rows[0].cells[3].description(), Some("Sessions"));
    assert_eq!(t.rows[0].cells[0].description(), None);
    let want = ordered(&mut ui, Mode::Project, 30);
    assert_eq!(want.len(), 10);
    rows_match(&t, "spend-overview-projects", &want[..8]);
    // The name cell: a project with a workspace holds its Link, which
    // carries the name; one without is named by its label.
    let projects = ui.page(|p| p.overview.data.clone().unwrap().projects);
    let (mut linked, mut plain) = (0, 0);
    for (row, (e, _)) in t.rows[1..].iter().zip(&want) {
        let p = projects.iter().find(|p| p.key == e.key).unwrap();
        let cell = &row.cells[0];
        if p.workspace_id.is_some() {
            linked += 1;
            assert_eq!(cell.name(), None, "{}", e.key);
            let link = ui.find(&format!("spend-project-link-{}", e.key));
            assert!(link.path.starts_with(&cell.path), "{}", e.key);
        } else {
            plain += 1;
            assert_eq!(cell.name(), Some(p.label.as_str()), "{}", e.key);
        }
    }
    assert!(linked > 0 && plain > 0, "{linked} {plain}");
    // "Show all" comes after the `<table>`, outside it.
    let more = ui.find("spend-overview-projects-show-all");
    assert!(!more.path.starts_with(&t.table.path));
}

#[test]
fn show_all_and_the_range_change_the_table() {
    let app = &mut app();
    let mut ui = demo(app);
    ui.click("spend-overview-projects-show-all");
    let t = ui.table("spend-overview-projects-table");
    grid(&t, 1 + 10);
    let want = ordered(&mut ui, Mode::Project, 30);
    rows_match(&t, "spend-overview-projects", &want);
    ui.click("spend-overview-projects-show-all");
    grid(&ui.table("spend-overview-projects-table"), 1 + 8);
    // The range column's header and the totals follow the range.
    ui.click("spend-range-90");
    let t = ui.table("spend-overview-projects-table");
    assert_eq!(header_names(&t), ["Name", "90d", "All time", "Sess."]);
    let want = ordered(&mut ui, Mode::Project, 90);
    rows_match(&t, "spend-overview-projects", &want[..8]);
    // Grouping by account changes the swatches, not the table.
    ui.click("spend-mode-account");
    grid(&ui.table("spend-overview-projects-table"), 1 + 8);
}

#[test]
fn the_account_table_too_with_the_removed_badge_in_the_name() {
    let app = &mut app();
    let mut ui = demo(app);
    let t = ui.table("spend-overview-accounts-table");
    // Five accounts: no "Show all".
    grid(&t, 1 + 5);
    assert_eq!(header_names(&t), ["Name", "30d", "All time", "Sess."]);
    let want = ordered(&mut ui, Mode::Account, 30);
    rows_match(&t, "spend-overview-accounts", &want);
    let names: Vec<Option<String>> = t.rows[1..]
        .iter()
        .map(|r| r.cells[0].name().map(str::to_owned))
        .collect();
    let labels: Vec<Option<String>> = want
        .iter()
        .map(|(e, _)| {
            Some(if e.key == "acc_old_trial" {
                format!("{} removed", e.label)
            } else {
                e.label.clone()
            })
        })
        .collect();
    assert_eq!(names, labels);
    assert!(names.contains(&Some("Old trial removed".into())));
    // The two tables are apart.
    let projects = ui.table("spend-overview-projects-table");
    assert!(
        projects
            .rows
            .iter()
            .all(|r| !r.row.path.starts_with(&t.table.path))
    );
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
}

/// A row's Switch and Delete are `<button disabled={isPending}>`
/// (page.tsx:898, :908): no Tab stop while its switch is out, stops again
/// once it lands (T07b2d6a). A keyboard Enter on Switch leaves the focus on
/// it, in its place: the Tab key goes on past the row's disabled Delete to
/// the next row's Switch, as from Chromium's starting point, where a focus
/// with no place left the key stranded.
#[test]
fn a_disabled_switch_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureUsageData::demo_at(NOW);
    data.set_mutation(Some(Answer::Pending));
    let mut ui = open(&mut app, data);
    // Stops 5 to 8: the first row's Delete, the second row's Switch and
    // Delete, the third row's Switch.
    ui.tab(5);
    let first_delete = ui.focused().expect("the first row's Delete");
    ui.tab(1);
    let switch = ui.focused().expect("the second row's Switch");
    ui.tab(1);
    let delete = ui.focused().expect("the second row's Delete");
    ui.tab(1);
    let next_switch = ui.focused().expect("the third row's Switch");
    assert_eq!(ui.back_tab_from(&delete), Some(switch.clone()));

    // Enter on Switch: the switch goes out, the row's buttons `disabled`.
    ui.cx.update(|window, cx| window.focus(&switch, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.pending_id.clone()),
        Some("acc_51d0e9a2".into())
    );
    let n = ui.find("account-switch-acc_51d0e9a2");
    disabled(&n, Role::Button, "\u{2026}");
    assert!(!n.clickable());
    assert_eq!(ui.focused(), Some(switch.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.count(|c| matches!(c, Call::Switch(_))), 1, "no second");
    ui.keys("tab", 1);
    assert_eq!(
        ui.focused(),
        Some(next_switch.clone()),
        "Tab goes on past the row"
    );
    assert_eq!(
        ui.back_tab_from(&next_switch),
        Some(first_delete.clone()),
        "Shift-Tab skips both"
    );

    // The switch landed (the page clears `pendingId`): stops again.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.pending_id = None;
                    Vec::new()
                },
                cx,
            )
        });
    });
    ui.settle();
    control(
        &ui.find("account-switch-acc_51d0e9a2"),
        Role::Button,
        "Switch",
    );
    assert_eq!(ui.back_tab_from(&next_switch), Some(delete.clone()));
    assert_eq!(ui.back_tab_from(&delete), Some(switch));
}
