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
//!
//! **A reply's other events (U05w):** a message appended at the end, a
//! system entry appended or edited, the turn starting or ending, a card's
//! task or progress moving are [`Changed::Parts`], which the rows patch
//! rather than rebuild ([`changed_between`] tells them apart from two
//! states that share their messages' `Arc`s). So is a goal or suggestion
//! badge moving (U05y1), which remakes the prompts whose badge moved.
//!
//! **The rows' own requests (U27):** a prompt's "Restore files" and
//! "Rewind here" post over the session's transport
//! ([`TranscriptSource::fetch`]), as the components' `fetch` does.

use std::sync::Arc;

use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::oneshot;

use crate::splash::SplashSave;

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
    /// More than messages edited in place, piece by piece (U05w); what
    /// [`Parts`] doesn't name is as it was.
    Parts(Parts),
}

/// A change that names its pieces (U05w): messages edited in place or
/// appended, system entries likewise, and which of the other fields the
/// rows read moved. Any other change (a message removed or moved, the
/// session, the paging, the transcript path) is [`Changed::Everything`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// Messages edited in place: indices into `ChatState::messages`,
    /// sorted, no repeats, each below [`Self::appended_from`] when it's set.
    pub messages: Vec<usize>,
    /// The list's length before, when it grew: the messages from this
    /// index on are new, and every index before it holds the message it
    /// held (the same uuid).
    pub appended_from: Option<usize>,
    /// System entries edited in place, each keeping its uuid and the
    /// message it follows: indices into `ChatState::system_entries`,
    /// sorted, no repeats, each below [`Self::entries_appended_from`].
    pub entries: Vec<usize>,
    /// The entries' count before, when entries were appended.
    pub entries_appended_from: Option<usize>,
    /// `pending` or `pending_asks` (the working row, the live question).
    pub pending: bool,
    /// `replaying`.
    pub replaying: bool,
    /// `stream_status`.
    pub stream_status: bool,
    /// `tasks`, `tool_progress` or `subagent_messages` (what the cards
    /// read besides their block).
    pub cards: bool,
    /// `goal_uuids` or `suggested_uuids` (the prompts' badges,
    /// `MessageList.tsx:699-700`; the rows compare the sets to find the
    /// prompts whose badge moved, U05y1).
    pub badges: bool,
}

/// The union of two sorted index lists, keeping those below `bound`.
fn union_below(mut a: Vec<usize>, b: Vec<usize>, bound: Option<usize>) -> Vec<usize> {
    a.extend(b);
    a.sort_unstable();
    a.dedup();
    if let Some(bound) = bound {
        a.retain(|&i| i < bound);
    }
    a
}

/// The earlier of two "appended from" lengths (the reader's).
fn earlier(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    }
}

impl Parts {
    /// `self`, then `next`.
    fn then(self, next: Parts) -> Parts {
        let appended_from = earlier(self.appended_from, next.appended_from);
        let entries_appended_from = earlier(self.entries_appended_from, next.entries_appended_from);
        Parts {
            messages: union_below(self.messages, next.messages, appended_from),
            appended_from,
            entries: union_below(self.entries, next.entries, entries_appended_from),
            entries_appended_from,
            pending: self.pending || next.pending,
            replaying: self.replaying || next.replaying,
            stream_status: self.stream_status || next.stream_status,
            cards: self.cards || next.cards,
            badges: self.badges || next.badges,
        }
    }

    /// The plainest [`Changed`] that says as much: [`Changed::Messages`]
    /// (or [`Changed::Nothing`]) when only messages changed in place.
    pub fn into_changed(self) -> Changed {
        let only_messages = self.appended_from.is_none()
            && self.entries.is_empty()
            && self.entries_appended_from.is_none()
            && !(self.pending || self.replaying || self.stream_status || self.cards || self.badges);
        match only_messages {
            true if self.messages.is_empty() => Changed::Nothing,
            true => Changed::Messages(self.messages),
            false => Changed::Parts(self),
        }
    }
}

impl Changed {
    /// The union of two consecutive changes.
    pub fn then(self, next: Changed) -> Changed {
        match (self, next) {
            (Changed::Everything, _) | (_, Changed::Everything) => Changed::Everything,
            (Changed::Nothing, c) | (c, Changed::Nothing) => c,
            (a, b) => a.into_parts().then(b.into_parts()).into_changed(),
        }
    }

    /// A [`Changed::Messages`] or [`Changed::Parts`] as parts.
    fn into_parts(self) -> Parts {
        match self {
            Changed::Parts(p) => p,
            Changed::Messages(messages) => Parts {
                messages,
                ..Parts::default()
            },
            Changed::Everything | Changed::Nothing => Parts::default(),
        }
    }

    /// The messages that may differ, as indices into the list now (`len`
    /// long), sorted: every one for [`Changed::Everything`].
    pub fn messages(&self, len: usize) -> Vec<usize> {
        match self {
            Changed::Everything => (0..len).collect(),
            Changed::Nothing => Vec::new(),
            Changed::Messages(ix) => ix.clone(),
            Changed::Parts(p) => {
                let new = p.appended_from.map_or(0..0, |from| from.min(len)..len);
                p.messages.iter().copied().chain(new).collect()
            }
        }
    }
}

/// What changed from `prev` to `next` as the transcript reads them, for a
/// source whose states share every message `Arc` a change didn't write
/// (the client copies a shared message before writing it; the caller
/// holds `prev`, so no address it holds can come back as a new message).
///
/// - **Messages:** a message whose `Arc` differs at the same index (the
///   same uuid) is edited; a longer list whose every old index holds its
///   message is an append. A shorter list, or another message at an index
///   (a reorder, a delete and an insert), is [`Changed::Everything`].
/// - **System entries:** the same, by value; an edited entry must keep its
///   uuid and the message it follows.
/// - **Fields** the rows read (`rows.rs`, `cards.rs`): `pending` /
///   `pending_asks`, `replaying`, `stream_status`, `tasks` /
///   `tool_progress` / `subagent_messages` (a trail is unchanged when it
///   holds the same `Arc`s), and `goal_uuids` / `suggested_uuids` (U05y1;
///   order included, as for the cards' maps) are flagged in [`Parts`]; a
///   change to `session_id`, `has_more_above`, `loading_older` or
///   `transcript_path` is everything.
///
/// A field the rows start reading must join this, or its change goes
/// unseen by a hinted update (`claudius-app/tests/live_transcript_*.rs` and
/// `tests/change_hints.rs` build rows from the hints and compare them with
/// a fresh build).
pub fn changed_between(prev: &ChatState, next: &ChatState) -> Changed {
    let unhinted = prev.session_id == next.session_id
        && prev.has_more_above == next.has_more_above
        && prev.loading_older == next.loading_older
        && prev.transcript_path == next.transcript_path
        // Only an empty transcript shows it.
        && (prev.catching_up == next.catching_up || !next.messages.is_empty());
    let (a, b) = (&prev.messages, &next.messages);
    let (x, y) = (&prev.system_entries, &next.system_entries);
    if !unhinted || b.len() < a.len() || y.len() < x.len() {
        return Changed::Everything;
    }
    let mut parts = Parts::default();
    for (i, (m, n)) in a.iter().zip(b).enumerate() {
        if Arc::ptr_eq(m, n) {
            continue;
        }
        if m.uuid != n.uuid {
            return Changed::Everything;
        }
        parts.messages.push(i);
    }
    parts.appended_from = (b.len() > a.len()).then_some(a.len());
    for (i, (e, f)) in x.iter().zip(y).enumerate() {
        if e == f {
            continue;
        }
        if e.uuid != f.uuid || e.after_message_uuid != f.after_message_uuid {
            return Changed::Everything;
        }
        parts.entries.push(i);
    }
    parts.entries_appended_from = (y.len() > x.len()).then_some(x.len());
    let same_trails = prev.subagent_messages.len() == next.subagent_messages.len()
        && prev
            .subagent_messages
            .iter()
            .zip(&next.subagent_messages)
            .all(|((ka, a), (kb, b))| {
                ka == kb && a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
            });
    parts.pending = prev.pending != next.pending || prev.pending_asks != next.pending_asks;
    parts.replaying = prev.replaying != next.replaying;
    parts.stream_status = prev.stream_status != next.stream_status;
    parts.cards = !same_trails
        || !prev.tool_progress.iter().eq(&next.tool_progress)
        || !prev.tasks.iter().eq(&next.tasks);
    parts.badges = !prev.goal_uuids.iter().eq(&next.goal_uuids)
        || !prev.suggested_uuids.iter().eq(&next.suggested_uuids);
    parts.into_changed()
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

    /// A request of the rows' own (`RewindFilesButton`'s rewind,
    /// `onRewind`'s fork) over the session's transport, relative to the
    /// server's origin. `None`: the source has none (a fixture), and the
    /// action fails as a fetch would ([`NO_TRANSPORT`]).
    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let _ = req;
        None
    }

    /// A code block's `!` command (`sendBash`): [`Self::fetch`] for a
    /// `POST /api/sessions/<id>/bash`. A live source runs it after what the
    /// chat was asked before, once its session is up.
    fn bash(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.fetch(req)
    }

    /// Requests the next older history page for `session_id` (`loadOlder()`,
    /// U10b2a). Returns `Some(rx)` that resolves once the page load settles
    /// (whether it added rows, exhausted history, or failed), or `None` when
    /// this source cannot page older history or has none left.
    fn load_older(&self, session_id: &str) -> Option<oneshot::Receiver<()>> {
        let _ = session_id;
        None
    }

    /// The new-session splash's `GET /api/splash-examples`
    /// (`useSplashExamples`, T07b2d; [`crate::splash::examples_request`])
    /// over the session's transport. `None` (the default): the source asks
    /// no server, and the splash keeps the built-in chips and no name, as
    /// the hook's `catch` does. A separate call from [`Self::fetch`], so a
    /// source whose requests a test answers in order doesn't see it.
    fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        None
    }

    /// The splash editor's Save: `PUT /api/splash-examples` with `save`'s
    /// body (T07b2d1; [`crate::splash::save_request`]), as
    /// [`Self::splash_examples`]. `None` (the default): the request fails
    /// as a fetch with no server does, and the editor stays open.
    fn splash_save(&self, save: &SplashSave) -> Option<oneshot::Receiver<FetchOutcome>> {
        let _ = save;
        None
    }

    /// The splash editor's "Reset to defaults": `DELETE
    /// /api/splash-examples` (T07b2d1; [`crate::splash::reset_request`]),
    /// as [`Self::splash_save`].
    fn splash_reset(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        None
    }
}

/// The error a request gets from a source with no transport (`fetch`'s
/// own rejection text in a browser that's offline).
pub const NO_TRANSPORT: &str = "Failed to fetch";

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

    fn parts(f: impl FnOnce(&mut Parts)) -> Changed {
        let mut p = Parts::default();
        f(&mut p);
        Changed::Parts(p)
    }

    #[test]
    fn parts_union_keeps_the_earliest_append_and_drops_indices_past_it() {
        use Changed::*;
        // An append, then the new message's delta: still the append.
        let append = parts(|p| p.appended_from = Some(4));
        assert_eq!(append.clone().then(Messages(vec![4])), append);
        // An edit before it, and a second append, fold in.
        assert_eq!(
            Messages(vec![1])
                .then(append.clone())
                .then(parts(|p| p.appended_from = Some(5))),
            parts(|p| {
                p.messages = vec![1];
                p.appended_from = Some(4);
            })
        );
        // Entries likewise; the flags add up.
        assert_eq!(
            parts(|p| {
                p.entries = vec![0];
                p.pending = true;
            })
            .then(parts(|p| {
                p.entries_appended_from = Some(2);
                p.cards = true;
            }))
            .then(parts(|p| {
                p.entries = vec![0, 3];
                p.replaying = true;
                p.stream_status = true;
            })),
            parts(|p| {
                p.entries = vec![0];
                p.entries_appended_from = Some(2);
                p.pending = true;
                p.cards = true;
                p.replaying = true;
                p.stream_status = true;
            })
        );
        // A flag either side set stays set.
        assert_eq!(
            parts(|p| {
                p.replaying = true;
                p.stream_status = true;
            })
            .then(parts(|p| p.cards = true)),
            parts(|p| {
                p.replaying = true;
                p.stream_status = true;
                p.cards = true;
            })
        );
        // The badges too (U05y1), from either side, with the edits.
        let badges = parts(|p| p.badges = true);
        assert_eq!(
            badges.clone().then(Messages(vec![2])),
            parts(|p| {
                p.messages = vec![2];
                p.badges = true;
            })
        );
        assert_eq!(
            Messages(vec![2]).then(badges.clone()),
            badges.clone().then(Messages(vec![2]))
        );
        assert_eq!(
            parts(|p| p.pending = true).then(badges.clone()),
            parts(|p| {
                p.pending = true;
                p.badges = true;
            })
        );
        assert_eq!(badges.clone().then(Nothing), badges);
        assert_eq!(badges.then(Everything), Everything);
        assert_eq!(append.clone().then(Everything), Everything);
        assert_eq!(Nothing.then(append.clone()), append);
    }

    #[test]
    fn parts_naming_only_edits_are_messages() {
        assert_eq!(Parts::default().into_changed(), Changed::Nothing);
        let edits = Parts {
            messages: vec![2, 5],
            ..Parts::default()
        };
        assert_eq!(edits.into_changed(), Changed::Messages(vec![2, 5]));
        assert_eq!(
            Changed::Messages(vec![2]).then(Changed::Messages(vec![1])),
            Changed::Messages(vec![1, 2])
        );
        let flagged = Parts {
            replaying: true,
            ..Parts::default()
        };
        assert_eq!(flagged.clone().into_changed(), Changed::Parts(flagged));
        // A badge is more than an edit (U05y1): the rows look at prompts.
        let badged = Parts {
            messages: vec![1],
            badges: true,
            ..Parts::default()
        };
        assert_eq!(badged.clone().into_changed(), Changed::Parts(badged));
    }

    #[test]
    fn the_messages_a_change_names_are_its_edits_and_its_appended() {
        assert_eq!(Changed::Everything.messages(3), [0, 1, 2]);
        assert!(Changed::Nothing.messages(3).is_empty());
        assert_eq!(Changed::Messages(vec![1]).messages(3), [1]);
        let c = parts(|p| {
            p.messages = vec![0];
            p.appended_from = Some(3);
        });
        assert_eq!(c.messages(5), [0, 3, 4]);
        assert_eq!(parts(|p| p.pending = true).messages(5), Vec::<usize>::new());
    }

    use claudius_client::{DisplayBlock, DisplayMessage, Role, SystemEntry, SystemEntryKind};

    fn state(uuids: &[&str]) -> ChatState {
        let mut s = ChatState::new("tab");
        s.messages = uuids
            .iter()
            .map(|u| {
                Arc::new(DisplayMessage::new(
                    *u,
                    Role::Assistant,
                    vec![DisplayBlock::text("x")],
                ))
            })
            .collect();
        s
    }

    fn entry(uuid: &str, after: &str) -> SystemEntry {
        SystemEntry::new(uuid, after, SystemEntryKind::Info, "note")
    }

    #[test]
    fn an_append_after_every_message_there_was_is_a_part_from_the_old_length() {
        let prev = state(&["a", "b"]);
        let mut next = prev.clone();
        next.messages
            .push(Arc::new(DisplayMessage::new("c", Role::User, vec![])));
        Arc::make_mut(&mut next.messages[0]).streaming = Some(false);
        assert_eq!(
            changed_between(&prev, &next),
            parts(|p| {
                p.messages = vec![0];
                p.appended_from = Some(2);
            })
        );
        assert_eq!(changed_between(&prev, &prev.clone()), Changed::Nothing);
        // Fewer messages, or another one at an old index, is everything.
        let mut shorter = prev.clone();
        shorter.messages.pop();
        let mut swapped = next.clone();
        swapped.messages.swap(1, 2);
        assert_eq!(changed_between(&prev, &shorter), Changed::Everything);
        assert_eq!(changed_between(&prev, &swapped), Changed::Everything);
    }

    #[test]
    fn an_entry_appended_or_edited_in_place_is_a_part_and_one_removed_or_moved_is_everything() {
        let mut prev = state(&["a"]);
        prev.system_entries = vec![entry("e0", "a"), entry("e1", "")];
        let mut next = prev.clone();
        next.system_entries[1].count = Some(3.0);
        next.system_entries.push(entry("e2", "a"));
        assert_eq!(
            changed_between(&prev, &next),
            parts(|p| {
                p.entries = vec![1];
                p.entries_appended_from = Some(2);
            })
        );
        let mut removed = prev.clone();
        removed.system_entries.remove(0);
        let mut last_removed = prev.clone();
        last_removed.system_entries.pop();
        let mut moved = prev.clone();
        moved.system_entries[0].after_message_uuid = String::new();
        let mut renamed = prev.clone();
        renamed.system_entries[0].uuid = "e9".into();
        for (name, next) in [
            ("removed", removed),
            ("the last removed", last_removed),
            ("moved", moved),
            ("renamed", renamed),
        ] {
            assert_eq!(changed_between(&prev, &next), Changed::Everything, "{name}");
        }
    }

    /// `fromGoal` / `suggested` (`MessageList.tsx:699-700`, U05y1): a goal
    /// or suggestion badge put on, taken off or reordered is the badges
    /// part, beside the messages' own changes; it doesn't hide a change
    /// that is everything.
    #[test]
    fn a_goal_or_suggestion_badge_moving_is_the_badges_part() {
        let mut prev = state(&["a", "b", "c"]);
        prev.goal_uuids.insert("a".into());
        prev.suggested_uuids
            .extend(["b".to_owned(), "c".to_owned()]);
        let badges = parts(|p| p.badges = true);
        type Change = fn(&mut ChatState);
        let moves: [(&str, Change); 7] = [
            ("a goal on", |s| {
                s.goal_uuids.insert("b".into());
            }),
            ("a goal off", |s| {
                s.goal_uuids.shift_remove("a");
            }),
            ("a suggestion on", |s| {
                s.suggested_uuids.insert("a".into());
            }),
            ("a suggestion off", |s| {
                s.suggested_uuids.shift_remove("c");
            }),
            ("a badge for no message", |s| {
                s.goal_uuids.insert("gone".into());
            }),
            ("the goals swapped for others", |s| {
                s.goal_uuids = ["c".to_owned()].into_iter().collect();
            }),
            ("the suggestions reordered", |s| {
                s.suggested_uuids.swap_indices(0, 1)
            }),
        ];
        for (name, change) in moves {
            let mut next = prev.clone();
            change(&mut next);
            assert_eq!(changed_between(&prev, &next), badges, "{name}");
            // With a reply's delta and an append, all three are named.
            Arc::make_mut(&mut next.messages[1]).streaming = Some(true);
            next.messages
                .push(Arc::new(DisplayMessage::new("d", Role::User, vec![])));
            assert_eq!(
                changed_between(&prev, &next),
                parts(|p| {
                    p.messages = vec![1];
                    p.appended_from = Some(3);
                    p.badges = true;
                }),
                "{name}, with a delta and an append"
            );
            // A shorter list is still everything.
            next.messages.truncate(2);
            assert_eq!(changed_between(&prev, &next), Changed::Everything, "{name}");
        }
        // The same badges in a new copy of the sets are nothing.
        let mut next = prev.clone();
        next.goal_uuids = prev.goal_uuids.iter().cloned().collect();
        assert_eq!(changed_between(&prev, &next), Changed::Nothing);
    }

    #[test]
    fn epochs_are_never_repeated() {
        let (a, b) = (new_epoch(), new_epoch());
        assert!(a > 0 && b > a);
    }
}
