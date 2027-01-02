//! The strip and the chat agree again after the chat left its tab (GF326,
//! GF392), and a tab another process owns is left alone (GF29). The whole
//! shell over a held server. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use claudius_app::chat_surface_banners::SurfaceBannerAct;
use claudius_app::data::ShellData as _;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use gpui::{Entity, VisualTestContext};
use resting_shell::gate::Gated;
use resting_shell::*;
use serde_json::json;

fn strip(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Vec<String>, Option<String>) {
    cx.read(|cx| {
        let strip = shell.read(cx).state().strip(HERE).unwrap();
        (strip.tabs().to_vec(), strip.active().map(str::to_owned))
    })
}

fn live_on(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> bool {
    cx.read(|cx| {
        let s = shell.read(cx);
        let on = s.live_chat().is_some_and(|c| {
            let snap = c.snapshot();
            snap.resting.is_none()
                && !snap.is_waking()
                && snap.state.ready
                && snap.state.session_id.as_deref() == Some(id)
        });
        on && box_of(s, cx).0.as_deref() == Some(id)
    })
}

/// The server holds A live.
fn holds_a(server: &Gated) {
    let list = FixtureShellData::builtin().snapshot().workspaces.workspaces;
    let root = list.into_iter().find(|w| w.id == HERE).unwrap().root_path;
    server.answer(move |r| {
        let list = r.method == "GET" && r.url.split('?').next() == Some("/api/sessions");
        list.then(|| (200, json!([{"id": A, "status": "idle", "cwd": root}])))
    });
}

fn awake_on_a(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    type_in(shell, cx, "hello");
    submit(shell, cx);
    wait(cx, "A awake", |cx| live_on(shell, cx, A));
}

fn close_every_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for id in [B, A] {
        shell.update(cx, |s, cx| s.close_tab_routed(id, cx));
        settle(cx);
    }
    // The chat stays mounted on A, whose tab doesn't come back by itself.
    a_moment(cx);
    assert_eq!(strip(shell, cx), (vec![], None));
    assert!(cx.debug_bounds("chat-empty").is_some());
}

fn a_is_back(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    wait(cx, "A on screen", |cx| {
        live_on(shell, cx, A) && cx.debug_bounds("chat-empty").is_none()
    });
    assert_eq!(strip(shell, cx), (vec![A.to_owned()], Some(A.to_owned())));
}

/// GF326: the tab is back, active, drawn and saved.
#[test]
fn the_conversation_closed_last_opens_again() {
    type Way = fn(&Entity<Shell>, &mut VisualTestContext);
    let ways: [(&str, Way); 4] = [
        ("from another page", |shell, cx| {
            close_every_tab(shell, cx);
            go(shell, cx, Route::page(HERE, WorkspacePage::Sessions));
            let session = Some(A.to_owned());
            go(
                shell,
                cx,
                Route::page(HERE, WorkspacePage::Chat { session }),
            );
        }),
        ("with the chat on it", |shell, cx| {
            close_every_tab(shell, cx);
            shell.update(cx, |s, cx| s.select_tab_routed(A, cx));
        }),
        ("closed with all, by a link", |shell, cx| {
            shell.update(cx, |s, cx| {
                s.update_state(cx, |st| st.close_all_confirmed(HERE))
            });
            settle(cx);
            assert_eq!(strip(shell, cx), (vec![], None));
            link(shell, cx);
        }),
        ("from a window of its own", |shell, cx| {
            shell.update(cx, |s, cx| s.close_tab_routed(B, cx));
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| assert!(s.pop_out_session(A, window, cx)));
            });
            settle(cx);
            assert_eq!(strip(shell, cx), (vec![], None));
            let own = cx.read(|cx| shell.read(cx).detached_window(A).unwrap().clone());
            own.window
                .update(cx, |_, window, cx| {
                    own.view.update(cx, |v, cx| v.dock_back(window, cx))
                })
                .unwrap();
        }),
    ];
    for (way, reopen) in ways {
        let server = Gated::new();
        holds_a(&server);
        let mut app = app();
        let data = Data::new(&server);
        let (shell, cx) = open(&mut app, data.clone());
        awake_on_a(&shell, cx);
        reopen(&shell, cx);
        a_is_back(&shell, cx);
        let saved = futures::executor::block_on(data.shell.open_tabs(HERE)).unwrap();
        assert_eq!(saved.tabs, [A], "{way}");
        assert_eq!(saved.active_id.as_deref(), Some(A), "{way}");
    }
}

fn link(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let url = format!("claudius://workspace/{HERE}?session={A}");
    shell.update(cx, |s, cx| s.open_deep_links(vec![url], cx));
    settle(cx);
}

/// A tab picked before a page mounts doesn't take that page's session.
#[test]
fn a_mount_goes_to_its_own_session_whatever_was_picked_before() {
    let server = Gated::new();
    holds_a(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    awake_on_a(&shell, cx);
    tab(&shell, cx, 1);
    let before = resumes_of_a(&server);
    go(&shell, cx, Route::page(HERE, WorkspacePage::Sessions));
    let session = Some(B.to_owned());
    go(
        &shell,
        cx,
        Route::page(HERE, WorkspacePage::Chat { session }),
    );
    wait(cx, "B", |cx| live_on(&shell, cx, B));
    a_moment(cx);
    assert!(live_on(&shell, cx, B));
    assert_eq!(resumes_of_a(&server), before);
}

fn resumes_of_a(server: &Gated) -> usize {
    let starts = server.seen("POST", "/api/sessions");
    starts.iter().filter(|r| r.body["resume"] == A).count()
}

/// The ways back to A.
fn back_to_a(shell: &Entity<Shell>, cx: &mut VisualTestContext, way: &str) {
    match way {
        "key" => tab(shell, cx, 1),
        "link" => link(shell, cx),
        _ => click(cx, "tab-0"),
    }
}

const WAYS: [&str; 3] = ["click", "key", "link"];

/// GF392: "+", then back to the tab before the new chat starts.
#[test]
fn the_tab_before_the_new_chat_answers() {
    for way in WAYS {
        let server = Gated::new();
        holds_a(&server);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        awake_on_a(&shell, cx);
        let before = resumes_of_a(&server);
        let gate = server
            .hold(|r| r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].is_null());
        click(cx, "tabs-new");
        wait(cx, "the new chat asked for", |cx| {
            server.seen("POST", "/api/sessions").len() == before + 1 && !live_on(&shell, cx, A)
        });
        back_to_a(&shell, cx, way);
        wait(cx, "A again", |cx| live_on(&shell, cx, A));
        gate.open();
        a_moment(cx);
        assert!(live_on(&shell, cx, A), "{way}: the late answer moved it");
        assert_eq!(strip(&shell, cx).1.as_deref(), Some(A));
        assert_eq!(resumes_of_a(&server), before + 1, "{way}");
    }
}

fn no_new_chat(server: &Gated) {
    server.answer(|r| {
        let fresh = r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].is_null();
        fresh.then(|| (500, json!({"error": "no claude here"})))
    });
}

fn the_error(cx: &mut VisualTestContext) {
    wait(cx, "the error", |cx| {
        cx.debug_bounds("session-error").is_some()
    });
}

/// GF392: the same after a start that failed, with one resume however often
/// it is clicked.
#[test]
fn the_tab_before_a_failed_new_chat_answers() {
    for way in WAYS {
        let server = Gated::new();
        holds_a(&server);
        no_new_chat(&server);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        awake_on_a(&shell, cx);
        click(cx, "tabs-new");
        the_error(cx);
        let before = resumes_of_a(&server);
        let gate = server.hold_wake(A);
        back_to_a(&shell, cx, way);
        if way != "link" {
            wait(cx, "the resume", |_| resumes_of_a(&server) == before + 1);
            tab(&shell, cx, 1);
        }
        gate.open();
        wait(cx, "A again", |cx| live_on(&shell, cx, A));
        a_moment(cx);
        assert!(cx.debug_bounds("session-error").is_none(), "{way}");
        assert_eq!(resumes_of_a(&server), before + 1, "{way}");
    }
}

/// GF326: the header's Clear drops the tab; if the new chat fails, the old
/// one can be opened again.
#[test]
fn a_cleared_conversation_opens_again_when_the_new_chat_fails() {
    let server = Gated::new();
    holds_a(&server);
    no_new_chat(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    awake_on_a(&shell, cx);
    shell.update(cx, |s, cx| s.close_tab_routed(B, cx));
    shell.update_in(cx, |s, window, cx| s.clear_confirmed(window, cx));
    the_error(cx);
    assert_eq!(strip(&shell, cx), (vec![], None));
    shell.update(cx, |s, cx| s.select_tab_routed(A, cx));
    a_is_back(&shell, cx);
}

/// GF29: no poll that would resume a session another process owns; they
/// start with "Take over".
#[test]
fn a_tab_another_process_owns_is_not_polled() {
    let server = Gated::new();
    server.answer(|r| {
        let wake = r.url == "/api/sessions" && r.body["resume"] == A;
        (wake && r.body["takeover"] != true).then(|| {
            let owner = json!({"pid": 7, "host": "elsewhere", "takenAt": 1});
            (409, json!({"error": "owned", "owner": owner}))
        })
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "x");
    submit(&shell, cx);
    wait(cx, "the owner", |cx| {
        let chat = cx.read(|cx| shell.read(cx).live_chat().unwrap().state());
        chat.resting() && chat.is_owned_elsewhere()
    });
    let polls = |server: &Gated| {
        server
            .seen("GET", &format!("{A}/context?detail=summary"))
            .len()
    };
    for _ in 0..60 {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        settle(cx);
    }
    a_moment(cx);
    assert_eq!(polls(&server), 0);
    shell.update(cx, |s, cx| {
        s.surface_banner_act(SurfaceBannerAct::TakeOver, cx);
    });
    wait(cx, "the polls again", |_| polls(&server) > 0);
}

/// GF329: the only tab, popped out, is its window's alone: the main one
/// neither mounts it again nor starts a chat by itself. Coming back to the
/// chat later starts a new one.
#[test]
fn popping_out_the_only_tab_leaves_it_to_its_window() {
    let server = Gated::new();
    holds_a(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    awake_on_a(&shell, cx);
    shell.update(cx, |s, cx| s.close_tab_routed(B, cx));
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(s.pop_out_session(A, window, cx)));
    });
    let own = cx.read(|cx| shell.read(cx).detached_window(A).unwrap().clone());
    a_moment(cx);
    let fresh = || {
        let starts = server.seen("POST", "/api/sessions");
        starts.iter().filter(|r| r.body["resume"].is_null()).count()
    };
    let nothing = |cx: &mut VisualTestContext, when: &str| {
        a_moment(cx);
        assert!(cx.read(|cx| shell.read(cx).live_chat().is_none()), "{when}");
        assert!(cx.debug_bounds("chat-new-session").is_some(), "{when}");
        assert_eq!((strip(&shell, cx), fresh()), ((vec![], None), 0), "{when}");
        assert!(cx.read(|cx| own.view.read(cx).holds_write_lock()), "{when}");
    };
    nothing(cx, "popped out");
    cx.update(|window, _| window.activate_window());
    shell.update(cx, |s, cx| s.update_state(cx, |_| Vec::new()));
    nothing(cx, "back in the main window");

    go(&shell, cx, Route::page(HERE, WorkspacePage::Sessions));
    go(
        &shell,
        cx,
        Route::page(HERE, WorkspacePage::Chat { session: None }),
    );
    wait(cx, "a new chat", |_| fresh() == 1);
    a_moment(cx);
    assert!(!live_on(&shell, cx, A));
    assert!(cx.read(|cx| own.view.read(cx).holds_write_lock()));
}

/// GF329: the page the only tab left starts a chat when asked to.
#[test]
fn a_new_session_after_popping_out_the_only_tab() {
    let server = Gated::new();
    holds_a(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    awake_on_a(&shell, cx);
    shell.update(cx, |s, cx| s.close_tab_routed(B, cx));
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(s.pop_out_session(A, window, cx)));
    });
    let own = cx.read(|cx| shell.read(cx).detached_window(A).unwrap().clone());
    a_moment(cx);
    click(cx, "chat-new-session");
    wait(cx, "a chat on the new tab", |cx| {
        let tabs = strip(&shell, cx).0;
        tabs.len() == 1 && tabs[0] != A && live_on(&shell, cx, &tabs[0])
    });
    a_moment(cx);
    let starts = server.seen("POST", "/api/sessions");
    let fresh = starts.iter().filter(|r| r.body["resume"].is_null()).count();
    assert_eq!(fresh, 1);
    assert!(cx.read(|cx| own.view.read(cx).holds_write_lock()));
}
