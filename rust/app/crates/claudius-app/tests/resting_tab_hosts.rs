//! The page around a restored tab that isn't awake (GF301 to GF308, GF286,
//! GF287): the status line, the rail, the overlays, the banners and the
//! links read the tab's picture, and only what needs its session wakes it,
//! once. The whole shell over a held server. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::Arc;

use claudius_app::chat_surface_banners::SurfaceBannerAct;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_chat::view::RowAction;
use claudius_client::state::ChatState;
use claudius_git::data::TransportGitData;
use claudius_overlays::{OverlaySources, RenameEvent, TransportOverlayData};
use claudius_status::view::Popup;
use gpui::{Entity, VisualTestContext};
use resting_shell::gate::Gated;
use resting_shell::*;
use serde_json::{Value, json};

const TITLE: &str = "What the parser does";

/// A server whose sessions have a prompt and an answer on disk, and resume
/// in `mode`.
fn server(mode: Option<&'static str>) -> Gated {
    let server = Gated::new();
    let messages = json!({"messages": [
        {"type": "user", "uuid": "u1", "timestamp": "2026-10-01T10:00:00.000Z",
         "message": {"role": "user", "content": "what does the parser do"}},
        {"type": "assistant", "uuid": "m1", "timestamp": "2026-10-01T10:00:01.000Z",
         "message": {"id": "msg_1", "role": "assistant", "model": "claude-opus-5-6",
                     "content": [{"type": "text", "text": "It reads the tokens."}]}},
    ]});
    server.answer(move |r| {
        if r.url.starts_with("/api/sessions/transcript/") {
            return Some((200, messages.clone()));
        }
        if r.url.ends_with("/mode?resume=1") {
            return Some(match mode {
                Some(m) => (200, json!({ "mode": m })),
                None => (404, json!({"error": "session not found"})),
            });
        }
        None
    });
    server
}

/// The sessions resumed, and the ones made fresh (`None`), in order.
fn starts(server: &Gated) -> Vec<Option<String>> {
    server
        .seen("POST", "/api/sessions")
        .iter()
        .map(|r| r.body["resume"].as_str().map(str::to_owned))
        .collect()
}

fn resumed(id: &str) -> Option<String> {
    Some(id.to_owned())
}

/// The requests the real server resumes a session for.
fn resuming(server: &Gated) -> Vec<String> {
    let urls = server.log().into_iter().map(|r| r.url);
    urls.filter(|u| {
        let path = u.split('?').next().unwrap_or_default();
        ["/context", "/usage-behaviors", "/stream", "/clear-todos"]
            .iter()
            .any(|s| path.ends_with(s))
            || path.contains("/todos/")
    })
    .collect()
}

fn overlays(shell: &Entity<Shell>, cx: &mut VisualTestContext, data: &Data) {
    let (server, rt) = (Arc::new(data.server.clone()), data.rt.handle().clone());
    let sources = OverlaySources {
        data: Arc::new(TransportOverlayData::new(server.clone(), rt.clone())),
        git: Arc::new(TransportGitData::new(server, rt)),
    };
    shell.update(cx, |s, cx| s.set_overlay_data(sources, cx));
}

fn overlay(shell: &Entity<Shell>, cx: &mut VisualTestContext, name: &str) {
    shell.update_in(cx, |s, window, cx| s.open_named_overlay(name, window, cx));
    settle(cx);
}

fn act(shell: &Entity<Shell>, cx: &mut VisualTestContext, act: SurfaceBannerAct) {
    shell.update(cx, |s, cx| {
        s.surface_banner_act(act, cx);
    });
    settle(cx);
}

/// What the page shows of the chat.
fn shown<T>(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&ChatState) -> T,
) -> T {
    let state = cx.read(|cx| shell.read(cx).live_chat().unwrap().shown_state());
    f(&state.expect("a state to show"))
}

fn is_resting(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| shell.read(cx).live_chat().unwrap().is_resting())
}

fn awake(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) {
    wait(cx, "the tab awake", |cx| {
        cx.read(|cx| {
            let snap = shell.read(cx).live_chat().unwrap().snapshot();
            snap.state.session_id.as_deref() == Some(id) && !snap.is_waking()
        })
    });
}

/// GF302: the transcript, the error and the message stay when the resume
/// fails, and one more try makes one more resume.
#[test]
fn a_tab_that_fails_to_wake_can_be_tried_again() {
    for by_click in [false, true] {
        let server = server(None);
        server.answer({
            let failed = std::sync::atomic::AtomicBool::new(false);
            move |r| {
                let wake = r.url == "/api/sessions" && r.body["resume"] == A;
                (wake && !failed.swap(true, std::sync::atomic::Ordering::SeqCst))
                    .then(|| (500, json!({"error": "no claude here"})))
            }
        });
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "x");
        submit(&shell, cx);
        wait(cx, "the error", |cx| {
            cx.debug_bounds("session-error").is_some()
        });
        wait(cx, "the message back in the box", |cx| {
            cx.read(|cx| box_of(shell.read(cx), cx)).1 == "x"
        });
        assert!(is_resting(&shell, cx));
        assert!(cx.read(|cx| shell.read(cx).has_transcript(A)));
        assert_eq!(shown(&shell, cx, |s| s.messages.len()), 2);
        assert_eq!(starts(&server), [resumed(A)]);
        if by_click {
            shell.update(cx, |s, cx| s.select_tab_routed(A, cx));
        } else {
            submit(&shell, cx);
        }
        awake(&shell, cx, A);
        a_moment(cx);
        assert_eq!(starts(&server), [resumed(A), resumed(A)], "{by_click}");
        assert!(cx.debug_bounds("session-error").is_none());
        let sent: &[&str] = if by_click { &[] } else { &["x"] };
        assert_eq!(server.inputs(A), sent);
    }
}

/// GF302: so does a tab another process owns, when taking it over fails.
#[test]
fn a_failed_take_over_goes_back_to_the_tab() {
    let server = server(None);
    server.answer(|r| {
        let wake = r.url == "/api/sessions" && r.body["resume"] == A;
        wake.then(|| {
            if r.body["takeover"] == true {
                return (500, json!({"error": "no claude here"}));
            }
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
        chat.resting() && chat.is_owned_elsewhere() && !chat.messages.is_empty()
    });
    assert_eq!(resuming(&server), [""; 0], "it isn't ours to resume");
    act(&shell, cx, SurfaceBannerAct::TakeOver);
    wait(cx, "the error", |cx| {
        cx.debug_bounds("session-error").is_some()
    });
    assert!(is_resting(&shell, cx));
    assert_eq!(shown(&shell, cx, |s| s.messages.len()), 2);
}

/// GF303: a new chat from a restored tab starts that one session, and
/// `/clear` remembers the tab's for `/rewind`.
#[test]
fn a_new_chat_from_a_restored_tab_doesnt_wake_it() {
    type New = fn(&Entity<Shell>, &mut VisualTestContext);
    let ways: [(&str, New); 3] = [
        ("/clear", |shell, cx| {
            type_in(shell, cx, "/clear");
            submit(shell, cx);
        }),
        ("Start New Chat With, Quick Actions", |shell, cx| {
            shell.update(cx, |s, cx| s.start_new_chat_with_text("draft", cx));
        }),
        ("the header's Clear", |shell, cx| {
            shell.update_in(cx, |s, window, cx| s.clear_confirmed(window, cx));
        }),
    ];
    for (way, new) in ways {
        let server = server(None);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        new(&shell, cx);
        awake(&shell, cx, "fresh-1");
        a_moment(cx);
        assert_eq!(starts(&server), [None], "{way}");
        let from = cx.read(|cx| {
            let c = shell.read(cx).composer().unwrap();
            c.read(cx).model().cleared_from("fresh-1")
        });
        let cleared = !way.starts_with("Start");
        assert_eq!(from.as_deref(), cleared.then_some(A), "{way}");
    }
}

/// GF304: a link to another session of the workspace moves a resting or a
/// waking tab there.
#[test]
fn a_link_moves_a_tab_that_isnt_awake() {
    for waking in [false, true] {
        let server = server(None);
        let wake = server.hold_wake(A);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        if waking {
            type_in(&shell, cx, "x");
            submit(&shell, cx);
            wait(cx, "the wake", |_| starts(&server).len() == 1);
        }
        let link = format!("claudius://workspace/{HERE}?session={B}");
        shell.update(cx, |s, cx| s.open_deep_links(vec![link], cx));
        awake(&shell, cx, B);
        wake.open();
        a_moment(cx);
        assert_eq!(
            cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
            Some(B),
            "waking: {waking}"
        );
        assert_eq!(server.inputs(B), [""; 0]);
    }
}

/// GF286, GF305: the status line and the rail show the restored tab; what
/// they and the overlays read starts nothing.
#[test]
fn reading_a_restored_tab_starts_nothing() {
    let server = server(Some("plan"));
    let mut app = app();
    let data = Data::new(&server);
    let (shell, cx) = open(&mut app, data.clone());
    overlays(&shell, cx, &data);
    settle(cx);
    assert!(cx.debug_bounds("status-line").is_some());
    assert!(cx.debug_bounds("mode-selector-trigger").is_some());
    let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
    cx.read(|cx| {
        let p = status.read(cx).props().unwrap();
        assert_eq!(p.session_id.as_deref(), Some(A));
        assert!(p.resting);
        assert_eq!(p.permission_mode, "plan", "the mode its resume will use");
        let rail = shell.read(cx).rail_view().expect("the rail");
        assert!(rail.read(cx).model().is_some());
    });
    for popup in [
        Popup::Session,
        Popup::Agent,
        Popup::Notify,
        Popup::Mode,
        Popup::Model,
    ] {
        status.update(cx, |v, cx| v.toggle(popup, cx));
        settle(cx);
        assert_eq!(cx.read(|cx| status.read(cx).open()), Some(popup));
    }
    status.update(cx, |v, cx| v.close(cx));
    for name in ["status", "cost", "skills", "output-style"] {
        overlay(&shell, cx, name);
        a_moment(cx);
        assert!(
            cx.read(|cx| shell.read(cx).overlay_kind()).is_some(),
            "{name}"
        );
    }
    // Past the context poll's first 1.5 s.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    a_moment(cx);
    assert!(is_resting(&shell, cx));
    assert_eq!(starts(&server), []);
    assert_eq!(resuming(&server), [""; 0]);
}

/// GF305: one pick wakes the tab, once, and is applied. Shift+Tab counts
/// from the mode the tab resumes in, and waits while that isn't known.
#[test]
fn shift_tab_wakes_a_restored_tab_and_moves_on_from_its_mode() {
    let press = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("shift-tab");
        settle(cx);
    };
    let modes = |server: &Gated| -> Vec<Value> {
        let posts = server.seen("POST", &format!("{A}/mode"));
        posts.iter().map(|r| r.body["mode"].clone()).collect()
    };
    let known = server(Some("plan"));
    let wake = known.hold_wake(A);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&known));
    press(cx);
    wait(cx, "the wake", |_| starts(&known).len() == 1);
    press(cx);
    wake.open();
    awake(&shell, cx, A);
    a_moment(cx);
    assert_eq!(starts(&known), [resumed(A)]);
    assert_eq!(modes(&known), [json!("dontAsk")], "one step on from plan");

    let unknown = server(None);
    let mut app = resting_shell::app();
    let (shell, cx) = open(&mut app, Data::new(&unknown));
    press(cx);
    a_moment(cx);
    let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
    cx.read(|cx| assert_eq!(status.read(cx).props().unwrap().permission_mode, "unknown"));
    assert_eq!(starts(&unknown), []);
    status.update(cx, |v, cx| v.pick_mode("acceptEdits", cx));
    awake(&shell, cx, A);
    a_moment(cx);
    assert_eq!(starts(&unknown), [resumed(A)]);
    assert_eq!(modes(&unknown), [json!("acceptEdits")]);
}

/// GF287: `/status` names the tab, and `/context` wakes it through the
/// chat, once, then loads; a resume that fails says so.
#[test]
fn context_wakes_the_tab_once() {
    for fails in [false, true] {
        let server = server(None);
        if fails {
            server.answer(|r| {
                (r.url == "/api/sessions" && r.body["resume"] == A)
                    .then(|| (500, json!({"error": "no claude here"})))
            });
        }
        let mut app = app();
        let data = Data::new(&server);
        let (shell, cx) = open(&mut app, data.clone());
        overlays(&shell, cx, &data);
        overlay(&shell, cx, "status");
        cx.read(|cx| {
            let v = shell.read(cx).status_overlay().unwrap();
            let facts = v.read(cx).facts().clone();
            assert_eq!(facts.session_id.as_deref(), Some(A));
        });
        overlay(&shell, cx, "context");
        wait(cx, "/context", |cx| {
            cx.read(|cx| {
                let v = shell.read(cx).context_overlay().unwrap();
                !v.read(cx).model().loading
            })
        });
        a_moment(cx);
        let error = cx.read(|cx| {
            let v = shell.read(cx).context_overlay().unwrap();
            v.read(cx).model().error.clone()
        });
        assert_eq!(starts(&server), [resumed(A)], "fails: {fails}");
        assert_eq!(error.is_some(), fails, "{error:?}");
        assert_eq!(resuming(&server).is_empty(), fails);
    }
}

/// GF287, GF308: a restored tab is renamed on disk, without waking, from
/// `/rename` and from the header; a refusal shows.
#[test]
fn renaming_a_restored_tab_doesnt_wake_it() {
    let server = server(None);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let title = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shown(shell, cx, |s| s.session_title.clone())
    };
    overlay(&shell, cx, "rename");
    let form = cx.read(|cx| shell.read(cx).rename_overlay().unwrap());
    form.update(cx, |_, cx| cx.emit(RenameEvent::Submit(TITLE.into())));
    wait(cx, "the form closed", |cx| {
        cx.read(|cx| shell.read(cx).overlay_kind()).is_none()
    });
    assert_eq!(title(&shell, cx), TITLE);
    act(&shell, cx, SurfaceBannerAct::RenameTitle("Second".into()));
    wait(cx, "the second title", |cx| title(&shell, cx) == "Second");
    let sent = server.seen("POST", "/api/sessions/rename");
    let bodies: Vec<_> = sent.iter().map(|r| r.body.clone()).collect();
    assert_eq!(
        bodies,
        [
            json!({"sessionId": A, "title": TITLE}),
            json!({"sessionId": A, "title": "Second"}),
        ]
    );
    server.answer(|r| {
        r.url
            .ends_with("/rename")
            .then(|| (500, json!({"error": "read-only disk"})))
    });
    act(&shell, cx, SurfaceBannerAct::RenameTitle("Third".into()));
    a_moment(cx);
    assert_eq!(title(&shell, cx), "Second");
    assert!(is_resting(&shell, cx));
    assert_eq!(starts(&server), []);
}

/// GF306: the commands are asked for again once the session can answer.
#[test]
fn the_commands_load_when_the_tab_wakes() {
    let server = server(None);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let asked = || server.seen("GET", &format!("{A}/commands")).len();
    wait(cx, "the first ask", |_| asked() == 1);
    type_in(&shell, cx, "x");
    submit(&shell, cx);
    awake(&shell, cx, A);
    a_moment(cx);
    assert_eq!(asked(), 2);
}

/// GF307: with its last tab closed the page offers a new session, starts
/// none, and doesn't come back on the closed tab.
#[test]
fn closing_the_last_restored_tab_offers_a_new_session() {
    let server = server(None);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| {
            let mut effects = st.close_tab(B);
            effects.extend(st.close_tab(A));
            effects
        })
    });
    a_moment(cx);
    assert!(cx.debug_bounds("chat-new-session").is_some());
    assert_eq!(starts(&server), []);
    go(&shell, cx, Route::page(HERE, WorkspacePage::Git));
    go(&shell, cx, chat_page(HERE));
    awake(&shell, cx, "fresh-1");
    assert_eq!(starts(&server), [None]);
}

/// GF308: a banner closes, the goal row is drawn, "Rewind here" forks from
/// disk and a peer link goes to its tab, all without waking the tab.
#[test]
fn a_restored_tabs_rows_and_banners_work_without_waking_it() {
    let server = server(None);
    server.answer(|r| r.url.ends_with("/fork").then(|| (200, json!({"id": B}))));
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    assert!(cx.debug_bounds("goal-banner-set").is_some());
    let chat = cx.read(|cx| shell.read(cx).live_chat().unwrap().clone());
    chat.on_shown(A, |s, _| {
        s.todos_auto_cleared = json!({"count": 2});
        Vec::new()
    });
    wait(cx, "the banner", |cx| {
        shown(&shell, cx, |s| s.todos_auto_cleared.is_object())
    });
    act(&shell, cx, SurfaceBannerAct::DismissTodosAutoCleared);
    wait(cx, "the banner closed", |cx| {
        shown(&shell, cx, |s| s.todos_auto_cleared.is_null())
    });
    let view = cx.read(|cx| shell.read(cx).chat_view(A).unwrap());
    view.update_in(cx, |v, window, cx| {
        v.row_action(RowAction::JumpToSession(B.into()), Some(window), cx)
    });
    wait(cx, "the peer's tab", |cx| {
        cx.read(|cx| shell.read(cx).chat_tab()).as_deref() == Some(B)
    });
    let view = cx.read(|cx| shell.read(cx).chat_view(B).unwrap());
    wait(cx, "B's rows", |cx| {
        cx.read(|cx| !view.read(cx).transcript().rows.is_empty())
    });
    view.update(cx, |v, cx| v.fork_at("u1", cx));
    wait(cx, "the fork", |_| server.seen("POST", "/fork").len() == 1);
    assert!(starts(&server).iter().all(|s| s.as_deref() != Some(A)));
}

/// GF140: a resting chat reads the list on each return of the window, so the
/// other tabs' dots follow; waking it repeats none of that.
#[test]
fn a_resting_tab_keeps_the_other_tabs_dots_current() {
    let server = server(None);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let chat = cx.read(|cx| shell.read(cx).live_chat().unwrap().clone());
    let lists = || {
        let log = server.log();
        log.iter()
            .filter(|r| r.method == "GET" && r.url == "/api/sessions")
            .count()
    };
    let before = lists();
    for _ in 0..20 {
        chat.set_hidden(true);
        chat.set_hidden(false);
    }
    wait(cx, "a read for each return", |_| lists() == before + 20);
    server.answer(|r| {
        let row = json!([{"id": B, "status": "running", "cwd": "/work", "title": "b"}]);
        (r.method == "GET" && r.url == "/api/sessions").then_some((200, row))
    });
    chat.set_hidden(true);
    chat.set_hidden(false);
    wait(cx, "B's dot", |cx| {
        cx.read(|cx| {
            let sessions = shell.read(cx).state().sessions(HERE);
            sessions.iter().any(|s| s.id == B && s.status.is_some())
        })
    });
    assert!(is_resting(&shell, cx));
    assert_eq!(starts(&server), []);
    let before = lists();
    type_in(&shell, cx, "hello");
    submit(&shell, cx);
    awake(&shell, cx, A);
    a_moment(cx);
    assert!(lists() - before < 5, "{} reads", lists() - before);
}

/// GF148: on a restored tab with nothing in it the saved suggestions show,
/// and a click sends, waking the tab once.
#[test]
fn an_empty_restored_tabs_suggestions_work() {
    let server = server(None);
    let examples = json!({"examples": ["my own"]});
    server.answer(move |r| {
        if r.url.starts_with("/api/sessions/transcript/") {
            return Some((200, json!({"messages": []})));
        }
        (r.url == "/api/splash-examples").then(|| (200, examples.clone()))
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    wait(cx, "the splash", |cx| {
        cx.debug_bounds("splash-example-0").is_some()
    });
    a_moment(cx);
    assert!(cx.debug_bounds("splash-example-1").is_none(), "only mine");
    assert_eq!(starts(&server), []);
    click(cx, "splash-example-0");
    awake(&shell, cx, A);
    wait(cx, "the prompt", |_| server.inputs(A) == ["my own"]);
    assert_eq!(starts(&server), [resumed(A)]);
}

/// Lists A and B as sessions the server has.
fn lists_both(server: &Gated) {
    server.answer(|r| {
        let list = r.method == "GET" && r.url.split('?').next() == Some("/api/sessions");
        list.then(|| {
            let row = |id| json!({"id": id, "status": "idle"});
            (200, json!([row(A), row(B)]))
        })
    });
}

/// GF327: with both awake on the server, and with both only on disk.
#[test]
fn back_and_forward_switch_the_chat() {
    for held in [false, true] {
        let server = server(None);
        if held {
            lists_both(&server);
        }
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "x");
        submit(&shell, cx);
        awake(&shell, cx, A);
        let link = format!("claudius://workspace/{HERE}?session={B}");
        shell.update(cx, |s, cx| s.open_deep_links(vec![link], cx));
        awake(&shell, cx, B);
        for (forward, id) in [(false, A), (true, B), (false, A)] {
            shell.update(cx, |s, cx| {
                s.update_state(cx, |s| if forward { s.forward() } else { s.back() })
            });
            wait(cx, "the other chat", |cx| {
                cx.read(|cx| {
                    let s = shell.read(cx);
                    let shown = s.live_chat().unwrap().shown_session();
                    shown.as_deref() == Some(id) && box_of(s, cx).0.as_deref() == Some(id)
                })
            });
            a_moment(cx);
            let (tab, route) = cx.read(|cx| {
                let s = shell.read(cx);
                (s.chat_tab(), s.state().route().clone())
            });
            assert_eq!(tab.as_deref(), Some(id), "held: {held}");
            let Route::Workspace {
                page: WorkspacePage::Chat { session },
                ..
            } = route
            else {
                panic!("the chat's page")
            };
            assert!(
                session.is_none() || session.as_deref() == Some(id),
                "held: {held}, {session:?}"
            );
        }
        let expected = if held {
            vec![A, B, A, B, A]
        } else {
            vec![A, B]
        };
        let starts: Vec<String> = starts(&server).into_iter().flatten().collect();
        assert_eq!(starts, expected, "one switch each");
    }
}

/// GF328.
#[test]
fn close_all_keeps_the_chat_while_a_pinned_tab_stays() {
    for pinned in [true, false] {
        let server = server(None);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "x");
        submit(&shell, cx);
        awake(&shell, cx, A);
        shell.update(cx, |s, cx| {
            if pinned {
                s.update_state(cx, |st| st.toggle_pin(B));
            }
            s.update_state(cx, |st| st.close_all_confirmed(HERE));
        });
        settle(cx);
        let strip = cx.read(|cx| {
            let strip = shell.read(cx).state().strip(HERE).unwrap();
            strip.tabs().to_vec()
        });
        assert_eq!(strip, if pinned { vec![B] } else { vec![] });
        assert_eq!(cx.debug_bounds("chat-empty").is_some(), !pinned);
        let bound = cx.read(|cx| box_of(shell.read(cx), cx).0);
        assert_eq!(bound.as_deref(), pinned.then_some(A));
    }
}

/// GF385.
#[test]
fn a_tab_owned_elsewhere_says_so_on_every_return() {
    let server = server(None);
    server.answer(|r| {
        let wake = r.url == "/api/sessions" && r.body["resume"] == A;
        let owner = json!({"pid": 7, "host": "elsewhere", "takenAt": 1});
        wake.then(|| (409, json!({"error": "owned", "owner": owner})))
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "x");
    submit(&shell, cx);
    let banner = |cx: &mut VisualTestContext, when: &str| {
        wait(cx, when, |cx| {
            cx.debug_bounds("tab-claim-take-over").is_some()
        })
    };
    banner(cx, "the first answer");
    tab(&shell, cx, 2);
    wait(cx, "B", |cx| cx.debug_bounds("tab-claim-banner").is_none());
    tab(&shell, cx, 1);
    banner(cx, "back from B");
    go(&shell, cx, Route::page(HERE, WorkspacePage::Git));
    go(&shell, cx, chat_page(HERE));
    banner(cx, "back from Git");
    // A link's own session goes first.
    go(&shell, cx, Route::page(HERE, WorkspacePage::Git));
    shell.update(cx, |s, cx| s.open_url(&format!("/{HERE}?session={B}"), cx));
    wait(cx, "the link's session", |cx| {
        let shown = cx.read(|cx| shell.read(cx).live_chat().unwrap().shown_session());
        shown.as_deref() == Some(B) && cx.debug_bounds("tab-claim-banner").is_none()
    });
    let taken = server.seen("POST", "/api/sessions");
    assert!(taken.iter().all(|r| r.body["takeover"] != true));
}

/// GF396.
#[test]
fn closing_the_last_tab_resets_the_box() {
    let server = server(None);
    let _held = server.hold(|r| r.url.ends_with("/bash"));
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "x");
    submit(&shell, cx);
    awake(&shell, cx, A);
    type_in(&shell, cx, "!sleep 60");
    submit(&shell, cx);
    let running = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let c = shell.read(cx).composer().unwrap();
            c.read(cx).model().bash_running()
        })
    };
    assert!(running(cx));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.close_all_confirmed(HERE))
    });
    settle(cx);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.new_tab()));
    awake(&shell, cx, "fresh-1");
    assert!(!running(cx));
    assert_eq!(cx.read(|cx| box_of(shell.read(cx), cx).1), "");
}

/// GP05: each draw and each key reads a resting tab's state several times; it
/// is copied once, not at each read. Nor does a draw copy every workspace.
#[test]
fn keys_and_draws_dont_copy_a_resting_tabs_state_again() {
    use claudius_app::status::{resting_merges, workspace_entries_made};
    let server = server(None);
    // The page lists a session, which the tab's picture hasn't.
    server.answer(|r| {
        let list = r.method == "GET" && r.url == "/api/sessions";
        list.then(|| {
            (
                200,
                json!([{ "id": "other", "status": "idle", "cwd": "/r" }]),
            )
        })
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    assert!(is_resting(&shell, cx));
    wait(cx, "the page's list in the tab's state", |_| {
        resting_merges() > 0
    });
    a_moment(cx);
    let draw = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
    };
    let before = resting_merges();
    for _ in 0..10 {
        cx.simulate_keystrokes("x");
        draw(cx);
    }
    assert!(is_resting(&shell, cx));
    let copies = resting_merges() - before;
    assert!(copies <= 1, "{copies} copies");

    assert!(cx.read(|cx| shell.read(cx).state().workspaces().len()) > 1);
    let before = workspace_entries_made();
    (0..10).for_each(|_| draw(cx));
    // The chat's own, each time.
    let copies = workspace_entries_made() - before;
    assert!((1..=10).contains(&copies), "{copies} copies");
}
