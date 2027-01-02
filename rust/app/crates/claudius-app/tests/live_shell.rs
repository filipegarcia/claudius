//! The shell in a headless GPUI window over the engine in this process
//! (a temporary HOME, the fake CLI): the chat route mounts a live
//! `ChatState` that boots a session into the strip and goes live, its
//! tab's dot follows a turn, "+" and a tab switch mid-turn drive the chat,
//! the strip persists, the chat remounts after a page away, another
//! workspace gets its own chat, focus mode and the route memory reach the
//! store, Back onto a deleted workspace's chat mounts no chat until
//! the guard's 404 sends it home (U21p6i3), and another client's delete of
//! the open workspace keeps its chat whole: strip, transcript, status
//! line, rail and composer, its strip's PUT unfiltered (U21p6i8).
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::chat::ChatPage;
use claudius_app::data::{
    ActiveSessionState, DataFuture, IconImage, OpenTabs, OpenTabsPut, SessionSummary, ShellChange,
    ShellData, TabStatus, WorkspaceList,
};
use claudius_app::live::TransportShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::{FOCUS_KEY, LAST_PATH_KEY, LocalStore};
use claudius_gpui_theme::ThemeName;
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use futures::executor::block_on;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use world::{slow_turn, world};

const LIMIT: Duration = Duration::from_secs(30);

/// The engine's data, keeping the active tab of each strip the shell
/// persists, and which workspaces' session lists the shell fetched.
struct Recorded {
    inner: Arc<TransportShellData>,
    actives: Mutex<Vec<Option<String>>>,
    session_reads: Mutex<Vec<String>>,
    /// The first chat's UI effects wait on this (U04k). Its `?session=`
    /// writer is a timer on the engine's runtime (real time, 500 ms after
    /// the bind; GPUI's test clock doesn't hold it), and under load the
    /// test can take longer than that to see the bind: the boot-route
    /// check then saw the writer's route. Held, the writer's
    /// `replaceState` reaches the shell only once the test lets it.
    hold_ui: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    /// Every attempted PUT and its workspace (U21p6i8).
    puts: Mutex<Vec<(String, OpenTabsPut)>>,
    put_errors: Arc<Mutex<Vec<(usize, String)>>>,
}

impl ShellData for Recorded {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.inner.workspaces()
    }
    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.inner.select_workspace(id)
    }
    fn workspace_status(&self, id: &str) -> DataFuture<u16> {
        self.inner.workspace_status(id)
    }
    fn open_tabs(&self, ws: &str) -> DataFuture<OpenTabs> {
        self.inner.open_tabs(ws)
    }
    fn put_open_tabs(&self, ws: &str, body: OpenTabsPut) -> DataFuture<()> {
        if let Some(active) = &body.active_id {
            self.actives.lock().unwrap().push(active.clone());
        }
        let index = {
            let mut puts = self.puts.lock().unwrap();
            puts.push((ws.to_owned(), body.clone()));
            puts.len() - 1
        };
        let request = self.inner.put_open_tabs(ws, body);
        let errors = self.put_errors.clone();
        Box::pin(async move {
            let result = request.await;
            if let Err(error) = &result {
                errors.lock().unwrap().push((index, error.to_string()));
            }
            result
        })
    }
    fn sessions(&self, ws: &str) -> DataFuture<Vec<SessionSummary>> {
        self.session_reads.lock().unwrap().push(ws.to_owned());
        self.inner.sessions(ws)
    }
    fn create_session(&self, ws: &str) -> DataFuture<String> {
        self.inner.create_session(ws)
    }
    fn active_session_state(&self, ws: &str) -> Option<ActiveSessionState> {
        self.inner.active_session_state(ws)
    }
    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        self.inner.workspace_icon(id)
    }
    fn customizations(&self) -> DataFuture<Option<Vec<String>>> {
        self.inner.customizations()
    }
    fn open_chat(&self, ws: &str, href: &str, pathname: &str) -> Option<ChatPage> {
        self.inner.open_chat(ws, href, pathname)
    }
    fn open_chat_on(
        &self,
        ws: &str,
        href: &str,
        pathname: &str,
        page: claudius_app::tab_store::TabPage,
    ) -> Option<ChatPage> {
        let mut page = self.inner.open_chat_on(ws, href, pathname, page)?;
        if let Some(gate) = self.hold_ui.lock().unwrap().take() {
            // The same effects in the same order, from when the gate opens
            // (or the test drops it) until the chat unmounts.
            let (tx, rx) = futures::channel::mpsc::unbounded();
            let mut ui = std::mem::replace(&mut page.ui, rx);
            std::thread::spawn(move || {
                let _ = gate.recv();
                while let Some(e) = block_on(ui.next()) {
                    if tx.unbounded_send(e).is_err() {
                        break;
                    }
                }
            });
        }
        Some(page)
    }
    fn has_live_chat(&self) -> bool {
        self.inner.has_live_chat()
    }
    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.inner.subscribe()
    }
}

/// Runs the GPUI tasks and draws (the strip measures, then fits).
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
            // Draw what `f` saw: the last park may have run tasks after
            // the last frame.
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            return v;
        }
        if t0.elapsed() >= LIMIT {
            let seen = cx.read(|cx| {
                let s = shell.read(cx);
                let chat = s.live_chat().map(|c| {
                    let st = c.state();
                    (
                        st.session_id.clone(),
                        st.pending,
                        st.ready,
                        st.messages.len(),
                    )
                });
                format!("tabs {:?}, chat {chat:?}", tabs(s))
            });
            panic!("timed out waiting for {what}: {seen}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Settles until `selector` is drawn (`on`) or gone: the transcript view
/// reads the chat a frame after the tab dot does.
fn wait_drawn(cx: &mut VisualTestContext, selector: &'static str, on: bool) {
    let t0 = Instant::now();
    loop {
        settle(cx);
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        if cx.debug_bounds(selector).is_some() == on {
            return;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for {selector} to be {}",
            if on { "drawn" } else { "gone" }
        );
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

/// The active workspace's tabs: (id, status, active).
fn tabs(shell: &Shell) -> Vec<(String, TabStatus, bool)> {
    let Some(ws) = shell.state().active_workspace() else {
        return Vec::new();
    };
    shell
        .state()
        .tab_views(shell.bound_state(&ws.id), 2026)
        .into_iter()
        .map(|t| (t.id, t.status, t.active))
        .collect()
}

fn chat_session(shell: &Shell) -> Option<String> {
    shell.live_chat()?.session_id()
}

/// A fake-CLI turn that streams `n` chunks, `ms` apart.
fn stream_turn(n: usize, ms: u64) -> String {
    let steps: Vec<serde_json::Value> = (0..n)
        .flat_map(|i| {
            [
                serde_json::json!({ "$text": format!("chunk {i} ") }),
                serde_json::json!({ "$delay_ms": ms }),
            ]
        })
        .collect();
    format!(
        "script:{}",
        serde_json::json!({ "steps": steps, "result": "done" })
    )
}

#[test]
fn the_shell_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let (w1, w2) = (w.workspaces[0].clone(), w.workspaces[1].clone());
    // An uploaded icon for the second workspace (a 2x2 PNG).
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 80, 40, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    claudius_core::workspaces::write_icon(&w2.id, "png", png.get_ref()).unwrap();
    claudius_core::workspaces::update(
        &w2.id,
        serde_json::json!({"icon": {"kind": "image", "ext": "png"}})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    let store_path = w.root.path().join("local-storage.json");

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let (release_ui, held_ui) = std::sync::mpsc::channel();
    let recorded = Arc::new(Recorded {
        inner: w.data.clone(),
        actives: Mutex::default(),
        session_reads: Mutex::default(),
        hold_ui: Mutex::new(Some(held_ui)),
        puts: Mutex::default(),
        put_errors: Arc::default(),
    });
    let data: Arc<dyn ShellData> = recorded.clone();
    let store = LocalStore::open(&store_path);
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── boot: the chat of the first workspace, a fresh session in its strip
    let s1 = wait(cx, &shell, "the boot's session in the strip", |s| {
        let id = chat_session(s)?;
        let t = tabs(s);
        (t.len() == 1 && t[0].0 == id && t[0].2).then_some(id)
    });
    let reads_at_mount = recorded.session_reads.lock().unwrap().len();
    // The bind alone leaves the route alone: only the chat's writer
    // (held until now) changes it.
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.state().route(), &Route::chat(&w1.id));
        assert_eq!(s.live_chat().unwrap().workspace_id(), w1.id);
        assert!(s.chat_for_session(&s1).is_some());
        assert!(s.chat_for_session("nope").is_none());
    });
    release_ui.send(()).unwrap();
    wait(cx, &shell, "ready: idle", |s| {
        (tabs(s)[0].1 == TabStatus::Idle).then_some(())
    });
    // The chat's `?session=` writer (500 ms) replaced the route.
    let with_session = Route::page(
        &w1.id,
        WorkspacePage::Chat {
            session: Some(s1.clone()),
        },
    );
    wait(cx, &shell, "the route's ?session=", |s| {
        (s.state().route() == &with_session).then_some(())
    });
    cx.read(|cx| assert!(!shell.read(cx).state().can_go_back(), "replaced"));
    // The uploaded icon is read and drawn.
    wait(cx, &shell, "the icon", |s| s.icon_image(&w2.id).map(|_| ()));
    assert!(cx.debug_bounds("ws-icon-image").is_some());
    // The bound session's transcript (U04h), not the catching-up line.
    for sel in ["chat-session", "transcript", "session-tabs", "tab-0"] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel}");
    }
    assert!(cx.debug_bounds("catching-up").is_none());
    assert!(cx.debug_bounds("catching-up-disconnected").is_none());
    // The gated tiles: `/api/customizations` answered, nothing published.
    cx.read(|cx| {
        assert_eq!(
            shell.read(cx).state().enabled_customizations(),
            Some(&[][..])
        );
    });

    // ── a turn: the dot runs, the chat shows it, then idle
    w.input(&w1.id, &s1, &slow_turn(1500));
    wait(cx, &shell, "running", |s| {
        (tabs(s)[0].1 == TabStatus::Running).then_some(())
    });
    // The nav glyph works while the chat is pending (U04c).
    wait(cx, &shell, "the glyph working", |s| {
        s.glyph().1.then_some(())
    });
    // The transcript's working row, then the reply.
    wait_drawn(cx, "working-row", true);
    wait(cx, &shell, "idle after the turn", |s| {
        let st = s.live_chat()?.state();
        (tabs(s)[0].1 == TabStatus::Idle && !st.messages.is_empty()).then_some(())
    });
    wait_drawn(cx, "working-row", false);
    assert!(cx.debug_bounds("assistant-message").is_some());
    wait(cx, &shell, "the glyph at rest", |s| {
        (!s.glyph().1).then_some(())
    });
    cx.read(|cx| assert!(shell.read(cx).has_transcript(&s1)));

    // ── "+": the chat makes a session, the strip follows
    click(cx, "tabs-new");
    let s2 = wait(cx, &shell, "a second session bound", |s| {
        let id = chat_session(s).filter(|id| *id != s1)?;
        let t = tabs(s);
        (t.len() == 2 && t[1].0 == id && t[1].2).then_some(id)
    });
    // The transcript follows the chat to the new session: the first one's
    // tab no longer reads it.
    cx.read(|cx| {
        let s = shell.read(cx);
        assert!(s.has_transcript(&s2));
        assert!(!s.has_transcript(&s1));
    });
    // The other tab's dot is the server's list (the chat refreshed it).
    wait(cx, &shell, "the first tab idle from the list", |s| {
        (tabs(s)[0].1 == TabStatus::Idle).then_some(())
    });
    // U04e: those dots read the chat's merged list (`session.sessions`),
    // not a re-fetch of the workspace's: no read of w1's list since the
    // chat mounted, and the strip's rows are the chat's.
    assert!(
        !recorded.session_reads.lock().unwrap()[reads_at_mount..].contains(&w1.id),
        "{:?}",
        recorded.session_reads.lock().unwrap()
    );
    cx.read(|cx| {
        let s = shell.read(cx);
        let merged = claudius_app::chat::session_rows(&s.live_chat().unwrap().state().sessions);
        assert!(merged.iter().any(|r| r.id == s1));
        assert_eq!(s.state().sessions(&w1.id), merged.as_slice());
    });

    // ── selecting the other tab mid-turn switches the chat. While it
    // streams, the chat publishes the old session: a snapshot from before
    // the switch mustn't pull the strip back, and until the chat is on the
    // tab the strip bound, that tab reads as starting, not as the old
    // session's dot.
    // 200 ms apart, 12 s in all: the transcript and the rail (its token
    // meter) draw each chunk, and a busier stream under a loaded CPU keeps
    // the test's executor from ever parking. At 80 ms, a machine at a load
    // of ~14-27 on 18 cores now and then didn't park until the turn was
    // over, and the wait below never saw it run (2026-12-04, U04k: before
    // U04c too).
    w.input(&w1.id, &s2, &stream_turn(60, 200));
    wait(cx, &shell, "the second session streaming", |s| {
        let st = s.live_chat()?.state();
        (tabs(s)[1].1 == TabStatus::Running && !st.messages.is_empty()).then_some(())
    });
    // Snapshots the shell hasn't read yet pile up (two chunks or more).
    std::thread::sleep(Duration::from_millis(450));
    // ⌘⇧1, and the strip read at once (the chat is still on the old
    // session then, but for a race of microseconds that skips the check).
    let from = recorded.actives.lock().unwrap().len();
    let (first, on) = cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| st.select_tab_by_number(1));
            (tabs(s)[0].clone(), chat_session(s))
        })
    });
    assert!(first.2, "the first tab is the strip's");
    if on.as_deref() == Some(s2.as_str()) {
        assert_eq!(first.1, TabStatus::Starting, "not the old session's dot");
    }
    // The snapshots from before the switch reach the shell now, and leave
    // the strip where it is.
    cx.run_until_parked();
    cx.read(|cx| assert!(tabs(shell.read(cx))[0].2, "moved back by an old snapshot"));
    wait(cx, &shell, "switched to the first", |s| {
        (chat_session(s).as_deref() == Some(s1.as_str()) && tabs(s)[0].2).then_some(())
    });
    world::wait_for("the strip persisted", LIMIT, || {
        let t = block_on(w.data.open_tabs(&w1.id)).ok()?;
        (t.tabs == [s1.clone(), s2.clone()] && t.active_id.as_deref() == Some(s1.as_str()))
            .then_some(())
    });
    // Each strip the shell persisted since: the first tab, never the old
    // one back.
    let actives = recorded.actives.lock().unwrap()[from..].to_vec();
    assert_eq!(actives.first(), Some(&Some(s1.clone())), "{actives:?}");
    assert!(!actives.contains(&Some(s2.clone())), "{actives:?}");

    // ── focus mode persists
    cx.simulate_keystrokes("cmd-.");
    settle(cx);
    assert_eq!(LocalStore::open(&store_path).get(FOCUS_KEY), Some("focus"));
    cx.simulate_keystrokes("cmd-. cmd-.");
    settle(cx);
    assert_eq!(LocalStore::open(&store_path).get(FOCUS_KEY), Some("off"));

    // ── away and back: the chat unmounts, then boots the saved tab again
    click(cx, "nav-nav.git");
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.state().route(), &Route::page(&w1.id, WorkspacePage::Git));
        assert!(s.live_chat().is_none(), "unmounted off the chat");
    });
    assert_eq!(
        LocalStore::open(&store_path).last_path(&w1.id),
        Some(format!("/{}/git", w1.id))
    );
    click(cx, "nav-nav.chat");
    wait(cx, &shell, "the chat back on the saved tab", |s| {
        let st = s.live_chat()?.state();
        (st.session_id.as_deref() == Some(s1.as_str()) && st.ready && tabs(s).len() == 2)
            .then_some(())
    });

    // ── another workspace: its own chat, its own session in its own cwd
    click(cx, "ws-1");
    let s3 = wait(cx, &shell, "the second workspace's session", |s| {
        let chat = s.live_chat()?;
        let id = chat.session_id()?;
        (chat.workspace_id() == w2.id && tabs(s).len() == 1).then_some(id)
    });
    assert!(s3 != s1 && s3 != s2);
    let rows = block_on(w.data.sessions(&w2.id)).unwrap();
    assert_eq!(
        rows.iter().find(|r| r.id == s3).map(|r| r.cwd.as_str()),
        Some(w2.root_path.as_str())
    );
    // The first workspace's strip is untouched.
    assert_eq!(block_on(w.data.open_tabs(&w1.id)).unwrap().tabs.len(), 2);
    let stored = LocalStore::open(&store_path);
    assert!(stored.get(LAST_PATH_KEY).is_some());
    assert_eq!(stored.last_path(&w2.id), Some(format!("/{}", w2.id)));

    // A CLI that dies mid-turn: the bound tab's dot reads the chat's error.
    w.input(&w2.id, &s3, "exit:3");
    wait(cx, &shell, "the error dot", |s| {
        (tabs(s)[0].1 == TabStatus::Error).then_some(())
    });

    // A remembered page brings the first workspace back where it was: its
    // chat (the remounted chat may already have written its `?session=`
    // back, so the session is whichever it binds).
    click(cx, "ws-0");
    cx.read(|cx| {
        let route = shell.read(cx).state().route();
        assert!(
            matches!(
                route,
                Route::Workspace { id, page: WorkspacePage::Chat { .. } } if *id == w1.id
            ),
            "the chat was the last page there: {route:?}"
        );
    });

    // ── Back onto the second workspace's chat once it is deleted (U21p6i3):
    // the guard asks the engine's `GET /api/workspaces/<id>`, and no chat
    // mounts on it meanwhile; the 404 replaces the entry with `/`, the
    // first workspace's chat. A `select` has the shell re-read the list.
    assert!(claudius_core::workspaces::delete(&w2.id).unwrap());
    block_on(w.data.select_workspace(&w1.id)).unwrap();
    wait(cx, &shell, "the list without the second workspace", |s| {
        (s.state().workspaces().len() == 1).then_some(())
    });
    let (at, chat) = cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| st.back());
            let chat = s.live_chat().map(|c| c.workspace_id().to_owned());
            (s.state().route().clone(), chat)
        })
    });
    assert!(
        matches!(&at, Route::Workspace { id, page: WorkspacePage::Chat { .. } } if *id == w2.id),
        "{at:?}"
    );
    assert_eq!(chat, None, "no chat on the deleted workspace");
    cx.read(|cx| assert!(shell.read(cx).state().is_checking_workspace()));
    wait(cx, &shell, "the guard's 404 sends the route home", |s| {
        matches!(
            s.state().route(),
            Route::Workspace { id, page: WorkspacePage::Chat { .. } } if *id == w1.id
        )
        .then_some(())
    });
    cx.read(|cx| assert!(shell.read(cx).state().can_go_forward(), "replaced"));

    // ── another client makes a third workspace, selects it and deletes the
    // first one while its chat is up (U21p6i8): the store's workspace is
    // the new one, whose chat never loaded. The chat stays whole on the
    // deleted one, as `ChatSurface` reads the route's id
    // (ChatSurface.tsx:390-392): its strip, its transcript, its status line
    // (no workspace chip, `activeWorkspace` is `null`), its rail and its
    // composer, where the rails are the store's (`activeId`).
    let (strip, bound) = wait(cx, &shell, "the first workspace's chat again", |s| {
        let chat = s.shown_live_chat().filter(|c| !c.is_resting())?;
        let st = chat.state();
        let id = st.session_id.clone()?;
        let t: Vec<String> = s.tab_views().into_iter().map(|t| t.id).collect();
        (st.ready && t.len() >= 2 && s.chat_tab().as_deref() == Some(id.as_str()))
            .then_some((t, id))
    });
    let gamma_dir = w.root.path().join("projects").join("gamma");
    std::fs::create_dir_all(&gamma_dir).unwrap();
    let gamma = claudius_core::workspaces::create(claudius_core::workspaces::NewWorkspace {
        name: "Gamma".into(),
        root_path: gamma_dir.canonicalize().unwrap().display().to_string(),
        icon: None,
        defaults: None,
    })
    .unwrap();
    let gamma: claudius_app::data::Workspace =
        serde_json::from_value(serde_json::to_value(&gamma).unwrap()).unwrap();
    assert!(claudius_core::workspaces::delete(&w1.id).unwrap());
    block_on(w.data.select_workspace(&gamma.id)).unwrap();
    wait(cx, &shell, "the list with the third workspace alone", |s| {
        let l = s.state().workspaces();
        (l.len() == 1 && l[0].id == gamma.id).then_some(())
    });
    cx.read(|cx| {
        let s = shell.read(cx);
        let st = s.state();
        assert!(
            matches!(st.route(), Route::Workspace { id, page: WorkspacePage::Chat { .. } } if *id == w1.id),
            "{:?}",
            st.route()
        );
        assert!(!st.is_checking_workspace());
        assert_eq!(st.active_workspace().unwrap().id, gamma.id, "the store's");
        assert!(!st.is_loaded(&gamma.id), "never loaded");
        assert_eq!(st.chat_workspace().unwrap().name, "Alpha");
        assert_eq!(s.live_chat().unwrap().workspace_id(), w1.id);
        let ids: Vec<String> = s.tab_views().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, strip);
        assert_eq!(s.chat_tab().as_deref(), Some(bound.as_str()));
        let composer = s.composer().expect("the composer");
        assert_eq!(composer.read(cx).model().session_id(), Some(bound.as_str()));
        let status = s.status_view().expect("the status line");
        let on = status.read(cx).props().and_then(|p| p.session_id.clone());
        assert_eq!(on.as_deref(), Some(bound.as_str()));
        assert!(claudius_app::status::card_shown(s), "the rail's card");
    });
    for sel in [
        "session-tabs",
        "chat-session",
        "transcript",
        "status-line",
        "right-rail",
    ] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel}");
    }
    assert!(cx.debug_bounds("status-line-workspace").is_none());
    assert!(cx.debug_bounds("chat-empty").is_none());
    // Its rail's card claims a bare `/model` (SessionCard.tsx's
    // `requestOpenModelPicker` listener, mounted with the deleted
    // workspace's rail): the status line's model picker opens.
    let card = cx.read(|cx| {
        let s = shell.read(cx);
        s.rail_view().is_some_and(|r| r.read(cx).model().is_some())
    });
    assert!(card, "the rail's card model");
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input("/model");
    settle(cx);
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    composer.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
    let status = cx.read(|cx| shell.read(cx).status_view().expect("the status line"));
    assert_eq!(
        status.read_with(cx, |v, _| v.open()),
        Some(claudius_status::view::Popup::Model)
    );
    status.update(cx, |v, cx| v.close(cx));
    settle(cx);

    // The PUT names the deleted workspace explicitly (SessionTabs.tsx,
    // open-tabs/route.ts resolveScope). It must never fall back to Gamma.
    let before = block_on(w.data.open_tabs(&gamma.id)).unwrap();
    let other = strip.iter().position(|id| *id != bound).unwrap();
    let target = strip[other].clone();
    let from = recorded.puts.lock().unwrap().len();
    click(cx, Box::leak(format!("tab-{other}").into_boxed_str()));
    wait(cx, &shell, "the chat on the clicked tab", |s| {
        let on = s.shown_live_chat()?.session_id()?;
        (on == target && s.chat_tab().as_deref() == Some(target.as_str())).then_some(())
    });
    let puts = recorded.puts.lock().unwrap()[from..].to_vec();
    let (ws, body) = puts.first().expect("the click's PUT");
    assert_eq!(ws, &w1.id);
    assert_eq!(body.tabs.as_ref(), Some(&strip));
    assert_eq!(body.active_id, Some(Some(target.clone())));
    let error = wait(cx, &shell, "the deleted workspace's PUT rejection", |_| {
        recorded
            .put_errors
            .lock()
            .unwrap()
            .iter()
            .find(|(index, _)| *index == from)
            .map(|(_, error)| error.clone())
    });
    assert_eq!(error, "unknown workspace");
    assert_eq!(block_on(w.data.open_tabs(&gamma.id)).unwrap(), before);

    w.shutdown();
}
