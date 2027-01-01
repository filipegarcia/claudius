//! The whole shell, its chat resting on a restored tab, over a server whose
//! replies the test holds (`gate.rs`): headless GPUI windows, the fixture's
//! workspaces.

#![allow(dead_code)]

#[path = "gate.rs"]
pub mod gate;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use claudius_app::chat::{ChatPage, LiveChat};
use claudius_app::data::{
    DataFuture, IconImage, OpenTabs, OpenTabsPut, SessionSummary, ShellChange, ShellData,
    WorkspaceList,
};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_app::tab_store::TabPage;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
pub use gate::{Gated, LIMIT};
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

pub const A: &str = "a177a000-0000-4000-8000-00000000000a";
pub const B: &str = "b177b000-0000-4000-8000-00000000000b";
/// The fixture's workspaces.
pub const HERE: &str = "wks_3f2a9c81d0e4";
pub const THERE: &str = "wks_7b41e05c92aa";

/// The fixture's shell with its chats on `server`.
pub struct Data {
    pub shell: FixtureShellData,
    pub server: Gated,
    pub rt: tokio::runtime::Runtime,
    /// Who hears that a resting chat's session list changed.
    lists: Arc<Mutex<Vec<UnboundedSender<ShellChange>>>>,
}

impl Data {
    /// `HERE`'s strip is A (active) and B, both only on disk.
    pub fn new(server: &Gated) -> Arc<Data> {
        let mut fixture = FixtureShellData::builtin().snapshot();
        fixture.sessions.clear();
        fixture.open_tabs.clear();
        let strip = OpenTabs {
            tabs: vec![A.into(), B.into()],
            active_id: Some(A.into()),
            ..OpenTabs::default()
        };
        fixture.open_tabs.insert(HERE.into(), strip);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        Arc::new(Data {
            shell: FixtureShellData::new(fixture),
            server: server.clone(),
            rt,
            lists: Arc::default(),
        })
    }
}

impl ShellData for Data {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.shell.workspaces()
    }

    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.shell.select_workspace(id)
    }

    fn open_tabs(&self, workspace_id: &str) -> DataFuture<OpenTabs> {
        self.shell.open_tabs(workspace_id)
    }

    fn put_open_tabs(&self, workspace_id: &str, body: OpenTabsPut) -> DataFuture<()> {
        self.shell.put_open_tabs(workspace_id, body)
    }

    fn sessions(&self, workspace_id: &str) -> DataFuture<Vec<SessionSummary>> {
        self.shell.sessions(workspace_id)
    }

    fn create_session(&self, workspace_id: &str) -> DataFuture<String> {
        self.shell.create_session(workspace_id)
    }

    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        self.shell.workspace_icon(id)
    }

    fn open_chat_on(
        &self,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
    ) -> Option<ChatPage> {
        let server = Arc::new(self.server.clone());
        let rt = self.rt.handle();
        let (chat, ui) = LiveChat::spawn_on(rt, server, workspace_id, href, pathname, page);
        Some(ChatPage { chat, ui })
    }

    fn open_resting_chat(
        &self,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> Option<ChatPage> {
        let server = Arc::new(self.server.clone());
        let rt = self.rt.handle();
        let (chat, ui) =
            LiveChat::spawn_resting(rt, server, workspace_id, href, pathname, page, session);
        let (lists, workspace_id) = (self.lists.clone(), workspace_id.to_owned());
        rt.spawn(claudius_app::live::watch_sessions(&chat, move || {
            for tx in lists.lock().unwrap().iter() {
                let workspace_id = workspace_id.clone();
                let _ = tx.unbounded_send(ShellChange::Sessions { workspace_id });
            }
        }));
        Some(ChatPage { chat, ui })
    }

    fn has_live_chat(&self) -> bool {
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        let (tx, rx) = unbounded();
        self.lists.lock().unwrap().push(tx);
        rx
    }
}

pub fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// Settles until `f` holds, the server working on its own threads. The
/// page's timers (the draft's 500 ms) run too.
pub fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if f(cx) {
            return;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Room for what must not happen.
pub fn a_moment(cx: &mut VisualTestContext) {
    let t0 = Instant::now();
    wait(cx, "a moment", |_| t0.elapsed().as_millis() > 300);
}

pub fn app() -> TestAppContext {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    app
}

/// The shell, its chat resting on A.
pub fn open(app: &mut TestAppContext, data: Arc<Data>) -> (Entity<Shell>, &mut VisualTestContext) {
    open_stored(app, data, LocalStore::in_memory())
}

/// [`open`] with what an earlier run saved.
pub fn open_stored(
    app: &mut TestAppContext,
    data: Arc<Data>,
    store: LocalStore,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    wait(cx, "the chat resting on A", |cx| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let on_a = s
                .live_chat()
                .and_then(|c| c.resting())
                .is_some_and(|r| r.session == A && r.transcript.is_some());
            on_a && box_of(s, cx).0.as_deref() == Some(A)
        })
    });
    (shell, cx)
}

/// The composer's session, text and number of images.
pub fn box_of(s: &Shell, cx: &gpui::App) -> (Option<String>, String, usize) {
    let Some(c) = s.composer() else {
        return (None, String::new(), 0);
    };
    let m = c.read(cx).model();
    let id = m.session_id().map(str::to_owned);
    (id, m.value().to_owned(), m.images().len())
}

pub fn type_in(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
}

pub fn submit(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

pub fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    settle(cx);
}

pub fn chat_page(ws: &str) -> Route {
    Route::page(ws, WorkspacePage::Chat { session: None })
}

pub fn tab(shell: &Entity<Shell>, cx: &mut VisualTestContext, n: usize) {
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(n))
    });
    settle(cx);
}

pub fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, route: Route) {
    shell.update(cx, |s, cx| s.navigate(route, cx));
    settle(cx);
}
