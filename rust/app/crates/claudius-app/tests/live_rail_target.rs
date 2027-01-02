//! The rail's [`LiveRail`] target with no chat mounted (U09f), or over a
//! chat with an empty session id (U09q): rules the live rail test (one
//! world, a mounted chat bound to a real session) can't reach.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use claudius_app::chat::LiveChat;
use claudius_app::rail::LiveRail;
use claudius_app::status::LiveStatus;
use claudius_app::targets::LiveComposer;
use claudius_app::transcripts::LiveTranscripts;
use claudius_client::queue::SendOpts;
use claudius_panels::RailTarget;
use claudius_transport::{Request, StreamResponse, Transport, TransportError};

/// `setGoal` without a session settles at once
/// (`if (!id) return { ok: false, error: "no active session" }`,
/// use-session.ts:7025-7026): with no chat mounted the promise is closed,
/// nothing waits on a resolution that can't come.
#[test]
fn set_goal_without_a_mounted_chat_settles_at_once() {
    let rail = LiveRail::new(LiveStatus::new(), None);
    let mut rx = rail.set_goal("Ship the rail".into());
    assert!(rx.try_recv().is_err(), "settled (closed), not pending");
    assert_eq!(rail.waiting(), 0);
}

/// A server that never answers: every request stays in flight, so the
/// mounted chat's boot never moves it from where the test puts it.
struct Silent;

#[async_trait]
impl Transport for Silent {
    async fn send(&self, _: Request) -> Result<StreamResponse, TransportError> {
        std::future::pending().await
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(Silent)
    }
}

/// The rail's `send` over a chat whose `sessionId` is `""` settles at once
/// and reaches nothing (`if (!id) return { ok: false, error: "no session" }`,
/// use-session.ts:5853: an empty id is falsy): the composer's call isn't
/// made, so no promise waits on it and the chat gets no action.
#[test]
fn send_over_a_chat_whose_session_id_is_empty_settles_at_once() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (chat, _effects) = LiveChat::spawn(
        rt.handle(),
        Arc::new(Silent),
        "ws-empty",
        "http://localhost/ws-empty",
        "/ws-empty",
    );
    let seq = chat.act(|s, _| {
        s.session_id = Some(String::new());
        Vec::new()
    });
    let t0 = Instant::now();
    while chat.snapshot().applied < seq {
        assert!(t0.elapsed() < Duration::from_secs(10), "the snapshot");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(chat.session_id().as_deref(), Some(""));

    let status = LiveStatus::new();
    status.set_chat(Some(chat.clone()));
    let transcripts = LiveTranscripts::new();
    transcripts.set_chat(Some(chat.clone()));
    let composer = Arc::new(LiveComposer::new(transcripts));
    let rail = LiveRail::new(status, Some(composer.clone()));

    let mut rx = rail.send("Add a todo".into(), Vec::new(), SendOpts::default());
    assert!(rx.try_recv().is_err(), "settled (closed), not pending");
    assert_eq!(composer.waiting(), 0, "no composer call waits");
    // No call reached the chat: the next action is numbered right after
    // the test's own.
    assert_eq!(chat.act(|_, _| Vec::new()), seq + 1);
    assert_eq!(chat.session_id().as_deref(), Some(""));
}
