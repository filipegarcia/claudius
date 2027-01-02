//! [`GoalBannerView`]: `GoalBanner` on screen, as `ChatSurface` mounts it
//! (`embedded`, ChatSurface.tsx:3413): a row of the session header, whose
//! panel (`border-b border-[var(--border)] bg-[var(--panel-2)]/40`,
//! :3390, the host's `session_header_el`) owns the frame. Embedded, the
//! banner draws none of its own (GoalBanner.tsx:106, :164, :207 apply
//! theirs only `!embedded`, and nothing mounts it standalone): only its
//! row, centered in the chat column, `px-4 text-xs pt-0.5 pb-2`.
//!
//! It reads the bound session's goal from its [`RailTarget`] and keeps
//! the banner's own state: editing (the inline editor), and the hidden
//! setting (`useGoalBannerHidden`, `claudius.goalBannerHidden`, handed in
//! and reported back as [`RailEvent::Pref`]). Submitting runs
//! `handleGoalSubmit` (ChatSurface.tsx:2709) through `startGoal` (:1705,
//! CC 2.1.354): `setGoal(text)`, awaited, then `send(text, { fromGoal:
//! true })` to the session it started on, sent even when the goal failed
//! (whose toast, like "No active session", is [`RailEvent::Toast`]).
//!
//! The editor is the chat's message box ([`ComposerView::for_goal`], as the
//! React one is its `PromptInput`): pictures, `@` files and several lines,
//! no commands. The session header's title row (`RecapBanner`, its "show the goal" affordance) is
//! the host's (`session_header_el`, above this row in the same panel).

use std::sync::{Arc, Mutex};

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_chat::source::TranscriptChange;
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_composer::dispatch::helpers::{GoalSubmitPlan, plan_goal_submit};
use claudius_composer::{ComposerEvent, ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_theme::chat::{ChatSize, chat_column_with};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, Subscription, Task, Window,
    div, px,
};
use serde_json::Value;

use crate::goal::{self, Banner, GOAL_HIDDEN_KEY};
use crate::look::Paint;
use crate::paint::{Colors, icon, step, step_a, tip, upper};
use crate::target::RailTarget;
use crate::view::RailEvent;

/// The goal editor's half of the chat: what the box reads and fetches, off
/// the banner's [`RailTarget`]. What it sends is the banner's.
struct EditorTarget {
    target: Arc<dyn RailTarget>,
    changes: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
}

impl EditorTarget {
    /// The chat changed.
    fn changed(&self, session: &str) {
        self.changes.lock().unwrap().retain(|tx| {
            tx.unbounded_send(TranscriptChange {
                session_id: session.to_owned(),
            })
            .is_ok()
        });
    }
}

impl ComposerTarget for EditorTarget {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let mut found = false;
        self.target.read(&mut |s: &ChatState| {
            if s.session_id.as_deref() == Some(session_id) {
                found = true;
                f(s);
            }
        });
        found
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.changes.lock().unwrap().push(tx);
        rx
    }

    fn call(&self, _: &str, _: SessionCall) -> oneshot::Receiver<Value> {
        oneshot::channel().1
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.target.fetch(req)
    }
}

/// The goal row of one chat's session header.
pub struct GoalBannerView {
    target: Arc<dyn RailTarget>,
    theme: ThemeName,
    /// Settings → Chat size: the banner's rows sit in the chat column.
    chat_size: ChatSize,
    hidden: bool,
    editing: bool,
    /// The session the open editor writes to: the bound one when it opened
    /// (GF193).
    editing_for: Option<String>,
    editor: Option<Entity<ComposerView>>,
    editor_target: Arc<EditorTarget>,
    _editor_sub: Option<Subscription>,
    /// The banner as it draws (`None`: no bound session).
    banner: Option<Banner>,
    submit: Option<Task<()>>,
    renders: usize,
    _listen: Task<()>,
}

impl EventEmitter<RailEvent> for GoalBannerView {}

impl GoalBannerView {
    /// Over `target`, with `claudius.goalBannerHidden`'s stored value.
    pub fn new(
        target: Arc<dyn RailTarget>,
        theme: ThemeName,
        hidden_pref: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut changes = target.changes();
        let listen = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        let mut view = GoalBannerView {
            editor_target: Arc::new(EditorTarget {
                target: target.clone(),
                changes: Mutex::default(),
            }),
            target,
            theme,
            chat_size: ChatSize::default(),
            hidden: goal::goal_hidden(hidden_pref),
            editing: false,
            editing_for: None,
            editor: None,
            _editor_sub: None,
            banner: None,
            submit: None,
            renders: 0,
            _listen: listen,
        };
        view.refresh(cx);
        view
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            if let Some(e) = &self.editor {
                e.update(cx, |e, cx| e.set_theme(theme, cx));
            }
            cx.notify();
        }
    }

    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings → Chat size: the rows' `max-w-[var(--chat-col)]`
    /// (GoalBanner.tsx:117, :168, :215). Their text is `text-xs` at every
    /// size.
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
            if let Some(e) = &self.editor {
                e.update(cx, |e, cx| e.set_chat_size(size, cx));
            }
            cx.notify();
        }
    }

    /// The banner as it draws (`None`: no bound session).
    pub fn banner(&self) -> Option<&Banner> {
        self.banner.as_ref()
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    /// The editor, while editing.
    pub fn editor(&self) -> Option<&Entity<ComposerView>> {
        self.editor.as_ref().filter(|_| self.editing)
    }

    /// The editor's text, while editing.
    pub fn draft(&self, cx: &gpui_kit::App) -> Option<String> {
        self.editor
            .as_ref()
            .filter(|_| self.editing)
            .map(|e| e.read(cx).model().value().to_owned())
    }

    /// `setHidden(next)`: the × hides the empty prompt; Settings (or the
    /// title row) shows it again. `removeItem` is a `"0"` on the event (the
    /// host's store removes the key).
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        cx.emit(RailEvent::Pref {
            key: GOAL_HIDDEN_KEY.into(),
            value: if hidden { "1" } else { "0" }.into(),
        });
        self.refresh(cx);
    }

    /// The stored choice changed elsewhere.
    pub fn sync_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hidden != hidden {
            self.hidden = hidden;
            self.refresh(cx);
        }
    }

    /// "Set a session goal", the pencil, and `/goal` with no argument
    /// (`openEditNonce`): the editor over the goal's text, focused.
    pub fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut prefill = String::new();
        self.target.read(&mut |s: &ChatState| {
            if let Banner::Editor { prefill: p } = goal::banner(s.goal.as_ref(), true, false) {
                prefill = p;
            }
        });
        let Some(session) = bound_session(self.target.as_ref()) else {
            return;
        };
        let (target, theme, size) = (self.editor_target.clone(), self.theme, self.chat_size);
        let for_session = session.clone();
        let editor = cx.new(|cx| {
            let mut e = ComposerView::for_goal(target, &for_session, &prefill, theme, window, cx);
            e.set_chat_size(size, cx);
            e
        });
        let sub = cx.subscribe(
            &editor,
            |this: &mut Self, _, ev: &ComposerEvent, cx| match ev.clone() {
                ComposerEvent::Submit { text, images } => this.start(&text, images, cx),
                ComposerEvent::Interrupt => {
                    this.target.act(Box::new(|s, env| s.interrupt(env)));
                }
                ComposerEvent::Host(_) | ComposerEvent::Store(_) => {}
            },
        );
        editor.read(cx).focus_handle(cx).focus(window, cx);
        self._editor_sub = Some(sub);
        self.editor = Some(editor);
        self.editing = true;
        self.editing_for = Some(session);
        self.refresh(cx);
    }

    /// Types into the editor (tests).
    pub fn set_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &self.editor {
            let t = text.to_owned();
            e.update(cx, |e, cx| e.inject(&t, window, cx));
        }
    }

    /// The editor's × and Escape.
    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing {
            self.drop_editor();
            self.refresh(cx);
        }
    }

    /// The session header unmounted (another page, workspace or session):
    /// the editor goes, and what was typed with it (GF193).
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.drop_editor();
        self.refresh(cx);
        cx.notify();
    }

    fn drop_editor(&mut self) {
        self.editing = false;
        self.editing_for = None;
        self.editor = None;
        self._editor_sub = None;
    }

    /// What the editor holds, sent ([`Self::start`]).
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone().filter(|_| self.editing) else {
            return;
        };
        let (text, images) = {
            let m = editor.read(cx).model();
            (m.value().to_owned(), m.images().to_vec())
        };
        self.start(&text, images, cx);
    }

    /// `handleGoalSubmit(text, images)`: a blank goal sends nothing
    /// (`planGoalSubmit`'s `"none"`); else the editor closes. Pictures alone
    /// are sent and leave the goal as it is; with a text, `startGoal(goal,
    /// text, images, { sendIfGoalFails: true })`, the goal without the
    /// pictures' tokens.
    fn start(&mut self, text: &str, images: Vec<AttachedImage>, cx: &mut Context<Self>) {
        // The chat moved on before its change arrived here: the goal isn't
        // for this session.
        if self.editing && bound_session(self.target.as_ref()) != self.editing_for {
            self.leave(cx);
            return;
        }
        let plan = plan_goal_submit(text, images.len());
        let text = claudius_agent::js::trim(text).to_owned();
        let goal = match plan {
            GoalSubmitPlan::None => return,
            GoalSubmitPlan::SendOnly => {
                self.drop_editor();
                drop(self.target.send(text, images, SendOpts::default()));
                self.refresh(cx);
                return;
            }
            GoalSubmitPlan::SetGoal { goal_text } => goal_text,
        };
        self.drop_editor();
        let target = self.target.clone();
        let Some(started_on) = bound_session(target.as_ref()) else {
            cx.emit(RailEvent::Toast("No active session".into()));
            self.refresh(cx);
            return;
        };
        let opts = SendOpts {
            from_goal: true,
            ..SendOpts::default()
        };
        if let Some(rx) =
            target.start_goal(goal.clone(), text.clone(), images.clone(), opts.clone())
        {
            self.submit = Some(cx.spawn(async move |this, cx| {
                let Ok(r) = rx.await else { return };
                if let Err(e) = crate::target::outcome(Some(&r)) {
                    let toast = RailEvent::Toast(format!("Goal failed: {e}"));
                    this.update(cx, |_, cx| cx.emit(toast)).ok();
                }
            }));
            self.refresh(cx);
            return;
        }
        let rx = target.set_goal(goal);
        self.submit = Some(cx.spawn(async move |this, cx| {
            // `await session.setGoal(goalText)`; a rejected one throws out
            // of `startGoal` (nothing is sent).
            let Ok(r) = rx.await else { return };
            if let Err(e) = crate::target::outcome(Some(&r)) {
                let toast = RailEvent::Toast(format!("Goal failed: {e}"));
                if this.update(cx, |_, cx| cx.emit(toast)).is_err() {
                    return;
                }
            }
            // `send`'s `expectSessionId`: not to a session bound since.
            if bound_session(target.as_ref()).as_deref() != Some(started_on.as_str()) {
                return;
            }
            drop(target.send(text, images, opts));
        }));
        self.refresh(cx);
    }

    /// The ×: `onClear` (`session.clearGoal`).
    pub fn clear(&mut self) {
        self.target.act(Box::new(|s, env| s.clear_goal(env)));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.editing && bound_session(self.target.as_ref()) != self.editing_for {
            self.drop_editor();
        }
        if let Some(session) = &self.editing_for {
            self.editor_target.changed(session);
        }
        let (editing, hidden) = (self.editing, self.hidden);
        let mut next = None;
        self.target.read(&mut |s: &ChatState| {
            if s.session_id.as_deref().is_some_and(|x| !x.is_empty()) {
                next = Some(goal::banner(s.goal.as_ref(), editing, hidden));
            }
        });
        if next != self.banner {
            self.banner = next;
            cx.notify();
        }
    }
}

impl Render for GoalBannerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let c = Colors::of(self.theme);
        let Some(b) = self.banner.clone().filter(|b| *b != Banner::Hidden) else {
            return div().into_any_element();
        };
        let (col, _) = chat_column_with(
            f64::from(f32::from(window.viewport_size().width)),
            self.chat_size,
        );
        let row = match b {
            Banner::Hidden => unreachable!("filtered"),
            Banner::Editor { .. } => editor(self, &c, cx),
            Banner::Empty => empty(&c, cx),
            Banner::Goal {
                text,
                achieved,
                limit_reached,
                summary,
                edit_label,
            } => goal_row(
                &text,
                achieved,
                limit_reached,
                summary.as_deref(),
                edit_label,
                &c,
                cx,
            ),
        };
        // No frame: the session header's panel draws the border and the
        // background around the title row and this one.
        div()
            .flex_none()
            .w_full()
            .child(
                div()
                    .debug_selector(|| "session-header-column".into())
                    .mx_auto()
                    .w_full()
                    .max_w(px(col as f32))
                    .child(row),
            )
            .into_any_element()
    }
}

fn editor(this: &GoalBannerView, c: &Colors, cx: &mut Context<GoalBannerView>) -> AnyElement {
    let Some(input) = this.editor.clone() else {
        return div().into_any_element();
    };
    div()
        .debug_selector(|| "goal-banner-editor".into())
        .px(px(8.))
        .pt(px(2.))
        .pb(px(4.))
        // After the box: an open menu takes its Escape (GoalBanner.tsx:110).
        .on_key_down(cx.listener(|this, ev: &gpui_kit::KeyDownEvent, _, cx| {
            if ev.keystroke.key == "escape" {
                cx.stop_propagation();
                this.cancel_edit(cx);
            }
        }))
        .child(
            div()
                .mb(px(4.))
                .flex()
                .items_center()
                .justify_between()
                .px(px(8.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(c.muted())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(icon("Target", 12., c.accent()))
                        .child(upper(goal::EDITOR_HEADER)),
                )
                .child(
                    div()
                        .id("goal-banner-cancel")
                        .debug_selector(|| "goal-banner-cancel".into())
                        .rounded(px(4.))
                        .p(px(2.))
                        .pressable(Role::Button, "Cancel", c.accent)
                        .children(icon("X", 12., c.muted()))
                        .tooltip(tip("Cancel (Esc)"))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_edit(cx)))
                        .a11y(),
                ),
        )
        .child(input)
        .into_any_element()
}

fn empty(c: &Colors, cx: &mut Context<GoalBannerView>) -> AnyElement {
    div()
        .debug_selector(|| "goal-banner-empty".into())
        .flex()
        .items_center()
        .px(px(16.))
        .pt(px(2.))
        .pb(px(8.))
        .text_size(px(12.))
        .line_height(px(16.))
        .child(
            div()
                .id("goal-banner-set")
                .debug_selector(|| "goal-banner-set".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(4.))
                .text_color(c.muted())
                .hover(|d| d.text_color(c.fg()))
                .pressable(Role::Button, goal::SET_LABEL, c.accent)
                .children(icon("Target", 14., c.muted()))
                .child(goal::SET_LABEL)
                .tooltip(tip(goal::SET_TITLE))
                .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx)))
                .a11y(),
        )
        .child(
            div()
                .id("goal-banner-hide")
                .debug_selector(|| "goal-banner-hide".into())
                .ml_auto()
                .rounded(px(4.))
                .p(px(4.))
                .opacity(0.6)
                .hover(|d| d.opacity(1.).bg(c.panel()))
                .pressable(Role::Button, goal::HIDE_TITLE, c.accent)
                .children(icon("X", 12., c.muted()))
                .tooltip(tip(goal::HIDE_TITLE))
                .on_click(cx.listener(|this, _, _, cx| this.set_hidden(true, cx)))
                .a11y(),
        )
        .into_any_element()
}

/// The bound session (`session.sessionId`, a non-empty one).
fn bound_session(target: &dyn RailTarget) -> Option<String> {
    let mut id = None;
    target.read(&mut |s: &ChatState| {
        id = s.session_id.clone().filter(|x| !x.is_empty());
    });
    id
}

#[allow(clippy::too_many_arguments)]
fn goal_row(
    text: &str,
    achieved: bool,
    limit_reached: bool,
    summary: Option<&str>,
    edit_label: &'static str,
    c: &Colors,
    cx: &mut Context<GoalBannerView>,
) -> AnyElement {
    let mark = if achieved {
        div()
            .mt(px(2.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(14.))
            .rounded_full()
            .bg(step_a("emerald-500", 20.))
            .children(icon("Check", 10., step("emerald-300")))
    } else if limit_reached {
        // `<Hourglass className="mt-0.5 h-3.5 w-3.5 shrink-0
        // text-[var(--muted)]" />` (CC 2.1.354).
        div()
            .debug_selector(|| "goal-banner-hourglass".into())
            .mt(px(2.))
            .flex_none()
            .children(icon("Hourglass", 14., c.muted()))
    } else {
        div()
            .mt(px(2.))
            .flex_none()
            .children(icon("Target", 14., c.accent()))
    };
    let action = |name: &'static str, glyph: &'static str, title: &'static str| {
        div()
            .id(name)
            .debug_selector(move || name.into())
            .rounded(px(4.))
            .p(px(4.))
            .hover(|d| d.bg(c.panel()))
            .children(icon(glyph, 12., c.muted()))
            .tooltip(tip(title))
    };
    div()
        .debug_selector(|| "goal-banner".into())
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(16.))
        .pt(px(2.))
        .pb(px(8.))
        .text_size(px(12.))
        .line_height(px(16.))
        .child(mark)
        .child(
            div()
                .flex()
                .min_w_0()
                .flex_1()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .debug_selector(|| "goal-banner-text".into())
                                .min_w_0()
                                .truncate()
                                .text_color(c.at(Paint::Foreground, 90.))
                                // `line-through decoration-emerald-400/40`.
                                .when(achieved, |mut d| {
                                    d.text_style().strikethrough = Some(StrikethroughStyle {
                                        thickness: px(1.),
                                        color: Some(step_a("emerald-400", 40.)),
                                    });
                                    d
                                })
                                .child(text.to_owned()),
                        )
                        .when(achieved, |d| {
                            // `flex shrink-0 items-center gap-1 text-[10px]
                            // font-semibold uppercase tracking-wide`: the
                            // letters 0.25 px apart, on the 13.33 px line
                            // `text-xs`'s unitless `calc(1 / 0.75)` gives
                            // 10 px (T07b2a1b).
                            d.child(
                                div()
                                    .debug_selector(|| "goal-banner-achieved".into())
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(10.))
                                    .line_height(px(10. * 4. / 3.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(step("emerald-300"))
                                    .children(icon("Sparkles", 12., step("emerald-300")))
                                    .child(tracked("GOAL ACHIEVED", TRACKING_WIDE)),
                            )
                        })
                        .when(limit_reached, |d| {
                            // `shrink-0 text-[10px] font-semibold uppercase
                            // tracking-wide text-[var(--muted)]` (CC
                            // 2.1.354), on the badge's 13.33 px line.
                            d.child(
                                div()
                                    .debug_selector(|| "goal-banner-limit".into())
                                    .flex_none()
                                    .text_size(px(10.))
                                    .line_height(px(10. * 4. / 3.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.muted())
                                    .child(tracked(upper(goal::LIMIT_LABEL), TRACKING_WIDE)),
                            )
                        }),
                )
                .children(summary.map(|s| {
                    div()
                        .debug_selector(|| "goal-banner-summary".into())
                        .text_size(px(11.))
                        // `text-[11px]` keeps `text-xs`'s unitless leading
                        // (`calc(1 / 0.75)`): 11 x 4/3.
                        .line_height(px(11. * 4. / 3.))
                        .italic()
                        .text_color(c.muted())
                        .child(s.to_owned())
                })),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .child(
                    action("goal-banner-edit", "Pencil", edit_label)
                        .pressable(Role::Button, edit_label, c.accent)
                        .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx)))
                        .a11y(),
                )
                .child(
                    action("goal-banner-clear", "X", "Clear goal")
                        .pressable(Role::Button, "Clear goal", c.accent)
                        .on_click(cx.listener(|this, _, _, _| this.clear()))
                        .a11y(),
                ),
        )
        .into_any_element()
}
