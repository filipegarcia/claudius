//! Recovery from the thinking-block replay error, and what a failed turn
//! leaves behind (GF787, GF705, GF542, GF543).
//!
//! The TS takes the prompt to send again from the transcript: the last one
//! there with text of its own. That can be an older, answered request, and it
//! loses pictures. Here the messages of the running turn are kept as they
//! were sent, and the transcript only says where that turn begins. Where it
//! doesn't say so clearly, recovery stops with a message.

use claudius_agent::js;
use serde_json::{Value, json};

use super::untaken::BashOutput;
use super::{Ordered, SendOptions, Session, State, input};
use crate::queue_db::{self, QueuedRow};
use crate::session_consume::queued_turns;
use crate::session_manager::RecoverError;
use crate::thinking_replay::{collect_tool_uses, content, has_thinking, is_assistant};
use crate::{account_pinning, log, now_ms, sessions_store, thinking_replay};

/// A message of the running turn, whole.
#[derive(Clone, Debug)]
pub(super) struct TurnInput {
    pub row: QueuedRow,
    pub inline_pastes: Vec<String>,
    /// The `!` output in front of it.
    pub bash: Vec<BashOutput>,
}

/// What a rebuilt chat gets first: the message that opened the failed turn,
/// and those the user sent while it ran, which wait in the queue.
#[derive(Clone, Debug)]
pub struct Replay {
    first: TurnInput,
    later: Vec<TurnInput>,
}

impl From<&str> for Replay {
    fn from(text: &str) -> Self {
        let row = QueuedRow {
            uuid: Value::Null,
            session_id: String::new(),
            position: 0,
            text: json!(text),
            images: None,
            slash: false,
            from_suggestion: false,
            from_goal: false,
            created_at_ms: now_ms(),
            held_by_stop: false,
            inline_pastes: vec![],
        };
        let first = TurnInput {
            row,
            inline_pastes: vec![],
            bash: vec![],
        };
        Replay {
            first,
            later: vec![],
        }
    }
}

struct Plan {
    resume_at: String,
    replay: Replay,
    dropped_tool_uses: Vec<String>,
}

/// Whether `msg` is the CLI's own report of that error for the chat itself.
/// A reply that quotes it isn't, nor is a subagent's.
pub(super) fn is_replay_error(msg: &Value) -> bool {
    !msg.get("parent_tool_use_id").is_some_and(js::truthy)
        && account_pinning::is_synthetic_api_message(msg)
        && thinking_replay::thinking_replay_error_from(msg).is_some()
}

fn has_block(m: &Value, kind: &str) -> bool {
    let blocks = content(m).and_then(Value::as_array);
    blocks.is_some_and(|b| b.iter().any(|b| b["type"] == kind))
}

/// Whether the transcript's record `m` is `sent`. The CLI names a message by
/// the uuid it came with; else its text decides.
fn is_record_of(m: &Value, sent: &TurnInput) -> bool {
    let row = &sent.row;
    if js::truthy(&row.uuid) && m.get("uuid") == Some(&row.uuid) {
        return true;
    }
    let text = m
        .get("message")
        .map(thinking_replay::extract_message_text)
        .unwrap_or_default();
    let own = row.text.as_str().unwrap_or("");
    if row.slash {
        let (command, args) = input::slash_parts(own);
        return text.contains("<command-name>")
            && text.contains(&format!("{command}<"))
            && text.contains(&args);
    }
    let pictures = row.images.as_ref().is_some_and(|i| !i.is_empty());
    if pictures != has_block(m, "image") {
        return false;
    }
    // Reminders may stand in front of it.
    let own = input::without_image_tokens(own);
    let own = js::trim(&own);
    if own.is_empty() {
        return pictures && js::trim(&crate::user_prompt::strip_system_reminders(&text)).is_empty();
    }
    text.contains(own)
}

/// Where to rewind to and what to send again, from the transcript (oldest
/// first) and the failed turn's messages in the order they were sent. `None`
/// when that isn't certain.
fn plan(messages: &[Value], inputs: &[TurnInput]) -> Option<Plan> {
    let (first, later) = inputs.split_first()?;
    let mut waiting: Vec<&TurnInput> = later.iter().collect();
    let mut opener = None;
    for (i, m) in messages.iter().enumerate().rev() {
        if m["type"] != "user" || has_block(m, "tool_result") {
            continue;
        }
        if let Some(at) = waiting.iter().rposition(|l| is_record_of(m, l)) {
            waiting.remove(at);
            continue;
        }
        // Something else opened a turn after it: a finished background task,
        // a summary, another client of the transcript.
        if !is_record_of(m, first) {
            return None;
        }
        opener = Some(i);
        break;
    }
    let opener = opener?;
    // The block that can't be replayed must be in the turn that goes. One in
    // an answered turn before it would only fail again.
    let reply = |m: &&Value| is_assistant(m) && !account_pinning::is_synthetic_api_message(m);
    let (before, after) = messages.split_at(opener);
    let in_turn = after.iter().filter(reply).any(has_thinking)
        || (!before.iter().filter(reply).any(has_thinking) && after.iter().any(|m| reply(&m)));
    if !in_turn {
        return None;
    }
    let resume_at = before.iter().rev().find_map(|m| {
        let uuid = is_assistant(m).then(|| m["uuid"].as_str()).flatten();
        uuid.filter(|u| !u.is_empty())
    })?;
    Some(Plan {
        resume_at: resume_at.to_owned(),
        replay: Replay {
            first: first.clone(),
            later: later.to_vec(),
        },
        dropped_tool_uses: collect_tool_uses(messages, opener + 1),
    })
}

impl State {
    /// A turn ended with `result`: what the CLI still holds opens the next.
    pub(super) fn turn_inputs_done(&mut self, result: &Value) {
        let left = queued_turns(result.get("queued_turn_count")) as usize;
        let done = self.turn_inputs.len().saturating_sub(left);
        self.turn_inputs.drain(..done);
    }
}

impl Session {
    /// `scheduleThinkingReplayRecovery`: once per query lifetime, announce
    /// the recovery and run it off the consume loop, which must unwind
    /// before the session is torn down.
    pub(super) fn schedule_thinking_replay_recovery(&self) {
        let inputs = self.with(|st| {
            let again = std::mem::replace(&mut st.thinking_replay_recovery_scheduled, true);
            (!again).then(|| {
                st.recovering = true;
                // Sent again from here, so not from there too.
                st.untaken.iter_mut().for_each(|u| u.refused = true);
                std::mem::take(&mut st.turn_inputs)
            })
        });
        let Some(inputs) = inputs else { return };
        self.broadcast(json!({"type": "error", "message":
            "Thinking-block replay error (HTTP 400) \u{2014} auto-recovering: rewinding past the failed turn and retrying."}));
        let me = self.arc();
        tokio::spawn(async move { me.run_thinking_replay_recovery(inputs).await });
    }

    /// `runThinkingReplayRecovery`: plan the rewind from the transcript on
    /// disk, then rebuild this session under its id, resumed at the plan's
    /// boundary, and send the failed turn's messages again. Every failure
    /// becomes an `error` event; nothing is retried here.
    async fn run_thinking_replay_recovery(&self, inputs: Vec<TurnInput>) {
        // `getSessionMessages(id, { dir: cwd })`: nothing without a transcript,
        // or for one it can't read, so no rewind point rather than a failure.
        let (id, cwd) = (self.id.clone(), self.cwd.clone());
        let plan = crate::off_workers(move || {
            plan(&sessions_store::messages(&id, Some(&cwd), false), &inputs)
        })
        .await;
        let Some(plan) = plan else {
            return self.recovery_failed("Could not auto-recover from the thinking-block error (no safe rewind point). Start a new session, or fork before the failing turn.");
        };
        let later = plan.replay.later.clone();
        let rebuilt = self
            .manager()
            .recover_in_place(
                &self.id,
                &plan.resume_at,
                plan.replay,
                &plan.dropped_tool_uses,
            )
            .await;
        match rebuilt {
            Ok(()) => {}
            Err(RecoverError::MaxAttempts) => self.recovery_failed("Auto-recovery gave up after repeated thinking-block failures on the same turn \u{2014} please start a new session."),
            Err(RecoverError::Gone) => self.recovery_failed("Auto-recovery could not rebuild the session (gone)."),
            Err(RecoverError::Create(e)) => {
                // Its process is gone, and with it what waited there.
                self.queue_again(&self.ordered(), later, true);
                self.recovery_failed(&format!("Auto-recovery failed: {e}"));
            }
        }
    }

    /// The chat goes on as it is, or has ended; its queue must not wait for a
    /// rebuilt one any longer.
    fn recovery_failed(&self, message: &str) {
        {
            let order = self.ordered();
            let over = self.with(|st| {
                st.recovering = false;
                !st.done && !st.turn_in_flight
            });
            if over {
                self.hold_queue(&order);
            }
        }
        self.broadcast(json!({"type": "error", "message": message}));
    }

    /// First thing on a rebuilt chat: the failed turn's opener again, and the
    /// rest into the queue, before what waits there. All under new ids, as
    /// the transcript has the old ones.
    pub(crate) fn send_again(&self, replay: Replay) {
        let order = self.ordered();
        let Replay { first, later } = replay;
        self.with(|st| {
            // What the CLI hadn't taken is back already.
            let waits = std::mem::take(&mut st.bash_output);
            for out in first.bash.iter().chain(later.iter().flat_map(|l| &l.bash)) {
                if !waits.contains(out) {
                    st.broadcast(out.event(&self.id));
                    st.bash_output.push(out.clone());
                }
            }
            st.bash_output.extend(waits);
        });
        let images = first.row.images.clone().map(Value::Array);
        let opts = SendOptions {
            slash: first.row.slash,
            inline_pastes: first.inline_pastes.clone(),
            ..Default::default()
        };
        let sent = self.send_ordered(&order, &first.row.text, images.as_ref(), opts);
        // Its CLI didn't come up: the message waits for the next one.
        let unsent = (sent != Ok(true)).then_some(first);
        self.queue_again(&order, unsent.into_iter().chain(later), false);
    }

    /// Puts `inputs` before what waits in the queue.
    fn queue_again(
        &self,
        order: &Ordered,
        inputs: impl IntoIterator<Item = TurnInput>,
        held: bool,
    ) {
        let rows: Vec<QueuedRow> = inputs
            .into_iter()
            .map(|i| QueuedRow {
                uuid: input::uuid_or_new(None),
                session_id: self.id.clone(),
                held_by_stop: held,
                inline_pastes: i.inline_pastes,
                ..i.row
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        if let Err(e) = queue_db::put_first(&self.cwd, &rows) {
            tracing::error!(target: log::API, id = %self.id, "[queue] keep what a failed turn had: {e}");
            return;
        }
        self.refresh_queue(order);
        self.broadcast_queue();
    }

    /// After a turn that failed, the queue waits for the user's next message,
    /// as after a Stop: sent now, its messages would meet the same error, and
    /// left as they are, every new message would queue behind them. The TS
    /// does the first after an API error and the second after any other.
    pub(super) fn hold_queue(&self, order: &Ordered) {
        self.load_queue(order);
        if !self.with(|st| st.queue.iter().any(|r| !r.held_by_stop)) {
            return;
        }
        if queue_db::hold_all(&self.cwd, &self.id).is_err() {
            return;
        }
        self.with(|st| st.queue.iter_mut().for_each(|r| r.held_by_stop = true));
        self.broadcast_queue();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(text: &str) -> TurnInput {
        Replay::from(text).first
    }

    fn user(uuid: &str, content: Value) -> Value {
        json!({"type": "user", "uuid": uuid, "message": {"content": content}})
    }

    fn reply(uuid: &str) -> Value {
        json!({"type": "assistant", "uuid": uuid, "message": {"content": [
            {"type": "thinking", "thinking": ""},
            {"type": "tool_use", "name": "Edit", "input": {"file_path": uuid}},
        ]}})
    }

    fn result() -> Value {
        user("tr", json!([{"type": "tool_result", "content": "x"}]))
    }

    /// An answered request, then `opener` and its failed turn.
    fn failed_turn(opener: Value) -> Vec<Value> {
        vec![
            user("u0", json!("hello")),
            reply("a0"),
            user("u1", json!("delete the old module")),
            reply("a1"),
            opener,
            reply("a2"),
            result(),
        ]
    }

    #[test]
    fn a_failed_turn_is_found_by_what_opened_it() {
        let picture = json!({"type": "image", "source": {}});
        let mut alone = sent("[Image #1]");
        alone.row.images = Some(vec![json!({"ordinal": 1})]);
        let mut with_text = alone.clone();
        with_text.row.text = json!("what is [Image #1]?");
        let mut command = sent("/review the diff");
        command.row.slash = true;
        let mut by_id = sent("unlike the record");
        by_id.row.uuid = json!("u2");
        for (input, content) in [
            (
                sent("go"),
                json!("<system-reminder>x</system-reminder>\ngo"),
            ),
            (alone, json!([picture])),
            (
                with_text,
                json!([{"type": "text", "text": "what is "}, picture, {"type": "text", "text": "?"}]),
            ),
            (
                command,
                json!(
                    "<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>the diff</command-args>"
                ),
            ),
            (by_id, json!("something")),
        ] {
            let plan = plan(
                &failed_turn(user("u2", content)),
                std::slice::from_ref(&input),
            )
            .unwrap();
            assert_eq!(plan.resume_at, "a1");
            assert_eq!(plan.replay.first.row, input.row);
            assert_eq!(plan.dropped_tool_uses, ["Edit a2"]);
        }
    }

    /// Never an older request: it was answered.
    #[test]
    fn an_unclear_opener_stops_recovery() {
        for content in [
            json!("<task-notification>done</task-notification>"),
            json!([{"type": "image", "source": {}}]),
            json!("<command-name>/review</command-name>"),
            json!("[Request interrupted by user]"),
        ] {
            let messages = failed_turn(user("u2", content));
            assert!(plan(&messages, &[sent("delete the old module")]).is_none());
        }
        // The CLI started the turn.
        assert!(plan(&failed_turn(user("u2", json!("go"))), &[]).is_none());
        // The block is in the answered turn before it.
        let mut messages = failed_turn(user("u2", json!("go")));
        messages.truncate(5);
        assert!(plan(&messages, &[sent("go")]).is_none());
    }

    /// A message sent while Claude worked doesn't open a turn.
    #[test]
    fn a_message_sent_mid_turn_goes_along() {
        let mut messages = failed_turn(user("u2", json!("go")));
        messages.extend([user("u3", json!("also this")), reply("a3"), result()]);
        let inputs = [sent("go"), sent("also this"), sent("not read yet")];
        let plan = plan(&messages, &inputs).unwrap();
        assert_eq!(plan.resume_at, "a1");
        assert_eq!(plan.replay.first.row.text, "go");
        let later: Vec<_> = plan.replay.later.iter().map(|l| &l.row.text).collect();
        assert_eq!(later, ["also this", "not read yet"]);
        assert_eq!(plan.dropped_tool_uses, ["Edit a2", "Edit a3"]);
    }

    #[test]
    fn only_the_clis_own_report_starts_recovery() {
        const TEXT: &str = "`thinking` or `redacted_thinking` blocks cannot be modified";
        let msg = |model: &str, parent: Value| {
            json!({"type": "assistant", "parent_tool_use_id": parent,
                "message": {"model": model, "content": [{"type": "text", "text": TEXT}]}})
        };
        assert!(is_replay_error(&msg("<synthetic>", Value::Null)));
        assert!(!is_replay_error(&msg("claude-opus-5-6", Value::Null)));
        assert!(!is_replay_error(&msg("<synthetic>", json!("toolu_1"))));
    }
}
