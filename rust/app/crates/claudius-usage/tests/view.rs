//! The Account page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: what each state draws (loading, the demo machine, an empty
//! one, the errors), the clicks (Back, Refresh, the overview's toggles and
//! "Show all", a project's Cost link, Switch, the delete confirm, the
//! auto-rotate toggle), the Add form's bodies end to end (browser sign-in
//! and its code, a pasted key, Bedrock), and the unmount. No real account
//! is touched: every answer is the fixture's. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_usage::data::UsageData;
use claudius_usage::fixture::{Answer, Call, DEMO_AUTH_URL, FixtureUsageData};
use claudius_usage::overview::Mode;
use claudius_usage::page::{LABEL_FIRST, Mutation, UsagePage};
use claudius_usage::sign_in::OAuthError;
use claudius_usage::types::{AccountKind, BedrockAuth, ProfileInfo};
use claudius_usage::view::{FormSelect, Slot, UsageEvent, UsageScreen};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

fn now() -> f64 {
    NOW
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
    let usage: Arc<dyn UsageData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut s = UsageScreen::new(usage, cx);
                    s.set_clock(now);
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1100.), px(4000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &UsageEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx));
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

    fn page<T>(&mut self, f: impl FnOnce(&UsagePage) -> T) -> T {
        self.cx
            .update(|_, cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn field(&mut self, slot: Slot) -> Option<String> {
        self.cx
            .update(|_, cx| self.screen.read(cx).field_value(slot, cx))
    }

    fn events(&self) -> Vec<UsageEvent> {
        self.events.lock().unwrap().clone()
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.count(f)
    }

    fn sync(&mut self, shown: bool) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(shown, ThemeName::Dark, cx));
        });
        self.settle();
    }
}

#[test]
fn loading_draws_the_placeholders() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    data.set_accounts(Some(Answer::Pending));
    data.set_sessions(Answer::Pending);
    data.set_overview(Answer::Pending);
    let mut ui = open(app, data);
    assert!(ui.drawn("usage-screen"));
    assert!(ui.drawn("usage-loading"));
    assert!(ui.drawn("spend-overview-pending"));
    assert!(!ui.drawn("spend-overview-body"));
    // As the TS: no profiles yet reads as none (`accounts?.profiles ?? []`).
    assert!(ui.drawn("accounts-empty"));
    assert!(!ui.drawn("usage-account-rows"));
    // The mount asked once for each.
    assert_eq!(ui.count(|c| *c == Call::Accounts), 1);
    assert_eq!(ui.count(|c| *c == Call::Sessions), 1);
    assert_eq!(ui.count(|c| *c == Call::Overview), 1);
}

#[test]
fn the_demo_machine() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    assert!(!ui.drawn("usage-loading"));
    for id in ["acc_3f2a9c81", "acc_51d0e9a2", "acc_7c1e0b44"] {
        assert!(ui.drawn(&format!("account-row-{id}")), "{id}");
    }
    assert!(ui.drawn("account-active-acc_3f2a9c81"));
    assert!(!ui.drawn("account-active-acc_51d0e9a2"));
    // The active row has no Switch.
    assert!(!ui.drawn("account-switch-acc_3f2a9c81"));
    assert!(ui.drawn("account-switch-acc_51d0e9a2"));
    assert!(ui.drawn("accounts-new-sessions-note"));
    // The session, then the active profile's info over it.
    assert_eq!(
        ui.count(|c| matches!(c, Call::Account(_))),
        1,
        "the first session's account"
    );
    assert_eq!(
        ui.count(|c| *c == Call::Profile("acc_3f2a9c81".into(), false)),
        1
    );
    assert!(ui.drawn("usage-active-profile"));
    assert!(ui.drawn("usage-account-rows"));
    assert!(ui.drawn("usage-provider-active-firstParty"));
    assert!(!ui.drawn("usage-provider-active-bedrock"));
    // The overview: tiles, the chart's bars, the legend, both tables.
    for t in ["total", "today", "last-7d", "last-30d"] {
        assert!(ui.drawn(&format!("spend-tile-{t}")), "{t}");
    }
    assert!(ui.drawn("spend-overview-chart"));
    assert!(ui.drawn("spend-overview-legend"));
    let today = ui.page(|p| p.overview.today);
    assert_eq!(today, Some(NOW));
    let (last, keys) = ui.page(|p| {
        let d = p.overview.data.as_ref().unwrap();
        let day = d.days.last().unwrap();
        (day.date.clone(), day.by_project.len())
    });
    assert!(keys > 0);
    assert!(ui.drawn(&format!("spend-day-{last}")));
    let groups = ["g0", "g1", "g2", "g3", "g4", "g5", "rest"];
    let segs = groups
        .iter()
        .filter(|g| ui.drawn(&format!("spend-segment-{last}-{g}")))
        .count();
    assert!(
        segs >= 1 && segs <= keys,
        "{segs} segments for {keys} projects"
    );
    assert!(ui.drawn("spend-overview-projects"));
    assert!(ui.drawn("spend-overview-accounts"));
    assert!(ui.drawn("spend-overview-projects-row--Users-demo-src-claudius"));
    // More than eight projects: eight rows and "Show all N".
    let n = ui.page(|p| p.overview.data.as_ref().unwrap().projects.len());
    assert!(n > 8);
    assert!(ui.drawn("spend-overview-projects-show-all"));
    assert!(!ui.drawn("spend-overview-accounts-show-all"));
    // A removed account is marked.
    assert!(ui.drawn("spend-account-removed-acc_old_trial"));
    assert!(ui.drawn("usage-providers"));
    assert!(ui.drawn("usage-logout"));
    assert!(ui.drawn("usage-counters"));
}

#[test]
fn the_overview_toggles() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    let last = ui.page(|p| {
        p.overview
            .data
            .as_ref()
            .unwrap()
            .days
            .last()
            .unwrap()
            .date
            .clone()
    });
    ui.click("spend-range-90");
    assert_eq!(ui.page(|p| p.overview.range), 90);
    ui.click("spend-mode-account");
    assert_eq!(ui.page(|p| p.overview.mode), Mode::Account);
    assert!(ui.drawn(&format!("spend-day-{last}")));
    ui.click("spend-overview-projects-show-all");
    assert_eq!(ui.page(|p| p.overview.show_all), [true, false]);
    let n = ui.page(|p| p.overview.data.as_ref().unwrap().projects.len());
    let last_key = ui.page(|p| {
        let d = p.overview.data.as_ref().unwrap();
        d.projects[d.projects.len() - 1].key.clone()
    });
    assert!(n > 8);
    assert!(ui.drawn(&format!("spend-overview-projects-row-{last_key}")));
    ui.click("spend-overview-projects-show-all");
    assert_eq!(ui.page(|p| p.overview.show_all), [false, false]);
    ui.click("spend-range-30");
    ui.click("spend-mode-project");
    assert_eq!(
        ui.page(|p| (p.overview.range, p.overview.mode)),
        (30, Mode::Project)
    );
    // No refetch for a toggle.
    assert_eq!(ui.count(|c| *c == Call::Overview), 1);
}

#[test]
fn the_links() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("usage-back");
    ui.click("spend-project-link--Users-demo-src-claudius");
    assert_eq!(
        ui.events(),
        [
            UsageEvent::Navigate("/".into()),
            UsageEvent::Navigate("/wks_3f2a9c81d0e4/cost".into())
        ]
    );
    // A project without a workspace isn't a link.
    assert!(!ui.drawn("spend-project-link--Users-demo-src-infra-terraform"));
}

#[test]
fn refresh_asks_again() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("usage-refresh");
    assert_eq!(ui.count(|c| *c == Call::Overview), 2);
    assert_eq!(ui.count(|c| *c == Call::Sessions), 2);
    assert_eq!(ui.count(|c| *c == Call::Accounts), 1);
    // The profile again, past the server's cache.
    assert_eq!(
        ui.count(|c| *c == Call::Profile("acc_3f2a9c81".into(), true)),
        1
    );
    assert!(!ui.drawn("usage-loading"));
    assert_eq!(ui.page(|p| p.overview.today), Some(NOW));
}

#[test]
fn switch_delete_and_auto_rotate() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("account-switch-acc_51d0e9a2");
    assert_eq!(ui.count(|c| *c == Call::Switch("acc_51d0e9a2".into())), 1);
    assert!(ui.drawn("account-active-acc_51d0e9a2"));
    assert!(!ui.drawn("account-active-acc_3f2a9c81"));
    assert!(ui.drawn("account-switch-acc_3f2a9c81"));
    // The new active profile's info.
    assert_eq!(
        ui.count(|c| *c == Call::Profile("acc_51d0e9a2".into(), false)),
        1
    );
    assert_eq!(ui.page(|p| p.pending_id.clone()), None);
    // Delete: the confirm, Cancel keeps it.
    ui.click("account-delete-acc_7c1e0b44");
    assert!(ui.drawn("accounts-confirm"));
    ui.click("accounts-confirm-cancel");
    assert!(!ui.drawn("accounts-confirm"));
    assert_eq!(ui.count(|c| matches!(c, Call::Delete(_))), 0);
    assert!(ui.drawn("account-row-acc_7c1e0b44"));
    ui.click("account-delete-acc_7c1e0b44");
    ui.click("accounts-confirm-ok");
    assert_eq!(ui.count(|c| *c == Call::Delete("acc_7c1e0b44".into())), 1);
    assert!(!ui.drawn("account-row-acc_7c1e0b44"));
    // Auto-rotate with two profiles.
    ui.click("accounts-auto-rotate-toggle");
    assert_eq!(ui.count(|c| *c == Call::AutoRotate(true)), 1);
    assert!(ui.page(|p| p.accounts.as_ref().unwrap().auto_rotate_on_rate_limit));
    ui.click("accounts-auto-rotate-toggle");
    assert_eq!(ui.count(|c| *c == Call::AutoRotate(false)), 1);
    // Down to one: the toggle does nothing.
    ui.click("account-delete-acc_3f2a9c81");
    ui.click("accounts-confirm-ok");
    ui.click("accounts-auto-rotate-toggle");
    assert_eq!(ui.count(|c| matches!(c, Call::AutoRotate(_))), 2);
}

/// GF181: the sign-in page opens, also when this one was left meanwhile.
#[test]
fn the_sign_in_page_opens_after_the_page_was_left() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("accounts-add-btn");
    ui.type_into("account-add-label", "Second Max");
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(|p| p.start_browser_login(), cx);
            s.sync(false, ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.events(), [UsageEvent::External(DEMO_AUTH_URL.into())]);
}

#[test]
fn the_browser_sign_in() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("accounts-add-btn");
    assert!(ui.drawn("account-add-form"));
    assert!(ui.drawn("account-oauth-box"));
    assert!(!ui.drawn("accounts-add-btn"));
    // A label first.
    ui.click("account-oauth-start");
    assert!(ui.drawn("account-add-error"));
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some(LABEL_FIRST)
    );
    assert_eq!(ui.count(|c| *c == Call::OAuthStart), 0);
    ui.type_into("account-add-label", "Second Max");
    assert_eq!(ui.page(|p| p.form.label.clone()), "Second Max");
    ui.click("account-oauth-start");
    assert_eq!(ui.count(|c| *c == Call::OAuthStart), 1);
    assert_eq!(ui.events(), [UsageEvent::External(DEMO_AUTH_URL.into())]);
    assert!(ui.drawn("account-oauth-flow"));
    assert!(!ui.drawn("account-add-error"));
    // The URL again by hand.
    ui.click("account-oauth-authurl");
    assert_eq!(ui.events().len(), 2);
    // A bad code spends the flow.
    ui.type_into("account-oauth-code", "expired#state");
    ui.click("account-oauth-submit");
    assert!(ui.drawn("account-add-error"));
    assert!(!ui.drawn("account-oauth-flow"));
    assert!(ui.drawn("account-oauth-start"));
    assert_eq!(ui.field(Slot::Code).as_deref(), Some(""));
    // Again, with a good one: a new active profile.
    ui.click("account-oauth-start");
    ui.type_into("account-oauth-code", "good-code#state");
    ui.click("account-oauth-submit");
    assert_eq!(
        ui.count(|c| matches!(c, Call::OAuthComplete { code, label, .. } if code == "good-code#state" && label == "Second Max")),
        1
    );
    assert!(!ui.drawn("account-add-form"));
    assert!(ui.drawn("accounts-add-btn"));
    assert_eq!(ui.page(|p| p.profiles().len()), 4);
    // The form is clean when opened again.
    ui.click("accounts-add-btn");
    assert_eq!(ui.field(Slot::Label).as_deref(), Some(""));
    ui.click("account-add-cancel");
    assert!(!ui.drawn("account-add-form"));
}

/// tests/e2e/cc-parity-2.1.330-account-on-hold.spec.ts's link and notice.
const APPEAL: &str = "https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666";
const NOTICE: &str = "Your account is on hold and can't sign in to Claude Code. View details or appeal: https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666 (Reference: TS-0a1b2c3d-1111-2222-3333-444455556666)";

/// The spec's steps: Add account, a label, the browser sign-in, a code,
/// Complete.
fn sign_in_refused(ui: &mut Ui, answer: OAuthError) {
    ui.data.set_oauth_complete(Some(Answer::Ready(Err(answer))));
    if !ui.drawn("account-add-form") {
        ui.click("accounts-add-btn");
        ui.type_into("account-add-label", "Work");
    }
    ui.click("account-oauth-start");
    ui.type_into("account-oauth-code", "code#x");
    ui.click("account-oauth-submit");
}

/// CC 2.1.330 (the spec's one test): an on-hold account's sign-in shows the
/// engine's notice in the error box, its appeal URL a link that opens in the
/// browser (`target="_blank"`); a plain refusal, or a URL the engine's rule
/// rejects, draws no link.
#[test]
fn cc_2_1_330_an_on_hold_sign_in_shows_the_notice_and_its_appeal_link() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    sign_in_refused(&mut ui, OAuthError::with_appeal(NOTICE, APPEAL));
    assert!(ui.drawn("account-add-error"));
    assert_eq!(ui.page(|p| p.form.error.clone()).as_deref(), Some(NOTICE));
    assert!(!NOTICE.contains("token exchange failed"));
    assert!(ui.drawn("account-on-hold-appeal"));
    // The link is a run of the box's text: its first words open nothing.
    let opened = ui.events().len();
    let b = ui
        .cx
        .debug_bounds("account-on-hold-appeal")
        .expect("the notice");
    let error = ui.cx.debug_bounds("account-add-error").unwrap();
    // Inside the error box (`error.getByTestId(...)`).
    assert!(error.left() <= b.left() && b.right() <= error.right());
    assert!(error.top() <= b.top() && b.bottom() <= error.bottom());
    ui.cx
        .simulate_click(b.origin + point(px(4.), px(6.)), Modifiers::none());
    ui.settle();
    assert_eq!(ui.events().len(), opened);
    // The URL's words do: across each line from its start, the first click
    // that opens anything opens the appeal page.
    let mut y = b.top() + px(8.);
    'lines: while y < b.bottom() {
        let mut x = b.left() + px(4.);
        while x < b.right() {
            ui.cx.simulate_click(point(x, y), Modifiers::none());
            ui.cx.run_until_parked();
            if ui.events().len() > opened {
                break 'lines;
            }
            x += px(8.);
        }
        y += px(16.);
    }
    assert_eq!(ui.events()[opened..], [UsageEvent::External(APPEAL.into())]);
    // The form is back at its start button.
    assert!(ui.drawn("account-oauth-start"));
    assert!(!ui.drawn("account-oauth-flow"));

    // A refusal without a link: the text only.
    sign_in_refused(
        &mut ui,
        OAuthError::new("OAuth flow expired or unknown \u{2014} start sign-in again"),
    );
    assert!(ui.drawn("account-add-error"));
    assert!(!ui.drawn("account-on-hold-appeal"));
    // An appeal URL the engine's rule rejects: never linked.
    let evil = "http://evil.example/";
    sign_in_refused(
        &mut ui,
        OAuthError::with_appeal(
            format!("Your account is on hold \u{2026} appeal: {evil}"),
            evil,
        ),
    );
    assert!(ui.drawn("account-add-error"));
    assert!(!ui.drawn("account-on-hold-appeal"));
    // The notice again, then a label refusal: the stale link isn't drawn.
    sign_in_refused(&mut ui, OAuthError::with_appeal(NOTICE, APPEAL));
    assert!(ui.drawn("account-on-hold-appeal"));
    ui.type_into("account-add-label", " ");
    ui.click("account-oauth-start");
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some(LABEL_FIRST)
    );
    assert!(ui.drawn("account-add-error"));
    assert!(!ui.drawn("account-on-hold-appeal"));
}

#[test]
fn a_pasted_key() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    let mut ui = open(app, data.clone());
    ui.click("accounts-add-btn");
    ui.click("account-add-kind");
    ui.click("account-add-kind-api-key");
    assert!(ui.drawn("account-paste-form"));
    assert!(!ui.drawn("account-oauth-box"));
    ui.type_into("account-add-label", "Work API 2");
    // Add stays disabled without the key.
    ui.click("account-add-submit");
    assert_eq!(ui.count(|c| matches!(c, Call::Add(_))), 0);
    // A refusal shows; the form stays.
    data.set_add(Some(Answer::Ready(Err("invalid API key format".into()))));
    ui.type_into("account-add-secret", "fake-key-1234");
    assert_eq!(ui.page(|p| p.form.secret.clone()), "fake-key-1234");
    ui.click("account-add-submit");
    assert_eq!(ui.count(|c| matches!(c, Call::Add(_))), 1);
    assert!(ui.drawn("account-add-error"));
    assert!(ui.drawn("account-paste-form"));
    // Then it's taken.
    data.set_add(None);
    ui.click("account-add-submit");
    let added = data.calls().into_iter().rev().find_map(|c| match c {
        Call::Add(i) => Some(i),
        _ => None,
    });
    let added = added.unwrap();
    assert_eq!(
        added.to_json(),
        r#"{"label":"Work API 2","kind":"api-key","secret":"fake-key-1234"}"#
    );
    assert!(!ui.drawn("account-add-form"));
    assert_eq!(ui.page(|p| p.profiles().len()), 4);
    // The oauth-token paste fallback and back.
    ui.click("accounts-add-btn");
    ui.click("account-oauth-paste-fallback");
    assert!(ui.drawn("account-paste-form"));
    ui.click("account-use-browser");
    assert!(ui.drawn("account-oauth-box"));
}

#[test]
fn a_bedrock_profile() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    let mut ui = open(app, data.clone());
    ui.click("accounts-add-btn");
    ui.click("account-add-kind");
    ui.click("account-add-kind-bedrock");
    assert!(ui.drawn("account-bedrock-form"));
    assert!(ui.drawn("account-bedrock-aws-profile"));
    ui.click("account-bedrock-auth");
    ui.click("account-bedrock-auth-access-keys");
    assert!(!ui.drawn("account-bedrock-aws-profile"));
    assert!(ui.drawn("account-bedrock-access-key-id"));
    assert!(ui.drawn("account-bedrock-session-token"));
    ui.click("account-bedrock-advanced-toggle");
    assert!(ui.drawn("account-bedrock-base-url"));
    ui.click("account-bedrock-prefix");
    ui.click("account-bedrock-prefix-eu");
    ui.type_into("account-add-label", "AWS eu");
    ui.type_into("account-bedrock-region", "eu-central-1");
    ui.type_into("account-bedrock-access-key-id", "AKIADEMO0000EXAMPLE");
    ui.type_into("account-add-secret", "demo-secret");
    ui.click("account-add-submit");
    let added = data
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Add(i) => Some(i),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        added.to_json(),
        r#"{"label":"AWS eu","kind":"bedrock","secret":"demo-secret","bedrock":{"auth":"access-keys","region":"eu-central-1","accessKeyId":"AKIADEMO0000EXAMPLE","sessionToken":"","model":"","regionPrefix":"eu","baseUrl":""}}"#
    );
    assert!(!ui.drawn("account-add-form"));
}

#[test]
fn an_empty_machine() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::empty());
    assert!(ui.drawn("accounts-empty"));
    assert!(ui.drawn("usage-account-empty"));
    assert!(!ui.drawn("usage-account-rows"));
    assert!(!ui.drawn("usage-loading"));
    // No profile, no session: no account call, no profile call.
    assert_eq!(ui.count(|c| matches!(c, Call::Account(_))), 0);
    assert_eq!(ui.count(|c| matches!(c, Call::Profile(..))), 0);
    assert!(ui.drawn("spend-overview-body"));
    assert!(!ui.drawn("spend-overview-projects-show-all"));
    // The Add button opens the form in place of the empty note.
    ui.click("accounts-add-btn");
    assert!(!ui.drawn("accounts-empty"));
}

#[test]
fn the_errors() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    data.set_overview(Answer::Ready(Err("HTTP 500".into())));
    data.set_account(Answer::Ready(Err("session not found".into())));
    data.set_profile(Some(Answer::Ready(Ok(Some(ProfileInfo {
        provider: Some("firstParty".into()),
        profile_id: "acc_3f2a9c81".into(),
        profile_label: "Personal Max".into(),
        profile_kind: "oauth-token".into(),
        errored: true,
        error: Some("OAuth profile lookup failed: 401".into()),
        ..ProfileInfo::default()
    })))));
    let mut ui = open(app, data.clone());
    assert!(ui.drawn("spend-overview-error"));
    assert!(!ui.drawn("spend-overview-body"));
    assert!(ui.drawn("usage-profile-error"));
    // A refused switch: the list's error.
    data.set_mutation(Some(Answer::Ready(Mutation::Refused(
        "profile not found".into(),
    ))));
    ui.click("account-switch-acc_51d0e9a2");
    assert!(ui.drawn("accounts-error"));
    assert!(ui.drawn("account-active-acc_3f2a9c81"));
    // The mount's accounts failing.
    let failing = FixtureUsageData::demo_at(NOW);
    failing.set_accounts(Some(Answer::Ready(Err("HTTP 500".into()))));
    failing.set_sessions(Answer::Ready(Ok(Some(serde_json::json!({"id": "s1"})))));
    failing.set_account(Answer::Ready(Err("session not found".into())));
    let mut ui = open(app, failing);
    assert!(ui.drawn("accounts-error"));
    assert!(ui.drawn("usage-account-error"));
}

#[test]
fn leaving_unmounts() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    let mut ui = open(app, data);
    ui.click("accounts-add-btn");
    ui.type_into("account-add-label", "half typed");
    ui.sync(false);
    assert!(ui.cx.update(|_, cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("accounts-section"));
    // Back: a new page, every fetch again, the form closed and empty.
    ui.sync(true);
    assert_eq!(ui.count(|c| *c == Call::Accounts), 2);
    assert_eq!(ui.count(|c| *c == Call::Overview), 2);
    assert!(!ui.page(|p| p.adding));
    ui.click("accounts-add-btn");
    assert_eq!(ui.field(Slot::Label).as_deref(), Some(""));
    assert_eq!(ui.page(|p| p.form.kind), AccountKind::OauthToken);
}

#[test]
fn the_add_form_selects_take_the_browsers_keys() {
    let app = &mut app();
    let data = FixtureUsageData::demo_at(NOW);
    let mut ui = open(app, data.clone());
    ui.click("accounts-add-btn");
    let open = |ui: &mut Ui| {
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| screen.read(cx).select_open())
    };
    let keys = |ui: &mut Ui, keys: &str| {
        ui.cx.simulate_keystrokes(keys);
        ui.settle();
    };
    let focus = |ui: &mut Ui, which: FormSelect| {
        let screen = ui.screen.clone();
        ui.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.focus_select(which, window, cx)));
        ui.settle();
    };
    // Kind: a press opens it in the TS's order. It has the Label field's
    // classes (`px-2 py-1 text-xs`), and Chromium draws the `<select>` 28
    // px tall against the field's 26, as wide, its 16 px line centred, its
    // text 13 px in (U21p13n).
    ui.click("account-add-kind");
    assert_eq!(open(&mut ui), Some(FormSelect::Kind));
    for k in ["oauth-token", "api-key", "bedrock"] {
        assert!(ui.drawn(&format!("account-add-kind-{k}")), "{k}");
    }
    let kind = ui.cx.debug_bounds("account-add-kind").unwrap();
    let label = ui.cx.debug_bounds("account-add-label").unwrap();
    let text = ui.cx.debug_bounds("account-add-kind-text").unwrap();
    assert_eq!(
        (kind.size.width, kind.size.height, label.size.height),
        (label.size.width, gpui::px(28.), gpui::px(26.))
    );
    assert_eq!(
        (
            text.left() - kind.left(),
            text.top() - kind.top(),
            text.size.height
        ),
        (gpui::px(13.), gpui::px(6.), gpui::px(16.))
    );
    // Escape closes it; Down Down Enter picks the API key: the paste form.
    keys(&mut ui, "escape");
    assert_eq!(open(&mut ui), None);
    assert!(!ui.drawn("account-add-kind-list"));
    keys(&mut ui, "down down enter");
    assert_eq!(ui.page(|p| p.form.kind), AccountKind::ApiKey);
    assert!(ui.drawn("account-paste-form"));
    // Kind is in no `<form>`: Enter on it adds nothing, even when Add could.
    ui.type_into("account-add-label", "Work");
    ui.type_into("account-add-secret", "k-1");
    focus(&mut ui, FormSelect::Kind);
    keys(&mut ui, "enter");
    assert_eq!(ui.count(|c| matches!(c, Call::Add(_))), 0);
    assert_eq!(open(&mut ui), None);
    // Typing on the closed select picks: `a` after "API key" is Bedrock.
    keys(&mut ui, "a");
    assert_eq!(ui.page(|p| p.form.kind), AccountKind::Bedrock);
    assert!(ui.drawn("account-bedrock-form"));
    // AWS auth: `c` is "Credentials already in the environment".
    focus(&mut ui, FormSelect::Auth);
    keys(&mut ui, "c");
    assert_eq!(ui.page(|p| p.form.bedrock_auth), BedrockAuth::Ambient);
    assert!(!ui.drawn("account-bedrock-aws-profile"));
    // The prefix (under Advanced): a click opens, a click picks.
    ui.click("account-bedrock-advanced-toggle");
    ui.click("account-bedrock-prefix");
    assert_eq!(open(&mut ui), Some(FormSelect::Prefix));
    for k in ["default", "us", "eu", "apac", "jp", "au", "global"] {
        assert!(ui.drawn(&format!("account-bedrock-prefix-{k}")), "{k}");
    }
    ui.click("account-bedrock-prefix-jp");
    assert_eq!(open(&mut ui), None);
    assert_eq!(ui.page(|p| p.form.prefix), Some("jp"));
    // Hiding Advanced while its list is open closes it with it (the model
    // hides it here: a press on the toggle would close the list anyway).
    ui.click("account-bedrock-prefix");
    assert_eq!(open(&mut ui), Some(FormSelect::Prefix));
    let screen = ui.screen.clone();
    let toggle = |ui: &mut Ui| {
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        p.toggle_advanced();
                        Vec::new()
                    },
                    cx,
                )
            })
        });
        ui.settle();
    };
    toggle(&mut ui);
    assert_eq!(open(&mut ui), None);
    toggle(&mut ui);
    assert!(!ui.drawn("account-bedrock-prefix-list"));
    // Enter on a closed select of the Bedrock `<form>` submits it.
    focus(&mut ui, FormSelect::Prefix);
    keys(&mut ui, "enter");
    let added = data
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Add(i) => Some(i),
            _ => None,
        })
        .expect("an add");
    assert_eq!(
        added.to_json(),
        r#"{"label":"Work","kind":"bedrock","bedrock":{"auth":"ambient","region":"","model":"","regionPrefix":"jp","baseUrl":""}}"#
    );
}

/// `/usage#accounts` (U21p4): the hash scroll (`scrollIntoView()`,
/// `block: "start"`, layout-router.js:156-158) puts the Accounts section at
/// the top of the body, `scroll-mt-12` (page.tsx:773) short of its top: the
/// section is the body's first, so the body scrolls to 0 and the section
/// sits its 24 px of padding under the top, as in the browser. It scrolls
/// on a hash-only change of the shown page and on an arrival; the same
/// fragment again, none, or one that names no element scroll nothing.
#[test]
fn the_accounts_hash_scrolls_the_section_to_the_top_of_the_body() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.cx.simulate_resize(size(px(1100.), px(700.)));
    ui.settle();
    let screen = ui.screen.clone();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("accounts-section").unwrap().origin.y;
    let scroll = |ui: &mut Ui, y: f32| {
        ui.cx
            .update(|_, cx| screen.update(cx, |s, _| s.scroll_to(y)));
        ui.settle();
    };
    // What the host does each frame: the route, then its fragment.
    let route = |ui: &mut Ui, shown: bool, hash: Option<&str>| {
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.sync(shown, ThemeName::Dark, cx);
                s.sync_hash(hash, cx);
            })
        });
        ui.settle();
    };
    let at_top = top(&mut ui);
    let screen_top = ui.cx.debug_bounds("usage-screen").unwrap().origin.y;
    // The 36 px header, then the body's 24 px of padding.
    assert_eq!(at_top, screen_top + px(36. + 24.));
    scroll(&mut ui, 400.);
    assert_eq!(top(&mut ui), at_top - px(400.));

    // The fragment turns to `#accounts` on the shown page.
    route(&mut ui, true, Some("accounts"));
    assert_eq!(top(&mut ui), at_top);

    // The reader scrolls on: the same fragment again keeps the body there,
    // as do no fragment and one naming no element.
    scroll(&mut ui, 400.);
    route(&mut ui, true, Some("accounts"));
    assert_eq!(top(&mut ui), at_top - px(400.));
    route(&mut ui, true, None);
    route(&mut ui, true, Some("spend"));
    assert_eq!(top(&mut ui), at_top - px(400.));

    // Back to `#accounts` from another fragment: a scroll again.
    route(&mut ui, true, Some("accounts"));
    assert_eq!(top(&mut ui), at_top);

    // Leaving, then arriving with `#accounts` on a body left scrolled: the
    // new page opens at the section.
    scroll(&mut ui, 400.);
    route(&mut ui, false, None);
    assert!(!ui.drawn("accounts-section"));
    route(&mut ui, true, Some("accounts"));
    assert_eq!(ui.count(|c| *c == Call::Accounts), 2);
    assert_eq!(top(&mut ui), at_top);
}

/// U21p6: leaving the route and coming back mounts a new page, and the
/// browser draws a fresh `/usage` with its body (`overflow-y-auto`,
/// page.tsx:345) at the top. The screen's scroll handle outlives the page, so
/// the new page resets it, with no fragment or one that names no element;
/// `#accounts` is the hash scroll's (above). A render of the shown page
/// keeps where the reader scrolled.
#[test]
fn coming_back_to_the_page_opens_its_body_at_the_top() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.cx.simulate_resize(size(px(1100.), px(700.)));
    ui.settle();
    let screen = ui.screen.clone();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("accounts-section").unwrap().origin.y;
    let scroll = |ui: &mut Ui, y: f32| {
        ui.cx
            .update(|_, cx| screen.update(cx, |s, _| s.scroll_to(y)));
        ui.settle();
    };
    // What the host does each frame: the route, then its fragment.
    let route = |ui: &mut Ui, shown: bool, hash: Option<&str>| {
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.sync(shown, ThemeName::Dark, cx);
                s.sync_hash(hash, cx);
            })
        });
        ui.settle();
    };
    let at_top = top(&mut ui);

    // The shown page, scrolled: a frame of it keeps the offset.
    scroll(&mut ui, 400.);
    route(&mut ui, true, None);
    assert_eq!(top(&mut ui), at_top - px(400.));

    // Leave, then come back to a plain `/usage`: a new page, at the top.
    route(&mut ui, false, None);
    assert!(!ui.drawn("accounts-section"));
    route(&mut ui, true, None);
    assert_eq!(ui.count(|c| *c == Call::Accounts), 2);
    assert_eq!(top(&mut ui), at_top);

    // A fragment that names no element scrolls nothing: the top too.
    scroll(&mut ui, 400.);
    route(&mut ui, false, None);
    route(&mut ui, true, Some("spend"));
    assert_eq!(ui.count(|c| *c == Call::Accounts), 3);
    assert_eq!(top(&mut ui), at_top);

    // The new page scrolls as before.
    scroll(&mut ui, 400.);
    assert_eq!(top(&mut ui), at_top - px(400.));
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

/// U21p13n: the add form's fields are the TS's `px-2 py-1 [font-mono]
/// text-xs` boxes (page.tsx:946, :1023-1101): 26 px, the text 9 px in on a 16 px
/// line 5 px down; not 36 px around gpui-component's 32 px input with 10 px
/// of padding of its own.
#[test]
fn the_add_form_s_fields_are_the_ts_s_boxes() {
    let app = &mut app();
    let mut ui = open(app, FixtureUsageData::demo_at(NOW));
    ui.click("accounts-add-btn");
    ui.assert_text_box("account-add-label", 26., 9., 5., 16.);
    ui.click("account-add-kind");
    ui.click("account-add-kind-bedrock");
    for sel in ["account-bedrock-region", "account-bedrock-model"] {
        ui.assert_text_box(sel, 26., 9., 5., 16.);
    }
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureUsageData::demo();
    data.set_sessions(Answer::Ready(Ok(Some(serde_json::json!({"id": "s1"})))));
    data.set_account(Answer::Ready(Err(fits::long_text())));
    // An account that is read would take its place.
    data.set_accounts(Some(Answer::Ready(Err("HTTP 500".into()))));
    let mut ui = open(&mut app, data);
    fits::check(&mut ui.cx, "usage-account-error", &["usage-refresh"]);
}

/// GF601: `grid-cols-1 lg:grid-cols-2`.
#[test]
fn the_two_tables_stack_below_1024_px() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureUsageData::demo());
    for (w, stacked) in [(1100., false), (1023., true), (617., true)] {
        ui.cx.simulate_resize(size(px(w), px(4000.)));
        ui.settle();
        let projects = ui.cx.debug_bounds("spend-overview-projects").unwrap();
        let accounts = ui.cx.debug_bounds("spend-overview-accounts").unwrap();
        assert_eq!(accounts.top() >= projects.bottom(), stacked, "{w}");
        assert!(projects.size.width > px(390.), "{w}: {projects:?}");
    }
}

/// Drags over `selector` from its first character past its last:
/// what Cmd+C copies.
fn drag_copy(cx: &mut VisualTestContext, selector: &'static str) -> String {
    let b = cx.debug_bounds(selector).expect("on screen");
    let end = b.bottom_right() - point(px(1.), px(2.));
    cx.simulate_mouse_down(
        b.origin + point(px(0.), px(2.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(gpui_kit::base::TextSelection::selected_text)
}

/// GF269: the page's commands are copied as they are, line breaks included.
#[test]
fn the_commands_are_selected_by_a_drag_and_copied() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureUsageData::demo());
    assert_eq!(
        drag_copy(&mut ui.cx, "usage-env-bedrock"),
        "export CLAUDE_CODE_USE_BEDROCK=1\nexport AWS_REGION=us-east-1"
    );
    let logout = drag_copy(&mut ui.cx, "usage-logout-commands");
    assert!(logout.contains("claude auth logout"), "{logout}");
}

/// GF618: a command longer than its box scrolls sideways to its end.
#[test]
fn a_long_command_scrolls_sideways() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureUsageData::demo());
    ui.cx.simulate_resize(size(px(700.), px(6000.)));
    ui.settle();
    for id in ["usage-env-vertex", "usage-logout-commands"] {
        let boxed: &'static str = Box::leak(format!("{id}-box").into_boxed_str());
        let frame = ui.cx.debug_bounds(boxed).unwrap();
        let was = ui.cx.debug_bounds(id).unwrap();
        assert!(was.size.width + px(16.) >= frame.size.width, "{id}");
        if id == "usage-env-vertex" {
            assert!(was.right() > frame.right(), "{was:?} in {frame:?}");
        }
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: frame.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(-10_000.), px(0.))),
            ..Default::default()
        });
        ui.settle();
        // The box's padding is after it.
        let end = ui.cx.debug_bounds(id).unwrap().right() + px(8.);
        assert!((end - frame.right()).abs() < px(1.), "{id}: {end:?}");
    }
}

/// GF269: an error cut at the header's edge is copied whole.
#[test]
fn the_header_s_error_is_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixtureUsageData::demo();
    data.set_sessions(Answer::Ready(Ok(Some(serde_json::json!({"id": "s1"})))));
    data.set_accounts(Some(Answer::Ready(Err("HTTP 500".into()))));
    data.set_account(Answer::Ready(Err(long.clone())));
    let mut ui = open(&mut app, data);
    assert_eq!(
        drag_copy(&mut ui.cx, "usage-account-error"),
        format!("account: {long}")
    );
}
