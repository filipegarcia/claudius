//! The Doctor page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: what each state draws (loading, error, all green, warnings,
//! failures, a fix in flight, a fix refused), Re-run, the Fix flow (the
//! `cc-parity-2.1.205-doctor-fix` e2e spec), the links, the
//! `?section=prompt-audit` deep link (`cc-parity-2.1.283-prompt-audit`) and
//! the unmount. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_doctor::data::DoctorData;
use claudius_doctor::fixture::{self, Answer, Call, DEMO_WS, FixtureDoctorData};
use claudius_doctor::page::{DoctorPage, Reply};
use claudius_doctor::view::{DoctorEvent, DoctorScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<DoctorScreen>,
    data: FixtureDoctorData,
    events: Arc<Mutex<Vec<DoctorEvent>>>,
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

fn open_at(
    app: &mut TestAppContext,
    data: FixtureDoctorData,
    section: Option<&str>,
    height: f32,
) -> Ui {
    let doctor: Arc<dyn DoctorData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| DoctorScreen::new(doctor, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1200.), px(height)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let section = section.map(str::to_owned);
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &DoctorEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(section), ThemeName::Dark, cx));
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

fn open(app: &mut TestAppContext, data: FixtureDoctorData) -> Ui {
    open_at(app, data, None, 2400.)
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

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s)
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.bounds(selector).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&DoctorPage) -> T) -> T {
        self.cx
            .update(|_, cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn mounted(&mut self) -> bool {
        self.cx
            .update(|_, cx| self.screen.read(cx).page().is_some())
    }

    fn scroll_top(&mut self) -> f32 {
        self.cx.update(|_, cx| self.screen.read(cx).scroll_top())
    }

    fn sync(&mut self, section: Option<Option<&str>>) {
        let route = section.map(|s| s.map(str::to_owned));
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.sync(route, ThemeName::Dark, cx)));
        self.settle();
    }

    fn reports(&self) -> usize {
        self.data.count(|c| *c == Call::Report)
    }

    fn events(&self) -> Vec<DoctorEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Whether `inner`'s box lies inside `outer`'s.
    fn within(&mut self, inner: &str, outer: &str) -> bool {
        let (i, o) = (self.bounds(inner).unwrap(), self.bounds(outer).unwrap());
        i.origin.y >= o.origin.y && i.bottom() <= o.bottom()
    }
}

const ROWS: [&str; 6] = [
    "node",
    "agent-sdk",
    "auth",
    "claude-dir",
    "projects-dir",
    "git",
];

#[test]
fn loading_draws_the_header_only() {
    let mut app = app();
    let data = FixtureDoctorData::demo();
    data.set_report(Answer::Pending);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("doctor-screen"));
    assert!(ui.drawn("doctor-loading"));
    assert!(ui.drawn("doctor-rerun"));
    assert!(ui.drawn("doctor-back"));
    assert!(!ui.drawn("doctor-stats"));
    assert!(!ui.drawn("doctor-checks-section"));
    assert!(!ui.drawn("doctor-prompt-audit-section"));
    assert!(!ui.drawn("doctor-error"));
    assert_eq!(ui.reports(), 1);
}

#[test]
fn a_failed_first_run_shows_its_error_and_no_body() {
    let mut app = app();
    let data = FixtureDoctorData::demo();
    data.set_report(Answer::Ready(Err("HTTP 500".into())));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("doctor-error"));
    assert_eq!(
        ui.page(|p| p.error_shown().map(str::to_owned)),
        Some("HTTP 500".into())
    );
    assert!(!ui.drawn("doctor-loading"));
    assert!(!ui.drawn("doctor-stats"));
    assert!(!ui.drawn("doctor-checks-section"));
    // Re-run works: the body, no error.
    ui.data.set_report(Answer::Ready(Ok(fixture::all_green())));
    ui.click("doctor-rerun");
    assert_eq!(ui.reports(), 2);
    assert!(!ui.drawn("doctor-error"));
    assert!(ui.drawn("doctor-stats"));
}

#[test]
fn all_green_draws_every_row_without_actions() {
    let mut app = app();
    // An ok row with `fixable` and a link still offers neither (the route
    // never sends one, the page checks the status anyway).
    let mut report = fixture::all_green();
    report["checks"][4]["fixable"] = json!(true);
    report["checks"][4]["link"] = json!({"href": "/settings", "label": "Open"});
    let mut ui = open(&mut app, FixtureDoctorData::new(report));
    assert!(!ui.drawn("doctor-loading"));
    for s in ["node", "platform", "arch", "agent-sdk"] {
        assert!(ui.drawn(&format!("doctor-stat-{s}")), "{s}");
    }
    // The stats sit in one row of four (`sm:grid-cols-4`).
    let (n, sdk) = (
        ui.bounds("doctor-stat-node").unwrap(),
        ui.bounds("doctor-stat-agent-sdk").unwrap(),
    );
    assert_eq!(n.origin.y, sdk.origin.y);
    for id in ROWS {
        assert!(ui.drawn(&format!("doctor-check-{id}")), "{id}");
        assert!(ui.drawn(&format!("doctor-detail-{id}")), "{id}");
        assert!(!ui.drawn(&format!("doctor-fix-{id}")), "{id}");
        assert!(!ui.drawn(&format!("doctor-link-{id}")), "{id}");
    }
    let audit = format!("doctor-check-prompt-audit:{DEMO_WS}");
    assert!(ui.drawn(&audit));
    assert!(ui.within(&audit, "doctor-prompt-audit-section"));
    assert!(ui.drawn("doctor-prompt-audit-list"));
    assert!(!ui.drawn("doctor-prompt-audit-empty"));
    assert!(!ui.drawn(&format!("doctor-link-prompt-audit:{DEMO_WS}")));
    // The sections in order: stats, Checks, Prompt audit.
    let (stats, checks, audit) = (
        ui.bounds("doctor-stats").unwrap(),
        ui.bounds("doctor-checks-section").unwrap(),
        ui.bounds("doctor-prompt-audit-section").unwrap(),
    );
    assert!(stats.bottom() < checks.origin.y && checks.bottom() < audit.origin.y);
    // `max-w-3xl`, centered.
    assert!(checks.size.width <= px(720.), "{:?}", checks.size);
    let screen = ui.bounds("doctor-screen").unwrap();
    let left = checks.origin.x - screen.origin.x;
    let right = screen.right() - checks.right();
    assert!(
        (f32::from(left) - f32::from(right)).abs() < 1.,
        "{left:?} {right:?}"
    );
}

#[test]
fn warnings_offer_their_fix_and_links_in_their_sections() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    assert!(ui.drawn("doctor-fix-projects-dir"));
    assert!(!ui.drawn("doctor-fix-claude-dir"), "ok: no fix");
    assert!(!ui.drawn("doctor-fix-auth"), "not fixable");
    let size = format!("claude-md-size:{DEMO_WS}");
    let audit = format!("prompt-audit:{DEMO_WS}");
    let telemetry = format!("telemetry-env:{DEMO_WS}");
    for id in [&size, &audit, &telemetry] {
        assert!(ui.drawn(&format!("doctor-link-{id}")), "{id}");
    }
    // The clean audit is ok: no link.
    assert!(!ui.drawn("doctor-link-prompt-audit:wks_8b1d55e07a29"));
    // Grouped: the audits under Prompt audit, the rest under Checks.
    for id in [&audit, &"prompt-audit:wks_8b1d55e07a29".to_owned()] {
        let row = format!("doctor-check-{id}");
        assert!(ui.within(&row, "doctor-prompt-audit-section"), "{id}");
        assert!(!ui.within(&row, "doctor-checks-section"), "{id}");
    }
    for id in [&size, &telemetry, &"projects-dir".to_owned()] {
        let row = format!("doctor-check-{id}");
        assert!(ui.within(&row, "doctor-checks-section"), "{id}");
    }
    // The links go through the host.
    ui.click(&format!("doctor-link-{size}"));
    ui.click(&format!("doctor-link-{telemetry}"));
    ui.click("doctor-back");
    assert_eq!(
        ui.events(),
        [
            DoctorEvent::Navigate(format!("/{DEMO_WS}/memory")),
            DoctorEvent::Navigate("/settings".into()),
            DoctorEvent::Navigate("/".into()),
        ]
    );
}

#[test]
fn failures_draw_with_the_empty_audit_note() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::new(fixture::failures()));
    assert!(ui.drawn("doctor-check-node"));
    assert!(ui.drawn("doctor-check-prompt-caching"));
    assert!(ui.drawn("doctor-fix-claude-dir"));
    assert!(ui.drawn("doctor-fix-projects-dir"));
    assert!(ui.drawn("doctor-prompt-audit-empty"));
    assert!(!ui.drawn("doctor-prompt-audit-list"));
    assert_eq!(
        ui.page(|p| p.report.as_ref().unwrap().sdk_shown().to_owned()),
        "\u{2014}"
    );
}

#[test]
fn a_fix_reruns_and_the_row_turns_ok() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    ui.click("doctor-fix-projects-dir");
    assert_eq!(
        ui.data.calls(),
        [
            Call::Report,
            Call::Connectivity,
            Call::Fix("projects-dir".into()),
            Call::Report,
            Call::Connectivity,
        ]
    );
    assert!(!ui.drawn("doctor-fix-projects-dir"));
    assert!(ui.drawn("doctor-check-projects-dir"));
    let detail = ui.page(|p| {
        p.general()
            .iter()
            .find(|c| c.id == "projects-dir")
            .and_then(|c| c.detail.clone())
    });
    assert_eq!(detail.as_deref(), Some("writable"));
    assert!(!ui.drawn("doctor-fix-error"));
    assert!(!ui.drawn("doctor-loading"));
}

#[test]
fn a_fix_in_flight_disables_its_button() {
    let mut app = app();
    let data = FixtureDoctorData::new(fixture::failures());
    data.set_fix(Some(Answer::Pending));
    let mut ui = open(&mut app, data);
    ui.click("doctor-fix-claude-dir");
    assert_eq!(ui.page(|p| p.fixing_id.clone()), Some("claude-dir".into()));
    let label = ui.page(|p| p.fix_label(p.general()[3]));
    assert_eq!(label, "Fixing\u{2026}");
    // Disabled: a second click sends nothing.
    ui.click("doctor-fix-claude-dir");
    assert_eq!(ui.data.count(|c| matches!(c, Call::Fix(_))), 1);
    // The other row's stays enabled.
    ui.click("doctor-fix-projects-dir");
    assert_eq!(ui.data.count(|c| matches!(c, Call::Fix(_))), 2);
    assert_eq!(
        ui.page(|p| p.fixing_id.clone()),
        Some("projects-dir".into())
    );
}

#[test]
fn a_refused_fix_shows_in_the_header() {
    let mut app = app();
    let data = FixtureDoctorData::new(fixture::failures());
    data.set_fix(Some(Answer::Ready(Err(
        "EACCES: permission denied, mkdir '/Users/demo/.claude'".into(),
    ))));
    let mut ui = open(&mut app, data);
    ui.click("doctor-fix-claude-dir");
    assert!(ui.drawn("doctor-fix-error"));
    assert_eq!(
        ui.page(|p| p.fix_error_shown()),
        Some("Fix failed: EACCES: permission denied, mkdir '/Users/demo/.claude'".into())
    );
    assert_eq!(ui.reports(), 1, "no re-run");
    assert_eq!(ui.page(|p| p.fixing_id.clone()), None);
    assert!(ui.drawn("doctor-fix-claude-dir"), "still offered");
}

#[test]
fn rerun_keeps_the_report_while_loading_and_under_an_error() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    ui.data.set_report(Answer::Pending);
    ui.click("doctor-rerun");
    assert_eq!(ui.reports(), 2);
    assert!(ui.drawn("doctor-loading"));
    assert!(ui.drawn("doctor-checks-section"));
    ui.data
        .set_report(Answer::Ready(Err("Failed to fetch".into())));
    ui.click("doctor-rerun");
    assert!(!ui.drawn("doctor-loading"));
    assert!(ui.drawn("doctor-error"));
    assert!(ui.drawn("doctor-checks-section"));
    // A falsy body empties the page.
    ui.data.set_report(Answer::Ready(Ok(json!(null))));
    ui.click("doctor-rerun");
    assert!(!ui.drawn("doctor-error"));
    assert!(!ui.drawn("doctor-stats"));
}

#[test]
fn the_deep_link_scrolls_the_prompt_audit_to_the_top() {
    let mut app = app();
    let mut ui = open_at(
        &mut app,
        FixtureDoctorData::demo(),
        Some("prompt-audit"),
        520.,
    );
    assert!(ui.scroll_top() > 0., "scrolled");
    let (body, audit) = (
        ui.bounds("doctor-scroll").unwrap(),
        ui.bounds("doctor-prompt-audit-section").unwrap(),
    );
    // `scrollIntoView({ block: "start" })`, or as far as the body scrolls
    // (its bottom in view).
    assert!(
        (f32::from(audit.origin.y) - f32::from(body.origin.y)).abs() < 1.
            || audit.bottom() <= body.bottom(),
        "{audit:?} in {body:?}"
    );
    // Scrolled back up, a Re-run lands a new report: again.
    ui.cx
        .update(|_, cx| ui.screen.update(cx, |s, _| s.scroll_to(0.)));
    ui.settle();
    assert_eq!(ui.scroll_top(), 0.);
    ui.click("doctor-rerun");
    assert!(ui.scroll_top() > 0.);
    // Without the section: the top.
    let mut app2 = crate::app();
    let mut ui = open_at(&mut app2, FixtureDoctorData::demo(), None, 520.);
    assert_eq!(ui.scroll_top(), 0.);
    // A section change on the mounted page scrolls nothing until the next
    // report.
    ui.sync(Some(Some("prompt-audit")));
    assert_eq!(ui.scroll_top(), 0.);
    assert_eq!(ui.reports(), 1);
    ui.click("doctor-rerun");
    assert!(ui.scroll_top() > 0.);
}

#[test]
fn the_deep_link_scrolls_exactly_to_the_section() {
    let mut app = app();
    // Enough rows below the section that it can reach the top.
    let mut report = fixture::warnings();
    let checks = report["checks"].as_array_mut().unwrap();
    for i in 0..12 {
        checks.push(json!({
            "id": format!("prompt-audit:wks_{i}"), "label": format!("Prompt audit \u{2014} p{i}"),
            "status": "ok", "detail": "No broken references.", "category": "prompt-audit",
        }));
    }
    let mut ui = open_at(
        &mut app,
        FixtureDoctorData::new(report),
        Some("prompt-audit"),
        520.,
    );
    let (body, audit) = (
        ui.bounds("doctor-scroll").unwrap(),
        ui.bounds("doctor-prompt-audit-section").unwrap(),
    );
    assert!(
        (f32::from(audit.origin.y) - f32::from(body.origin.y)).abs() < 1.,
        "{audit:?} {body:?}"
    );
    assert!(ui.scroll_top() > 0.);
}

#[test]
fn leaving_unmounts_and_coming_back_runs_again() {
    let mut app = app();
    let data = FixtureDoctorData::demo();
    data.set_fix(Some(Answer::Pending));
    let mut ui = open(&mut app, data);
    assert!(ui.mounted());
    ui.sync(None);
    assert!(!ui.mounted());
    assert!(!ui.drawn("doctor-checks-section"));
    assert!(ui.drawn("doctor-screen"), "the screen stays, empty");
    ui.sync(Some(None));
    assert!(ui.mounted());
    assert_eq!(ui.reports(), 2);
    assert!(ui.drawn("doctor-checks-section"));
    // A run still in flight when the page left doesn't hold the new one.
    ui.data.set_report(Answer::Pending);
    ui.click("doctor-rerun");
    ui.sync(None);
    ui.data.set_report(Answer::Ready(Ok(fixture::failures())));
    ui.sync(Some(None));
    assert_eq!(ui.page(|p| p.general().len()), 7);
    assert!(!ui.page(|p| p.loading));
    // An answer for the page that left is dropped: a refused fix sent just
    // before leaving doesn't reach the page mounted after.
    ui.data.set_fix(Some(Answer::Ready(Err("EACCES".into()))));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(|p| p.fix("claude-dir"), cx);
            s.sync(None, ThemeName::Dark, cx);
            s.sync(Some(None), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.data.count(|c| matches!(c, Call::Fix(_))), 1);
    assert_eq!(ui.page(|p| p.fix_error.clone()), None);
    assert!(!ui.drawn("doctor-fix-error"));
}

#[test]
fn the_light_theme_draws() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(None), ThemeName::Light, cx)));
    ui.settle();
    assert!(ui.drawn("doctor-checks-section"));
    assert_eq!(ui.reports(), 1, "a theme change runs nothing");
}

#[test]
fn a_remount_starts_at_the_top_and_scrolls_again() {
    let mut app = app();
    let mut ui = open_at(
        &mut app,
        FixtureDoctorData::demo(),
        Some("prompt-audit"),
        520.,
    );
    assert!(ui.scroll_top() > 0.);
    // Left, then back without the section: a new page, at its top.
    ui.sync(None);
    ui.sync(Some(None));
    assert_eq!(ui.reports(), 2);
    assert_eq!(ui.scroll_top(), 0.);
    // Left, then back on the deep link: its first report scrolls again.
    ui.sync(None);
    ui.sync(Some(Some("prompt-audit")));
    assert_eq!(ui.reports(), 3);
    assert!(ui.scroll_top() > 0.);
}

#[test]
fn api_connectivity_renders_all_states() {
    let mut app = app();
    let data = FixtureDoctorData::demo();
    data.set_connectivity(Answer::Pending);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("doctor-api-connectivity-section"));
    assert!(ui.drawn("doctor-api-connectivity-state-testing"));
    assert!(ui.drawn("doctor-api-connectivity-testing"));

    // Ok state.
    ui.data
        .set_connectivity(Answer::Ready(Ok(fixture::api_connectivity_ok())));
    ui.click("doctor-rerun");
    assert!(ui.drawn("doctor-api-connectivity-state-ok"));
    assert!(ui.drawn("doctor-api-connectivity-line-0"));
    assert!(ui.drawn("doctor-api-connectivity-line-1"));
    assert!(!ui.drawn("doctor-api-connectivity-hint"));

    // Fail state with hint.
    ui.data
        .set_connectivity(Answer::Ready(Ok(fixture::api_connectivity_failed())));
    ui.click("doctor-rerun");
    assert!(ui.drawn("doctor-api-connectivity-state-fail"));
    assert!(ui.drawn("doctor-api-connectivity-hint"));

    // Skipped state.
    ui.data
        .set_connectivity(Answer::Ready(Ok(fixture::api_connectivity_skipped())));
    ui.click("doctor-rerun");
    assert!(ui.drawn("doctor-api-connectivity-state-skipped"));

    // Error state.
    ui.data
        .set_connectivity(Answer::Ready(Err("HTTP 503".into())));
    ui.click("doctor-rerun");
    assert!(ui.drawn("doctor-api-connectivity-state-error"));
    assert!(ui.drawn("doctor-api-connectivity-error"));
}

#[test]
fn parity_checks_and_config_files_section_render_and_deep_link() {
    let mut app = app();
    let mut ui = open_at(
        &mut app,
        FixtureDoctorData::new(fixture::parity_warnings()),
        Some("config-files"),
        520.,
    );
    // General checks: tilde CLAUDE_CONFIG_DIR, fseventsd memory, slow shell start.
    for id in [
        "claude-config-dir-tilde",
        "fseventsd-memory",
        "slow-shell-start",
    ] {
        let row = format!("doctor-check-{id}");
        assert!(ui.drawn(&row), "{id}");
        assert!(ui.within(&row, "doctor-checks-section"), "{id}");
    }
    // Config files section: broken agent, skill, keybindings, OTel exporter with no endpoint.
    assert!(ui.drawn("doctor-config-files-section"));
    for id in [
        "config-file:agent:user:broken-agent",
        "config-file:skill:project:broken-skill",
        "config-file:keybindings",
        "config-file:telemetry:otel-endpoint",
    ] {
        let row = format!("doctor-check-{id}");
        assert!(ui.drawn(&row), "{id}");
        assert!(ui.within(&row, "doctor-config-files-section"), "{id}");
        assert!(ui.drawn(&format!("doctor-link-{id}")), "{id}");
    }
    // Deep-linked to config-files: scrolled down.
    assert!(ui.scroll_top() > 0.);
}

/// cc-parity-2.1.355-memory-limit's /doctor half and
/// cc-parity-2.1.353-doctor-sandbox's rows (CC 2.1.354's new `/api/doctor`
/// checks): `config-file:memory:<ws>` under Config files with its "Open
/// Memory" link to `/<ws>/memory`; `sandbox-windows-paths` and
/// `sandbox-managed-off` (warn, no category) under Checks; `prompt-caching`
/// with its link to `/settings`. Each link goes through the host.
#[test]
fn cc_parity_2_1_355_memory_sandbox_and_prompt_caching_rows() {
    let reason = "MEMORY.md is 240 lines \u{2014} only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";
    let report = json!({
        "runtime": {"node": "22.0.0", "platform": "darwin", "arch": "arm64"},
        "sdk": {"version": "0.3.358"},
        "checks": [
            {"id": "node", "label": "Node.js", "status": "ok", "detail": "v22.0.0"},
            {"id": "sandbox-windows-paths", "label": "Sandbox paths", "status": "warn",
             "detail": "Sandbox paths written for Windows name no folder on this computer: C:\\Users\\me\\work"},
            {"id": "sandbox-managed-off", "label": "Sandbox", "status": "warn",
             "detail": "Managed settings turn the sandbox off, so sandbox.enabled: true in ~/.claude/settings.json does nothing. Removing sandbox.enabled from your own settings stops this warning."},
            {"id": "prompt-caching", "label": "Prompt caching", "status": "warn",
             "detail": "DISABLE_PROMPT_CACHING_OPUS is set: prompt caching is off for Opus models.",
             "link": {"href": "/settings", "label": "Open Settings \u{2192} Environment"}},
            {"id": "config-file:memory:ws-this", "label": "MEMORY.md over its load limit \u{2014} claudius",
             "status": "warn",
             "detail": format!("/Users/me/.claude/projects/-this-project/memory/MEMORY.md \u{2014} {reason}"),
             "link": {"href": "/ws-this/memory", "label": "Open Memory"}, "category": "config-files"},
            {"id": "config-file:agents-skills", "label": "Agent and skill files", "status": "ok",
             "detail": "No broken agent or skill files found.", "category": "config-files"},
        ],
    });
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::new(report));
    for id in [
        "sandbox-windows-paths",
        "sandbox-managed-off",
        "prompt-caching",
    ] {
        let row = format!("doctor-check-{id}");
        assert!(ui.within(&row, "doctor-checks-section"), "{id}");
        assert!(!ui.within(&row, "doctor-config-files-section"), "{id}");
    }
    for id in ["config-file:memory:ws-this", "config-file:agents-skills"] {
        assert!(
            ui.within(&format!("doctor-check-{id}"), "doctor-config-files-section"),
            "{id}"
        );
    }
    let memory = ui.page(|p| {
        p.config_files()
            .into_iter()
            .find(|c| c.id == "config-file:memory:ws-this")
            .cloned()
    });
    let memory = memory.expect("the memory row");
    assert_eq!(memory.status, claudius_doctor::types::Status::Warn);
    assert!(memory.detail.as_deref().unwrap().ends_with(reason));
    // A warn row's link shows; the ok rows have none.
    assert!(ui.drawn("doctor-link-config-file:memory:ws-this"));
    assert!(ui.drawn("doctor-link-prompt-caching"));
    assert!(!ui.drawn("doctor-link-sandbox-windows-paths"));
    assert!(!ui.drawn("doctor-link-config-file:agents-skills"));
    // Nothing for the prompt audit in this report: its empty note.
    assert!(ui.drawn("doctor-prompt-audit-empty"));
    ui.click("doctor-link-config-file:memory:ws-this");
    ui.click("doctor-link-prompt-caching");
    assert_eq!(
        ui.events(),
        [
            DoctorEvent::Navigate("/ws-this/memory".into()),
            DoctorEvent::Navigate("/settings".into()),
        ]
    );
}

/// GF477: the connectivity answer comes up to 10 s later, and leaves a
/// reader who scrolled away where they are.
#[test]
fn a_late_answer_doesn_t_scroll_back_to_the_linked_section() {
    for moved in [true, false] {
        let mut app = app();
        let data = FixtureDoctorData::demo();
        data.set_connectivity(Answer::Pending);
        let mut ui = open_at(&mut app, data, Some("config-files"), 520.);
        let linked = ui.scroll_top();
        assert!(linked > 0.);
        if moved {
            ui.cx
                .update(|_, cx| ui.screen.update(cx, |s, _| s.scroll_to(0.)));
            ui.settle();
        }
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(|p| p.reply(Reply::Connectivity(1, Ok(None))), cx)
            })
        });
        ui.settle();
        if moved {
            assert_eq!(ui.scroll_top(), 0.);
        } else {
            let (body, section) = (
                ui.bounds("doctor-scroll").unwrap(),
                ui.bounds("doctor-config-files-section").unwrap(),
            );
            let off = f32::from(section.top() - body.top());
            assert!(off.abs() < 1. || ui.scroll_top() >= linked, "{off}");
        }
        // Once the link is gone, a Re-run scrolls nothing.
        ui.sync(Some(None));
        ui.cx
            .update(|_, cx| ui.screen.update(cx, |s, _| s.scroll_to(0.)));
        ui.data.set_connectivity(Answer::Ready(Ok(json!(null))));
        ui.click("doctor-rerun");
        assert_eq!(ui.scroll_top(), 0.);
    }
}
