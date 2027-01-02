//! The Schedule page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount, the loops group and the jobs list, a
//! job's detail (stats, the skip banner, the runs with their chips), every
//! state (loading, the jobs' error, the loops' error, no jobs, no runs,
//! pick a job / pick a run), the form (presets, the effort row, the dirty
//! guard, a save in flight, a failed save), enable / delete / run now, the
//! polls on their clocks, a run's live stream, and the Chat link. macOS
//! (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_schedule::fixture::{Call, DEMO_NOW, DEMO_WORKSPACE, FixtureScheduleData, Gate};
use claudius_schedule::page::{Confirm, SchedulePage};
use claudius_schedule::view::{Field, ScheduleEvent, ScheduleScreen};
use claudius_schedule::{ReadOnly, ScheduleData};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<ScheduleScreen>,
    data: FixtureScheduleData,
    events: Arc<Mutex<Vec<ScheduleEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureScheduleData) -> Ui {
    let d: Arc<dyn ScheduleData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut s = ScheduleScreen::new(d, cx);
                    s.set_clock(Arc::new(|| DEMO_NOW));
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1400.), px(1200.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &ScheduleEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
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
                gpui_kit::base::test_support::begin_frame(window);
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

    fn drawn_text(&mut self, selector: &str) -> String {
        self.drawn_texts(selector).join("\n")
    }

    fn hover(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx
            .simulate_mouse_move(b.center(), None, Modifiers::none());
        self.settle();
        self.cx.executor().advance_clock(Duration::from_millis(600));
        self.settle();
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

    fn page<T>(&mut self, f: impl FnOnce(&SchedulePage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen<T>(&mut self, f: impl FnOnce(&ScheduleScreen) -> T) -> T {
        let screen = self.screen.clone();
        self.cx.read(|cx| f(screen.read(cx)))
    }

    fn fill(&mut self, field: Field, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.fill(field, &text, window, cx));
        });
        self.settle();
    }

    fn advance(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.settle();
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.calls().iter().filter(|c| f(c)).count()
    }
}

#[test]
fn mounting_reads_jobs_loops_and_the_first_jobs_runs() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    assert_eq!(
        ui.data.calls(),
        [Call::Jobs, Call::Loops, Call::Runs("job-digest".into())]
    );
    assert!(ui.drawn("schedule-screen"));
    assert!(ui.drawn("schedule-header"));
    assert!(!ui.drawn("schedule-loading"));
    assert!(!ui.drawn("schedule-error"));
    // The loops group: a cron loop and two wake-ups, none stale at DEMO_NOW.
    assert!(ui.drawn("schedule-loops"));
    assert!(!ui.drawn("schedule-loops-empty"));
    let key = "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2";
    assert!(ui.drawn(&format!("schedule-loop-{key}")));
    assert!(ui.drawn(&format!("schedule-loop-recurring-{key}")));
    assert!(ui.drawn(&format!("schedule-loop-cancel-{key}")));
    let quiet = "schedule-loop-noop-a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_3";
    assert!(ui.drawn(quiet));
    // GF282: the web's `title`.
    ui.hover(quiet);
    assert!(ui.drawn(
        "tooltip: The agent reported this tick changed nothing \u{2014} it checked and had nothing to report."
    ));
    // The jobs, the first one open.
    for id in ["job-digest", "job-deps", "job-backup"] {
        assert!(ui.drawn(&format!("schedule-job-{id}")), "{id}");
        assert!(ui.drawn(&format!("schedule-job-badge-{id}")), "{id}");
    }
    assert!(ui.drawn("schedule-detail"));
    assert!(ui.drawn("schedule-stat-cron"));
    assert!(ui.drawn("schedule-stat-schedule"));
    assert!(ui.drawn("schedule-stat-model"));
    assert!(ui.drawn("schedule-stat-effort"));
    assert!(!ui.drawn("schedule-skip-banner"));
    for id in ["run-d1", "run-d2", "run-d3"] {
        assert!(ui.drawn(&format!("schedule-run-{id}")), "{id}");
        assert!(ui.drawn(&format!("schedule-run-status-{id}")), "{id}");
    }
    assert!(ui.drawn("schedule-pick-run"));
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-digest")
    );
    assert_eq!(ui.page(|p| p.live_loop_count()), 3);
}

#[test]
fn the_empty_and_error_states() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    assert!(ui.drawn("schedule-loops-empty"));
    assert!(ui.drawn("schedule-jobs-empty"));
    assert!(ui.drawn("schedule-create-first"));
    assert!(ui.drawn("schedule-pick-job"));
    assert!(!ui.drawn("schedule-detail"));
    // "Create your first job" opens the form (and hides the empty state).
    ui.click("schedule-create-first");
    assert!(ui.drawn("schedule-form"));
    assert!(!ui.drawn("schedule-jobs-empty"));

    let mut app = self::app();
    let data = FixtureScheduleData::demo();
    data.fail_jobs(Some("HTTP 500"));
    data.fail_loops(Some("HTTP 502"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("schedule-error"));
    assert!(ui.drawn("schedule-loops-error"));
    assert_eq!(ui.page(|p| p.error.clone()).as_deref(), Some("HTTP 500"));
    assert!(ui.drawn("schedule-pick-job"));
    // A later refresh that works clears it.
    ui.data.fail_jobs(None);
    ui.click("schedule-refresh");
    assert!(!ui.drawn("schedule-error"));
    assert!(ui.drawn("schedule-detail"));
}

#[test]
fn loading_shows_until_the_jobs_land() {
    let mut app = app();
    let data = FixtureScheduleData::demo();
    data.hold(Gate::Jobs);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("schedule-loading"));
    assert!(ui.drawn("schedule-pick-job"));
    ui.data.release(Gate::Jobs);
    ui.settle();
    assert!(!ui.drawn("schedule-loading"));
    assert!(ui.drawn("schedule-detail"));
}

#[test]
fn selecting_a_job_shows_its_skip_banner_and_live_run() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-job-job-deps");
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-deps")
    );
    // `previous_run_in_progress` while its run is still going.
    assert!(ui.drawn("schedule-skip-banner"));
    assert!(!ui.drawn("schedule-stat-model"));
    assert!(ui.drawn("run-live-kind-run-p2"));
    assert!(!ui.drawn("run-live-kind-run-p1"));
    // A live run polls the runs every 2 s.
    assert!(ui.screen(ScheduleScreen::polling_runs));
    let before = ui.count(|c| matches!(c, Call::Runs(id) if id == "job-deps"));
    ui.advance(2_000);
    let after = ui.count(|c| matches!(c, Call::Runs(id) if id == "job-deps"));
    assert_eq!(after, before + 1);
    // A finished job doesn't.
    ui.click("schedule-job-job-backup");
    assert!(!ui.screen(ScheduleScreen::polling_runs));
    assert!(ui.drawn("schedule-runs-empty"));
}

#[test]
fn a_live_run_streams_its_events_until_done() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-job-job-deps");
    ui.click("schedule-run-run-p2");
    assert!(ui.screen(ScheduleScreen::streaming));
    assert!(ui.data.calls().contains(&Call::Stream {
        job_id: "job-deps".into(),
        run_id: "run-p2".into()
    }));
    assert!(ui.drawn("schedule-transcript"));
    assert!(ui.drawn("schedule-transcript-empty"));
    ui.data.push(r#"{"type":"text","text":"hello"}"#);
    ui.settle();
    assert!(ui.drawn("schedule-transcript-pre"));
    assert_eq!(
        ui.page(|p| p.transcript_text()),
        r#"{"type":"text","text":"hello"}"#
    );
    // The server's done: closed, the runs fetched again.
    ui.data.set_runs(vec![json!({
        "id": "run-p2", "jobId": "job-deps", "startedAt": DEMO_NOW - 960_000.0,
        "endedAt": DEMO_NOW, "status": "success", "transcript": [{"type": "result"}]
    })]);
    let before = ui.count(|c| matches!(c, Call::Runs(_)));
    ui.data
        .push(r#"{"type":"ready","sessionId":"run-p2:done"}"#);
    ui.settle();
    assert!(!ui.screen(ScheduleScreen::streaming));
    assert_eq!(ui.count(|c| matches!(c, Call::Runs(_))), before + 1);
    assert_eq!(ui.page(|p| p.transcript_text()), r#"{"type":"result"}"#);
    assert!(!ui.screen(ScheduleScreen::polling_runs));
}

#[test]
fn the_form_saves_a_job_and_selects_it() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    assert!(ui.drawn("schedule-form"));
    assert!(ui.drawn("schedule-cron-description"));
    assert!(ui.drawn("schedule-cron-fires"));
    // A preset sets the cron.
    ui.click("schedule-preset-3");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().fields.cron.clone()),
        "0 9 * * *"
    );
    // A bad cron shows its error instead of the preview.
    ui.fill(Field::Cron, "61 * * * *");
    assert!(ui.drawn("schedule-cron-error"));
    assert!(!ui.drawn("schedule-cron-fires"));
    ui.fill(Field::Cron, "0 9 * * 1-5");
    ui.fill(Field::Name, "Standup notes");
    ui.fill(Field::Prompt, "Write the standup.");
    ui.fill(Field::Model, "claude-opus-4-6");
    ui.click("schedule-effort-select");
    ui.click("schedule-effort-high");
    ui.click("schedule-form-save");
    let created = ui
        .data
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Create(j) => Some(j),
            _ => None,
        })
        .expect("a create");
    assert_eq!(created.name, "Standup notes");
    assert_eq!(created.cron, "0 9 * * 1-5");
    assert_eq!(created.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(created.effort.as_deref(), Some("high"));
    assert!(!ui.drawn("schedule-form"));
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-new-1")
    );
    assert!(ui.drawn("schedule-job-job-new-1"));
    assert!(ui.drawn("schedule-detail"));
}

#[test]
fn saving_and_a_failed_save() {
    let mut app = app();
    let data = FixtureScheduleData::demo();
    data.hold(Gate::Create);
    let mut ui = open(&mut app, data);
    ui.click("schedule-new");
    // Nothing to save yet.
    ui.click("schedule-form-save");
    assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 0);
    ui.fill(Field::Name, "x");
    ui.fill(Field::Prompt, "y");
    ui.click("schedule-form-save");
    assert!(ui.page(|p| p.form.as_ref().unwrap().submitting));
    ui.data
        .fail_create(Some("cron: Invalid characters, got value: x"));
    ui.data.release(Gate::Create);
    ui.settle();
    assert!(ui.drawn("schedule-form"));
    assert!(ui.drawn("schedule-error"));
    assert!(!ui.page(|p| p.form.as_ref().unwrap().submitting));
}

#[test]
fn discarding_a_dirty_form_confirms() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    // Clean: the header's Cancel closes it.
    ui.click("schedule-new");
    assert!(!ui.drawn("schedule-form"));
    ui.click("schedule-new");
    ui.fill(Field::Name, "half typed");
    ui.click("schedule-form-cancel");
    assert!(ui.drawn("schedule-confirm"));
    ui.click("schedule-confirm-cancel");
    assert!(ui.drawn("schedule-form"));
    ui.click("schedule-new");
    assert_eq!(ui.page(|p| p.confirm.clone()), Some(Confirm::Discard));
    ui.click("schedule-confirm-ok");
    assert!(!ui.drawn("schedule-form"));
    assert!(ui.drawn("schedule-detail"));
}

/// U14c1: while the native engine answers the schedule read-only (another
/// Claudius process runs the jobs), the page says so and New job, Create
/// your first job, Enable / Disable, Run now and Delete send nothing; the
/// jobs, a job's runs and the session loops still show.
#[test]
fn a_read_only_schedule_says_so_and_sends_no_change() {
    let mut app = app();
    claudius_a11y::probe::enable();
    let data = FixtureScheduleData::demo();
    data.set_read_only(Some(ReadOnly::Elsewhere));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("schedule-read-only"));
    assert_eq!(
        ui.drawn_text("schedule-read-only"),
        ReadOnly::Elsewhere.note()
    );
    // Spoken: macOS reads a status's value (GF927).
    let said = ui
        .cx
        .update(|window, _| claudius_a11y::probe::find(window, "schedule-read-only"))
        .and_then(|n| n.value().map(str::to_owned));
    assert_eq!(said.as_deref(), Some(ReadOnly::Elsewhere.note()));
    assert!(ui.drawn("schedule-detail"));
    assert!(ui.drawn("schedule-runs"));
    assert!(ui.drawn("schedule-loops"));
    let calls = ui.data.calls().len();
    for sel in [
        "schedule-new",
        "schedule-toggle",
        "schedule-run-now",
        "schedule-delete",
    ] {
        ui.click(sel);
        assert!(!ui.drawn("schedule-form"), "{sel} opened the form");
        assert!(!ui.drawn("schedule-confirm"), "{sel} asked to delete");
    }
    ui.advance(1_500);
    assert_eq!(
        &ui.data.calls()[calls..],
        &[],
        "a read-only page sent a change"
    );
    // The engine takes the jobs over: the next refresh turns them back on.
    ui.data.set_read_only(None);
    ui.click("schedule-refresh");
    assert!(!ui.drawn("schedule-read-only"));
    ui.click("schedule-new");
    assert!(ui.drawn("schedule-form"));

    // No jobs: "Create your first job" is off too.
    let mut app = self::app();
    let data = FixtureScheduleData::empty();
    data.set_read_only(Some(ReadOnly::Off));
    let mut ui = open(&mut app, data);
    assert_eq!(ui.drawn_text("schedule-read-only"), ReadOnly::Off.note());
    ui.click("schedule-create-first");
    assert!(!ui.drawn("schedule-form"));
    assert!(ui.drawn("schedule-jobs-empty"));
}

#[test]
fn enable_delete_and_run_now() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-toggle");
    assert!(ui.data.calls().contains(&Call::Patch {
        id: "job-digest".into(),
        patch: json!({"enabled": false})
    }));
    assert_eq!(ui.data.jobs_json()[0]["enabled"], json!(false));
    // The patch refreshed the list.
    assert_eq!(ui.count(|c| matches!(c, Call::Jobs)), 2);
    let jobs_before = ui.count(|c| matches!(c, Call::Jobs));
    ui.click("schedule-run-now");
    assert!(ui.data.calls().contains(&Call::RunNow("job-digest".into())));
    ui.advance(1_499);
    assert_eq!(ui.count(|c| matches!(c, Call::Jobs)), jobs_before);
    ui.advance(1);
    assert_eq!(ui.count(|c| matches!(c, Call::Jobs)), jobs_before + 1);
    ui.click("schedule-delete");
    assert!(ui.drawn("schedule-confirm"));
    ui.click("schedule-confirm-ok");
    assert!(ui.data.calls().contains(&Call::Delete("job-digest".into())));
    assert!(!ui.drawn("schedule-job-job-digest"));
    // The first job left is open.
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-deps")
    );
}

#[test]
fn cancelling_a_loop_and_the_polls() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    let key = "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2";
    ui.click(&format!("schedule-loop-cancel-{key}"));
    assert!(ui.data.calls().contains(&Call::CancelLoop {
        session_id: "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40".into(),
        loop_id: "c7f2".into()
    }));
    assert!(ui.drawn(&format!("schedule-loop-cancelled-{key}")));
    assert!(!ui.drawn(&format!("schedule-loop-cancel-{key}")));
    // The loops poll every 5 s.
    let loops = ui.count(|c| matches!(c, Call::Loops));
    ui.advance(5_000);
    assert_eq!(ui.count(|c| matches!(c, Call::Loops)), loops + 1);
    // Leaving the route stops the clocks.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx));
    });
    ui.settle();
    assert!(!ui.drawn("schedule-header"));
    let calls = ui.data.calls().len();
    ui.advance(30_000);
    assert_eq!(ui.data.calls().len(), calls);
    // Coming back reads everything again.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        });
    });
    ui.settle();
    assert!(ui.data.calls().len() > calls);
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-chat-link");
    assert_eq!(
        *ui.events.lock().unwrap(),
        vec![ScheduleEvent::Navigate("/".into())]
    );
}

/// In the shell's narrowest window (800 px less the 56 px nav rail, U36)
/// the job's stats wrap: a value that moved under its label sits right
/// there, at the top of the cell, as the TS's inline `<span>`s do, not
/// halfway down a cell stretched by a taller neighbour.
#[test]
fn a_wrapped_stat_value_sits_under_its_label() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.cx.simulate_resize(size(px(744.), px(544.)));
    ui.settle();
    let mut wrapped = 0;
    for sel in ["cron", "schedule", "next", "cwd", "model"] {
        let cell = ui
            .cx
            .debug_bounds(Box::leak(format!("schedule-stat-{sel}").into_boxed_str()))
            .unwrap_or_else(|| panic!("the {sel} stat isn't drawn"));
        let value = ui
            .cx
            .debug_bounds(Box::leak(
                format!("schedule-stat-{sel}-value").into_boxed_str(),
            ))
            .unwrap();
        // One label line (10 px text) and the 4 px gap at most.
        assert!(
            value.top() - cell.top() <= px(24.),
            "the {sel} value starts {:?} below its cell's top",
            value.top() - cell.top()
        );
        if value.top() > cell.top() + px(4.) {
            wrapped += 1;
        }
    }
    assert!(wrapped > 0, "no value wrapped under its label at 744 px");
}

// ---- U14c2: the sticky header and the live dot's pulse -------------------------

#[test]
fn the_durable_jobs_header_sticks_to_the_aside_s_top() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    // A short window: the jobs run past the aside's bottom.
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.settle();
    let aside = ui.cx.debug_bounds("schedule-aside").unwrap();
    let loops = ui.cx.debug_bounds("schedule-loops").unwrap();
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    // In its place, under the session loops.
    assert_eq!(header.origin.y, loops.bottom());
    assert!(!ui.drawn("schedule-jobs-header-slot"));

    // Scrolled 20 px past its place: pinned to the aside's top, with the
    // first job scrolling under it.
    let past = f32::from(loops.size.height) + 20.;
    let scroll = ui.screen(|s| s.aside_scroll().clone());
    scroll.set_offset(gpui::point(px(0.), px(-past)));
    ui.settle();
    assert_eq!(
        f32::from(-scroll.offset().y),
        past,
        "the aside scrolls that far"
    );
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    assert_eq!(header.origin.y, aside.origin.y);
    assert_eq!(header.size.width, aside.size.width);
    let first = ui.cx.debug_bounds("schedule-job-job-digest").unwrap();
    assert!(first.origin.y < header.bottom());
    assert!(first.bottom() > header.bottom());
    // Its place in the column stays taken (hidden), so nothing jumps.
    let loops_now = ui.cx.debug_bounds("schedule-loops").unwrap();
    assert_eq!(loops_now.bottom(), aside.origin.y - px(20.));
    assert_eq!(first.origin.y, loops_now.bottom() + header.size.height);
    // A click on it lands on the header, not on the job under it.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.act(|p| p.select("job-deps"), cx));
    });
    ui.settle();
    ui.click("schedule-jobs-header");
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-deps")
    );
    // The wheel over it still scrolls the aside.
    let over = ui.cx.debug_bounds("schedule-jobs-header").unwrap().center();
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: over,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(10.))),
        ..Default::default()
    });
    ui.settle();
    assert_eq!(f32::from(-scroll.offset().y), past - 10.);

    // Back above its place: in place again.
    scroll.set_offset(gpui::point(px(0.), px(-(past - 30.))));
    ui.settle();
    let loops = ui.cx.debug_bounds("schedule-loops").unwrap();
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    assert_eq!(header.origin.y, loops.bottom());
    assert!(header.origin.y > aside.origin.y);
    assert!(!ui.drawn("schedule-jobs-header-slot"));
}

#[test]
fn under_a_short_loops_group_it_sticks_sooner() {
    // No loops: the group is its header and the hint, shorter than the
    // jobs below it.
    let data = FixtureScheduleData::demo();
    data.set_loops(vec![]);
    let mut app = app();
    let mut ui = open(&mut app, data);
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.settle();
    let aside = ui.cx.debug_bounds("schedule-aside").unwrap();
    let loops = ui.cx.debug_bounds("schedule-loops").unwrap();
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    assert_eq!(header.origin.y, loops.bottom());
    let past = f32::from(loops.size.height) + 10.;
    let scroll = ui.screen(|s| s.aside_scroll().clone());
    scroll.set_offset(gpui::point(px(0.), px(-past)));
    ui.settle();
    assert_eq!(
        f32::from(-scroll.offset().y),
        past,
        "the aside scrolls that far"
    );
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    assert_eq!(header.origin.y, aside.origin.y);
    assert!(ui.drawn("schedule-jobs-header-slot"));
}

/// Coming back to the route mounts a new page with its aside at the top,
/// as the browser's fresh page (page.tsx:328), though the screen's scroll
/// handle outlives the page it scrolled (U21p6d): "Durable jobs" is back
/// in its place. The new page's first frame, before the reads land, has a
/// short aside that clamps a stale offset by itself (to 82 px here, to 0 in
/// a taller window), so the offset is read at the mount, before any frame.
/// The host's frames of the shown page keep the reader's offset, the
/// pinned header with it.
#[test]
fn coming_back_to_the_page_opens_its_aside_at_the_top() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("schedule-loops").unwrap().origin.y;
    let screen = ui.screen.clone();
    let shown = |ui: &mut Ui, shown: bool| {
        let workspace = shown.then_some(DEMO_WORKSPACE);
        ui.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.sync(workspace, ThemeName::Dark, cx)));
        ui.settle();
    };
    let scroll = ui.screen(|s| s.aside_scroll().clone());
    let at_top = top(&mut ui);
    // 20 px past the header's place: pinned.
    let past = px(f32::from(ui.cx.debug_bounds("schedule-loops").unwrap().size.height) + 20.);

    // The shown page, scrolled: the host's frames keep the offset.
    scroll.set_offset(gpui::point(px(0.), -past));
    ui.settle();
    shown(&mut ui, true);
    shown(&mut ui, true);
    assert_eq!(top(&mut ui), at_top - past);
    assert!(ui.drawn("schedule-jobs-header-slot"));

    // Leave, then come back: a new page, the aside at the top.
    let jobs = ui.count(|c| matches!(c, Call::Jobs));
    shown(&mut ui, false);
    assert!(!ui.drawn("schedule-loops"));
    let at_mount = ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx);
            s.aside_scroll().offset().y
        })
    });
    assert_eq!(at_mount, px(0.));
    ui.settle();
    assert_eq!(ui.count(|c| matches!(c, Call::Jobs)), jobs + 1);
    assert_eq!(scroll.offset().y, px(0.));
    assert_eq!(top(&mut ui), at_top);
    assert!(!ui.drawn("schedule-jobs-header-slot"));

    // The new page's aside scrolls as before.
    scroll.set_offset(gpui::point(px(0.), -past));
    ui.settle();
    assert_eq!(top(&mut ui), at_top - past);
    assert!(ui.drawn("schedule-jobs-header-slot"));
}

/// Another workspace's `/schedule` is a new page (U21p6d1), as the TS's
/// switch loads a new document (`select`, useWorkspaces.ts:157-181), though
/// the page reads nothing per workspace (`/api/schedule` and its loops,
/// page.tsx:110, :188): the selected job and run, the run's stream and the
/// runs poll, the form with its effort list, the discard confirm and the
/// aside's offset start over, and the jobs and loops are read again. The
/// same workspace's frames keep all of it.
#[test]
fn another_workspace_s_page_starts_over() {
    const OTHER: &str = "wks_7b41e05c92aa";
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    let screen = ui.screen.clone();
    let on = |ui: &mut Ui, workspace: &'static str| {
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(Some(workspace), ThemeName::Dark, cx))
        });
        ui.settle();
    };
    let reads = |ui: &mut Ui| {
        (
            ui.count(|c| matches!(c, Call::Jobs)),
            ui.count(|c| matches!(c, Call::Loops)),
        )
    };

    // A job and its live run (streamed, the runs polled), the form with a
    // name and its effort list open, and the aside scrolled (in a short
    // window, where it overflows).
    ui.click("schedule-job-job-deps");
    ui.click("schedule-run-run-p2");
    ui.click("schedule-new");
    ui.fill(Field::Name, "half typed");
    ui.click("schedule-effort-select");
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.settle();
    let scroll = ui.screen(|s| s.aside_scroll().clone());
    let past = px(f32::from(ui.cx.debug_bounds("schedule-loops").unwrap().size.height) + 20.);
    scroll.set_offset(gpui::point(px(0.), -past));
    ui.settle();
    let read = reads(&mut ui);
    let carried = |ui: &mut Ui| {
        assert_eq!(
            ui.page(|p| p.active_id.clone()).as_deref(),
            Some("job-deps")
        );
        assert_eq!(
            ui.page(|p| p.active_run_id.clone()).as_deref(),
            Some("run-p2")
        );
        assert!(ui.screen(ScheduleScreen::streaming), "the stream");
        assert!(ui.screen(ScheduleScreen::polling_runs), "the runs poll");
        assert_eq!(
            ui.page(|p| p.form.as_ref().map(|f| f.fields.name.clone())),
            Some("half typed".into())
        );
        assert!(ui.screen(ScheduleScreen::effort_open), "the effort list");
        assert_eq!(scroll.offset().y, -past, "the aside");
    };
    carried(&mut ui);
    // The same workspace's frames: the same page, nothing read again.
    on(&mut ui, DEMO_WORKSPACE);
    on(&mut ui, DEMO_WORKSPACE);
    carried(&mut ui);
    assert_eq!(reads(&mut ui), read);

    // Another workspace's: a new page, its aside at the top before any
    // frame (one would clamp the offset by itself).
    let at_mount = ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(OTHER), ThemeName::Dark, cx);
            s.aside_scroll().offset().y
        })
    });
    assert_eq!(at_mount, px(0.));
    ui.settle();
    assert_eq!(reads(&mut ui), (read.0 + 1, read.1 + 1));
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-digest"),
        "the first job, as on a new page"
    );
    assert_eq!(ui.page(|p| p.active_run_id.clone()), None);
    assert!(!ui.screen(ScheduleScreen::streaming), "the stream");
    assert!(!ui.screen(ScheduleScreen::polling_runs), "the runs poll");
    assert!(ui.page(|p| p.form.is_none()), "the form");
    assert!(!ui.screen(ScheduleScreen::effort_open), "the effort list");
    assert_eq!(scroll.offset().y, px(0.), "the aside");
    ui.cx.simulate_resize(size(px(1400.), px(1200.)));
    ui.settle();
    assert!(!ui.drawn("schedule-form"));
    assert!(!ui.drawn("schedule-effort-select-list"));
    assert!(ui.drawn("schedule-detail"));
    assert!(!ui.drawn("schedule-transcript"));

    // The discard confirm over a dirty form: kept by a frame, gone with
    // the page.
    ui.click("schedule-new");
    ui.fill(Field::Name, "x");
    ui.click("schedule-form-cancel");
    assert!(ui.drawn("schedule-confirm"));
    on(&mut ui, OTHER);
    assert!(ui.drawn("schedule-confirm"));
    assert_eq!(ui.page(|p| p.confirm.clone()), Some(Confirm::Discard));
    on(&mut ui, DEMO_WORKSPACE);
    assert!(!ui.drawn("schedule-confirm"));
    assert_eq!(ui.page(|p| p.confirm.clone()), None);
    assert!(!ui.drawn("schedule-form"));
    assert_eq!(reads(&mut ui), (read.0 + 2, read.1 + 2));
}

#[test]
fn the_header_sticks_only_past_its_place() {
    use claudius_schedule::view::jobs_header_stuck;
    assert!(!jobs_header_stuck(120., 0.));
    assert!(!jobs_header_stuck(120., 119.5));
    assert!(!jobs_header_stuck(120., 120.));
    assert!(jobs_header_stuck(120., 120.5));
    assert!(jobs_header_stuck(0., 1.));
}

#[test]
fn only_a_live_run_s_dot_pulses() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-job-job-deps");
    // run-p2 is running, run-p1 isn't.
    assert!(ui.drawn("schedule-run-pulse-run-p2"));
    assert!(!ui.drawn("schedule-run-pulse-run-p1"));
    let dot = ui.cx.debug_bounds("schedule-run-pulse-run-p2").unwrap();
    assert_eq!((dot.size.width, dot.size.height), (px(6.), px(6.)));
    // The pulse keeps drawing through its cycle.
    ui.advance(1_000);
    assert!(ui.drawn("schedule-run-pulse-run-p2"));
    // Done: no dot.
    ui.data.set_runs(vec![json!({
        "id": "run-p2", "jobId": "job-deps", "startedAt": 0, "endedAt": 1,
        "status": "success", "attached": false
    })]);
    ui.click("schedule-runs-refresh");
    assert!(!ui.drawn("schedule-run-pulse-run-p2"));
}

#[test]
fn the_effort_select_takes_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    let effort = |ui: &mut Ui| ui.page(|p| p.form.as_ref().unwrap().fields.effort.clone());
    let open = |ui: &mut Ui| ui.screen(ScheduleScreen::effort_open);
    // The trigger shows "Default"; a press opens the list in the TS's order.
    assert!(!ui.drawn("schedule-effort-select-list"));
    ui.click("schedule-effort-select");
    assert!(open(&mut ui));
    for key in ["default", "low", "medium", "high", "xhigh", "max"] {
        assert!(ui.drawn(&format!("schedule-effort-{key}")), "{key}");
    }
    // On the Model field's line, in the 10rem column, and as Chromium
    // draws the TS's `<select>` with the field's `px-2 py-1.5 text-xs`
    // (U21p13n): 32 px against the field's 30, its 16 px line centred,
    // its text 13 px in.
    let trigger = ui.cx.debug_bounds("schedule-effort-select").unwrap();
    let model = ui.cx.debug_bounds("schedule-form-model").unwrap();
    let text = ui.cx.debug_bounds("schedule-effort-select-text").unwrap();
    assert_eq!(
        (trigger.top(), trigger.size.height, model.size.height),
        (model.top(), gpui::px(32.), gpui::px(30.))
    );
    assert_eq!(
        (
            text.left() - trigger.left(),
            text.top() - trigger.top(),
            text.size.height
        ),
        (gpui::px(13.), gpui::px(8.), gpui::px(16.))
    );
    assert_eq!(trigger.size.width, gpui::px(160.));
    // Escape closes it without picking.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!open(&mut ui));
    assert_eq!(effort(&mut ui), "");
    // Down opens it; Down Down Enter picks `medium`.
    ui.cx.simulate_keystrokes("down down down enter");
    ui.settle();
    assert_eq!(effort(&mut ui), "medium");
    assert!(!open(&mut ui));
    // Typing on the closed select picks: `x` is `xhigh`.
    ui.cx.simulate_keystrokes("x");
    ui.settle();
    assert_eq!(effort(&mut ui), "xhigh");
    // A click picks "Default" back (the blank value).
    ui.click("schedule-effort-select");
    ui.click("schedule-effort-default");
    assert_eq!(effort(&mut ui), "");
    // Enter on the closed select submits the form: nothing while Create is
    // disabled, the job once it isn't.
    ui.cx.simulate_keystrokes("down end enter");
    ui.settle();
    assert_eq!(effort(&mut ui), "max");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 0);
    ui.fill(Field::Name, "Nightly");
    ui.fill(Field::Prompt, "Run it.");
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.focus_effort(window, cx)));
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    let created = ui
        .data
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Create(j) => Some(j),
            _ => None,
        })
        .expect("a create");
    assert_eq!(created.effort.as_deref(), Some("max"));
    // An open list whose form closes goes with it: by a press outside (the
    // header's Cancel; the list covers the form's own) ...
    ui.click("schedule-new");
    ui.click("schedule-effort-select");
    assert!(open(&mut ui));
    ui.click("schedule-new");
    assert!(!open(&mut ui));
    assert!(!ui.drawn("schedule-form-cancel"));
    // ... or with no press at all (the model closed it).
    ui.click("schedule-new");
    ui.click("schedule-effort-select");
    assert!(open(&mut ui));
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(SchedulePage::toggle_new, cx)));
    ui.settle();
    assert!(!open(&mut ui));
    ui.click("schedule-new");
    assert!(!ui.drawn("schedule-effort-select-list"));
}

/// U37c (claudius-select's placement): the effort select is the form's
/// last field, so in a window that ends under the form's buttons its list
/// doesn't fit below it. As Chromium's popup does, it opens above the
/// trigger, inside the window, clear of the form's Cancel and Create,
/// rather than over them and past the window's bottom.
#[test]
fn the_effort_list_opens_above_when_it_does_not_fit_below() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    // With room below (the 1200 px window), its own height, below.
    ui.click("schedule-effort-select");
    let trigger = ui.cx.debug_bounds("schedule-effort-select").unwrap();
    let below = ui.cx.debug_bounds("schedule-effort-select-list").unwrap();
    assert!(below.top() > trigger.bottom());
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    // A window that ends 8 px under the form's buttons.
    let cancel = ui.cx.debug_bounds("schedule-form-cancel").unwrap();
    let create = ui.cx.debug_bounds("schedule-form-save").unwrap();
    let height = cancel.bottom().max(create.bottom()) + px(8.);
    assert!(
        height - trigger.bottom() < below.size.height,
        "the list must not fit below: {height:?} tall, list {:?}",
        below.size.height
    );
    ui.cx.simulate_resize(size(px(1400.), height));
    ui.settle();
    assert_eq!(
        ui.cx.debug_bounds("schedule-effort-select").unwrap(),
        trigger,
        "the form didn't move"
    );
    ui.click("schedule-effort-select");
    let list = ui.cx.debug_bounds("schedule-effort-select-list").unwrap();
    assert!(
        list.bottom() <= trigger.top(),
        "above the trigger: {list:?} / {trigger:?}"
    );
    assert_eq!(list.size.height, below.size.height, "all six levels");
    assert!(list.top() >= px(0.) && list.bottom() <= height);
    assert!(!list.intersects(&cancel), "Cancel stays clear");
    assert!(!list.intersects(&create), "Create stays clear");
    for key in ["default", "low", "medium", "high", "xhigh", "max"] {
        let option = ui
            .cx
            .debug_bounds(Box::leak(format!("schedule-effort-{key}").into_boxed_str()))
            .unwrap();
        assert!(
            option.top() >= list.top() && option.bottom() <= list.bottom(),
            "{key}"
        );
    }
    ui.click("schedule-effort-high");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().fields.effort.clone()),
        "high"
    );
    assert!(!ui.screen(ScheduleScreen::effort_open));
}

/// `cc-parity-2.1.221-schedule-run-attached`: the spec's three runs. Each
/// live run has its chip (attached / unattended), the finished one has
/// none; a press on the unattended chip opens the run's pane, whose stats
/// are Started and Status with nothing about its kind.
#[test]
fn live_runs_show_their_kind_chip_and_the_pane_does_not_repeat_it() {
    let mut app = app();
    let data = FixtureScheduleData::demo();
    data.set_runs(vec![
        json!({"id": "e2e-run-attached", "jobId": "job-digest",
               "startedAt": DEMO_NOW - 4_000.0, "status": "running", "attached": true}),
        json!({"id": "e2e-run-unattended", "jobId": "job-digest",
               "startedAt": DEMO_NOW - 20_000.0, "status": "running", "attached": false}),
        json!({"id": "e2e-run-done", "jobId": "job-digest",
               "startedAt": DEMO_NOW - 3_600_000.0, "endedAt": DEMO_NOW - 3_590_000.0,
               "status": "success", "costUsd": 0.0123, "inputTokens": 4200,
               "outputTokens": 900}),
    ]);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("schedule-detail-name"));
    // The chips, and what each draws (text + hover tooltip).
    assert!(ui.drawn("run-live-kind-e2e-run-attached"));
    assert!(ui.drawn("run-live-kind-e2e-run-unattended"));
    assert!(!ui.drawn("run-live-kind-e2e-run-done"));
    assert_eq!(ui.drawn_text("run-live-kind-e2e-run-attached"), "ATTACHED");
    assert_eq!(
        ui.drawn_text("run-live-kind-e2e-run-unattended"),
        "UNATTENDED"
    );
    let attached_tip = "Attached \u{2014} a tab has this run's live stream open";
    let attached_tip_sel = format!("tooltip: {attached_tip}");
    assert!(!ui.drawn(&attached_tip_sel));
    ui.hover("run-live-kind-e2e-run-attached");
    assert!(ui.drawn(&attached_tip_sel));
    assert_eq!(ui.drawn_text(&attached_tip_sel), attached_tip);

    let unattended_tip = "Unattended \u{2014} running with no live viewer";
    let unattended_tip_sel = format!("tooltip: {unattended_tip}");
    ui.hover("run-live-kind-e2e-run-unattended");
    assert!(ui.drawn(&unattended_tip_sel));
    assert_eq!(ui.drawn_text(&unattended_tip_sel), unattended_tip);
    // Each chip sits in its own run's row, after the status chip.
    for id in ["e2e-run-attached", "e2e-run-unattended"] {
        let row = ui
            .cx
            .debug_bounds(Box::leak(format!("schedule-run-{id}").into_boxed_str()))
            .unwrap();
        let status = ui
            .cx
            .debug_bounds(Box::leak(
                format!("schedule-run-status-{id}").into_boxed_str(),
            ))
            .unwrap();
        let chip = ui
            .cx
            .debug_bounds(Box::leak(format!("run-live-kind-{id}").into_boxed_str()))
            .unwrap();
        assert!(
            chip.top() >= row.top() && chip.bottom() <= row.bottom(),
            "{id}"
        );
        assert!(chip.left() >= status.right(), "{id}");
    }
    // Nothing is open yet.
    assert!(ui.drawn("schedule-pick-run"));
    assert!(!ui.drawn("schedule-transcript"));
    // A press on the unattended chip opens that run's pane.
    ui.click("run-live-kind-e2e-run-unattended");
    assert_eq!(
        ui.page(|p| p.active_run_id.clone()).as_deref(),
        Some("e2e-run-unattended")
    );
    assert!(!ui.drawn("schedule-pick-run"));
    assert!(ui.drawn("schedule-transcript"));
    assert!(ui.drawn("schedule-stat-started"));
    assert!(ui.drawn("schedule-stat-status"));
    assert_eq!(
        ui.drawn_texts("schedule-stat-started"),
        [
            "STARTED".to_owned(),
            claudius_schedule::types::locale_string(&chrono::Local, DEMO_NOW - 20_000.0),
        ]
    );
    assert_eq!(ui.drawn_texts("schedule-stat-status"), ["STATUS", "Live"]);
    assert_eq!(ui.drawn_text("schedule-stat-status-value"), "Live");
    // The pane draws Started and Status and no other: no kind, and none of
    // a finished run's.
    for sel in ["kind", "attached", "ended", "cost", "in", "out"] {
        assert!(!ui.drawn(&format!("schedule-stat-{sel}")), "{sel}");
    }
    // The chips stay in the list while the pane is open.
    assert!(ui.drawn("run-live-kind-e2e-run-attached"));
    assert!(ui.drawn("run-live-kind-e2e-run-unattended"));
    // The finished run's pane has all six stats, checked as drawn.
    ui.click("schedule-run-e2e-run-done");
    assert_eq!(
        ui.drawn_text("schedule-stat-started-value"),
        claudius_schedule::types::locale_string(&chrono::Local, DEMO_NOW - 3_600_000.0)
    );
    assert_eq!(
        ui.drawn_text("schedule-stat-ended-value"),
        claudius_schedule::types::locale_string(&chrono::Local, DEMO_NOW - 3_590_000.0)
    );
    assert_eq!(ui.drawn_text("schedule-stat-status-value"), "success");
    assert_eq!(ui.drawn_text("schedule-stat-cost-value"), "$0.012");
    assert_eq!(ui.drawn_text("schedule-stat-in-value"), "4,200");
    assert_eq!(ui.drawn_text("schedule-stat-out-value"), "900");
    assert!(!ui.drawn("schedule-stat-kind"));
}

/// `cc-parity-2.1.312-schedule-effort`, both tests: a job saved with an
/// effort shows the Effort stat beside its model; one left on Default
/// sends no effort and has no stat.
#[test]
fn a_saved_jobs_effort_stat_follows_the_select() {
    let created = |ui: &Ui| {
        ui.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Create(j) => Some(j),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Test 1: model + effort `high`.
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    ui.click("schedule-new");
    assert!(ui.drawn("schedule-effort-select"));
    // The select starts on Default (the blank value).
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().fields.effort.clone()),
        ""
    );
    ui.fill(Field::Name, "Nightly dependency audit");
    ui.fill(
        Field::Prompt,
        "Check for outdated dependencies and open a summary.",
    );
    ui.fill(Field::Model, "claude-opus-5-5");
    ui.click("schedule-effort-select");
    ui.click("schedule-effort-high");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().fields.effort.clone()),
        "high"
    );
    ui.click("schedule-form-save");
    let posted = created(&ui);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(posted[0].effort.as_deref(), Some("high"));
    // The job page lists the effort next to the model, checked as drawn.
    assert!(ui.drawn("schedule-detail"));
    assert!(ui.drawn("schedule-stat-model"));
    assert!(ui.drawn("schedule-stat-effort"));
    assert!(ui.drawn("schedule-stat-effort-value"));
    assert_eq!(
        ui.drawn_text("schedule-stat-model-value"),
        "claude-opus-5-5"
    );
    assert_eq!(ui.drawn_texts("schedule-stat-effort"), ["EFFORT", "high"]);
    assert_eq!(ui.drawn_text("schedule-stat-effort-value"), "high");
    let model = ui.cx.debug_bounds("schedule-stat-model").unwrap();
    let effort = ui.cx.debug_bounds("schedule-stat-effort").unwrap();
    assert!(effort.left() >= model.right() || effort.top() >= model.bottom());

    // Test 2: Effort left on Default.
    let mut app = self::app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    ui.click("schedule-new");
    ui.fill(Field::Name, "Plain job");
    ui.fill(Field::Prompt, "Say hi.");
    ui.click("schedule-form-save");
    let posted = created(&ui);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].effort, None);
    assert_eq!(posted[0].model, None);
    assert!(ui.drawn("schedule-detail"));
    assert!(ui.drawn("schedule-stat-cron"));
    assert!(!ui.drawn("schedule-stat-effort"));
    assert!(!ui.drawn("schedule-stat-effort-value"));
    assert!(!ui.drawn("schedule-stat-model"));
    assert_eq!(
        ui.page(|p| p.active().map(|j| j.effort.clone())),
        Some(None)
    );
}

// ---- resize-y (U14c4) ---------------------------------------------------------

impl Ui {
    fn height(&mut self, selector: &'static str) -> f32 {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        f32::from(b.size.height)
    }

    /// A left-button drag from the centre of `selector` by `dy`, in steps.
    fn drag_by(&mut self, selector: &'static str, dy: f32) {
        let from = self.cx.debug_bounds(selector).unwrap().center();
        self.cx
            .simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        for step in 1..=4 {
            let at = from + gpui::point(px(0.), px(dy * step as f32 / 4.));
            self.cx
                .simulate_mouse_move(at, Some(gpui::MouseButton::Left), Modifiers::none());
            self.settle();
        }
        let to = from + gpui::point(px(0.), px(dy));
        self.cx
            .simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
        self.settle();
    }
}

#[test]
fn the_prompt_box_s_corner_drags_its_height() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    // page.tsx's `<textarea rows={5}>`, `text-xs` (16 px lines), `py-1.5`
    // and a 1 px border: 94 px until a drag, its lines 16 px.
    assert_eq!(ui.height("schedule-form-prompt"), 94.);
    let screen = ui.screen.clone();
    assert_eq!(
        ui.cx.read(|cx| screen.read(cx).prompt_line_height(cx)),
        Some(16.)
    );
    // The corner is the browser's 15 px resizer, in the box's bottom right
    // (inside its 1 px border).
    let area = ui.cx.debug_bounds("schedule-form-prompt").unwrap();
    let corner = ui.cx.debug_bounds("schedule-form-prompt-resize").unwrap();
    assert_eq!(f32::from(corner.size.height), 15.);
    assert_eq!(f32::from(corner.size.width), 15.);
    assert_eq!(
        corner.bottom_right(),
        area.bottom_right() - gpui::point(px(1.), px(1.))
    );

    ui.drag_by("schedule-form-prompt-resize", 40.);
    assert_eq!(ui.height("schedule-form-prompt"), 134.);
    // The next drag starts from the dragged height; the floor is 15 px.
    ui.drag_by("schedule-form-prompt-resize", -500.);
    assert_eq!(ui.height("schedule-form-prompt"), 15.);
    ui.drag_by("schedule-form-prompt-resize", 20.);
    assert_eq!(ui.height("schedule-form-prompt"), 35.);
    // The drags typed nothing, so the form isn't dirty.
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().fields.prompt.clone()),
        ""
    );
    assert!(!ui.page(|p| p.form.as_ref().unwrap().dirty()));

    // A new form is a new `<textarea>`: back at 5 rows.
    ui.click("schedule-form-cancel");
    assert!(!ui.drawn("schedule-form"));
    ui.click("schedule-new");
    assert_eq!(ui.height("schedule-form-prompt"), 94.);
    ui.drag_by("schedule-form-prompt-resize", 10.);
    assert_eq!(ui.height("schedule-form-prompt"), 104.);
}

/// U36c2a: a loop's prompt is `line-clamp-2 text-[10px]` (page.tsx:1002).
/// At the aside's width (`w-72` less its `border-r` and the row's `px-3`:
/// 263 px) a long prompt draws headless Chromium's two lines, the second
/// keeping its own words and cutting the last one for the "…" ("…with a
/// shor…"; `claudius-gpui-theme/tests/fixtures/clamp_golden.json`, case
/// `schedule_loop_prompt_at_the_aside_width`). GPUI's own clamp filled the
/// second line with the third's words.
#[test]
fn a_long_loop_prompt_draws_chromium_s_two_lines() {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../claudius-gpui-theme/tests/fixtures/clamp_golden.json"
    ))
    .unwrap();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "schedule_loop_prompt_at_the_aside_width")
        .expect("the Schedule case");
    let prompt = case["text"].as_str().unwrap();
    let line = |i: usize| {
        let l = &case["lines"][i];
        &prompt[l["start"].as_u64().unwrap() as usize..l["end"].as_u64().unwrap() as usize]
    };
    let chromium = format!("{}\n{}", line(0), case["drawn_last_line"].as_str().unwrap());
    let data = FixtureScheduleData::demo();
    data.set_loops(vec![json!({
        "kind": "wakeup", "id": "toolu_9", "toolUseId": "toolu_9", "cron": null,
        "humanSchedule": null, "delaySeconds": 600,
        // `trim().split("\n")[0]`: the second line never shows.
        "prompt": format!("  {prompt}\nThen stop."), "recurring": false, "durable": false,
        "startedAt": DEMO_NOW - 60_000.0, "cancelled": false,
        "sessionId": "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11", "sessionTitle": "Release watch"
    })]);
    let mut app = app();
    let mut ui = open(&mut app, data);
    let key = "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_9";
    let sel: &'static str = Box::leak(format!("schedule-loop-prompt-{key}").into_boxed_str());
    let box_ = ui.cx.debug_bounds(sel).expect("the prompt is drawn");
    assert_eq!(box_.size.width, px(case["width"].as_f64().unwrap() as f32));
    assert_eq!(ui.screen(|s| s.drawn_prompt(key)), Some(chromium));
    // Two lines tall, as the browser's clamped box: twice a short
    // prompt's one line.
    let one_line = {
        let data = FixtureScheduleData::demo();
        data.set_loops(vec![json!({
            "kind": "wakeup", "id": "toolu_9", "toolUseId": "toolu_9", "cron": null,
            "humanSchedule": null, "delaySeconds": 600, "prompt": "Poll the queue",
            "recurring": false, "durable": false, "startedAt": DEMO_NOW - 60_000.0,
            "cancelled": false, "sessionId": "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11",
            "sessionTitle": "Release watch"
        })]);
        let mut app = self::app();
        let mut ui = open(&mut app, data);
        assert_eq!(
            ui.screen(|s| s.drawn_prompt(key)).as_deref(),
            Some("Poll the queue")
        );
        ui.cx.debug_bounds(sel).unwrap().size.height
    };
    assert_eq!(box_.size.height, one_line * 2.);
}

#[test]
fn clicking_a_session_loop_card_opens_its_session_and_cancel_stays_in_place() {
    let data = FixtureScheduleData::demo();
    let mut app = app();
    let mut ui = open(&mut app, data);
    let key = "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2";
    // Clicking the cancel button cancels in place and does NOT navigate.
    ui.click(&format!("schedule-loop-cancel-{key}"));
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        Vec::<ScheduleEvent>::new()
    );
    // Clicking the loop card opens its owning session.
    ui.click(&format!("schedule-loop-{key}"));
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        vec![ScheduleEvent::Navigate(
            "/?session=5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40".into()
        )]
    );
}

#[test]
fn intercept_back_confirms_before_dropping_an_unsaved_job() {
    let data = FixtureScheduleData::demo();
    let mut app = app();
    let mut ui = open(&mut app, data);
    let intercept = |ui: &mut Ui| {
        let screen = ui.screen.clone();
        let held = ui
            .cx
            .update(|_, cx| screen.update(cx, |s, cx| s.intercept_back(cx)));
        ui.settle();
        held
    };
    // Clean page: not intercepted.
    assert!(!intercept(&mut ui));
    ui.click("schedule-new");
    // Unedited form: not intercepted.
    assert!(!intercept(&mut ui));
    // Dirty form: intercepted, shows discard confirm dialog.
    ui.fill(Field::Name, "Unsaved job");
    assert!(intercept(&mut ui));
    assert!(ui.drawn("schedule-confirm"));
    // Cancel keeps the form open and does not emit GoBack.
    ui.click("schedule-confirm-cancel");
    assert!(ui.page(|p| p.creating));
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        Vec::<ScheduleEvent>::new()
    );
    // Trigger Back again and confirm -> closes form and emits GoBack.
    assert!(intercept(&mut ui));
    ui.click("schedule-confirm-ok");
    assert!(!ui.page(|p| p.creating));
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        vec![ScheduleEvent::GoBack]
    );
}

#[test]
fn needs_input_run_draws_label_and_status_stat() {
    let data = FixtureScheduleData::demo();
    data.set_runs(vec![json!({
        "id": "r-needs-input",
        "jobId": "job-digest",
        "startedAt": DEMO_NOW - 10_000.0,
        "endedAt": DEMO_NOW - 5_000.0,
        "status": "needs_input",
        "note": "ended_with_question",
        "transcript": []
    })]);
    let mut app = app();
    let mut ui = open(&mut app, data);
    assert_eq!(
        ui.drawn_text("schedule-run-status-r-needs-input"),
        "NEEDS INPUT"
    );
    ui.click("schedule-run-r-needs-input");
    assert_eq!(ui.drawn_text("schedule-stat-status-value"), "Needs input");
}

// ---- over-range cron steps (CC 2.1.334) ---------------------------------------
// `tests/e2e/cc-parity-2.1.334-cron-step.spec.ts`: `*/90` only matches minute
// 0, so it runs hourly; both places the page describes a cron say so.

#[test]
fn a_90_minute_job_is_listed_as_running_every_hour_not_every_90_minutes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    ui.click("schedule-new");
    ui.fill(Field::Cron, "*/90 * * * *");
    ui.fill(Field::Name, "Deploy queue sweep");
    ui.fill(
        Field::Prompt,
        "Check the deploy queue and summarize anything stuck.",
    );
    ui.click("schedule-form-save");
    assert!(ui.drawn("schedule-detail"));
    let schedule = ui.drawn_text("schedule-stat-schedule");
    assert!(schedule.contains("Every hour"), "{schedule:?}");
    assert!(!schedule.contains("90 minutes"), "{schedule:?}");
    assert_eq!(ui.drawn_text("schedule-stat-schedule-value"), "Every hour");
    // The raw expression is still shown beside it.
    assert_eq!(ui.drawn_text("schedule-stat-cron-value"), "*/90 * * * *");
}

#[test]
fn a_90_minute_job_picked_from_the_list_reads_every_hour() {
    // The spec's first test opens the listed job rather than a fresh save.
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    ui.fill(Field::Cron, "*/90 * * * *");
    ui.fill(Field::Name, "Deploy queue sweep");
    ui.fill(Field::Prompt, "Check the deploy queue.");
    ui.click("schedule-form-save");
    ui.click("schedule-job-job-digest");
    assert_eq!(
        ui.drawn_text("schedule-stat-schedule-value"),
        "At 09:00 AM, Monday through Friday"
    );
    ui.click("schedule-job-job-new-1");
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-new-1")
    );
    let schedule = ui.drawn_text("schedule-stat-schedule");
    assert!(schedule.contains("Every hour"), "{schedule:?}");
    assert!(!schedule.contains("90 minutes"), "{schedule:?}");
    assert_eq!(ui.drawn_text("schedule-stat-cron-value"), "*/90 * * * *");
}

#[test]
fn the_cron_editor_describes_a_90_minute_step_as_every_hour() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    ui.click("schedule-new");
    ui.fill(Field::Cron, "*/90 * * * *");
    assert_eq!(ui.drawn_text("schedule-cron-description"), "Every hour");
    let form = ui.drawn_text("schedule-form");
    assert!(!form.contains("90 minutes"), "{form:?}");
    // Over-range hour steps collapse the same way: `*/30` in the hour field
    // only hits hour 0.
    ui.fill(Field::Cron, "0 */30 * * *");
    assert_eq!(ui.drawn_text("schedule-cron-description"), "At 12:00 AM");
    let form = ui.drawn_text("schedule-form");
    assert!(!form.contains("30 hours"), "{form:?}");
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

/// U21p13n: the form's fields are the TS's boxes (page.tsx:501-537,
/// CronEditor.tsx:19-27): the name `px-2 py-1.5 text-sm` and the cron `px-2
/// py-1.5 font-mono text-sm`, 34 px on a 20 px line; the working directory
/// and the model `px-2 py-1.5 font-mono text-xs`, 30 px on a 16 px line;
/// the text 9 px in, 7 px down. Not a frame around gpui-component's own
/// bordered 32 px input.
#[test]
fn the_form_s_fields_are_the_ts_s_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-new");
    ui.assert_text_box("schedule-form-name", 34., 9., 7., 20.);
    ui.assert_text_box("schedule-form-cron", 34., 9., 7., 20.);
    ui.assert_text_box("schedule-form-cwd", 30., 9., 7., 16.);
    ui.assert_text_box("schedule-form-model", 30., 9., 7., 16.);
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureScheduleData::demo();
    data.fail_jobs(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(
        &mut ui.cx,
        "schedule-error",
        &["schedule-refresh", "schedule-new"],
    );
}

/// GF618: an event is one line that scrolls sideways, and the box takes at
/// most 60% of the window's height.
#[test]
fn a_runs_events_scroll_both_ways() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureScheduleData::demo());
    ui.click("schedule-job-job-deps");
    ui.click("schedule-run-run-p2");
    for _ in 0..100 {
        let text = "word ".repeat(300);
        ui.data
            .push(&format!(r#"{{"type":"text","text":"{text}"}}"#));
    }
    ui.settle();
    let frame = ui.cx.debug_bounds("schedule-transcript-pre").unwrap();
    let lines = ui.cx.debug_bounds("schedule-transcript-lines").unwrap();
    assert_eq!(frame.size.height, px(720.));
    assert_eq!(lines.size.height, px(100. * 16. + 16.), "a line each");
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: frame.origin + gpui::point(px(50.), px(50.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-1_000_000.), px(0.))),
        ..Default::default()
    });
    ui.settle();
    let end = ui.cx.debug_bounds("schedule-transcript-lines").unwrap();
    assert!((end.right() - frame.right()).abs() < px(2.), "{end:?}");
}
