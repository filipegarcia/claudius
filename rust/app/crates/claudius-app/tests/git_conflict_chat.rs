//! "Open Claude Code to resolve N conflicts?" in the whole shell (GF317): the
//! Git page's drawn controls over a fixture repo, the chat on a server whose
//! replies the test holds (`support/gate.rs`). It starts one new session and
//! sends it the prompt once. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/gate.rs"]
mod gate;

use std::sync::Arc;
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
use claudius_git::data::GitData;
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::{ConflictOf, Conflicts, conflict_prompt};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::UnboundedReceiver;
use gate::{Gated, LIMIT, Seen};
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const A: &str = "a177a000-0000-4000-8000-00000000000a";
const B: &str = "b177b000-0000-4000-8000-00000000000b";
/// The fixture's workspace.
const HERE: &str = "wks_3f2a9c81d0e4";
const FILE: &str = "lib/server/git.ts";

/// The fixture's shell with its chats on `server`.
struct Data {
    shell: FixtureShellData,
    server: Gated,
    rt: tokio::runtime::Runtime,
}

impl Data {
    /// `HERE`'s strip is A (active) and B, both only on disk.
    fn new(server: &Gated) -> Arc<Data> {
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
        Some(ChatPage { chat, ui })
    }

    fn has_live_chat(&self) -> bool {
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.shell.subscribe()
    }
}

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

/// Settles until `f` holds, the server working on its own threads. The
/// page's timers (the draft's 500 ms) run too.
fn wait(cx: &mut VisualTestContext, what: &str, mut f: impl FnMut(&mut VisualTestContext) -> bool) {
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

fn app() -> TestAppContext {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    app
}

/// The shell, its chat resting on A.
fn open(app: &mut TestAppContext, data: Arc<Data>) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    wait(cx, "the chat resting on A", |cx| {
        cx.read(|cx| {
            let s = shell.read(cx);
            s.live_chat()
                .and_then(|c| c.resting())
                .is_some_and(|r| r.session == A && r.transcript.is_some())
        })
    });
    (shell, cx)
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let b = cx
        .debug_bounds(s)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    settle(cx);
}

fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, page: WorkspacePage) {
    let route = Route::page(HERE, page);
    shell.update(cx, |s, cx| s.navigate(route, cx));
    settle(cx);
}

fn chat() -> WorkspacePage {
    WorkspacePage::Chat { session: None }
}

fn tab(shell: &Entity<Shell>, cx: &mut VisualTestContext, n: usize) {
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(n))
    });
    settle(cx);
}

fn bound(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let strip = shell.read(cx).state().strip(HERE)?;
        strip.bound().map(str::to_owned)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Pull,
    Merge,
    Rebase,
}

/// The Git page, a conflict from `op`, and OK to its question. The prompt.
fn conflict(shell: &Entity<Shell>, cx: &mut VisualTestContext, op: Op) -> String {
    let git = FixtureGitData::demo();
    let mut status = git.repo().status;
    status.files.clear(); // "Pull + resolve" refuses a dirty tree
    let cur = status.branch.clone().expect("the demo's branch");
    git.set_status(status);
    git.conflict_with(&[FILE]);
    let data: Arc<dyn GitData> = Arc::new(git);
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    go(shell, cx, WorkspacePage::Git);
    let item = match op {
        Op::Pull => None,
        Op::Merge => Some(format!("Merge 'main' into '{cur}'")),
        Op::Rebase => Some(format!("Rebase '{cur}' onto 'main'")),
    };
    match item {
        None => click(cx, "pull-with-claude-button"),
        Some(label) => {
            click(cx, "branch-switcher-button");
            click(cx, "branch-actions-local-main");
            let at = cx.read(|cx| {
                let git = shell.read(cx).git_screen().expect("the Git page");
                let p = git.read(cx).page().expect("its page");
                let b = p.branches.branch_for_key("local:main").unwrap().clone();
                claudius_git::branches::actions_for(&b, p.branch_label().as_deref())
                    .iter()
                    .position(|i| i.label == label)
            });
            let at = at.unwrap_or_else(|| panic!("no {label}"));
            click(cx, &format!("branch-menu-item-{at}"));
        }
    }
    // A question before the operation, if it has one, then the offer.
    for _ in 0..2 {
        let asked = cx.read(|cx| {
            let git = shell.read(cx).git_screen().expect("the Git page");
            let q = git.read(cx).page().and_then(|p| p.question.clone());
            q.expect("a question").message
        });
        click(cx, "git-question-ok");
        if asked.starts_with("Open Claude Code to resolve 1 ") {
            let from = match op {
                Op::Pull => ConflictOf::Pull,
                Op::Merge => ConflictOf::Merge("main".into()),
                Op::Rebase => ConflictOf::Rebase("current onto main".into()),
            };
            let paths = vec![FILE.to_owned()];
            return conflict_prompt(&Conflicts { from, paths }, None);
        }
    }
    panic!("{op:?}: no offer to open Claude Code");
}

/// The creates of a new session.
fn new_sessions(server: &Gated) -> Vec<Seen> {
    let mut seen = server.seen("POST", "/api/sessions");
    seen.retain(|r| r.body.get("resume").is_none_or(|v| v.is_null()));
    seen
}

/// Real time enough for a prompt that is waiting (600 ms after the session
/// binds) to go out.
fn a_while(cx: &mut VisualTestContext) {
    let t0 = Instant::now();
    wait(cx, "a while", |_| t0.elapsed().as_millis() > 1500);
}

/// One new session and one message in all, `prompt`, in that session.
fn once(server: &Gated, prompt: &str, when: &str) {
    assert_eq!(new_sessions(server).len(), 1, "{when}");
    assert_eq!(server.seen("POST", "/input").len(), 1, "{when}");
    assert_eq!(server.inputs("fresh-1"), [prompt], "{when}");
}

fn starts_one_session(op: Op) {
    let server = Gated::new();
    let mut app = app();
    // A restored tab, A, rests in the chat.
    let (shell, cx) = open(&mut app, Data::new(&server));
    let prompt = conflict(&shell, cx, op);
    wait(cx, "the prompt", |_| {
        !server.seen("POST", "/input").is_empty()
    });
    once(&server, &prompt, "sent");
    assert_eq!(bound(&shell, cx).as_deref(), Some("fresh-1"));
    let log = server.log();
    let at = |url: &str| log.iter().position(|r| r.method == "POST" && r.url == url);
    assert!(at("/api/sessions") < at("/api/sessions/fresh-1/input"));
    // Back to the Git page, forward to the chat, and by another page.
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    settle(cx);
    let on_git = cx.read(|cx| {
        matches!(
            shell.read(cx).state().route(),
            Route::Workspace { page, .. } if *page == WorkspacePage::Git
        )
    });
    assert!(on_git, "Back is the Git page");
    a_while(cx);
    once(&server, &prompt, "Back");
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.forward()));
    a_while(cx);
    once(&server, &prompt, "Forward");
    go(&shell, cx, WorkspacePage::Git);
    go(&shell, cx, chat());
    a_while(cx);
    once(&server, &prompt, "a return");
}

#[test]
fn a_pull_conflict_starts_one_session_with_its_prompt() {
    starts_one_session(Op::Pull);
}

#[test]
fn a_merge_conflict_starts_one_session_with_its_prompt() {
    starts_one_session(Op::Merge);
}

#[test]
fn a_rebase_conflict_starts_one_session_with_its_prompt() {
    starts_one_session(Op::Rebase);
}

/// Another tab picked, or the page left, before the new session is there or
/// before its prompt went out: the prompt still goes to that session, once,
/// and to no other.
#[test]
fn the_prompt_goes_to_its_own_session_whatever_is_open() {
    for held in [true, false] {
        for to_tab in [true, false] {
            let what = format!("create held: {held}, to a tab: {to_tab}");
            let server = Gated::new();
            let create = held.then(|| {
                server.hold(|r| {
                    r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].is_null()
                })
            });
            let mut app = app();
            let (shell, cx) = open(&mut app, Data::new(&server));
            let prompt = conflict(&shell, cx, Op::Merge);
            wait(cx, "the create", |cx| {
                let there = held || bound(&shell, cx).as_deref() == Some("fresh-1");
                there && !new_sessions(&server).is_empty()
            });
            if to_tab {
                tab(&shell, cx, 2);
                wait(cx, "B", |cx| bound(&shell, cx).as_deref() == Some(B));
            } else {
                go(&shell, cx, WorkspacePage::Git);
            }
            if let Some(c) = create {
                c.open();
            }
            a_while(cx);
            assert_eq!(server.inputs(B), [""; 0], "{what}");
            assert_eq!(server.inputs(A), [""; 0], "{what}");
            once(&server, &prompt, &what);
            if to_tab {
                // GF481: it has its tab, and the one shown stays.
                let (tabs, active) = cx.read(|cx| {
                    let strip = shell.read(cx).state().strip(HERE).unwrap();
                    (strip.tabs().to_vec(), strip.active().map(str::to_owned))
                });
                let fresh = tabs.iter().filter(|t| *t == "fresh-1").count();
                assert_eq!((fresh, active.as_deref()), (1, Some(B)), "{what}");
            }
        }
    }
}

/// GF518: the prompt's request gets no reply: it is in the new session's
/// message box, and its draft.
#[test]
fn a_prompt_with_no_reply_is_in_the_message_box() {
    let server = Gated::new();
    server.answer(|r| (r.url.ends_with("/input")).then(|| (gate::CUT, serde_json::Value::Null)));
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let prompt = conflict(&shell, cx, Op::Merge);
    wait(cx, "the prompt in the box", |cx| {
        cx.read(|cx| {
            let Some(c) = shell.read(cx).composer() else {
                return false;
            };
            let m = c.read(cx).model();
            m.session_id() == Some("fresh-1") && m.value() == prompt
        })
    });
    wait(cx, "its draft", |_| {
        let puts = server.seen("PUT", "/api/sessions/fresh-1/prompt-draft");
        puts.iter().any(|r| r.body["text"] == prompt.as_str())
    });
    once(&server, &prompt, "cut");
}

/// The boot is the Git page's own: `open_url` goes to the plain chat.
#[test]
fn open_url_opens_the_plain_chat() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    go(&shell, cx, WorkspacePage::Git);
    shell.update(cx, |s, cx| s.open_url("/?new=1&prompt=hello", cx));
    a_while(cx);
    assert_eq!(server.seen("POST", "/input"), []);
    assert_eq!(new_sessions(&server), []);
}
