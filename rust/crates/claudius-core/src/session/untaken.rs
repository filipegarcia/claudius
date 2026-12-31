//! What was handed to the CLI and may never have reached it: messages (GF673)
//! and the output of `!` commands (GF690). Not in the TS, where a queued row
//! is gone once it's handed over, and `!` output lives in the process.
//!
//! A message counts as taken once the CLI shows it started a turn. When the
//! CLI ends before that, the message goes to the front of the queue, unless
//! the transcript has it. It isn't sent again by itself where it may be what
//! ended the CLI: once that had started, the message comes back held, as after
//! a Stop, and after a first turn it stays gone, as in the TS (the chat shows
//! it, and the error). `!` output is also kept in the session's state bag
//! until the message that carries it was taken, so a new process shows it
//! again and sends it.

use claudius_agent::js;
use serde_json::{Map, Value, json};

use super::{Ordered, Session, State};
use crate::events::ev_type;
use crate::queue_db::{self, QueuedRow};
use crate::{log, sessions_db, sessions_store, transcript};

/// The state bag's key: `[{uuid, block, at}]`.
const STATE_KEY: &str = "pendingBashOutput";

/// The result of a `!` command that the model hasn't seen yet.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BashOutput {
    /// Of the chat's row, any JSON value.
    pub uuid: Value,
    pub block: String,
    pub at: i64,
}

impl BashOutput {
    fn to_json(&self) -> Value {
        json!({"uuid": self.uuid, "block": self.block, "at": self.at})
    }

    fn read(v: &Value) -> Option<BashOutput> {
        Some(BashOutput {
            uuid: v.get("uuid")?.clone(),
            block: v.get("block")?.as_str()?.to_owned(),
            at: v.get("at")?.as_i64()?,
        })
    }

    pub fn event(&self, session_id: &str) -> Value {
        json!({"type": "sdk", "message": {
            "type": "user",
            "message": {"role": "user", "content": self.block},
            "parent_tool_use_id": null,
            "session_id": session_id,
            "uuid": self.uuid,
        }, "at": self.at})
    }
}

/// A message on its way to the CLI, as the queue holds one.
pub(super) struct Untaken {
    pub row: QueuedRow,
    /// The `!` output in front of it.
    pub bash: Vec<BashOutput>,
    /// The CLI answered with an error and nothing else. It may be on its way
    /// out; if it stays, that was the message's turn.
    pub refused: bool,
}

/// Whether `msg` shows that the CLI is working on what it was sent. A failed
/// start can answer with an error `result` and nothing else.
fn shows_a_turn(msg: &Value) -> bool {
    if msg.get("parent_tool_use_id").is_some_and(js::truthy) {
        return false;
    }
    let is = |key: &str, value: &str| msg.get(key).and_then(Value::as_str) == Some(value);
    is("type", "assistant")
        || is("type", "stream_event")
        || (is("type", "system") && is("subtype", "init"))
        || (is("type", "result") && msg.get("is_error") != Some(&Value::Bool(true)))
}

impl State {
    /// A live message of the CLI.
    pub(super) fn note_taken(&mut self, msg: &Value) {
        if self.untaken.is_empty() {
            return;
        }
        if !shows_a_turn(msg) {
            if msg.get("type").and_then(Value::as_str) == Some("result") {
                self.untaken.iter_mut().for_each(|u| u.refused = true);
            }
            return;
        }
        let had_output = self.untaken.drain(..).any(|u| !u.bash.is_empty());
        if had_output {
            self.save_bash_output();
        }
    }

    /// The output the next message carries, and the text for it: the blocks
    /// joined with newlines, plus one before the user's text.
    pub(super) fn take_bash_output(&mut self) -> (Vec<BashOutput>, String) {
        let taken = std::mem::take(&mut self.bash_output);
        let text = taken.iter().map(|b| format!("{}\n", b.block)).collect();
        (taken, text)
    }

    /// Everything the CLI hasn't taken, best effort. A chat that isn't saved
    /// keeps it in memory only.
    pub(super) fn save_bash_output(&self) {
        let Some((cwd, id)) = self.state_key.as_ref().filter(|_| !self.ephemeral) else {
            return;
        };
        let sent = self.untaken.iter().flat_map(|u| &u.bash);
        let all = sent.chain(&self.bash_output).map(BashOutput::to_json);
        let patch = Map::from_iter([(STATE_KEY.to_owned(), all.collect())]);
        let _ = sessions_db::merge_session_state(cwd, id, patch);
    }
}

impl Session {
    /// Start-up, after the transcript's replay: show and queue again the `!`
    /// output an earlier process left, except what the transcript has.
    pub(super) fn restore_bash_output(&self, persisted: &Map<String, Value>) {
        let Some(Value::Array(kept)) = persisted.get(STATE_KEY) else {
            return;
        };
        self.with(|st| {
            for out in kept.iter().filter_map(BashOutput::read) {
                if !st.buffer.iter().any(|ev| prompt_contains(ev, &out.block)) {
                    st.broadcast(out.event(&self.id));
                    st.bash_output.push(out);
                }
            }
            if st.bash_output.len() != kept.len() {
                st.save_bash_output();
            }
        });
    }

    /// The CLI is gone: what it didn't take goes to the front of the queue,
    /// in the order it was sent. True when the queue changed.
    pub(super) fn keep_untaken(&self, order: &Ordered) -> bool {
        let ended_by_us = self.abort.is_cancelled();
        let suspect = !ended_by_us && self.handle().is_some_and(|h| h.initialized());
        let mut rows: Vec<QueuedRow> = self.with(|st| {
            let drop_all = suspect && st.saw_live_init;
            let left = st.untaken.drain(..);
            left.filter(|u| !drop_all && !(ended_by_us && u.refused))
                .map(|u| u.row)
                .collect()
        });
        if suspect {
            rows.iter_mut().for_each(|r| r.held_by_stop = true);
        }
        if rows.is_empty() {
            return false;
        }
        // The CLI's transcript names each message by the uuid it was sent
        // with. Read as text: this is rare, and any mention counts.
        if let Some(text) = sessions_store::transcript_file(&self.id, Some(&self.cwd))
            .and_then(|file| transcript::read_file(&file).ok())
        {
            rows.retain(|r| {
                let uuid = r.uuid.as_str().filter(|u| !u.is_empty());
                uuid.is_none_or(|u| !text.contains(&format!("\"{u}\"")))
            });
        }
        if rows.is_empty() {
            return false;
        }
        if let Err(e) = queue_db::put_first(&self.cwd, &rows) {
            tracing::error!(target: log::API, id = %self.id, "[queue] keep what wasn't sent: {e}");
            return false;
        }
        self.refresh_queue(order);
        true
    }

    /// [`Self::keep_untaken`], where the chat has ended already.
    pub(super) fn keep_untaken_now(&self) {
        let order = self.ordered();
        if self.keep_untaken(&order) {
            self.queue_changed();
        }
    }
}

/// Whether a user message in the chat has `block` in its text.
fn prompt_contains(ev: &Value, block: &str) -> bool {
    if ev_type(ev) != "sdk" || ev["message"]["type"] != "user" {
        return false;
    }
    match &ev["message"]["message"]["content"] {
        Value::String(s) => s.contains(block),
        Value::Array(parts) => parts
            .iter()
            .any(|p| p["text"].as_str().is_some_and(|t| t.contains(block))),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_shows_no_turn() {
        for m in [
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true}),
            json!({"type": "system", "subtype": "hook_started"}),
            json!({"type": "assistant", "parent_tool_use_id": "toolu_1"}),
        ] {
            assert!(!shows_a_turn(&m), "{m}");
        }
        for m in [
            json!({"type": "system", "subtype": "init"}),
            json!({"type": "assistant", "parent_tool_use_id": null}),
            json!({"type": "stream_event"}),
            json!({"type": "result", "subtype": "success", "is_error": false}),
        ] {
            assert!(shows_a_turn(&m), "{m}");
        }
    }
}
