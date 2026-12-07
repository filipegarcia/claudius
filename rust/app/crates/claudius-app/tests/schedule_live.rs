//! The Schedule page (U14c) in the shell, over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off): the
//! world's engine runs no scheduler, so this test turns the process-wide
//! one on itself, as `CLAUDIUS_APP_SCHEDULER=1` does, rooted in the temp
//! HOME (`<HOME>/.claude/claudius/schedule`) and running the fake CLI.
//! A fresh HOME lists no jobs; the form creates one (written to
//! `jobs.json` with its effort and cwd); a bad cron is the route's 400 in
//! the header; Disable patches it on disk; Run now runs the fake CLI
//! (a `success` run, its transcript shown); Delete and its confirm remove
//! the job and its run file. macOS (the CoreText text system). One test:
//! one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_core::scheduler::{self, RunnerOptions};
use claudius_gpui_theme::ThemeName;
use claudius_schedule::page::SchedulePage;
use claudius_schedule::types::RunStatus;
use claudius_schedule::view::Field;
use claudius_schedule::{ScheduleData, TransportScheduleData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::Value;
use world::world;

const LIMIT: Duration = Duration::from_secs(60);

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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles (and lets the page's clocks run) until `f` answers over the
/// shell's Schedule page (the engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&SchedulePage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).schedule_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
        // The runs poll (2 s) and the run-now refresh (1.5 s) are timers.
        cx.executor().advance_clock(Duration::from_millis(500));
    }
}

fn fill(cx: &mut VisualTestContext, shell: &Entity<Shell>, field: Field, text: &str) {
    let screen = cx
        .read(|cx| shell.read(cx).schedule_screen())
        .expect("the screen");
    let text = text.to_owned();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill(field, &text, window, cx)));
    settle(cx);
}

/// `jobs.json` under the temp HOME, as stored.
fn stored_jobs(root: &std::path::Path) -> Vec<Value> {
    let text = std::fs::read_to_string(root.join("jobs.json")).unwrap_or_default();
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("jobs").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

#[test]
fn the_schedule_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Sched"]);
    let ws = w.workspaces[0].clone();
    let home = w.root.path().join("home");
    let sched_root: PathBuf = home.join(".claude").join("claudius").join("schedule");

    // The scheduler, as `Engine::start` runs it with
    // `CLAUDIUS_APP_SCHEDULER=1`, made after the HOME override so its
    // store is the temp one.
    scheduler::set_enabled(true);
    let sched = scheduler::scheduler();
    assert_eq!(sched.store().root(), sched_root.as_path());
    let mut env = std::collections::HashMap::new();
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    sched.set_runner(RunnerOptions {
        claude_bin: Some(test_bins::fake_claude()),
        env: Some(env),
    });
    {
        let _rt = w.backend.handle().enter();
        sched.boot().unwrap();
    }

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1000.)));
    // As main.rs does: the live Schedule data over the engine's transport.
    let schedule: Arc<dyn ScheduleData> = Arc::new(TransportScheduleData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_schedule_data(schedule, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Schedule), cx)
    });

    // ── a fresh HOME: no jobs, no loops
    wait(cx, &shell, "the first list", |cx, p| {
        let p = p?;
        (!p.loading && cx.debug_bounds("schedule-jobs-empty").is_some()).then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.error, None);
    assert!(p.jobs.is_empty());
    assert!(cx.debug_bounds("schedule-loops-empty").is_some());
    assert!(stored_jobs(&sched_root).is_empty());

    // ── a bad cron: the route's 400 in the header, the form kept
    click(cx, "schedule-create-first");
    assert!(cx.debug_bounds("schedule-form").is_some());
    fill(cx, &shell, Field::Name, "Bad cron");
    fill(cx, &shell, Field::Prompt, "hello");
    fill(cx, &shell, Field::Cron, "0 0 1 1 * *");
    // The editor already flags it (6 fields) ...
    assert!(cx.debug_bounds("schedule-cron-error").is_some());
    click(cx, "schedule-form-save");
    // ... and the route refuses it the same way.
    let err = wait(cx, &shell, "the 400", |_, p| p?.error.clone());
    assert_eq!(err, "expected 5 fields, got 6");
    assert!(cx.debug_bounds("schedule-form").is_some());
    assert!(stored_jobs(&sched_root).is_empty());

    // ── create: a yearly cron (it won't fire during the test), effort low,
    //    the workspace's folder
    fill(cx, &shell, Field::Cron, "0 0 1 1 *");
    fill(cx, &shell, Field::Name, "  Yearly report  ");
    fill(cx, &shell, Field::Cwd, &ws.root_path);
    click(cx, "schedule-effort-select");
    click(cx, "schedule-effort-low");
    click(cx, "schedule-form-save");
    let job = wait(cx, &shell, "the new job", |_, p| {
        let p = p?;
        (!p.creating && !p.loading)
            .then(|| p.active().cloned())
            .flatten()
    });
    assert_eq!(job.name, "Yearly report");
    assert_eq!(job.cron, "0 0 1 1 *");
    assert_eq!(job.effort.as_deref(), Some("low"));
    assert!(job.enabled);
    assert!(job.next_run_at.is_some(), "armed: nextRunAt written");
    let on_disk = stored_jobs(&sched_root);
    assert_eq!(on_disk.len(), 1);
    assert_eq!(on_disk[0]["id"], Value::String(job.id.clone()));
    assert_eq!(on_disk[0]["name"], "Yearly report");
    assert_eq!(on_disk[0]["prompt"], "hello");
    assert_eq!(on_disk[0]["effort"], "low");
    assert_eq!(on_disk[0]["cwd"], Value::String(ws.root_path.clone()));
    assert_eq!(on_disk[0]["enabled"], true);
    assert!(on_disk[0].get("model").is_none());
    assert!(
        cx.debug_bounds(sel(&format!("schedule-job-{}", job.id)))
            .is_some()
    );
    assert!(cx.debug_bounds("schedule-stat-effort").is_some());
    assert!(cx.debug_bounds("schedule-runs-empty").is_some());

    // ── Disable: patched on disk, the badge and the button flip
    click(cx, "schedule-toggle");
    wait(cx, &shell, "the disable", |_, p| {
        p?.active().filter(|j| !j.enabled).map(|_| ())
    });
    assert_eq!(stored_jobs(&sched_root)[0]["enabled"], false);

    // ── Run now: the fake CLI answers, the run ends `success`
    click(cx, "schedule-run-now");
    let run = wait(cx, &shell, "the finished run", |_, p| {
        p?.runs
            .iter()
            .find(|r| r.status != RunStatus::Running)
            .cloned()
    });
    assert_eq!(run.status, RunStatus::Success, "{run:?}");
    assert!(!run.transcript.is_empty());
    click(cx, sel(&format!("schedule-run-{}", run.id)));
    assert!(cx.debug_bounds("schedule-transcript-pre").is_some());
    let runs_file = sched_root.join("jobs").join(&job.id).join("runs.jsonl");
    assert!(runs_file.exists(), "{}", runs_file.display());

    // ── Delete, confirmed: the job and its runs are gone
    click(cx, "schedule-delete");
    assert!(cx.debug_bounds("schedule-confirm").is_some());
    click(cx, "schedule-confirm-ok");
    wait(cx, &shell, "the delete", |cx, p| {
        let p = p?;
        (!p.loading && p.jobs.is_empty() && cx.debug_bounds("schedule-jobs-empty").is_some())
            .then_some(())
    });
    assert!(stored_jobs(&sched_root).is_empty());
    assert!(!runs_file.exists());

    w.backend.handle().block_on(sched.shutdown());
    w.shutdown();
}
