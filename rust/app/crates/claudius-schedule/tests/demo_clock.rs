//! The page's clock over the fixture and over the transport (U36d). The
//! demo's loops and jobs sit around `DEMO_NOW`; read against the wall
//! clock, its two wake-ups went stale 17 minutes after it, so the shell's
//! shots changed by the hour and the header's "3 · 3 live" (which counts
//! stale loops too, as the TS does) stood over one or two rows. Over the
//! fixture the page now reads the fixture's own "now", with no
//! `set_clock`; any other data keeps the wall clock. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_schedule::ScheduleData;
use claudius_schedule::data::{Created, NewJob};
use claudius_schedule::fixture::{DEMO_NOW, DEMO_WORKSPACE, FixtureScheduleData};
use claudius_schedule::types::{self, Job, LoopItem, Run};
use claudius_schedule::view::ScheduleScreen;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use gpui::{
    AppContext as _, Entity, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px,
    size,
};
use gpui_apple::AppleTextSystem;
use serde_json::Value;

/// The demo's three loops: a cron loop and two wake-ups of one session.
const LOOPS: [&str; 3] = [
    "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2",
    "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_2",
    "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_3",
];

/// The fixture's answers with the trait's default clock: data that
/// isn't a fixture, as the transport is.
struct WallClock(FixtureScheduleData);

impl ScheduleData for WallClock {
    fn jobs(&self) -> BoxFuture<'static, Result<Vec<Job>, String>> {
        self.0.jobs()
    }
    fn runs(&self, job_id: &str) -> BoxFuture<'static, Option<Vec<Run>>> {
        self.0.runs(job_id)
    }
    fn loops(&self) -> BoxFuture<'static, Result<Vec<LoopItem>, String>> {
        self.0.loops()
    }
    fn cancel_loop(&self, session_id: &str, loop_id: &str) -> BoxFuture<'static, bool> {
        self.0.cancel_loop(session_id, loop_id)
    }
    fn create(&self, job: &NewJob) -> BoxFuture<'static, Created> {
        self.0.create(job)
    }
    fn patch(&self, id: &str, patch: &Value) -> BoxFuture<'static, bool> {
        self.0.patch(id, patch)
    }
    fn delete(&self, id: &str) -> BoxFuture<'static, bool> {
        self.0.delete(id)
    }
    fn run_now(&self, id: &str) -> BoxFuture<'static, bool> {
        self.0.run_now(id)
    }
    fn stream(&self, job_id: &str, run_id: &str) -> BoxStream<'static, String> {
        self.0.stream(job_id, run_id)
    }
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

/// The screen over `data`, shown, with the clock it picks itself.
fn open(
    app: &mut TestAppContext,
    data: Arc<dyn ScheduleData>,
) -> (VisualTestContext, Entity<ScheduleScreen>) {
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| ScheduleScreen::new(data, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1400.), px(1200.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        })
    });
    settle(&mut cx);
    (cx, screen)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(s).is_some()
}

/// What the shot shows of the clock: the page's two "now"s, the header's
/// count, the loops group's count and the loop rows drawn.
#[derive(Debug, PartialEq)]
struct Seen {
    due_now: f64,
    loops_now: f64,
    header: String,
    group: usize,
    rows: Vec<&'static str>,
}

fn seen(cx: &mut VisualTestContext, screen: &Entity<ScheduleScreen>) -> Seen {
    let (due_now, loops_now, header, group) = cx.read(|cx| {
        let p = screen.read(cx).page().expect("a mounted page");
        (
            p.due_now,
            p.loops_now,
            types::header_count(p.jobs.len(), &p.loops),
            p.live_loop_count(),
        )
    });
    let rows = LOOPS
        .into_iter()
        .filter(|k| drawn(cx, &format!("schedule-loop-{k}")))
        .collect();
    Seen {
        due_now,
        loops_now,
        header,
        group,
        rows,
    }
}

#[test]
fn the_fixture_answers_its_own_now_and_other_data_none() {
    assert_eq!(FixtureScheduleData::demo().fixed_now(), Some(DEMO_NOW));
    assert_eq!(FixtureScheduleData::empty().fixed_now(), Some(DEMO_NOW));
    assert_eq!(WallClock(FixtureScheduleData::demo()).fixed_now(), None);
}

/// The shell gives the screen the fixture as is (no `set_clock`): it mounts
/// at `DEMO_NOW`, every loop listed under a header that agrees, and twenty
/// minutes of its 1 s, 5 s and 30 s clocks later, or mounted again, it
/// shows the same.
#[test]
fn over_the_fixture_the_page_reads_the_same_at_any_hour() {
    let mut app = app();
    let data: Arc<dyn ScheduleData> = Arc::new(FixtureScheduleData::demo());
    let (mut cx, screen) = open(&mut app, data);
    let at_mount = seen(&mut cx, &screen);
    assert_eq!(
        at_mount,
        Seen {
            due_now: DEMO_NOW,
            loops_now: DEMO_NOW,
            header: "(3 \u{b7} 3 live)".into(),
            group: 3,
            rows: LOOPS.to_vec(),
        }
    );

    // Twenty minutes on: both wake-ups would be stale on any clock that
    // moved (the later one fires 17 minutes after DEMO_NOW, a minute's
    // grace).
    cx.executor().advance_clock(Duration::from_secs(20 * 60));
    settle(&mut cx);
    cx.executor().advance_clock(Duration::from_secs(31));
    settle(&mut cx);
    assert_eq!(seen(&mut cx, &screen), at_mount);

    // Left and opened again: a new mount, the same "now".
    cx.update(|_, cx| screen.update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx)));
    settle(&mut cx);
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        })
    });
    settle(&mut cx);
    assert_eq!(seen(&mut cx, &screen), at_mount);
}

/// Data with no "now" of its own (the transport) keeps the wall clock.
#[test]
fn other_data_keeps_the_wall_clock() {
    let before = claudius_core::now_ms() as f64;
    let mut app = app();
    let data: Arc<dyn ScheduleData> = Arc::new(WallClock(FixtureScheduleData::demo()));
    let (mut cx, screen) = open(&mut app, data);
    let after = claudius_core::now_ms() as f64;
    let s = seen(&mut cx, &screen);
    assert!(
        (before..=after).contains(&s.loops_now) && (before..=after).contains(&s.due_now),
        "{before} <= {} / {} <= {after}",
        s.loops_now,
        s.due_now
    );
}

/// A pinned clock still wins over the fixture's (the view tests and the
/// page's own shots pin one).
#[test]
fn set_clock_still_pins_the_page() {
    let app = app();
    let data: Arc<dyn ScheduleData> = Arc::new(FixtureScheduleData::demo());
    let later = DEMO_NOW + 60.0 * 60_000.0;
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut s = ScheduleScreen::new(data, cx);
                    s.set_clock(Arc::new(move || later));
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1400.), px(1200.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        })
    });
    settle(&mut cx);
    let s = seen(&mut cx, &screen);
    // An hour on, both wake-ups are stale: the row is the cron loop's
    // alone, under the TS's count of every loop not cancelled.
    assert_eq!(
        s,
        Seen {
            due_now: later,
            loops_now: later,
            header: "(3 \u{b7} 3 live)".into(),
            group: 1,
            rows: vec![LOOPS[0]],
        }
    );
}
