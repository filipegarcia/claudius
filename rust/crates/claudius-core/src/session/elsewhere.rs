//! A chat that is also open in another program: `claude --resume` in a
//! terminal, or an editor (GF1033, GF1034). Not in the TS, where the notice
//! is part of one reply, and a message after such a turn goes to a CLI that
//! doesn't know it, so one side's turns are gone at the next start.
//!
//! A turn of another program marks the chat. Before the next message
//! [`SessionManager::for_send`] starts the idle CLI again on the transcript
//! as it is now. While it can't (the other program still has the chat open,
//! or a loop or an agent runs in our CLI) the message waits in the queue, and
//! the chat says so. "Send now" on it is the user's decision to go on here.
//!
//! [`SessionManager::for_send`]: crate::session_manager::SessionManager::for_send

use claudius_agent::js;
use serde_json::{Value, json};

use super::{Session, State};
use crate::now_ms;
use crate::peer_source::{OpenElsewhereInfo, open_elsewhere_where};

/// What our CLI calls itself in the transcript, unless its environment says
/// otherwise (`Options::to_env`).
const OWN_ENTRYPOINT: &str = "sdk-ts";

/// A record this much older than the start is one the start may have missed.
const START_SLACK_MS: i64 = 1_000;

#[derive(Debug, Default)]
pub(super) struct Elsewhere {
    /// When the transcript was read for the CLI to resume. Another program's
    /// records from before that are known to it.
    pub history_read_at: i64,
    /// Another program had a turn since.
    outside_turn: bool,
    /// Where else the chat is open, as the tabs were told. `None` until that
    /// was first looked up.
    open: Option<Option<OpenElsewhereInfo>>,
    /// The waiting messages have been explained.
    explained: Option<Wait>,
}

/// Why a message waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    /// The other program still has the chat open.
    Open,
    /// A loop or an agent runs in our CLI, and would end with it.
    Work,
}

/// Whether the record `m` with this `entrypoint` was written by another
/// program than the CLI that calls itself `own`.
fn is_outside(m: &Value, entrypoint: Option<&str>, own: &str) -> bool {
    match entrypoint {
        Some(e) if e != own => true,
        Some(_) if own == OWN_ENTRYPOINT => false,
        // An old CLI, or ours has the name of a terminal's (Claudius started
        // from one). A prompt that wasn't sent from here, then.
        _ => {
            if m["type"] != "user" || m.get("isMeta").is_some_and(js::truthy) {
                return false;
            }
            let content = &m["message"]["content"];
            let of_tool = |b: &Value| b["type"] == "tool_result";
            if content.as_array().is_some_and(|c| c.iter().any(of_tool)) {
                return false;
            }
            let text = crate::thinking_replay::extract_message_text(&m["message"]);
            let text = js::trim(&text);
            !text.is_empty() && !text.starts_with('<')
        }
    }
}

impl State {
    /// `m`, new from the transcript, written at `at`.
    pub(super) fn note_outside(
        &mut self,
        m: &Value,
        at: Option<i64>,
        entrypoint: Option<&str>,
        own: &str,
    ) {
        let since = self.elsewhere.history_read_at - START_SLACK_MS;
        if at.is_some_and(|at| at >= since) && is_outside(m, entrypoint, own) {
            self.elsewhere.outside_turn = true;
        }
    }

    /// Nothing may go to this CLI now: it doesn't know the newest turns.
    pub(super) fn waits_for_restart(&self) -> bool {
        self.elsewhere.outside_turn && self.is_idle_for_dispatch()
    }

    /// For a tab that connects.
    pub(super) fn open_elsewhere_event(&self) -> Option<Value> {
        let open = self.elsewhere.open.as_ref()?;
        Some(
            json!({"type": "open_elsewhere", "info": open.as_ref().map(OpenElsewhereInfo::to_value)}),
        )
    }
}

impl Session {
    pub(crate) fn own_entrypoint(&self) -> String {
        let env = self.query_env();
        let set = env.get("CLAUDE_CODE_ENTRYPOINT").filter(|e| !e.is_empty());
        set.map_or(OWN_ENTRYPOINT, String::as_str).to_owned()
    }

    /// Another program had a turn that our CLI doesn't know.
    pub fn has_outside_turn(&self) -> bool {
        self.with(|st| st.elsewhere.outside_turn)
    }

    pub(crate) fn waits_for_restart(&self) -> bool {
        self.with(|st| !st.done && st.waits_for_restart())
    }

    /// Whether a restart would end something that runs in our CLI.
    pub(crate) fn has_running_work(&self) -> bool {
        self.has_armed_loops(now_ms()) || self.has_live_background_agents()
    }

    /// A message is waiting that no Stop holds.
    pub(crate) fn has_message_to_send(&self) -> bool {
        self.load_queue_if_needed();
        self.with(|st| st.queue.iter().any(|r| !r.held_by_stop))
    }

    /// Where else the chat is open now. Tells the tabs about a change only:
    /// a notice the user closed stays closed.
    pub fn set_open_elsewhere(&self, info: Option<OpenElsewhereInfo>) {
        self.with(|st| {
            // The first look finds nothing: there's no notice to take back.
            let first = st.elsewhere.open.is_none();
            if (first && info.is_none()) || st.elsewhere.open.as_ref() == Some(&info) {
                return;
            }
            st.elsewhere.open = Some(info);
            if let Some(ev) = st.open_elsewhere_event() {
                st.fan_out(&std::sync::Arc::new(ev));
            }
        });
    }

    pub(crate) fn is_open_elsewhere(&self) -> bool {
        self.with(|st| matches!(st.elsewhere.open, Some(Some(_))))
    }

    /// The notice was in the reply that opened the chat.
    pub fn opened_elsewhere(&self, info: OpenElsewhereInfo) {
        self.with(|st| {
            st.elsewhere.open.get_or_insert(Some(info));
        });
    }

    /// Say why the messages wait, once for each reason.
    pub(crate) fn explain_wait(&self, why: Wait) {
        let content = self.with(|st| {
            if st.elsewhere.explained.replace(why) == Some(why) {
                return None;
            }
            let open = st.elsewhere.open.iter().flatten().next();
            let other = open_elsewhere_where(open.and_then(|i| i.entrypoint.as_deref()));
            Some(match why {
                Wait::Open => format!(
                    "This chat went on in {other}, where it is still open. Your message waits in the queue: close the chat there and it is sent, or choose \"Send now\" to go on here."
                ),
                Wait::Work => "This chat went on in another program, and Claude has to start again here to know about it. That would end the loop or agent that is still running, so your message waits in the queue until that is done. \"Send now\" sends it without those turns.".to_owned(),
            })
        });
        let Some(content) = content else { return };
        self.broadcast(json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "informational",
                "level": "warning",
                "content": content,
                "uuid": uuid::Uuid::new_v4().to_string(),
                "session_id": self.id,
            },
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_record_it_is() {
        let user = |content: Value| json!({"type": "user", "message": {"content": content}});
        let reply = json!({"type": "assistant", "message": {"content": "x"}});
        let boundary = json!({"type": "system", "subtype": "compact_boundary"});
        for m in [&user(json!("hi")), &reply, &boundary] {
            assert!(is_outside(m, Some("cli"), "sdk-ts"));
            assert!(!is_outside(m, Some("sdk-ts"), "sdk-ts"));
        }
        // No telling by name: a prompt that wasn't sent from here.
        for (name, own) in [(None, "sdk-ts"), (Some("cli"), "cli")] {
            assert!(is_outside(&user(json!("hi")), name, own));
            assert!(!is_outside(&reply, name, own));
            for ours in [
                json!([{"type": "tool_result", "content": "x"}]),
                json!("<task-notification>done</task-notification>"),
                json!(""),
            ] {
                assert!(!is_outside(&user(ours), name, own));
            }
        }
    }
}
