//! The chat route's transcript over a live chat (U04h): a
//! [`TranscriptSource`] over the [`LiveChat`] the shell has mounted, as
//! `ChatSurface` hands `useSession()`'s `messages` to `MessageList`.
//!
//! The shell sets the mounted chat ([`LiveTranscripts::set_chat`]) and
//! forwards each new snapshot ([`LiveTranscripts::changed`]); a view reads
//! the chat's latest published state while the chat is bound to its
//! session, and nothing otherwise (another session's tab shows the live
//! card until the chat switches to it).
//!
//! **Change hints (U05d, U04d, U05w).** The chat's snapshots share every
//! message an event didn't write (`ChatState::messages` holds `Arc`s,
//! copied on write), so a message whose `Arc` two snapshots share is
//! unchanged between them. Each new snapshot read is diffed against the
//! last one ([`changed_between`]): the same message at each index and
//! nothing else the transcript reads changed → [`Changed::Messages`] of the
//! indices whose `Arc` differs (a stream delta names its reply alone); a
//! message appended, a system entry appended or edited, the turn's start
//! or end, a card's task or progress, a goal or suggestion badge (U05y1) →
//! [`Changed::Parts`]; anything else (a message removed or moved, a session
//! switch) → [`Changed::Everything`]. A reader that saw an older revision
//! gets the union of the changes since, while the log reaches back
//! ([`CHANGE_LOG`]).
//!
//! **A resting chat (U23).** While the chat rests on a restored tab
//! ([`LiveChat::resting`]), the tab's session reads the picture of its
//! transcript off disk, and a change of the picture (it landed, the strip
//! moved) wakes its readers like a snapshot does.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_chat::source::{Changed, Revision, changed_between, new_epoch};
use claudius_chat::splash::SplashSave;
use claudius_chat::{TranscriptChange, TranscriptSource};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;

use crate::chat::LiveChat;

#[derive(Default)]
struct Inner {
    chat: Option<LiveChat>,
    /// The session the readers were last told of.
    told: Option<String>,
    subscribers: Vec<UnboundedSender<TranscriptChange>>,
    revisions: Revisions,
}

/// How many snapshot reads a reader may fall behind and still be told
/// what changed; further behind, everything did.
const CHANGE_LOG: usize = 64;

/// The revisions the source hands out: one per snapshot read, the same
/// one for the same snapshot read again.
struct Revisions {
    /// This source's line of history (its revisions mean nothing to
    /// another source).
    epoch: u64,
    /// The last snapshot read, and its revision. Held, so its address
    /// can't be reused and no message it shares with a later snapshot can
    /// have been written in place (the chat's write copies a shared one).
    last: Option<(Arc<ChatState>, u64)>,
    /// What changed into each of the last [`CHANGE_LOG`] revisions from
    /// the one before, oldest first.
    log: VecDeque<(u64, Changed)>,
}

impl Default for Revisions {
    fn default() -> Self {
        Revisions {
            epoch: new_epoch(),
            last: None,
            log: VecDeque::new(),
        }
    }
}

impl Revisions {
    /// `state`'s revision, and what changed since `since`.
    fn read(&mut self, state: &Arc<ChatState>, since: Option<Revision>) -> (Revision, Changed) {
        let rev = match &self.last {
            Some((last, rev)) if Arc::ptr_eq(last, state) => *rev,
            Some((last, rev)) => {
                self.log.push_back((rev + 1, changed_between(last, state)));
                if self.log.len() > CHANGE_LOG {
                    self.log.pop_front();
                }
                rev + 1
            }
            None => 1,
        };
        self.last = Some((state.clone(), rev));
        let changed = match since {
            Some(s) if s.epoch == self.epoch && s.rev <= rev => self.since(s.rev, rev),
            _ => Changed::Everything,
        };
        let rev = Revision {
            epoch: self.epoch,
            rev,
        };
        (rev, changed)
    }

    /// The changes after revision `from` up to `to` (the last: the log
    /// holds nothing newer), together; everything when the log doesn't
    /// reach back that far.
    fn since(&self, from: u64, to: u64) -> Changed {
        if from == to {
            return Changed::Nothing;
        }
        match self.log.front() {
            Some((first, _)) if *first <= from + 1 => self
                .log
                .iter()
                .filter(|(r, _)| *r > from)
                .fold(Changed::Nothing, |acc, (_, c)| acc.then(c.clone())),
            _ => Changed::Everything,
        }
    }
}

/// The mounted live chat's transcript.
#[derive(Clone, Default)]
pub struct LiveTranscripts {
    inner: Arc<Mutex<Inner>>,
}

impl LiveTranscripts {
    pub fn new() -> Self {
        Self::default()
    }

    /// The mounted chat, if any.
    pub fn chat(&self) -> Option<LiveChat> {
        self.inner.lock().unwrap().chat.clone()
    }

    /// The chat the route mounted, or `None` once it unmounts. The old and
    /// the new chat's sessions read again; setting the same chat is a no-op.
    pub fn set_chat(&self, chat: Option<LiveChat>) {
        let old = {
            let mut inner = self.inner.lock().unwrap();
            if chat.is_none() {
                // They hold the chat's last state, all its messages (GP08).
                inner.revisions = Revisions::default();
            }
            let same = match (&inner.chat, &chat) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            std::mem::replace(&mut inner.chat, chat)
        };
        let old = old.as_ref().and_then(LiveChat::shown_session);
        let told = self.inner.lock().unwrap().told.take();
        if let Some(id) = told.clone().filter(|id| old.as_ref() != Some(id)) {
            self.send(id);
        }
        if let Some(id) = old {
            self.send(id);
        }
        self.changed();
    }

    /// The chat published a new snapshot: its bound session (or the one it
    /// rests on) reads again, and so does the one it left for it, which then
    /// has nothing: its view starts over when the chat comes back, as the
    /// page's does (GF398). Without that, a tab bound and replayed between
    /// two reads kept its old place and its old "Restore files" dialog.
    pub fn changed(&self) {
        let (id, left) = {
            let mut inner = self.inner.lock().unwrap();
            let id = inner.chat.as_ref().and_then(LiveChat::shown_session);
            let Some(id) = id else { return };
            let left = inner.told.replace(id.clone()).filter(|t| *t != id);
            (id, left)
        };
        if let Some(left) = left {
            self.send(left);
        }
        self.send(id);
    }

    fn send(&self, session_id: String) {
        let change = TranscriptChange { session_id };
        self.inner
            .lock()
            .unwrap()
            .subscribers
            .retain(|tx| tx.unbounded_send(change.clone()).is_ok());
    }
}

/// What `session_id` reads on the chat: its state while it is the one on
/// screen.
pub(crate) fn shown_state(chat: &LiveChat, session_id: &str) -> Option<Arc<ChatState>> {
    let snap = chat.snapshot();
    (snap.shown_session() == Some(session_id))
        .then(|| snap.shown_state())
        .flatten()
}

impl TranscriptSource for LiveTranscripts {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.read_since(session_id, None, &mut |state, _, _| f(state))
    }

    fn read_since(
        &self,
        session_id: &str,
        since: Option<Revision>,
        f: &mut dyn FnMut(&ChatState, Revision, &Changed),
    ) -> bool {
        let chat = self.inner.lock().unwrap().chat.clone();
        let Some(chat) = chat else { return false };
        let Some(state) = shown_state(&chat, session_id) else {
            return false;
        };
        let (rev, changed) = self.inner.lock().unwrap().revisions.read(&state, since);
        f(&state, rev, &changed);
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.inner.lock().unwrap().subscribers.push(tx);
        rx
    }

    /// The rows' own requests (U27: a prompt's Restore files and Rewind
    /// here) over the mounted chat's transport, as its page's `fetch`.
    /// A resting tab's go out too: they work on its transcript, off disk.
    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let chat = self.inner.lock().unwrap().chat.clone()?;
        Some(chat.fetch(req))
    }

    fn bash(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let chat = self.inner.lock().unwrap().chat.clone()?;
        Some(chat.bash(req))
    }

    /// The splash's `GET /api/splash-examples` (T07b2d), as [`Self::fetch`].
    fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.fetch(claudius_chat::splash::examples_request())
    }

    /// The splash editor's Save, `PUT /api/splash-examples` (T07b2d1).
    fn splash_save(&self, save: &SplashSave) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.fetch(claudius_chat::splash::save_request(save))
    }

    /// The splash editor's "Reset to defaults", `DELETE
    /// /api/splash-examples` (T07b2d1).
    fn splash_reset(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.fetch(claudius_chat::splash::reset_request())
    }

    /// Pages older history on the mounted live chat (`loadOlder()`, U10b2a).
    /// Resolves once the in-flight or newly started page load settles.
    fn load_older(&self, session_id: &str) -> Option<oneshot::Receiver<()>> {
        let chat = self.inner.lock().unwrap().chat.clone()?;
        if chat.is_resting() {
            return None;
        }
        let state = chat.state();
        if state.session_id.as_deref() != Some(session_id) {
            return None;
        }
        if !claudius_chat::text::truthy(state.has_more_above.as_ref()) {
            return None;
        }
        let target_seq = if state.loading_older {
            None
        } else {
            Some(chat.tell(session_id, |s, env| s.load_older(env)))
        };
        let mut rx = chat.changes();
        let (_, rt) = chat.transport();
        let (done_tx, done_rx) = oneshot::channel();
        rt.spawn(async move {
            loop {
                let done = {
                    let snap = rx.borrow();
                    let applied_ok = target_seq.is_none_or(|seq| snap.applied >= seq);
                    applied_ok && !snap.state.loading_older
                };
                if done {
                    let _ = done_tx.send(());
                    break;
                }
                if rx.changed().await.is_err() {
                    let _ = done_tx.send(());
                    break;
                }
            }
        });
        Some(done_rx)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use claudius_chat::source::{Changed, Parts, Revision};
    use claudius_client::state::{ChatState, Prompt};
    use claudius_client::task_status::TaskInfo;
    use claudius_client::{
        DisplayBlock, DisplayMessage, Role, SystemEntry, SystemEntryKind, ToolProgressInfo,
    };
    use serde_json::json;

    use super::{CHANGE_LOG, LiveTranscripts, Revisions, changed_between};

    fn message(uuid: &str, text: &str) -> Arc<DisplayMessage> {
        Arc::new(DisplayMessage::new(
            uuid,
            Role::Assistant,
            vec![DisplayBlock::text(text)],
        ))
    }

    /// A session of four messages and a subagent trail.
    fn base() -> ChatState {
        let mut s = ChatState::new("tab-0");
        s.session_id = Some("s1".into());
        s.messages = ["m0", "m1", "m2", "m3"]
            .iter()
            .map(|u| message(u, "text"))
            .collect();
        s.subagent_messages
            .insert("task-1".into(), vec![message("sub-0", "inner")]);
        s
    }

    /// `prev`, with message `i`'s text written as the chat writes it (a
    /// copy, since `prev` shares it).
    fn edit(prev: &ChatState, i: usize) -> ChatState {
        let mut next = prev.clone();
        Arc::make_mut(&mut next.messages[i]).blocks[0] = DisplayBlock::text("more text");
        next
    }

    #[test]
    fn the_same_snapshot_read_again_is_nothing() {
        let mut revs = Revisions::default();
        let a = Arc::new(base());
        let (r1, c) = revs.read(&a, None);
        assert_eq!((r1.rev, c), (1, Changed::Everything));
        let (again, c) = revs.read(&a, Some(r1));
        assert_eq!((again, c), (r1, Changed::Nothing));
        // A new snapshot with nothing written since is a new revision with
        // nothing changed.
        let b = Arc::new((*a).clone());
        let (r2, c) = revs.read(&b, Some(r1));
        assert_eq!((r2.epoch, r2.rev, c), (r1.epoch, 2, Changed::Nothing));
        // A reader that saw nothing, or another source's revision, gets
        // everything even at the current one.
        assert_eq!(revs.read(&b, None), (r2, Changed::Everything));
        let other = Revision {
            epoch: Revisions::default().epoch,
            rev: 2,
        };
        assert_eq!(revs.read(&b, Some(other)), (r2, Changed::Everything));
    }

    /// GP08: a chat that went leaves none of its messages behind, and a
    /// reader of it is told that everything changed.
    #[test]
    fn an_unmounted_chats_state_is_let_go() {
        let t = LiveTranscripts::new();
        let a = Arc::new(base());
        let (r1, _) = t.inner.lock().unwrap().revisions.read(&a, None);
        let held = Arc::downgrade(&a);
        drop(a);
        t.set_chat(None);
        assert!(held.upgrade().is_none());
        let next = Arc::new(base());
        // Also for the second reader, once the new chat has a revision.
        for _ in 0..2 {
            let (_, c) = t.inner.lock().unwrap().revisions.read(&next, Some(r1));
            assert_eq!(c, Changed::Everything);
        }
    }

    #[test]
    fn one_messages_delta_is_that_message_alone() {
        let prev = base();
        assert_eq!(
            changed_between(&prev, &edit(&prev, 2)),
            Changed::Messages(vec![2])
        );
        let two = edit(&edit(&prev, 3), 0);
        assert_eq!(changed_between(&prev, &two), Changed::Messages(vec![0, 3]));
        // Through the source: the snapshot after a delta names its message.
        let mut revs = Revisions::default();
        let a = Arc::new(prev);
        let (r1, _) = revs.read(&a, None);
        let b = Arc::new(edit(&a, 1));
        let (r2, c) = revs.read(&b, Some(r1));
        assert_eq!((r2.rev, c), (2, Changed::Messages(vec![1])));
        // A write that copies but changes nothing still names the message
        // (the rows compare it, and keep its row).
        let mut c = (*b).clone();
        Arc::make_mut(&mut c.messages[3]);
        assert_eq!(changed_between(&b, &c), Changed::Messages(vec![3]));
    }

    #[test]
    fn an_append_is_a_part_and_a_delete_or_a_reorder_is_everything() {
        let prev = base();
        let mut append = edit(&prev, 1);
        append.messages.push(message("m4", "new"));
        assert_eq!(
            changed_between(&prev, &append),
            Changed::Parts(Parts {
                messages: vec![1],
                appended_from: Some(4),
                ..Parts::default()
            })
        );
        let mut delete = prev.clone();
        delete.messages.remove(0);
        let mut reorder = prev.clone();
        reorder.messages.swap(1, 2);
        // A delete and an insert, back to the same length.
        let mut replaced = prev.clone();
        replaced.messages.remove(1);
        replaced.messages.push(message("m9", "text"));
        // A message swapped for an equal one under another uuid.
        let mut other = prev.clone();
        other.messages[2] = message("m2-again", "text");
        for (name, next) in [
            ("delete", delete),
            ("reorder", reorder),
            ("replaced", replaced),
            ("other", other),
        ] {
            assert_eq!(changed_between(&prev, &next), Changed::Everything, "{name}");
        }
    }

    #[test]
    fn a_field_the_rows_place_is_a_part_and_any_other_is_everything() {
        let progress = |id: &str| ToolProgressInfo {
            tool_use_id: id.into(),
            tool_name: "Bash".into(),
            elapsed_seconds: Some(1.0),
            parent_tool_use_id: None,
            description: None,
            subagent_type: None,
            subagent_retry: None,
        };
        let task = |id: &str| {
            let mut t = TaskInfo::new(id, "d", "running");
            t.tool_use_id = Some(format!("tu-{id}"));
            t
        };
        let mut with_maps = base();
        for id in ["a", "b"] {
            with_maps.tool_progress.insert(id.into(), progress(id));
            with_maps.tasks.insert(id.into(), task(id));
            with_maps.goal_uuids.insert(id.into());
            with_maps.suggested_uuids.insert(id.into());
        }
        with_maps
            .system_entries
            .push(SystemEntry::new("e0", "m0", SystemEntryKind::Info, "note"));
        type Change = fn(&mut ChatState);
        let everything: [(&str, Change); 6] = [
            ("session_id", |s| s.session_id = Some("s2".into())),
            ("loading_older", |s| s.loading_older = true),
            ("has_more_above", |s| s.has_more_above = Some(json!(true))),
            ("transcript_path", |s| {
                s.transcript_path = Some("/t.jsonl".into())
            }),
            ("an entry removed", |s| s.system_entries.clear()),
            ("an entry moved to another message", |s| {
                s.system_entries[0].after_message_uuid = "m2".into()
            }),
        ];
        for (name, change) in everything {
            let mut next = edit(&with_maps, 1);
            change(&mut next);
            assert_eq!(
                changed_between(&with_maps, &next),
                Changed::Everything,
                "{name}"
            );
        }
        // Each with the delta to message 1, which the part keeps.
        let part = |f: fn(&mut Parts)| {
            let mut p = Parts {
                messages: vec![1],
                ..Parts::default()
            };
            f(&mut p);
            Changed::Parts(p)
        };
        type Placed = (&'static str, Change, fn(&mut Parts));
        let placed: [Placed; 22] = [
            (
                "stream_status",
                |s| s.stream_status = "reconnecting",
                |p| p.stream_status = true,
            ),
            ("pending", |s| s.pending = true, |p| p.pending = true),
            (
                "pending_asks",
                |s| {
                    s.pending_asks
                        .push(Prompt(json!({"requestId": "q1", "toolUseId": "tu"})))
                },
                |p| p.pending = true,
            ),
            (
                "replaying",
                |s| s.replaying = !s.replaying,
                |p| p.replaying = true,
            ),
            (
                "an entry appended",
                |s| {
                    s.system_entries.push(SystemEntry::new(
                        "e1",
                        "m1",
                        SystemEntryKind::Info,
                        "note",
                    ))
                },
                |p| p.entries_appended_from = Some(1),
            ),
            (
                "an entry edited",
                |s| s.system_entries[0].count = Some(2.0),
                |p| p.entries = vec![0],
            ),
            (
                "tool_progress",
                |s| s.tool_progress.get_mut("a").unwrap().elapsed_seconds = Some(2.0),
                |p| p.cards = true,
            ),
            (
                "tool_progress order",
                |s| s.tool_progress.swap_indices(0, 1),
                |p| p.cards = true,
            ),
            (
                "tasks",
                |s| s.tasks.get_mut("b").unwrap().status = "completed".into(),
                |p| p.cards = true,
            ),
            (
                "tasks order",
                |s| s.tasks.swap_indices(0, 1),
                |p| p.cards = true,
            ),
            (
                "a new trail",
                |s| {
                    s.subagent_messages
                        .insert("task-2".into(), vec![message("sub-x", "x")]);
                },
                |p| p.cards = true,
            ),
            (
                "a trail's message",
                |s| {
                    let trail = s.subagent_messages.get_mut("task-1").unwrap();
                    Arc::make_mut(&mut trail[0]).streaming = Some(true);
                },
                |p| p.cards = true,
            ),
            (
                "a trail's message, copied",
                |s| {
                    let trail = s.subagent_messages.get_mut("task-1").unwrap();
                    trail[0] = Arc::new((*trail[0]).clone());
                },
                |p| p.cards = true,
            ),
            (
                "a trail growing",
                |s| {
                    let trail = s.subagent_messages.get_mut("task-1").unwrap();
                    trail.push(message("sub-1", "more"));
                },
                |p| p.cards = true,
            ),
            (
                "a trail renamed",
                |s| {
                    let trail = s.subagent_messages.shift_remove("task-1").unwrap();
                    s.subagent_messages.insert("task-9".into(), trail);
                },
                |p| p.cards = true,
            ),
            (
                "a message appended",
                |s| {
                    s.messages.push(message("m4", "new"));
                },
                |p| p.appended_from = Some(4),
            ),
            // The prompts' badges (U05y1: the rows find the prompts whose
            // badge moved).
            (
                "goal_uuids",
                |s| {
                    s.goal_uuids.insert("m1".into());
                },
                |p| p.badges = true,
            ),
            (
                "suggested_uuids",
                |s| {
                    s.suggested_uuids.insert("m1".into());
                },
                |p| p.badges = true,
            ),
            (
                "a goal taken off",
                |s| {
                    s.goal_uuids.shift_remove("a");
                },
                |p| p.badges = true,
            ),
            (
                "a suggestion taken off",
                |s| {
                    s.suggested_uuids.shift_remove("b");
                },
                |p| p.badges = true,
            ),
            (
                "goal_uuids order",
                |s| s.goal_uuids.swap_indices(0, 1),
                |p| p.badges = true,
            ),
            (
                "suggested_uuids order",
                |s| s.suggested_uuids.swap_indices(0, 1),
                |p| p.badges = true,
            ),
        ];
        for (name, change, expect) in placed {
            let mut next = edit(&with_maps, 1);
            change(&mut next);
            assert_eq!(changed_between(&with_maps, &next), part(expect), "{name}");
        }
        // What the transcript doesn't read leaves a delta's hint alone.
        let mut next = edit(&with_maps, 1);
        next.usage = json!({"inputTokens": 9});
        next.model = json!("claude-opus-4-5");
        next.needs_input = true;
        next.errors.push(json!("boom"));
        next.scratch.insert("m1".into(), Default::default());
        next.queue.push(json!({"text": "later"}));
        next.catching_up = true;
        assert_eq!(
            changed_between(&with_maps, &next),
            Changed::Messages(vec![1])
        );
    }

    #[test]
    fn a_reader_behind_gets_the_changes_since_its_revision() {
        let mut revs = Revisions::default();
        let mut snap = Arc::new(base());
        let (seen, _) = revs.read(&snap, None);
        // Two deltas the reader misses (another reader reads them).
        for i in [3, 1] {
            snap = Arc::new(edit(&snap, i));
            revs.read(&snap, None);
        }
        let (now, c) = revs.read(&snap, Some(seen));
        assert_eq!((now.rev, c), (3, Changed::Messages(vec![1, 3])));
        // An append among them makes it a part, with the edits since.
        let mut grown = (*snap).clone();
        grown.messages.push(message("m4", "new"));
        let grown = Arc::new(grown);
        let (at_grown, _) = revs.read(&grown, None);
        let next = Arc::new(edit(&grown, 0));
        revs.read(&next, None);
        assert_eq!(
            revs.read(&next, Some(now)).1,
            Changed::Parts(Parts {
                messages: vec![0],
                appended_from: Some(4),
                ..Parts::default()
            })
        );
        assert_eq!(
            revs.read(&next, Some(seen)).1,
            Changed::Parts(Parts {
                messages: vec![0, 1, 3],
                appended_from: Some(4),
                ..Parts::default()
            })
        );
        assert_eq!(
            revs.read(&next, Some(at_grown)).1,
            Changed::Messages(vec![0])
        );
        // A reader further behind than the log reaches gets everything.
        let mut snap = next;
        let (old, _) = revs.read(&snap, None);
        for _ in 0..CHANGE_LOG {
            snap = Arc::new(edit(&snap, 2));
            revs.read(&snap, None);
        }
        let (last, c) = revs.read(&snap, Some(old));
        assert_eq!(last.rev, old.rev + CHANGE_LOG as u64);
        assert_eq!(c, Changed::Messages(vec![2]));
        snap = Arc::new(edit(&snap, 2));
        assert_eq!(revs.read(&snap, Some(old)).1, Changed::Everything);
        // A revision from the future (another line of history) too.
        let ahead = Revision {
            rev: last.rev + 10,
            ..last
        };
        assert_eq!(revs.read(&snap, Some(ahead)).1, Changed::Everything);
    }

    #[test]
    fn a_dropped_snapshot_cannot_come_back_at_its_address() {
        let mut revs = Revisions::default();
        let (r1, _) = revs.read(&Arc::new(ChatState::new("tab-0")), None);
        // The chat dropped its copy; the source holds it, so the next
        // snapshot can't reuse its address and pass for it.
        for n in 1..=8 {
            let mut next = ChatState::new("tab-0");
            next.messages = (0..n).map(|i| message(&format!("m{i}"), "x")).collect();
            let (r, c) = revs.read(&Arc::new(next), Some(r1));
            // Every message appended since the empty one.
            let all = Changed::Parts(Parts {
                appended_from: Some(0),
                ..Parts::default()
            });
            assert!(r.rev > r1.rev && c == all, "{c:?}");
        }
    }
}
