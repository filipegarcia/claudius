//! The chat's right rail and goal banner over a live chat (U09b): a
//! [`RailTarget`] over the [`LiveChat`] the shell has mounted, as
//! `ChatSurface` hands `useSession()`'s state and actions to
//! `BackgroundTasksPanel` and `GoalBanner`.
//!
//! It reads, acts and fetches as the status line does ([`LiveStatus`],
//! the same mounted chat and change feed). Its `send` goes through the
//! composer's own call ([`LiveComposer`]), so the rail's prompts (the
//! add-todos append, a loop's cancel, the goal's opening prompt) go to the
//! shown session, or come back as not sent; so does its `setGoal`.
//!
//! Over the fixture (T07b2a) they read a [`FixtureShellRail`]: the shown
//! tab's session as the transcripts hold it, what the chat beside them
//! draws.

use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptSource;
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_composer::target::{ComposerTarget, SessionCall, closed};
use claudius_panels::RailTarget;
use claudius_status::{Act, StatusTarget};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::stream::BoxStream;
use serde_json::Value;

use crate::status::LiveStatus;
use crate::targets::LiveComposer;

/// The mounted live chat, for the rail and the goal banner.
pub struct LiveRail {
    status: LiveStatus,
    composer: Option<Arc<LiveComposer>>,
}

impl LiveRail {
    pub fn new(status: LiveStatus, composer: Option<Arc<LiveComposer>>) -> Self {
        LiveRail { status, composer }
    }

    /// The chat's calls still waiting on their promise.
    pub fn waiting(&self) -> usize {
        self.composer.as_ref().map_or(0, |c| c.waiting())
    }

    fn session_id(&self) -> Option<String> {
        let mut sid = None;
        self.status
            .read(&mut |s: &ChatState| sid = s.session_id.clone().filter(|s| !s.is_empty()));
        sid
    }
}

impl StatusTarget for LiveRail {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.status.read(f)
    }

    fn act(&self, f: Act) {
        self.status.act(f)
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        self.status.changes()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.status.fetch(req)
    }
}

impl RailTarget for LiveRail {
    fn send(
        &self,
        text: String,
        images: Vec<AttachedImage>,
        opts: SendOpts,
    ) -> oneshot::Receiver<Value> {
        match (&self.composer, self.session_id()) {
            (Some(c), Some(sid)) => c.call(&sid, SessionCall::Send { text, images, opts }),
            _ => closed(),
        }
    }

    fn set_goal(&self, text: String) -> oneshot::Receiver<Value> {
        match (&self.composer, self.session_id()) {
            (Some(c), Some(sid)) => c.call(&sid, SessionCall::SetGoal { text }),
            _ => closed(),
        }
    }

    fn start_goal(
        &self,
        goal: String,
        text: String,
        images: Vec<AttachedImage>,
        opts: SendOpts,
    ) -> Option<oneshot::Receiver<Value>> {
        let (Some(c), Some(sid)) = (&self.composer, self.session_id()) else {
            return Some(closed());
        };
        let send = SessionCall::Send { text, images, opts };
        // The banner reads only the goal's result: the send reports its own
        // failure in the chat.
        c.start_goal(&sid, goal, send, true).map(|(goal, _)| goal)
    }
}

/// The rail and the goal banner over the fixture (T07b2a): the shown tab's
/// session as the shell's transcripts hold it (its todos, tasks, tools,
/// usage and goal, the state its transcript and banners draw), told which
/// tab shows as the status line's target is ([`StatusTarget::show`]). Its
/// requests and actions go to the status line's fixture target (answered
/// and recorded there); there is no chat to send a prompt or a goal to.
pub struct FixtureShellRail {
    transcripts: Arc<dyn TranscriptSource>,
    status: Arc<dyn StatusTarget>,
    shown: Arc<Mutex<Option<String>>>,
    subscribers: Mutex<Vec<UnboundedSender<()>>>,
}

impl FixtureShellRail {
    /// Over the shell's `transcripts`, `status` answering its requests.
    pub fn new(transcripts: Arc<dyn TranscriptSource>, status: Arc<dyn StatusTarget>) -> Arc<Self> {
        Arc::new(FixtureShellRail {
            transcripts,
            status,
            shown: Arc::new(Mutex::new(None)),
            subscribers: Mutex::new(Vec::new()),
        })
    }

    /// The tab it reads.
    pub fn shown(&self) -> Option<String> {
        self.shown.lock().unwrap().clone()
    }
}

impl StatusTarget for FixtureShellRail {
    /// The shown tab's state, bound to it: a replayed transcript has no
    /// stream that bound it (`bindToSession`), and the fixture's chat is
    /// the tab's session (as the session header and the status line take
    /// it).
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        let Some(id) = self.shown() else {
            return false;
        };
        self.transcripts.read(&id, &mut |s| {
            if s.session_id.as_deref().is_some_and(|x| !x.is_empty()) {
                f(s);
            } else {
                let mut bound = s.clone();
                bound.session_id = Some(id.clone());
                f(&bound);
            }
        })
    }

    fn act(&self, f: Act) {
        self.status.act(f)
    }

    /// The shown session's transcript changes, and each change of tab.
    fn changes(&self) -> BoxStream<'static, ()> {
        let shown = self.shown.clone();
        let transcript = self.transcripts.subscribe().filter_map(move |c| {
            let hit = shown.lock().unwrap().as_deref() == Some(c.session_id.as_str());
            futures::future::ready(hit.then_some(()))
        });
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        futures::stream::select(transcript, rx).boxed()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.status.fetch(req)
    }

    fn show(&self, session: Option<&str>) {
        {
            let mut shown = self.shown.lock().unwrap();
            if shown.as_deref() == session {
                return;
            }
            *shown = session.map(str::to_owned);
        }
        self.subscribers
            .lock()
            .unwrap()
            .retain(|tx| tx.unbounded_send(()).is_ok());
    }
}

impl RailTarget for FixtureShellRail {
    fn send(
        &self,
        _text: String,
        _images: Vec<AttachedImage>,
        _opts: SendOpts,
    ) -> oneshot::Receiver<Value> {
        closed()
    }

    fn set_goal(&self, _text: String) -> oneshot::Receiver<Value> {
        closed()
    }
}

#[cfg(test)]
mod tests {
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_chat::script::Script;
    use claudius_status::FixtureStatus;
    use claudius_status::target::get;
    use futures::FutureExt as _;
    use futures::executor::block_on;
    use serde_json::json;

    use super::*;

    const A: &str = "a-session";
    const B: &str = "b-session";

    /// A and B in the transcripts, each with a goal_changed held back.
    fn rail() -> (
        Arc<FixtureShellRail>,
        Arc<FixtureTranscripts>,
        Arc<FixtureStatus>,
    ) {
        let transcripts = Arc::new(FixtureTranscripts::new());
        for id in [A, B] {
            let mut s = Script::new(id, 0.0);
            s.ready().replay_done();
            let history = s.take();
            s.event(
                json!({"type": "goal_changed", "goal": format!("goal of {id}"),
                "achieved": false, "summary": null, "setAt": 1.0, "achievedAt": null}),
            );
            transcripts.insert_streaming(id, &history, s.lines());
        }
        let status = FixtureStatus::with_state(None);
        let source: Arc<dyn TranscriptSource> = transcripts.clone();
        (
            FixtureShellRail::new(source, status.clone()),
            transcripts,
            status,
        )
    }

    /// The shown session's goal text (`None`: nothing read).
    fn goal(rail: &FixtureShellRail) -> Option<Option<Value>> {
        let mut out = None;
        rail.read(&mut |s| out = Some(s.goal.as_ref().map(|g| g.text.clone())));
        out
    }

    #[test]
    fn it_reads_the_shown_tabs_transcript() {
        let (rail, transcripts, _) = rail();
        assert!(!rail.read(&mut |_| {}), "no tab shown, nothing read");
        rail.show(Some(A));
        // Bound to the tab, as the replayed transcript isn't.
        let mut unbound = None;
        assert!(transcripts.read(A, &mut |s| unbound = Some(s.session_id.clone())));
        assert_eq!(unbound, Some(None));
        let mut sid = None;
        assert!(rail.read(&mut |s| sid = s.session_id.clone()));
        assert_eq!(sid.as_deref(), Some(A));
        assert_eq!(goal(&rail), Some(None));
        transcripts.advance(A);
        assert_eq!(goal(&rail), Some(Some(json!(format!("goal of {A}")))));
        rail.show(Some(B));
        assert_eq!(goal(&rail), Some(None), "B's goal hasn't landed");
        rail.show(Some("not-held"));
        assert!(!rail.read(&mut |_| {}), "a tab the transcripts don't hold");
        rail.show(None);
        assert!(!rail.read(&mut |_| {}));
    }

    #[test]
    fn it_wakes_on_the_shown_sessions_changes_and_a_new_tab() {
        let (rail, transcripts, _) = rail();
        rail.show(Some(A));
        let mut changes = rail.changes();
        assert!(changes.next().now_or_never().is_none(), "nothing yet");
        transcripts.advance(B);
        assert!(
            changes.next().now_or_never().is_none(),
            "another session's change"
        );
        transcripts.advance(A);
        assert_eq!(changes.next().now_or_never(), Some(Some(())));
        rail.show(Some(A));
        assert!(changes.next().now_or_never().is_none(), "the same tab");
        rail.show(Some(B));
        assert_eq!(changes.next().now_or_never(), Some(Some(())));
    }

    #[test]
    fn requests_go_to_the_status_target_and_prompts_nowhere() {
        let (rail, _, status) = rail();
        rail.show(Some(A));
        status.reply("/api/x", 200, json!({"ok": true}));
        match block_on(rail.fetch(get("/api/x"))) {
            Ok(FetchOutcome::Response { status, body }) => {
                assert_eq!((status, body.as_str()), (200, r#"{"ok":true}"#));
            }
            other => panic!("{other:?}"),
        }
        assert!(block_on(rail.send("hi".into(), Vec::new(), SendOpts::default())).is_err());
        assert!(block_on(rail.set_goal("ship it".into())).is_err());
    }
}
