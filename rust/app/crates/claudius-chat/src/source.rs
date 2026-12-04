//! Where the transcript's state comes from: [`TranscriptSource`], next to
//! the shell's `ShellData`. The live implementation (U04b) holds one
//! `ChatState` per bound session, fed by the transport's SSE events through
//! `claudius_client::apply`; [`crate::fixture::FixtureTranscripts`] builds
//! them by replaying recorded event logs.
//!
//! **Change hints (U05d):** [`TranscriptSource::read_since`] also says what
//! changed since a [`Revision`] the reader saw ([`Changed`]), so a stream
//! delta rebuilds only its message's row instead of comparing every
//! message with the last build's. A source that can't tell says
//! [`Changed::Everything`] (the default), and the rows fall back to that
//! comparison.

use claudius_client::state::ChatState;
use futures::channel::mpsc::UnboundedReceiver;

/// A session's transcript changed: read it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptChange {
    pub session_id: String,
}

/// A point in a session's history, as a source numbers it. `epoch` names
/// one line of history (a new one when the source swaps the state for
/// one that doesn't follow from the last: a reset, a new chat); `rev`
/// counts the changes along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Revision {
    pub epoch: u64,
    pub rev: u64,
}

/// What changed in a session's state since the revision the reader saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// Anything may have: compare it all.
    Everything,
    /// Nothing did.
    Nothing,
    /// Only the messages at these indices into `ChatState::messages`
    /// (sorted, no repeats) may differ; the list has the same length and
    /// every other message and field is as it was.
    Messages(Vec<usize>),
}

impl Changed {
    /// The union of two consecutive changes.
    pub fn then(self, next: Changed) -> Changed {
        match (self, next) {
            (Changed::Everything, _) | (_, Changed::Everything) => Changed::Everything,
            (Changed::Nothing, c) | (c, Changed::Nothing) => c,
            (Changed::Messages(mut a), Changed::Messages(b)) => {
                a.extend(b);
                a.sort_unstable();
                a.dedup();
                Changed::Messages(a)
            }
        }
    }
}

/// The chat states the transcript renders, by session id.
pub trait TranscriptSource: Send + Sync + 'static {
    /// Calls `f` with the session's state; `false` (and no call) when the
    /// source holds none for that id, which the view shows as a fresh
    /// session.
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool;

    /// [`Self::read`], with the state's revision and what changed since
    /// `since` (the revision of the last read; `None` for none). The
    /// default can't tell: [`Changed::Everything`], at no revision a later
    /// read can match.
    fn read_since(
        &self,
        session_id: &str,
        since: Option<Revision>,
        f: &mut dyn FnMut(&ChatState, Revision, &Changed),
    ) -> bool {
        let _ = since;
        let rev = Revision { epoch: 0, rev: 0 };
        self.read(session_id, &mut |s| f(s, rev, &Changed::Everything))
    }

    /// Change notifications, from now on. Each call is a new stream.
    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange>;
}

/// A fresh epoch, never handed out before in this process.
pub fn new_epoch() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_union_in_order() {
        use Changed::*;
        assert_eq!(Nothing.then(Nothing), Nothing);
        assert_eq!(Nothing.then(Messages(vec![3])), Messages(vec![3]));
        assert_eq!(Messages(vec![3]).then(Nothing), Messages(vec![3]));
        assert_eq!(
            Messages(vec![5, 3]).then(Messages(vec![3, 1])),
            Messages(vec![1, 3, 5])
        );
        assert_eq!(Messages(vec![1]).then(Everything), Everything);
        assert_eq!(Everything.then(Nothing), Everything);
    }

    #[test]
    fn epochs_are_never_repeated() {
        let (a, b) = (new_epoch(), new_epoch());
        assert!(a > 0 && b > a);
    }
}
