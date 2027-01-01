//! What the composer asks of the session: [`ComposerTarget`].
//!
//! The composer reads the bound session's `ChatState` (status, queue,
//! suggestions, the sent prompts its history recalls) and calls the
//! actions `useSession()` hands `PromptInput` / `QueueIndicator` /
//! `PromptSuggestions` in `ChatSurface.tsx` (`send`, `editQueued`,
//! `reorderQueued`, `sendQueuedNow`, `sendAllQueuedNow`, `cancelQueued`,
//! `interrupt`), each as a [`SessionCall`]. Its own requests (the
//! per-session draft, `!`-mode bash, the prompt color) are plain
//! [`FetchRequest`]s the target runs against the server.
//!
//! **Over a live session.** `claudius_app::targets::LiveComposer` runs each
//! call on the mounted chat for the session it names and answers it by the
//! call's own number, so no caller can take another's result (GF178).

use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{Action, Effect, FetchOutcome, FetchRequest};
use claudius_client::queue::{SendImage, SendOpts};
use claudius_client::state::ChatState;
use claudius_client::{AttachedImage, ClientEnv};
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::oneshot;
use futures::future::Shared;
use serde_json::{Value, json};

/// A message on its way ([`ComposerTarget::keep_unsent`]).
pub struct Unsent {
    pub session: String,
    pub what: Outgoing,
    /// The call's result.
    pub answer: Shared<oneshot::Receiver<Value>>,
}

/// What [`Unsent::answer`] decides about.
pub enum Outgoing {
    /// A message: its answer says whether it was sent.
    Message {
        text: String,
        images: Vec<AttachedImage>,
    },
    /// A message that waits for its mode: not sent, whatever the answer.
    Waiting {
        text: String,
        images: Vec<AttachedImage>,
    },
    /// A queued message's Edit: its answer is the row, which has left the
    /// queue for the box (GF945).
    Lifted,
}

impl Outgoing {
    /// The text and pictures to save, when `answer` leaves them nowhere else.
    pub fn to_save(self, answer: Option<&Value>) -> Option<(String, Vec<AttachedImage>)> {
        match self {
            Outgoing::Message { text, images } => answer
                .map_or_else(crate::rules::undelivered, crate::rules::send_delivery)
                .is_err()
                .then_some((text, images)),
            Outgoing::Waiting { text, images } => Some((text, images)),
            Outgoing::Lifted => answer
                .filter(|v| !v.is_null())
                .map(crate::model::lifted_row),
        }
    }
}

/// A `useSession()` action the composer calls.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionCall {
    /// `send(text, images, opts)`: what `handleSend` passes for a typed
    /// prompt (`reportsFailureInline`, `inlinePastes`) or a picked
    /// suggestion (`fromSuggestion`). Resolves with a `SendResult`.
    Send {
        text: String,
        images: Vec<AttachedImage>,
        opts: SendOpts,
    },
    /// `editQueued(qid)`: resolves with `{ text, images? }` or `null`.
    EditQueued { qid: String },
    /// `reorderQueued(qid, dir)`.
    ReorderQueued { qid: String, dir: f64 },
    /// `sendQueuedNow(qid)`.
    SendQueuedNow { qid: String },
    /// `sendAllQueuedNow()`.
    SendAllQueuedNow,
    /// `cancelQueued(qid)`.
    CancelQueued { qid: String },
    /// `interrupt()`.
    Interrupt,
    // ---- `handleSend`'s slash commands (U07d)
    /// `submitAskAnswer(requestId, answers)`: `[]` declines the ask.
    SubmitAskAnswer { request_id: String, answers: Value },
    /// `createNewSession()` (`/clear`): resolves with the new id or `null`.
    CreateNewSession,
    /// `renameTitle(title)`: resolves with `{ ok, error?, warning? }`.
    RenameTitle { title: String },
    /// `setGoal(text)`: resolves with `{ ok, error? }`.
    SetGoal { text: String },
    /// `clearGoal()`: resolves with `{ ok, error? }`.
    ClearGoal,
    /// `setModel(model, source)`.
    SetModel { model: String, source: String },
    /// `setPermissionMode(mode)`.
    SetPermissionMode { mode: String },
    /// Plan mode for the message after it (`/plan <text>`): resolves with
    /// `{ ok, error? }`.
    EnterPlan,
    /// `setEffort(level, { sessionOnly })`.
    SetEffort { level: String, session_only: bool },
    /// `setUltracode(on)`.
    SetUltracode { on: bool },
    /// `setAdvisorModel(model)` (`None`: off).
    SetAdvisorModel { model: Option<String> },
    /// `requestRecap(origin)`.
    RequestRecap { origin: String },
}

impl SessionCall {
    /// Runs the call on the session's state machine.
    pub fn apply(&self, state: &mut ChatState, env: &mut dyn ClientEnv) -> Vec<Effect> {
        match self {
            SessionCall::Send { text, images, opts } => {
                let imgs: Vec<SendImage> = images
                    .iter()
                    .map(|im| SendImage {
                        id: Some(im.id.clone()),
                        ordinal: Some(im.ordinal),
                        data: im.data.clone(),
                        media_type: im.media_type.clone(),
                    })
                    .collect();
                let imgs = (!imgs.is_empty()).then_some(&imgs[..]);
                state.send(text, imgs, opts, env)
            }
            SessionCall::EditQueued { qid } => state.edit_queued(qid, env),
            SessionCall::ReorderQueued { qid, dir } => state.reorder_queued(qid, *dir, env),
            SessionCall::SendQueuedNow { qid } => state.send_queued_now(qid, env),
            SessionCall::SendAllQueuedNow => state.send_all_queued_now(env),
            SessionCall::CancelQueued { qid } => state.cancel_queued(qid, env),
            SessionCall::Interrupt => state.interrupt(env),
            SessionCall::SubmitAskAnswer {
                request_id,
                answers,
            } => state.submit_ask_answer(request_id, answers, env),
            SessionCall::CreateNewSession => state.create_new_session(env),
            SessionCall::RenameTitle { title } => state.rename_title(title, env),
            SessionCall::SetGoal { text } => state.set_goal(text, env),
            SessionCall::ClearGoal => state.clear_goal(env),
            SessionCall::SetModel { model, source } => {
                state.set_model(Some(model), Some(source), env)
            }
            SessionCall::SetPermissionMode { mode } => state.set_permission_mode(mode, env),
            SessionCall::EnterPlan => state.enter_plan_mode(env),
            SessionCall::SetEffort {
                level,
                session_only,
            } => state.set_effort(level, *session_only, env),
            SessionCall::SetUltracode { on } => state.set_ultracode(*on, env),
            SessionCall::SetAdvisorModel { model } => {
                state.set_advisor_model(model.as_deref(), env)
            }
            SessionCall::RequestRecap { origin } => state.request_recap(Some(origin), env),
        }
    }

    /// What its promise resolves with when it wasn't sent, as the hook
    /// answers without a session (`null` for a `void` action).
    pub fn unsent(&self) -> Value {
        match self {
            SessionCall::Send { .. } | SessionCall::EnterPlan => {
                json!({"ok": false, "error": "no session"})
            }
            SessionCall::RenameTitle { .. }
            | SessionCall::SetGoal { .. }
            | SessionCall::ClearGoal => json!({"ok": false, "error": "no active session"}),
            _ => Value::Null,
        }
    }

    /// The [`Action`] its promise resolves as (`Effect::ActionResolved`),
    /// or `None` for a `void` action.
    pub fn resolves_as(&self) -> Option<Action> {
        match self {
            SessionCall::Send { .. } => Some(Action::Send),
            SessionCall::EditQueued { qid } => Some(Action::EditQueued { qid: qid.clone() }),
            SessionCall::CreateNewSession => Some(Action::CreateNewSession),
            SessionCall::RenameTitle { .. } => Some(Action::RenameTitle),
            SessionCall::SetGoal { .. } => Some(Action::SetGoal),
            SessionCall::ClearGoal => Some(Action::ClearGoal),
            SessionCall::EnterPlan => Some(Action::EnterPlan),
            _ => None,
        }
    }
}

/// [`ComposerTarget::start_goal`]'s results: the goal's, the send's.
pub type GoalReceivers = (oneshot::Receiver<Value>, oneshot::Receiver<Value>);

/// What the composer reads and calls. `Send + Sync` like
/// `TranscriptSource`, so one value can serve both.
pub trait ComposerTarget: Send + Sync + 'static {
    /// Calls `f` with the session's state; `false` (and no call) when the
    /// target holds none for that id.
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool;

    /// The sessions whose state changed, from now on (the
    /// `TranscriptSource` feed's type, so a target that is also the
    /// transcripts' source hands out the same feed).
    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange>;

    /// Runs `call` on the session. The receiver gets the promise's value
    /// (`Effect::ActionResolved`'s `outcome`); a `void` action (or a
    /// session the target doesn't hold) drops the sender. A dropped `send`
    /// reads as a rejected promise: undelivered, `"unknown"`.
    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value>;

    /// `startGoal`'s two calls, made together (GF179): `setGoal(goal)`,
    /// then `send` on the same session once it settled (after a failed goal
    /// only with `if_goal_fails`), whether or not the composer is still
    /// there. The receivers get each one's result, the send's closed when
    /// it isn't sent. `None`: the target can't, and the composer makes the
    /// calls itself, one after the other.
    fn start_goal(
        &self,
        _session_id: &str,
        _goal: String,
        _send: SessionCall,
        _if_goal_fails: bool,
    ) -> Option<GoalReceivers> {
        None
    }

    /// Puts a message that wasn't sent into `session_id`'s saved draft,
    /// after what is there (`restoreUndelivered`'s "save-to-origin"), in one
    /// go: no other write of that draft comes in between, and it doesn't
    /// need the composer. `false`: the target can't, and the composer makes
    /// the two requests itself.
    fn save_to_draft(&self, _session_id: &str, _text: &str, _images: &[AttachedImage]) -> bool {
        false
    }

    /// The composer goes while these are on their way: each one that turns
    /// out not to be sent goes to its session's draft, in this order.
    /// `false`: the target can't, and the composer saves what it still sees.
    fn keep_unsent(&self, _sent: Vec<Unsent>) -> bool {
        false
    }

    /// Whether `session_id`'s draft couldn't be saved and is only in memory
    /// (GF969).
    fn draft_unsaved(&self, _session_id: &str) -> bool {
        false
    }

    /// The sessions whose [`Self::draft_unsaved`] changed, from now on.
    fn draft_changes(&self) -> UnboundedReceiver<String> {
        futures::channel::mpsc::unbounded().1
    }

    /// Runs one of the composer's own requests (relative URL, as the
    /// browser's `fetch` would).
    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome>;
}

/// A receiver whose sender is already gone.
pub fn closed<T>() -> oneshot::Receiver<T> {
    oneshot::channel().1
}
