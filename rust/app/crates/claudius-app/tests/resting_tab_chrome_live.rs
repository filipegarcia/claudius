//! A resting tab's chrome (U23d), over the engine in this process (a temporary
//! HOME and config dir, the fake CLI), in a headless GPUI window:
//! - Status line shows no session while resting (no model, mode or context
//!   chips; pickers and Shift+Tab are inert until woken).
//! - No prompt cards (`chat_prompts` is `None`), and U27's row actions
//!   (`chat_for_session`, `fork_at`, `restore_files`) are inert while resting.
//! - Waking the resting tab keeps its resting transcript picture visible
//!   (no blanking) until the live machine binds and finishes its initial
//!   replay.
//! - Opening the `/context` overlay on a resting tab does NOT resume it
//!   server-side through `get_or_resume` (0 CLI spawns, stays loading as TS
//!   does without a bound session), and loads normally once woken.
//! - Cutting from an awake tab to a cold tab (U23c) returns the chrome to
//!   its resting state (closes any open picker, hides status/prompts, keeps
//!   `/context` from resuming the cold tab).
//!
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::{OpenTabsPut, ShellData, Workspace};
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::rows::Row;
use claudius_git::data::{GitData, TransportGitData};
use claudius_gpui_theme::ThemeName;
use claudius_overlays::{OverlayData, OverlaySources, TransportOverlayData};
use claudius_status::view::Popup;
use claudius_transport::CookieJar;
use futures::executor::block_on;
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use sessions_seed::{Spec, project_dir, transcript};
use world_extra::world_env;

const LIMIT: Duration = Duration::from_secs(30);
const A: &str = "a23d0000-0000-4000-8000-00000000000a";
const B: &str = "b23d0000-0000-4000-8000-00000000000b";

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

fn idle_for(cx: &mut VisualTestContext, d: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < d {
        settle(cx);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

fn bound(shell: &Shell, ws: &str) -> Option<String> {
    shell
        .state()
        .strip(ws)
        .and_then(|s| s.bound())
        .map(str::to_owned)
}

fn resting_on(shell: &Shell, ws: &str, id: &str) -> Option<LiveChat> {
    let chat = shell.live_chat()?;
    let r = chat.resting()?;
    (r.session == id
        && r.transcript.is_some()
        && bound(shell, ws).as_deref() == Some(id)
        && shell.has_transcript(id))
    .then(|| chat.clone())
}

fn spawns(log: &str) -> usize {
    log.matches(r#""subtype":"initialize""#).count()
}

fn seed_on_disk(ws: &Workspace, n: usize, id: &str, prompt: &str, answer: &str) {
    let spec = Spec {
        branch: "main",
        turns: &[(prompt, answer)],
        ago: Duration::from_secs(600),
    };
    let (text, _) = transcript(&ws.root_path, n, &spec);
    let dir = project_dir(&ws.root_path);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.jsonl")),
        text.replace("$SESSION_ID", id),
    )
    .unwrap();
}

fn put_tabs(data: &dyn ShellData, ws: &str, tabs: &[&str], active: &str) {
    block_on(data.put_open_tabs(
        ws,
        OpenTabsPut {
            tabs: Some(tabs.iter().map(|t| (*t).to_owned()).collect()),
            active_id: Some(Some(active.to_owned())),
            pinned: Some(vec![]),
            label_max_width: None,
        },
    ))
    .unwrap();
}

#[test]
fn resting_tab_chrome_stays_inert_keeps_picture_on_wake_and_guards_context() {
    let w = world_env(test_bins::fake_claude(), &["Alpha"], false, &[]);
    let ws = w.workspaces[0].clone();

    seed_on_disk(&ws, 0, A, "what does the parser do", "It reads the tokens.");
    seed_on_disk(&ws, 1, B, "and the printer", "It writes them back.");
    put_tabs(w.data.as_ref(), &ws.id, &[A, B], A);

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(move |window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    let overlay_data: Arc<dyn OverlayData> = Arc::new(TransportOverlayData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let git_data: Arc<dyn GitData> = Arc::new(TransportGitData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| {
        s.set_overlay_data(
            OverlaySources {
                data: overlay_data,
                git: git_data,
            },
            cx,
        )
    });

    // ── Launch resting on A
    let chat = wait(cx, &shell, "resting on A", |s, _| resting_on(s, &ws.id, A));
    wait(cx, &shell, "A's transcript drawn", |s, cx| {
        let v = s.chat_view(A)?;
        format!("{:?}", v.read(cx).transcript().rows)
            .contains("It reads the tokens.")
            .then_some(())
    });

    // ── (a) Status line shows no session; pickers & Shift+Tab are inert
    let status = cx.read(|cx| shell.read(cx).status_view().expect("status view"));
    cx.read(|cx| {
        let v = status.read(cx);
        assert!(v.props().is_none(), "no status props while resting");
        assert!(v.model().is_none(), "no status model while resting");
    });
    assert!(cx.debug_bounds("status-line").is_none());
    assert!(cx.debug_bounds("status-line-model").is_none());
    assert!(cx.debug_bounds("mode-selector-trigger").is_none());
    assert!(cx.debug_bounds("status-line-context").is_none());

    // Pickers and mode cycling are inert and do not wake the resting chat.
    status.update(cx, |v, cx| {
        v.toggle(Popup::Model, cx);
        assert_eq!(v.open(), None, "model picker stays closed while resting");
        v.toggle(Popup::Mode, cx);
        assert_eq!(v.open(), None, "mode picker stays closed while resting");
        v.pick_mode("plan", cx);
        assert!(!v.cycle_mode(cx), "cycle_mode is inert while resting");
        v.pick_advisor(Some("claude-opus-4-6"), cx);
    });
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(!s.shift_tab(false, false, window, cx));
        });
    });
    settle(cx);
    assert!(
        chat.is_resting(),
        "status pickers must not wake resting tab"
    );
    assert_eq!(spawns(&w.control_log()), 0, "{}", w.control_log());

    // ── (b) No prompt cards, and U27's row actions (chat_for_session) are inert
    let user_uuid = cx.read(|cx| {
        let s = shell.read(cx);
        assert!(s.chat_prompts(A).is_none(), "no prompt cards while resting");
        assert!(
            s.chat_for_session(A).is_none(),
            "chat_for_session is None while resting"
        );
        let view = s.chat_view(A).expect("A's transcript view");
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::User(u) => Some(u.uuid.clone()),
                _ => None,
            })
            .expect("seeded user row")
    });
    assert!(
        cx.debug_bounds("restore-files-button").is_none(),
        "Restore files hidden while resting"
    );
    let view_a = cx.read(|cx| shell.read(cx).chat_view(A).expect("A's view"));
    view_a.update(cx, |v, cx| {
        v.fork_at(&user_uuid, cx);
        v.restore_files(&user_uuid, cx);
    });
    idle_for(cx, Duration::from_millis(300));
    cx.read(|cx| {
        let v = view_a.read(cx);
        assert!(v.forking().is_none(), "fork_at inert while resting");
        assert!(v.rewind().is_none(), "restore_files inert while resting");
        assert!(v.row_actions().is_empty(), "no row actions emitted");
    });
    assert!(chat.is_resting(), "row actions must not wake resting tab");
    assert_eq!(spawns(&w.control_log()), 0, "{}", w.control_log());

    // ── (d) Opening /context on a resting tab does NOT resume server-side
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(s.open_named_overlay("context", window, cx));
        });
    });
    settle(cx);
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.overlay_kind(), Some(OverlayKind::Context));
        let m = s
            .context_overlay()
            .expect("context overlay")
            .read(cx)
            .model();
        assert!(m.loading, "stays loading without a live session");
        assert!(m.data.is_none());
        assert!(m.error.is_none());
    });
    idle_for(cx, Duration::from_millis(500));
    assert_eq!(
        spawns(&w.control_log()),
        0,
        "/context on a resting tab must not trigger get_or_resume: {}",
        w.control_log()
    );
    assert!(
        block_on(w.data.sessions(&ws.id)).unwrap().is_empty(),
        "server must not hold A after /context on resting tab"
    );
    assert!(chat.is_resting());
    cx.update(|window, cx| shell.update(cx, |s, cx| s.close_overlay(window, cx)));
    settle(cx);

    // ── (c) Waking A keeps the resting transcript picture visible (no blanking)
    send(&shell, cx, "wake without blanking");
    let t0 = Instant::now();
    let mut saw_waking = false;
    loop {
        settle(cx);
        let (done, has_transcript, has_picture_text, is_waking) = cx.read(|cx| {
            let s = shell.read(cx);
            let c = s.live_chat().expect("mounted chat");
            let snap = c.snapshot();
            let done = !c.is_resting()
                && snap.state.session_id.as_deref() == Some(A)
                && snap.state.ready
                && !snap.state.replaying;
            let has_t = s.has_transcript(A);
            let drawn = s.chat_view(A).is_some_and(|v| {
                format!("{:?}", v.read(cx).transcript().rows).contains("It reads the tokens.")
            });
            (done, has_t, drawn, snap.waking_picture.is_some())
        });
        saw_waking |= is_waking;
        assert!(
            has_transcript,
            "transcript source must never blank while waking"
        );
        assert!(
            has_picture_text,
            "resting picture text must remain visible until live replay binds"
        );
        if done {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for A to wake");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(saw_waking || chat.snapshot().waking_picture.is_none());
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());

    // ── Once awake on A, status line, prompt cards, chat_for_session and /context work
    wait(cx, &shell, "status line awake", |s, cx| {
        s.status_view()?.read(cx).model().map(|_| ())
    });
    assert!(cx.debug_bounds("status-line").is_some());
    assert!(cx.debug_bounds("mode-selector-trigger").is_some());
    cx.read(|cx| {
        let s = shell.read(cx);
        assert!(s.chat_prompts(A).is_some());
        assert!(s.chat_for_session(A).is_some());
    });
    // Open mode picker while awake, then cut to cold tab B (U23c) and verify
    // the picker closes and resting chrome returns cleanly.
    status.update(cx, |v, cx| {
        v.toggle(Popup::Mode, cx);
        assert_eq!(v.open(), Some(Popup::Mode));
    });
    settle(cx);

    // ── Cut to rest on cold tab B: chrome returns to resting state
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(2))
    });
    wait(cx, &shell, "resting on B", |s, _| resting_on(s, &ws.id, B));
    settle(cx);
    cx.read(|cx| {
        let s = shell.read(cx);
        let v = status.read(cx);
        assert!(v.props().is_none());
        assert!(v.model().is_none());
        assert_eq!(v.open(), None, "open picker closed on cut to rest");
        assert!(s.chat_prompts(B).is_none());
        assert!(s.chat_for_session(B).is_none());
    });
    // Opening /context on cold tab B does not spawn a second CLI.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(s.open_named_overlay("context", window, cx));
        });
    });
    idle_for(cx, Duration::from_millis(500));
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());

    w.shutdown();
}
