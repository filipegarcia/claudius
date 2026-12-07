//! The "Resume from summary" offer (U09r) in a headless GPUI window over
//! the engine in this process (a temporary HOME, the fake CLI, whose
//! context usage reports 140k tokens): after a turn, once the context
//! poll's reading lands 2 h 15 m after the session's last message (the
//! status line's clock moved on), the offer shows over the live chat with
//! the server's token count; "Resume from summary" sends `/compact` to the
//! session (the server's slash pill, the CLI gets it) and the offer goes.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat_banners::{self, resume_offer, resume_offer_title};
use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world_env;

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
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// [`wait`], stepping the headless clock 1.5 s each round: the context
/// poll (re)starts when the status line sees a turn end, and its timer
/// fires only as the clock moves.
fn poll_until<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(1_500));
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            return v;
        }
        let inputs = cx.read(|cx| chat_banners::resume_inputs(shell.read(cx), cx));
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for {what}: {inputs:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_offer_shows_over_a_stale_live_session_and_compacts_it() {
    // The CLI's context usage (`get_context_usage`, the server's
    // `/context?detail=summary`): 140k of 200k tokens.
    let script = r#"{"control":{"get_context_usage":{"totalTokens":140000,"maxTokens":200000,"percentage":70}}}"#;
    let w = world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", script)],
    );
    let ws = w.workspaces[0].id.clone();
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
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── boot, then a turn: the session has messages with times
    let sid = wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending && !st.replaying).then_some(st.session_id.clone()?)
    });
    w.input(&ws, &sid, "hello");
    let last = wait(cx, &shell, "the turn's reply", |s, _| {
        let st = s.live_chat()?.state();
        let echoed = format!("{:?}", st.messages).contains("echo:hello");
        let at = chat_banners::last_activity_at(st.messages.iter().map(|m| &**m))?;
        (echoed && !st.pending).then_some(at)
    });
    // A fresh session: a reading offers nothing.
    let status = cx.read(|cx| shell.read(cx).status_view().expect("the status line"));
    poll_until(cx, &shell, "the first reading", |s, cx| {
        s.status_view()?.read(cx).context_summary()
    });
    assert!(cx.debug_bounds("resume-summary-offer").is_none());

    // ── another turn, then 2 h 15 m later by the status line's clock:
    // the next reading (the turn's end restarts the poll, 1.5 s in) makes
    // the session stale
    assert!(last > 0.);
    w.input(&ws, &sid, "again");
    wait(cx, &shell, "the second turn", |s, _| {
        let st = s.live_chat()?.state();
        let echoed = format!("{:?}", st.messages).contains("echo:again");
        (echoed && !st.pending).then_some(())
    });
    // The turn moved the activity on; the clock follows it.
    let last = cx.read(|cx| {
        let st = shell.read(cx).live_chat().unwrap().state();
        chat_banners::last_activity_at(st.messages.iter().map(|m| &**m)).unwrap()
    });
    let now = last + 135. * 60_000.;
    status.update(cx, |v, cx| v.set_now(now, cx));
    let (offer, _) = poll_until(cx, &shell, "the offer", |s, cx| {
        chat_banners::resume_inputs(s, cx)
            .filter(|i| i.reading.is_some_and(|r| r.read_at == now))
            .as_ref()
            .and_then(resume_offer)
    });
    assert_eq!(offer.tokens, 140_000.);
    assert_eq!(offer.idle_minutes, 135.);
    assert_eq!(
        resume_offer_title(&offer),
        "This session is 2h 15m old and 140k tokens."
    );
    assert!(cx.debug_bounds("resume-summary-offer").is_some());

    // ── "Resume from summary": `/compact` reaches the session as the
    // composer sends it, and the offer goes
    let b = cx
        .debug_bounds("resume-summary-compact")
        .expect("the summarize button");
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
    assert!(cx.debug_bounds("resume-summary-offer").is_none());
    wait(cx, &shell, "the compaction ran", |s, _| {
        let st = s.live_chat()?.state();
        let pill = format!("{:?}", st.system_entries).contains("Running /compact");
        let echoed = format!("{:?}", st.messages).contains("echo:/compact");
        (pill && echoed && !st.pending).then_some(())
    });
    assert!(cx.debug_bounds("resume-summary-offer").is_none());
    w.shutdown();
}
