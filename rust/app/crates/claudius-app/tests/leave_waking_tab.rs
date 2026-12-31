//! Leaving a restored tab before it woke, in the whole shell (GF176 to
//! GF179, GF184): headless GPUI windows over the fixture's workspaces, the
//! chat on a server whose replies the test holds (`support/gate.rs`). What
//! was sent in the tab comes back in its draft. macOS (the CoreText text
//! system).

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
use claudius_composer::model::Incoming;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::UnboundedReceiver;
use gate::{Gated, LIMIT};
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const A: &str = "a177a000-0000-4000-8000-00000000000a";
const B: &str = "b177b000-0000-4000-8000-00000000000b";
/// The fixture's workspaces.
const HERE: &str = "wks_3f2a9c81d0e4";
const THERE: &str = "wks_7b41e05c92aa";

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

/// Room for what must not happen.
fn a_moment(cx: &mut VisualTestContext) {
    let t0 = Instant::now();
    wait(cx, "a moment", |_| t0.elapsed().as_millis() > 300);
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
fn box_of(s: &Shell, cx: &gpui::App) -> (Option<String>, String, usize) {
    let Some(c) = s.composer() else {
        return (None, String::new(), 0);
    };
    let m = c.read(cx).model();
    let id = m.session_id().map(str::to_owned);
    (id, m.value().to_owned(), m.images().len())
}

fn type_in(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
}

fn submit(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    settle(cx);
}

fn chat_page(ws: &str) -> Route {
    Route::page(ws, WorkspacePage::Chat { session: None })
}

fn tab(shell: &Entity<Shell>, cx: &mut VisualTestContext, n: usize) {
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab_by_number(n))
    });
    settle(cx);
}

fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, route: Route) {
    shell.update(cx, |s, cx| s.navigate(route, cx));
    settle(cx);
}

/// GF177 (and GF176's "+"): a message with an image sent in a waking tab,
/// and what was typed after it, are back in the tab's box when the user
/// returns, whichever way they left; no session got the message.
#[test]
fn a_message_sent_in_a_waking_tab_is_there_on_return() {
    type Leave = fn(&Entity<Shell>, &mut VisualTestContext);
    let ways: [(&str, Leave); 4] = [
        ("+", |shell, cx| {
            shell.update(cx, |s, _| s.live_chat().unwrap().start_fresh());
            settle(cx);
        }),
        ("another tab", |shell, cx| tab(shell, cx, 2)),
        ("another page", |shell, cx| {
            go(shell, cx, Route::page(HERE, WorkspacePage::Git));
        }),
        ("another workspace", |shell, cx| {
            go(shell, cx, chat_page(THERE));
        }),
    ];
    for (way, leave) in ways {
        let server = Gated::new();
        let wake = server.hold_wake(A);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "look at ");
        let c = cx.read(|cx| shell.read(cx).composer().unwrap());
        c.update_in(cx, |v, window, cx| {
            let image = Incoming::Image {
                path: None,
                name: "a.png".into(),
                media_type: "image/png".into(),
                size: 3,
                data: Some("AAAA".into()),
            };
            v.ingest(vec![image], window, cx);
        });
        submit(&shell, cx);
        wait(cx, "the wake", |_| {
            !server.seen("POST", "/api/sessions").is_empty()
        });
        type_in(&shell, cx, "and then");
        leave(&shell, cx);
        wait(cx, "the message in A's draft", |_| {
            server.draft(A)["images"]
                .as_array()
                .is_some_and(|i| i.len() == 1)
        });
        wake.open();
        a_moment(cx);
        let draft = server.draft(A);
        assert_eq!(draft["text"], "and then\nlook at [Image #1] ", "{way}");
        assert_eq!(draft["images"][0]["data"], "AAAA", "{way}");
        assert_eq!(server.seen("POST", "/input"), [], "{way}");
        // Back on A.
        go(&shell, cx, chat_page(HERE));
        tab(&shell, cx, 1);
        wait(cx, "the message in A's box", |cx| {
            let (id, text, images) = cx.read(|cx| box_of(shell.read(cx), cx));
            id.as_deref() == Some(A) && text == "and then\nlook at [Image #1] " && images == 1
        });
        assert_eq!(server.seen("POST", "/input"), [], "{way}");
    }
}

/// GF179, the banner's own goal: its first message goes to the session it
/// was set on though the page was left meanwhile, and nowhere after a move
/// to another session.
#[test]
fn the_goal_banners_message_outlives_the_page() {
    for (left, sent) in [(true, 1), (false, 0)] {
        let server = Gated::new();
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "hi");
        submit(&shell, cx);
        wait(cx, "A awake", |cx| {
            let goal = cx.read(|cx| shell.read(cx).goal_view());
            server.inputs(A) == ["hi"]
                && goal.is_some()
                && cx.read(|cx| {
                    let st = shell.read(cx).live_chat().unwrap().state();
                    st.session_id.as_deref() == Some(A) && !st.replaying
                })
        });
        let held = server.hold(|r| r.url.ends_with("/goal"));
        let goal = cx.read(|cx| shell.read(cx).goal_view().unwrap());
        goal.update_in(cx, |g, window, cx| {
            g.open_editor(window, cx);
            g.set_draft("ship it", window, cx);
            g.submit(cx);
        });
        wait(cx, "the goal", |_| !server.seen("POST", "/goal").is_empty());
        if left {
            go(&shell, cx, Route::page(HERE, WorkspacePage::Git));
        } else {
            tab(&shell, cx, 2);
        }
        held.open();
        a_moment(cx);
        let goals = server.inputs(A).iter().filter(|t| *t == "ship it").count();
        assert_eq!(goals, sent, "left: {left}");
        assert_eq!(server.inputs(B), [""; 0]);
    }
}

/// GF184: Reopen works on a resting tab, and its answers wake the tab and
/// arrive once; left before that, they are in the tab's draft.
#[test]
fn a_reopened_questions_answers_wake_the_tab() {
    for leave in [false, true] {
        let server = Gated::new();
        let question = json!({"questions": [{
            "question": "Which colour?", "header": "Colour", "multiSelect": false,
            "options": [{"label": "Red", "description": "warm"}, {"label": "Blue", "description": "cold"}],
        }]});
        let messages = json!({"messages": [{
            "type": "assistant", "uuid": "m1", "timestamp": "2026-10-01T10:00:00.000Z",
            "message": {"id": "msg_1", "role": "assistant", "content": [
                {"type": "tool_use", "id": "toolu_1", "name": "AskUserQuestion", "input": question},
            ]},
        }]});
        server.answer(move |r| {
            (r.url == format!("/api/sessions/transcript/{A}")).then(|| (200, messages.clone()))
        });
        let wake = server.hold_wake(A);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        click(cx, "tool-call-answer-pill");
        assert!(
            cx.debug_bounds("ask-user-question").is_some(),
            "the question shows on the resting tab"
        );
        a_moment(cx);
        assert_eq!(server.seen("POST", "/api/sessions"), [], "nothing woke yet");
        click(cx, "ask-option-0");
        if cx.debug_bounds("ask-submit").is_some() {
            click(cx, "ask-submit");
        }
        wait(cx, "the wake", |_| {
            !server.seen("POST", "/api/sessions").is_empty()
        });
        if leave {
            tab(&shell, cx, 2);
        }
        wake.open();
        a_moment(cx);
        let sent = server.inputs(A);
        let draft = server.draft(A)["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let kept: Vec<String> = if leave {
            vec![draft.clone()]
        } else {
            sent.clone()
        };
        assert_eq!(kept.len(), 1, "{sent:?} {draft:?}");
        assert!(kept[0].contains("Red"), "{kept:?}");
        assert_eq!(sent.len(), usize::from(!leave), "{sent:?}");
        assert_eq!(draft.is_empty(), !leave, "{draft:?}");
        assert_eq!(server.inputs(B), [""; 0]);
    }
}

/// A message that did go out, refused once its page is gone: it is in the
/// session's draft, and in the box on return.
#[test]
fn a_refusal_after_the_page_is_gone_brings_the_message_back() {
    let server = Gated::new();
    server.answer(|r| r.url.ends_with("/input").then(|| (500, json!({}))));
    let held = server.hold(|r| r.url.ends_with("/input"));
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "keep me");
    submit(&shell, cx);
    wait(cx, "the message", |_| server.inputs(A) == ["keep me"]);
    go(&shell, cx, Route::page(HERE, WorkspacePage::Git));
    a_moment(cx);
    assert_eq!(server.draft(A)["text"], "", "its answer is still out");
    held.open();
    wait(cx, "the message in A's draft", |_| {
        server.draft(A)["text"] == "keep me"
    });
    go(&shell, cx, chat_page(HERE));
    wait(cx, "the message in A's box", |cx| {
        let (id, text, _) = cx.read(|cx| box_of(shell.read(cx), cx));
        id.as_deref() == Some(A) && text == "keep me"
    });
}

/// Left while it woke and woken again on return, a tab whose session comes
/// back under another id: the strip moves to that session.
#[test]
fn the_strip_follows_a_tab_left_while_it_woke() {
    const C: &str = "c176c000-0000-4000-8000-00000000000c";
    let server = Gated::new();
    server.answer(|r| {
        (r.url == "/api/sessions" && r.body["resume"] == A).then(|| (200, json!({ "id": C })))
    });
    let wake = server.hold_wake(A);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let bound = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let strip = shell.read(cx).state().strip(HERE)?;
            strip.bound().map(str::to_owned)
        })
    };
    type_in(&shell, cx, "x");
    submit(&shell, cx);
    wait(cx, "the wake", |_| {
        server.seen("POST", "/api/sessions").len() == 1
    });
    tab(&shell, cx, 2);
    assert_eq!(bound(&shell, cx).as_deref(), Some(B));
    tab(&shell, cx, 1);
    assert_eq!(bound(&shell, cx).as_deref(), Some(A));
    wait(cx, "the message in A's box", |cx| {
        cx.read(|cx| box_of(shell.read(cx), cx)).1 == "x"
    });
    submit(&shell, cx);
    wake.open();
    wait(cx, "the strip on C", |cx| {
        bound(&shell, cx).as_deref() == Some(C)
    });
}
