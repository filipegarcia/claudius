//! Leaving a restored tab before it woke, in the whole shell (GF176 to
//! GF179, GF184): headless GPUI windows over the fixture's workspaces, the
//! chat on a server whose replies the test holds (`support/gate.rs`). What
//! was sent in the tab comes back in its draft. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use claudius_app::chat::SLOW_OPEN;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_app::status::PICK_NOT_SENT;
use claudius_composer::model::Incoming;
use claudius_prompts::target::samples;
use claudius_status::picker::Pick;
use gpui::{Entity, VisualTestContext};
use resting_shell::*;
use serde_json::json;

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

/// GF1106: a tab whose session doesn't open says so after ten seconds, and
/// "Try again" asks at once, though the first request is still out. The
/// message sent meanwhile goes out once, and the text typed after it stays.
#[test]
fn a_tab_that_does_not_open_can_be_tried_again() {
    let server = Gated::new();
    let first = AtomicBool::new(true);
    let stuck = server.hold(move |r| {
        r.url == "/api/sessions" && r.method == "POST" && first.swap(false, Ordering::SeqCst)
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "hello");
    let t0 = Instant::now();
    submit(&shell, cx);
    wait(cx, "the wake", |_| {
        server.seen("POST", "/api/sessions").len() == 1
    });
    type_in(&shell, cx, "and then");
    wait(cx, "the notice", |cx| {
        cx.debug_bounds("slow-open").is_some()
    });
    assert!(t0.elapsed() >= SLOW_OPEN, "{:?}", t0.elapsed());
    click(cx, "slow-open-again");
    let t0 = Instant::now();
    wait(cx, "the message", |_| server.inputs(A) == ["hello"]);
    assert!(t0.elapsed() < SLOW_OPEN, "{:?}", t0.elapsed());
    assert_eq!(server.seen("POST", "/api/sessions").len(), 2);
    stuck.open();
    a_moment(cx);
    assert!(cx.debug_bounds("slow-open").is_none());
    assert_eq!(server.inputs(A), ["hello"]);
    assert_eq!(cx.read(|cx| box_of(shell.read(cx), cx)).1, "and then");
    let on = cx.read(|cx| shell.read(cx).live_chat().unwrap().state());
    assert_eq!(on.session_id.as_deref(), Some(A));
}

/// GF394: with the last tab closed the session still runs. What it asks
/// shows and can be answered, and the Activity panel stays.
#[test]
fn a_prompt_shows_and_is_answered_with_every_tab_closed() {
    for (ask, card, button, route) in [
        (
            samples::permission_bash("r1"),
            "permission-allow-once",
            "permission-allow-once",
            "/permission",
        ),
        (
            samples::plan("r1"),
            "plan-overlay",
            "plan-overlay-accept",
            "/plan",
        ),
        (
            samples::elicitation_form("r1"),
            "mcp-elicitation-modal",
            "mcp-elicitation-decline",
            "/elicitation",
        ),
    ] {
        let server = Gated::new();
        let of_a = format!("/api/sessions/{A}/stream");
        server.answer(move |r| {
            let stream = r.url.split('?').next() == Some(of_a.as_str());
            stream.then(|| (200, json!([ask.clone()])))
        });
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        type_in(&shell, cx, "hi");
        submit(&shell, cx);
        wait(cx, card, |cx| cx.debug_bounds(card).is_some());
        for id in [B, A] {
            shell.update(cx, |s, cx| s.update_state(cx, |st| st.close_tab(id)));
            settle(cx);
        }
        assert!(cx.read(|cx| shell.read(cx).chat_tab()).is_none());
        assert!(cx.debug_bounds("chat-empty").is_some());
        assert!(cx.debug_bounds(card).is_some(), "{card}");
        assert!(cx.debug_bounds("right-rail").is_some(), "{card}: the panel");
        click(cx, button);
        wait(cx, "the answer", |_| {
            let to = format!("/api/sessions/{A}{route}");
            server.seen("POST", &to).len() == 1
        });
        wait(cx, "the card closed", |cx| cx.debug_bounds(card).is_none());
    }
}

/// GF912: a message sent to a waking tab is in the chat at once, with a line
/// that says what it waits for; once, when the tab is up, and back in the
/// box alone when it doesn't come up.
#[test]
fn a_message_sent_in_a_waking_tab_shows_at_once() {
    for up in [true, false] {
        let server = Gated::new();
        if !up {
            server.answer(|r| {
                (r.url == "/api/sessions" && r.body.get("resume").is_some())
                    .then(|| (500, json!({"error": "no CLI"})))
            });
        }
        let wake = server.hold_wake(A);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        let shown = |cx: &mut VisualTestContext| {
            let chat = cx.read(|cx| shell.read(cx).live_chat().unwrap().clone());
            let st = chat.snapshot().shown_state().expect("a transcript");
            let texts = st.messages.iter().map(|m| (m.pending, m.blocks.len()));
            texts.collect::<Vec<_>>()
        };
        assert_eq!(shown(cx), []);
        type_in(&shell, cx, "wake up");
        submit(&shell, cx);
        wait(cx, "the message", |cx| shown(cx).len() == 1);
        assert_eq!(shown(cx), [(Some(true), 1)]);
        assert!(cx.debug_bounds("user-row").is_some(), "drawn");
        assert!(cx.debug_bounds("waking").is_some(), "the waking line");
        assert_eq!(server.seen("POST", "/input"), []);
        wake.open();
        if up {
            wait(cx, "the message out", |_| server.inputs(A) == ["wake up"]);
            a_moment(cx);
            assert_eq!(shown(cx).len(), 1, "one bubble");
        } else {
            wait(cx, "the message in the box", |cx| {
                cx.read(|cx| box_of(shell.read(cx), cx)).1 == "wake up"
            });
            a_moment(cx);
            assert_eq!(shown(cx), []);
        }
        assert!(cx.debug_bounds("waking").is_none());
    }
}

/// GF386: a model picked while the tab wakes, which then doesn't or is left,
/// is said not to be set, also after another page.
#[test]
fn a_pick_in_a_waking_tab_is_made_or_reported() {
    for way in ["made", "fails", "another tab", "another page"] {
        let server = Gated::new();
        let wake = server.hold_wake(A);
        if way == "fails" {
            server.answer(|r| {
                let wake = r.url == "/api/sessions" && r.body["resume"] == A;
                wake.then(|| (500, json!({"error": "no"})))
            });
        }
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
        status.update(cx, |v, cx| {
            v.pick(Pick::Model("claude-sonnet-5-6".into()), cx)
        });
        wait(cx, "the wake", |_| {
            !server.seen("POST", "/api/sessions").is_empty()
        });
        match way {
            "another tab" => tab(&shell, cx, 2),
            "another page" => go(&shell, cx, Route::page(HERE, WorkspacePage::Git)),
            _ => {}
        }
        wake.open();
        a_moment(cx);
        go(&shell, cx, chat_page(HERE));
        let toast = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                let c = shell.read(cx).composer().unwrap();
                c.read(cx).toast().map(str::to_owned)
            })
        };
        let picks = |server: &Gated| {
            let log = server.log();
            let of_a = log.iter().filter(|r| r.url.contains(A));
            of_a.filter(|r| r.body["model"] == "claude-sonnet-5-6")
                .count()
        };
        if way == "made" {
            wait(cx, "the pick", |_| picks(&server) == 1);
            assert_eq!(toast(cx), None);
        } else {
            wait(cx, "the notice", |cx| {
                toast(cx).as_deref() == Some(PICK_NOT_SENT)
            });
            assert_eq!(picks(&server), 0, "{way}");
        }
    }
}
