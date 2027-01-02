//! The chat's prompt layer: what ChatSurface mounts over and into the chat
//! (ChatSurface.tsx:3091-3185, MessageList.tsx:742, ChatSurface.tsx:2520).
//!
//! - [`PromptOverlays`]: the plan overlay, the permission card, the
//!   elicitation card (only while no permission card is up), the
//!   resurrected ask modal (only while no live ask is) and the toast.
//! - [`InlineAsk`]: the live ask, at the end of the transcript.
//! - [`PlanBanner`](super::PlanBanner): the plan-mode strip.
//!
//! Each reads the chat through its [`PromptTarget`] and answers through it.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::{Announcer, Politeness};
use claudius_gpui_theme::{ThemeName, density};
use futures::StreamExt as _;
use gpui_kit::component::input::TextareaState;
use gpui_kit::{
    App, AppContext as _, Context, DispatchPhase, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, MouseDownEvent,
    ParentElement as _, Render, Styled as _, Subscription, Task, WeakEntity, Window, canvas, div,
    px,
};
use serde_json::{Value, json};

use super::ask::{AskEvent, AskView};
use super::elicitation::{ElicitationEvent, ElicitationView};
use super::permission::{PermissionEvent, PermissionView};
use super::plan::{PlanEvent, PlanView};
use super::style::{Colors, h};
use super::typing::WindowTyping;
use crate::announce::WaitingPromptTracker;
use crate::arm::PROMPT_ARM_GRACE_MS;
use crate::ask::{
    AskKey, AskMode, Reopen, ResurrectedAsk, answer_digit_index, answers_json,
    format_ask_as_prompt, questions_of, reopen_ask,
};
use crate::elicitation::{ElicitationCard, ElicitationDecision, elicitation_shows};
use crate::permission::{Decision, PermissionAction, PermissionCard, focuses_decline};
use crate::plan::{PLAN_SETTLED, PendingPlan};
use crate::target::{PromptState, PromptTarget};
use claudius_theme::chat::ChatSize;

/// `showToast`'s default duration (ChatSurface.tsx:1156).
pub const TOAST_MS: u64 = 2200;

/// How long a card that came up in another's place, or right after a press,
/// takes no click: the press was meant for what was there before.
pub const CLICK_GRACE_MS: f64 = PROMPT_ARM_GRACE_MS;

/// Swallows the presses inside its parent while `quiet` says so, before any
/// button sees them.
fn press_guard<T: 'static>(
    view: WeakEntity<T>,
    quiet: impl Fn(&mut T, &mut Context<T>) -> bool + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let quiet = view.update(cx, |v, cx| quiet(v, cx)).unwrap_or(false);
                if quiet && bounds.contains(&e.position) {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The focused text field's text, `None` when the focus isn't a text field
/// (`document.activeElement` as `isTypingInField`, typing-focus.ts:30, and
/// the ask modal's `inField`, AskUserQuestionPrompt.tsx:268, read it). The
/// host answers it for the fields that aren't the cards' (U08e: the
/// composer's box, its other fields); a field whose text it can't read
/// answers [`crate::arm::UNREAD_FIELD`]. The cards read their own
/// ([`PromptOverlays::focused_field`]).
pub type FieldProbe = Rc<dyn Fn(&Window, &App) -> Option<String>>;

/// Starts listening to a target's changes; `f` runs after each that
/// changed what the cards read ([`PromptState`], and the
/// `disableAutoMode` answer, which can land under a shown card). A
/// streaming reply changes the chat up to 60 times a second and the
/// prompts not at all.
pub(crate) fn listen<T: 'static>(
    target: &Arc<dyn PromptTarget>,
    cx: &mut Context<T>,
    f: fn(&mut T, &mut Context<T>),
) -> Task<()> {
    let mut changes = target.changes();
    let target = target.clone();
    cx.spawn(async move |this, cx| {
        let mut last: Option<(PromptState, bool)> = None;
        while changes.next().await.is_some() {
            let now = (PromptState::read(&*target), target.auto_mode_disabled());
            if last.as_ref() == Some(&now) {
                continue;
            }
            last = Some(now);
            if this.update(cx, f).is_err() {
                break;
            }
        }
    })
}

/// The modal prompts over the window (the host's root, U21c2q).
pub struct PromptOverlays {
    target: Arc<dyn PromptTarget>,
    colors: Colors,
    /// Settings → Chat size, which the plan overlay's preview follows.
    chat_size: ChatSize,
    state: PromptState,
    permission: Option<Entity<PermissionView>>,
    elicitation: Option<Entity<ElicitationView>>,
    plan: Option<Entity<PlanView>>,
    /// The reopened ask (ChatSurface's `resurrectedAsk`), and its card while
    /// it shows.
    resurrected: Option<ResurrectedAsk>,
    resurrected_view: Option<Entity<AskView>>,
    toast: Option<String>,
    toast_task: Option<Task<()>>,
    /// When each request on screen came up (ms on the executor's clock):
    /// none while another tab is in front of the session.
    armed: Vec<(String, f64)>,
    /// The last press in the window (ms on the executor's clock).
    pressed_at: Option<f64>,
    /// Presses on the cards don't count before then ([`CLICK_GRACE_MS`]).
    quiet_until: Option<f64>,
    /// CC 2.1.327 — tracks recent field keystrokes so deliberate Esc denies
    /// a newly appeared prompt while mid-typing Esc is still held back.
    typing: WindowTyping,
    /// CC 2.1.337 — screen-reader live region announcing waiting prompts on
    /// arrival and on return to the session.
    waiting_tracker: WaitingPromptTracker,
    /// [`Self::set_visible`].
    visible: bool,
    announcer: Entity<Announcer>,
    /// A `defaultToNo` permission card waiting to take focus.
    focus_decline: bool,
    /// The resurrected modal waiting to take focus (its first option's,
    /// AskUserQuestionPrompt.tsx:181).
    focus_ask: bool,
    field_probe: Option<FieldProbe>,
    /// The chat's live ask, whose "Other" is a field the cards read.
    inline: Option<WeakEntity<InlineAsk>>,
    /// The links the elicitation card opened (most recent last).
    opened: Vec<String>,
    /// Focus anchor for the modal layer: when a queued prompt card replaces
    /// one whose focused button just unmounted, focus lands here so Escape
    /// still reaches the host and Tab enters the next card.
    focus: gpui_kit::FocusHandle,
    /// The resurrected ask took the last Enter: its `e.preventDefault()`
    /// (AskUserQuestionPrompt.tsx:296) also cancels the activation of the
    /// option button that has the focus, so the key's release, where GPUI
    /// clicks a focused control, is swallowed (U22l1).
    enter_taken: bool,
    /// When `true`, the host mounts [`PromptAskLayer`] separately at `z-40`
    /// (under `PaneLabelsOverlay`), so [`PromptOverlays::render`] omits the
    /// resurrected ask and draws only the `z-50` prompt cards (U21c2x).
    split_ask: bool,
    subs: Vec<(String, Subscription)>,
    _typing: Subscription,
    _listen: Task<()>,
}

impl PromptOverlays {
    pub fn new(target: Arc<dyn PromptTarget>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let listen = listen(&target, cx, Self::sync);
        let announcer = cx.new(|_| Announcer::new("prompt-waiting-announcer", Politeness::Polite));
        // A key the composer handles goes no further than its interceptor;
        // GPUI still runs the others.
        let weak = cx.entity().downgrade();
        let typing = cx.intercept_keystrokes(move |ev, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.typing.window() == Some(window.window_handle().window_id()) {
                    this.note_field_key(&ev.keystroke.key, window, cx);
                }
            });
        });
        let mut this = PromptOverlays {
            target,
            colors: Colors::of(theme),
            chat_size: ChatSize::default(),
            state: PromptState::default(),
            permission: None,
            elicitation: None,
            plan: None,
            resurrected: None,
            resurrected_view: None,
            toast: None,
            toast_task: None,
            armed: Vec::new(),
            pressed_at: None,
            quiet_until: None,
            typing: WindowTyping::new(cx),
            waiting_tracker: WaitingPromptTracker::new(),
            visible: true,
            announcer,
            focus_decline: false,
            focus_ask: false,
            field_probe: None,
            inline: None,
            opened: Vec::new(),
            focus: cx.focus_handle(),
            enter_taken: false,
            split_ask: false,
            subs: Vec::new(),
            _typing: typing,
            _listen: listen,
        };
        this.sync(cx);
        this
    }

    /// The rendered permission prompt's own focus.
    pub(super) fn permission_handle(&self) -> Option<FocusHandle> {
        self.permission.as_ref().map(|_| self.focus.clone())
    }

    /// The focus of the layer around a permission or an MCP server's card.
    pub(super) fn modal_handle(&self) -> Option<FocusHandle> {
        let up = self.permission.is_some() || self.elicitation.is_some();
        up.then(|| self.focus.clone())
    }

    /// A key as the window's capture listener sees it (`noteFieldKeydown`),
    /// before the field it goes to takes it.
    fn note_field_key(&mut self, key: &str, window: &Window, cx: &mut App) {
        if !self.visible {
            return;
        }
        let in_field = self.focused_field(window, cx).is_some();
        let now = self.now_ms(cx);
        let id = window.window_handle().window_id();
        self.typing.with(id, cx, |t, open| {
            t.note_field_keydown(key, in_field, open, now)
        });
    }

    /// Whether this Escape is the field's the user was typing in.
    fn escape_is_the_fields(
        &self,
        request_id: &str,
        now: f64,
        window: &Window,
        cx: &mut App,
    ) -> bool {
        let armed_at = self.armed_at(request_id);
        let id = window.window_handle().window_id();
        self.typing
            .with(id, cx, |t, _| t.should_ignore_escape(now, armed_at))
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors.background == self.colors.background && colors.dark == self.colors.dark {
            return;
        }
        self.colors = colors;
        if let Some(v) = &self.permission {
            v.update(cx, |v, _| v.set_colors(colors));
        }
        if let Some(v) = &self.elicitation {
            v.update(cx, |v, _| v.set_colors(colors));
        }
        if let Some(v) = &self.plan {
            v.update(cx, |v, _| v.set_colors(colors));
        }
        let label = self.target.session_label();
        if let Some(v) = &self.resurrected_view {
            v.update(cx, |v, _| v.set_colors(colors, label));
        }
        cx.notify();
    }

    /// Settings → Chat size, as the host reads it (the plan preview's
    /// `--chat-text`); a plan shown later starts with it.
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size == size {
            return;
        }
        self.chat_size = size;
        if let Some(v) = &self.plan {
            v.update(cx, |v, cx| v.set_chat_size(size, cx));
        }
    }

    /// The composer's seam: what the focused text field holds.
    pub fn set_field_probe(&mut self, probe: FieldProbe) {
        self.field_probe = Some(probe);
    }

    /// Tells [`PromptOverlays::render`] whether the host mounts
    /// [`PromptAskLayer`] separately at `z-40` (U21c2x).
    pub fn set_split_ask(&mut self, split: bool) {
        self.split_ask = split;
    }

    /// The chat's live ask, for [`Self::focused_field`].
    pub(super) fn set_inline(&mut self, inline: WeakEntity<InlineAsk>) {
        self.inline = Some(inline);
    }

    /// The focused text field's text, `None` when the focus isn't in one
    /// (`document.activeElement`, typing-focus.ts:30): one of the cards'
    /// fields (the live or the resurrected ask's "Other", the plan's
    /// editor, the deny feedback, an elicitation field), else what the
    /// host's [`FieldProbe`] answers.
    pub fn focused_field(&self, window: &Window, cx: &App) -> Option<String> {
        fn area(e: Option<Entity<TextareaState>>, window: &Window, cx: &App) -> Option<String> {
            let e = e?;
            e.focus_handle(cx)
                .is_focused(window)
                .then(|| e.read(cx).value().to_string())
        }
        let inline = || {
            let i = self.inline.as_ref()?.upgrade()?;
            let v = i.read(cx).view()?;
            area(v.read(cx).other_input(), window, cx)
        };
        inline()
            .or_else(|| {
                area(
                    self.resurrected_view.as_ref()?.read(cx).other_input(),
                    window,
                    cx,
                )
            })
            .or_else(|| area(self.plan.as_ref()?.read(cx).editor(), window, cx))
            .or_else(|| area(self.plan.as_ref()?.read(cx).feedback_input(), window, cx))
            .or_else(|| {
                area(
                    self.permission.as_ref()?.read(cx).feedback_input(),
                    window,
                    cx,
                )
            })
            .or_else(|| {
                let v = self.elicitation.as_ref()?.read(cx);
                v.inputs().find_map(|e| {
                    e.focus_handle(cx)
                        .is_focused(window)
                        .then(|| e.read(cx).value().to_string())
                })
            })
            .or_else(|| self.field_probe.as_ref().and_then(|p| p(window, cx)))
    }

    pub fn state(&self) -> &PromptState {
        &self.state
    }

    pub fn permission(&self) -> Option<&Entity<PermissionView>> {
        self.permission.as_ref()
    }

    pub fn elicitation(&self) -> Option<&Entity<ElicitationView>> {
        self.elicitation.as_ref()
    }

    pub fn plan(&self) -> Option<&Entity<PlanView>> {
        self.plan.as_ref()
    }

    pub fn resurrected(&self) -> Option<&Entity<AskView>> {
        self.resurrected_view.as_ref()
    }

    pub fn toast(&self) -> Option<&str> {
        self.toast.as_deref()
    }

    /// The links opened so far.
    pub fn opened(&self) -> &[String] {
        &self.opened
    }

    /// The polite live-region announcer for waiting prompts (CC 2.1.337).
    pub fn announcer(&self) -> &Entity<Announcer> {
        &self.announcer
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    /// The session came on screen or left it (`visibilitychange`, and the
    /// `sessionId` of the announcing effect, ChatSurface.tsx:2510-2545):
    /// each visit reads its waiting prompt once.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        // Its cards come up with it, as the web's do.
        self.armed.clear();
        for id in self.card_ids(cx) {
            self.arm(&id, cx);
        }
        self.count_cards(cx);
        self.waiting_tracker.reset();
        let state = PromptState::read(&*self.target);
        self.announce_waiting(&state, cx);
    }

    /// Nobody reads a hidden session's live region: it waits for the visit.
    fn announce_waiting(&mut self, state: &PromptState, cx: &mut Context<Self>) {
        if self.visible
            && let Some(ann) = self.waiting_tracker.check(state)
        {
            self.announcer
                .update(cx, |a, cx| a.announce(ann.message, cx));
        }
    }

    /// Records a pointer press while a prompt is open (`notePointerdown`,
    /// CC 2.1.327), clearing earlier typing evidence; and when it was, for
    /// the card that comes up next. Whether the cards take it.
    pub fn note_pointer_down(&mut self, cx: &mut App) -> bool {
        let now = self.now_ms(cx);
        if self.quiet_until.is_some_and(|until| now < until) {
            return false;
        }
        self.pressed_at = Some(now);
        if let Some(id) = self.typing.window() {
            self.typing
                .with(id, cx, |t, open| t.note_pointer_down(open));
        }
        true
    }

    /// A card came up: with another in its place before (`replaced`), or
    /// right after a press, it takes no click at first.
    fn quiet_at_first(&mut self, replaced: bool, cx: &App) {
        let now = self.now_ms(cx);
        let recent = |at: f64| now - at < CLICK_GRACE_MS;
        if replaced || self.pressed_at.is_some_and(recent) {
            self.quiet_until = Some(now + CLICK_GRACE_MS);
        }
    }

    fn now_ms(&self, cx: &App) -> f64 {
        self.typing.now_ms(cx)
    }

    /// What the shown cards are armed as.
    fn card_ids(&self, cx: &App) -> Vec<String> {
        let permission = self.permission.as_ref();
        let elicitation = self.elicitation.as_ref();
        permission
            .map(|v| v.read(cx).card.request_id.clone())
            .into_iter()
            .chain(elicitation.map(|v| format!("elicitation:{}", v.read(cx).card.request_id)))
            .collect()
    }

    fn count_cards(&self, cx: &App) {
        let cards = if self.visible {
            self.card_ids(cx).len()
        } else {
            0
        };
        self.typing.set_cards(cards);
    }

    fn arm(&mut self, request_id: &str, cx: &App) {
        if !self.visible {
            return;
        }
        let at = self.now_ms(cx);
        self.armed.retain(|(id, _)| id != request_id);
        self.armed.push((request_id.to_owned(), at));
    }

    fn armed_at(&self, request_id: &str) -> Option<f64> {
        self.armed
            .iter()
            .find(|(id, _)| id == request_id)
            .map(|(_, at)| *at)
    }

    fn unsubscribe(&mut self, key: &str) {
        self.subs.retain(|(k, _)| k != key);
    }

    /// Re-reads the chat and brings the cards in line with it.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let state = PromptState::read(&*self.target);
        let colors = self.colors;
        let replaced =
            self.permission.is_some() || self.elicitation.is_some() || self.plan.is_some();

        // The permission card, one per request.
        match &state.permission {
            Some(req) => {
                let card = PermissionCard::new(
                    req,
                    Some(state.permission_count),
                    state.auto_mode_available(self.target.auto_mode_disabled()),
                );
                let same = self
                    .permission
                    .as_ref()
                    .is_some_and(|v| v.read(cx).card.request_id == card.request_id);
                if same {
                    let v = self.permission.clone().expect("checked");
                    v.update(cx, |v, cx| v.refresh(card, cx));
                } else {
                    self.arm(&card.request_id, cx);
                    self.quiet_at_first(replaced, cx);
                    self.focus_decline = card.default_to_no;
                    let v = cx.new(|cx| PermissionView::new(card, colors, cx));
                    let sub = cx.subscribe(&v, |this: &mut Self, v, e: &PermissionEvent, cx| {
                        let id = v.read(cx).card.request_id.clone();
                        let PermissionEvent::Act(action) = e.clone();
                        this.on_permission(id, action);
                    });
                    self.unsubscribe("permission");
                    self.subs.push(("permission".into(), sub));
                    self.permission = Some(v);
                }
            }
            None => {
                self.permission = None;
                self.focus_decline = false;
                self.unsubscribe("permission");
            }
        }

        // The elicitation card, only while no permission card is up.
        match (
            &state.elicitation,
            elicitation_shows(state.permission.is_some(), state.elicitation.is_some()),
        ) {
            (Some(req), true) => {
                let origin = self.target.own_origin();
                let card =
                    ElicitationCard::new(req, Some(state.elicitation_count), origin.as_deref());
                let same = self
                    .elicitation
                    .as_ref()
                    .is_some_and(|v| v.read(cx).card.request_id == card.request_id);
                if same {
                    let v = self.elicitation.clone().expect("checked");
                    v.update(cx, |v, cx| v.refresh(card, cx));
                } else {
                    self.arm(&format!("elicitation:{}", card.request_id), cx);
                    self.quiet_at_first(replaced, cx);
                    let v = cx.new(|_| ElicitationView::new(card, colors));
                    let sub = cx.subscribe(&v, |this: &mut Self, v, e: &ElicitationEvent, cx| {
                        let id = v.read(cx).card.request_id.clone();
                        match e.clone() {
                            ElicitationEvent::Resolve(d) => this.resolve_elicitation(id, d),
                            ElicitationEvent::Open(url) => {
                                // Vetted http(s) already (`safe_elicitation_url`);
                                // it opens where Settings > Link target says.
                                claudius_context_menu::click_link(&url, cx);
                                this.opened.push(url);
                            }
                        }
                    });
                    self.unsubscribe("elicitation");
                    self.subs.push(("elicitation".into(), sub));
                    self.elicitation = Some(v);
                }
            }
            _ => {
                self.elicitation = None;
                self.unsubscribe("elicitation");
            }
        }

        // The plan overlay, one per request: what was edited or typed for
        // one plan isn't the next one's.
        let auto_mode_available = !self.target.auto_mode_disabled();
        match PendingPlan::from_state(&state.plan) {
            Some(plan) => match &self.plan {
                Some(v) if v.read(cx).plan.request_id == plan.request_id => {
                    v.update(cx, |v, cx| {
                        v.set_auto_mode_available(auto_mode_available, cx);
                        v.refresh(plan, cx);
                    });
                }
                _ => {
                    self.quiet_at_first(replaced, cx);
                    let size = self.chat_size;
                    let v = cx.new(|cx| {
                        let mut v = PlanView::new(plan, colors);
                        v.set_chat_size(size, cx);
                        v.set_auto_mode_available(auto_mode_available, cx);
                        v
                    });
                    let sub = cx.subscribe(&v, |this: &mut Self, v, e: &PlanEvent, cx| {
                        let PlanEvent::Resolve(r) = e.clone();
                        let id = v.read(cx).plan.request_id.clone();
                        let now = PendingPlan::from_state(&PromptState::read(&*this.target).plan);
                        if now.is_none_or(|p| p.request_id != id) {
                            this.show_toast(PLAN_SETTLED.to_owned(), cx);
                            return;
                        }
                        this.target.act(Box::new(move |s, env| {
                            s.resolve_plan_request(&id, &r.decision, env)
                        }));
                        this.show_toast(r.toast.to_owned(), cx);
                    });
                    self.unsubscribe("plan");
                    self.subs.push(("plan".into(), sub));
                    self.plan = Some(v);
                }
            },
            None => {
                self.plan = None;
                self.unsubscribe("plan");
            }
        }

        // Only the shown cards' arm times are kept.
        let live = self.card_ids(cx);
        self.armed.retain(|(id, _)| live.contains(id));
        self.count_cards(cx);

        // CC 2.1.337 — announce a waiting prompt on arrival or session change.
        self.announce_waiting(&state, cx);

        self.state = state;
        self.sync_resurrected(cx);
        cx.notify();
    }

    /// The resurrected modal shows only while no live ask is in flight; it
    /// unmounts (and loses its picks) while one is.
    fn sync_resurrected(&mut self, cx: &mut Context<Self>) {
        let shows =
            crate::ask::resurrected_shows(self.state.ask.is_some(), self.resurrected.is_some());
        if !shows {
            self.resurrected_view = None;
            self.unsubscribe("resurrected");
            return;
        }
        if self.resurrected_view.is_some() {
            return;
        }
        let r = self.resurrected.clone().expect("shows");
        let (colors, label) = (self.colors, self.target.session_label());
        let v = cx.new(|cx| {
            AskView::new(
                r.request_id.clone(),
                r.questions.clone(),
                AskMode::Modal,
                label,
                colors,
                cx,
            )
        });
        let sub = cx.subscribe(&v, |this: &mut Self, _, e: &AskEvent, cx| {
            let Some(r) = this.resurrected.take() else {
                return;
            };
            if let AskEvent::Submit(answers) = e {
                this.target
                    .send_prompt(format_ask_as_prompt(&r.questions, answers));
            }
            this.sync_resurrected(cx);
            cx.notify();
        });
        self.subs.push(("resurrected".into(), sub));
        self.resurrected_view = Some(v);
        // Mounted: its focus effect runs (once per request).
        self.focus_ask = true;
    }

    fn on_permission(&mut self, request_id: String, action: PermissionAction) {
        match action {
            PermissionAction::Resolve(d) => {
                let decision = d.to_json();
                self.target.act(Box::new(move |s, env| {
                    s.resolve_permission(&request_id, &decision, env)
                }));
            }
            PermissionAction::SwitchToAutoAndAllow => {
                self.target.act(Box::new(move |s, env| {
                    s.allow_in_auto_mode(&request_id, env)
                }));
            }
        }
    }

    fn resolve_elicitation(&mut self, request_id: String, d: ElicitationDecision) {
        let decision = d.to_json();
        self.target.act(Box::new(move |s, env| {
            s.resolve_elicitation(&request_id, &decision, env)
        }));
    }

    /// `showToast(msg)`: shown for [`TOAST_MS`]; a newer toast owns the timer.
    pub fn show_toast(&mut self, msg: String, cx: &mut Context<Self>) {
        self.toast = Some(msg);
        let timer = cx
            .background_executor()
            .timer(Duration::from_millis(TOAST_MS));
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.toast = None;
                this.toast_task = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The chat page unmounted: a reopened ask goes with it, and what was
    /// picked and typed in it (GF221). A live one stays.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if self.resurrected.take().is_some() {
            self.sync_resurrected(cx);
            cx.notify();
        }
    }

    /// A transcript ask row's "Reopen" (`onReopenAsk`); `true` when the live
    /// ask is the one asked for (the caller scrolls it into view).
    pub fn reopen_ask(&mut self, tool_use_id: &str, input: &Value, cx: &mut Context<Self>) -> bool {
        let live = self
            .state
            .ask
            .as_ref()
            .and_then(|a| a.get("toolUseId"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        match reopen_ask(live.as_deref(), tool_use_id, input) {
            Reopen::ScrollToInline => true,
            Reopen::Toast(msg) => {
                self.show_toast(msg.to_owned(), cx);
                false
            }
            Reopen::Resurrect(r) => {
                self.resurrected = Some(r);
                self.resurrected_view = None;
                self.unsubscribe("resurrected");
                self.sync_resurrected(cx);
                cx.notify();
                false
            }
        }
    }

    /// A key the window saw (the cards' `window` keydown listeners);
    /// whether a card took it.
    pub fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let plain = !(m.control || m.alt || m.platform || m.function);
        let now = self.now_ms(cx);
        let in_field = self.focused_field(window, cx).is_some();
        // CC 2.1.327 — record typing in a text field (ignoring modifiers and
        // Escape while a prompt is open) so only a post-typing Esc is held back.
        self.note_field_key(&ks.key, window, cx);
        let mut handled = false;
        // A held Escape answers the cards that were up when it went down,
        // and nothing that came since (GF347).
        if ks.key == "escape" {
            if claudius_dialog::is_repeat(event, window, cx) {
                return false;
            }
            if let Some(v) = self.plan.clone() {
                handled |= v.update(cx, |v, cx| v.escape(window, cx));
            }
            if let Some(v) = self.permission.clone() {
                let id = v.read(cx).card.request_id.clone();
                if !self.escape_is_the_fields(&id, now, window, cx) {
                    v.update(cx, |v, cx| v.resolve(Decision::Deny(None), cx));
                    handled = true;
                }
            }
            if let Some(v) = self.elicitation.clone() {
                let id = v.read(cx).card.request_id.clone();
                let armed = format!("elicitation:{id}");
                if !self.escape_is_the_fields(&armed, now, window, cx) {
                    v.update(cx, |v, cx| v.resolve(ElicitationDecision::Cancel, cx));
                    handled = true;
                }
            }
        }
        if let Some(v) = self.resurrected_view.clone() {
            let opt_count = v.read(cx).form().question().map_or(0, |q| q.options.len());
            let digit_key = ks.key_char.as_deref().unwrap_or(ks.key.as_str());
            let digit_modified = m.control || m.alt || m.platform;
            let arrow_modified = m.shift || m.alt || m.control || m.platform;
            let key = match ks.key.as_str() {
                "escape" => Some(AskKey::Escape),
                "down" if plain || in_field => Some(AskKey::Down),
                "up" if plain || in_field => Some(AskKey::Up),
                "enter" if plain && !m.shift => Some(AskKey::Enter),
                // Tab is the card's own (`AskView::tab_to_next_question`).
                _ => answer_digit_index(digit_key, digit_modified, opt_count)
                    .map(|idx| AskKey::Digit((idx + 1) as u8)),
            };
            // A held Enter answers one question, not the next one too.
            if key == Some(AskKey::Enter) && event.is_held {
                return handled || self.enter_taken;
            }
            if let Some(key) = key {
                let taken = v.update(cx, |v, cx| {
                    v.key_in_window(key, in_field, arrow_modified, window, cx)
                });
                self.enter_taken = taken && key == AskKey::Enter;
                handled |= taken;
            }
        }
        handled
    }

    /// The line over the card that is up, when its last answer failed.
    fn answer_failed(&self, c: &Colors) -> Option<gpui_kit::Div> {
        let s = &self.state;
        let up = match (&s.permission, &s.elicitation) {
            (Some(p), _) | (None, Some(p)) => p,
            _ => &s.plan,
        };
        super::style::answer_failed(up, c)
    }

    /// `isTypingInField(document.activeElement)`: the mid-draft guard
    /// (CC 2.1.299) on a card's own focus.
    fn typing(&self, window: &Window, cx: &App) -> bool {
        crate::arm::is_typing_in_field(self.focused_field(window, cx).as_deref())
    }
}

impl Render for PromptOverlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.typing.set_window(window.window_handle().window_id());
        // `defaultToNo`: the decline takes focus once, unless the user is
        // typing in a field.
        if self.focus_decline {
            self.focus_decline = false;
            if let Some(v) = &self.permission {
                let typing = self.typing(window, cx);
                let (go, handle) = {
                    let v = v.read(cx);
                    (focuses_decline(&v.card, typing), v.decline.clone())
                };
                if go {
                    window.focus(&handle, cx);
                }
            }
        }
        // The resurrected modal's first option takes focus once per
        // request, "so the keyboard shortcuts and a paste have an anchor
        // inside the card", unless the user is typing in a field
        // (AskUserQuestionPrompt.tsx:253).
        if !self.split_ask && self.focus_ask {
            self.focus_ask = false;
            if let Some(v) = &self.resurrected_view
                && !self.typing(window, cx)
            {
                v.update(cx, |v, cx| v.focus_highlighted_option(window, cx));
            }
        }
        let has_modal = self.permission.is_some() || self.elicitation.is_some();
        if has_modal && window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let c = self.colors;
        // The window's own capture listener: a press on a card, whose
        // backdrop keeps the pointer from what's under it, counts too.
        let presses = press_guard(cx.entity().downgrade(), |this, cx| {
            !this.note_pointer_down(cx)
        });
        let mut root = div().debug_selector(|| "prompt-overlays".into());
        if !self.split_ask {
            // Before the focused option's own release listener: see
            // `enter_taken`.
            root = root.capture_key_up(cx.listener(|this, e: &KeyUpEvent, window, _| {
                if std::mem::take(&mut this.enter_taken) && e.keystroke.key == "enter" {
                    window.prevent_default();
                }
            }));
        }
        if has_modal {
            root = root.track_focus(&self.focus);
        }
        root.absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(presses)
            .child(self.announcer.clone())
            .children(self.plan.clone())
            .children(self.permission.clone())
            .children(self.elicitation.clone())
            .children(self.answer_failed(&c).map(|line| {
                div()
                    .absolute()
                    .top(px(16.))
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(line.w_auto().max_w(px(640.)).mx(px(16.)).shadow_2xl())
            }))
            .children(
                (!self.split_ask)
                    .then(|| self.resurrected_view.clone())
                    .flatten(),
            )
            .children(self.toast.clone().map(|t| {
                div()
                    .absolute()
                    .bottom(px(96.))
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .debug_selector(|| "chat-toast".into())
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(h(c.panel))
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(h(c.foreground))
                            .shadow_2xl()
                            .child(t),
                    )
            }))
    }
}

/// The `z-40` resurrected ask layer (`AskUserQuestionPrompt.tsx:332`),
/// split from [`PromptOverlays`] so the host can place it before
/// `PaneLabelsOverlay` (`z-40`, mounted last in `app/layout.tsx:149`)
/// while keeping the `z-50` prompt cards above it (U21c2x).
pub struct PromptAskLayer {
    overlays: Entity<PromptOverlays>,
    _sub: Subscription,
}

impl PromptAskLayer {
    pub fn new(overlays: Entity<PromptOverlays>, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&overlays, |_, _, cx| cx.notify());
        PromptAskLayer { overlays, _sub }
    }
}

impl Render for PromptAskLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ask = self.overlays.update(cx, |o, cx| {
            if o.focus_ask {
                o.focus_ask = false;
                if let Some(v) = &o.resurrected_view
                    && !o.typing(window, cx)
                {
                    v.update(cx, |v, cx| v.focus_highlighted_option(window, cx));
                }
            }
            o.resurrected_view.clone()
        });
        let Some(ask) = ask else {
            return div().into_any_element();
        };
        let overlays = self.overlays.clone();
        div()
            .debug_selector(|| "prompt-ask-overlay".into())
            // Before the focused option's own release listener: see
            // `PromptOverlays::enter_taken`.
            .capture_key_up(move |e: &KeyUpEvent, window, cx| {
                let taken = overlays.update(cx, |o, _| std::mem::take(&mut o.enter_taken));
                if taken && e.keystroke.key == "enter" {
                    window.prevent_default();
                }
            })
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(ask)
            .into_any_element()
    }
}

/// The live ask at the end of the transcript (MessageList's
/// `pendingAsk`), one card per request: the host draws it as the
/// transcript list's last item (`TranscriptView::set_tail`, T07b2b).
pub struct InlineAsk {
    target: Arc<dyn PromptTarget>,
    colors: Colors,
    chat_size: ChatSize,
    view: Option<Entity<AskView>>,
    /// The ask shown, once an answer to it failed.
    failed: Option<Value>,
    _sub: Option<Subscription>,
    _listen: Task<()>,
}

impl InlineAsk {
    pub fn new(target: Arc<dyn PromptTarget>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let listen = listen(&target, cx, Self::sync);
        let mut this = InlineAsk {
            target,
            colors: Colors::of(theme),
            chat_size: ChatSize::default(),
            view: None,
            failed: None,
            _sub: None,
            _listen: listen,
        };
        this.sync(cx);
        this
    }

    pub fn view(&self) -> Option<&Entity<AskView>> {
        self.view.as_ref()
    }

    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings → Chat size, as the host reads it (the inline ask's
    /// `--chat-col`); an ask shown later starts with it.
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size == size {
            return;
        }
        self.chat_size = size;
        if let Some(v) = &self.view {
            v.update(cx, |v, cx| v.set_chat_size(size, cx));
        }
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let (colors, label) = (Colors::of(theme), self.target.session_label());
        // The host says it at each of its draws.
        let same = colors == self.colors
            && self
                .view
                .as_ref()
                .is_none_or(|v| v.read(cx).session_label == label);
        if same {
            return;
        }
        self.colors = colors;
        if let Some(v) = &self.view {
            v.update(cx, |v, _| v.set_colors(colors, label));
        }
        cx.notify();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let state = PromptState::read(&*self.target);
        let Some(ask) = state.ask else {
            self.view = None;
            self._sub = None;
            cx.notify();
            return;
        };
        let failed = ask.get(claudius_client::prompts::ANSWER_FAILED).is_some();
        self.failed = failed.then(|| ask.clone());
        cx.notify();
        let id = ask
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if self
            .view
            .as_ref()
            .is_some_and(|v| v.read(cx).request_id() == id)
        {
            return;
        }
        let questions = questions_of(ask.get("questions"));
        if questions.is_empty() {
            self.view = None;
            self._sub = None;
            cx.notify();
            return;
        }
        let (colors, label, size) = (self.colors, self.target.session_label(), self.chat_size);
        let v = cx.new(|cx| {
            let mut v = AskView::new(id, questions, AskMode::Inline, label, colors, cx);
            v.set_chat_size(size, cx);
            v
        });
        let sub = cx.subscribe(&v, |this: &mut Self, v, e: &AskEvent, cx| {
            let id = v.read(cx).request_id().to_owned();
            let answers = match e {
                AskEvent::Submit(a) => answers_json(a),
                // Cancel = decline-but-graceful: empty answers.
                AskEvent::Cancel | AskEvent::Dismiss => json!([]),
            };
            this.target.act(Box::new(move |s, env| {
                s.submit_ask_answer(&id, &answers, env)
            }));
            let _ = cx;
        });
        self.view = Some(v);
        self._sub = Some(sub);
        cx.notify();
    }
}

impl Render for InlineAsk {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The transcript's last item (T07b2b). MessageList's `space-y-4`
        // leaves 16 px over it (the row above keeps 8: the rows split the
        // gap) and 16 under it before `endRef`, over the list's `py-6`.
        // The card's wrapper has 8 over it and 12 under it, so: 8 more
        // over, 4 more under. Nothing while no ask waits.
        let Some(view) = self.view.clone() else {
            return div().w_full();
        };
        div()
            .w_full()
            .pt(px(8.))
            .pb(px(4.))
            .children(self.failed.clone().and_then(|ask| {
                let line = super::style::answer_failed(&ask, &self.colors)?;
                Some(line.mb(px(8.)))
            }))
            .child(view)
    }
}

/// The docked non-blocking auto-mode permission card above the composer
/// (`pendingNonBlockingPermission`, CC 2.1.347): never takes focus, never
/// binds Escape, and never blocks modal elicitation or message dispatch.
pub struct DockedPermission {
    target: Arc<dyn PromptTarget>,
    colors: Colors,
    chat_size: ChatSize,
    view: Option<Entity<PermissionView>>,
    /// The request shown.
    request: Value,
    /// Until when it takes no press ([`CLICK_GRACE_MS`]): it came up in
    /// another's place.
    quiet_until: Option<Instant>,
    _sub: Option<Subscription>,
    _listen: Task<()>,
}

impl DockedPermission {
    pub fn new(target: Arc<dyn PromptTarget>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let listen = listen(&target, cx, Self::sync);
        let mut this = DockedPermission {
            target,
            colors: Colors::of(theme),
            chat_size: ChatSize::default(),
            view: None,
            request: Value::Null,
            quiet_until: None,
            _sub: None,
            _listen: listen,
        };
        this.sync(cx);
        this
    }

    pub fn view(&self) -> Option<&Entity<PermissionView>> {
        self.view.as_ref()
    }

    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
            cx.notify();
        }
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        self.colors = Colors::of(theme);
        let colors = self.colors;
        if let Some(v) = &self.view {
            v.update(cx, |v, _| v.set_colors(colors));
        }
        cx.notify();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let state = PromptState::read(&*self.target);
        let Some(ref req) = state.non_blocking_permission else {
            self.view = None;
            self._sub = None;
            cx.notify();
            return;
        };
        self.request = req.clone();
        let card = PermissionCard::new(
            req,
            None,
            state.auto_mode_available(self.target.auto_mode_disabled()),
        );
        let same = self
            .view
            .as_ref()
            .is_some_and(|v| v.read(cx).card.request_id == card.request_id);
        if same {
            let v = self.view.clone().expect("checked");
            v.update(cx, |v, cx| v.refresh(card, cx));
            return;
        }
        if self.view.is_some() {
            let grace = Duration::from_millis(CLICK_GRACE_MS as u64);
            self.quiet_until = Some(cx.background_executor().now() + grace);
        }
        let colors = self.colors;
        let v = cx.new(|cx| PermissionView::new(card, colors, cx));
        let sub = cx.subscribe(&v, |this: &mut Self, v, e: &PermissionEvent, cx| {
            let id = v.read(cx).card.request_id.clone();
            let PermissionEvent::Act(PermissionAction::Resolve(d)) = e.clone() else {
                return;
            };
            let decision = d.to_json();
            this.target.act(Box::new(move |s, env| {
                s.resolve_permission(&id, &decision, env)
            }));
        });
        self.view = Some(v);
        self._sub = Some(sub);
        cx.notify();
    }
}

impl Render for DockedPermission {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.view.clone() else {
            return div();
        };
        let guard = press_guard(cx.entity().downgrade(), |this: &mut Self, cx| {
            let now = cx.background_executor().now();
            this.quiet_until.is_some_and(|until| now < until)
        });
        let (col, _) = density::chat_column(window.viewport_size().width, self.chat_size);
        div()
            .debug_selector(|| "permission-nonblocking-dock".into())
            .relative()
            .child(guard)
            .w_full()
            .px(px(16.))
            .mb(px(8.))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(col)
                    .children(
                        super::style::answer_failed(&self.request, &self.colors)
                            .map(|line| line.mb(px(8.))),
                    )
                    .child(view),
            )
    }
}
