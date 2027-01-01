//! What is asked of a session while its restored tab wakes (GF176 to GF179,
//! GF183): the real chat host and composer target over a server whose
//! replies the test holds.

#[path = "support/gate.rs"]
mod gate;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use claudius_app::chat::{ChatSync, LiveChat, SlowOpen};
use claudius_app::tab_store::TabPage;
use claudius_app::targets::{LiveComposer, LivePromptSource};
use claudius_app::transcripts::LiveTranscripts;
use claudius_client::AttachedImage;
use claudius_client::boot_guard::{BOOT_MARKER_KEY, TabStorage as _};
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_composer::SessionCall;
use claudius_composer::target::ComposerTarget as _;
use claudius_prompts::PromptSource as _;
use futures::channel::oneshot;
use futures::executor::block_on;
use gate::{Gated, a_moment, until};
use serde_json::{Value, json};

const A: &str = "a176a000-0000-4000-8000-00000000000a";
const B: &str = "b176b000-0000-4000-8000-00000000000b";

fn runtime(workers: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .unwrap()
}

/// A chat resting on `session` over `server`, and the composer's target.
struct Page {
    chat: LiveChat,
    transcripts: LiveTranscripts,
    composer: Arc<LiveComposer>,
    _ui: futures::channel::mpsc::UnboundedReceiver<claudius_client::effect::Effect>,
}

fn resting(rt: &tokio::runtime::Runtime, server: &Gated, session: &str) -> Page {
    resting_in(rt, server, session, TabPage::new())
}

fn resting_in(rt: &tokio::runtime::Runtime, server: &Gated, session: &str, page: TabPage) -> Page {
    let (chat, ui) = LiveChat::spawn_resting(
        rt.handle(),
        Arc::new(server.clone()),
        "wks_a",
        "http://localhost/wks_a",
        "/wks_a",
        page,
        session,
    );
    let transcripts = LiveTranscripts::new();
    transcripts.set_chat(Some(chat.clone()));
    let composer = Arc::new(LiveComposer::new(transcripts.clone()));
    Page {
        chat,
        transcripts,
        composer,
        _ui: ui,
    }
}

fn message(text: &str) -> SessionCall {
    SessionCall::Send {
        text: text.into(),
        images: Vec::new(),
        opts: SendOpts::default(),
    }
}

fn bang(session: &str, command: &str) -> FetchRequest {
    FetchRequest {
        id: FetchId(1),
        method: "POST",
        url: format!("/api/sessions/{session}/bash"),
        headers: vec![("Content-Type", "application/json")],
        body: Some(json!({ "command": command }).to_string()),
    }
}

fn no_session() -> Option<Value> {
    Some(json!({"ok": false, "error": "no session"}))
}

/// The call's result (`None`: its promise never settled with a value),
/// failing instead of waiting for good.
fn result<T: Send + 'static>(what: &str, rx: oneshot::Receiver<T>) -> Option<T> {
    let (tx, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(block_on(rx).ok());
    });
    done.recv_timeout(gate::LIMIT)
        .unwrap_or_else(|_| panic!("{what} was never answered"))
}

/// Every message the server got, whatever session it was for.
fn messages(server: &Gated) -> Vec<(String, String)> {
    server
        .seen("POST", "/input")
        .iter()
        .map(|r| {
            let id = r.url.split('/').nth(3).unwrap_or_default().to_owned();
            (id, r.body["text"].as_str().unwrap_or_default().to_owned())
        })
        .collect()
}

/// The ways a user leaves a tab before it woke.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leave {
    /// "+".
    New,
    /// "Start New Chat With ...".
    NewWithDraft,
    /// Another tab, one the server doesn't hold.
    ColdTab,
    /// Another tab, one the server holds.
    LiveTab,
    /// Another page or workspace, or the tab closed: the chat unmounts.
    Page,
}

const ROUTES: [Leave; 5] = [
    Leave::New,
    Leave::NewWithDraft,
    Leave::ColdTab,
    Leave::LiveTab,
    Leave::Page,
];

impl Page {
    /// Leaves; the chat, unless the page is gone.
    fn leave(self, how: Leave) -> Option<Page> {
        match how {
            Leave::New => {
                self.chat.start_fresh();
            }
            Leave::NewWithDraft => {
                self.chat.start_fresh_with_draft("draft");
            }
            Leave::ColdTab => {
                self.chat.rest_on(B);
            }
            Leave::LiveTab => {
                self.chat.switch_to(B);
            }
            Leave::Page => {
                self.transcripts.set_chat(None);
                return None;
            }
        }
        Some(self)
    }
}

/// GF176, GF177, GF178: what waits for a tab to wake is answered as not
/// sent, once, whichever way the user leaves, and reaches no session. A `!`
/// command still runs once, on its own session, once that is up.
#[test]
fn leaving_a_waking_tab_sends_its_messages_nowhere() {
    let rt = runtime(4);
    for how in ROUTES {
        let server = Gated::new();
        let wake = server.hold_wake(A);
        let page = resting(&rt, &server, A);
        let first = page.composer.call(A, message("x"));
        until("the wake", || !page.chat.is_resting());
        let second = page.composer.call(A, message("y"));
        let rename = page.composer.call(
            A,
            SessionCall::RenameTitle {
                title: "new name".into(),
            },
        );
        let bash = page.composer.fetch(bang(A, "ls"));
        let page = page.leave(how);
        assert_eq!(result("the first send", first), no_session(), "{how:?}");
        assert_eq!(result("the second send", second), no_session(), "{how:?}");
        let unbound = json!({"ok": false, "error": "no active session"});
        assert_eq!(result("the rename", rename), Some(unbound), "{how:?}");
        a_moment();
        assert_eq!(server.seen("POST", "/bash").len(), 0, "{how:?}: A isn't up");
        wake.open();
        let ran = result("the command", bash);
        assert!(
            matches!(ran, Some(FetchOutcome::Response { status: 200, .. })),
            "{how:?}: {ran:?}"
        );
        a_moment();
        assert_eq!(server.seen("POST", "/bash").len(), 1, "{how:?}");
        assert_eq!(
            server.seen("POST", &format!("{A}/bash")).len(),
            1,
            "{how:?}"
        );
        assert_eq!(messages(&server), [], "{how:?}");
        assert_eq!(server.seen("POST", "/rename").len(), 0, "{how:?}");
        // GF178: nobody is left waiting to take the next caller's answer.
        if let Some(page) = page {
            until("no caller left", || page.composer.waiting() == 0);
        }
    }
}

/// Back on a tab left while it woke, and selected again while it wakes: the
/// strip still follows the chat, here to the session the server resumed the
/// tab as.
#[test]
fn the_strip_follows_a_tab_selected_again_while_it_wakes() {
    const C: &str = "c176c000-0000-4000-8000-00000000000c";
    let rt = runtime(4);
    let server = Gated::new();
    server.answer(|r| {
        (r.url == "/api/sessions" && r.body["resume"] == A).then(|| (200, json!({ "id": C })))
    });
    let wake = server.hold_wake(A);
    let page = resting(&rt, &server, A);
    let first = page.composer.call(A, message("x"));
    until("the wake", || !page.chat.is_resting());
    let mut strip = ChatSync::new(Some(A.into()));
    assert_eq!(strip.on_strip(Some(B)).as_deref(), Some(B));
    strip.switching(page.chat.rest_on(B));
    assert_eq!(strip.on_strip(Some(A)).as_deref(), Some(A));
    strip.switching(page.chat.rest_on(A));
    assert_eq!(result("the first send", first), no_session());
    let second = page.composer.call(A, message("y"));
    until("the second wake", || !page.chat.is_resting());
    strip.switching(page.chat.rest_on(A));
    wake.open();
    assert_eq!(result("the second send", second), no_session());
    until("the chat on C", || {
        page.chat.session_id().as_deref() == Some(C)
    });
    assert_eq!(strip.on_snapshot(&page.chat.snapshot()).as_deref(), Some(C));
}

/// GF176: the crash-loop guard is about a page that boots by itself. A
/// message sent in a resting tab resumes that tab, whatever the guard's
/// marker says, and leaves no marker behind (today's `wake()` in
/// use-session.ts does neither).
#[test]
fn waking_a_tab_ignores_the_crash_loop_guard() {
    let rt = runtime(2);
    let server = Gated::new();
    let page = TabPage::new();
    let marker = json!({"id": A, "at": page.load - 1000.0, "load": page.load - 2000.0});
    let mut storage = page.storage.clone();
    storage
        .set_item(BOOT_MARKER_KEY, &marker.to_string())
        .unwrap();
    let wake = server.hold_wake(A);
    let page = resting_in(&rt, &server, A, page);
    let sent = page.composer.call(A, message("x"));
    until("the wake", || !page.chat.is_resting());
    until("the start", || {
        !server.seen("POST", "/api/sessions").is_empty()
    });
    assert_eq!(
        storage.get_item(BOOT_MARKER_KEY).unwrap(),
        Some(marker.to_string()),
        "the wake writes no marker"
    );
    wake.open();
    assert_eq!(result("the send", sent), Some(json!({"ok": true})));
    assert_eq!(messages(&server), [(A.to_owned(), "x".to_owned())]);
    let starts = server.seen("POST", "/api/sessions");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0].body["resume"], A);
}

/// GF178: a start that fails, or that another process's session refuses
/// (409), answers what waited for it as not sent.
#[test]
fn a_tab_that_does_not_wake_answers_its_callers() {
    let rt = runtime(2);
    let owned = json!({"error": "session_owned", "owner": {"pid": 1}});
    for (status, body) in [(500, json!({"error": "no CLI"})), (409, owned)] {
        let server = Gated::new();
        let reply = body.clone();
        server.answer(move |r| {
            (r.url == "/api/sessions" && r.body.get("resume").is_some())
                .then(|| (status, reply.clone()))
        });
        let page = resting(&rt, &server, A);
        let sent = page.composer.call(A, message("x"));
        assert_eq!(result("the send", sent), no_session(), "{status}");
        until("no caller left", || page.composer.waiting() == 0);
        assert_eq!(messages(&server), [], "{status}");
    }
}

/// GF178: after a dropped call, the next send that fails is answered with
/// its own failure, and callers that wait for nothing take no answer.
#[test]
fn each_answer_reaches_the_call_it_is_for() {
    let rt = runtime(4);
    let server = Gated::new();
    server.answer(|r| {
        let text = r.body.get("text").and_then(Value::as_str)?;
        let status = text.strip_prefix("fails with ")?.parse().ok()?;
        Some((status, json!({})))
    });
    let wake = server.hold_wake(A);
    let page = resting(&rt, &server, A);
    let dropped = page.composer.call(A, message("dropped"));
    until("the wake", || !page.chat.is_resting());
    page.chat.switch_to(B);
    until("B", || page.chat.session_id().as_deref() == Some(B));
    // Nobody waits on these two.
    page.chat
        .act(|s, env| s.send("fails with 501", None, &SendOpts::default(), env));
    drop(page.composer.call(B, message("fails with 502")));
    let bad = page.composer.call(B, message("fails with 503"));
    let good = page.composer.call(B, message("good"));
    assert_eq!(result("the good one", good), Some(json!({"ok": true})));
    let bad = result("the bad one", bad).expect("a value");
    assert_eq!(bad["ok"], json!(false));
    assert_eq!(bad["error"], json!("http 503"));
    assert_eq!(result("the dropped one", dropped), no_session());
    wake.open();
}

/// GF178: a message still out on the session the user left doesn't take the
/// answer of one sent on the session they went to.
#[test]
fn an_answer_that_overtakes_another_reaches_its_own_call() {
    let rt = runtime(4);
    let server = Gated::new();
    let refused = format!("/api/sessions/{B}/input");
    server.answer(move |r| (r.url == refused).then(|| (503, json!({}))));
    let slow = format!("/api/sessions/{A}/input");
    let held = server.hold(move |r| r.url == slow);
    let page = resting(&rt, &server, A);
    let on_a = page.composer.call(A, message("on a"));
    until("the message on A", || server.inputs(A) == ["on a"]);
    page.chat.switch_to(B);
    until("B", || page.chat.session_id().as_deref() == Some(B));
    let on_b = page.composer.call(B, message("on b"));
    let on_b = result("the message on B", on_b);
    assert_eq!(on_b, Some(json!({"ok": false, "error": "http 503"})));
    held.open();
    let on_a = result("the message on A", on_a);
    assert_eq!(on_a, Some(json!({"ok": true})));
}

/// GF179: a goal set just before the page was left still starts Claude, on
/// its own session; after a move to another session its message goes
/// nowhere.
#[test]
fn a_goals_first_message_goes_to_its_own_session_or_nowhere() {
    let rt = runtime(4);
    for how in ROUTES {
        let server = Gated::new();
        let page = resting(&rt, &server, A);
        page.chat.switch_to(A);
        until("A", || page.chat.session_id().as_deref() == Some(A));
        let held = server.hold(|r| r.url.ends_with("/goal"));
        let opening = SessionCall::Send {
            text: "ship it".into(),
            images: Vec::new(),
            opts: SendOpts {
                from_goal: true,
                expect_session_id: Some(A.into()),
                ..SendOpts::default()
            },
        };
        let (goal, sent) = page
            .composer
            .start_goal(A, "ship it".into(), opening, false)
            .expect("the live chat makes both calls");
        until("the goal", || !server.seen("POST", "/goal").is_empty());
        let _page = page.leave(how);
        a_moment();
        held.open();
        assert_eq!(
            result("the goal", goal),
            Some(json!({"ok": true})),
            "{how:?}"
        );
        let sent = result("the message", sent);
        a_moment();
        if how == Leave::Page {
            assert_eq!(sent, Some(json!({"ok": true})));
            assert_eq!(messages(&server), [(A.to_owned(), "ship it".to_owned())]);
        } else {
            assert_eq!(sent, no_session(), "{how:?}");
            assert_eq!(messages(&server), [], "{how:?}");
        }
    }
}

/// A message already on its way when the page is left keeps its caller: a
/// failure still comes back.
#[test]
fn a_late_answer_still_arrives_after_the_page_is_gone() {
    let rt = runtime(2);
    for how in [Leave::Page, Leave::ColdTab] {
        let server = Gated::new();
        server.answer(|r| {
            r.url
                .ends_with("/input")
                .then(|| (500, json!({"error": "down"})))
        });
        let page = resting(&rt, &server, A);
        let held = server.hold(|r| r.url.ends_with("/input"));
        let sent = page.composer.call(A, message("x"));
        until("the message", || !messages(&server).is_empty());
        let _page = page.leave(how);
        a_moment();
        held.open();
        let v = result("the send", sent).expect("a value");
        assert_eq!(v, json!({"ok": false, "error": "http 500"}), "{how:?}");
    }
}

/// GF176: each way of making a new session from a resting tab makes only
/// that one: the tab isn't resumed on the way.
#[test]
fn a_new_session_from_a_resting_tab_does_not_wake_it() {
    let rt = runtime(2);
    type Start = fn(&Page) -> Option<oneshot::Receiver<Value>>;
    let starts: [(&str, Start); 4] = [
        ("+", |p| {
            p.chat.start_fresh();
            None
        }),
        ("a draft", |p| {
            p.chat.start_fresh_with_draft("hello");
            None
        }),
        ("a worktree", |p| {
            p.chat.start_fresh_at("/tmp/tree");
            None
        }),
        ("/clear", |p| {
            Some(p.composer.call(A, SessionCall::CreateNewSession))
        }),
    ];
    for (what, start) in starts {
        let server = Gated::new();
        let page = resting(&rt, &server, A);
        let id = start(&page);
        until("the new session", || {
            page.chat.session_id().as_deref() == Some("fresh-1")
        });
        if let Some(id) = id {
            assert_eq!(result(what, id), Some(json!("fresh-1")));
        }
        let made = server.seen("POST", "/api/sessions");
        assert_eq!(made.len(), 1, "{what}: {made:?}");
        assert_eq!(made[0].body.get("resume"), None, "{what}");
        match what {
            "a draft" => assert_eq!(made[0].body["initialDraftText"], "hello"),
            "a worktree" => assert_eq!(made[0].body["cwd"], "/tmp/tree"),
            _ => {}
        }
    }
}

/// GF177: messages that weren't sent join their session's saved draft, in
/// order and after what is there, though the page is gone; the page's own
/// draft writes keep their order with them.
#[test]
fn undelivered_messages_join_the_saved_draft_in_order() {
    let rt = runtime(4);
    let server = Gated::new();
    let page = resting(&rt, &server, A);
    let composer = page.composer.clone();
    let put = |text: &str| FetchRequest {
        id: FetchId(1),
        method: "PUT",
        url: format!("/api/sessions/{A}/prompt-draft"),
        headers: Vec::new(),
        body: Some(json!({"text": text, "images": []}).to_string()),
    };
    drop(composer.fetch(put("typing")));
    page.leave(Leave::Page);
    // The box's last flush comes after the page went.
    let flushed = composer.fetch(put("typed"));
    let image = AttachedImage {
        id: "img".into(),
        ordinal: 1.0,
        data: "AAAA".into(),
        media_type: "image/png".into(),
    };
    for text in ["one", "two", "three [Image #1]"] {
        let images: &[AttachedImage] = if text.contains("Image") {
            std::slice::from_ref(&image)
        } else {
            &[]
        };
        assert!(composer.save_to_draft(A, text, images));
    }
    assert!(result("the flush", flushed).is_some(), "it went out");
    until("the saves", || {
        server.draft(A)["images"]
            .as_array()
            .is_some_and(|a| a.len() == 1)
    });
    let draft = server.draft(A);
    assert_eq!(draft["text"], "typed\none\ntwo\nthree [Image #1]");
    assert_eq!(draft["images"][0]["data"], "AAAA");
}

/// GF183: `/plan <text>` on a waking tab: the mode is set (its reply is in)
/// before the message goes out.
#[test]
fn a_plan_message_goes_out_after_its_mode() {
    let rt = runtime(4);
    let server = Gated::new();
    let wake = server.hold_wake(A);
    let mode = server.hold(|r| r.url.ends_with("/mode"));
    let page = resting(&rt, &server, A);
    drop(page.composer.call(
        A,
        SessionCall::SetPermissionMode {
            mode: "plan".into(),
        },
    ));
    let sent = page.composer.call(A, message("plan this"));
    wake.open();
    until("the mode", || !server.seen("POST", "/mode").is_empty());
    a_moment();
    assert_eq!(messages(&server), [], "the mode isn't set yet");
    mode.open();
    assert_eq!(result("the send", sent), Some(json!({"ok": true})));
    assert_eq!(server.inputs(A), ["plan this"]);
}

/// GF769: `/plan <text>` on a waking tab is told once the mode is set, or
/// that it isn't.
#[test]
fn a_waking_tab_says_whether_plan_mode_is_on() {
    let rt = runtime(4);
    let server = Gated::new();
    let wake = server.hold_wake(A);
    let page = resting(&rt, &server, A);
    let on = page.composer.call(A, SessionCall::EnterPlan);
    wake.open();
    assert_eq!(result("plan mode", on), Some(json!({"ok": true})));
    assert_eq!(server.seen("POST", "/mode").len(), 1);
}

/// GF390: a card's answer given just after another tab was picked is for its
/// own session: the other one keeps its mode, and its rest.
#[test]
fn an_answer_after_a_tab_was_picked_leaves_that_tab_alone() {
    let rt = runtime(4);
    let server = Gated::new();
    let page = resting(&rt, &server, A);
    page.chat.switch_to(A);
    until("A", || page.chat.session_id().as_deref() == Some(A));
    let cards = LivePromptSource::new(page.transcripts.clone(), page.composer.clone());
    let card = cards.target(A).expect("the chat's cards");
    // The chat is busy meanwhile, so the pick is still to come.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    page.chat.act(move |_, _| {
        let _ = wait.recv_timeout(gate::LIMIT);
        Vec::new()
    });
    page.chat.rest_on(B);
    card.act(Box::new(|s, env| s.set_permission_mode("plan", env)));
    go.send(()).unwrap();
    until("B at rest", || {
        page.chat.resting().is_some_and(|r| r.session == B)
    });
    a_moment();
    assert!(page.chat.is_resting());
    assert_eq!(server.seen("POST", "/mode"), []);
    page.transcripts.set_chat(None);
}

/// GF309: a `!` command after the message that started the wake waits for
/// it too, and runs once, after the bind and the message.
#[test]
fn a_command_after_the_first_message_waits_for_the_wake() {
    let rt = runtime(4);
    let server = Gated::new();
    let wake = server.hold_wake(A);
    let page = resting(&rt, &server, A);
    let _sent = page.composer.call(A, message("a"));
    until("the wake", || !page.chat.is_resting());
    let bash = page.composer.fetch(bang(A, "ls"));
    a_moment();
    assert_eq!(server.seen("POST", "/bash"), [], "A isn't up");
    wake.open();
    assert!(result("the command", bash).is_some());
    let order: Vec<String> = server
        .log()
        .iter()
        .filter(|r| r.url.ends_with("/input") || r.url.ends_with("/bash"))
        .map(|r| r.url.rsplit('/').next().unwrap().to_owned())
        .collect();
    assert_eq!(order, ["input", "bash"]);
}

/// GF183: two messages sent while the tab wakes reach the server in the
/// order they were sent, every time.
#[test]
fn messages_sent_while_a_tab_wakes_arrive_in_order() {
    let rt = runtime(4);
    let mut swapped = 0;
    for _ in 0..200 {
        let server = Gated::new();
        let wake = server.hold_wake(A);
        let page = resting(&rt, &server, A);
        let _a = page.composer.call(A, message("a"));
        until("the wake", || !page.chat.is_resting());
        let _b = page.composer.call(A, message("b"));
        wake.open();
        until("both messages", || server.inputs(A).len() == 2);
        if server.inputs(A) != ["a", "b"] {
            swapped += 1;
        }
        page.transcripts.set_chat(None);
    }
    assert_eq!(swapped, 0, "of 200 runs, the second message overtook");
}

/// GF1106, the chat awake: a tab it switches to doesn't open, and "Try
/// again" binds it while the first request is still out.
#[test]
fn a_switch_that_gets_no_answer_can_be_tried_again() {
    let rt = runtime(4);
    let server = Gated::new();
    let page = resting(&rt, &server, A);
    let _a = page.composer.call(A, message("a"));
    until("the message", || server.inputs(A) == ["a"]);
    let first = AtomicBool::new(true);
    let stuck = server.hold(move |r| {
        r.url == "/api/sessions" && r.body["resume"] == B && first.swap(false, Ordering::SeqCst)
    });
    page.chat.switch_to(B);
    let slow = || page.chat.snapshot().slow_open;
    until("the notice", || slow() == Some(SlowOpen { again: true }));
    page.chat.open_again(B);
    until("the chat on B", || {
        page.chat.session_id().as_deref() == Some(B) && slow().is_none()
    });
    stuck.open();
    a_moment();
    assert_eq!(page.chat.session_id().as_deref(), Some(B));
    page.transcripts.set_chat(None);
}
