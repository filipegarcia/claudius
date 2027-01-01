//! The Doctor page (U14d) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): the
//! report is this machine's, read off the temporary HOME; with
//! `<HOME>/.claude` read-only the `~/.claude/projects` Fix is refused
//! (`EACCES`, "Fix failed: …" in the header, nothing made), and once it is
//! writable again the Fix makes the directory on disk and the re-run turns
//! the row ok. Never the real `~/.claude`: the HOME must be under the
//! temporary root before anything runs. macOS (the CoreText text system).
//! One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_doctor::page::DoctorPage;
use claudius_doctor::types::Status;
use claudius_doctor::{DoctorData, TransportDoctorData};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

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

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Doctor page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&DoctorPage) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).doctor_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = page.as_ref().and_then(&mut f) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A settled run: not loading, with a report.
fn run(p: &DoctorPage) -> Option<DoctorPage> {
    (!p.loading && p.fixing_id.is_none() && p.report.is_some()).then(|| p.clone())
}

fn status(p: &DoctorPage, id: &str) -> (Status, bool, Option<String>) {
    let c = p
        .general()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no {id} check"))
        .clone();
    (c.status, c.fixable, c.detail)
}

fn chmod(dir: &Path, mode: u32) {
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn the_doctor_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Doctor"]);
    // Before anything runs: the doctor's HOME is the temporary one.
    let home = claudius_core::paths::home_dir();
    assert!(
        home.starts_with(w.root.path()),
        "the HOME {} isn't under the test's root",
        home.display()
    );
    let claude_dir = home.join(".claude");
    let projects = claude_dir.join("projects");

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(2400.)));
    // As main.rs does: the live Doctor data over the engine's transport.
    let doctor = Arc::new(TransportDoctorData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let doctor_data: Arc<dyn DoctorData> = doctor.clone();
    shell.update(cx, |s, cx| s.set_doctor_data(doctor_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        // The startup chat can still create the project database after workspace selection.
        if cx.read(|cx| {
            shell.read(cx).live_chat().is_some_and(|chat| {
                let state = chat.state();
                state.ready && !state.replaying && state.session_id.is_some()
            })
        }) {
            break;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for the startup chat"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The workspace store made `<HOME>/.claude`. The CLI's config dir is
    // elsewhere, but a project's `.claudius.db` lives under
    // `<HOME>/.claude/projects`: start without it either way.
    assert!(claude_dir.is_dir());
    if projects.exists() {
        std::fs::remove_dir_all(&projects).unwrap();
    }
    shell.update(cx, |s, cx| s.navigate(Route::Doctor { section: None }, cx));

    // ── this machine's report, off the temporary HOME
    let p = wait(cx, &shell, "the first run", run);
    assert_eq!(p.error, None);
    let r = p.report.clone().unwrap();
    assert_eq!(r.runtime.platform, "darwin");
    assert_eq!(
        p.general()
            .iter()
            .map(|c| c.id.as_str())
            .take(6)
            .collect::<Vec<_>>(),
        [
            "node",
            "agent-sdk",
            "auth",
            "claude-dir",
            "projects-dir",
            "git"
        ]
    );
    let claude_path = claude_dir.display().to_string();
    assert_eq!(
        status(&p, "claude-dir"),
        (Status::Ok, false, Some(claude_path.clone()))
    );
    assert_eq!(
        status(&p, "projects-dir"),
        (
            Status::Warn,
            true,
            Some("missing or read-only \u{2014} sessions can't persist".into())
        )
    );
    // The SDK is the app's own, whatever the cwd holds (GF358).
    assert_eq!(status(&p, "agent-sdk").0, Status::Ok);
    assert_eq!(status(&p, "node").0, Status::Ok);
    assert!(r.sdk_shown().contains(claudius_agent::SDK_VERSION));
    // The empty project has nothing to audit.
    assert!(p.audit().is_empty());
    assert!(drawn(cx, "doctor-prompt-audit-empty"));
    assert!(drawn(cx, "doctor-fix-projects-dir"));
    assert!(!drawn(cx, "doctor-fix-claude-dir"));

    // ── `~/.claude` read-only: the fix is refused, nothing is made
    chmod(&claude_dir, 0o555);
    click(cx, "doctor-rerun");
    let p = wait(cx, &shell, "the read-only run", |p| {
        let p = run(p)?;
        (status(&p, "claude-dir").0 == Status::Warn).then_some(p)
    });
    // Read-only, not missing: no Fix for `~/.claude`.
    assert_eq!(
        status(&p, "claude-dir"),
        (Status::Warn, false, Some(claude_path.clone()))
    );
    assert!(!drawn(cx, "doctor-fix-claude-dir"));
    click(cx, "doctor-fix-projects-dir");
    let refused = wait(cx, &shell, "the refusal", |p| {
        (p.fixing_id.is_none() && !p.loading)
            .then(|| p.fix_error_shown())
            .flatten()
    });
    chmod(&claude_dir, 0o755);
    assert_eq!(
        refused,
        format!(
            "Fix failed: EACCES: permission denied, mkdir '{}'",
            projects.display()
        )
    );
    assert!(drawn(cx, "doctor-fix-error"));
    assert!(!projects.exists());

    // ── writable again: the fix makes the directory, the re-run is ok
    click(cx, "doctor-fix-projects-dir");
    let p = wait(cx, &shell, "the fixed run", |p| {
        let p = run(p)?;
        (status(&p, "projects-dir").0 == Status::Ok).then_some(p)
    });
    assert!(projects.is_dir(), "made on disk");
    assert_eq!(
        status(&p, "projects-dir"),
        (Status::Ok, false, Some("writable".into()))
    );
    assert_eq!(status(&p, "claude-dir").0, Status::Ok);
    assert_eq!(p.fix_error, None);
    assert!(!drawn(cx, "doctor-fix-error"));
    assert!(!drawn(cx, "doctor-fix-projects-dir"));

    // ── the route refuses what isn't a fix, as the page reads it
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(doctor.fix("git")),
        Err("Unknown or non-fixable check id".into())
    );
    // A fix of what exists is `mkdir -p`: ok.
    assert_eq!(rt.block_on(doctor.fix("claude-dir")), Ok(()));
}
