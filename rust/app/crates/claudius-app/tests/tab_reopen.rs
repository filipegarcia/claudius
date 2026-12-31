//! The strip and the chat agree again after the chat left its tab (GF326,
//! GF392), and a tab another process owns is left alone (GF29). The whole
//! shell over a held server. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use claudius_app::chat_surface_banners::SurfaceBannerAct;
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
    server.answer(|r| {
        let list = r.method == "GET" && r.url.split('?').next() == Some("/api/sessions");
        list.then(|| (200, json!([{"id": A, "status": "idle"}])))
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

/// GF326.
#[test]
fn the_conversation_closed_last_opens_again() {
    // From a page that isn't the chat.
    let server = Gated::new();
    holds_a(&server);
    let mut first = app();
    let (shell, cx) = open(&mut first, Data::new(&server));
    awake_on_a(&shell, cx);
    close_every_tab(&shell, cx);
    go(&shell, cx, Route::page(HERE, WorkspacePage::Sessions));
    let session = Some(A.to_owned());
    go(
        &shell,
        cx,
        Route::page(HERE, WorkspacePage::Chat { session }),
    );
    a_is_back(&shell, cx);

    // With the chat still on it.
    let server = Gated::new();
    holds_a(&server);
    let mut second = app();
    let (shell, cx) = open(&mut second, Data::new(&server));
    awake_on_a(&shell, cx);
    close_every_tab(&shell, cx);
    shell.update(cx, |s, cx| s.select_tab_routed(A, cx));
    a_is_back(&shell, cx);
}

fn resumes_of_a(server: &Gated) -> usize {
    let starts = server.seen("POST", "/api/sessions");
    starts.iter().filter(|r| r.body["resume"] == A).count()
}

/// GF392: "+", then back to the tab before the new chat starts.
#[test]
fn the_tab_before_the_new_chat_answers_a_click() {
    for by_key in [false, true] {
        let server = Gated::new();
        holds_a(&server);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        awake_on_a(&shell, cx);
        let gate = server
            .hold(|r| r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].is_null());
        click(cx, "tabs-new");
        wait(cx, "the new chat asked for", |cx| {
            server.seen("POST", "/api/sessions").len() == 2 && !live_on(&shell, cx, A)
        });
        if by_key {
            tab(&shell, cx, 1);
        } else {
            click(cx, "tab-0");
        }
        wait(cx, "A again", |cx| live_on(&shell, cx, A));
        gate.open();
        a_moment(cx);
        assert!(live_on(&shell, cx, A), "the late answer moved the chat");
        assert_eq!(strip(&shell, cx).1.as_deref(), Some(A));
    }
}

/// GF392: the same after a start that failed.
#[test]
fn the_tab_before_a_failed_new_chat_answers_a_click() {
    let server = Gated::new();
    holds_a(&server);
    server.answer(|r| {
        let fresh = r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].is_null();
        fresh.then(|| (500, json!({"error": "no claude here"})))
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    awake_on_a(&shell, cx);
    click(cx, "tabs-new");
    wait(cx, "the error", |cx| {
        cx.debug_bounds("session-error").is_some()
    });
    let before = resumes_of_a(&server);
    click(cx, "tab-0");
    wait(cx, "A again", |cx| live_on(&shell, cx, A));
    a_moment(cx);
    assert!(cx.debug_bounds("session-error").is_none());
    assert_eq!(resumes_of_a(&server), before + 1);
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
