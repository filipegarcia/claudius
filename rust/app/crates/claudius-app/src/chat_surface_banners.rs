//! The chat route's surface banners (U26): every chat-surface banner, panel,
//! toast, and error list that `ChatSurface.tsx` mounts around the transcript
//! and composer alongside the notice panels (`chat_banners.rs`):
//!
//! - [`loading_bar_el`]: `LoadingBar` (`ChatSurface.tsx:2515`), thin 3px
//!   indeterminate progress bar under `StatusLine`.
//! - [`session_header_el`]: `session-header` (`ChatSurface.tsx:2527-2568`),
//!   framing `RecapBanner` (session title, inline rename + `session.focusTitle`
//!   shortcut chip, "show goal" affordance) above `GoalBanner`.
//! - [`todos_auto_cleared_el`]: `TodosAutoClearedToast` (`:2569`), 6s polite
//!   status toast when the server auto-clears todos.
//! - [`todos_banner_el`]: `TodosBanner` (`:2573`), collapsible pinned to-do
//!   list with per-item complete/reopen/delete, stale badge, and durable Clear.
//! - [`feedback_banner_el`]: `FeedbackBanner` (`:2593`), session-quality survey
//!   with 7-day localStorage cooldown, 30s auto-fade, 3s thanks linger, and
//!   graceful-fail fallback link.
//! - [`opus_overload_el`]: `OpusOverloadNudgePanel` (`:2598`), high-load nudge
//!   with one-click "Switch to Sonnet".
//! - [`long_context_credits_el`]: `LongContextCreditsPanel` (`:2609`), 1M
//!   credits nudge with usage-credits link, Restart, and Switch model (`/model `).
//! - [`auth_failed_el`]: `AuthFailedPanel` (`:2627`), reactive auth-failure
//!   alert with `oauth_revoked` copy and `/usage#accounts` link.
//! - [`token_expiring_el`]: `TokenExpiringPanel` (`:2631`), proactive expiry
//!   warning (`access_token` vs `sign_in`) with `/usage#accounts` link.
//! - [`error_list_el`]: `session.errors` (`session-error`) and
//!   `session.processExited` (`session-ended-hint`, `ChatSurface.tsx:2821-2853`,
//!   CC 2.1.311 & CC 2.1.216).
//! - [`tab_claim_el`]: `TabClaimBanner` (`:2867`), read-only tab banner with
//!   Take over and Open as new session.
//! - [`session_recap_el`]: `SessionRecapBanner` (`:2903`), "Where were we?"
//!   recap strip above the composer.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use claudius_a11y::{A11yExt as _, Live, Message, Messages as _, Pressable as _, Role as A11yRole};
use claudius_agent::js::truthy;
use claudius_client::AgentTodo;
use claudius_client::ClientEnv;
use claudius_client::effect::{Action, Effect, FetchId, FetchOutcome, FetchRequest};
use claudius_client::event::JsObject;
use claudius_client::queue::FeedbackInput;
use claudius_client::state::{ChatState, RecapStatus, SessionRecap};
use claudius_composer::dispatch::WARNING_TOAST_MS;
use claudius_composer::dispatch::helpers::rename_toast_text;
use claudius_gpui_theme::motion::spinning;
use claudius_gpui_theme::{ThemeName, density, fonts, max_length};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Easing, ReducedMotion, TestTextExt as _, Transition, TransitionState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, Entity, EntityInputHandler,
    FocusHandle, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window, div, px, relative,
};
use serde_json::Value;

use crate::chat::AppEnv;
use crate::chat_banners::SM_BREAKPOINT_PX;
use crate::nav::FocusLevel;
use crate::notice_host::NoticeHost;
use crate::pane::{Pane, PaneId};
use crate::shell::Shell;
use crate::shortcuts;
use crate::ui::{Colors, icon, tooltip};

/// Placeholder shown by `RecapBanner` before the session has a title.
pub const RECAP_PLACEHOLDER: &str = "Untitled session";
/// Tailwind's default `transition` duration (150 ms) for `RecapBanner`'s
/// reveal controls (`RecapBanner.tsx:257, :275, :287`).
pub const RECAP_REVEAL_DURATION: Duration = Duration::from_millis(150);
/// Default Sonnet alias targeted by `OpusOverloadNudgePanel` (CC 2.1.284).
pub const OPUS_OVERLOAD_NUDGE_SONNET_TARGET: &str = "sonnet";
/// External billing settings URL linked by `LongContextCreditsPanel`.
pub const USAGE_CREDITS_URL: &str = "https://claude.ai/settings/usage";
/// In-app route linked by `AuthFailedPanel` and `TokenExpiringPanel`.
pub const ACCOUNTS_URL: &str = "/usage#accounts";
/// Fallback issue tracker URL shown by `FeedbackBanner` when forwarding fails.
pub const FEEDBACK_FALLBACK_URL: &str = "https://github.com/anthropics/claude-code/issues";
/// `TodosBanner` expanded-state localStorage key.
pub const TODOS_EXPANDED_KEY: &str = "claudius.todos-banner.expanded";
/// The survey comment's `maxLength` (FeedbackBanner.tsx:268).
const COMMENT_MAX_LEN: usize = 1000;
/// `FeedbackBanner` cooldown localStorage key.
pub const FEEDBACK_COOLDOWN_KEY: &str = "claudius.feedback.lastClosedAt";
/// 7-day cooldown between feedback nudges.
pub const FEEDBACK_COOLDOWN_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;
/// `FeedbackBanner` prompt auto-dismiss delay (ms).
pub const FEEDBACK_AUTO_DISMISS_MS: u64 = 30_000;
/// `FeedbackBanner` thanks linger delay (ms).
pub const FEEDBACK_THANKS_LINGER_MS: u64 = 3_000;
/// `TodosAutoClearedToast` auto-dismiss delay (ms).
pub const TODOS_AUTO_CLEARED_DISMISS_MS: u64 = 6_000;
/// `session-ended-hint` copy (ChatSurface.tsx:2848, CC 2.1.311).
pub const SESSION_ENDED_HINT: &str = "The session's process exited. Send a message to restart it \u{2014} the conversation so far is kept.";

// ── Pure view models ─────────────────────────────────────────────────────────

/// `LoadingBar` state: active when not replaying and either `!ready` or `pending`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadingBarState {
    pub active: bool,
}

pub fn loading_bar_state(ready: bool, pending: bool, replaying: bool) -> LoadingBarState {
    LoadingBarState {
        active: !replaying && (!ready || pending),
    }
}

/// `TodosAutoClearedToast` reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodosAutoClearedReason {
    Completed,
    Stale,
}

/// Parsed `session.todosAutoCleared` payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TodosAutoCleared {
    pub id: i64,
    pub reason: TodosAutoClearedReason,
    pub count: i64,
}

impl TodosAutoCleared {
    pub fn headline(self) -> String {
        match self.reason {
            TodosAutoClearedReason::Completed => {
                if self.count == 1 {
                    "Cleared 1 completed to-do".into()
                } else {
                    format!("Cleared {} completed to-dos", self.count)
                }
            }
            TodosAutoClearedReason::Stale => {
                if self.count == 1 {
                    "Cleared 1 stale to-do (24h idle)".into()
                } else {
                    format!("Cleared {} stale to-dos (24h idle)", self.count)
                }
            }
        }
    }
}

pub fn todos_auto_cleared(v: &Value) -> Option<TodosAutoCleared> {
    let obj = v.as_object()?;
    let id = obj
        .get("id")?
        .as_i64()
        .or_else(|| obj.get("id").and_then(Value::as_f64).map(|n| n as i64))?;
    let reason = match obj.get("reason").and_then(Value::as_str)? {
        "completed" => TodosAutoClearedReason::Completed,
        "stale" => TodosAutoClearedReason::Stale,
        _ => return None,
    };
    let count = obj
        .get("count")
        .and_then(|c| c.as_i64().or_else(|| c.as_f64().map(|n| n as i64)))
        .unwrap_or(0);
    Some(TodosAutoCleared { id, reason, count })
}

/// Summary header for `TodosBanner`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodosBannerSummary {
    pub total: usize,
    pub done: usize,
    pub active_text: Option<String>,
    pub stale: bool,
}

pub fn todos_summary(todos: &[AgentTodo], stale: &Value) -> Option<TodosBannerSummary> {
    if todos.is_empty() {
        return None;
    }
    let total = todos.len();
    let done = todos.iter().filter(|t| t.status == "completed").count();
    let active_text = todos.iter().find(|t| t.status == "in_progress").map(|t| {
        t.active_form
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&t.content)
            .to_owned()
    });
    Some(TodosBannerSummary {
        total,
        done,
        active_text,
        stale: truthy(stale),
    })
}

/// Parsed `AuthFailedPanel` view model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthFailedView {
    pub oauth_revoked: bool,
    pub message: &'static str,
}

pub fn auth_failed_view(nudge: Option<&JsObject>) -> Option<AuthFailedView> {
    let obj = nudge?;
    let oauth_revoked = obj.get("reason").and_then(Value::as_str) == Some("oauth_revoked");
    let message = if oauth_revoked {
        "Your claude.ai login was revoked (OAuth token revoked). Sign in again or switch profile, then click the account in the status line to move this chat to it."
    } else {
        "Failed to authenticate \u{2014} the active credential was rejected. Add a new one or switch profile, then click the account in the status line to move this chat to it."
    };
    Some(AuthFailedView {
        oauth_revoked,
        message,
    })
}

/// Parsed `TokenExpiringPanel` view model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenExpiringView {
    pub is_sign_in: bool,
    pub eta_label: String,
    pub end_date: String,
    pub message: String,
}

pub fn token_expiring_view(nudge: Option<&JsObject>, now_ms: f64) -> Option<TokenExpiringView> {
    let obj = nudge?;
    let expires_at = obj
        .get("expiresAt")
        .and_then(Value::as_f64)
        .unwrap_or(now_ms);
    let hours_left = ((expires_at - now_ms) / 3_600_000.0).round().max(1.0) as i64;
    let eta_label = if hours_left <= 1 {
        "within the hour".to_owned()
    } else if hours_left >= 48 {
        let days = ((hours_left as f64) / 24.0).round() as i64;
        format!("in about {days} days")
    } else {
        format!("in about {hours_left}h")
    };
    let is_sign_in = obj.get("kind").and_then(Value::as_str) == Some("sign_in");
    let end_date = format_short_date(expires_at);
    let message = if is_sign_in {
        format!(
            "Your claude.ai sign-in ends {eta_label} (around {end_date}) \u{2014} sign in again before then so a background session doesn\u{2019}t get interrupted."
        )
    } else {
        format!(
            "Your login expires {eta_label} \u{2014} re-authenticate now so a background session doesn\u{2019}t get interrupted."
        )
    };
    Some(TokenExpiringView {
        is_sign_in,
        eta_label,
        end_date,
        message,
    })
}

fn format_short_date(epoch_ms: f64) -> String {
    if !epoch_ms.is_finite() {
        return String::new();
    }
    DateTime::from_timestamp_millis(epoch_ms as i64)
        .map(|dt| claudius_locale::format(&dt.with_timezone(&Local), claudius_locale::Style::Day))
        .unwrap_or_default()
}

/// Parsed chat error list (`session.errors` + `session.processExited`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionErrorList {
    pub errors: Vec<String>,
    pub process_exited: bool,
}

pub fn session_error_list(errors: &[Value], process_exited: bool) -> Option<SessionErrorList> {
    if errors.is_empty() {
        return None;
    }
    let texts = errors
        .iter()
        .map(|e| match e {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .collect();
    Some(SessionErrorList {
        errors: texts,
        process_exited,
    })
}

/// Parsed `SessionRecapBanner` view model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionRecapView {
    Loading,
    Ready(String),
    Error(Option<String>),
}

impl SessionRecapView {
    pub fn announcement(&self) -> String {
        match self {
            SessionRecapView::Loading => "Generating recap\u{2026}".into(),
            SessionRecapView::Ready(text) => format!("recap: {text}"),
            SessionRecapView::Error(Some(r)) => format!("Couldn't generate a recap. ({r})"),
            SessionRecapView::Error(None) => "Couldn't generate a recap.".into(),
        }
    }
}

pub fn session_recap_view(recap: &SessionRecap) -> Option<SessionRecapView> {
    match recap.status {
        RecapStatus::Idle => None,
        RecapStatus::Loading => Some(SessionRecapView::Loading),
        RecapStatus::Error => {
            let reason = recap
                .error_reason
                .as_ref()
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(SessionRecapView::Error(reason))
        }
        RecapStatus::Ready => {
            let text = recap
                .text
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            Some(SessionRecapView::Ready(text))
        }
    }
}

// ── Actions & test sink ──────────────────────────────────────────────────────

/// Every chat action triggered by the surface banners.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceBannerAct {
    RenameTitle(String),
    DismissTodosAutoCleared,
    ClearTodos,
    UpdateTodoItem {
        item_id: String,
        action: String,
    },
    SubmitFeedback {
        rating: Option<String>,
        comment: String,
        attach_transcript: bool,
    },
    DismissFeedback,
    SwitchToSonnet,
    DismissOpusOverload,
    DismissLongContextCredits,
    DismissAuthFailed,
    DismissTokenExpiring,
    TakeOver,
    CreateNewSession,
    DismissRecap,
}

impl SurfaceBannerAct {
    /// A banner's close, which a restored tab does without waking.
    fn is_dismiss(&self) -> bool {
        matches!(
            self,
            SurfaceBannerAct::DismissTodosAutoCleared
                | SurfaceBannerAct::DismissFeedback
                | SurfaceBannerAct::DismissOpusOverload
                | SurfaceBannerAct::DismissLongContextCredits
                | SurfaceBannerAct::DismissAuthFailed
                | SurfaceBannerAct::DismissTokenExpiring
                | SurfaceBannerAct::DismissRecap
        )
    }

    /// Applies the action to `ChatState`, matching `ChatSurface.tsx`.
    pub fn apply(&self, s: &mut ChatState, env: &mut dyn ClientEnv) -> Vec<Effect> {
        match self {
            SurfaceBannerAct::RenameTitle(title) => s.rename_title(title, env),
            SurfaceBannerAct::DismissTodosAutoCleared => {
                s.dismiss_todos_auto_cleared();
                Vec::new()
            }
            SurfaceBannerAct::ClearTodos => s.clear_todos(env),
            SurfaceBannerAct::UpdateTodoItem { item_id, action } => {
                s.update_todo_item(item_id, action, env)
            }
            SurfaceBannerAct::SubmitFeedback {
                rating,
                comment,
                attach_transcript,
            } => s.submit_feedback(
                &FeedbackInput {
                    rating: rating.clone(),
                    comment: comment.clone(),
                    attach_transcript: Some(*attach_transcript),
                },
                env,
            ),
            SurfaceBannerAct::DismissFeedback => {
                s.dismiss_feedback();
                Vec::new()
            }
            SurfaceBannerAct::SwitchToSonnet => {
                s.dismiss_opus_overload_nudge();
                s.set_model(Some(OPUS_OVERLOAD_NUDGE_SONNET_TARGET), None, env)
            }
            SurfaceBannerAct::DismissOpusOverload => {
                s.dismiss_opus_overload_nudge();
                Vec::new()
            }
            SurfaceBannerAct::DismissLongContextCredits => {
                s.dismiss_long_context_credits_nudge();
                Vec::new()
            }
            SurfaceBannerAct::DismissAuthFailed => {
                s.dismiss_auth_failed_nudge();
                Vec::new()
            }
            SurfaceBannerAct::DismissTokenExpiring => {
                s.dismiss_token_expiring_nudge();
                Vec::new()
            }
            SurfaceBannerAct::TakeOver => s.take_over(env),
            SurfaceBannerAct::CreateNewSession => s.create_new_session(env),
            SurfaceBannerAct::DismissRecap => {
                s.dismiss_recap();
                Vec::new()
            }
        }
    }
}

/// Test sink for banner actions over a fixture shell (mirrors `NoticeSink`).
pub type SurfaceBannerSink = Arc<dyn Fn(&str, &SurfaceBannerAct) + Send + Sync>;

// ── Shell-owned UI state ─────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedbackPhase {
    #[default]
    Prompt,
    Submitting,
    Ok,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackRating {
    Up,
    Down,
}

impl FeedbackRating {
    fn as_str(self) -> &'static str {
        match self {
            FeedbackRating::Up => "up",
            FeedbackRating::Down => "down",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedbackResult {
    pub ok: bool,
    pub stored: bool,
    pub forwarded: bool,
    pub reason: Option<String>,
}

/// One pane's `FeedbackBanner`.
#[derive(Default)]
struct Feedback {
    active: Option<JsObject>,
    closed: Option<JsObject>,
    phase: FeedbackPhase,
    rating: Option<FeedbackRating>,
    input: Option<Entity<InputState>>,
    /// Its text.
    comment: String,
    _sub: Option<Subscription>,
    attach_transcript: bool,
    result: Option<FeedbackResult>,
    timer: Option<Task<()>>,
    /// The thumbs-down `<button>`'s focus handle, which the thanks and fail
    /// rows' Dismiss take over (T07b2d6b): React reconciles the result row's
    /// children against the prompt row's by position, and both have a
    /// `<button>` 4th (FeedbackBanner.tsx:146-160, :204-211, :233). So a
    /// Send or comment that goes under the focus leaves Chromium's starting
    /// point after the result's Dismiss (`rust/scripts/removed-focus.test.mjs`).
    down: Option<FocusHandle>,
}

/// What a pane's `FeedbackBanner` shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FeedbackFacts {
    phase: FeedbackPhase,
    rating: Option<FeedbackRating>,
    attach_transcript: bool,
    result: Option<FeedbackResult>,
    has_comment: bool,
    input: Option<Entity<InputState>>,
    down: Option<FocusHandle>,
}

/// `at`'s survey, while it is up.
pub(crate) fn feedback_facts(this: &Shell, at: PaneId) -> Option<FeedbackFacts> {
    let f = this.surface_banners.feedback.get(&at)?;
    f.active.as_ref()?;
    Some(FeedbackFacts {
        phase: f.phase,
        rating: f.rating,
        attach_transcript: f.attach_transcript,
        result: f.result.clone(),
        has_comment: !f.comment.trim().is_empty(),
        input: f.input.clone(),
        down: f.down.clone(),
    })
}

/// One pane's `RecapBanner`: the title's inline rename, and the hover.
#[derive(Default)]
struct Recap {
    editing: bool,
    /// What the title field was filled with, and what it held last.
    filled: String,
    draft: String,
    /// The tab whose title the open editor holds.
    tab: Option<String>,
    /// A rename waiting for its reply (`await onRename(value)`): the editor
    /// stays open, and whether Enter sent it (the composer takes the focus).
    saving: Option<bool>,
    input: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
    save_err: Option<String>,
    seen_nonce: u64,
    pending_focus_composer: bool,
    focus: Option<RecapFocus>,
    reveal: RecapReveal,
}

impl Recap {
    fn close(&mut self, focus_composer: bool) {
        self.editing = false;
        self.saving = None;
        self.save_err = None;
        self.pending_focus_composer = focus_composer;
    }
}

/// What a pane's session header shows that the shell knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RecapFacts {
    /// The header is drawn at all.
    shown: bool,
    editing: bool,
    save_err: Option<String>,
    input: Option<Entity<InputState>>,
    focus: Option<RecapFocus>,
    reveal: RecapReveal,
    /// `useGoalBannerHidden`.
    goal_hidden: bool,
}

impl RecapFacts {
    pub(crate) fn editing(&self) -> bool {
        self.editing
    }
}

/// `at`'s session header.
pub(crate) fn recap_facts(this: &Shell, at: PaneId, cx: &App) -> RecapFacts {
    let goal_hidden = this
        .goal_view_in(at, cx)
        .map(|g| g.read(cx).hidden())
        .unwrap_or_else(|| this.goal_prompt_hidden());
    let facts = RecapFacts {
        shown: this.session_header_shown(at),
        goal_hidden,
        ..RecapFacts::default()
    };
    let Some(r) = this.surface_banners.recap.get(&at) else {
        return facts;
    };
    RecapFacts {
        editing: r.editing,
        save_err: r.save_err.clone(),
        input: r.input.clone(),
        focus: r.focus.clone(),
        reveal: r.reveal.clone(),
        ..facts
    }
}

/// Shell-owned interactive state for the U26 chat surface banners.
#[derive(Default)]
pub struct SurfaceBanners {
    width: Pixels,
    sink: Option<SurfaceBannerSink>,
    now_ms: Option<f64>,
    /// Each pane's `RecapBanner`.
    recap: HashMap<PaneId, Recap>,
    // TodosAutoClearedToast auto-dismiss timer (per pane, for payload.id)
    todos_cleared_timer: HashMap<PaneId, (i64, Task<()>)>,
    /// Each pane's `FeedbackBanner`.
    feedback: HashMap<PaneId, Feedback>,
    // TokenExpiringPanel mount timestamp snapshot
    token_expiring_mounted_at: HashMap<PaneId, f64>,
}

/// `RecapBanner`'s row is a `group` (RecapBanner.tsx:171): the pencil, the
/// chord chip and "show goal" fade in over 150 ms while it is hovered.
const RECAP_ROW_GROUP: &str = "recap-banner-row";

/// Tailwind's default `transition`: 150 ms `cubic-bezier(0.4, 0, 0.2, 1)`,
/// instant under reduced motion (`globals.css:337-354`).
fn recap_reveal_transition() -> Transition {
    Transition::new(RECAP_REVEAL_DURATION)
        .easing(Easing::CubicBezier {
            x1: 0.4,
            y1: 0.0,
            x2: 0.2,
            y2: 1.0,
        })
        .reduced_motion(ReducedMotion::Finish)
}

/// Last sampled `RecapBanner` reveal opacities and icon hover colours (U21p2a).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecapRevealSnapshot {
    pub row_hovered: bool,
    pub pencil_hovered: bool,
    pub goal_hovered: bool,
    pub pencil_opacity: f32,
    pub chip_opacity: f32,
    pub goal_opacity: f32,
    pub pencil_color: Hsla,
    pub goal_color: Hsla,
}

/// Hover and 150 ms opacity transition state for `RecapBanner`'s reveal
/// controls (`RecapBanner.tsx:257, :275, :287`, U21p2a).
#[derive(Clone, Default)]
struct RecapReveal {
    row_hovered: bool,
    pencil_hovered: bool,
    goal_hovered: bool,
    pencil: TransitionState<f32>,
    chip: TransitionState<f32>,
    goal: TransitionState<f32>,
    last: Rc<Cell<Option<RecapRevealSnapshot>>>,
}

/// The transitions are their row's own, drawn or not: two differ by what is
/// hovered.
impl PartialEq for RecapReveal {
    fn eq(&self, o: &Self) -> bool {
        let hovered = |r: &Self| (r.row_hovered, r.pencil_hovered, r.goal_hovered);
        hovered(self) == hovered(o)
    }
}

impl std::fmt::Debug for RecapReveal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecapReveal")
            .field("row_hovered", &self.row_hovered)
            .field("pencil_hovered", &self.pencil_hovered)
            .field("goal_hovered", &self.goal_hovered)
            .finish()
    }
}

/// The focus handles of `RecapBanner`'s three controls (the title, the
/// pencil, "show goal"), so the row knows when the keyboard is in it: the
/// chip's `group-focus-within:opacity-100` (RecapBanner.tsx:275). They are
/// the controls' own handles (`track_focus`), not one on the row: a row
/// that tracked a handle would take the focus on a press of its padding
/// (GPUI focuses a tracked element on mouse down), where the page's row,
/// a plain div, takes none.
#[derive(Clone, Debug, PartialEq)]
struct RecapFocus {
    title: FocusHandle,
    pencil: FocusHandle,
    goal: FocusHandle,
}

impl RecapFocus {
    fn new(cx: &mut App) -> Self {
        // Tab stops, as `pressable` makes the handles it creates.
        let stop = |cx: &mut App| cx.focus_handle().tab_stop(true);
        Self {
            title: stop(cx),
            pencil: stop(cx),
            goal: stop(cx),
        }
    }

    /// `:focus-within` on the row: one of its controls has the focus.
    fn within(&self, window: &Window) -> bool {
        [&self.title, &self.pencil, &self.goal]
            .iter()
            .any(|h| h.is_focused(window))
    }
}

/// A `title=` tooltip: the shell's [`tooltip`], in a view whose test
/// selector is `tooltip: {text}` and whose text a test reads as drawn
/// (`test_text`), as the composer's and claudius-schedule's `tip`.
pub(crate) fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| {
        let tip = tooltip(text.clone())(window, cx);
        let text = text.clone();
        cx.new(|_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: String,
    tip: AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div()
            .debug_selector(move || sel)
            .test_text(self.text.clone())
            .child(self.tip.clone())
    }
}

fn current_epoch_ms(override_ms: Option<f64>) -> f64 {
    override_ms.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    })
}

fn in_feedback_cooldown(this: &Shell) -> bool {
    let Some(raw) = this.store.get(FEEDBACK_COOLDOWN_KEY) else {
        return false;
    };
    let Ok(last) = raw.parse::<f64>() else {
        return false;
    };
    let now = current_epoch_ms(this.surface_banners.now_ms);
    last.is_finite() && (now - last) < FEEDBACK_COOLDOWN_MS
}

/// The title field's `maxLength`, in UTF-16 units.
const RECAP_MAX_UNITS: usize = 120;

/// `maxLength` on an edit from `before` to `after`, which left the caret at
/// `caret`: the text with the inserted part cut so that the whole has at most
/// `max` UTF-16 units, and the caret behind it. `None` when the edit fits, or
/// only removes text.
fn cut_to_fit(before: &str, after: &str, caret: usize, max: usize) -> Option<(String, usize)> {
    let units = |s: &str| s.encode_utf16().count();
    if units(after) <= max {
        return None;
    }
    // What is behind the caret was there before; an undo may leave the
    // caret elsewhere.
    let tail = after
        .get(caret..)
        .filter(|t| before.ends_with(t))
        .map_or(0, str::len);
    let head: usize = before[..before.len() - tail]
        .chars()
        .zip(after[..after.len() - tail].chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let inserted = &after[head..after.len() - tail];
    let (start, end) = (&after[..head], &after[after.len() - tail..]);
    let mut left = max.saturating_sub(units(start) + units(end));
    let mut fits = inserted.len();
    for (i, c) in inserted.char_indices() {
        match left.checked_sub(c.len_utf16()) {
            Some(rest) => left = rest,
            None => {
                fits = i;
                break;
            }
        }
    }
    (fits < inserted.len()).then(|| {
        let caret = head + fits;
        (format!("{start}{}{end}", &inserted[..fits]), caret)
    })
}

fn mark_feedback_cooldown(this: &mut Shell) {
    let now = current_epoch_ms(this.surface_banners.now_ms) as i64;
    this.store.set(FEEDBACK_COOLDOWN_KEY, &now.to_string());
}

pub(crate) fn todos_expanded(this: &Shell) -> bool {
    match this.store.get(TODOS_EXPANDED_KEY) {
        None => true,
        Some(v) => v == "1",
    }
}

/// Before each render: sync timers, `titleEditNonce`, feedback survey adoption,
/// and `TokenExpiringPanel` mount timestamp.
pub(crate) fn sync_surface_banners(this: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    this.surface_banners.width = window.viewport_size().width;
    for at in [PaneId::Main, PaneId::Split] {
        sync_recap(this, at, window, cx);
        sync_feedback(this, at, window, cx);
    }
}

/// `at`'s `RecapBanner`, in its `window`: the composer's focus after a
/// rename, `titleEditNonce`, and an editor whose chat is gone.
pub(crate) fn sync_recap(
    this: &mut Shell,
    at: PaneId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let pane = this.pane(at, cx).filter(|p| p.tab.is_some());
    if pane.is_none() && at != PaneId::Main {
        this.surface_banners.recap.remove(&at);
        return;
    }
    let nonce = match at {
        PaneId::Main => this.title_edit_nonce(),
        PaneId::Split => this.split_title_edit_nonce(),
        PaneId::Window(_) => 0,
    };
    let shown = this.session_header_shown(at);
    let (tab, composer) = pane.map_or((None, None), |p| (p.tab, p.composer));
    let recap = this.surface_banners.recap.entry(at).or_insert_with(|| {
        // `useState(openEditNonce)`: one from before the header came opens
        // nothing.
        Recap {
            seen_nonce: nonce,
            ..Recap::default()
        }
    });
    recap.focus.get_or_insert_with(|| RecapFocus::new(cx));
    // Focus the composer after a committed Enter rename (deferred one frame).
    if std::mem::take(&mut recap.pending_focus_composer)
        && let Some(c) = composer
    {
        let handle = c.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }
    // `session.focusTitle` nonce bump -> open RecapBanner inline editor.
    let asked = nonce != recap.seen_nonce;
    recap.seen_nonce = nonce;
    // `RecapBanner` is its chat's: another tab or page closes the editor.
    if recap.editing && (recap.tab != tab || !shown) {
        recap.close(false);
        cx.notify();
    }
    if asked && shown && tab.is_some() {
        this.start_recap_edit_in(at, window, cx);
    }
}

/// `at`'s `FeedbackBanner`, in its `window`: adopts a new survey, and makes
/// the comment field.
pub(crate) fn sync_feedback(
    this: &mut Shell,
    at: PaneId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let pane = this.pane(at, cx).filter(|p| p.tab.is_some());
    if pane.is_none() && at != PaneId::Main {
        this.surface_banners.feedback.remove(&at);
        return;
    }
    let survey = pane
        .and_then(|p| p.read(|s| s.feedback_survey.clone()))
        .flatten();
    let cooldown = in_feedback_cooldown(this);
    let f = this.surface_banners.feedback.entry(at).or_default();
    let prompts =
        |f: &Feedback| matches!(f.phase, FeedbackPhase::Prompt | FeedbackPhase::Submitting);
    let adopt = survey.is_some() && f.active != survey && f.closed != survey && !cooldown;
    if adopt {
        f.active = survey;
        f.phase = FeedbackPhase::Prompt;
        f.rating = None;
        f.attach_transcript = false;
        f.result = None;
        f.down.get_or_insert_with(|| cx.focus_handle());
        f.comment.clear();
        if let Some(input) = f.input.clone() {
            input.update(cx, |i, cx| i.set_value(String::new(), window, cx));
        }
        arm_feedback_timer(this, at, FEEDBACK_AUTO_DISMISS_MS, cx);
    } else if survey.is_none() && f.active.is_some() && prompts(f) {
        f.active = None;
        f.timer = None;
    }

    // The comment field, while the survey can be answered.
    let f = this.surface_banners.feedback.entry(at).or_default();
    if f.active.is_some() && prompts(f) && f.input.is_none() {
        // `placeholder:text-[var(--muted)]` (FeedbackBanner.tsx:269, U43a2).
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional: tell us more\u{2026}")
                .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Shell, input, ev: &InputEvent, window, cx| match ev {
                // `maxLength={1000}` (FeedbackBanner.tsx:268).
                InputEvent::Change => {
                    let Some(f) = this.surface_banners.feedback.get_mut(&at) else {
                        return;
                    };
                    let old = std::mem::take(&mut f.comment);
                    f.comment = max_length::keep(input, &old, COMMENT_MAX_LEN, window, cx);
                    this.notices_changed(at, cx);
                }
                InputEvent::PressEnter { shift: false, .. } => {
                    this.submit_feedback_in(at, cx);
                }
                // The field's border.
                InputEvent::Focus | InputEvent::Blur => {
                    cx.notify();
                    window.refresh();
                }
                _ => {}
            },
        );
        f.comment.clear();
        f.input = Some(input);
        f._sub = Some(sub);
    }
}

/// The timers of `at`'s own banners (GF43): `TodosAutoClearedToast`'s, and
/// when its `TokenExpiringPanel` came up.
pub(crate) fn sync_pane_banners(this: &mut Shell, at: PaneId, cx: &mut Context<Shell>) {
    let (cleared, has_token_expiring) = this
        .pane(at, cx)
        .and_then(|p| {
            p.read(|s| {
                (
                    todos_auto_cleared(&s.todos_auto_cleared),
                    s.token_expiring_nudge.is_some(),
                )
            })
        })
        .unwrap_or((None, false));

    // The 6s auto-dismiss timer, re-armed per payload.id.
    let banners = &mut this.surface_banners;
    match cleared.map(|p| p.id) {
        Some(id) => {
            if banners.todos_cleared_timer.get(&at).map(|(id, _)| *id) != Some(id) {
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(TODOS_AUTO_CLEARED_DISMISS_MS))
                        .await;
                    this.update(cx, |this, cx| {
                        let shown = this
                            .pane(at, cx)
                            .and_then(|p| p.read(|s| todos_auto_cleared(&s.todos_auto_cleared)))
                            .flatten();
                        if shown.is_some_and(|p| p.id == id) {
                            this.surface_banners.todos_cleared_timer.remove(&at);
                            let act = SurfaceBannerAct::DismissTodosAutoCleared;
                            this.surface_banner_act_in(at, act, cx);
                        }
                    })
                    .ok();
                });
                banners.todos_cleared_timer.insert(at, (id, task));
            }
        }
        None => {
            banners.todos_cleared_timer.remove(&at);
        }
    }

    if has_token_expiring {
        let now = banners.now_ms;
        let mounted = &mut banners.token_expiring_mounted_at;
        mounted.entry(at).or_insert_with(|| current_epoch_ms(now));
    } else {
        banners.token_expiring_mounted_at.remove(&at);
    }
}

fn arm_feedback_timer(this: &mut Shell, at: PaneId, ms: u64, cx: &mut Context<Shell>) {
    let task = cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
        this.update(cx, |this, cx| this.close_feedback_in(at, cx))
            .ok();
    });
    this.surface_banners.feedback.entry(at).or_default().timer = Some(task);
}

/// Handles `ActionResolved` effects from the live chat for `RenameTitle` and
/// `SubmitFeedback`.
pub(crate) fn on_action_resolved(
    this: &mut Shell,
    at: PaneId,
    effect: &Effect,
    cx: &mut Context<Shell>,
) {
    let Effect::ActionResolved {
        action,
        outcome: value,
    } = effect
    else {
        return;
    };
    match action {
        Action::RenameTitle => this.resolve_recap_rename_in(at, value, cx),
        Action::SubmitFeedback => {
            let res = FeedbackResult {
                ok: value.get("ok").and_then(Value::as_bool).unwrap_or(false),
                stored: value
                    .get("stored")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                forwarded: value
                    .get("forwarded")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reason: value
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            };
            this.resolve_feedback_in(at, res, cx);
        }
        _ => {}
    }
}

impl SurfaceBanners {
    /// `FeedbackBanner` unmounted: its state goes, with no cooldown.
    pub(crate) fn drop_feedback(&mut self) {
        self.feedback.remove(&PaneId::Main);
        self.feedback.remove(&PaneId::Split);
    }

    pub(crate) fn token_expiring_at(&self, at: PaneId) -> Option<f64> {
        self.token_expiring_mounted_at.get(&at).copied()
    }

    /// The window `at` was in is gone.
    pub(crate) fn drop_pane(&mut self, at: PaneId) {
        self.todos_cleared_timer.remove(&at);
        self.token_expiring_mounted_at.remove(&at);
        self.feedback.remove(&at);
        self.recap.remove(&at);
    }
}

// ── Shell methods ────────────────────────────────────────────────────────────

impl Shell {
    /// Installs a test sink for surface banner actions (mirrors `set_notice_sink`).
    pub fn set_surface_banner_sink(&mut self, sink: SurfaceBannerSink) {
        self.surface_banners.sink = Some(sink);
    }

    /// Overrides the clock used by `TokenExpiringPanel` and `FeedbackBanner`
    /// cooldown (tests).
    pub fn set_surface_banner_clock(&mut self, now_ms: f64) {
        self.surface_banners.now_ms = Some(now_ms);
    }

    /// Delivers a `FeedbackResult` directly (tests without a live backend).
    pub fn resolve_feedback_result(&mut self, res: FeedbackResult, cx: &mut Context<Self>) {
        self.resolve_feedback_in(PaneId::Main, res, cx);
    }

    /// The reply to `at`'s survey.
    pub fn resolve_feedback_in(&mut self, at: PaneId, res: FeedbackResult, cx: &mut Context<Self>) {
        // Closed meanwhile, with its pane or by the chat.
        let Some(f) = self.surface_banners.feedback.get_mut(&at) else {
            return;
        };
        let ok = res.ok && res.forwarded;
        f.result = Some(res);
        f.timer = None;
        f.phase = if ok {
            FeedbackPhase::Ok
        } else {
            FeedbackPhase::Fail
        };
        if ok {
            arm_feedback_timer(self, at, FEEDBACK_THANKS_LINGER_MS, cx);
        }
        self.notices_changed(at, cx);
    }

    /// `renameTitle`'s reply (`onRecapRename`, then `commitEdit`): a rename
    /// that worked closes the editor and shows its warning; one that failed
    /// keeps the editor open with the typed name and the error.
    pub fn resolve_recap_rename(&mut self, value: &Value, cx: &mut Context<Self>) {
        self.resolve_recap_rename_in(PaneId::Main, value, cx);
    }

    fn resolve_recap_rename_in(&mut self, at: PaneId, value: &Value, cx: &mut Context<Self>) {
        let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
        if ok && let Some(w) = value.get("warning").filter(|w| truthy(w)) {
            self.pane_toast(at, rename_toast_text(Some(w)), Some(WARNING_TOAST_MS), cx);
        }
        // A pane that closed meanwhile has none.
        if let Some(recap) = self.surface_banners.recap.get_mut(&at)
            && let Some(focus_composer) = recap.saving.take()
        {
            if ok {
                recap.close(focus_composer);
            } else {
                let err = value.get("error").and_then(Value::as_str);
                recap.save_err = Some(err.unwrap_or("Failed to rename").to_owned());
            }
        }
        self.notices_changed(at, cx);
    }

    /// Runs a surface banner action on the sink (tests) or bound live chat;
    /// whether there was one to take it.
    pub fn surface_banner_act(&mut self, act: SurfaceBannerAct, cx: &mut Context<Self>) -> bool {
        self.surface_banner_act_in(PaneId::Main, act, cx)
    }

    /// [`Self::surface_banner_act`] on `at`'s session.
    pub(crate) fn surface_banner_act_in(
        &mut self,
        at: PaneId,
        act: SurfaceBannerAct,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(at, cx);
        let tab = pane.as_ref().and_then(|p| p.tab.clone());
        if let Some(sink) = &self.surface_banners.sink {
            if let Some(tab) = &tab {
                sink(tab, &act);
            }
            cx.notify();
            return tab.is_some();
        }
        let mut taken = false;
        let chat = match at {
            PaneId::Main => tab.as_deref().and_then(|t| self.chat_for_session(t)),
            _ => pane.and_then(|p| p.chat),
        };
        if let (Some(tab), Some(chat)) = (tab, chat) {
            taken = true;
            match &act {
                SurfaceBannerAct::CreateNewSession => {
                    chat.start_fresh();
                }
                SurfaceBannerAct::RenameTitle(title) => {
                    let renamed = chat.rename(&tab, title);
                    cx.spawn(async move |this, cx| {
                        let Ok(outcome) = renamed.await else { return };
                        let action = Action::RenameTitle;
                        let done = Effect::ActionResolved { action, outcome };
                        let _ = this.update(cx, |this, cx| on_action_resolved(this, at, &done, cx));
                    })
                    .detach();
                }
                _ => {
                    let a = act.clone();
                    let run = move |s: &mut ChatState, env: &mut AppEnv| a.apply(s, env);
                    if act.is_dismiss() {
                        chat.on_shown(&tab, run);
                    } else {
                        chat.tell(&tab, run);
                    }
                }
            }
        }
        cx.notify();
        taken
    }

    /// Whether `at`'s chat has its session header: zen hides it, and so can
    /// the main window's screenshots (T07b3e, T07b2b1).
    pub(crate) fn session_header_shown(&self, at: PaneId) -> bool {
        match at {
            PaneId::Window(_) => self.state.focus() != FocusLevel::Zen,
            _ => self.state.effective_focus() != FocusLevel::Zen && !self.session_header_hidden,
        }
    }

    /// `session.sessionTitle` in `at`.
    fn title_in(&self, at: PaneId, cx: &App) -> String {
        self.pane(at, cx)
            .and_then(|p| p.read(|s| s.session_title.as_str().map(str::to_owned)))
            .flatten()
            .unwrap_or_default()
    }

    /// Opens the inline session title editor in `RecapBanner`.
    pub fn start_recap_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_recap_edit_in(PaneId::Main, window, cx);
    }

    /// [`Self::start_recap_edit`] in `at`, whose window is `window`.
    pub(crate) fn start_recap_edit_in(
        &mut self,
        at: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.pane(at, cx).map(|p| p.tab) else {
            return;
        };
        let current = self.title_in(at, cx);
        let recap = self.surface_banners.recap.entry(at).or_default();
        let input = match &recap.input {
            Some(e) => {
                e.update(cx, |e, cx| e.set_value(current, window, cx));
                e.clone()
            }
            None => {
                let e = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(RECAP_PLACEHOLDER)
                        .default_value(current)
                });
                let sub = cx.subscribe_in(
                    &e,
                    window,
                    move |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::PressEnter { shift: false, .. } => {
                            this.commit_recap_edit_in(at, true, cx);
                        }
                        InputEvent::Blur if this.recap_editing_in(at) => {
                            this.commit_recap_edit_in(at, false, cx);
                        }
                        InputEvent::Change => this.limit_recap_draft(at, window, cx),
                        InputEvent::Focus | InputEvent::Blur => {
                            cx.notify();
                            window.refresh();
                        }
                        _ => {}
                    },
                );
                recap._sub = Some(sub);
                recap.input = Some(e.clone());
                e
            }
        };
        // As the box shows it: a one-line field drops line breaks.
        let filled = input.read(cx).value().to_string();
        recap.close(false);
        recap.draft.clone_from(&filled);
        recap.filled = filled;
        recap.editing = true;
        recap.tab = tab;
        recap.reveal.pencil_hovered = false;
        recap.reveal.goal_hovered = false;
        // The old title selected, so typing replaces it (GF278).
        input.update(cx, |e, cx| {
            e.focus(window, cx);
            e.select_all(window, cx);
        });
        self.notices_changed(at, cx);
    }

    /// The title field's `maxLength={120}`: what is typed or pasted is cut
    /// to fit; a longer title that was already there isn't.
    fn limit_recap_draft(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recap) = self.surface_banners.recap.get_mut(&at) else {
            return;
        };
        let Some(input) = recap.input.clone() else {
            return;
        };
        let (value, caret, composing) = input.update(cx, |e, cx| {
            let composing = EntityInputHandler::marked_text_range(e, window, cx).is_some();
            (e.value().to_string(), e.cursor(), composing)
        });
        // An input method's text is cut once it is final.
        if composing {
            return;
        }
        let kept = match cut_to_fit(&recap.draft, &value, caret, RECAP_MAX_UNITS) {
            Some((cut, caret)) => {
                input.update(cx, |e, cx| {
                    e.set_value(cut.clone(), window, cx);
                    e.set_selected_range(caret..caret, cx);
                });
                cut
            }
            None => value,
        };
        recap.draft = kept;
    }

    /// Cancels the inline title editor (`Escape`).
    pub fn cancel_recap_edit(&mut self, cx: &mut Context<Self>) {
        self.cancel_recap_edit_in(PaneId::Main, cx);
    }

    pub(crate) fn cancel_recap_edit_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        self.close_recap_edit(at, false, cx);
    }

    fn close_recap_edit(&mut self, at: PaneId, focus_composer: bool, cx: &mut Context<Self>) {
        if let Some(recap) = self.surface_banners.recap.get_mut(&at) {
            recap.close(focus_composer);
        }
        self.notices_changed(at, cx);
    }

    /// Commits the inline title editor (`Enter` or blur).
    pub fn commit_recap_edit(&mut self, focus_composer: bool, cx: &mut Context<Self>) {
        self.commit_recap_edit_in(PaneId::Main, focus_composer, cx);
    }

    fn commit_recap_edit_in(&mut self, at: PaneId, focus_composer: bool, cx: &mut Context<Self>) {
        let tab = self.pane(at, cx).and_then(|p| p.tab);
        let current = self.title_in(at, cx);
        let Some(recap) = self.surface_banners.recap.get_mut(&at) else {
            return;
        };
        // The title already shows the name being saved: a blur meanwhile
        // must not read as "unchanged".
        if recap.saving.is_some() {
            return;
        }
        if recap.tab != tab {
            return self.close_recap_edit(at, false, cx);
        }
        let draft = recap
            .input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let trimmed = claudius_agent::js::trim(&draft).to_owned();
        // Left as it was: nothing to save, however long or oddly spaced.
        if draft == recap.filled || trimmed.is_empty() || trimmed == current {
            return self.close_recap_edit(at, focus_composer, cx);
        }
        recap.save_err = None;
        recap.saving = Some(focus_composer);
        if !self.surface_banner_act_in(at, SurfaceBannerAct::RenameTitle(trimmed), cx) {
            return self.close_recap_edit(at, false, cx);
        }
        self.notices_changed(at, cx);
    }

    /// What the title field holds.
    pub fn recap_draft(&self, cx: &App) -> String {
        let recap = self.surface_banners.recap.get(&PaneId::Main);
        let input = recap.and_then(|r| r.input.as_ref());
        input.map_or_else(String::new, |i| i.read(cx).value().to_string())
    }

    /// Whether `RecapBanner` is currently in inline edit mode.
    pub fn recap_editing(&self) -> bool {
        self.recap_editing_in(PaneId::Main)
    }

    pub fn recap_editing_in(&self, at: PaneId) -> bool {
        let recap = self.surface_banners.recap.get(&at);
        recap.is_some_and(|r| r.editing)
    }

    /// Whether the keyboard is on one of `RecapBanner`'s controls: the
    /// row's `:focus-within`, which shows the chord chip.
    pub fn recap_focus_within(&self, window: &Window) -> bool {
        let recap = self.surface_banners.recap.get(&PaneId::Main);
        recap
            .and_then(|r| r.focus.as_ref())
            .is_some_and(|f| f.within(window))
    }

    /// Last sampled `RecapBanner` reveal opacities and icon hover colours
    /// (U21p2a, tests).
    pub fn recap_reveal(&self) -> Option<RecapRevealSnapshot> {
        let recap = self.surface_banners.recap.get(&PaneId::Main)?;
        recap.reveal.last.get()
    }

    /// Sets the `RecapBanner` input draft (tests).
    pub fn set_recap_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let recap = self.surface_banners.recap.entry(PaneId::Main).or_default();
        if let Some(e) = &recap.input {
            let t = text.to_owned();
            recap.draft.clone_from(&t);
            e.update(cx, |e, cx| e.set_value(t, window, cx));
        }
    }

    /// The pointer came over one of the title row's parts, or left it.
    fn recap_hover(
        &mut self,
        at: PaneId,
        part: fn(&mut RecapReveal) -> &mut bool,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(recap) = self.surface_banners.recap.get_mut(&at)
            && std::mem::replace(part(&mut recap.reveal), hovered) != hovered
        {
            self.notices_changed(at, cx);
        }
    }

    /// `at`'s goal row, once it is made.
    pub fn goal_view_in(
        &self,
        at: PaneId,
        cx: &App,
    ) -> Option<Entity<claudius_panels::GoalBannerView>> {
        match at {
            PaneId::Main => self.goal_view(),
            PaneId::Split => self.split.goal_view(),
            PaneId::Window(id) => self.detached_view(id)?.read(cx).rail.goal(),
        }
    }

    /// `claudius.goalBannerHidden`.
    pub(crate) fn goal_prompt_hidden(&self) -> bool {
        self.store.get(claudius_panels::goal::GOAL_HIDDEN_KEY) == Some("1")
    }

    /// `useGoalBannerHidden`'s `setHidden` (useGoalBannerHidden.ts:44-53),
    /// the one write of `claudius.goalBannerHidden`: hiding stores `"1"`,
    /// showing removes the key. Every writer comes here: the banner's ×
    /// (its [`claudius_panels::RailEvent::Pref`]), the title row's "show
    /// goal" and Settings' checkbox (GoalBannerSection.tsx:36). Then the
    /// readers re-read, as the hook's same-tab event makes them: the
    /// mounted goal row (`goal_view`, made once per shell), the title row on
    /// this render, and the other panes' as they are brought in step.
    pub fn set_goal_banner_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let key = claudius_panels::goal::GOAL_HIDDEN_KEY;
        if hidden {
            self.store.set(key, "1");
        } else {
            self.store.remove(key);
        }
        if let Some(g) = self.goal_view() {
            g.update(cx, |g, cx| g.sync_hidden(hidden, cx));
        }
        cx.notify();
        let windows: Vec<_> = self.detached_chats.values().map(|e| e.window).collect();
        for window in windows {
            self.tell_pop_out(window, cx);
        }
    }

    /// Click on `RecapBanner`'s "show goal" button: un-hides the goal banner
    /// and opens its inline editor immediately (ChatSurface.tsx:2536-2545).
    pub fn show_goal_from_recap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_goal_in(PaneId::Main, window, cx);
    }

    fn show_goal_in(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(recap) = self.surface_banners.recap.get_mut(&at) {
            recap.reveal.goal_hovered = false;
            recap.reveal.goal = TransitionState::default();
        }
        self.set_goal_banner_hidden(false, cx);
        if let Some(g) = self.goal_view_in(at, cx) {
            g.update(cx, |g, cx| g.open_editor(window, cx));
        }
    }

    /// Toggles `TodosBanner` expanded/collapsed state in `localStorage`.
    pub fn toggle_todos_banner(&mut self, cx: &mut Context<Self>) {
        let next = !todos_expanded(self);
        self.store
            .set(TODOS_EXPANDED_KEY, if next { "1" } else { "0" });
        cx.notify();
    }

    fn toggle_todos_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        self.toggle_todos_banner(cx);
        self.notices_changed(at, cx);
    }

    /// `at`'s survey, while it can be answered.
    fn answers_feedback(&mut self, at: PaneId) -> Option<&mut Feedback> {
        let f = self.surface_banners.feedback.get_mut(&at)?;
        (f.phase == FeedbackPhase::Prompt).then_some(f)
    }

    /// Toggles the `FeedbackBanner` rating (`up` / `down`).
    fn toggle_feedback_rating(
        &mut self,
        at: PaneId,
        rating: FeedbackRating,
        cx: &mut Context<Self>,
    ) {
        if let Some(f) = self.answers_feedback(at) {
            f.rating = (f.rating != Some(rating)).then_some(rating);
            self.notices_changed(at, cx);
        }
    }

    /// Toggles `FeedbackBanner`'s "Transcript" attachment switch.
    fn toggle_feedback_transcript(&mut self, at: PaneId, cx: &mut Context<Self>) {
        if let Some(f) = self.answers_feedback(at) {
            f.attach_transcript = !f.attach_transcript;
            self.notices_changed(at, cx);
        }
    }

    /// Submits `FeedbackBanner` if a rating or non-empty comment is present.
    fn submit_feedback_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        let Some(f) = self.answers_feedback(at) else {
            return;
        };
        let comment = f.comment.trim().to_owned();
        let rating = f.rating.map(|r| r.as_str().to_owned());
        if rating.is_none() && comment.is_empty() {
            return;
        }
        let attach_transcript = f.attach_transcript;
        f.phase = FeedbackPhase::Submitting;
        f.timer = None;
        let act = SurfaceBannerAct::SubmitFeedback {
            rating,
            comment,
            attach_transcript,
        };
        self.surface_banner_act_in(at, act, cx);
        self.notices_changed(at, cx);
    }

    /// Closes `FeedbackBanner`, records the 7-day cooldown, and dismisses the
    /// survey in `ChatState`.
    fn close_feedback_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        mark_feedback_cooldown(self);
        if let Some(f) = self.surface_banners.feedback.get_mut(&at) {
            f.closed = f.active.take();
            f.timer = None;
        }
        self.surface_banner_act_in(at, SurfaceBannerAct::DismissFeedback, cx);
        self.notices_changed(at, cx);
    }

    /// `LongContextCreditsPanel` "Switch model": dismisses the nudge and
    /// prefills the composer with `"/model "`.
    pub fn switch_model_from_long_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_model_from_long_context_in(PaneId::Main, window, cx);
    }

    fn switch_model_from_long_context_in(
        &mut self,
        at: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.surface_banner_act_in(at, SurfaceBannerAct::DismissLongContextCredits, cx);
        if let Some(c) = self.pane(at, cx).and_then(|p| p.composer) {
            c.update(cx, |c, cx| c.inject("/model ", window, cx));
        }
        cx.notify();
    }

    /// `LongContextCreditsPanel` "Restart": restarts the chat under its id,
    /// then reloads its route (`window.location.reload()`, a new document:
    /// U21p6b4, U21p6b5). The TS only reloads, which leaves the running
    /// chat as it was (GF683).
    pub fn restart_from_long_context(&mut self, cx: &mut Context<Self>) {
        self.restart_from_long_context_in(PaneId::Main, cx);
    }

    /// The banner stays, with the reason in a toast, when the server doesn't
    /// restart the chat. One that isn't running (404) starts anew as it
    /// loads.
    fn restart_from_long_context_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        let asked = self.pane(at, cx).and_then(|p| {
            p.chat.as_ref()?;
            let id = p.session(cx)?;
            p.fetch(FetchRequest {
                id: FetchId(0),
                method: "POST",
                url: format!(
                    "/api/sessions/{}/restart",
                    crate::route::encode_uri_component(&id)
                ),
                headers: Vec::new(),
                body: None,
            })
            .map(|answer| (id, answer))
        });
        let Some((id, answer)) = asked else {
            self.reload_chat_in(at, cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            let outcome = answer
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed("no answer".into()));
            let _ = this.update(cx, |this, cx| {
                // Another chat is there by now.
                let Some(pane) = this
                    .pane(at, cx)
                    .filter(|p| p.session(cx).as_ref() == Some(&id))
                else {
                    return;
                };
                match restart_error(&outcome) {
                    None => this.reload_chat_in(at, cx),
                    Some(e) => pane.toast(
                        format!("Couldn't restart the chat: {e}"),
                        Some(WARNING_TOAST_MS),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// The split pane is part of the main window's page; a pop-out reloads
    /// itself.
    fn reload_chat_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        self.surface_banner_act_in(at, SurfaceBannerAct::DismissLongContextCredits, cx);
        if let PaneId::Window(id) = at {
            if let Some(view) = self.detached_view(id) {
                view.update(cx, |v, cx| v.reload(cx));
            }
            return;
        }
        self.document_load(cx);
        let path = self.state.route().path();
        self.open_url(&path, cx);
    }
}

/// Why the chat wasn't restarted, `None` when it was or wasn't running.
fn restart_error(outcome: &FetchOutcome) -> Option<String> {
    match outcome {
        FetchOutcome::Failed(e) => Some(e.clone()),
        FetchOutcome::Response { status: 404, .. } => None,
        FetchOutcome::Response { .. } if outcome.ok() => None,
        FetchOutcome::Response { status, .. } => {
            let error = outcome.read_json().ok().and_then(|b| {
                let error = b.get("error").and_then(Value::as_str);
                error.map(str::to_owned)
            });
            Some(error.unwrap_or_else(|| format!("HTTP {status}")))
        }
    }
}

// ── Helper styling ───────────────────────────────────────────────────────────

fn step_alpha(name: &str, pct: f32) -> Hsla {
    Hsla {
        a: pct,
        ..Colors::step(name)
    }
}

/// The stale badge's `title` (TodosBanner.tsx).
const TODOS_STALE_TITLE: &str = "The agent hasn't updated this list in a while \u{2014} these counts may be out of date. It will be cleared automatically if it stays untouched.";

fn chat_col(this: &Shell) -> Pixels {
    let (col, _) = density::chat_column(this.surface_banners.width, this.chat_size());
    col
}

// ── Rendered elements (in ChatSurface.tsx order) ─────────────────────────────

/// `LoadingBar` (`ChatSurface.tsx:2515`). Always reserves 3px height so the
/// layout doesn't jump as turns start/stop.
pub(crate) fn loading_bar_el(p: &Pane, h: &NoticeHost) -> AnyElement {
    let state = p
        .read(|s| loading_bar_state(s.ready, s.pending, s.replaying))
        .unwrap_or(LoadingBarState { active: false });
    let c = Colors::of(h.theme);
    let mut bar = div()
        .id("loading-bar")
        .debug_selector(|| "loading-bar".into())
        .role(A11yRole::ProgressIndicator)
        .relative()
        .flex_none()
        .h(px(3.))
        .w_full()
        .overflow_hidden()
        .when(state.active, |d| {
            d.bg(c.alpha(c.accent, 10.)).child(
                div()
                    .debug_selector(|| "loading-bar-indicator".into())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(relative(0.25))
                    .rounded_full()
                    .bg(c.accent),
            )
        });
    if state.active {
        bar = bar.aria_label("Claude is working");
    }
    bar.a11y_busy(state.active).into_any_element()
}

/// `session-header` (`ChatSurface.tsx:2527-2568`): `RecapBanner` + `GoalBanner`
/// sharing one border and background, over each pane's own session; hidden
/// in Zen mode (and while [`Shell::set_chat_chrome_hidden`] leaves it out).
pub(crate) fn session_header_el(
    p: &Pane,
    h: &NoticeHost,
    goal: Option<&Entity<claudius_panels::GoalBannerView>>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let facts = &h.facts.recap;
    if !facts.shown {
        return None;
    }
    let (title, has_goal) = p.read(|s| {
        let title = s
            .session_title
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        (title, s.goal.is_some())
    })?;
    // The goal row of the session shown here: a chat on its way to another
    // has none yet.
    let goal = goal.filter(|_| {
        let chat = p.chat.as_ref();
        chat.is_none_or(|c| c.shown_session().as_deref() == p.tab.as_deref())
    });
    let goal_hidden = facts.goal_hidden;
    let goal_row_below = has_goal || !goal_hidden;
    let show_goal = !has_goal && goal_hidden;

    let c = Colors::of(h.theme);
    let col = h.col();
    let rename_shortcut = shortcuts::active(cx)
        .resolve("session.focusTitle")
        .map(|b| shortcuts::format_binding(b, cfg!(target_os = "macos")));
    let shortcut_suffix = rename_shortcut
        .as_deref()
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();
    let has_title = title.is_some();
    let editing = facts.editing;
    let focus = facts.focus.as_ref();
    let focus_within = focus.is_some_and(|f| f.within(window));
    let pencil_focused = focus.is_some_and(|f| f.pencil.is_focused(window));
    let goal_focused = focus.is_some_and(|f| f.goal.is_focused(window));
    let reveal = &facts.reveal;
    let row_hovered = reveal.row_hovered;

    let mut inner = div()
        .id(RECAP_ROW_GROUP)
        .group(RECAP_ROW_GROUP)
        .on_hover(hover(h, |r| &mut r.row_hovered))
        .mx_auto()
        .w_full()
        .max_w(col)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        // `text-xs`: 12 px on a 16 px line.
        .text_size(px(12.))
        .line_height(px(16.))
        .when(goal_row_below, |d| d.pt(px(8.)).pb(px(2.)))
        .when(!goal_row_below, |d| d.py(px(8.)))
        .child(
            div()
                .id("recap-banner-icon")
                .debug_selector(|| "recap-banner-icon".into())
                .flex()
                .flex_none()
                .child(icon(IconName::ScrollText, 14., c.muted))
                .tooltip(tip(format!("Rename session{shortcut_suffix}"))),
        );

    if editing {
        if let Some(input) = &facts.input {
            let err_border = facts.save_err.is_some();
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            inner = inner.child(
                div()
                    .debug_selector(|| "recap-title-input".into())
                    .min_w_0()
                    .flex_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if err_border {
                        step_alpha("red-500", 0.6)
                    } else if focused {
                        c.accent
                    } else {
                        c.alpha(c.accent, 60.)
                    })
                    .bg(c.panel)
                    .child(Input::new(input).small().cleanable(false)),
            );
        }
        if let Some(err) = &facts.save_err {
            inner = inner.child(
                div()
                    .debug_selector(|| "recap-title-error".into())
                    .flex_none()
                    .text_size(px(10.))
                    .text_color(Colors::step("red-300"))
                    .child(err.clone()),
            );
        }
    } else {
        let display_title = title
            .clone()
            .unwrap_or_else(|| RECAP_PLACEHOLDER.to_owned());
        let title_tip = format!(
            "{}{shortcut_suffix}",
            if has_title {
                "Click to rename"
            } else {
                "Click to name this session"
            }
        );
        let rename_label = if has_title {
            "Rename session"
        } else {
            "Name this session"
        };
        let policy = recap_reveal_transition();
        // RecapBanner.tsx:256-261: on the hovered row, or at 70 % while there
        // is no title; `focus:` shows it.
        let pencil_target = if pencil_focused {
            1.0
        } else if !has_title {
            0.7
        } else if row_hovered {
            1.0
        } else {
            0.0
        };
        let pencil_opacity = reveal
            .pencil
            .sample(pencil_target, policy.clone(), window, cx)
            .value;
        // RecapBanner.tsx:275: on the hovered row or while the keyboard is in it.
        let chip_target = if row_hovered || focus_within {
            1.0
        } else {
            0.0
        };
        let chip_opacity = if rename_shortcut.is_some() {
            reveal
                .chip
                .sample(chip_target, policy.clone(), window, cx)
                .value
        } else {
            0.0
        };
        // RecapBanner.tsx:287: as the pencil with a title.
        let goal_target = if row_hovered || goal_focused {
            1.0
        } else {
            0.0
        };
        let goal_opacity = if show_goal {
            reveal.goal.sample(goal_target, policy, window, cx).value
        } else {
            0.0
        };
        // RecapBanner.tsx:257 (`hover:text-[var(--foreground)]`) and :287
        // (`hover:text-[var(--accent)]`).
        let pencil_color = if reveal.pencil_hovered {
            c.foreground
        } else {
            c.muted
        };
        let goal_color = if reveal.goal_hovered {
            c.accent
        } else {
            c.muted
        };
        reveal.last.set(Some(RecapRevealSnapshot {
            row_hovered,
            pencil_hovered: reveal.pencil_hovered,
            goal_hovered: reveal.goal_hovered,
            pencil_opacity,
            chip_opacity,
            goal_opacity,
            pencil_color,
            goal_color,
        }));
        inner = inner
            .child(
                div()
                    .id("recap-banner-button")
                    .when_some(focus.map(|f| &f.title), |d, h| d.track_focus(h))
                    .pressable(A11yRole::Button, display_title.clone(), c.accent)
                    .debug_selector(|| "recap-banner-button".into())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .cursor_text()
                    .text_color(if has_title {
                        c.alpha(c.foreground, 90.)
                    } else {
                        c.muted
                    })
                    .when(!has_title, |d| d.italic())
                    .tooltip(tip(title_tip))
                    .on_click(h.on(|s, at, window, cx| {
                        s.start_recap_edit_in(at, window, cx);
                    }))
                    .child(
                        div()
                            .debug_selector(|| "recap-banner-title".into())
                            .truncate()
                            .child(display_title),
                    )
                    .a11y(),
            )
            .child(
                div()
                    .id("recap-rename-button")
                    .when_some(focus.map(|f| &f.pencil), |d, h| d.track_focus(h))
                    .pressable(A11yRole::Button, rename_label, c.accent)
                    .debug_selector(|| "recap-rename-button".into())
                    .flex_none()
                    .rounded(px(4.))
                    .p(px(2.))
                    .text_color(pencil_color)
                    .opacity(pencil_opacity)
                    .hover({
                        let bg = c.panel;
                        let fg = c.foreground;
                        move |d| d.bg(bg).text_color(fg)
                    })
                    .on_hover(hover(h, |r| &mut r.pencil_hovered))
                    .tooltip(tip(format!("{rename_label}{shortcut_suffix}")))
                    .child(icon(IconName::Pencil, 12., pencil_color))
                    .on_click(h.on(|s, at, window, cx| {
                        s.start_recap_edit_in(at, window, cx);
                    }))
                    .a11y(),
            );
        if let Some(chord) = rename_shortcut {
            inner = inner.child(
                div()
                    .debug_selector(|| "recap-rename-shortcut".into())
                    .flex_none()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .px(px(4.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    // `leading-none`: the chip is as tall as the pencil (16).
                    .line_height(px(10.))
                    .text_color(c.muted)
                    .opacity(chip_opacity)
                    .test_text(chord.clone())
                    .child(chord),
            );
        }
        if show_goal {
            inner = inner.child(
                div()
                    .id("recap-show-goal")
                    .when_some(focus.map(|f| &f.goal), |d, h| d.track_focus(h))
                    .pressable(A11yRole::Button, "Set a session goal", c.accent)
                    .debug_selector(|| "recap-show-goal".into())
                    .flex_none()
                    .rounded(px(4.))
                    .p(px(2.))
                    .text_color(goal_color)
                    .opacity(goal_opacity)
                    .hover({
                        let bg = c.panel;
                        let accent = c.accent;
                        move |d| d.bg(bg).text_color(accent)
                    })
                    .on_hover(hover(h, |r| &mut r.goal_hovered))
                    .tooltip(tip("Set a session goal".into()))
                    .child(icon(IconName::Target, 12., goal_color))
                    .on_click(h.on(|s, at, window, cx| {
                        s.show_goal_in(at, window, cx);
                    }))
                    .a11y(),
            );
        }
    }

    let recap = div().debug_selector(|| "recap-banner".into()).child(inner);

    Some(
        div()
            .debug_selector(|| "session-header".into())
            .flex_none()
            .border_b_1()
            .border_color(c.border)
            .bg(c.alpha(c.panel_2, 40.))
            .child(recap)
            .children(goal.cloned())
            .into_any_element(),
    )
}

/// A part of `h`'s title row under the pointer.
fn hover(
    h: &NoticeHost,
    part: fn(&mut RecapReveal) -> &mut bool,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let (shell, at) = (h.shell.clone(), h.at);
    move |hovered, _, cx| {
        let _ = shell.update(cx, |s, cx| s.recap_hover(at, part, *hovered, cx));
    }
}

/// 3. `TodosAutoClearedToast` (`ChatSurface.tsx:2569`).
pub(crate) fn todos_auto_cleared_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let payload = p.read(|s| todos_auto_cleared(&s.todos_auto_cleared))??;
    let c = Colors::of(h.theme);
    let col = h.col();
    let headline = payload.headline();
    let (ic, tone_text, tone_border, tone_bg) = match payload.reason {
        TodosAutoClearedReason::Completed => (
            IconName::CircleCheck,
            Colors::step("emerald-300"),
            step_alpha("emerald-500", 0.3),
            step_alpha("emerald-500", 0.05),
        ),
        TodosAutoClearedReason::Stale => (
            IconName::Clock,
            Colors::step("amber-300"),
            step_alpha("amber-500", 0.3),
            step_alpha("amber-500", 0.05),
        ),
    };
    Some(
        div()
            .id("todos-auto-cleared-toast")
            .debug_selector(|| "todos-auto-cleared-toast".into())
            .a11y_message(Message::Status, Live::Polite, headline.clone())
            .flex_none()
            .border_b_1()
            .border_color(c.border)
            .bg(c.alpha(c.panel_2, 40.))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_l_2()
                    .border_color(tone_border)
                    .bg(tone_bg)
                    .px(px(16.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(tone_text)
                    .child(icon(ic, 14., tone_text))
                    .child(div().flex_1().min_w_0().truncate().child(headline))
                    .child(
                        div()
                            .id("todos-auto-cleared-dismiss")
                            .pressable(A11yRole::Button, "Dismiss notification", c.accent)
                            .debug_selector(|| "todos-auto-cleared-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover({
                                let bg = c.panel;
                                move |d| d.bg(bg)
                            })
                            .child(icon(IconName::X, 12., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissTodosAutoCleared,
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

/// 4. `TodosBanner` (`ChatSurface.tsx:2573`).
pub(crate) fn todos_banner_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let (todos, summary) = p.read(|s| {
        let sum = todos_summary(&s.latest_todos, &s.todos_stale)?;
        Some((s.latest_todos.clone(), sum))
    })??;
    let c = Colors::of(h.theme);
    let col = h.col();
    let expanded = h.facts.todos_expanded;
    let toggle_label = if expanded {
        "Collapse todos"
    } else {
        "Expand todos"
    };
    let progress = format!("{}/{}", summary.done, summary.total);

    let mut toggle_btn = div()
        .id("todos-banner-toggle")
        .pressable(A11yRole::Button, toggle_label, c.accent)
        .disclosure(expanded)
        .debug_selector(|| "todos-banner-toggle".into())
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .tooltip(tooltip(toggle_label.into()))
        .on_click(h.on(|this, at, _, cx| this.toggle_todos_in(at, cx)))
        .child(
            div()
                .debug_selector(|| "todos-banner-progress".into())
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.foreground)
                .child(progress),
        );

    if summary.stale {
        toggle_btn = toggle_btn.child(
            div()
                .id("todos-banner-stale")
                .debug_selector(|| "todos-banner-stale".into())
                .tooltip(tooltip(TODOS_STALE_TITLE.into()))
                .flex_none()
                .rounded(px(2.))
                .border_1()
                .border_color(step_alpha("amber-400", 0.4))
                .bg(step_alpha("amber-400", 0.1))
                .px(px(4.))
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(Colors::step("amber-300"))
                .child("STALE"),
        );
    }

    if let Some(active_text) = &summary.active_text {
        toggle_btn = toggle_btn.child(
            div()
                .debug_selector(|| "todos-banner-active".into())
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(4.))
                .text_color(c.muted)
                .child(spinning(
                    icon(IconName::LoaderCircle, 12., Colors::step("sky-300")),
                    "todos-banner-spin",
                ))
                .child(div().min_w_0().truncate().child(active_text.clone())),
        );
    } else {
        let rest = if summary.done == summary.total {
            "All done".to_owned()
        } else {
            format!("{} remaining", summary.total - summary.done)
        };
        toggle_btn = toggle_btn.child(div().text_color(c.muted).child(rest));
    }

    let header = div()
        .mx_auto()
        .w_full()
        .max_w(col)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(6.))
        .text_size(px(12.))
        .child(icon(IconName::ListChecks, 14., c.accent))
        .child(toggle_btn.a11y())
        .child(
            div()
                .id("todos-banner-chevron")
                .pressable(A11yRole::Button, toggle_label, c.accent)
                .debug_selector(|| "todos-banner-chevron".into())
                .flex_none()
                .rounded(px(4.))
                .p(px(2.))
                // TodosBanner.tsx:145; the glyph takes the button's colour.
                .text_color(c.muted)
                .hover(|d| d.bg(c.panel).text_color(c.foreground))
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(12.)),
                )
                .on_click(h.on(|this, at, _, cx| this.toggle_todos_in(at, cx)))
                .a11y(),
        )
        .child(
            div()
                .id("todos-banner-clear")
                .pressable(A11yRole::Button, "Clear todos for this session", c.accent)
                .debug_selector(|| "todos-banner-clear".into())
                .flex_none()
                .rounded(px(4.))
                .px(px(4.))
                .text_size(px(10.))
                .text_color(c.muted)
                .hover(|d| d.bg(c.panel).text_color(c.foreground))
                .tooltip(tooltip(
                    "Clear this list \u{2014} the agent will start fresh next time it tracks todos"
                        .into(),
                ))
                .child("Clear")
                .on_click(h.on(|this, at, _, cx| {
                    this.surface_banner_act_in(at, SurfaceBannerAct::ClearTodos, cx);
                }))
                .a11y(),
        );

    let mut root = div()
        .debug_selector(|| "todos-banner".into())
        .flex_none()
        .border_b_1()
        .border_color(c.border)
        .bg(c.alpha(c.panel_2, 40.))
        .when(summary.stale, |d| d.opacity(0.6))
        .child(header);

    if expanded {
        let mut list = div()
            .debug_selector(|| "todos-banner-list".into())
            .mx_auto()
            .w_full()
            .max_w(col)
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(16.))
            .pb(px(8.));

        for t in todos {
            let status_str = t.status.as_str();
            let (ic, ic_color) = match status_str {
                "in_progress" => (IconName::LoaderCircle, Colors::step("sky-300")),
                "completed" => (IconName::CircleCheck, Colors::step("emerald-300")),
                _ => (IconName::Circle, c.muted),
            };
            let completed = status_str == "completed";
            // It takes the button's colour.
            let glyph = Icon::new(ic).size(px(12.));
            let glyph = if status_str == "in_progress" {
                spinning(glyph, format!("todos-banner-spin-{}", t.id)).into_any_element()
            } else {
                glyph.into_any_element()
            };
            let text = if status_str == "in_progress" {
                t.active_form
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&t.content)
                    .to_owned()
            } else {
                t.content.clone()
            };
            let toggle_id = format!("todos-banner-toggle-{}", t.id);
            let delete_id = format!("todos-banner-delete-{}", t.id);
            let row_sel = format!("todos-banner-item-{status_str}");
            let item_id_toggle = t.id.clone();
            let item_id_delete = t.id.clone();
            let next_action = if completed { "reopen" } else { "complete" };
            let toggle_item_label = if completed {
                "Reopen item"
            } else {
                "Mark item done"
            };
            let toggle_item_tip = if completed {
                "Reopen \u{2014} mark not done"
            } else {
                "Mark done"
            };

            list = list.child(
                div()
                    .debug_selector(move || row_sel.clone())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .child(
                        div()
                            .id(gpui_kit::SharedString::from(toggle_id.clone()))
                            .pressable(A11yRole::Button, toggle_item_label, c.accent)
                            .debug_selector(move || toggle_id.clone())
                            .flex_none()
                            .rounded(px(2.))
                            .text_color(ic_color)
                            .when(
                                status_str != "completed" && status_str != "in_progress",
                                |d| d.hover(|d| d.text_color(c.foreground)),
                            )
                            .tooltip(tooltip(toggle_item_tip.into()))
                            .child(glyph)
                            .on_click(h.on(move |this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::UpdateTodoItem {
                                        item_id: item_id_toggle.clone(),
                                        action: next_action.to_owned(),
                                    },
                                    cx,
                                );
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_color(c.foreground)
                            .when(completed, |d| d.line_through().opacity(0.6))
                            .child(text),
                    )
                    .child(
                        div()
                            .id(gpui_kit::SharedString::from(delete_id.clone()))
                            .pressable(A11yRole::Button, "Delete item", c.accent)
                            .debug_selector(move || delete_id.clone())
                            .flex_none()
                            .rounded(px(2.))
                            .p(px(2.))
                            .text_color(c.muted)
                            .hover(|d| d.bg(c.panel).text_color(c.foreground))
                            .tooltip(tooltip("Delete this item from the list".into()))
                            .child(Icon::new(IconName::X).size(px(12.)))
                            .on_click(h.on(move |this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::UpdateTodoItem {
                                        item_id: item_id_delete.clone(),
                                        action: "delete".to_owned(),
                                    },
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            );
        }
        root = root.child(list);
    }

    Some(root.into_any_element())
}

/// 5. `FeedbackBanner` (`ChatSurface.tsx:2593`).
pub(crate) fn feedback_banner_el(h: &NoticeHost, window: &Window, cx: &App) -> Option<AnyElement> {
    let f = h.facts.feedback.as_ref()?;
    let c = Colors::of(h.theme);
    let wide = h.width >= px(SM_BREAKPOINT_PX);
    let phase = f.phase;
    // The thumbs-down's `<button>`, the result rows' Dismiss: a Tab stop
    // while enabled.
    let down = |stop: bool| f.down.as_ref().map(|h| h.clone().tab_stop(stop));

    match phase {
        FeedbackPhase::Ok => Some(
            div()
                .id("feedback-banner")
                .debug_selector(|| "feedback-banner".into())
                .a11y_message(Message::Status, Live::Polite, "Thanks for the feedback!")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(step_alpha("emerald-500", 0.4))
                .bg(step_alpha("emerald-500", 0.1))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .child(icon(IconName::Check, 14., Colors::step("emerald-400")))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.foreground)
                        .child("Thanks for the feedback!"),
                )
                .when(wide, |d| {
                    d.child(
                        div()
                            .text_color(c.muted)
                            .test_text("\u{2014} sent to Anthropic.")
                            .child("\u{2014} sent to Anthropic."),
                    )
                })
                .child(
                    div()
                        .id("feedback-dismiss")
                        .pressable(A11yRole::Button, "Dismiss", c.accent)
                        .debug_selector(|| "feedback-dismiss".into())
                        .ml_auto()
                        .flex_none()
                        .rounded(px(4.))
                        .p(px(2.))
                        .text_color(c.muted)
                        .hover(|d| {
                            d.bg(step_alpha("emerald-500", 0.2))
                                .text_color(c.foreground)
                        })
                        .child(Icon::new(IconName::X).size(px(14.)))
                        .on_click(h.on(|this, at, _, cx| this.close_feedback_in(at, cx)))
                        .when_some(down(true), |d, h| d.track_focus(&h))
                        .a11y(),
                )
                .into_any_element(),
        ),
        FeedbackPhase::Fail => {
            let res = f.result.as_ref();
            let saved_locally = res.is_some_and(|r| r.stored);
            let refusal = res.and_then(|r| r.reason.clone());
            // FeedbackBanner.tsx:182-196: the first span, drawn and read out
            // from this one string (a refusal's prefix, or the headline).
            let headline = match (&refusal, saved_locally) {
                (Some(_), true) => "Saved locally \u{2014} not sent:",
                (Some(_), false) => "Feedback not sent:",
                (None, true) => "Saved \u{2014} but couldn't reach Anthropic",
                (None, false) => "Couldn't submit your feedback",
            };
            let announcement = match &refusal {
                Some(r) => format!("{headline} {r}"),
                None => headline.to_owned(),
            };
            let mut row = div()
                .id("feedback-banner-fail")
                .debug_selector(|| "feedback-banner-fail".into())
                .a11y_message(Message::Status, Live::Polite, announcement)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(step_alpha("amber-500", 0.4))
                .bg(step_alpha("amber-500", 0.1))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .child(icon(
                    IconName::TriangleAlert,
                    14.,
                    Colors::step("amber-400"),
                ));

            if let Some(reason) = refusal {
                row = row
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c.foreground)
                            .test_text(headline)
                            .child(headline),
                    )
                    .child(
                        div()
                            .id("feedback-refusal-reason")
                            .debug_selector(|| "feedback-refusal-reason".into())
                            .min_w_0()
                            .truncate()
                            .text_color(c.foreground)
                            .tooltip(tip(reason.clone()))
                            .test_text(reason.clone())
                            .child(reason),
                    )
                    .when(wide, |d| {
                        d.child(div().flex_none().text_color(c.muted).map(|d| {
                            let lead = "To report a bug:";
                            d.test_text(lead).child(lead)
                        }))
                    });
            } else {
                let share = if saved_locally {
                    "kept a local copy. You can also share it directly:"
                } else {
                    "you can still share it directly:"
                };
                row = row
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c.foreground)
                            .test_text(headline)
                            .child(headline),
                    )
                    .when(wide, |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .text_color(c.muted)
                                .test_text(share)
                                .child(share),
                        )
                    });
            }

            Some(
                row.child(
                    div()
                        .id("feedback-open-issue")
                        .pressable(A11yRole::Link, "Open an issue", c.accent)
                        .debug_selector(|| "feedback-open-issue".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(step_alpha("amber-500", 0.4))
                        .bg(step_alpha("amber-500", 0.15))
                        .px(px(8.))
                        .py(px(2.))
                        .text_color(c.foreground)
                        .hover(|d| d.bg(step_alpha("amber-500", 0.25)))
                        .cursor_pointer()
                        .child("Open an issue")
                        .child(icon(IconName::ExternalLink, 12., c.foreground))
                        .on_click(|_, _, cx| {
                            crate::link_target::open(FEEDBACK_FALLBACK_URL, cx);
                        })
                        .a11y(),
                )
                .child(
                    div()
                        .id("feedback-dismiss")
                        .pressable(A11yRole::Button, "Dismiss", c.accent)
                        .debug_selector(|| "feedback-dismiss".into())
                        .ml_auto()
                        .flex_none()
                        .rounded(px(4.))
                        .p(px(2.))
                        .text_color(c.muted)
                        .hover(|d| d.bg(step_alpha("amber-500", 0.2)).text_color(c.foreground))
                        .child(Icon::new(IconName::X).size(px(14.)))
                        .on_click(h.on(|this, at, _, cx| this.close_feedback_in(at, cx)))
                        .when_some(down(true), |d, h| d.track_focus(&h))
                        .a11y(),
                )
                .into_any_element(),
            )
        }
        FeedbackPhase::Prompt | FeedbackPhase::Submitting => {
            let submitting = phase == FeedbackPhase::Submitting;
            let rating = f.rating;
            let attach = f.attach_transcript;
            let can_send = !submitting && (rating.is_some() || f.has_comment);

            let mut row = div()
                .id("feedback-banner")
                .debug_selector(|| "feedback-banner".into())
                .a11y_message(Message::Status, Live::Polite, "How's Claude doing?")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(c.alpha(c.accent, 40.))
                .bg(c.alpha(c.accent, 10.))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(c.foreground)
                .child(icon(IconName::MessageSquareHeart, 14., c.accent))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .child("How's Claude doing?"),
                )
                .child(
                    div()
                        .id("feedback-thumbs-up")
                        .toggle(rating == Some(FeedbackRating::Up))
                        .debug_selector(|| "feedback-thumbs-up".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if rating == Some(FeedbackRating::Up) {
                            step_alpha("emerald-500", 0.6)
                        } else {
                            c.alpha(c.accent, 40.)
                        })
                        .bg(if rating == Some(FeedbackRating::Up) {
                            step_alpha("emerald-500", 0.2)
                        } else {
                            c.alpha(c.accent, 15.)
                        })
                        .px(px(6.))
                        .py(px(2.))
                        .when(!submitting && rating != Some(FeedbackRating::Up), |d| {
                            d.hover(|d| d.bg(c.alpha(c.accent, 25.)))
                        })
                        .child(icon(
                            IconName::ThumbsUp,
                            12.,
                            if rating == Some(FeedbackRating::Up) {
                                Colors::step("emerald-300")
                            } else {
                                c.foreground
                            },
                        ))
                        // `disabled:opacity-50`.
                        .when(submitting, |d| d.opacity(0.5))
                        // `disabled={phase === "submitting"}`
                        // (FeedbackBanner.tsx:233), as the controls after it.
                        .clickable_or_disabled(
                            submitting,
                            A11yRole::Button,
                            "Thumbs up",
                            c.accent,
                            h.on(|this, at, _, cx| {
                                this.toggle_feedback_rating(at, FeedbackRating::Up, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("feedback-thumbs-down")
                        .toggle(rating == Some(FeedbackRating::Down))
                        .debug_selector(|| "feedback-thumbs-down".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if rating == Some(FeedbackRating::Down) {
                            step_alpha("red-500", 0.6)
                        } else {
                            c.alpha(c.accent, 40.)
                        })
                        .bg(if rating == Some(FeedbackRating::Down) {
                            step_alpha("red-500", 0.2)
                        } else {
                            c.alpha(c.accent, 15.)
                        })
                        .px(px(6.))
                        .py(px(2.))
                        .when(!submitting && rating != Some(FeedbackRating::Down), |d| {
                            d.hover(|d| d.bg(c.alpha(c.accent, 25.)))
                        })
                        .child(icon(
                            IconName::ThumbsDown,
                            12.,
                            if rating == Some(FeedbackRating::Down) {
                                Colors::step("red-300")
                            } else {
                                c.foreground
                            },
                        ))
                        // `disabled:opacity-50`.
                        .when(submitting, |d| d.opacity(0.5))
                        .clickable_or_disabled(
                            submitting,
                            A11yRole::Button,
                            "Thumbs down",
                            c.accent,
                            h.on(|this, at, _, cx| {
                                this.toggle_feedback_rating(at, FeedbackRating::Down, cx);
                            }),
                        )
                        .when_some(down(!submitting), |d, h| d.track_focus(&h)),
                );

            if let Some(input) = &f.input {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                row = row.child(
                    div()
                        .debug_selector(|| "feedback-comment-input".into())
                        .min_w_0()
                        .flex_1()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if focused {
                            c.alpha(c.accent, 60.)
                        } else {
                            c.alpha(c.accent, 30.)
                        })
                        // `disabled={phase === "submitting"}` (FeedbackBanner.tsx:266).
                        .child(
                            Input::new(input)
                                .small()
                                .cleanable(false)
                                .disabled(submitting),
                        ),
                );
            }

            Some(
                row.child(
                    div()
                        .id("feedback-attach-transcript")
                        .toggle(attach)
                        .debug_selector(|| "feedback-attach-transcript".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if attach {
                            c.alpha(c.accent, 60.)
                        } else {
                            c.alpha(c.accent, 40.)
                        })
                        .bg(if attach {
                            c.alpha(c.accent, 25.)
                        } else {
                            c.alpha(c.accent, 15.)
                        })
                        .px(px(6.))
                        .py(px(2.))
                        .text_color(if attach { c.accent } else { c.muted })
                        .when(!submitting && !attach, |d| {
                            d.hover(|d| d.bg(c.alpha(c.accent, 25.)))
                        })
                        .tooltip(tooltip(
                            "Share this session's transcript (including model settings) with your feedback"
                                .into(),
                        ))
                        .child(icon(
                            IconName::FileText,
                            12.,
                            if attach { c.accent } else { c.muted },
                        ))
                        .when(wide, |d| d.child("Transcript"))
                        // `disabled:opacity-50`.
                        .when(submitting, |d| d.opacity(0.5))
                        .clickable_or_disabled(
                            submitting,
                            A11yRole::Button,
                            "Transcript",
                            c.accent,
                            h.on(|this, at, _, cx| {
                                this.toggle_feedback_transcript(at, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("feedback-send")
                        .debug_selector(|| "feedback-send".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(c.alpha(c.accent, 40.))
                        .bg(c.alpha(c.accent, 15.))
                        .px(px(8.))
                        .py(px(2.))
                        .map(|d| {
                            if can_send {
                                d.hover(|d| d.bg(c.alpha(c.accent, 25.)))
                            } else {
                                d.opacity(0.5)
                            }
                        })
                        .child(if submitting {
                            spinning(
                                icon(IconName::LoaderCircle, 12., c.foreground),
                                "feedback-send-spin",
                            )
                            .into_any_element()
                        } else {
                            icon(IconName::Send, 12., c.foreground).into_any_element()
                        })
                        .child("Send")
                        .clickable_or_disabled(
                            !can_send,
                            A11yRole::Button,
                            "Send",
                            c.accent,
                            h.on(|this, at, _, cx| {
                                this.submit_feedback_in(at, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("feedback-dismiss")
                        .debug_selector(|| "feedback-dismiss".into())
                        .flex_none()
                        .rounded(px(4.))
                        .p(px(2.))
                        .text_color(c.muted)
                        .map(|d| {
                            if submitting {
                                d.opacity(0.5)
                            } else {
                                d.hover(|d| d.bg(c.alpha(c.accent, 20.)).text_color(c.foreground))
                            }
                        })
                        .child(Icon::new(IconName::X).size(px(14.)))
                        // `disabled={phase === "submitting"}` (FeedbackBanner.tsx:301).
                        .clickable_or_disabled(
                            submitting,
                            A11yRole::Button,
                            "Dismiss",
                            c.accent,
                            h.on(|this, at, _, cx| this.close_feedback_in(at, cx)),
                        ),
                )
                .into_any_element(),
            )
        }
    }
}

/// 6. `OpusOverloadNudgePanel` (`ChatSurface.tsx:2598`).
pub(crate) fn opus_overload_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let shown = p.read(|s| s.opus_overload_nudge.is_some())?;
    if !shown {
        return None;
    }
    let c = Colors::of(h.theme);
    let col = h.col();
    let msg = "Opus is experiencing high load \u{2014} use /model to switch to Sonnet.";
    Some(
        div()
            .id("opus-overload-nudge")
            .debug_selector(|| "opus-overload-nudge".into())
            .a11y_message(Message::Status, Live::Polite, msg)
            .flex_none()
            .border_t_1()
            .border_b_1()
            .border_color(step_alpha("amber-500", 0.4))
            .bg(step_alpha("amber-500", 0.1))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(Colors::step("amber-100"))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(
                        IconName::TriangleAlert,
                        14.,
                        Colors::step("amber-400"),
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child("Opus is experiencing high load \u{2014} use")
                            .child(
                                div()
                                    .rounded(px(4.))
                                    .bg(step_alpha("amber-500", 0.15))
                                    .px(px(4.))
                                    .font_family(fonts::MONO)
                                    .text_size(px(11.))
                                    .child("/model"),
                            )
                            .child("to switch to Sonnet."),
                    )
                    .child(
                        div()
                            .id("opus-overload-switch-sonnet")
                            .pressable(A11yRole::Button, "Switch to Sonnet", c.accent)
                            .debug_selector(|| "opus-overload-switch-sonnet".into())
                            .flex_none()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(step_alpha("amber-500", 0.4))
                            .bg(step_alpha("amber-500", 0.2))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|d| d.bg(step_alpha("amber-500", 0.3)))
                            .tooltip(tooltip(format!(
                                "Switch this session to {OPUS_OVERLOAD_NUDGE_SONNET_TARGET}"
                            )))
                            .child("Switch to Sonnet")
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::SwitchToSonnet,
                                    cx,
                                );
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("opus-overload-dismiss")
                            .pressable(A11yRole::Button, "Dismiss", c.accent)
                            .debug_selector(|| "opus-overload-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover(|d| d.bg(step_alpha("amber-500", 0.2)))
                            .child(icon(IconName::X, 14., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissOpusOverload,
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

/// 7. `LongContextCreditsPanel` (`ChatSurface.tsx:2609`).
pub(crate) fn long_context_credits_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let shown = p.read(|s| s.long_context_credits_nudge.is_some())?;
    if !shown {
        return None;
    }
    let c = Colors::of(h.theme);
    let col = h.col();
    let announcement = "Extra usage is required for long context. Turn on usage credits to keep the 1M window, or switch to a standard-context model. Credits enabled now take effect after restarting the session.";
    Some(
        div()
            .id("long-context-credits")
            .debug_selector(|| "long-context-credits".into())
            .a11y_message(Message::Status, Live::Polite, announcement)
            .flex_none()
            .border_t_1()
            .border_b_1()
            .border_color(step_alpha("amber-500", 0.4))
            .bg(step_alpha("amber-500", 0.1))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(Colors::step("amber-100"))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(
                        IconName::TriangleAlert,
                        14.,
                        Colors::step("amber-400"),
                    ))
                    .child(
                        div()
                            .debug_selector(|| "long-context-text".into())
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(div().min_w_0().child("Extra usage is required for long context. Turn on"))
                            .child(
                                div()
                                    .id("long-context-usage-credits-link")
                                    .pressable(A11yRole::Link, "usage credits", c.accent)
                                    .debug_selector(|| "long-context-usage-credits-link".into())
                                    .underline()
                                    .cursor_pointer()
                                    .child("usage credits")
                                    .on_click(h.on(|_, _, _, cx| {
                                        crate::link_target::open(USAGE_CREDITS_URL, cx);
                                    }))
                                    .a11y(),
                            )
                            .child(div().min_w_0().child("to keep the 1M window, or switch to a standard-context model. Credits enabled now take effect after restarting the session.")),
                    )
                    .child(
                        div()
                            .id("long-context-restart")
                            .pressable(A11yRole::Button, "Restart", c.accent)
                            .debug_selector(|| "long-context-restart".into())
                            .flex_none()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(step_alpha("amber-500", 0.4))
                            .bg(step_alpha("amber-500", 0.2))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|d| d.bg(step_alpha("amber-500", 0.3)))
                            .tooltip(tooltip(
                                "Restart the session to pick up newly-enabled usage credits"
                                    .into(),
                            ))
                            .child("Restart")
                            .on_click(h.on(|this, at, _, cx| {
                                this.restart_from_long_context_in(at, cx);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("long-context-switch-model")
                            .pressable(A11yRole::Button, "Switch model", c.accent)
                            .debug_selector(|| "long-context-switch-model".into())
                            .flex_none()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(step_alpha("amber-500", 0.4))
                            .bg(step_alpha("amber-500", 0.2))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|d| d.bg(step_alpha("amber-500", 0.3)))
                            .tooltip(tooltip(
                                "Open the model picker to switch to standard context".into(),
                            ))
                            .child("Switch model")
                            .on_click(h.on(|this, at, window, cx| {
                                this.switch_model_from_long_context_in(at, window, cx);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("long-context-dismiss")
                            .pressable(A11yRole::Button, "Dismiss", c.accent)
                            .debug_selector(|| "long-context-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover(|d| d.bg(step_alpha("amber-500", 0.2)))
                            .child(icon(IconName::X, 14., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(at, SurfaceBannerAct::DismissLongContextCredits,
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

/// `AuthFailedPanel`'s text colours in `theme`: the panel's (`text-red-100
/// light-theme:text-red-800`) and its "Open accounts" link's, which inherits
/// it on the dark themes and takes `light-theme:text-red-900` (the 800 step
/// is under 4.5:1 on its hovered `bg-red-500/30`; U12j1).
pub(crate) fn auth_failed_text(theme: ThemeName) -> (Hsla, Hsla) {
    let text = Colors::step(theme.light_theme("red-100", "red-800"));
    let link = theme.light_theme(text, Colors::step("red-900"));
    (text, link)
}

/// 8. `AuthFailedPanel` (`ChatSurface.tsx:2627`).
pub(crate) fn auth_failed_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let view = p.read(|s| auth_failed_view(s.auth_failed_nudge.as_ref()))??;
    let c = Colors::of(h.theme);
    let (text, link_text) = auth_failed_text(h.theme);
    let col = h.col();
    let copy_el = if view.oauth_revoked {
        div()
            .debug_selector(|| "auth-failed-oauth-revoked".into())
            .min_w_0()
            .flex_1()
            .child(view.message)
    } else {
        div().min_w_0().flex_1().child(view.message)
    };
    Some(
        div()
            .id("auth-failed")
            .debug_selector(|| "auth-failed".into())
            .a11y_message(Message::Alert, Live::Polite, view.message)
            .flex_none()
            .border_t_1()
            .border_b_1()
            .border_color(step_alpha("red-500", 0.4))
            .bg(step_alpha("red-500", 0.1))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(text)
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(IconName::KeyRound, 14., Colors::step("red-400")))
                    .child(copy_el)
                    .child(
                        div()
                            .id("auth-failed-open-accounts")
                            .pressable(A11yRole::Link, "Open accounts", c.accent)
                            .debug_selector(|| "auth-failed-open-accounts".into())
                            .flex_none()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(step_alpha("red-500", 0.4))
                            .bg(step_alpha("red-500", 0.2))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .text_color(link_text)
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|d| d.bg(step_alpha("red-500", 0.3)))
                            .cursor_pointer()
                            .tooltip(tooltip(
                                "Open the accounts section to fix your credential".into(),
                            ))
                            .child("Open accounts")
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissAuthFailed,
                                    cx,
                                );
                                this.open_page(at, ACCOUNTS_URL, cx);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("auth-failed-dismiss")
                            .pressable(A11yRole::Button, "Dismiss", c.accent)
                            .debug_selector(|| "auth-failed-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover(|d| d.bg(step_alpha("red-500", 0.2)))
                            .child(icon(IconName::X, 14., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissAuthFailed,
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

/// 9. `TokenExpiringPanel` (`ChatSurface.tsx:2631`).
pub(crate) fn token_expiring_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let now_ms = h
        .facts
        .token_expiring_at
        .unwrap_or_else(|| current_epoch_ms(None));
    let view = p.read(|s| token_expiring_view(s.token_expiring_nudge.as_ref(), now_ms))??;
    let c = Colors::of(h.theme);
    let col = h.col();
    Some(
        div()
            .id("token-expiring-panel")
            .debug_selector(|| "token-expiring-panel".into())
            .a11y_message(Message::Status, Live::Polite, view.message.clone())
            .flex_none()
            .border_t_1()
            .border_b_1()
            .border_color(step_alpha("amber-500", 0.4))
            .bg(step_alpha("amber-500", 0.1))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(Colors::step("amber-100"))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(IconName::Clock, 14., Colors::step("amber-400")))
                    .child(div().min_w_0().flex_1().child(view.message))
                    .child(
                        div()
                            .id("token-expiring-open-accounts")
                            .pressable(A11yRole::Link, "Open accounts", c.accent)
                            .debug_selector(|| "token-expiring-open-accounts".into())
                            .flex_none()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(step_alpha("amber-500", 0.4))
                            .bg(step_alpha("amber-500", 0.2))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(|d| d.bg(step_alpha("amber-500", 0.3)))
                            .cursor_pointer()
                            .tooltip(tooltip(
                                "Open the accounts section to re-authenticate".into(),
                            ))
                            .child("Open accounts")
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissTokenExpiring,
                                    cx,
                                );
                                this.open_page(at, ACCOUNTS_URL, cx);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("token-expiring-dismiss")
                            .pressable(A11yRole::Button, "Dismiss", c.accent)
                            .debug_selector(|| "token-expiring-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover(|d| d.bg(step_alpha("amber-500", 0.2)))
                            .child(icon(IconName::X, 14., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(
                                    at,
                                    SurfaceBannerAct::DismissTokenExpiring,
                                    cx,
                                );
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

/// Chat error list (`session-error`) and `session-ended-hint`
/// (`ChatSurface.tsx:2821-2853`, CC 2.1.311 & CC 2.1.216).
pub(crate) fn error_list_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let list = p.read(|s| session_error_list(&s.errors, s.process_exited))??;
    let c = Colors::of(h.theme);
    let col = h.col();
    let mut wrap = div()
        .debug_selector(|| "session-errors".into())
        .mx_auto()
        .w_full()
        .max_w(col)
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(4.))
        .px(px(16.))
        .pb(px(8.));

    for (i, err) in list.errors.into_iter().enumerate() {
        let id = if i == 0 {
            gpui_kit::SharedString::from("session-error")
        } else {
            gpui_kit::SharedString::from(format!("session-error-{i}"))
        };
        wrap = wrap.child(
            div()
                .id(id)
                .debug_selector(|| "session-error".into())
                .a11y_message(Message::Alert, Live::Polite, err.clone())
                .rounded(px(6.))
                .border_1()
                .border_color(step_alpha("red-500", 0.3))
                .bg(step_alpha("red-500", 0.1))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .text_color(Colors::step("red-300"))
                .child(err),
        );
    }

    if list.process_exited {
        wrap = wrap.child(
            div()
                .id("session-ended-hint")
                .debug_selector(|| "session-ended-hint".into())
                .a11y_message(Message::Status, Live::Polite, SESSION_ENDED_HINT)
                .mt(px(4.))
                .px(px(12.))
                .text_size(px(12.))
                .text_color(c.muted)
                .child(SESSION_ENDED_HINT),
        );
    }

    Some(wrap.into_any_element())
}

/// The banner's copy (`tabClaimCopy` in `TabClaimBanner.tsx`): another
/// tab's hold, or (U23a) another Claudius process's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabClaimCopy {
    pub message: &'static str,
    /// The message's tooltip: which process owns the session.
    pub detail: Option<String>,
    pub take_over_title: &'static str,
}

/// `tabClaimCopy(owner)`: `owner` is `session.ownedElsewhere`.
pub fn tab_claim_copy(owner: Option<&serde_json::Value>) -> TabClaimCopy {
    use serde_json::Value;
    let truthy = |v: &&Value| !matches!(v, Value::Null | Value::Bool(false));
    match owner.filter(truthy) {
        Some(o) => {
            // `${owner.pid}` / `${owner.host}`.
            let part = |k: &str| {
                o.get(k).map_or_else(
                    || "undefined".to_owned(),
                    |v| claudius_core::js_string::to_js_string(v).unwrap_or_default(),
                )
            };
            TabClaimCopy {
                message: "Open in another Claudius window \u{2014} this view is read-only.",
                detail: Some(format!(
                    "Claudius process {} on {}",
                    part("pid"),
                    part("host")
                )),
                take_over_title: "Close the session in the other window and resume it here",
            }
        }
        None => TabClaimCopy {
            message: "Active in another tab \u{2014} this view is read-only.",
            detail: None,
            take_over_title: "Disable input in the other tab and resume here",
        },
    }
}

/// `TabClaimBanner` (`ChatSurface.tsx:2867`). Shown when `session.readOnly`:
/// another tab holds the write lock, or (U23a) another Claudius process owns
/// the session (`ownedElsewhere`, the process copy). The app-level resting
/// tabs (U23) have `holder_tab_id: None`, so `read_only()` is false there.
pub(crate) fn pane_claim_el(
    this: &Shell,
    at: PaneId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let (read_only, owner) = this
        .pane(at, cx)?
        .read(|s| (s.read_only(), s.owned_elsewhere.clone()))?;
    if !read_only {
        return None;
    }
    Some(tab_claim_banner(
        owner.as_ref(),
        this.theme,
        chat_col(this),
        cx.listener(move |this, _, _, cx| {
            this.surface_banner_act_in(at, SurfaceBannerAct::TakeOver, cx);
        }),
        cx.listener(move |this, _, _, cx| {
            this.surface_banner_act_in(at, SurfaceBannerAct::CreateNewSession, cx);
        }),
    ))
}

/// The banner itself, for any window.
pub(crate) fn tab_claim_banner(
    owner: Option<&serde_json::Value>,
    theme: ThemeName,
    col: Pixels,
    on_take_over: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_new: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let c = Colors::of(theme);
    let copy = tab_claim_copy(owner);
    let msg = copy.message;
    let detail = copy.detail.clone();
    div()
        .id("tab-claim-banner")
        .debug_selector(|| "tab-claim-banner".into())
        .a11y_message(Message::Status, Live::Polite, msg)
        .flex_none()
        .border_t_1()
        .border_b_1()
        .border_color(step_alpha("amber-500", 0.3))
        .bg(step_alpha("amber-500", 0.1))
        .px(px(16.))
        .py(px(8.))
        .text_size(px(12.))
        .text_color(Colors::step("amber-200"))
        .child(
            div()
                .mx_auto()
                .w_full()
                .max_w(col)
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(IconName::Eye, 14., Colors::step("amber-200")))
                .child({
                    let text = div()
                        .id("tab-claim-message")
                        .debug_selector(|| "tab-claim-message".into())
                        .min_w_0()
                        .flex_1()
                        .child(msg);
                    match detail {
                        Some(d) => text.tooltip(tooltip(d)),
                        None => text,
                    }
                })
                .child(
                    div()
                        .id("tab-claim-take-over")
                        .pressable(A11yRole::Button, "Take over", c.accent)
                        .debug_selector(|| "tab-claim-take-over".into())
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(step_alpha("amber-500", 0.4))
                        .bg(step_alpha("amber-500", 0.2))
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|d| d.bg(step_alpha("amber-500", 0.3)))
                        .tooltip(tooltip(copy.take_over_title.into()))
                        .child("Take over")
                        .on_click(on_take_over)
                        .a11y(),
                )
                .child(
                    div()
                        .id("tab-claim-open-new")
                        .pressable(A11yRole::Button, "Open as new session", c.accent)
                        .debug_selector(|| "tab-claim-open-new".into())
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.panel_2)
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.foreground)
                        .hover({
                            let bg = c.panel;
                            move |d| d.bg(bg)
                        })
                        .tooltip(tooltip("Start a fresh session in this tab".into()))
                        .child("Open as new session")
                        .on_click(on_open_new)
                        .a11y(),
                ),
        )
        .into_any_element()
}

/// 12. `SessionRecapBanner` (`ChatSurface.tsx:2903`).
pub(crate) fn session_recap_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let view = p.read(|s| session_recap_view(&s.session_recap))??;
    let c = Colors::of(h.theme);
    let col = h.col();
    let announcement = view.announcement();

    let (lead_icon, body) = match view {
        SessionRecapView::Loading => (
            spinning(
                icon(IconName::LoaderCircle, 14., c.muted),
                "session-recap-spin",
            )
            .into_any_element(),
            div()
                .min_w_0()
                .flex_1()
                .italic()
                .text_color(c.muted)
                .child("Generating recap\u{2026}"),
        ),
        SessionRecapView::Error(reason) => (
            icon(IconName::ScrollText, 14., c.accent).into_any_element(),
            div()
                .min_w_0()
                .flex_1()
                .italic()
                .text_color(c.muted)
                .child(match reason {
                    Some(r) => format!("Couldn't generate a recap. ({r})"),
                    None => "Couldn't generate a recap.".into(),
                }),
        ),
        SessionRecapView::Ready(text) => (
            icon(IconName::ScrollText, 14., c.accent).into_any_element(),
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap(px(4.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.foreground)
                        .child("recap:"),
                )
                .child(
                    div()
                        .debug_selector(|| "session-recap-text".into())
                        .italic()
                        .text_color(c.alpha(c.foreground, 85.))
                        .child(text),
                )
                .child(
                    div()
                        .text_color(c.muted)
                        .child("(disable recaps in /settings)"),
                ),
        ),
    };

    Some(
        div()
            .id("session-recap-banner")
            .debug_selector(|| "session-recap-banner".into())
            .a11y_message(Message::Status, Live::Polite, announcement)
            .flex_none()
            .border_t_1()
            .border_b_1()
            .border_color(c.border)
            .bg(c.alpha(c.panel_2, 60.))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().mt(px(2.)).flex_none().child(lead_icon))
                    .child(body)
                    .child(
                        div()
                            .id("session-recap-dismiss")
                            .pressable(A11yRole::Button, "Dismiss recap", c.accent)
                            .debug_selector(|| "session-recap-dismiss".into())
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .hover({
                                let bg = c.panel;
                                move |d| d.bg(bg)
                            })
                            .child(icon(IconName::X, 14., c.muted))
                            .on_click(h.on(|this, at, _, cx| {
                                this.surface_banner_act_in(at, SurfaceBannerAct::DismissRecap, cx);
                            }))
                            .a11y(),
                    ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loading_bar_active_logic_matches_ts() {
        assert!(loading_bar_state(false, false, false).active);
        assert!(loading_bar_state(true, true, false).active);
        assert!(!loading_bar_state(true, false, false).active);
        assert!(!loading_bar_state(false, true, true).active);
    }

    #[test]
    fn todos_auto_cleared_headlines_match_singular_and_plural() {
        let p = todos_auto_cleared(&json!({"id": 1, "reason": "completed", "count": 1})).unwrap();
        assert_eq!(p.headline(), "Cleared 1 completed to-do");
        let p = todos_auto_cleared(&json!({"id": 2, "reason": "completed", "count": 4})).unwrap();
        assert_eq!(p.headline(), "Cleared 4 completed to-dos");
        let p = todos_auto_cleared(&json!({"id": 3, "reason": "stale", "count": 1})).unwrap();
        assert_eq!(p.headline(), "Cleared 1 stale to-do (24h idle)");
        let p = todos_auto_cleared(&json!({"id": 4, "reason": "stale", "count": 3})).unwrap();
        assert_eq!(p.headline(), "Cleared 3 stale to-dos (24h idle)");
        assert!(todos_auto_cleared(&Value::Null).is_none());
    }

    /// U12j1: AuthFailedPanel's text is red-800 on the light themes
    /// (`text-red-100 light-theme:text-red-800`, AuthFailedPanel.tsx:44),
    /// and its "Open accounts" link red-900 (`light-theme:text-red-900`: the
    /// 800 step is 4.44:1 on its hovered `bg-red-500/30` on paper); the dark
    /// themes keep red-100 for both, the link inheriting it.
    #[test]
    fn auth_failed_text_takes_its_light_theme_steps() {
        use claudius_theme::color::{contrast, over, with_opacity};
        use claudius_theme::{Theme as Tokens, tailwind};
        let path = format!(
            "{}/../../../../components/chat/AuthFailedPanel.tsx",
            env!("CARGO_MANIFEST_DIR")
        );
        let tsx = std::fs::read_to_string(&path).expect("AuthFailedPanel.tsx");
        assert!(tsx.contains(
            "\"border-y border-red-500/40 bg-red-500/10 px-4 py-1.5 text-xs text-red-100 light-theme:text-red-800\""
        ));
        assert!(tsx.contains(
            "bg-red-500/20 px-2 py-0.5 text-[11px] font-medium hover:bg-red-500/30 light-theme:text-red-900\""
        ));
        let rgba = |n: &str| tailwind::color(n).expect("a ported step");
        let red = rgba("red-500");
        for theme in ThemeName::ALL {
            let (text, link) = auth_failed_text(theme);
            let (t, l) = theme.light_theme(("red-100", "red-100"), ("red-800", "red-900"));
            assert_eq!(
                (text, link),
                (Colors::step(t), Colors::step(l)),
                "{theme:?}"
            );
            let page = Tokens::of(theme).palette.background;
            let panel = over(with_opacity(red, 10.), page);
            let worst = [
                contrast(rgba(t), panel),
                contrast(rgba(l), over(with_opacity(red, 20.), panel)),
                contrast(rgba(l), over(with_opacity(red, 30.), panel)),
            ]
            .into_iter()
            .fold(f64::INFINITY, f64::min);
            assert!(worst >= 4.5, "{theme:?}: {worst:.2}");
        }
        // Why the link takes the 900 step: the 800 one, hovered, on paper.
        let page = Tokens::of(ThemeName::Paper).palette.background;
        let hovered = over(with_opacity(red, 30.), over(with_opacity(red, 10.), page));
        let c800 = contrast(rgba("red-800"), hovered);
        assert!(c800 < 4.5, "{c800:.2}");
    }

    #[test]
    fn auth_failed_distinguishes_oauth_revoked() {
        let mut obj = JsObject::new();
        obj.insert("reason".into(), json!("oauth_revoked"));
        let v = auth_failed_view(Some(&obj)).unwrap();
        assert!(v.oauth_revoked);
        assert!(v.message.contains("OAuth token revoked"));

        let empty = JsObject::new();
        let v = auth_failed_view(Some(&empty)).unwrap();
        assert!(!v.oauth_revoked);
        assert!(v.message.contains("Failed to authenticate"));
    }

    #[test]
    fn token_expiring_formats_hours_and_days() {
        let now = 1_700_000_000_000.0;
        let mut soon = JsObject::new();
        soon.insert("expiresAt".into(), json!(now + 30.0 * 60_000.0));
        let v = token_expiring_view(Some(&soon), now).unwrap();
        assert!(!v.is_sign_in);
        assert_eq!(v.eta_label, "within the hour");

        let mut hours = JsObject::new();
        hours.insert("expiresAt".into(), json!(now + 5.0 * 3_600_000.0));
        let v = token_expiring_view(Some(&hours), now).unwrap();
        assert_eq!(v.eta_label, "in about 5h");

        let mut days = JsObject::new();
        days.insert("expiresAt".into(), json!(now + 72.0 * 3_600_000.0));
        days.insert("kind".into(), json!("sign_in"));
        let v = token_expiring_view(Some(&days), now).unwrap();
        assert!(v.is_sign_in);
        assert_eq!(v.eta_label, "in about 3 days");
        assert!(v.message.contains("claude.ai sign-in ends in about 3 days"));
    }

    #[test]
    fn session_recap_states_match_ts() {
        assert!(session_recap_view(&SessionRecap::idle()).is_none());
        let loading = SessionRecap {
            status: RecapStatus::Loading,
            ..SessionRecap::idle()
        };
        assert_eq!(
            session_recap_view(&loading),
            Some(SessionRecapView::Loading)
        );
        let ready = SessionRecap {
            status: RecapStatus::Ready,
            text: Some(json!("We fixed the parser.")),
            ..SessionRecap::idle()
        };
        assert_eq!(
            session_recap_view(&ready),
            Some(SessionRecapView::Ready("We fixed the parser.".into()))
        );
        let err = SessionRecap {
            status: RecapStatus::Error,
            error_reason: Some(json!("timeout")),
            ..SessionRecap::idle()
        };
        assert_eq!(
            session_recap_view(&err),
            Some(SessionRecapView::Error(Some("timeout".into())))
        );
    }
}
