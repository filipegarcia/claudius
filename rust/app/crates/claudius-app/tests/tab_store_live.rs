//! The window's `sessionStorage` (U04f) over the engine in this process (a
//! temporary HOME, the fake CLI), in headless GPUI windows: what one chat
//! mount writes, the next one in the window reads, across a tab switch, a
//! trip to another page, a workspace switch and a page load; the boot
//! guard's marker and "Open anyway" flag reach the next mount, which skips
//! or resumes as the React page's next load does; a second window starts
//! empty; a data source that only mounts chats the old way still does,
//! each alone in its window. macOS (the CoreText text system). One test:
//! one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::{ChatPage, LiveChat};
use claudius_app::data::{
    DataFuture, OpenTabs, OpenTabsPut, SessionSummary, ShellChange, ShellData, TabStatus,
    WorkspaceList,
};
use claudius_app::live::TransportShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::ClientEnv as _;
use claudius_client::boot_guard::{BOOT_FORCE_KEY, BOOT_MARKER_KEY};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::UnboundedReceiver;
use futures::executor::block_on;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// A data source from before U04f: it mounts chats with `open_chat` only,
/// so the shell's `open_chat_on` falls back to it.
struct OpenChatOnly(Arc<TransportShellData>);

impl ShellData for OpenChatOnly {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.0.workspaces()
    }
    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.0.select_workspace(id)
    }
    fn open_tabs(&self, ws: &str) -> DataFuture<OpenTabs> {
        self.0.open_tabs(ws)
    }
    fn put_open_tabs(&self, ws: &str, body: OpenTabsPut) -> DataFuture<()> {
        self.0.put_open_tabs(ws, body)
    }
    fn sessions(&self, ws: &str) -> DataFuture<Vec<SessionSummary>> {
        self.0.sessions(ws)
    }
    fn create_session(&self, ws: &str) -> DataFuture<String> {
        self.0.create_session(ws)
    }
    fn open_chat(&self, ws: &str, href: &str, pathname: &str) -> Option<ChatPage> {
        self.0.open_chat(ws, href, pathname)
    }
    fn has_live_chat(&self) -> bool {
        self.0.has_live_chat()
    }
    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.0.subscribe()
    }
}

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
                        c.workspace_id().to_owned(),
                        st.session_id.clone(),
                        st.ready,
                        st.replaying,
                        st.skipped_boot.clone(),
                        st.page_load,
                    )
                });
                format!(
                    "route {:?}, chat {chat:?}, storage {:?}",
                    s.state().route(),
                    s.tab_store().keys()
                )
            });
            panic!("timed out waiting for {what}: {seen}");
        }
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

/// The mounted chat once it is in `ws`, bound to a session, booted and
/// replayed, and not `old` (a mount before it).
fn mounted(shell: &Shell, ws: &str, old: Option<&LiveChat>) -> Option<(LiveChat, String)> {
    let chat = shell.live_chat()?;
    let st = chat.state();
    let id = st.session_id.clone().filter(|id| !id.is_empty())?;
    let fresh = old.is_none_or(|o| !o.ptr_eq(chat));
    (fresh && chat.workspace_id() == ws && st.ready && !st.replaying).then(|| (chat.clone(), id))
}

/// `sessionStorage.getItem(key)` inside the chat, through its env (the
/// seam the boot guard reads).
fn read_in(chat: &LiveChat, key: &'static str) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    chat.act(move |_, env| {
        let v = env.session_storage().map(|s| s.get_item(key));
        let _ = tx.send(v);
        Vec::new()
    });
    rx.recv_timeout(LIMIT)
        .expect("the chat ran the call")
        .expect("the chat has a storage")
        .expect("the storage doesn't throw")
}

/// `sessionStorage.setItem(key, value)` inside the chat.
fn write_in(chat: &LiveChat, key: &'static str, value: &'static str) {
    let (tx, rx) = std::sync::mpsc::channel();
    chat.act(move |_, env| {
        let r = env.session_storage().map(|s| s.set_item(key, value));
        let _ = tx.send(r);
        Vec::new()
    });
    rx.recv_timeout(LIMIT)
        .expect("the chat ran the call")
        .expect("the chat has a storage")
        .expect("the storage doesn't throw");
}

/// The marker `markBootAttempt` leaves for `id` on page load `load`.
fn marker(id: &str, load: f64) -> String {
    serde_json::json!({ "id": id, "at": claudius_core::now_ms(), "load": load }).to_string()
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
fn the_window_keeps_one_session_storage_across_chat_mounts() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let (w1, w2) = (w.workspaces[0].clone(), w.workspaces[1].clone());
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let mut second = app.clone();
    let mut third = app.clone();
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view({
        let data = data.clone();
        |window, cx| new_shell(data, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── the first mount boots a fresh session; what it writes is the
    // window's
    let (m1, s1) = wait(cx, &shell, "the first mount", |s| mounted(s, &w1.id, None));
    let load1 = m1.state().page_load;
    cx.read(|cx| assert!(shell.read(cx).tab_store().keys().is_empty()));
    write_in(&m1, "probe", "mount 1");
    cx.read(|cx| {
        let store = shell.read(cx).tab_store();
        assert_eq!(store.get("probe").as_deref(), Some("mount 1"));
        assert_eq!(store.keys(), ["probe"], "no boot marker left");
    });

    // ── a tab switch keeps the mount and its storage
    click(cx, "tabs-new");
    let s2 = wait(cx, &shell, "a second session bound", |s| {
        let (c, id) = mounted(s, &w1.id, None)?;
        (c.ptr_eq(&m1) && id != s1).then_some(id)
    });
    write_in(&m1, "on s2", "yes");
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| st.select_tab_by_number(1))
        })
    });
    wait(cx, &shell, "back on the first tab", |s| {
        let (c, id) = mounted(s, &w1.id, None)?;
        (c.ptr_eq(&m1) && id == s1).then_some(())
    });
    assert_eq!(read_in(&m1, "on s2").as_deref(), Some("yes"));
    world::wait_for("the strip persisted", LIMIT, || {
        let t = block_on(w.data.open_tabs(&w1.id)).ok()?;
        (t.tabs == [s1.clone(), s2.clone()] && t.active_id.as_deref() == Some(s1.as_str()))
            .then_some(())
    });

    // ── away and back: a new mount on the same page reads the first one's
    // writes. A boot of s1 this page load left unrendered doesn't skip it
    // (the guard skips only an earlier page load's).
    click(cx, "nav-nav.git");
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.state().route(), &Route::page(&w1.id, WorkspacePage::Git));
        assert!(s.live_chat().is_none(), "unmounted off the chat");
        s.tab_store().set(BOOT_MARKER_KEY, &marker(&s1, load1));
    });
    click(cx, "nav-nav.chat");
    let (m2, on) = wait(cx, &shell, "the second mount", |s| {
        mounted(s, &w1.id, Some(&m1))
    });
    assert_eq!(on, s1, "resumed, not skipped");
    assert_eq!(m2.state().page_load, load1, "the same page load");
    assert_eq!(m2.state().skipped_boot, None);
    assert_eq!(read_in(&m2, "probe").as_deref(), Some("mount 1"));
    assert_eq!(read_in(&m2, "on s2").as_deref(), Some("yes"));
    // s1 rendered: its marker went.
    wait(cx, &shell, "s1's marker cleared", |s| {
        s.tab_store().get(BOOT_MARKER_KEY).is_none().then_some(())
    });

    // ── another workspace is a page load (`select` loads the document);
    // the storage survives it
    click(cx, "ws-1");
    let (m3, _) = wait(cx, &shell, "the other workspace's mount", |s| {
        mounted(s, &w2.id, Some(&m2))
    });
    let load3 = m3.state().page_load;
    assert!(load3 > load1, "a new page load: {load3} after {load1}");
    assert_eq!(read_in(&m3, "probe").as_deref(), Some("mount 1"));

    // ── back in the first workspace, a page load later: a boot of s1 that
    // the first page load left unrendered is skipped, with the notice, for
    // a fresh session
    cx.read(|cx| {
        shell
            .read(cx)
            .tab_store()
            .set(BOOT_MARKER_KEY, &marker(&s1, load1))
    });
    click(cx, "ws-0");
    let (m4, fresh) = wait(cx, &shell, "the skipped boot", |s| {
        let (c, id) = mounted(s, &w1.id, Some(&m3))?;
        (id != s1 && c.state().skipped_boot_session().as_deref() == Some(s1.as_str()))
            .then_some((c, id))
    });
    assert_ne!(fresh, s2);
    let load4 = m4.state().page_load;
    assert!(load4 > load3, "a new page load: {load4} after {load3}");
    let skipped = m4.state().skipped_boot.clone().expect("the notice");
    assert_eq!(skipped.id, s1);
    // The fresh session's own commit leaves the skipped session's marker.
    cx.read(|cx| {
        let store = shell.read(cx).tab_store();
        assert!(store.get(BOOT_MARKER_KEY).is_some_and(|m| m.contains(&s1)));
    });

    // ── "Open anyway": the flag goes into the window's storage, the page
    // loads at the skipped session, and that mount takes the flag and
    // resumes it
    m4.act(|s, env| s.open_skipped_boot_session(env));
    let (m5, on) = wait(cx, &shell, "the forced mount", |s| {
        let (c, id) = mounted(s, &w1.id, Some(&m4))?;
        (id == s1).then_some((c, id))
    });
    assert_eq!(on, s1);
    let load5 = m5.state().page_load;
    assert!(load5 > load4, "a page load: {load5} after {load4}");
    assert_eq!(m5.state().skipped_boot, None);
    wait(cx, &shell, "the flag taken and s1's marker cleared", |s| {
        let store = s.tab_store();
        (store.get(BOOT_FORCE_KEY).is_none() && store.get(BOOT_MARKER_KEY).is_none()).then_some(())
    });
    cx.read(|cx| {
        assert_eq!(
            shell.read(cx).tab_store().keys(),
            ["probe", "on s2"],
            "only the probes left"
        );
    });
    wait(cx, &shell, "the tab idle", |s| {
        let ws = s.state().active_workspace()?;
        let views = s.state().tab_views(s.bound_state(&ws.id), 2026);
        views
            .iter()
            .any(|t| t.id == s1 && t.active && t.status == TabStatus::Idle)
            .then_some(())
    });

    // ── a second window: its own storage, empty, which its chat writes
    let (shell2, cx2) = second.add_window_view(|window, cx| new_shell(data, window, cx));
    cx2.simulate_resize(size(px(1440.), px(900.)));
    let other = wait(cx2, &shell2, "the second window's mount", |s| {
        let chat = s.live_chat()?;
        let st = chat.state();
        (st.ready && !st.replaying && st.session_id.is_some()).then(|| chat.clone())
    });
    cx2.read(|cx| {
        let s2 = shell2.read(cx);
        assert!(s2.tab_store().keys().iter().all(|k| k != "probe"));
        assert!(!s2.tab_store().ptr_eq(shell.read(cx).tab_store()));
    });
    assert_eq!(read_in(&other, "probe"), None);
    write_in(&other, "probe", "window 2");
    cx2.read(|cx| {
        let probe = |s: &Entity<Shell>| s.read(cx).tab_store().get("probe");
        assert_eq!(probe(&shell2).as_deref(), Some("window 2"));
        assert_eq!(probe(&shell).as_deref(), Some("mount 1"));
    });
    assert_eq!(read_in(&m5, "probe").as_deref(), Some("mount 1"));

    // ── a source with only `open_chat`: the chat mounts, alone in its window
    let legacy: Arc<dyn ShellData> = Arc::new(OpenChatOnly(w.data.clone()));
    let (shell3, cx3) = third.add_window_view(|window, cx| new_shell(legacy, window, cx));
    cx3.simulate_resize(size(px(1440.), px(900.)));
    let alone = wait(cx3, &shell3, "the old source's mount", |s| {
        let chat = s.live_chat()?;
        let st = chat.state();
        (st.ready && !st.replaying && st.session_id.is_some()).then(|| chat.clone())
    });
    write_in(&alone, "probe", "alone");
    assert_eq!(read_in(&alone, "probe").as_deref(), Some("alone"));
    cx3.read(|cx| assert_eq!(shell3.read(cx).tab_store().get("probe"), None));

    w.shutdown();
}
