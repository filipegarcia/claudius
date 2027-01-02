//! The chat route's composer and prompt cards over the live chat (U07e,
//! U08c): a [`ComposerTarget`] and a [`PromptSource`] on the mounted
//! [`LiveChat`], as `ChatSurface.tsx` hands `PromptInput` and the prompt
//! components the hook's state and actions.
//!
//! It reads what [`LiveTranscripts`] reads (the mounted chat's state while
//! it is bound to the session, and the same change feed), runs each
//! [`SessionCall`] on the chat for the session it names
//! ([`LiveChat::act_on`], which also answers its promise). The composer's own requests (the draft,
//! `!` bash, the prompt color) go over the chat's own transport
//! ([`LiveChat::fetch`]), as the browser's `fetch` would.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_composer::rules;
use claudius_composer::target::{ComposerTarget, GoalReceivers, SessionCall, Unsent, closed};
use claudius_prompts::target::Act;
use claudius_prompts::{PromptSource, PromptTarget};
use claudius_transport::Lanes;
use claudius_transport::lanes::lane_of;
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::stream::BoxStream;
use serde_json::Value;

use crate::chat::{LiveChat, PageIo, PickNotice, bash_session, encode_component};
use crate::transcripts::LiveTranscripts;

pub struct LiveComposer {
    transcripts: LiveTranscripts,
    /// How the sessions the composer was on are reached, by their id as a
    /// URL has it: a draft is still saved after its page is gone.
    pages: Mutex<HashMap<String, PageIo>>,
    /// Where a prompt card's message goes to be sent from the box
    /// ([`Self::page_sends`]).
    prompts: Mutex<Option<UnboundedSender<(String, String)>>>,
    /// Who hears of a pick (`/model`, `/effort`, ...) that isn't made.
    picks: Mutex<Option<PickNotice>>,
    /// The window's write lanes, which know the drafts not saved yet.
    lanes: Lanes,
}

impl LiveComposer {
    pub fn new(transcripts: LiveTranscripts) -> Self {
        LiveComposer {
            transcripts,
            pages: Mutex::default(),
            prompts: Mutex::default(),
            picks: Mutex::default(),
            lanes: Lanes::new(),
        }
    }

    /// Tells `notice` of the picks that aren't made.
    pub(crate) fn report_to(&self, notice: PickNotice) {
        *self.picks.lock().unwrap() = Some(notice);
    }

    pub(crate) fn pick_notice(&self) -> Option<PickNotice> {
        self.picks.lock().unwrap().clone()
    }

    /// Reads the unsaved drafts of the window's `lanes` (GF969).
    pub fn with_lanes(mut self, lanes: Lanes) -> Self {
        lanes.merge_drafts_with(rules::join_draft_bodies);
        self.lanes = lanes;
        self
    }

    /// The mounted chat, when it shows `session_id`: bound to it, or resting
    /// or waking on it (the call wakes it or queues on the wake).
    fn chat_for(&self, session_id: &str) -> Option<LiveChat> {
        let chat = self
            .transcripts
            .chat()
            .filter(|c| c.shown_session().as_deref() == Some(session_id))?;
        let mut pages = self.pages.lock().unwrap();
        pages.insert(encode_component(session_id), chat.io());
        Some(chat)
    }

    /// Calls still waiting on their promise.
    pub fn waiting(&self) -> usize {
        self.transcripts.chat().map_or(0, |c| c.waiting())
    }

    /// The prompt cards' messages (`(session, text)`: a reopened question's
    /// answers), for the page to send from its box, as `handleSend` does.
    pub fn page_sends(&self) -> UnboundedReceiver<(String, String)> {
        let (tx, rx) = unbounded();
        *self.prompts.lock().unwrap() = Some(tx);
        rx
    }

    /// Sends a prompt card's `text` on `session_id`: through the page's box
    /// if it listens, else from here. One that isn't sent goes to the
    /// session's draft either way.
    pub fn send_prompt(&self, session_id: &str, text: String) {
        let sent = (session_id.to_owned(), text);
        let (session, text) = match &*self.prompts.lock().unwrap() {
            Some(tx) => match tx.unbounded_send(sent) {
                Ok(()) => return,
                Err(e) => e.into_inner(),
            },
            None => sent,
        };
        self.send_without_box(&session, text);
    }

    /// [`Self::send_prompt`] with no box to send it from.
    pub(crate) fn send_without_box(&self, session: &str, text: String) {
        let rx = self.call(
            session,
            SessionCall::Send {
                text: text.clone(),
                images: Vec::new(),
                opts: SendOpts::default(),
            },
        );
        let Some(io) = self.io(&encode_component(session)) else {
            return;
        };
        let session = session.to_owned();
        let saving = io.lanes.saving();
        io.rt.clone().spawn(async move {
            let _saving = saving;
            let sent = rx.await.ok();
            if sent
                .as_ref()
                .map_or_else(rules::undelivered, rules::send_delivery)
                .is_err()
            {
                save_to_draft(&io, &session, &text, &[]).await;
            }
        });
    }

    fn io(&self, session: &str) -> Option<PageIo> {
        let page = self.pages.lock().unwrap().get(session).cloned();
        page.or_else(|| Some(self.transcripts.chat()?.io()))
    }
}

/// The answer to a call for a session the chat isn't on, as the hook's
/// without one (`{ ok: false, error: "no session" }`).
fn not_sent(call: &SessionCall) -> oneshot::Receiver<Value> {
    if call.resolves_as().is_none() {
        return closed();
    }
    let (tx, rx) = oneshot::channel();
    let _ = tx.send(call.unsent());
    rx
}

/// Appends a message to `session`'s saved draft: the read and the write in
/// one place in the draft's lane, taken here.
fn save_to_draft(
    io: &PageIo,
    session: &str,
    text: &str,
    images: &[AttachedImage],
) -> impl Future<Output = ()> + Send + 'static {
    let read = rules::draft_request(session, None);
    let turn = lane_of(read.method, &read.url, None).map(|(key, hold)| (io.lanes.turn(&key), hold));
    let (lanes, transport) = (io.lanes.clone(), io.transport.clone());
    let session = session.to_owned();
    let (text, images) = (text.to_owned(), images.to_vec());
    let saving = io.lanes.saving();
    async move {
        let _saving = saving;
        let save = async {
            let read = lanes.fetch_draft(transport.clone(), read).await;
            let body = rules::undelivered_draft_body(&read, &text, &images);
            lanes
                .fetch_draft(transport, rules::draft_request(&session, Some(body)))
                .await;
        };
        match turn {
            Some((turn, hold)) => turn.run(hold, save).await,
            None => save.await,
        }
    }
}

impl ComposerTarget for LiveComposer {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        TranscriptSource::read(&self.transcripts, session_id, f)
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        TranscriptSource::subscribe(&self.transcripts)
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        let pick = matches!(
            call,
            SessionCall::SetModel { .. }
                | SessionCall::SetPermissionMode { .. }
                | SessionCall::SetEffort { .. }
                | SessionCall::SetUltracode { .. }
                | SessionCall::SetAdvisorModel { .. }
        );
        let picks = self.pick_notice().filter(|_| pick);
        let Some(chat) = self.chat_for(session_id) else {
            // A split pane or pop-out whose session still opens (GF386).
            if let Some(n) = picks {
                n.send();
            }
            return not_sent(&call);
        };
        // A new session isn't a call on this one: it doesn't wake it.
        if call == SessionCall::CreateNewSession {
            return chat.create_new_session();
        }
        if let SessionCall::RenameTitle { title } = &call {
            return chat.rename(session_id, title);
        }
        if call.resolves_as().is_none() {
            chat.tell_or(session_id, move |s, env| call.apply(s, env), picks);
            return closed();
        }
        let unsent = call.unsent();
        let show =
            matches!(&call, SessionCall::Send { opts, .. } if !opts.as_slash_command).then(|| {
                let call = call.clone();
                Arc::new(move |s: &mut ChatState| {
                    call.apply(s, &mut crate::chat::AppEnv::default());
                }) as _
            });
        chat.act_shown(session_id, move |s, env| call.apply(s, env), unsent, show)
    }

    fn start_goal(
        &self,
        session_id: &str,
        goal: String,
        send: SessionCall,
        if_goal_fails: bool,
    ) -> Option<GoalReceivers> {
        let Some(chat) = self.chat_for(session_id) else {
            let goal = SessionCall::SetGoal { text: goal };
            return Some((not_sent(&goal), not_sent(&send)));
        };
        Some(chat.start_goal(
            session_id,
            move |s, env| s.set_goal(&goal, env),
            move |s, env| send.apply(s, env),
            if_goal_fails,
        ))
    }

    fn save_to_draft(&self, session_id: &str, text: &str, images: &[AttachedImage]) -> bool {
        let Some(io) = self.io(&encode_component(session_id)) else {
            return false;
        };
        io.rt.spawn(save_to_draft(&io, session_id, text, images));
        true
    }

    fn keep_unsent(&self, sent: Vec<Unsent>) -> bool {
        let sent: Vec<_> = sent
            .into_iter()
            .filter_map(|u| Some((self.io(&encode_component(&u.session))?, u)))
            .collect();
        let Some((io, _)) = sent.first() else {
            return false;
        };
        let (rt, saving) = (io.rt.clone(), io.lanes.saving());
        rt.spawn(async move {
            let _saving = saving;
            for (io, u) in sent {
                let answer = u.answer.await.ok();
                if let Some((text, images)) = u.what.to_save(answer.as_ref()) {
                    save_to_draft(&io, &u.session, &text, &images).await;
                }
            }
        });
        true
    }

    fn draft_unsaved(&self, session_id: &str) -> bool {
        self.lanes.draft_unsaved(session_id)
    }

    fn draft_changes(&self) -> UnboundedReceiver<String> {
        self.lanes.draft_changes()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        // `!` bash needs the session live (U23): a resting chat wakes, and
        // the command goes once its boot bound the session.
        if req.method == "POST" && bash_session(&req.url).is_some() {
            return match self.transcripts.chat() {
                Some(chat) => chat.bash(req),
                None => closed(),
            };
        }
        // A draft goes over its own session's page, which may be gone.
        let draft = req
            .url
            .strip_prefix("/api/sessions/")
            .and_then(|rest| rest.strip_suffix("/prompt-draft"));
        if let Some(id) = draft
            && let Some(io) = self.io(id)
        {
            let mut pages = self.pages.lock().unwrap();
            pages.entry(id.to_owned()).or_insert_with(|| io.clone());
            return io.fetch(req);
        }
        match self.transcripts.chat() {
            Some(chat) => chat.fetch(req),
            None => closed(),
        }
    }
}

/// The prompt cards over the live chat (U08c): a [`PromptTarget`] per tab
/// that reads and answers the mounted chat while it is bound to the tab's
/// session, and shows nothing otherwise (another tab's cards come back
/// when the chat switches to it, as `ChatSurface` shows only the bound
/// session's prompts).
pub struct LivePromptSource {
    transcripts: LiveTranscripts,
    composer: Arc<LiveComposer>,
    auto_mode: Arc<Mutex<AutoMode>>,
}

impl LivePromptSource {
    /// `composer`: the page's, which sends what a card answers with.
    pub fn new(transcripts: LiveTranscripts, composer: Arc<LiveComposer>) -> Self {
        LivePromptSource {
            transcripts,
            composer,
            auto_mode: Arc::default(),
        }
    }
}

impl PromptSource for LivePromptSource {
    fn target(&self, session_id: &str) -> Option<Arc<dyn PromptTarget>> {
        Some(Arc::new(LivePrompts {
            session_id: session_id.to_owned(),
            transcripts: self.transcripts.clone(),
            composer: self.composer.clone(),
            auto_mode: self.auto_mode.clone(),
        }))
    }

    fn set_shown(&self, shown: bool) {
        let mut am = self.auto_mode.lock().unwrap();
        if am.away != shown {
            return;
        }
        am.away = !shown;
        if shown {
            // The cards read again, and ask.
            am.subscribers.retain(|tx| tx.unbounded_send(()).is_ok());
        } else {
            am.cwd = None;
            am.visit += 1;
        }
    }
}

/// `useDisableAutoMode(session.cwd)` for the cards (U08f;
/// useDisableAutoMode.ts:23, ChatSurface.tsx:442): the user settings'
/// `disableAutoMode`, asked for when the chat's cwd changes and when the
/// page comes back (GF111). As the
/// hook's state, an answer stands until the next one: no cwd, a failed
/// request, a non-2xx or a body that doesn't parse keep it.
#[derive(Default)]
struct AutoMode {
    /// The cwd last asked about.
    cwd: Option<String>,
    /// The page is off screen: its hook isn't mounted.
    away: bool,
    /// Counts the page's mounts: an earlier one's answer is dropped.
    visit: u64,
    disabled: bool,
    /// Woken when an answer lands.
    subscribers: Vec<UnboundedSender<()>>,
}

/// A settings hook's `if (!res.ok) return; const data = await res.json()`:
/// the parsed body (`res.json()` skips a BOM), or `None` where the hook
/// keeps its last answer (a failed request, a non-2xx, a body that isn't
/// JSON, or a `null` one, whose `.settings` throws into the `.catch`).
pub(crate) fn settings_reply(outcome: &FetchOutcome) -> Option<Value> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return None;
    };
    if !outcome.ok() {
        return None;
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let data = claudius_core::js_string::parse(text).ok()?;
    (!data.is_null()).then_some(data)
}

/// The hook's `.then`: the answer, or `None` to keep the last one
/// ([`settings_reply`]).
fn auto_mode_answer(outcome: &FetchOutcome) -> Option<bool> {
    let data = settings_reply(outcome)?;
    let settings = claudius_agent::js::prop(Some(&data), "settings");
    Some(claudius_core::auto_mode_disabled::is_auto_mode_disabled(
        settings,
    ))
}

/// A state with nothing pending, for a tab the chat isn't on.
static NOTHING_PENDING: LazyLock<ChatState> = LazyLock::new(|| ChatState::new(""));

struct LivePrompts {
    session_id: String,
    transcripts: LiveTranscripts,
    composer: Arc<LiveComposer>,
    auto_mode: Arc<Mutex<AutoMode>>,
}

impl LivePrompts {
    fn chat(&self) -> Option<LiveChat> {
        self.transcripts.chat().filter(|c| {
            !c.is_resting() && c.session_id().as_deref() == Some(self.session_id.as_str())
        })
    }

    /// The hook's effect on `[cwd]`: asks for the user settings when the
    /// bound chat's cwd isn't the one last asked about. A later cwd's
    /// answer wins (the hook aborts the earlier request).
    fn ask_auto_mode(&self, chat: &LiveChat, state: &ChatState) {
        let Some(cwd) = state.cwd.as_str() else {
            return;
        };
        let visit = {
            let mut am = self.auto_mode.lock().unwrap();
            if am.away || am.cwd.as_deref() == Some(cwd) {
                return;
            }
            am.cwd = Some(cwd.to_owned());
            am.visit
        };
        let Some(url) = claudius_status::picker::settings_url(Some(cwd)) else {
            return;
        };
        let auto_mode = self.auto_mode.clone();
        let cwd = cwd.to_owned();
        chat.fetch_then(claudius_status::target::get(url), move |outcome| {
            let Some(disabled) = auto_mode_answer(&outcome) else {
                return;
            };
            let mut am = auto_mode.lock().unwrap();
            if am.visit != visit || am.cwd.as_deref() != Some(cwd.as_str()) {
                return;
            }
            am.disabled = disabled;
            am.subscribers.retain(|tx| tx.unbounded_send(()).is_ok());
        });
    }
}

impl PromptTarget for LivePrompts {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) {
        match self.chat() {
            Some(chat) => {
                let state = chat.state();
                self.ask_auto_mode(&chat, &state);
                f(&state)
            }
            None => f(&NOTHING_PENDING),
        }
    }

    fn act(&self, f: Act) {
        // Named: a tab picked just before is shown by the time `f` runs.
        if let Some(chat) = self.chat() {
            chat.tell(&self.session_id, move |s, env| f(s, env));
        }
    }

    /// A reopened question's answers, sent as `handleSend(text)` sends them
    /// (GF184): a resting tab wakes for them, and answers that can't go come
    /// back to the session's box or draft.
    fn send_prompt(&self, text: String) {
        self.composer.send_prompt(&self.session_id, text);
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        let id = self.session_id.clone();
        let chat = TranscriptSource::subscribe(&self.transcripts)
            .filter(move |c| futures::future::ready(c.session_id == id))
            .map(|_| ());
        let (tx, answers) = unbounded();
        self.auto_mode.lock().unwrap().subscribers.push(tx);
        futures::stream::select(chat, answers).boxed()
    }

    fn auto_mode_disabled(&self) -> bool {
        self.auto_mode.lock().unwrap().disabled
    }

    /// `tabLabelFor(sessionId, sessions, sessionTitle)` over the chat's
    /// merged list and live title.
    fn session_label(&self) -> Option<String> {
        let st = self.chat()?.state();
        let rows = crate::chat::session_rows(&st.sessions);
        Some(crate::tabs::tab_label(
            &self.session_id,
            &rows,
            None,
            st.session_title.as_str(),
            crate::tabs::current_year(),
        ))
    }

    /// The page's origin (`window.location.origin`).
    fn own_origin(&self) -> Option<String> {
        Some(crate::shell::PAGE_ORIGIN.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16, body: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status,
            body: body.to_owned(),
        }
    }

    #[test]
    fn auto_mode_answer_reads_the_user_setting() {
        let on = r#"{"settings":{"disableAutoMode":"disable"}}"#;
        assert_eq!(auto_mode_answer(&reply(200, on)), Some(true));
        // `res.json()` skips a BOM.
        assert_eq!(
            auto_mode_answer(&reply(200, &format!("\u{feff}{on}"))),
            Some(true)
        );
        let nested = r#"{"settings":{"permissions":{"disableAutoMode":"disable"}}}"#;
        assert_eq!(auto_mode_answer(&reply(200, nested)), Some(true));
        // Anything else is an answer too: Auto mode is available.
        for body in [
            r#"{"settings":{}}"#,
            r#"{"settings":{"disableAutoMode":true}}"#,
            r#"{"settings":null}"#,
            "{}",
            "5",
        ] {
            assert_eq!(auto_mode_answer(&reply(200, body)), Some(false), "{body}");
        }
    }

    #[test]
    fn auto_mode_answer_keeps_the_last_one_when_the_hook_would() {
        // `if (!res.ok) return`, and the `.catch`: a failed fetch, a body
        // that isn't JSON, `null.settings`.
        for outcome in [
            reply(500, r#"{"settings":{"disableAutoMode":"disable"}}"#),
            reply(200, "not json"),
            reply(200, "null"),
            FetchOutcome::Failed("offline".into()),
        ] {
            assert_eq!(auto_mode_answer(&outcome), None, "{outcome:?}");
        }
    }
}
