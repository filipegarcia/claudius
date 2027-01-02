//! Quitting with messages on their way (GF724, GF727): what hasn't left goes
//! to its session's draft, what the server took doesn't. The whole shell
//! over a held server. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use claudius_app::shell::Shell;
use claudius_client::effect::{FetchId, FetchRequest};
use claudius_composer::model::Incoming;
use gpui::{Entity, TestAppContext, VisualTestContext};
use resting_shell::gate::{Gated, until};
use resting_shell::*;
use serde_json::json;

/// The app's quit handler, and how often it stopped the engine: each time
/// after the windows went and before the guard was dropped.
fn quits(app: &mut TestAppContext) -> Arc<AtomicUsize> {
    struct Held(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl Drop for Held {
        fn drop(&mut self) {
            assert_eq!(self.0.load(Ordering::SeqCst), 1, "before the stop");
            self.1.fetch_add(10, Ordering::SeqCst);
        }
    }
    let stops = Arc::new(AtomicUsize::new(0));
    let hidden = Arc::new(AtomicUsize::new(0));
    let (n, seen, h) = (stops.clone(), hidden.clone(), hidden.clone());
    let held = Held(stops.clone(), hidden);
    app.update(|cx| {
        let hide = move || {
            h.fetch_add(1, Ordering::SeqCst);
        };
        let stop = move || {
            assert_eq!(seen.load(Ordering::SeqCst), 1, "the windows first");
            n.fetch_add(1, Ordering::SeqCst);
        };
        claudius_app::quit::on_quit(hide, stop, held, cx);
    });
    stops
}

/// Sends `text` with a picture.
fn send_with_picture(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    type_in(shell, cx, text);
    let c = cx.read(|cx| shell.read(cx).composer().unwrap());
    c.update_in(cx, |v, window, cx| {
        let picture = Incoming::Image {
            path: None,
            name: "a.png".into(),
            media_type: "image/png".into(),
            size: 3,
            data: Some("AAAA".into()),
        };
        v.ingest(vec![picture], window, cx);
    });
    settle(cx);
    submit(shell, cx);
}

fn wake(shell: &Entity<Shell>, cx: &mut VisualTestContext, server: &Gated) {
    type_in(shell, cx, "first");
    submit(shell, cx);
    wait(cx, "the first message", |_| server.inputs(A) == ["first"]);
}

#[test]
fn a_message_behind_a_mode_change_goes_to_the_draft() {
    let server = Gated::new();
    let mut app = app();
    let stops = quits(&mut app);
    let data = Data::new(&server);
    let quitting = app.clone();
    let (shell, cx) = open(&mut app, data.clone());
    wake(&shell, cx, &server);
    let _mode = server.hold(|r| r.url.ends_with("/mode"));
    let mode = FetchRequest {
        id: FetchId(1),
        method: "POST",
        url: format!("/api/sessions/{A}/mode"),
        headers: Vec::new(),
        body: Some(json!({"mode": "plan"}).to_string()),
    };
    let chat = cx.read(|cx| shell.read(cx).live_chat().unwrap().clone());
    drop(chat.fetch(mode));
    drop(chat);
    send_with_picture(&shell, cx, "held back");
    type_in(&shell, cx, "half a thought");
    drop(shell);
    // This frees `cx` too.
    quitting.quit();
    let draft = server.draft(A);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    let text = draft["text"].as_str().unwrap();
    assert!(text.starts_with("half a thought\nheld back"), "{draft}");
    assert_eq!(draft["images"].as_array().map(Vec::len), Some(1));
    assert_eq!(server.inputs(A), ["first"]);
}

#[test]
fn a_message_the_server_takes_isnt_in_the_draft() {
    let server = Gated::new();
    let mut app = app();
    let _stops = quits(&mut app);
    let data = Data::new(&server);
    let quitting = app.clone();
    let (shell, cx) = open(&mut app, data.clone());
    wake(&shell, cx, &server);
    let gate = server.hold(|r| r.body["text"] == "taken");
    for text in ["taken", "behind it"] {
        type_in(&shell, cx, text);
        submit(&shell, cx);
    }
    wait(cx, "the message out", |_| server.inputs(A).len() == 2);
    drop(shell);
    let answer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        gate.open();
    });
    // This frees `cx` too.
    quitting.quit();
    answer.join().unwrap();
    assert_eq!(server.draft(A)["text"], "behind it");
    assert_eq!(server.inputs(A), ["first", "taken"]);
}

#[test]
fn a_message_for_a_tab_still_waking_goes_to_the_draft() {
    let server = Gated::new();
    let mut app = app();
    let _stops = quits(&mut app);
    let data = Data::new(&server);
    let quitting = app.clone();
    let (shell, cx) = open(&mut app, data.clone());
    let _wake = server.hold_wake(A);
    type_in(&shell, cx, "wake up");
    submit(&shell, cx);
    until("the resume", || {
        !server.seen("POST", "/api/sessions").is_empty()
    });
    drop(shell);
    // This frees `cx` too.
    quitting.quit();
    assert_eq!(server.draft(A)["text"], "wake up");
    assert!(server.inputs(A).is_empty());
}

/// GF945: a queued message's Edit has taken the row off the queue; quitting
/// before its answer puts the message in the draft.
#[test]
fn a_queued_message_being_edited_goes_to_the_draft() {
    let server = Gated::new();
    server.answer(|r| {
        (r.method == "DELETE" && r.url.contains("/queue/")).then(|| {
            let images =
                json!([{"id": "i1", "ordinal": 1, "data": "AAAA", "mediaType": "image/png"}]);
            (200, json!({"text": "edit me [Image #1]", "images": images}))
        })
    });
    server.answer(|r| {
        let row = json!({"uuid": "q1", "text": "edit me [Image #1]", "hasImages": true});
        r.url.contains(&format!("/{A}/stream")).then(|| {
            (
                200,
                json!([{"type": "queue:updated", "sessionId": A, "queue": [row]}]),
            )
        })
    });
    let mut app = app();
    let _stops = quits(&mut app);
    let data = Data::new(&server);
    let quitting = app.clone();
    let (shell, cx) = open(&mut app, data.clone());
    wake(&shell, cx, &server);
    wait(cx, "the queue", |cx| {
        cx.debug_bounds("queue-edit-0").is_some()
    });
    let gate = server.hold(|r| r.method == "DELETE");
    click(cx, "queue-edit-0");
    wait(cx, "the edit", |_| !server.seen("DELETE", "/q1").is_empty());
    drop(shell);
    let answer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        gate.open();
    });
    // This frees `cx` too.
    quitting.quit();
    answer.join().unwrap();
    let draft = server.draft(A);
    assert_eq!(draft["text"], "edit me [Image #1]", "{draft}");
    assert_eq!(draft["images"].as_array().map(Vec::len), Some(1));
}
