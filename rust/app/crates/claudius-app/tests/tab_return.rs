//! GF398: back on a tab whose session is bound and replayed anew, the
//! transcript is at its end with no "Restore files" dialog, whether its view
//! reads the two together or one after the other. Over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, never the real
//! `claude`). macOS (the CoreText text system).
//!
//! One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::ShellData;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptView;
use claudius_gpui_theme::ThemeName;
use futures::executor::block_on;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::{wait_for, world};

const LIMIT: Duration = Duration::from_secs(30);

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

/// The chat shows `session`, its `messages` all there. `each` runs for every
/// snapshot on the way.
fn shows(chat: &LiveChat, session: &str, messages: usize, mut each: impl FnMut()) {
    let t0 = Instant::now();
    loop {
        each();
        let s = chat.state();
        if s.session_id.as_deref() == Some(session)
            && !s.replaying
            && !s.catching_up
            && s.messages.len() >= messages
        {
            return each();
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {session}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Scrolled up, with a dialog open.
fn read_further_up(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, prompt: &str) {
    view.update(cx, |v, cx| {
        v.jump_to_message(prompt, cx);
        v.restore_files(prompt, cx);
    });
    settle(cx);
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.list_state().is_following_tail());
        assert!(v.rewind().is_some());
    });
}

fn assert_starts_over(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, when: &str) {
    settle(cx);
    cx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.transcript().rows.is_empty(), "{when}");
        assert!(v.list_state().is_following_tail(), "{when}: at the end");
        assert!(v.rewind().is_none(), "{when}: no dialog");
    });
}

#[test]
fn a_tab_bound_again_is_at_its_end_without_its_old_dialog() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    let sid = block_on(w.data.create_session(&ws)).unwrap();
    let other = block_on(w.data.create_session(&ws)).unwrap();
    let href = format!("http://localhost/{ws}?session={sid}");
    let chat = w
        .data
        .open_chat(&ws, &href, &format!("/{ws}"))
        .unwrap()
        .chat;
    shows(&chat, &sid, 0, || ());
    for i in 0..4 {
        let before = chat.state().messages.len();
        w.input(&ws, &sid, &format!("prompt {i}\n{}", "line\n\n".repeat(30)));
        wait_for("the turn's end", LIMIT, || {
            let s = chat.state();
            (!s.pending && s.messages.len() >= before + 2).then_some(())
        });
    }
    let count = chat.state().messages.len();
    let src = LiveTranscripts::new();
    src.set_chat(Some(chat.clone()));

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let (source, tab) = (Arc::new(src.clone()), sid.clone());
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, tab, ThemeName::Dark, cx));
    cx.simulate_resize(size(px(800.), px(500.)));
    settle(cx);
    let prompt = chat.state().messages[0].uuid.clone();

    for together in [true, false] {
        read_further_up(&view, cx, &prompt);
        chat.switch_to(&other);
        shows(&chat, &other, 0, || ());
        src.changed();
        cx.run_until_parked();

        chat.switch_to(&sid);
        if together {
            shows(&chat, &sid, count, || ());
            src.changed();
        } else {
            shows(&chat, &sid, count, || {
                src.changed();
                cx.run_until_parked();
            });
        }
        let when = if together { "together" } else { "apart" };
        assert_starts_over(&view, cx, when);
    }
}
