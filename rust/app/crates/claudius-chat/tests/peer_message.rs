//! Peer message hover tooltip and `↗` open-sender link (U21p5), covering
//! `tests/e2e/cc-parity-2.1.247-peer-message-collapse.spec.ts:262-330`.

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::Role as AxRole;
use claudius_a11y::probe;
use claudius_chat::TranscriptView;
use claudius_chat::rows::Row;
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::view::RowAction;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, PeerInfo, Role};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;

#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    replies: Mutex<VecDeque<FetchOutcome>>,
    requests: Mutex<Vec<FetchRequest>>,
}

impl Source {
    fn set(&self, f: impl FnOnce(&mut ChatState)) {
        let mut s = self.state.lock().unwrap();
        f(s.get_or_insert_with(|| ChatState::new("tab")));
        drop(s);
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "tab".into(),
            });
        }
    }

    fn enqueue_reply(&self, status: u16, body: &str) {
        self.replies
            .lock()
            .unwrap()
            .push_back(FetchOutcome::Response {
                status,
                body: body.into(),
            });
    }

    fn requests(&self) -> Vec<(String, &'static str)> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| (r.url.clone(), r.method))
            .collect()
    }
}

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        match &*self.state.lock().unwrap() {
            Some(s) => {
                f(s);
                true
            }
            None => false,
        }
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.requests.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        if let Some(o) = self.replies.lock().unwrap().pop_front() {
            let _ = tx.send(o);
        }
        Some(rx)
    }
}

fn app() -> TestAppContext {
    probe::enable();
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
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

fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    workspace_id: Option<&str>,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let ws = workspace_id.map(str::to_owned);
    let (view, cx) = app.add_window_view(move |window, cx| {
        window.resize(size(px(900.), px(600.)));
        let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
        v.set_workspace_id(ws, cx);
        v
    });
    settle(cx);
    (view, cx)
}

fn peer_message(uuid: &str, peer: PeerInfo, body: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text(body)]);
    m.created_at = Some(1_790_900_041_000.0);
    m.peer = Some(peer);
    Arc::new(m)
}

fn is_peer_open(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, uuid: &str) -> bool {
    view.read_with(cx, |v, _| {
        v.transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::User(u) if u.uuid == uuid => u.peer.as_ref().map(|p| p.open),
                _ => None,
            })
            .expect("peer row")
    })
}

fn press_key(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

#[test]
fn hover_explains_peer_message_and_open_link_navigates_to_transcript() {
    let sender_id = "d7cd522c-97aa-4af7-8e30-8cecd23aa78e";
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.messages.push(peer_message(
            "peer-1",
            PeerInfo {
                from: "uds:/tmp/cc-socks/99549.sock".into(),
                name: Some("afrexim-99".into()),
                pid: None,
                msg_id: None,
            },
            "Deploy finished successfully.\nAll 412 checks passed.",
        ));
    });
    src.enqueue_reply(
        200,
        &format!(
            r#"{{"source":{{"sessionId":"{sender_id}","cwd":"/work/afrexim","name":"afrexim-99","live":true,"hostedHere":false,"workspaceId":null}}}}"#
        ),
    );

    let mut app = app();
    let (view, cx) = open(&mut app, &src, Some("wks_a1b2c3d4e5f6"));

    assert!(
        cx.debug_bounds("user-message-peer-tooltip").is_none(),
        "no tooltip before hover"
    );
    assert!(src.requests().is_empty(), "lazy lookup: none before hover");

    let header = cx.debug_bounds("peer-header").expect("peer-header bounds");
    cx.simulate_mouse_move(header.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);

    assert!(
        cx.debug_bounds("user-message-peer-tooltip").is_some(),
        "peer hover tooltip opens"
    );
    assert!(
        cx.debug_bounds("tooltip: Scroll to this message").is_none(),
        "bubble's native tooltip does not stack on top"
    );

    let tip = view
        .read_with(cx, |v, _| v.peer_tooltip_content("peer-1"))
        .expect("tooltip content");
    assert_eq!(tip.heading, "Message from another session");
    assert_eq!(tip.sender, "afrexim-99");
    assert_eq!(tip.project.as_deref(), Some("afrexim"));
    assert_eq!(tip.session_short.as_deref(), Some("d7cd522c"));
    assert!(tip.status.contains("Running in another process"));
    assert_eq!(tip.toggle_hint, "Click the row to expand the full message.");

    let reqs = src.requests();
    assert_eq!(reqs.len(), 1, "one peer-source lookup");
    assert_eq!(reqs[0].1, "GET");
    assert!(reqs[0].0.starts_with("/api/sessions/peer-source?"));
    assert!(
        reqs[0]
            .0
            .contains("from=uds%3A%2Ftmp%2Fcc-socks%2F99549.sock")
    );
    assert!(
        reqs[0]
            .0
            .contains("snippet=Deploy%20finished%20successfully.%0AAll%20412%20checks%20passed.")
    );

    // Re-hovering uses the 60s cache (no duplicate request).
    cx.simulate_mouse_move(gpui::point(px(1.), px(1.)), None, Modifiers::none());
    settle(cx);
    cx.simulate_mouse_move(header.center(), None, Modifiers::none());
    settle(cx);
    assert_eq!(src.requests().len(), 1, "cached lookup reused");

    // Accessibility check on the `↗` open-sender button: a `<button>` named
    // by its `aria-label` (PeerMessageHeader.tsx:145-153), not a link
    // (T07b2d6g).
    let link_node = cx
        .update(|window, _| probe::find(window, "peer-open-peer-1"))
        .expect("peer-open a11y node");
    assert_eq!(link_node.role(), Some(AxRole::Button));
    assert_eq!(link_node.name(), Some("Open afrexim-99's session"));
    assert!(link_node.focusable());
    assert!(link_node.clickable());
    assert!(!link_node.disabled());

    // Clicking `↗` navigates to the read-only transcript and does NOT toggle collapse.
    assert!(!is_peer_open(&view, cx, "peer-1"));
    let open_bounds = cx
        .debug_bounds("user-message-peer-open")
        .expect("user-message-peer-open bounds");
    cx.simulate_click(open_bounds.center(), Modifiers::none());
    settle(cx);

    assert!(
        !is_peer_open(&view, cx, "peer-1"),
        "clicking ↗ must not toggle peer collapse"
    );
    let actions = view.read_with(cx, |v, _| v.row_actions().to_vec());
    assert_eq!(
        actions,
        vec![RowAction::Navigate(format!(
            "/wks_a1b2c3d4e5f6/sessions/{sender_id}?dir=%2Fwork%2Fafrexim"
        ))]
    );
}

#[test]
fn open_link_keyboard_enter_and_same_vs_cross_workspace_chat_navigation() {
    // Same workspace: pressing Enter on `↗` emits JumpToSession without toggling collapse.
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.messages.push(peer_message(
            "peer-same",
            PeerInfo {
                from: "uds:/tmp/cc-socks/1.sock".into(),
                name: Some("payments-7c".into()),
                pid: Some(48211.0),
                msg_id: Some("m-1".into()),
            },
            "Keep recordPayment signature as-is.",
        ));
    });
    src.enqueue_reply(
        200,
        r#"{"source":{"sessionId":"sess-same","cwd":"/work/app","name":"payments-7c","live":true,"hostedHere":true,"workspaceId":"wks_a1b2c3d4e5f6"}}"#,
    );

    let mut app = app();
    let (view, cx) = open(&mut app, &src, Some("wks_a1b2c3d4e5f6"));

    // Tab to the peer toggle button (1st stop), then Tab to the `↗` link (2nd stop).
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
    press_key(cx, "enter");

    assert!(
        !is_peer_open(&view, cx, "peer-same"),
        "pressing Enter on ↗ must not toggle collapse"
    );
    let actions = view.read_with(cx, |v, _| v.row_actions().to_vec());
    assert_eq!(actions, vec![RowAction::JumpToSession("sess-same".into())]);

    // Cross-workspace chat: navigates to `/<otherWs>?session=<id>`.
    let src2 = Arc::new(Source::default());
    src2.set(|s| {
        s.messages.push(peer_message(
            "peer-cross",
            PeerInfo {
                from: "uds:/tmp/cc-socks/2.sock".into(),
                name: Some("other-ws".into()),
                pid: None,
                msg_id: None,
            },
            "Cross-workspace ping.",
        ));
    });
    src2.enqueue_reply(
        200,
        r#"{"source":{"sessionId":"sess-other","cwd":"/work/other","name":"other-ws","live":false,"hostedHere":false,"workspaceId":"wks_other1234567"}}"#,
    );
    let (view2, cx2) = open(&mut app, &src2, Some("wks_a1b2c3d4e5f6"));
    let open_bounds2 = cx2
        .debug_bounds("user-message-peer-open")
        .expect("cross-ws open link bounds");
    cx2.simulate_click(open_bounds2.center(), Modifiers::none());
    settle(cx2);

    assert!(!is_peer_open(&view2, cx2, "peer-cross"));
    let actions2 = view2.read_with(cx2, |v, _| v.row_actions().to_vec());
    assert_eq!(
        actions2,
        vec![RowAction::Navigate(
            "/wks_other1234567?session=sess-other".into()
        )]
    );
}

#[test]
fn open_link_hidden_when_unlookupable_and_disabled_when_missing() {
    // 1. Unlookupable peer message (non-uds `from`, no pid/msg_id, blank body) -> no `↗` link.
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.messages.push(peer_message(
            "peer-no-key",
            PeerInfo {
                from: "local_1".into(),
                name: Some("ghost".into()),
                pid: None,
                msg_id: None,
            },
            "   ",
        ));
    });
    let mut app = app();
    let (view, cx) = open(&mut app, &src, Some("wks_a1b2c3d4e5f6"));
    assert!(
        cx.debug_bounds("user-message-peer-open").is_none(),
        "↗ link must be hidden when peer cannot be looked up"
    );
    let tip = view
        .read_with(cx, |v, _| v.peer_tooltip_content("peer-no-key"))
        .unwrap();
    assert_eq!(
        tip.status,
        "This message doesn't carry enough detail to trace its sender."
    );

    // 2. Linkable peer message whose lookup returns `source: null` -> `↗` is disabled.
    let src2 = Arc::new(Source::default());
    src2.set(|s| {
        s.messages.push(peer_message(
            "peer-missing",
            PeerInfo {
                from: "uds:/tmp/cc-socks/99.sock".into(),
                name: Some("gone".into()),
                pid: None,
                msg_id: None,
            },
            "Goodbye.",
        ));
    });
    src2.enqueue_reply(200, r#"{"source":null}"#);

    let (view2, cx2) = open(&mut app, &src2, Some("wks_a1b2c3d4e5f6"));
    let header = cx2.debug_bounds("peer-header").expect("peer-header bounds");
    cx2.simulate_mouse_move(header.center(), None, Modifiers::none());
    settle(cx2);

    let tip2 = view2
        .read_with(cx2, |v, _| v.peer_tooltip_content("peer-missing"))
        .unwrap();
    assert_eq!(
        tip2.status,
        "Couldn't find the sender session — it may have been deleted."
    );
    let node = cx2
        .update(|window, _| probe::find(window, "peer-open-peer-missing"))
        .expect("disabled peer-open node");
    assert_eq!(node.role(), Some(AxRole::Button));
    assert!(node.disabled(), "missing sender disables ↗");
    // A `<button disabled>`: nothing to focus or click (T07b2d6g).
    assert!(!node.focusable() && !node.clickable());
}
