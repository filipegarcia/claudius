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
//! Change hints (U05d): each snapshot the chat publishes is a new copy of
//! its whole state, so the only change this source can vouch for is none
//! (the same snapshot read again); any new snapshot is
//! [`Changed::Everything`], and the rows compare its messages with the last
//! build's. Per-message hints need the snapshots to share unchanged
//! messages (U04d).

use std::sync::{Arc, Mutex};

use claudius_chat::source::{Changed, Revision, new_epoch};
use claudius_chat::{TranscriptChange, TranscriptSource};
use claudius_client::state::ChatState;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::chat::LiveChat;

#[derive(Default)]
struct Inner {
    chat: Option<LiveChat>,
    subscribers: Vec<UnboundedSender<TranscriptChange>>,
    revisions: Revisions,
}

/// The revisions the source hands out: one per snapshot read, the same
/// one for the same snapshot read again.
struct Revisions {
    /// This source's line of history (its revisions mean nothing to
    /// another source).
    epoch: u64,
    /// The last snapshot read, held so its address can't be reused, and
    /// its revision.
    last: Option<(Arc<ChatState>, u64)>,
}

impl Default for Revisions {
    fn default() -> Self {
        Revisions {
            epoch: new_epoch(),
            last: None,
        }
    }
}

impl Revisions {
    /// `state`'s revision, and what changed since `since`.
    fn read(&mut self, state: &Arc<ChatState>, since: Option<Revision>) -> (Revision, Changed) {
        let rev = match &self.last {
            Some((last, rev)) if Arc::ptr_eq(last, state) => *rev,
            Some((_, rev)) => rev + 1,
            None => 1,
        };
        self.last = Some((state.clone(), rev));
        let rev = Revision {
            epoch: self.epoch,
            rev,
        };
        let changed = if since == Some(rev) {
            Changed::Nothing
        } else {
            Changed::Everything
        };
        (rev, changed)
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
        if let Some(id) = old.and_then(|c| c.session_id()) {
            self.send(id);
        }
        self.changed();
    }

    /// The chat published a new snapshot: its bound session reads again.
    pub fn changed(&self) {
        let id = self
            .inner
            .lock()
            .unwrap()
            .chat
            .as_ref()
            .and_then(LiveChat::session_id);
        if let Some(id) = id {
            self.send(id);
        }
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
        let state = chat.state();
        if state.session_id.as_deref() != Some(session_id) {
            return false;
        }
        let (rev, changed) = self.inner.lock().unwrap().revisions.read(&state, since);
        f(&state, rev, &changed);
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.inner.lock().unwrap().subscribers.push(tx);
        rx
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use claudius_chat::source::{Changed, Revision};
    use claudius_client::state::ChatState;

    use super::Revisions;

    #[test]
    fn a_snapshot_read_again_is_unchanged_and_a_new_one_is_everything() {
        let mut revs = Revisions::default();
        let a = Arc::new(ChatState::new("tab-0"));
        let (r1, c) = revs.read(&a, None);
        assert_eq!((r1.rev, c), (1, Changed::Everything));
        // The same snapshot: the same revision, and nothing changed since.
        let (again, c) = revs.read(&a, Some(r1));
        assert_eq!((again, c), (r1, Changed::Nothing));
        // An equal but new snapshot is a new revision; the source can't
        // tell what in it differs.
        let b = Arc::new((*a).clone());
        let (r2, c) = revs.read(&b, Some(r1));
        assert_eq!((r2.epoch, r2.rev, c), (r1.epoch, 2, Changed::Everything));
        // A reader that saw nothing, or another source's revision, gets
        // everything even at the current one.
        assert_eq!(revs.read(&b, None), (r2, Changed::Everything));
        let other = Revision {
            epoch: Revisions::default().epoch,
            rev: 2,
        };
        assert_eq!(revs.read(&b, Some(other)), (r2, Changed::Everything));
    }

    #[test]
    fn a_dropped_snapshot_cannot_come_back_at_its_address() {
        let mut revs = Revisions::default();
        let (r1, _) = revs.read(&Arc::new(ChatState::new("tab-0")), None);
        // The chat dropped its copy; the source holds it, so the next
        // snapshot can't reuse its address and pass for it.
        for _ in 0..8 {
            let next = Arc::new(ChatState::new("tab-0"));
            let (r, c) = revs.read(&next, Some(r1));
            assert!(r.rev > r1.rev && c == Changed::Everything);
        }
    }
}
