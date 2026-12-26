//! The Release notes page (U14e) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off). The page only reads `GET /release-notes.json`, a static file:
//! - the in-process engine has no static UI and no Next to proxy to, so it
//!   answers the copy built into the binary (U14e3), or 404 when the build
//!   found none (a fresh clone, CI);
//! - the same engine with nothing built in answers 404 and the page says
//!   the build has no notes (the TS's unavailable state), with the GitHub
//!   link;
//! - the same engine's router with a static UI holding a
//!   `release-notes.json` (what `--ui-dir` / `embed-ui` serve, N05)
//!   answers the file, and the page lists it as parsed, newest first,
//!   maintenance releases hidden, the shared answer reused on a remount.
//!
//! Nothing is written. macOS (the CoreText text system). One test: one
//! world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_release_notes::page::{Notes, ReleasesPage};
use claudius_release_notes::{ReleaseNotesData, TransportReleaseNotesData};
use claudius_server::static_ui::{MemoryUi, StaticUi};
use claudius_transport::{CookieJar, InProcessTransport, Transport};
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// A `release-notes.json` as `scripts/release-notes.mjs` writes it, out of
/// order: one release with user-facing changes, one maintenance-only, one
/// malformed (dropped).
const FILE: &str = r#"{"version":1,"head":"v0.3.12.1","releases":[
{"tag":"v0.3.12.0","previous":"v0.3.11.3","date":"2026-01-02T00:00:00Z","commits":[{"sha":"c1","subject":"chore: bump"}]},
{"tag":"v0.3.12.1","previous":"v0.3.12.0","date":"2026-01-03T00:00:00Z","commits":[{"sha":"b2","subject":"fix(chat): newer fix"},{"sha":"b1","subject":"feat(chat): a feature"},{"sha":"b0","subject":"test(chat): cover it"}]},
{"tag":"nope","previous":"v0.3.11.2","date":"","commits":[]}
]}"#;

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

/// Settles until `f` answers over the shell's Release notes page (the
/// engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&ReleasesPage) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).release_notes_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = page.as_ref().and_then(&mut f) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn show(cx: &mut VisualTestContext, shell: &Entity<Shell>, data: Arc<dyn ReleaseNotesData>) {
    shell.update(cx, |s, cx| {
        s.set_release_notes_data(data, cx);
        s.navigate(Route::ReleaseNotes, cx);
    });
}

#[test]
fn the_release_notes_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Notes"]);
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
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }

    // ── the engine as main.rs builds it: no static UI and no Next, so the
    // notes built into the binary (U14e3), or a 404 without them
    let res = w
        .backend
        .handle()
        .block_on(
            w.backend
                .transport(Arc::new(CookieJar::new()))
                .fetch(claudius_release_notes::data::request()),
        )
        .unwrap();
    match claudius_server::static_ui::bundled_release_notes() {
        Some(file) => {
            assert_eq!(res.status, 200);
            assert!(&res.body[..] == file, "not the built-in copy");
        }
        None => assert_eq!(res.status, 404, "{}", res.text()),
    }

    // ── the same engine with nothing built in: a 404
    let engine = w.backend.engine().expect("in-process");
    let bare: Arc<dyn Transport> = Arc::new(
        InProcessTransport::new(engine.state().clone().with_release_notes(None))
            .with_cookie_jar(Arc::new(CookieJar::new())),
    );
    let res = w
        .backend
        .handle()
        .block_on(bare.fetch(claudius_release_notes::data::request()))
        .unwrap();
    assert_eq!(res.status, 404, "{}", res.text());
    let plain = Arc::new(TransportReleaseNotesData::new(bare, w.backend.handle()));
    show(cx, &shell, plain.clone());
    wait(cx, &shell, "the 404", |p| {
        (p.notes == Notes::Unavailable).then_some(())
    });
    assert!(drawn(cx, "release-notes-unavailable"));
    assert!(drawn(cx, "release-notes-github"));
    assert!(!drawn(cx, "release-notes-summary"));
    assert!(!drawn(cx, "placeholder"));

    // ── the same router with a static UI that holds the file
    let mut files = MemoryUi::new();
    files.insert("release-notes.json", FILE.as_bytes().to_vec(), None);
    let state = engine
        .state()
        .clone()
        .with_ui(Some(StaticUi::from_memory(files)));
    let transport: Arc<dyn Transport> =
        Arc::new(InProcessTransport::new(state).with_cookie_jar(Arc::new(CookieJar::new())));
    let res = w
        .backend
        .handle()
        .block_on(transport.fetch(claudius_release_notes::data::request()))
        .unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(
        res.headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json; charset=utf-8")
    );
    let served = Arc::new(TransportReleaseNotesData::new(
        transport,
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.navigate(Route::chat(&w.workspaces[0].id), cx));
    settle(cx);
    show(cx, &shell, served.clone());
    let p = wait(cx, &shell, "the notes", |p| {
        matches!(p.notes, Notes::Ready(_)).then(|| p.clone())
    });
    let tags: Vec<&str> = p.all().iter().map(|n| n.tag.as_str()).collect();
    assert_eq!(tags, ["v0.3.12.1", "v0.3.12.0"]);
    assert_eq!(p.maintenance(), 1);
    assert_eq!(p.listed().len(), 1);
    let newest = &p.all()[0];
    assert_eq!((newest.shown, newest.total), (2, 3));
    assert_eq!(
        newest
            .groups
            .iter()
            .map(|g| g.key.as_str())
            .collect::<Vec<_>>(),
        ["feat", "fix"]
    );
    assert!(drawn(cx, "release-notes-history"));
    assert!(drawn(cx, "release-note-v0.3.12.1"));
    assert!(drawn(cx, "release-note-hidden-v0.3.12.1"));
    assert!(!drawn(cx, "release-note-v0.3.12.0"));
    assert!(drawn(cx, "release-notes-show-maintenance"));
    assert!(!drawn(cx, "release-notes-more"));

    // ── leave and come back: the shared answer, no new request needed
    shell.update(cx, |s, cx| s.navigate(Route::chat(&w.workspaces[0].id), cx));
    settle(cx);
    assert!(!drawn(cx, "release-notes-screen"));
    let first = w.backend.handle().block_on(served.release_notes()).unwrap();
    shell.update(cx, |s, cx| s.navigate(Route::ReleaseNotes, cx));
    let again = wait(cx, &shell, "the notes again", |p| {
        matches!(p.notes, Notes::Ready(_)).then(|| p.all().to_vec())
    });
    assert_eq!(again, first);
    w.shutdown();
}
