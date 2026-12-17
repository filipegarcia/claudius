//! U04o: an index over [`ChatState::messages`] for the reducer's per-event
//! lookups: the bubble of a uuid, the messages holding a `tool_use` id, the
//! streaming and the pending ones. They were linear scans, and since U04d
//! each step goes through the message's `Arc`, so a long replay spent most
//! of its time in them (a 10k-message replay: ~75% of the samples).
//!
//! # Why it can't go stale
//!
//! `messages` is a public `Vec` that anything may edit between events (the
//! golden harness replaces it, tests push to it), so the index never trusts
//! its own bookkeeping. Every lookup first syncs: it compares the address
//! of the message at each filed position with the one it filed (a pass
//! over the pointers, nothing dereferenced) and refiles the positions that
//! differ. An equal address proves an unchanged message, because the index
//! holds a [`Weak`] to every message it filed:
//! - with a `Weak` outstanding, `Arc::get_mut` refuses the message, and
//!   `Arc::make_mut` copies it (another `Arc` shares it) or moves it to a
//!   new allocation (none does) instead of writing in place, so a write
//!   always yields a new address (`a_pinned_message_moves_when_written`);
//! - the `Weak` keeps the old allocation, so no other message can be
//!   allocated at a filed address while it is filed;
//! - `DisplayMessage` has no interior mutability.
//!
//! The newest [`TAIL`] messages are not filed (nor pinned): lookups scan
//! them. So the bubble a turn writes on every stream delta stays writable
//! in place between snapshots, as U04d's copy-on-write left it.
//!
//! Each lookup returns what the linear scan it replaces returns (same
//! positions, same order), which debug builds assert on every call;
//! [`ChatState::check_message_index`] checks the whole index after an
//! event (the golden and replay tests call it after every one).

use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Weak};

use crate::state::ChatState;
use crate::{DisplayBlock, DisplayMessage, ToolResult};

/// How many of the newest messages the index leaves to a scan.
const TAIL: usize = 8;

/// Past this many changed positions, a sync refiles everything.
const REFILE_MAX: usize = 256;

/// What a filed position was filed under (to unfile it once its message
/// changed, when the message itself may be gone).
#[derive(Debug)]
struct Filed {
    /// Keeps the message from being written in place or its allocation
    /// from being reused (see the module docs).
    pin: Weak<DisplayMessage>,
    uuid: u64,
    /// The hashes of the message's `tool_use` ids, each once.
    tools: Box<[u64]>,
    streaming: bool,
    pending: bool,
}

/// The index. A clone starts empty (a snapshot never looks anything up; a
/// clone that does rebuilds it then), and it never takes part in
/// `ChatState`'s equality.
#[derive(Default)]
pub struct MessageIndex {
    /// The address of each filed message, by position (`Arc::as_ptr`).
    addrs: Vec<usize>,
    /// Only the main transcript owns these. Like the rest of the cache
    /// they are absent from snapshots and ignored by equality.
    trails: Vec<MessageIndex>,
    filed: Vec<Filed>,
    /// Hash of a uuid / tool_use id → the filed positions holding it,
    /// ascending (a hash collision only adds candidates: lookups compare).
    by_uuid: HashMap<u64, Vec<usize>>,
    by_tool: HashMap<u64, Vec<usize>>,
    streaming: BTreeSet<usize>,
    pending: BTreeSet<usize>,
    hasher: RandomState,
    /// [`TAIL`], or what `ChatState::set_message_index_tail` set.
    tail: Option<usize>,
}

impl Clone for MessageIndex {
    fn clone(&self) -> Self {
        Self {
            tail: self.tail,
            ..Self::default()
        }
    }
}

impl PartialEq for MessageIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for MessageIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageIndex")
            .field("filed", &self.addrs.len())
            .finish_non_exhaustive()
    }
}

fn addr(m: &Arc<DisplayMessage>) -> usize {
    Arc::as_ptr(m) as usize
}

/// The positions where `msgs` holds another message than the one filed
/// (`addrs`), ascending; `None` past [`REFILE_MAX`]. The pass compares a
/// chunk of addresses at a time without branching (the common case is
/// no change at all), and only looks closer at a chunk that differs.
fn changed_positions(addrs: &[usize], msgs: &[Arc<DisplayMessage>]) -> Option<Vec<usize>> {
    const CHUNK: usize = 16;
    let mut out = Vec::new();
    for (k, (a, m)) in addrs
        .chunks(CHUNK)
        .zip(msgs[..addrs.len()].chunks(CHUNK))
        .enumerate()
    {
        let differs = a.iter().zip(m).fold(false, |d, (a, m)| d | (*a != addr(m)));
        if !differs {
            continue;
        }
        out.extend(
            a.iter()
                .zip(m)
                .enumerate()
                .filter(|(_, (a, m))| **a != addr(m))
                .map(|(i, _)| k * CHUNK + i),
        );
        if out.len() > REFILE_MAX {
            return None;
        }
    }
    Some(out)
}

fn holds_tool(m: &DisplayMessage, id: &str) -> bool {
    m.blocks.iter().any(|b| b.tool_use_id() == Some(id))
}

fn add(map: &mut HashMap<u64, Vec<usize>>, key: u64, at: usize) {
    let list = map.entry(key).or_default();
    let i = list.partition_point(|&p| p < at);
    list.insert(i, at);
}

fn remove(map: &mut HashMap<u64, Vec<usize>>, key: u64, at: usize) {
    let Some(list) = map.get_mut(&key) else {
        debug_assert!(false, "message index: no entry for a filed key");
        return;
    };
    if let Ok(i) = list.binary_search(&at) {
        list.remove(i);
    }
    if list.is_empty() {
        map.remove(&key);
    }
}

impl MessageIndex {
    fn tail(&self) -> usize {
        self.tail.unwrap_or(TAIL)
    }

    fn clear(&mut self) {
        *self = Self {
            hasher: std::mem::take(&mut self.hasher),
            tail: self.tail,
            ..Self::default()
        };
    }

    fn filed_for(&self, m: &Arc<DisplayMessage>) -> Filed {
        let mut tools: Vec<u64> = m
            .blocks
            .iter()
            .filter_map(DisplayBlock::tool_use_id)
            .map(|id| self.hasher.hash_one(id))
            .collect();
        tools.sort_unstable();
        tools.dedup();
        Filed {
            pin: Arc::downgrade(m),
            uuid: self.hasher.hash_one(m.uuid.as_str()),
            tools: tools.into_boxed_slice(),
            streaming: m.streaming == Some(true),
            pending: m.pending == Some(true),
        }
    }

    fn insert_keys(&mut self, at: usize, f: &Filed) {
        add(&mut self.by_uuid, f.uuid, at);
        for &t in &f.tools {
            add(&mut self.by_tool, t, at);
        }
        if f.streaming {
            self.streaming.insert(at);
        }
        if f.pending {
            self.pending.insert(at);
        }
    }

    fn remove_keys(&mut self, at: usize) {
        let f = &self.filed[at];
        remove(&mut self.by_uuid, f.uuid, at);
        for &t in &f.tools {
            remove(&mut self.by_tool, t, at);
        }
        self.streaming.remove(&at);
        self.pending.remove(&at);
    }

    /// Brings the index in step with `msgs` and returns how many of its
    /// positions are filed (the rest, the tail, are scanned).
    fn sync(&mut self, msgs: &[Arc<DisplayMessage>]) -> usize {
        let want = msgs.len().saturating_sub(self.tail());
        if self.addrs.len() > want {
            if want < self.addrs.len() / 2 {
                self.clear();
            } else {
                while self.addrs.len() > want {
                    let at = self.addrs.len() - 1;
                    self.remove_keys(at);
                    self.addrs.pop();
                    self.filed.pop();
                }
            }
        }
        match changed_positions(&self.addrs, msgs) {
            None => self.clear(),
            Some(changed) => {
                for at in changed {
                    self.remove_keys(at);
                    let f = self.filed_for(&msgs[at]);
                    self.insert_keys(at, &f);
                    self.addrs[at] = addr(&msgs[at]);
                    self.filed[at] = f;
                }
            }
        }
        for (at, m) in msgs.iter().enumerate().take(want).skip(self.addrs.len()) {
            let f = self.filed_for(m);
            self.insert_keys(at, &f);
            self.addrs.push(addr(m));
            self.filed.push(f);
        }
        want
    }

    /// The positions of `map[hash(key)]` that `hit` accepts, then the
    /// tail's, ascending. The index must be in sync (`filed` from `sync`).
    fn find(
        &self,
        msgs: &[Arc<DisplayMessage>],
        filed: usize,
        map: &HashMap<u64, Vec<usize>>,
        key: &str,
        hit: impl Fn(&DisplayMessage) -> bool,
    ) -> Vec<usize> {
        let mut out: Vec<usize> = map
            .get(&self.hasher.hash_one(key))
            .map(|v| v.iter().copied().filter(|&p| hit(&msgs[p])).collect())
            .unwrap_or_default();
        out.extend((filed..msgs.len()).filter(|&p| hit(&msgs[p])));
        out
    }

    fn flagged(
        set: &BTreeSet<usize>,
        msgs: &[Arc<DisplayMessage>],
        filed: usize,
        flag: impl Fn(&DisplayMessage) -> bool,
    ) -> Vec<usize> {
        let mut out: Vec<usize> = set.iter().copied().collect();
        out.extend((filed..msgs.len()).filter(|&p| flag(&msgs[p])));
        out
    }

    /// Every position whose message has this uuid, ascending.
    pub(crate) fn with_uuid(&mut self, msgs: &[Arc<DisplayMessage>], uuid: &str) -> Vec<usize> {
        let filed = self.sync(msgs);
        let out = self.find(msgs, filed, &self.by_uuid, uuid, |m| m.uuid == uuid);
        debug_assert_eq!(
            out,
            linear(msgs, |m| m.uuid == uuid),
            "message index: uuid {uuid:?}"
        );
        out
    }

    /// The first position whose message has this uuid
    /// (`messages.findIndex((m) => m.uuid === uuid)`).
    pub(crate) fn first_with_uuid(
        &mut self,
        msgs: &[Arc<DisplayMessage>],
        uuid: &str,
    ) -> Option<usize> {
        self.with_uuid(msgs, uuid).first().copied()
    }

    /// Every position whose message holds a `tool_use` block with this id,
    /// ascending.
    pub(crate) fn holding_tool(&mut self, msgs: &[Arc<DisplayMessage>], id: &str) -> Vec<usize> {
        let filed = self.sync(msgs);
        let out = self.find(msgs, filed, &self.by_tool, id, |m| holds_tool(m, id));
        debug_assert_eq!(
            out,
            linear(msgs, |m| holds_tool(m, id)),
            "message index: tool_use {id:?}"
        );
        out
    }

    /// Every streaming position (`streaming === true`), ascending.
    pub(crate) fn streaming(&mut self, msgs: &[Arc<DisplayMessage>]) -> Vec<usize> {
        let filed = self.sync(msgs);
        let out = Self::flagged(&self.streaming, msgs, filed, |m| m.streaming == Some(true));
        debug_assert_eq!(out, linear(msgs, |m| m.streaming == Some(true)));
        out
    }

    /// Every pending position (`pending === true`), ascending.
    pub(crate) fn pending(&mut self, msgs: &[Arc<DisplayMessage>]) -> Vec<usize> {
        let filed = self.sync(msgs);
        let out = Self::flagged(&self.pending, msgs, filed, |m| m.pending == Some(true));
        debug_assert_eq!(out, linear(msgs, |m| m.pending == Some(true)));
        out
    }

    /// Syncs, then checks every entry against a scan of `msgs` and the
    /// whole index against one built from scratch.
    fn check(&mut self, msgs: &[Arc<DisplayMessage>]) -> Result<(), String> {
        let filed = self.sync(msgs);
        // A scan: each uuid / tool_use id with its positions, in order.
        let mut uuids: indexmap::IndexMap<&str, Vec<usize>> = indexmap::IndexMap::new();
        let mut tools: indexmap::IndexMap<&str, Vec<usize>> = indexmap::IndexMap::new();
        for (p, m) in msgs.iter().enumerate() {
            uuids.entry(m.uuid.as_str()).or_default().push(p);
            for id in m.blocks.iter().filter_map(DisplayBlock::tool_use_id) {
                let at = tools.entry(id).or_default();
                if at.last() != Some(&p) {
                    at.push(p);
                }
            }
        }
        for (uuid, want) in &uuids {
            let got = self.find(msgs, filed, &self.by_uuid, uuid, |m| m.uuid == *uuid);
            if got != *want {
                return Err(format!("uuid {uuid:?}: index {got:?}, scan {want:?}"));
            }
        }
        for (id, want) in &tools {
            let got = self.find(msgs, filed, &self.by_tool, id, |m| holds_tool(m, id));
            if got != *want {
                return Err(format!("tool_use {id:?}: index {got:?}, scan {want:?}"));
            }
        }
        for (what, set, flag) in [
            (
                "streaming",
                &self.streaming,
                (|m: &DisplayMessage| m.streaming == Some(true)) as fn(&DisplayMessage) -> bool,
            ),
            ("pending", &self.pending, |m| m.pending == Some(true)),
        ] {
            let got = Self::flagged(set, msgs, filed, flag);
            let want = linear(msgs, flag);
            if got != want {
                return Err(format!("{what}: index {got:?}, scan {want:?}"));
            }
        }
        // Nothing stale besides: the same entries as a fresh index.
        let mut fresh = Self {
            hasher: self.hasher.clone(),
            tail: self.tail,
            ..Self::default()
        };
        fresh.sync(msgs);
        let pins_ok = self
            .filed
            .iter()
            .zip(msgs)
            .all(|(f, m)| f.pin.as_ptr() == Arc::as_ptr(m));
        if self.addrs != fresh.addrs
            || !pins_ok
            || self.by_uuid != fresh.by_uuid
            || self.by_tool != fresh.by_tool
            || self.streaming != fresh.streaming
            || self.pending != fresh.pending
        {
            return Err(format!(
                "the index differs from a fresh one ({} filed of {})",
                self.addrs.len(),
                msgs.len()
            ));
        }
        Ok(())
    }
}

/// The positions a linear scan accepts, ascending.
fn linear(msgs: &[Arc<DisplayMessage>], hit: impl Fn(&DisplayMessage) -> bool) -> Vec<usize> {
    (0..msgs.len()).filter(|&p| hit(&msgs[p])).collect()
}

/// `first_chronological` over `holders` (ascending positions of `msgs`):
/// the one with the smallest effective time (its `createdAt`, else the
/// last known one before it, else 0), the earliest on a tie.
fn first_chronological_of(msgs: &[Arc<DisplayMessage>], holders: &[usize]) -> Option<usize> {
    if holders.len() <= 1 {
        return holders.first().copied();
    }
    let effective = |p: usize| {
        msgs[..=p]
            .iter()
            .rev()
            .find_map(|m| m.created_at.filter(|t| t.is_finite()))
            .unwrap_or(0.0)
    };
    let mut best: Option<(f64, usize)> = None;
    for &p in holders {
        let at = effective(p);
        if best.is_none_or(|(b, _)| at < b) {
            best = Some((at, p));
        }
    }
    best.map(|(_, p)| p)
}

impl ChatState {
    /// The first message with this uuid, by position.
    pub(crate) fn message_position(&mut self, uuid: &str) -> Option<usize> {
        self.message_index.first_with_uuid(&self.messages, uuid)
    }

    /// `messages.some((m) => m.uuid === uuid)`.
    pub(crate) fn has_message(&mut self, uuid: &str) -> bool {
        self.message_position(uuid).is_some()
    }

    /// `stop_streaming` over `messages`: every message with this uuid
    /// that isn't settled already stops streaming (an already stopped one
    /// keeps its `Arc`).
    pub(crate) fn stop_streaming_message(&mut self, uuid: &str) {
        for p in self.message_index.with_uuid(&self.messages, uuid) {
            if self.messages[p].streaming != Some(false) {
                Arc::make_mut(&mut self.messages[p]).streaming = Some(false);
            }
        }
    }

    /// `clearStreaming(messages)`.
    pub(crate) fn clear_streaming_messages(&mut self) {
        for p in self.message_index.streaming(&self.messages) {
            Arc::make_mut(&mut self.messages[p]).streaming = Some(false);
        }
    }

    /// `clearPendingMessages(messages)`.
    pub(crate) fn clear_pending_messages(&mut self) {
        for p in self.message_index.pending(&self.messages) {
            Arc::make_mut(&mut self.messages[p]).pending = Some(false);
        }
    }

    /// The messages holding a `tool_use` block with this id, ascending.
    pub(crate) fn tool_use_holders(&mut self, id: &str) -> Vec<usize> {
        self.message_index.holding_tool(&self.messages, id)
    }

    /// `find_tool_use_block_sorted(id, &self.messages)` given the
    /// messages holding `id` ([`Self::tool_use_holders`]).
    pub(crate) fn tool_use_block_sorted(
        &self,
        holders: &[usize],
        id: &str,
    ) -> Option<DisplayBlock> {
        let p = first_chronological_of(&self.messages, holders)?;
        let block = self.messages[p]
            .blocks
            .iter()
            .find(|b| b.tool_use_id() == Some(id))
            .cloned();
        debug_assert_eq!(
            block.as_ref(),
            crate::task_status::find_tool_use_block_sorted(id, &self.messages)
        );
        block
    }

    /// `apply_tool_result_to_list(&mut self.messages, id, result)` given
    /// the messages holding `id`.
    pub(crate) fn apply_tool_result_at(
        &mut self,
        holders: &[usize],
        id: &str,
        result: Option<&ToolResult>,
    ) {
        for &p in holders {
            crate::messages::set_tool_result(&mut self.messages[p], id, result);
        }
    }

    /// U04q: applyToolResultToTrails. Pair by position, even if a public
    /// edit reordered the trails. holding_tool syncs against the actual
    /// messages before returning positions, including after a replacement.
    pub(crate) fn apply_trail_result(&mut self, id: &str, result: &ToolResult) {
        let index = &mut self.message_index;
        index
            .trails
            .resize_with(self.subagent_messages.len(), MessageIndex::default);
        for (trail, list) in index
            .trails
            .iter_mut()
            .zip(self.subagent_messages.values_mut())
        {
            trail.tail = index.tail;
            for at in trail.holding_tool(list, id) {
                crate::messages::set_tool_result(&mut list[at], id, Some(result));
            }
        }
    }

    /// Test hook (U04o): syncs the message index and checks it against a
    /// scan of `messages` and a fresh build. The golden and replay tests
    /// call it after every event.
    #[doc(hidden)]
    pub fn check_message_index(&mut self) -> Result<(), String> {
        self.message_index.check(&self.messages)
    }

    /// Test hook (U04o): how many of the newest messages the index leaves
    /// to a scan (8 by default); `0` files every message, so a short test
    /// transcript goes through the index too.
    #[doc(hidden)]
    pub fn set_message_index_tail(&mut self, tail: usize) {
        self.message_index.tail = Some(tail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Role;

    fn msg(uuid: &str, tools: &[&str]) -> Arc<DisplayMessage> {
        let blocks = tools
            .iter()
            .map(|id| DisplayBlock::ToolUse {
                id: (*id).into(),
                name: "Read".into(),
                input: serde_json::json!({}),
                result: None,
                started_at: None,
            })
            .collect();
        Arc::new(DisplayMessage::new(uuid, Role::Assistant, blocks))
    }

    fn index(tail: usize) -> MessageIndex {
        MessageIndex {
            tail: Some(tail),
            ..MessageIndex::default()
        }
    }

    #[test]
    fn trail_results_match_a_scan_after_reorder_eviction_and_replacement() {
        let mut state = ChatState::new("tab");
        let mut long = vec![msg("first", &["x", "x"]), msg("second", &["x"])];
        long.extend((0..TAIL).map(|_| msg("tail", &["other"])));
        state.subagent_messages.insert("a".into(), long);
        state
            .subagent_messages
            .insert("b".into(), vec![msg("short", &["x"])]);
        let snapshot = state.clone();
        let compare = |state: &mut ChatState, id: &str, content: &str| {
            let result = ToolResult {
                content: content.into(),
                ..Default::default()
            };
            let mut expected = state.subagent_messages.clone();
            crate::messages::apply_tool_result_to_trails(&mut expected, id, Some(&result));
            state.apply_trail_result(id, &result);
            assert_eq!(state.subagent_messages, expected);
        };
        compare(&mut state, "x", "first");
        assert_eq!(state.message_index.trails[0].filed.len(), 2);
        assert!(state.clone().message_index.trails.is_empty());
        assert_eq!(
            snapshot.subagent_messages["a"][0],
            msg("first", &["x", "x"])
        );
        compare(&mut state, "x", "again");
        state.subagent_messages.swap_indices(0, 1);
        state.subagent_messages["a"][0] = msg("replacement", &["new"]);
        compare(&mut state, "new", "replacement");
        state.subagent_messages.shift_remove("b");
        state.subagent_messages["a"].remove(0);
        compare(&mut state, "x", "moved");
        compare(&mut state, "absent", "ignored");
        state.subagent_messages.clear();
        compare(&mut state, "x", "gone");
        assert!(state.message_index.trails.is_empty());
    }

    #[test]
    fn a_pinned_message_moves_when_written() {
        // The soundness argument: with a `Weak` out, no write keeps the
        // address, and the old allocation isn't reused while it's held.
        let mut a = msg("a", &[]);
        let pin = Arc::downgrade(&a);
        let before = Arc::as_ptr(&a);
        assert!(Arc::get_mut(&mut a).is_none());
        Arc::make_mut(&mut a).uuid.push('!');
        assert_ne!(Arc::as_ptr(&a), before);
        assert_eq!(pin.as_ptr(), before);
        let b = msg("b", &[]);
        assert_ne!(Arc::as_ptr(&b), before);
        // Shared: `make_mut` copies.
        let mut c = msg("c", &[]);
        let other = Arc::clone(&c);
        let pin = Arc::downgrade(&c);
        Arc::make_mut(&mut c).uuid.push('!');
        assert_ne!(Arc::as_ptr(&c), Arc::as_ptr(&other));
        assert_eq!(pin.as_ptr(), Arc::as_ptr(&other));
    }

    #[test]
    fn lookups_match_a_scan_through_every_kind_of_edit() {
        let mut ix = index(0);
        let mut v: Vec<Arc<DisplayMessage>> =
            vec![msg("a", &["t1"]), msg("b", &[]), msg("a", &["t1", "t2"])];
        // Two blocks of one id: the message is a holder once.
        v.push(msg("d", &["t4", "t4"]));
        assert_eq!(ix.holding_tool(&v, "t4"), [3]);
        v.pop();
        assert_eq!(ix.holding_tool(&v, "t4"), Vec::<usize>::new());
        assert_eq!(ix.with_uuid(&v, "a"), [0, 2]);
        assert_eq!(ix.first_with_uuid(&v, "b"), Some(1));
        assert_eq!(ix.holding_tool(&v, "t1"), [0, 2]);
        assert_eq!(ix.holding_tool(&v, "t2"), [2]);
        assert_eq!(ix.holding_tool(&v, "t3"), Vec::<usize>::new());
        // In place (pinned: it moves), replaced, inserted, removed, sorted.
        Arc::make_mut(&mut v[1]).blocks = msg("x", &["t3"]).blocks.clone();
        Arc::make_mut(&mut v[0]).streaming = Some(true);
        assert_eq!(ix.holding_tool(&v, "t3"), [1]);
        assert_eq!(ix.streaming(&v), [0]);
        v[2] = msg("c", &[]);
        assert_eq!(ix.with_uuid(&v, "a"), [0]);
        assert_eq!(ix.holding_tool(&v, "t2"), Vec::<usize>::new());
        v.insert(0, msg("z", &["t2"]));
        assert_eq!(ix.with_uuid(&v, "a"), [1]);
        assert_eq!(ix.holding_tool(&v, "t2"), [0]);
        v.remove(1);
        assert_eq!(ix.with_uuid(&v, "a"), Vec::<usize>::new());
        assert_eq!(ix.streaming(&v), Vec::<usize>::new());
        v.reverse();
        assert_eq!(ix.first_with_uuid(&v, "z"), Some(2));
        let mut p = DisplayMessage::clone(&v[0]);
        p.pending = Some(true);
        v.push(Arc::new(p));
        assert_eq!(ix.pending(&v), [3]);
        assert_eq!(ix.check(&v), Ok(()));
        v.truncate(1);
        assert_eq!(ix.pending(&v), Vec::<usize>::new());
        v.clear();
        assert_eq!(ix.first_with_uuid(&v, "c"), None);
        assert_eq!(ix.check(&v), Ok(()));
    }

    #[test]
    fn a_hash_collision_only_adds_candidates() {
        let mut ix = index(0);
        let v = vec![msg("a", &["t1"]), msg("b", &["t2"])];
        let filed = ix.sync(&v);
        // As if "b" hashed like "a", and "t2" like "t1".
        let (a, t1) = (ix.hasher.hash_one("a"), ix.hasher.hash_one("t1"));
        ix.by_uuid.get_mut(&a).unwrap().push(1);
        ix.by_tool.get_mut(&t1).unwrap().push(1);
        assert_eq!(ix.find(&v, filed, &ix.by_uuid, "a", |m| m.uuid == "a"), [0]);
        let t1_hit = |m: &DisplayMessage| holds_tool(m, "t1");
        assert_eq!(ix.find(&v, filed, &ix.by_tool, "t1", t1_hit), [0]);
    }

    #[test]
    fn the_check_finds_a_stale_entry() {
        let mut ix = index(0);
        let v = vec![msg("a", &["t1"])];
        assert_eq!(ix.check(&v), Ok(()));
        let gone = ix.hasher.hash_one("gone");
        ix.by_uuid.insert(gone, vec![0]);
        assert!(ix.check(&v).is_err());
        ix.by_uuid.remove(&gone);
        ix.by_tool.insert(gone, vec![0]);
        assert!(ix.check(&v).is_err());
    }

    #[test]
    fn a_clone_starts_empty_with_the_same_tail() {
        let mut ix = index(0);
        assert_eq!(ix.first_with_uuid(&[msg("a", &[])], "a"), Some(0));
        let c = ix.clone();
        assert_eq!((c.addrs.len(), c.tail), (0, Some(0)));
    }

    #[test]
    fn the_tail_is_scanned_and_stays_writable_in_place() {
        let mut ix = index(2);
        let mut v: Vec<Arc<DisplayMessage>> = (0..5).map(|i| msg(&format!("m{i}"), &[])).collect();
        assert_eq!(ix.first_with_uuid(&v, "m4"), Some(4));
        assert_eq!(ix.addrs.len(), 3);
        let at = Arc::as_ptr(&v[4]);
        Arc::make_mut(&mut v[4]).streaming = Some(true);
        assert_eq!(Arc::as_ptr(&v[4]), at, "a tail message isn't pinned");
        assert_eq!(ix.streaming(&v), [4]);
        // A filed one is pinned: the write moves it, and the sync sees it.
        Arc::make_mut(&mut v[1]).streaming = Some(true);
        assert_eq!(ix.streaming(&v), [1, 4]);
        assert_eq!(ix.check(&v), Ok(()));
    }

    #[test]
    fn many_changes_refile_from_scratch() {
        let mut ix = index(0);
        let mut v: Vec<Arc<DisplayMessage>> = (0..600)
            .map(|i| msg(&format!("m{i}"), &[&format!("t{i}")]))
            .collect();
        assert_eq!(ix.holding_tool(&v, "t599"), [599]);
        v.insert(0, msg("first", &["t599"]));
        assert_eq!(ix.holding_tool(&v, "t599"), [0, 600]);
        assert_eq!(ix.check(&v), Ok(()));
        // Shrinking past half starts over.
        v.truncate(100);
        assert_eq!(ix.first_with_uuid(&v, "m98"), Some(99));
        assert_eq!(ix.check(&v), Ok(()));
    }

    #[test]
    fn the_chronological_pick_is_the_scans() {
        let at = |uuid: &str, t: Option<f64>| {
            let mut m = DisplayMessage::clone(&msg(uuid, &["t"]));
            m.created_at = t;
            Arc::new(m)
        };
        let v = vec![
            at("a", Some(5.0)),
            at("b", None),
            at("c", Some(3.0)),
            at("d", Some(f64::NAN)),
            at("e", Some(3.0)),
        ];
        let cases: [&[usize]; 6] = [&[], &[1], &[0, 1], &[0, 2], &[2, 3, 4], &[0, 1, 3]];
        for holders in cases {
            let want = crate::messages::first_chronological(&v, |m| {
                holders.iter().any(|&p| std::ptr::eq(m, &*v[p]))
            })
            .map(|m| m.uuid.clone());
            let got = first_chronological_of(&v, holders).map(|p| v[p].uuid.clone());
            assert_eq!(got, want, "{holders:?}");
        }
        assert_eq!(first_chronological_of(&v, &[0, 2]), Some(2));
        assert_eq!(first_chronological_of(&v, &[2, 3, 4]), Some(2));
        assert_eq!(first_chronological_of(&v, &[0, 1]), Some(0));
    }
}
