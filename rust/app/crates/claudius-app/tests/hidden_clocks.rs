//! GP07: work that ends while the window is covered stops its clock there and
//! then, over the engine in this process (a temporary HOME, the fake CLI):
//! macOS draws no frame that would. macOS (the CoreText text system). One
//! test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, WindowVisibility, px, size};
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

/// Settles until `f` answers, the engine working on its own threads.
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

/// A window over the world's chat, once it is ready.
fn open<'a>(
    app: &'a mut TestAppContext,
    w: &world::World,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        let store = LocalStore::in_memory();
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    wait(cx, "the chat, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending && st.session_id.is_some()).then_some(())
    });
    (shell, cx)
}

fn app() -> TestAppContext {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    app
}

/// Covers the window: no frame from here on.
fn cover(cx: &mut VisualTestContext) {
    cx.skip_drawing();
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update(|window, cx| window.blur(cx));
}

/// Waits without a frame.
fn wait_covered(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let t0 = Instant::now();
    loop {
        cx.run_until_parked();
        if f(cx) {
            return;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_clock_stops_when_its_work_ends_under_cover() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    // The header's glyph, while a turn runs.
    {
        let mut app = app();
        let (shell, cx) = open(&mut app, &w);
        let sid = chat(&shell, cx).unwrap().session_id.clone().unwrap();
        w.input(
            &ws,
            &sid,
            r#"script:{"steps":[{"$delay_ms":2000},{"$text":"done"}]}"#,
        );
        wait(cx, "the glyph running", |cx| {
            cx.read(|cx| shell.read(cx).glyph().1).then_some(())
        });
        cover(cx);
        wait_covered(cx, "the turn's end", |cx| {
            chat(&shell, cx).is_some_and(|s| !s.pending)
        });
        assert!(cx.read(|cx| shell.read(cx).glyph().1), "no frame yet");
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        assert!(!cx.read(|cx| shell.read(cx).glyph().1), "it still ticks");
    }

    // The compaction banner's clock. In an app of its own: a test app draws
    // nothing more once it is covered.
    let mut app = app();
    let (shell, cx) = open(&mut app, &w);
    let status = wait(cx, "the status line", |cx| {
        cx.read(|cx| shell.read(cx).status_view())
    });
    cx.update(|window, cx| {
        assert!(status.update(cx, |v, cx| v.compact(window, cx)));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(cx.read(|cx| shell.read(cx).compact_clock_ticks()));
    cover(cx);
    wait_covered(cx, "the compaction's end", |cx| {
        !status.read_with(cx, |v, _| v.compacting())
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!cx.read(|cx| shell.read(cx).compact_clock_ticks()));
    w.shutdown();
}
