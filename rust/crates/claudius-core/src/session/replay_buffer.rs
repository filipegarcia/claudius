//! What a chat keeps to replay to a tab that connects, and which messages it
//! has ever sent.
//!
//! The TS app has one array of 1,000 events and takes "not in the array" for
//! "never sent": in a long chat each connect and each transcript write then
//! sends the old messages again, which push the newest ones out (GF556).
//! Here, instead:
//! * [`Sent`] remembers every message the chat has sent, in the buffer or not;
//! * the buffer ends at the newest event, and what is above it is on disk,
//!   which a tab pages (`hasMoreAbove`);
//! * the pieces of a running reply don't take the messages' places, and those
//!   of a finished one, which the messages repeat, go first;
//! * it is limited by size too: a picture is an event like any other;
//! * the tabs are sent its own events, not copies (GF880).

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use serde_json::Value;

use crate::events::{compute_replay_window, ev_type, order_sdk_events_chronologically};

/// The replay buffer's cap (`BUFFER_CAP`), in events. The pieces of a reply
/// that is still running aren't counted.
pub const BUFFER_CAP: usize = 1000;
/// Its cap in bytes, as [`size_of`] counts them. The newest event always stays.
pub const BUFFER_BYTES: usize = 32 << 20;

#[derive(Default)]
pub(super) struct ReplayBuffer {
    events: Vec<Arc<Value>>,
    bytes: usize,
    /// The pieces (`stream_event`) held of each reply still running, by the
    /// tool use it answers ("" is the chat's own).
    running: HashMap<String, usize>,
    /// Pieces held of replies that are over.
    finished: usize,
    /// Something a tab can't rebuild from the rest was dropped.
    pub(super) trimmed: bool,
}

impl Deref for ReplayBuffer {
    type Target = [Arc<Value>];
    fn deref(&self) -> &[Arc<Value>] {
        &self.events
    }
}

/// The reply an event is a piece of, and the piece's own type.
fn piece(ev: &Value) -> Option<(&str, &str)> {
    if ev_type(ev) != "sdk" {
        return None;
    }
    let m = &ev["message"];
    (m["type"] == "stream_event").then(|| (reply(m), m["event"]["type"].as_str().unwrap_or("")))
}

fn reply(message: &Value) -> &str {
    message["parent_tool_use_id"].as_str().unwrap_or("")
}

/// The chat's own turn is over, and with it any reply cut off in it.
fn ends_turn(ev: &Value) -> bool {
    ev_type(ev) == "sdk" && ev["message"]["type"] == "result" && reply(&ev["message"]).is_empty()
}

/// About what `v` takes in memory.
fn size_of(v: &Value) -> usize {
    std::mem::size_of::<Value>()
        + match v {
            Value::String(s) => s.len(),
            Value::Array(a) => a.iter().map(size_of).sum(),
            Value::Object(o) => o.iter().map(|(k, v)| 32 + k.len() + size_of(v)).sum(),
            _ => 0,
        }
}

/// What a tab that connects is sent: `selectReplayWindow`, with the replies
/// it cuts in two made whole. A tab that gets a reply from its middle can't
/// tell that the pieces belong to the message that follows, and shows both
/// (GF557). The TS sends the half.
pub(super) fn window(buffer: &[Arc<Value>], tail: Option<usize>) -> (Vec<Arc<Value>>, usize, bool) {
    let events = order_sdk_events_chronologically(buffer);
    let (start, more) = compute_replay_window(&events, tail);
    // The replies that run on past `start`, and where they begin.
    let mut open: HashMap<&str, usize> = HashMap::new();
    for (i, ev) in events[..start].iter().enumerate() {
        match piece(ev) {
            Some((of, "message_start")) => drop(open.insert(of, i)),
            Some((of, "message_stop")) => drop(open.remove(of)),
            None if ends_turn(ev) => drop(open.remove("")),
            _ => {}
        }
    }
    let mut out: Vec<Arc<Value>> = events[..start]
        .iter()
        .enumerate()
        .filter(|(i, ev)| piece(ev).is_some_and(|(of, _)| open.get(of).is_some_and(|at| i >= at)))
        .map(|(_, ev)| ev.clone())
        .collect();
    let mut begun: HashSet<&str> = open.into_keys().collect();
    for ev in &events[start..] {
        if let Some((of, kind)) = piece(ev) {
            if kind == "message_start" {
                begun.insert(of);
            } else if !begun.contains(of) {
                // The buffer doesn't have its start any more.
                continue;
            }
        }
        out.push(ev.clone());
    }
    (out, start, more)
}

impl ReplayBuffer {
    pub(super) fn push(&mut self, ev: Arc<Value>) {
        self.push_within(ev, BUFFER_CAP, BUFFER_BYTES);
    }

    fn push_within(&mut self, ev: Arc<Value>, cap: usize, max_bytes: usize) {
        match piece(&ev) {
            Some((of, "message_start")) => {
                self.finished += self.running.insert(of.to_owned(), 1).unwrap_or(0);
            }
            Some((of, "message_stop")) => {
                self.finished += 1 + self.running.remove(of).unwrap_or(0);
            }
            Some((of, _)) => match self.running.get_mut(of) {
                Some(n) => *n += 1,
                None => {
                    self.running.insert(of.to_owned(), 1);
                }
            },
            None if ends_turn(&ev) => self.finished += self.running.remove("").unwrap_or(0),
            None => {}
        }
        self.bytes += size_of(&ev);
        self.events.push(ev);
        if self.over(cap, max_bytes) && self.finished > 0 {
            self.drop_finished();
        }
        if !self.over(cap, max_bytes) {
            return;
        }
        let mut n = 0;
        while self.over_after(n, cap, max_bytes) {
            let ev = &self.events[n];
            self.bytes -= size_of(ev);
            if let Some((of, _)) = piece(ev)
                && let Some(left) = self.running.get_mut(of)
            {
                *left -= 1;
                if *left == 0 {
                    let of = of.to_owned();
                    self.running.remove(&of);
                }
            }
            n += 1;
        }
        self.events.drain(..n);
        self.trimmed = true;
    }

    fn over(&self, cap: usize, max_bytes: usize) -> bool {
        self.over_after(0, cap, max_bytes)
    }

    /// Whether it is over a limit once its `n` oldest events are gone (the
    /// counts are already without them).
    fn over_after(&self, n: usize, cap: usize, max_bytes: usize) -> bool {
        let held = self.events.len() - n;
        let running: usize = self.running.values().sum();
        held > 1 && (held - running > cap || self.bytes > max_bytes)
    }

    /// Drops the pieces of the replies that are over.
    fn drop_finished(&mut self) {
        let mut over: HashSet<String> = HashSet::new();
        let mut keep = vec![true; self.events.len()];
        for (keep, ev) in keep.iter_mut().zip(&self.events).rev() {
            let Some((of, kind)) = piece(ev) else {
                if ends_turn(ev) {
                    over.insert(String::new());
                }
                continue;
            };
            if kind == "message_stop" {
                over.insert(of.to_owned());
            }
            *keep = !over.contains(of);
            if kind == "message_start" {
                over.insert(of.to_owned());
            }
        }
        let mut keep = keep.into_iter();
        let bytes = &mut self.bytes;
        self.events.retain(|ev| {
            let keep = keep.next().unwrap_or(true);
            if !keep {
                *bytes -= size_of(ev);
            }
            keep
        });
        self.finished = 0;
    }
}

/// The ids of the messages a chat has sent. A long chat has tens of
/// thousands, nearly all of them UUIDs, kept as 16 bytes.
#[derive(Default)]
pub(super) struct Sent {
    uuids: HashSet<uuid::Uuid>,
    others: HashSet<String>,
}

/// `id` as a UUID written the usual way.
fn as_uuid(id: &str) -> Option<uuid::Uuid> {
    let u = uuid::Uuid::try_parse(id).ok()?;
    let mut buf = uuid::Uuid::encode_buffer();
    (u.hyphenated().encode_lower(&mut buf) == id).then_some(u)
}

impl Sent {
    /// Notes `ev`'s message, unless it is one that no transcript has (each
    /// piece of a reply has an id of its own).
    pub(super) fn note(&mut self, ev: &Value) {
        if ev_type(ev) != "sdk" {
            return;
        }
        let m = &ev["message"];
        if matches!(m["type"].as_str(), Some("stream_event" | "tool_progress")) {
            return;
        }
        if let Some(id) = m["uuid"].as_str() {
            self.add(id);
        }
    }

    pub(super) fn add(&mut self, id: &str) {
        match as_uuid(id) {
            Some(u) => self.uuids.insert(u),
            None => self.others.insert(id.to_owned()),
        };
    }

    pub(super) fn has(&self, id: &str) -> bool {
        match as_uuid(id) {
            Some(u) => self.uuids.contains(&u),
            None => self.others.contains(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(i: usize) -> Value {
        json!({"type": "sdk", "message": {"type": "assistant", "uuid": format!("m{i}")}})
    }

    fn part(of: Option<&str>, kind: &str) -> Value {
        json!({"type": "sdk", "message": {"type": "stream_event", "parent_tool_use_id": of,
            "uuid": "p", "event": {"type": kind}}})
    }

    fn held(b: &ReplayBuffer) -> Vec<String> {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        b.iter()
            .map(|e| {
                let m = &e["message"];
                text(&m["event"]["type"]).or(text(&m["uuid"])).unwrap()
            })
            .collect()
    }

    /// The counts say what a look at every event says.
    fn check(b: &ReplayBuffer) {
        assert_eq!(b.bytes, b.iter().map(|e| size_of(e)).sum::<usize>());
        let pieces = b.iter().filter(|e| piece(e).is_some()).count();
        assert_eq!(b.finished + b.running.values().sum::<usize>(), pieces);
    }

    #[test]
    fn the_pieces_of_a_reply_never_push_a_message_out() {
        let mut b = ReplayBuffer::default();
        let push = |b: &mut ReplayBuffer, ev: Value| {
            b.push_within(ev.into(), 4, usize::MAX);
            check(b);
        };
        for i in 0..3 {
            push(&mut b, message(i));
            push(&mut b, part(None, "message_start"));
            for _ in 0..10 {
                push(&mut b, part(None, "content_block_delta"));
            }
            push(&mut b, part(None, "message_stop"));
        }
        assert!(!b.trimmed);
        push(&mut b, part(None, "message_start"));
        push(&mut b, part(Some("t"), "message_start"));
        push(&mut b, part(None, "content_block_delta"));
        push(&mut b, message(3));
        // The running replies' pieces are all there, however the rest goes.
        let got = held(&b);
        assert_eq!(got[..3], ["m0", "m1", "m2"]);
        assert_eq!(got.iter().filter(|e| *e == "message_start").count(), 2);
        assert_eq!(got.last().unwrap(), "m3");
        assert!(!b.trimmed);
        push(&mut b, message(4));
        assert_eq!(held(&b)[0], "m1");
        assert!(b.trimmed);
        // A turn that ends ends the chat's own reply, not the subagent's.
        push(
            &mut b,
            json!({"type": "sdk", "message": {"type": "result", "uuid": "r"}}),
        );
        assert_eq!(held(&b), ["m2", "message_start", "m3", "m4", "r"]);
    }

    #[test]
    fn a_window_has_whole_replies() {
        let at = |mut ev: Value, i: usize| {
            ev["at"] = json!(i);
            ev
        };
        let prompt = |id: &str| {
            json!({"type": "sdk", "message": {"type": "user", "uuid": id,
                "message": {"content": id}}})
        };
        let mut all = vec![prompt("old"), message(0), part(None, "message_start")];
        all.extend((0..1500).map(|_| part(None, "content_block_delta")));
        // Sent while the reply runs, so the shortest window begins here.
        all.push(prompt("new"));
        all.push(part(None, "content_block_delta"));
        let mut b = ReplayBuffer::default();
        for (i, ev) in all.into_iter().enumerate() {
            b.push(at(ev, i).into());
        }
        let (got, _, more) = window(&b, Some(1));
        assert!(more);
        assert_eq!(got.len(), 1503);
        assert_eq!(got[0]["message"]["event"]["type"], "message_start");
        assert_eq!(got[1501]["message"]["uuid"], "new");
        // Whole already: nothing is added.
        b.push(at(part(None, "message_stop"), 2000).into());
        b.push(at(prompt("next"), 2001).into());
        assert_eq!(window(&b, Some(1)).0.len(), 1);
        // Its start is gone.
        let cut = [at(part(None, "content_block_start"), 1), at(message(1), 2)].map(Arc::new);
        assert_eq!(window(&cut, None).0, cut[1..]);
    }

    #[test]
    fn it_is_limited_by_size_and_keeps_the_newest() {
        let big = |i: usize| json!({"type": "sdk", "message": {"uuid": format!("m{i}"), "data": "x".repeat(1000)}});
        let mut b = ReplayBuffer::default();
        let two = 2 * size_of(&big(0));
        for i in 0..9 {
            b.push_within(big(i).into(), 100, two);
            check(&b);
        }
        assert_eq!(held(&b), ["m7", "m8"]);
        assert!(b.trimmed);
        b.push_within(big(9).into(), 100, 10);
        assert_eq!(held(&b), ["m9"]);
        check(&b);
    }

    #[test]
    fn sent_knows_an_id_by_its_text() {
        let mut s = Sent::default();
        s.add("0f1e2d3c-4b5a-4968-8776-655443322110");
        s.add("r1");
        assert!(s.has("0f1e2d3c-4b5a-4968-8776-655443322110") && s.has("r1"));
        assert!(!s.has("0F1E2D3C-4B5A-4968-8776-655443322110") && !s.has("r2"));
        s.note(&part(None, "message_start"));
        assert!(!s.has("p"));
    }
}
