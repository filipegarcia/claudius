//! A draft the server can't save (GF969): kept over a tab switch, with a
//! notice, and saved once the server works again; a sent message whose draft
//! can't be removed doesn't come back. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use resting_shell::gate::Gated;
use resting_shell::*;
use serde_json::json;

const NOTICE: &str = "composer-draft-not-saved";

/// While it is set, no draft can be read or written.
fn failing(server: &Gated) -> Arc<AtomicBool> {
    let fails = Arc::new(AtomicBool::new(false));
    let f = fails.clone();
    server.answer(move |r| {
        let draft = r.url.ends_with("/prompt-draft") && f.load(Ordering::SeqCst);
        draft.then(|| (500, json!({"error": "database is locked"})))
    });
    fails
}

#[test]
fn an_unsaved_draft_survives_a_tab_switch_and_is_saved_later() {
    let server = Gated::new();
    let fails = failing(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    fails.store(true, Ordering::SeqCst);
    type_in(&shell, cx, "half a thought");
    wait(cx, "the notice", |cx| cx.debug_bounds(NOTICE).is_some());
    tab(&shell, cx, 2);
    wait(cx, "B's box", |cx| {
        cx.read(|cx| box_of(shell.read(cx), cx).0.as_deref() == Some(B))
    });
    assert!(cx.debug_bounds(NOTICE).is_none(), "B's draft is fine");
    tab(&shell, cx, 1);
    wait(cx, "A's text", |cx| {
        cx.read(|cx| box_of(shell.read(cx), cx).1 == "half a thought")
    });
    assert!(cx.debug_bounds(NOTICE).is_some());
    fails.store(false, Ordering::SeqCst);
    wait(cx, "the save", |_| {
        server.draft(A)["text"] == "half a thought"
    });
    wait(cx, "the notice gone", |cx| {
        cx.debug_bounds(NOTICE).is_none()
    });
}

#[test]
fn a_sent_message_is_not_a_draft_again() {
    let server = Gated::new();
    let fails = failing(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    type_in(&shell, cx, "sent");
    wait(cx, "the saved draft", |_| server.draft(A)["text"] == "sent");
    fails.store(true, Ordering::SeqCst);
    submit(&shell, cx);
    wait(cx, "the message", |_| server.inputs(A) == ["sent"]);
    wait(cx, "the failed removal", |_| {
        !server.seen("DELETE", "/prompt-draft").is_empty()
    });
    tab(&shell, cx, 2);
    wait(cx, "B's box", |cx| {
        cx.read(|cx| box_of(shell.read(cx), cx).0.as_deref() == Some(B))
    });
    tab(&shell, cx, 1);
    a_moment(cx);
    let (id, text, _) = cx.read(|cx| box_of(shell.read(cx), cx));
    assert_eq!((id.as_deref(), text.as_str()), (Some(A), ""));
    fails.store(false, Ordering::SeqCst);
    wait(cx, "the removal", |_| server.draft(A)["text"] == "");
}
