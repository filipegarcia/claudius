//! The [`Updater`] entity over the fake ([`FixtureOps`]): the hook's mount
//! check (once), the arming gate in each handler, the first check's
//! post-launch block, the update parked by `available` and staged by a
//! download, `apply` with and without a staged bundle (the swap and the
//! quit through GPUI, or the Releases page), the App Management link, and
//! each card action's handler (updater.ts L629-756,
//! useElectronUpdater.ts L45-68). No network, disk, process or real quit:
//! the fake answers, and the test platform's `quit` is a no-op (gpui-pre
//! `platform/test/platform.rs` `fn quit(&self) {}`).

use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use claudius_self_update::{ApplyFailure, QUIT_DELAY, RELEASES_URL, UpdaterStatus};
use claudius_updater::fixture::{
    self, Call, DEMO_LABEL, FixtureOps, available, manual_download, stage_steps, staged,
};
use claudius_updater::updater::PERIODIC_TICK;
use claudius_updater::{Action, Updater, UpdaterEvent};
use gpui::{AppContext as _, Entity, TestAppContext, TestDispatcher};

struct T {
    cx: TestAppContext,
    ops: Arc<FixtureOps>,
    updater: Entity<Updater>,
    events: Arc<Mutex<Vec<UpdaterEvent>>>,
}

fn open(ops: Arc<FixtureOps>) -> T {
    let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
    let updater = cx.new(|_| Updater::new(ops.clone()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&updater, move |_, e: &UpdaterEvent, _| {
            sink.lock().unwrap().push(e.clone())
        })
        .detach()
    });
    T {
        cx,
        ops,
        updater,
        events,
    }
}

impl T {
    fn run(&mut self, f: impl FnOnce(&mut Updater, &mut gpui::Context<Updater>)) {
        let u = self.updater.clone();
        self.cx.update(|cx| u.update(cx, f));
        self.cx.run_until_parked();
    }

    fn status(&mut self) -> UpdaterStatus {
        let u = self.updater.clone();
        self.cx.update(|cx| u.read(cx).status().clone())
    }

    fn read<R>(&mut self, f: impl FnOnce(&Updater) -> R) -> R {
        let u = self.updater.clone();
        self.cx.update(|cx| f(u.read(cx)))
    }

    fn events(&self) -> Vec<UpdaterEvent> {
        self.events.lock().unwrap().clone()
    }
}

fn up_to_date() -> UpdaterStatus {
    UpdaterStatus::UpToDate {
        version: "0.3.327.0".into(),
    }
}

#[test]
fn it_starts_idle_and_checks_once_on_mount() {
    let mut t = open(FixtureOps::armed());
    assert_eq!(t.status(), UpdaterStatus::Idle);
    assert!(t.ops.calls().is_empty());
    assert!(!t.read(Updater::mounted));
    t.run(|u, cx| u.mount(cx));
    assert!(t.read(Updater::mounted));
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
    assert_eq!(t.status(), up_to_date());
    // A second window (or a remount) doesn't check again.
    t.run(|u, cx| u.mount(cx));
    t.run(|u, cx| u.mount(cx));
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
}

#[test]
fn unarmed_it_settles_to_idle_and_reads_nothing() {
    let mut t = open(FixtureOps::unarmed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.mount(cx));
    assert_eq!(t.status(), UpdaterStatus::Idle);
    assert!(!t.read(Updater::armed));
    // Download and apply do nothing (`if (!canUpdate) return`).
    for action in [Action::Check, Action::Download, Action::Apply] {
        t.run(|u, cx| u.act(action, cx));
    }
    assert_eq!(t.status(), UpdaterStatus::Idle);
    assert!(t.ops.calls().is_empty());
    assert_eq!(t.cx.opened_url(), None);
    // The App Management link is registered either way (L738-743).
    t.run(|u, cx| u.act(Action::OpenAppManagementSettings, cx));
    assert_eq!(t.ops.calls(), [Call::OpenAppManagementSettings]);
}

#[test]
fn checking_shows_while_the_feed_answers() {
    let mut t = open(FixtureOps::armed());
    t.ops.hold();
    t.run(|u, cx| u.check(cx));
    // Held in the post-launch block: nothing broadcast yet.
    assert_eq!(t.status(), UpdaterStatus::Idle);
    assert_eq!(t.ops.calls(), [Call::LaunchCheck]);
    t.ops.release();
    t.ops.hold();
    t.cx.run_until_parked();
    assert_eq!(t.status(), UpdaterStatus::Checking);
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
    t.ops.release();
    t.cx.run_until_parked();
    assert_eq!(t.status(), up_to_date());
}

#[test]
fn the_first_check_reports_a_blocked_swap_instead_of_checking() {
    let mut t = open(FixtureOps::armed());
    let blocked = UpdaterStatus::BlockedAppManagement {
        message: "the swap didn't take".into(),
    };
    t.ops.set_launch(Some(blocked.clone()));
    t.run(|u, cx| u.mount(cx));
    assert_eq!(t.status(), blocked);
    assert_eq!(t.ops.calls(), [Call::LaunchCheck]);
    // Runs once per process: the retry goes straight to the feed.
    t.run(|u, cx| u.act(Action::Check, cx));
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
    assert_eq!(t.status(), up_to_date());
}

#[test]
fn each_feed_answer_is_shown() {
    let mut t = open(FixtureOps::armed());
    for status in [
        UpdaterStatus::Offline {
            message: "net::ERR_INTERNET_DISCONNECTED".into(),
        },
        UpdaterStatus::FeedUnavailable {
            message: "HttpError: 404".into(),
        },
        UpdaterStatus::Error {
            message: "boom".into(),
        },
        UpdaterStatus::Idle,
        manual_download(DEMO_LABEL),
        up_to_date(),
    ] {
        t.ops.push_check(fixture::answer(status.clone()));
        t.run(|u, cx| u.check(cx));
        assert_eq!(t.status(), status);
        assert!(t.read(|u| u.pending().is_none()), "{status:?}");
    }
}

#[test]
fn available_parks_the_update_and_download_stages_it() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.mount(cx));
    assert_eq!(
        t.status(),
        UpdaterStatus::Available {
            version: DEMO_LABEL.into()
        }
    );
    assert_eq!(
        t.read(|u| u.pending().cloned()),
        Some(fixture::target(DEMO_LABEL))
    );
    // Nothing downloads until the user agrees.
    assert!(!t.ops.calls().iter().any(|c| matches!(c, Call::Stage(_))));
    // A later up-to-date check keeps the parked update (the TS never clears it).
    t.run(|u, cx| u.check(cx));
    assert_eq!(t.status(), up_to_date());
    assert!(t.read(|u| u.pending().is_some()));

    t.ops.hold();
    t.run(|u, cx| u.act(Action::Download, cx));
    assert_eq!(t.read(|u| u.pending().cloned()), None);
    assert_eq!(t.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    // The steps arrive as the stage reaches them.
    assert_eq!(t.status(), stage_steps(DEMO_LABEL)[2]);
    assert_eq!(t.read(|u| u.staged().cloned()), None);
    t.ops.release();
    t.cx.run_until_parked();
    assert_eq!(
        t.status(),
        UpdaterStatus::Downloaded {
            version: DEMO_LABEL.into()
        }
    );
    assert_eq!(t.read(|u| u.staged().cloned()), Some(staged(DEMO_LABEL)));
    // Nothing parked: a second download does nothing.
    let calls = t.ops.calls().len();
    t.run(|u, cx| u.act(Action::Download, cx));
    assert_eq!(t.ops.calls().len(), calls);
}

#[test]
fn a_download_shows_each_percent() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.ops
        .set_stage(vec![UpdaterStatus::Downloading { percent: 0 }], true);
    t.ops.hold();
    t.run(|u, cx| u.download(cx));
    assert_eq!(t.status(), UpdaterStatus::Downloading { percent: 0 });
    t.ops.release();
    t.cx.run_until_parked();
    assert!(matches!(t.status(), UpdaterStatus::Downloaded { .. }));
}

#[test]
fn a_failed_download_is_manual_download_and_forgets_the_last_stage() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.run(|u, cx| u.download(cx));
    assert!(t.read(|u| u.staged().is_some()));
    t.ops.push_check(available("0.3.331.0"));
    t.run(|u, cx| u.check(cx));
    t.ops
        .set_stage(vec![UpdaterStatus::Downloading { percent: 0 }], false);
    t.run(|u, cx| u.download(cx));
    assert_eq!(t.status(), manual_download("0.3.331.0"));
    // `customStaged = null`: "Download" now opens the Releases page.
    assert_eq!(t.read(|u| u.staged().cloned()), None);
    t.run(|u, cx| u.act(Action::Apply, cx));
    assert_eq!(t.cx.opened_url().as_deref(), Some(RELEASES_URL));
    assert!(!t.ops.calls().iter().any(|c| matches!(c, Call::Apply(_))));
    assert!(!t.read(Updater::quitting));
}

/// GF118: an asset that isn't at its tag is looked for under a newer one,
/// once; the same tag, or a second 404, is a manual download.
#[test]
fn a_missing_asset_is_looked_for_under_a_newer_tag() {
    const GONE: &str = "download HTTP 404";
    let newer = "0.3.330.2";
    let stages = |t: &T| {
        let mut calls = t.ops.calls();
        calls.retain(|c| matches!(c, Call::Stage(_)));
        calls.len()
    };
    // (the tag the new check finds, how often its asset is missing, stages)
    for (found, missing, staged) in [(newer, 1, 2), (newer, 2, 2), (DEMO_LABEL, 1, 1)] {
        let mut t = open(FixtureOps::armed());
        t.ops.push_check(available(DEMO_LABEL));
        t.run(|u, cx| u.check(cx));
        t.ops.push_check(available(found));
        for _ in 0..missing {
            t.ops.push_stage_failure(GONE);
        }
        t.run(|u, cx| u.download(cx));
        assert_eq!(stages(&t), staged, "{found} {missing}");
        let resumed = found == newer && missing == 1;
        assert_eq!(t.read(|u| u.staged().is_some()), resumed);
        let want = match resumed {
            true => UpdaterStatus::Downloaded {
                version: newer.into(),
            },
            false => manual_download(DEMO_LABEL),
        };
        assert_eq!(t.status().kind(), want.kind(), "{found} {missing}");
        assert!(t.read(|u| u.pending().is_none()));
    }
    // Another failure checks nothing.
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.ops.push_stage_failure("download HTTP 503");
    t.run(|u, cx| u.download(cx));
    assert_eq!(t.status(), manual_download(DEMO_LABEL));
    assert_eq!(t.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
}

static WALL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// GF118, GF110: a running app checks again every 6 hours of the wall
/// clock (asleep or not), but never over an update the user is looking at.
#[test]
fn a_running_app_checks_again_every_six_hours() {
    use std::sync::atomic::Ordering::SeqCst;
    let pass = |t: &mut T, hours: u64| {
        WALL.fetch_add(hours * 3600, SeqCst);
        t.cx.executor().advance_clock(PERIODIC_TICK);
        t.cx.run_until_parked();
    };
    let checks = |t: &T| {
        let calls = t.ops.calls();
        calls.iter().filter(|c| **c == Call::Check).count()
    };
    let mut t = open(FixtureOps::armed());
    t.run(|u, cx| {
        u.set_clock(|| UNIX_EPOCH + Duration::from_secs(WALL.load(SeqCst)));
        u.mount(cx);
    });
    assert_eq!(checks(&t), 1);
    pass(&mut t, 5);
    assert_eq!(checks(&t), 1);
    pass(&mut t, 1);
    assert_eq!(checks(&t), 2);
    // An update waits, downloads, then is staged.
    t.ops.push_check(available(DEMO_LABEL));
    pass(&mut t, 7);
    assert_eq!(checks(&t), 3);
    assert!(t.read(|u| u.pending().is_some()));
    pass(&mut t, 7);
    t.ops.hold();
    t.run(|u, cx| u.download(cx));
    pass(&mut t, 7);
    t.ops.release();
    t.cx.run_until_parked();
    assert!(t.read(|u| u.staged().is_some()));
    pass(&mut t, 7);
    assert_eq!(checks(&t), 3);
}

#[test]
fn apply_starts_the_swap_then_quits_after_the_delay() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.run(|u, cx| u.download(cx));
    t.run(|u, cx| u.act(Action::Apply, cx));
    assert_eq!(
        t.ops.calls().last(),
        Some(&Call::Apply(staged(DEMO_LABEL).app))
    );
    assert!(t.read(Updater::quitting));
    // `setTimeout(() => app.quit(), 250)`: not yet.
    t.cx.executor()
        .advance_clock(QUIT_DELAY - Duration::from_millis(1));
    t.cx.run_until_parked();
    assert!(t.events().is_empty());
    t.cx.executor().advance_clock(Duration::from_millis(1));
    t.cx.run_until_parked();
    assert_eq!(t.events(), [UpdaterEvent::Quit]);
    assert_eq!(t.cx.opened_url(), None);
}

/// GF1062: each script would delete the other's copy of the app.
#[test]
fn a_second_restart_starts_no_second_script() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.run(|u, cx| u.download(cx));
    t.ops.push_check(available("0.3.331.0"));
    t.run(|u, cx| u.check(cx));
    let scripts = |t: &T| {
        let calls = t.ops.calls();
        calls.iter().filter(|c| matches!(c, Call::Apply(_))).count()
    };
    // While the first one starts, then while the app waits to quit.
    t.ops.hold();
    t.run(|u, cx| u.apply(cx));
    assert!(t.read(Updater::restarting));
    t.run(|u, cx| u.apply(cx));
    t.ops.release();
    t.cx.run_until_parked();
    assert!(t.read(Updater::quitting));
    t.run(|u, cx| u.apply(cx));
    assert_eq!(scripts(&t), 1);
    // Nor does a download empty the folder that script copies from.
    let before = t.ops.calls().len();
    t.run(|u, cx| u.download(cx));
    assert_eq!(t.ops.calls().len(), before);
    t.cx.executor().advance_clock(QUIT_DELAY);
    t.cx.run_until_parked();
    assert_eq!(t.events(), [UpdaterEvent::Quit]);
}

#[test]
fn an_apply_that_cant_start_shows_why_and_stays() {
    let mut t = open(FixtureOps::armed());
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.check(cx));
    t.run(|u, cx| u.download(cx));
    let blocked = UpdaterStatus::BlockedAppManagement {
        message: "EACCES: permission denied".into(),
    };
    t.ops.set_apply(Err(ApplyFailure {
        status: blocked.clone(),
        reason: "EACCES: permission denied".into(),
    }));
    t.run(|u, cx| u.apply(cx));
    assert_eq!(t.status(), blocked);
    assert!(!t.read(Updater::quitting));
    t.cx.executor().advance_clock(Duration::from_secs(5));
    t.cx.run_until_parked();
    assert!(t.events().is_empty());
    // The staged bundle stays for another try (the TS keeps `customStaged`).
    assert!(t.read(|u| u.staged().is_some()));
    let before = t.ops.calls().len();
    t.run(|u, cx| u.apply(cx));
    assert_eq!(t.ops.calls().len(), before + 1);
}

#[test]
fn apply_without_a_stage_opens_the_releases_page() {
    let mut t = open(FixtureOps::armed());
    t.ops
        .push_check(fixture::answer(manual_download(DEMO_LABEL)));
    t.run(|u, cx| u.check(cx));
    t.run(|u, cx| u.apply(cx));
    assert_eq!(t.cx.opened_url().as_deref(), Some(RELEASES_URL));
    assert!(!t.read(Updater::quitting));
    assert_eq!(t.status(), manual_download(DEMO_LABEL));
}

#[test]
fn each_action_reaches_its_handler() {
    // useElectronUpdater.ts L54-65 → updater.ts's topics.
    let mut t = open(FixtureOps::armed());
    t.run(|u, cx| u.act(Action::Check, cx));
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
    t.ops.push_check(available(DEMO_LABEL));
    t.run(|u, cx| u.act(Action::Check, cx));
    t.run(|u, cx| u.act(Action::Download, cx));
    assert_eq!(t.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    t.run(|u, cx| u.act(Action::OpenAppManagementSettings, cx));
    assert_eq!(t.ops.calls().last(), Some(&Call::OpenAppManagementSettings));
    t.run(|u, cx| u.act(Action::Apply, cx));
    assert!(matches!(t.ops.calls().last(), Some(Call::Apply(_))));
}

#[test]
fn a_check_while_one_runs_replaces_it() {
    let mut t = open(FixtureOps::armed());
    t.ops.hold();
    t.run(|u, cx| u.check(cx));
    t.ops.push_check(fixture::answer(UpdaterStatus::Error {
        message: "first".into(),
    }));
    t.run(|u, cx| u.check(cx));
    t.ops.release();
    t.cx.run_until_parked();
    // The second check skipped the post-launch block and answered.
    assert_eq!(t.ops.calls(), [Call::LaunchCheck, Call::Check]);
    assert_eq!(
        t.status(),
        UpdaterStatus::Error {
            message: "first".into()
        }
    );
}
