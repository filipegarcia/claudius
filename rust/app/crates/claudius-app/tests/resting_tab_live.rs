//! A restored tab rests (U23), over the engine in this process (a temporary
//! HOME and config dir, the fake CLI), in headless GPUI windows: the shell
//! launches on a strip saved in `ui_state` whose sessions are only on disk
//! (the desktop app may be running them), shows the bound tab's transcript
//! off disk and starts no CLI; a tab click rests on the other tab; a
//! message sent in the tab resumes it with exactly one `--resume`; "+"
//! still makes a new session, on an awake chat and on a resting one
//! (without resuming the tab it rested on). The fake CLI counts its
//! spawns: each logs the host's `initialize` to the control log, and
//! writes its argv. macOS (the CoreText text system). One test: one world
//! per process.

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
use claudius_app::data::{OpenTabsPut, ShellData, TabStatus, Workspace};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use futures::executor::block_on;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use sessions_seed::{Spec, project_dir, transcript};
use world_extra::world_env;

const LIMIT: Duration = Duration::from_secs(30);
const A: &str = "a23a0000-0000-4000-8000-00000000000a";
const B: &str = "b23b0000-0000-4000-8000-00000000000b";
const C: &str = "c23c0000-0000-4000-8000-00000000000c";

/// Runs the GPUI tasks and draws.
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
    mut f: impl FnMut(&Shell) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx))) {
            return v;
        }
        if t0.elapsed() >= LIMIT {
            let seen = cx.read(|cx| {
                let s = shell.read(cx);
                let chat = s.live_chat().map(|c| {
                    let st = c.state();
                    (
                        st.session_id.clone(),
                        st.ready,
                        c.resting().map(|r| (r.session, r.transcript.is_some())),
                    )
                });
                let ws = s.state().active_workspace().map(|w| w.id.clone());
                let bound = ws
                    .as_deref()
                    .and_then(|w| s.state().strip(w))
                    .and_then(|st| st.bound().map(str::to_owned));
                format!(
                    "route {:?}, bound {bound:?}, chat {chat:?}",
                    s.state().route()
                )
            });
            panic!("timed out waiting for {what}: {seen}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Lets real time pass with the window settling: room for anything that
/// would resume the tab by itself.
fn idle_for(cx: &mut VisualTestContext, d: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < d {
        settle(cx);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Types `text` into the composer and sends it.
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

/// The strip's bound tab in `ws`.
fn bound(shell: &Shell, ws: &str) -> Option<String> {
    shell
        .state()
        .strip(ws)
        .and_then(|s| s.bound())
        .map(str::to_owned)
}

/// The mounted chat, resting on `id` with its transcript read, and the
/// strip bound to it.
fn resting_on(shell: &Shell, ws: &str, id: &str) -> Option<LiveChat> {
    let chat = shell.live_chat()?;
    let r = chat.resting()?;
    (r.session == id
        && r.transcript.is_some()
        && bound(shell, ws).as_deref() == Some(id)
        && shell.has_transcript(id))
    .then(|| chat.clone())
}

/// Settles until tab `id`'s transcript view draws `text`.
fn wait_drawn(cx: &mut VisualTestContext, shell: &Entity<Shell>, id: &str, text: &str) {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let drawn = cx.read(|cx| {
            shell
                .read(cx)
                .chat_view(id)
                .is_some_and(|v| format!("{:?}", v.read(cx).transcript().rows).contains(text))
        });
        if drawn {
            return;
        }
        assert!(t0.elapsed() < LIMIT, "{id}'s view never drew {text:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// CLIs started so far: each answers the host's `initialize` once.
fn spawns(log: &str) -> usize {
    log.matches(r#""subtype":"initialize""#).count()
}

/// Writes session `id`'s transcript into `ws`'s project, as the desktop
/// app's CLI left it.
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

fn new_shell(
    data: Arc<dyn ShellData>,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Shell>,
) -> Shell {
    Shell::with_store(
        data,
        Appearance::Fixed(ThemeName::Dark),
        LocalStore::in_memory(),
        window,
        cx,
    )
}

#[test]
fn a_restored_tab_starts_no_cli_until_the_user_acts_in_it() {
    let scratch = tempfile::tempdir().unwrap();
    let argv = scratch.path().join("argv.json");
    let argv_s = argv.display().to_string();
    let w = world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[("FAKE_CLAUDE_ARGV", argv_s.as_str())],
    );
    let ws = w.workspaces[0].clone();
    let last_argv = || std::fs::read_to_string(&argv).unwrap_or_default();

    // ── the desktop app's strip: three sessions only on disk, A active
    seed_on_disk(&ws, 0, A, "what does the parser do", "It reads the tokens.");
    seed_on_disk(&ws, 1, B, "and the printer", "It writes them back.");
    seed_on_disk(&ws, 2, C, "and the checker", "It validates the tree.");
    put_tabs(w.data.as_ref(), &ws.id, &[A, B, C], A);

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let mut second = app.clone();
    let mut third = app.clone();
    let mut fourth = app.clone();
    let data: Arc<dyn ShellData> = w.data.clone();
    let data3 = data.clone();
    let data4 = data.clone();
    let (shell, cx) = app.add_window_view({
        let data = data.clone();
        |window, cx| new_shell(data, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── launch: the strip binds A and shows its transcript off disk; no
    // CLI, nothing live
    let chat = wait(cx, &shell, "the chat resting on A", |s| {
        resting_on(s, &ws.id, A)
    });
    let picture = chat.resting().unwrap().transcript.unwrap();
    assert_eq!(picture.session_id.as_deref(), Some(A));
    assert!(picture.ready && !picture.pending && !picture.replaying);
    let shown = format!("{:?}", picture.messages);
    assert!(shown.contains("It reads the tokens."), "{shown}");
    assert!(shown.contains("what does the parser do"), "{shown}");
    // The machine itself is unmounted: nothing bound, no stream.
    let st = chat.state();
    assert_eq!(st.session_id, None);
    assert_eq!(st.event_source, None);
    assert!(cx.debug_bounds("chat-session").is_some(), "the transcript");
    wait_drawn(cx, &shell, A, "It reads the tokens.");
    cx.read(|cx| assert!(shell.read(cx).composer().is_some(), "the composer"));
    idle_for(cx, Duration::from_millis(1500));
    // The page's own timers too (the status line's 1.5 s / 30 s context
    // poll, the 30 s session-list poll): none of them resumes the tab.
    cx.executor().advance_clock(Duration::from_secs(65));
    idle_for(cx, Duration::from_millis(1000));
    assert_eq!(spawns(&w.control_log()), 0, "{}", w.control_log());
    assert!(!argv.exists(), "a CLI started: {}", last_argv());
    assert!(block_on(w.data.sessions(&ws.id)).unwrap().is_empty());
    assert!(chat.is_resting());
    // Its dot: not held by the server ("background"), not "starting".
    cx.read(|cx| {
        let s = shell.read(cx);
        let views = s.state().tab_views(s.bound_state(&ws.id), 2026);
        let a = views.iter().find(|t| t.id == A).expect("A's tab");
        assert!(a.active);
        assert_eq!(a.status, TabStatus::Background);
        // Only the tab it rests on reads the picture.
        assert!(s.has_transcript(A));
        assert!(!s.has_transcript(B));
    });

    // ── a tab click rests on B instead: still no CLI
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(2))
    });
    let chat = wait(cx, &shell, "the chat resting on B", |s| {
        resting_on(s, &ws.id, B)
    });
    let shown = format!("{:?}", chat.resting().unwrap().transcript.unwrap().messages);
    assert!(shown.contains("It writes them back."), "{shown}");
    wait_drawn(cx, &shell, B, "It writes them back.");
    idle_for(cx, Duration::from_millis(500));
    assert_eq!(spawns(&w.control_log()), 0, "{}", w.control_log());

    // ── a message sent in the tab: exactly one CLI, resuming B (the tab
    // shown, though the desktop app moved the saved active tab back to A
    // meanwhile), and the message reaches it
    put_tabs(w.data.as_ref(), &ws.id, &[A, B], A);
    // The page's own calls (`observe`: visibility) wait for the mount and
    // don't wake the chat.
    let (seen_tx, seen) = std::sync::mpsc::channel();
    chat.observe(move |s, _| {
        let _ = seen_tx.send((s.location.clone(), s.session_id.clone()));
        Vec::new()
    });
    idle_for(cx, Duration::from_millis(300));
    assert!(seen.try_recv().is_err(), "ran on the unmounted machine");
    assert!(chat.is_resting());
    assert_eq!(spawns(&w.control_log()), 0, "{}", w.control_log());
    send(&shell, cx, "carry on from here");
    let (at, bound_then) = seen.recv_timeout(LIMIT).expect("run after the mount");
    assert!(at.ends_with(&format!("?session={B}")), "{at}");
    assert_eq!(bound_then, None, "before the boot binds");
    let awake = wait(cx, &shell, "the chat awake on B", |s| {
        let c = s.live_chat()?;
        let st = c.state();
        (!c.is_resting() && st.session_id.as_deref() == Some(B) && st.ready && !st.replaying)
            .then(|| c.clone())
    });
    assert!(awake.ptr_eq(&chat), "the same mount woke");
    world::wait_for("the message at the CLI", LIMIT, || {
        w.stdin_log().contains("carry on from here").then_some(())
    });
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());
    let args = last_argv();
    assert!(args.contains(&format!("--resume={B}")), "{args}");
    let live: Vec<String> = block_on(w.data.sessions(&ws.id))
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(live, [B.to_owned()], "only B resumed");
    cx.read(|cx| assert_eq!(bound(shell.read(cx), &ws.id).as_deref(), Some(B)));

    // ── U23c: clicking a cold tab (C) from an already-awake chat (B)
    // cuts cleanly to a resting state (no POST /api/sessions {resume}),
    // showing C's transcript from disk
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(3))
    });
    let rest_c = wait(cx, &shell, "the chat resting on C after awake B", |s| {
        resting_on(s, &ws.id, C)
    });
    assert!(rest_c.ptr_eq(&awake), "cut to rest in place");
    let shown = format!(
        "{:?}",
        rest_c.resting().unwrap().transcript.unwrap().messages
    );
    assert!(shown.contains("It validates the tree."), "{shown}");
    wait_drawn(cx, &shell, C, "It validates the tree.");
    let st = rest_c.state();
    assert_eq!(st.session_id, None);
    assert_eq!(st.event_source, None);
    cx.read(|cx| {
        let s = shell.read(cx);
        let url = s.state().route().path();
        assert!(!url.contains(B), "B must not bleed into URL: {url}");
        let views = s.state().tab_views(s.bound_state(&ws.id), 2026);
        let c_tab = views.iter().find(|t| t.id == C).expect("C's tab");
        assert!(c_tab.active);
        assert_eq!(c_tab.status, TabStatus::Background);
    });
    idle_for(cx, Duration::from_millis(500));
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());
    let live: Vec<String> = block_on(w.data.sessions(&ws.id))
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(live, [B.to_owned()], "C did not resume");

    // ── U23c: clicking a live tab (B) while resting on C attaches
    // directly without resting or spawning another CLI
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(2))
    });
    wait(cx, &shell, "re-attached to live B", |s| {
        let c = s.live_chat()?;
        let st = c.state();
        (!c.is_resting() && st.session_id.as_deref() == Some(B) && st.ready && !st.replaying)
            .then_some(())
    });
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());

    // ── U23c: cut to rest on C again, then send a message to wake C
    // cleanly with --resume=C
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(3))
    });
    wait(cx, &shell, "resting on C before waking", |s| {
        resting_on(s, &ws.id, C)
    });
    assert_eq!(spawns(&w.control_log()), 1, "{}", w.control_log());
    send(&shell, cx, "wake C from rest");
    wait(cx, &shell, "the chat awake on C", |s| {
        let c = s.live_chat()?;
        let st = c.state();
        (!c.is_resting() && st.session_id.as_deref() == Some(C) && st.ready && !st.replaying)
            .then_some(())
    });
    world::wait_for("C's message at the CLI", LIMIT, || {
        w.stdin_log().contains("wake C from rest").then_some(())
    });
    assert_eq!(spawns(&w.control_log()), 2, "{}", w.control_log());
    let args = last_argv();
    assert!(args.contains(&format!("--resume={C}")), "{args}");

    // ── U23c: clicking live tab B from already-awake C attaches directly
    // without resting
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(2))
    });
    wait(
        cx,
        &shell,
        "attached directly to live B from awake C",
        |s| {
            let c = s.live_chat()?;
            let st = c.state();
            (!c.is_resting() && st.session_id.as_deref() == Some(B) && st.ready && !st.replaying)
                .then_some(())
        },
    );
    assert_eq!(spawns(&w.control_log()), 2, "{}", w.control_log());

    // ── "+" on the awake chat: a new session, as before (no resume)
    click(cx, "tabs-new");
    let fresh = wait(cx, &shell, "a new session bound", |s| {
        let c = s.live_chat()?;
        let id = c.state().session_id.clone()?;
        (id != A && id != B && id != C && bound(s, &ws.id).as_deref() == Some(id.as_str()))
            .then_some(id)
    });
    world::wait_for("the new session's CLI", LIMIT, || {
        (spawns(&w.control_log()) == 3).then_some(())
    });
    let args = last_argv();
    assert!(!args.contains("--resume"), "{args}");
    assert!(args.contains(&fresh), "{args}");

    // ── a second window launched on A (not held here): it rests too, and
    // its "+" makes a new session without resuming A
    put_tabs(w.data.as_ref(), &ws.id, &[A, B, fresh.as_str()], A);
    let (shell2, cx2) = second.add_window_view(|window, cx| new_shell(data, window, cx));
    cx2.simulate_resize(size(px(1440.), px(900.)));
    let rest2 = wait(cx2, &shell2, "the second window resting on A", |s| {
        resting_on(s, &ws.id, A)
    });
    idle_for(cx2, Duration::from_millis(500));
    assert_eq!(spawns(&w.control_log()), 3, "{}", w.control_log());
    click(cx2, "tabs-new");
    let fresh2 = wait(cx2, &shell2, "the second window's new session", |s| {
        let c = s.live_chat()?;
        let id = c.state().session_id.clone()?;
        (!c.is_resting()
            && ![A, B, C, fresh.as_str()].contains(&id.as_str())
            && bound(s, &ws.id).as_deref() == Some(id.as_str()))
        .then_some(id)
    });
    assert!(
        cx2.read(|cx| shell2.read(cx).live_chat().unwrap().ptr_eq(&rest2)),
        "the resting mount booted it"
    );
    world::wait_for("the second new session's CLI", LIMIT, || {
        (spawns(&w.control_log()) == 4).then_some(())
    });
    let args = last_argv();
    assert!(!args.contains("--resume"), "{args}");
    assert!(args.contains(&fresh2), "{args}");
    let live: Vec<String> = block_on(w.data.sessions(&ws.id))
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert!(!live.contains(&A.to_owned()), "A never resumed: {live:?}");

    // ── a window launched on B, which this engine holds: it boots as
    // before (resuming a held session starts no CLI)
    put_tabs(w.data.as_ref(), &ws.id, &[A, B], B);
    let (shell3, cx3) = third.add_window_view(|window, cx| new_shell(data3, window, cx));
    cx3.simulate_resize(size(px(1440.), px(900.)));
    wait(cx3, &shell3, "the third window bound to B", |s| {
        let c = s.live_chat()?;
        let st = c.state();
        (!c.is_resting() && st.session_id.as_deref() == Some(B) && st.ready).then_some(())
    });
    assert_eq!(spawns(&w.control_log()), 4, "{}", w.control_log());

    // ── a `!` command in a resting tab needs the session: it wakes the
    // chat, which resumes A (one CLI), then runs
    put_tabs(w.data.as_ref(), &ws.id, &[A, B], A);
    let (shell4, cx4) = fourth.add_window_view(|window, cx| new_shell(data4, window, cx));
    cx4.simulate_resize(size(px(1440.), px(900.)));
    wait(cx4, &shell4, "the fourth window resting on A", |s| {
        resting_on(s, &ws.id, A)
    });
    assert_eq!(spawns(&w.control_log()), 4, "{}", w.control_log());
    send(&shell4, cx4, "!echo woke");
    wait(cx4, &shell4, "the fourth window awake on A", |s| {
        let c = s.live_chat()?;
        let st = c.state();
        (!c.is_resting() && st.session_id.as_deref() == Some(A) && st.ready).then_some(())
    });
    world::wait_for("A's CLI", LIMIT, || {
        (spawns(&w.control_log()) == 5).then_some(())
    });
    let args = last_argv();
    assert!(args.contains(&format!("--resume={A}")), "{args}");
    wait(cx4, &shell4, "the command's output", |s| {
        let st = s.live_chat()?.state();
        format!("{:?}", st.messages).contains("woke").then_some(())
    });

    w.shutdown();
}
