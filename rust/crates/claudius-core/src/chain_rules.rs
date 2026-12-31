//! Rules of the SDK's chain walk that both transcript readers
//! ([`crate::transcript`], [`crate::transcript_index`]) and the fork share,
//! each one pass over the rows (SDK 0.3.358 names in brackets):
//!
//! - which compactions start the history over [`WG`];
//! - which tool results a compaction overtook, and so hang off the row
//!   before them instead of their call [`Gc`];
//! - which compaction a row belongs to, so that an id used again after one
//!   isn't the same message or call [`GG`];
//! - how late each row counts when the end of the chain is picked: a tool
//!   result that arrives on a branch the chat has left keeps that branch's
//!   place [`od`'s loop over the entries].
//!
//! A slot is a uuid's place in the SDK's `Map` of the entries: the first row
//! with that uuid gives its order, the last one its content.

use serde_json::Value;

/// `WG`, for a `compact_boundary`'s `compactMetadata`: it kept no messages.
/// As `Wc` counts them: any `uuids` entry, and any object or array
/// `preservedSegment` (its two ends, set or not).
pub(crate) fn keeps_nothing(meta: Option<&Value>) -> bool {
    let Some(Value::Object(meta)) = meta else {
        return true;
    };
    let uuids = meta
        .get("preservedMessages")
        .and_then(|m| m.get("uuids"))
        .and_then(Value::as_array);
    uuids.is_none_or(Vec::is_empty)
        && !matches!(
            meta.get("preservedSegment"),
            Some(Value::Object(_) | Value::Array(_))
        )
}

/// What [`overtaken`] reads of a slot.
pub(crate) struct Link<'a> {
    /// A compact boundary that [`keeps_nothing`].
    pub restart: bool,
    pub parent: Option<&'a str>,
    /// `sourceToolAssistantUUID`.
    pub source: Option<&'a str>,
    pub timestamp: &'a str,
}

/// `Gc`: the slots whose parent becomes the slot before them. A row that
/// answers its own parent, dated no later than the last restart before it,
/// was still running when the compaction happened.
pub(crate) fn overtaken<'a>(slots: impl Iterator<Item = Link<'a>>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut restarted = "";
    for (i, s) in slots.enumerate() {
        if s.restart {
            restarted = s.timestamp;
        } else if i > 0
            && s.parent.is_some()
            && s.source == s.parent
            && !s.timestamp.is_empty()
            && s.timestamp <= restarted
        {
            out.push(i);
        }
    }
    out
}

/// `GG`: how many restarts each slot comes after (a restart counts itself).
pub(crate) fn scopes(restarts: impl Iterator<Item = bool>) -> Vec<u32> {
    restarts
        .scan(0, |n, restart| {
            *n += u32::from(restart);
            Some(*n)
        })
        .collect()
}

/// A row that says how far the chat has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn<'a> {
    /// A main-chain user row that isn't meta, or is a wakeup.
    Prompt,
    /// A main-chain assistant row with `madeBy: "model"`, and its message id.
    Model(Option<&'a str>),
}

/// What [`ranks`] reads of an entry, as written (before any new parent).
pub(crate) struct Row<'a> {
    pub slot: usize,
    /// The slot of its `parentUuid`.
    pub parent: Option<usize>,
    /// The `Map` still holds this very row: it is its uuid's last one, and
    /// neither [`overtaken`] nor a compaction's relinks touched it.
    pub untouched: bool,
    /// A user row with a parent and a `tool_result` block (`kI`).
    pub tool_result: bool,
    /// [`tags_along`].
    pub tags_along: bool,
    pub turn: Option<Turn<'a>>,
    pub timestamp: &'a str,
}

/// A row that only accompanies the one it hangs off: it is late when that
/// one is, and never moves the mark itself.
pub(crate) fn tags_along(attachment: bool, subtype: bool, harness: bool, prompt: bool) -> bool {
    attachment || subtype || (harness && !prompt)
}

/// The `subtype`s of the rows that [`tags_along`].
pub(crate) const TAGGING_SUBTYPES: [&str; 2] = ["turn_duration", "subagent_file_changes"];

/// Each slot's place when `od` picks the end of the chain: its last row's
/// index, except that a tool result whose call is older than the newest
/// prompt or model reply before it takes its call's place, and so do the
/// rows that tag along. `timestamp` is a slot's (`""` without one).
pub(crate) fn ranks<'a>(
    slots: usize,
    rows: impl Iterator<Item = Row<'a>>,
    timestamp: impl Fn(usize) -> &'a str,
) -> Vec<i64> {
    let mut rank = vec![-1i64; slots];
    let mut late = vec![false; slots];
    // The newest turn's time, and its message (its later blocks don't count).
    let (mut newest, mut message) = ("", None);
    for (i, row) in rows.enumerate() {
        let left_behind =
            row.tool_result && row.untouched && row.parent.map_or("", &timestamp) < newest;
        if left_behind || (row.tags_along && row.parent.is_some_and(|p| late[p])) {
            late[row.slot] = true;
            rank[row.slot] = row.parent.map_or(-1, |p| rank[p]);
            continue;
        }
        rank[row.slot] = i as i64;
        let id = match row.turn {
            Some(Turn::Prompt) if !row.tool_result && !row.tags_along => None,
            Some(Turn::Model(id)) if id != message => id,
            _ => continue,
        };
        if row.timestamp > newest {
            (newest, message) = (row.timestamp, id);
        }
    }
    rank
}
