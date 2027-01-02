//! The plan approval on screen: `PlanOverlay.tsx` (the review panel and
//! its minimized pill) and `PlanModeBanner.tsx`.

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, scroll, tab_leaves};
use claudius_chat::prepass::{Prepared, is_markdown_too_deep, prepare};
use claudius_chat::view::{TOO_COSTLY_NOTE, TOO_DEEP_NOTE};
use claudius_context_menu::MenuKeys as _;
use gpui_kit::Focusable as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, DragMoveEvent, Edges, Entity, EventEmitter, FocusHandle, Font,
    FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Render, Role, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, TextLayout, TextRun,
    Window, deferred, div, font, point, px, relative,
};

use super::feedback;
use super::style::{
    Colors, Look, PAGE_LEADING, PANEL_RADIUS, TEXT_SM_LINE, a, caps, clickable, clipped_fill, h,
    header_button, icon, icon_button, panel, pill, said, step, tint, titled,
};
use std::sync::Arc;

use claudius_gpui_theme::resize::{self, ResizeY};
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use claudius_gpui_theme::{ThemeName, density, fonts};
use claudius_theme::chat::ChatSize;
use gpui_kit::Task;

use crate::plan::{
    PLAN_EXIT_MODE, PendingPlan, PlanForm, PlanResolution, route_typing_to_feedback,
};
use crate::target::{PromptState, PromptTarget};

/// What the overlay asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanEvent {
    Resolve(PlanResolution),
}

/// The overlay over one pending plan: the host makes a new one for the next
/// request.
pub struct PlanView {
    pub(crate) plan: PendingPlan,
    pub(crate) form: PlanForm,
    colors: Colors,
    /// CC 2.1.328 — offer "Accept & use auto mode" unless `disableAutoMode`.
    auto_mode_available: bool,
    /// Settings → Chat size: the preview's text is `--chat-text`.
    chat_size: ChatSize,
    editor: Option<Entity<TextareaState>>,
    /// CC 2.1.341 — inline feedback textarea (`Tell Claude what to change`).
    feedback: Option<Entity<TextareaState>>,
    /// Focus stop for the markdown preview region (Shift-F10 / VO-Shift-M, U22h2).
    preview_focus: Option<FocusHandle>,
    /// "Minimize", the panel's first control (made on first render).
    first_control: Option<FocusHandle>,
    preview_pictures: claudius_chat::markdown::DocumentPictures,
    /// The preview's parsed draft (made on first render). Held here, not
    /// keyed in the window as `TextView::markdown` keeps it, so the view
    /// reads whether markdown-rs failed on the draft (I45b).
    preview_text: Option<Entity<TextViewState>>,
    /// The draft last prepared for the preview, and `<Markdown>`'s checks
    /// and pre-passes over it.
    prepared: Option<(String, Prepared)>,
    /// The nodes of the draft a screen reader reads, made while one is
    /// connected ([`Self::preview_nodes`]).
    preview_nodes: Option<(String, Arc<claudius_a11y::Plan>)>,
    /// The editor's `resize-y` height: the inline `height` the browser's
    /// resizer last set (none until a drag: the textarea's own).
    editor_height: Option<f32>,
    /// The resizer's press in flight: the pointer's y and the editor's
    /// drawn height then.
    editor_press: Option<(f32, f32)>,
    /// The scroll box under the header (`overflow-auto`, Overlay.tsx:188).
    body_scroll: ScrollHandle,
    /// The note's text as last drawn (the tests read its lines).
    note_layout: Option<TextLayout>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PlanEvent> for PlanView {}

impl PlanView {
    /// The preview's line height (`leading-7 2xl:leading-8`,
    /// PlanOverlay.tsx:98): 28 px, and 32 px from a 1536 px window.
    pub const LEADING: f32 = 28.;
    pub const LEADING_2XL: f32 = 32.;
    /// The preview's greatest height, as a share of the window's
    /// (`max-h-[70vh]`, PlanOverlay.tsx:98).
    pub const PREVIEW_MAX_VH: f32 = 0.7;
    /// The editor's least and greatest height, as shares of the window's
    /// (`min-h-[55vh] max-h-[70vh]`, PlanOverlay.tsx:91; the textarea's
    /// border box, its `py-4` inside).
    pub const EDITOR_MIN_VH: f32 = 0.55;
    pub const EDITOR_MAX_VH: f32 = 0.7;
    /// The panel's greatest height (`maxHeightVh={88}`, PlanOverlay.tsx:61;
    /// Overlay.tsx:149).
    pub const PANEL_MAX_VH: f32 = 0.88;
    /// `MarkdownErrorBoundary`'s note (Markdown.tsx:431) under a draft
    /// markdown-rs failed on, as the transcript shows it
    /// (`claudius_chat::markdown::UNFORMATTABLE_NOTE`, I45b).
    pub const UNFORMATTABLE_NOTE: &str = "Shown as plain text: this message couldn't be formatted.";
    /// The layer's top padding (`pt-[8vh]`, Overlay.tsx:137).
    pub const TOP_VH: f32 = 0.08;
    /// The editor's text inset from the box's edges (`px-4 py-4`,
    /// PlanOverlay.tsx:91; the textarea has no border).
    pub const EDITOR_INSET: f32 = 16.;
    /// The editor's text: `font-mono text-xs leading-relaxed`
    /// (PlanOverlay.tsx:91), 12 px at 1.625, 19.5 px lines.
    pub const EDITOR_TEXT: f32 = 12.;
    pub const EDITOR_LEADING: f32 = 1.625;

    /// The editor's background (PlanOverlay.tsx:91): `bg-[var(--panel)]`,
    /// `focus:bg-[var(--panel-2)]` while the textarea has the focus.
    pub fn editor_background(c: &Colors, focused: bool) -> Hsla {
        h(if focused { c.panel_2 } else { c.panel })
    }

    /// Whether the editor's textarea has the focus (`:focus`).
    pub fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| e.focus_handle(cx).is_focused(window))
    }

    /// The note's text as last drawn: its lines, for the tests.
    pub fn note_layout(&self) -> Option<TextLayout> {
        self.note_layout.clone()
    }

    /// The editor's height in a window `vh` tall (PlanOverlay.tsx:91): the
    /// height a `resize-y` drag set (`dragged`), held to `min-h-[55vh]`
    /// and `max-h-[70vh]` (the least wins, as in CSS). Before a drag it is
    /// the least: the textarea's own two rows (`rows` unset, 71 px) are
    /// under 55vh in any window from 130 px.
    pub fn editor_height(dragged: Option<f32>, vh: f32) -> f32 {
        let (min, max) = (vh * Self::EDITOR_MIN_VH, vh * Self::EDITOR_MAX_VH);
        dragged.map_or(min, |h| h.min(max).max(min))
    }

    pub fn new(plan: PendingPlan, colors: Colors) -> Self {
        PlanView {
            form: PlanForm::new(&plan),
            plan,
            colors,
            auto_mode_available: false,
            chat_size: ChatSize::default(),
            editor: None,
            feedback: None,
            preview_focus: None,
            first_control: None,
            preview_pictures: Default::default(),
            preview_text: None,
            prepared: None,
            preview_nodes: None,
            editor_height: None,
            editor_press: None,
            body_scroll: ScrollHandle::new(),
            note_layout: None,
            _subs: Vec::new(),
        }
    }

    pub fn form(&self) -> &PlanForm {
        &self.form
    }

    pub fn plan(&self) -> &PendingPlan {
        &self.plan
    }

    /// The editor (made on the first "Edit").
    pub fn editor(&self) -> Option<Entity<TextareaState>> {
        self.editor.clone()
    }

    /// The inline feedback box (made when not editing).
    pub fn feedback_input(&self) -> Option<Entity<TextareaState>> {
        self.feedback.clone()
    }

    pub fn set_auto_mode_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.auto_mode_available != available {
            self.auto_mode_available = available;
            cx.notify();
        }
    }

    /// A subagent's plan doesn't change the chat's mode (GF790), so there is
    /// none to pick for it.
    fn offers_auto_mode(&self) -> bool {
        self.auto_mode_available && self.plan.agent_badge.is_none()
    }

    pub fn auto_mode_available(&self) -> bool {
        self.auto_mode_available
    }

    /// The markdown preview's focus handle (created on first render).
    pub fn preview_focus_handle(&self) -> Option<FocusHandle> {
        self.preview_focus.clone()
    }

    /// The preview's parsed draft (made on first render).
    pub fn preview_text(&self) -> Option<Entity<TextViewState>> {
        self.preview_text.clone()
    }

    /// The draft as the parser may read it (`Markdown.tsx:512-545`), once
    /// per draft. The preview typesets no formulas, so no math pass.
    fn prepare_draft(&mut self) -> Prepared {
        let draft = &self.form.draft;
        match &self.prepared {
            Some((of, p)) if of == draft => p.clone(),
            _ => {
                let p = prepare(draft, false, false);
                self.prepared = Some((draft.clone(), p.clone()));
                p
            }
        }
    }

    /// The preview's nodes for a screen reader, made once for each draft.
    fn preview_nodes(&mut self, draft: &str) -> Arc<claudius_a11y::Plan> {
        match &self.preview_nodes {
            Some((of, nodes)) if of == draft => nodes.clone(),
            _ => {
                let blocks = claudius_chat::markdown_a11y::blocks(draft, true);
                let nodes = Arc::new(claudius_a11y::block::encode(&blocks));
                self.preview_nodes = Some((draft.to_owned(), nodes.clone()));
                nodes
            }
        }
    }

    /// The preview's state, holding the draft: gpui-base parses a small
    /// text as it's set and a large one on its background parser, which
    /// notifies the state, so a frame reading it after either sees the
    /// flag.
    fn preview_state(&mut self, draft: &str, cx: &mut Context<Self>) -> Entity<TextViewState> {
        if let Some(state) = &self.preview_text {
            // Nothing when the text is the same.
            state.update(cx, |s, cx| s.set_text(draft, cx));
            return state.clone();
        }
        let state = cx.new(|cx| TextViewState::markdown(draft, cx));
        self.preview_text = Some(state.clone());
        state
    }

    /// The scroll box under the header (the tests and the screenshots).
    pub fn body_scroll(&self) -> ScrollHandle {
        self.body_scroll.clone()
    }

    /// The height the editor's `resize-y` drag set, if any.
    pub fn editor_dragged(&self) -> Option<f32> {
        self.editor_height
    }

    /// A press on the editor's resizer at `y` in a window `vh` tall: the
    /// drag starts from the height the editor is drawn at, as Chromium's
    /// resizer starts from the box's laid-out size (a height dragged past
    /// `max-h` starts again from `max-h`).
    fn press_editor_resizer(&mut self, y: f32, vh: f32) {
        let drawn = Self::editor_height(self.editor_height, vh);
        self.editor_press = Some((y, drawn));
    }

    /// The pointer at `y` during the editor's drag: its new height (never
    /// under Chromium's 15 px floor; `min-h` / `max-h` hold it when drawn).
    /// False when nothing is pressed or the height stays.
    fn drag_editor_resizer(&mut self, y: f32) -> bool {
        let Some((y0, h0)) = self.editor_press else {
            return false;
        };
        let next = Some(resize::resized_height(h0, y - y0));
        let changed = self.editor_height != next;
        self.editor_height = next;
        changed
    }

    pub fn set_colors(&mut self, colors: Colors) {
        self.colors = colors;
    }

    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings → Chat size (the inline `--chat-text` on `<html>`,
    /// chat-size.ts:117-123).
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
            cx.notify();
        }
    }

    /// The pending plan was sent again: the form stays.
    pub fn refresh(&mut self, plan: PendingPlan, cx: &mut Context<Self>) {
        if plan != self.plan {
            self.plan = plan;
            cx.notify();
        }
    }

    fn emit(&mut self, r: PlanResolution, cx: &mut Context<Self>) {
        cx.emit(PlanEvent::Resolve(r));
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        let mut r = self.form.accept(&self.plan.plan);
        if self.plan.agent_badge.is_some() {
            r.toast = "Plan accepted \u{2014} this chat's mode stays as it is";
        }
        self.emit(r, cx);
    }

    pub fn accept_auto(&mut self, cx: &mut Context<Self>) {
        let r = self.form.accept_auto(&self.plan.plan);
        self.emit(r, cx);
    }

    pub fn reject(&mut self, cx: &mut Context<Self>) {
        let r = self.form.reject_with_feedback();
        self.emit(r, cx);
    }

    /// The header's X (`onClose`): a soft reject that preserves typed feedback.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        let r = self.form.dismiss_with_feedback();
        self.emit(r, cx);
    }

    fn ensure_feedback(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(f) = &self.feedback {
            return f.clone();
        }
        let initial = self.form.feedback.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .padding(feedback::padding())
                .placeholder(
                    "e.g. Keep the old API as a deprecated alias \u{2014} sent to Claude, which keeps planning",
                )
                .default_value(initial)
        });
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let v = input.read(cx).value().to_string();
                    if this.form.feedback != v {
                        this.form.feedback = v;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter {
                    secondary: true, ..
                } if this.form.trimmed_feedback().is_some() => {
                    this.reject(cx);
                }
                _ => {}
            },
        );
        self._subs.push(sub);
        self.feedback = Some(input.clone());
        input
    }

    /// CC 2.1.341 — a printable non-space key pressed while a footer button has
    /// focus routes into the feedback box instead of being lost.
    fn route_key_to_feedback(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &e.keystroke;
        let m = ks.modifiers;
        let modified = m.control || m.alt || m.platform || m.function;
        let key_str = ks.key_char.as_deref().unwrap_or(ks.key.as_str());
        let Some(ch) = route_typing_to_feedback(self.form.editing, true, key_str, modified) else {
            return;
        };
        let next = format!("{}{ch}", self.form.feedback);
        self.form.feedback = next.clone();
        let input = self.ensure_feedback(window, cx);
        let end = next.len();
        input.update(cx, |i, cx| {
            i.set_value(next, window, cx);
            i.set_selected_range(end..end, cx);
        });
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn first_control(&self) -> Option<&FocusHandle> {
        self.first_control.as_ref()
    }

    pub fn set_minimized(&mut self, minimized: bool, cx: &mut Context<Self>) {
        self.form.minimized = minimized;
        if minimized {
            // The pill replaces the `Overlay` (PlanOverlay.tsx:39-53): a
            // restore mounts a new one, scrolled to the top, and a new
            // textarea at its own height.
            self.body_scroll.set_offset(point(px(0.), px(0.)));
            self.editor_height = None;
            self.editor_press = None;
        }
        cx.notify();
    }

    /// "Edit": the editor over the draft, focused (`autoFocus`).
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.edit();
        let draft = self.form.draft.clone();
        let editor = match &self.editor {
            Some(e) => {
                e.update(cx, |e, cx| e.set_value(draft, window, cx));
                e.clone()
            }
            None => {
                // The textarea's padding is the input's own (gpui-base's
                // caller padding, U21c2t): its text scrolls through it to
                // the box's edges, its scrollbar runs down the box's right
                // edge, and it wraps at the box less the padding (no size
                // of gpui-component's pads 16 px, and the frame's padding
                // sat outside the input's clip). The TS textarea sets no
                // `rows`: its default two are under 55vh in any window (24
                // made the input's text area taller than the box, 480 px
                // in 408 at 800 px, so a long plan's end never scrolled
                // into view).
                let e = cx.new(|cx| {
                    // `spellCheck={false}` (PlanOverlay.tsx:141).
                    TextareaState::new(window, cx)
                        .rows(2)
                        .padding(Edges::all(px(Self::EDITOR_INSET)))
                        .default_value(draft)
                        .spellcheck(false)
                });
                let sub = cx.subscribe_in(
                    &e,
                    window,
                    |this: &mut Self, e, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Change => {
                            this.form.draft = e.read(cx).value().to_string();
                            cx.notify();
                        }
                        // ⌘/Ctrl+Enter accepts (the edited plan when dirty).
                        InputEvent::PressEnter {
                            secondary: true, ..
                        } => this.accept(cx),
                        _ => {
                            let _ = window;
                        }
                    },
                );
                self._subs.push(sub);
                self.editor = Some(e.clone());
                e
            }
        };
        let handle = editor.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// "Discard edits", and Escape in the editor.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.form.discard(&self.plan.plan);
        // The textarea unmounts, and its dragged height with it.
        self.editor_height = None;
        self.editor_press = None;
        cx.notify();
    }

    /// An Escape the shell saw: in the editor it discards the edits; the
    /// overlay itself ignores Escape (`dismissOnBackdrop={false}`).
    pub fn escape(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let in_editor = self
            .editor
            .as_ref()
            .is_some_and(|e| e.focus_handle(cx).is_focused(window));
        if self.form.editing && in_editor {
            self.discard(cx);
            return true;
        }
        false
    }

    /// The minimized pill's paint priority (`z-[70]`, PlanOverlay.tsx:44):
    /// portaled over the `z-50` overlays (including the command palette) and
    /// the `z-60` menus / drag clone, under the `z-[200]` quit warning.
    pub const PILL_PRIORITY: usize = 70;

    fn render_pill(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let c = self.colors;
        deferred(
            div().absolute().bottom(px(96.)).right(px(24.)).child(
                clickable("plan-overlay-restore")
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .border_1()
                    .border_color(a(step("violet-500"), 40.))
                    .bg(h(c.panel))
                    .hover(move |s| s.bg(h(c.panel_2)))
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(14.))
                    .text_color(h(c.foreground))
                    .shadow_2xl()
                    .children(icon(
                        "ListChecks",
                        16.,
                        tint(&c, "violet-300", "violet-600"),
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Plan ready for review"),
                    )
                    .children(icon("Maximize2", 14., h(c.muted)))
                    .pressable(Role::Button, "Plan ready for review", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.set_minimized(false, cx)))
                    .a11y()
                    .map(|b| titled(b, "Restore the plan for review", "")),
            ),
        )
        .with_priority(Self::PILL_PRIORITY)
        .into_any_element()
    }
}

/// "Send feedback"'s `title`.
const SEND_FEEDBACK_TITLE: &str =
    "Send your feedback to Claude and keep planning (\u{2318}/Ctrl+Enter)";

impl Render for PlanView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.form.minimized {
            return self.render_pill(cx);
        }
        let c = self.colors;
        let plan = self.plan.plan.clone();
        let editing = self.form.editing;
        let first_control = self
            .first_control
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        // PlanOverlay.tsx:94-99 (CC 2.1.300): the preview follows Settings
        // → Chat size, `text-[length:var(--chat-text)] leading-7
        // 2xl:leading-8`.
        let width = window.viewport_size().width;
        let vh = window.viewport_size().height;
        let (_, chat_text) = density::chat_column(width, self.chat_size);
        let leading = if density::is_2xl(width) {
            Self::LEADING_2XL
        } else {
            Self::LEADING
        };
        let violet_fg = tint(&c, "violet-200", "violet-700");
        let header = div()
            .debug_selector(|| "plan-overlay-header".into())
            .flex()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(
                // Overlay.tsx:166-168: the caps' 16.5 px line (`text-[11px]`
                // on the page's 1.5), then `mt-0.5 text-sm`'s 20 px one.
                div()
                    .min_w_0()
                    .flex_1()
                    .child(caps("ExitPlanMode", &c).debug_selector(|| "plan-overlay-caps".into()))
                    .child(
                        div()
                            .debug_selector(|| "plan-overlay-title".into())
                            .mt(px(2.))
                            .text_size(px(14.))
                            .line_height(px(TEXT_SM_LINE))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Plan ready for review"),
                    ),
            )
            .children(self.plan.agent_badge.clone().map(|agent| {
                let badge = pill(
                    agent.clone(),
                    h(c.accent),
                    a(c.accent, 30.),
                    a(c.accent, 10.),
                );
                said(badge, "plan-overlay-agent-badge", agent)
                    .debug_selector(|| "plan-overlay-agent-badge".into())
            }))
            .child(
                header_button("plan-overlay-minimize", "Minus", &c)
                    .pressable(Role::Button, "Minimize", c.accent)
                    .track_focus(&first_control)
                    .on_click(cx.listener(|this, _, _, cx| this.set_minimized(true, cx)))
                    .a11y(),
            )
            .child(
                header_button("plan-overlay-close", "X", &c)
                    .pressable(Role::Button, "Close", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                    .a11y(),
            );

        // PlanOverlay.tsx:109-124: one run of inline text (the icon, the
        // sentence, its `<code>`, the editing span), so it wraps word by
        // word as the browser's does.
        let editing_fg = a(step(if c.dark { "violet-100" } else { "violet-700" }), 80.);
        let note_text = note_text(
            editing,
            self.offers_auto_mode(),
            self.plan.agent_badge.is_some(),
            violet_fg,
            editing_fg,
        );
        self.note_layout = Some(note_text.layout().clone());
        let note = div()
            .debug_selector(|| "plan-overlay-note".into())
            .relative()
            .border_b_1()
            .border_color(a(step("violet-500"), 30.))
            .bg(a(step("violet-500"), 10.))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(11.))
            // `text-[11px]` sets no line height: the page's `line-height:
            // 1.5` (Tailwind's preflight on `html`), 16.5 px; the note is
            // 33.5 px tall, as in Chromium.
            .line_height(px(16.5))
            .text_color(violet_fg)
            // The inline icon, drawn over the indent that leads the text.
            .child(
                div()
                    .debug_selector(|| "plan-overlay-note-icon".into())
                    .absolute()
                    .left(px(16.))
                    .top(px(NOTE_ICON_TOP))
                    .children(icon("ListChecks", 14., violet_fg)),
            )
            .child(div().w_full().child(note_text));

        let body = match (&self.editor, editing) {
            // `block max-h-[70vh] min-h-[55vh] w-full resize-y px-4 py-4
            // font-mono text-xs` (PlanOverlay.tsx:91): 55vh until the
            // browser's corner drags it, then held between 55 and 70vh.
            //
            // The textarea is the box itself: no border, `outline-none`,
            // `bg-[var(--panel)] focus:bg-[var(--panel-2)]`, its text 16 px
            // in, `font-mono text-xs leading-relaxed`. So the input draws
            // no frame of its own (`appearance(false)`: no border, ring or
            // background), the box paints the colours, and the input fills
            // the box, padding its text the 16 px itself (made in `edit`).
            (Some(editor), true) => {
                let focused = self.editor_focused(window, cx);
                let mut textarea = Textarea::new(editor)
                    .aria_label("Plan")
                    .appearance(false)
                    // On the textarea: the input sets its own size and
                    // line height, and only its own style overrides them.
                    .font_family(fonts::MONO)
                    .text_size(px(Self::EDITOR_TEXT))
                    .line_height(relative(Self::EDITOR_LEADING))
                    .h_full();
                // 19.5 px rows: GPUI rounds a line height to a whole pixel
                // (20) unless the style keeps it fractional (U21p11i), and
                // the input lays out, paints and hit-tests its rows by it.
                textarea.text_style().fractional_line_height = Some(true);
                let editor_box = tab_leaves(div())
                    .debug_selector(|| "plan-overlay-editor".into())
                    .relative()
                    .h(px(Self::editor_height(self.editor_height, f32::from(vh))))
                    .font_family(fonts::MONO)
                    // The background, clipped as the panel clips it where a
                    // short window's body scrolls the box under the panel's
                    // rounded bottom (U21c2y).
                    .child(clipped_fill(
                        Self::editor_background(&c, focused),
                        PANEL_RADIUS,
                    ))
                    .child(textarea)
                    .child(resize::resizer("plan-overlay-editor-resize").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, _| {
                            let vh = f32::from(window.viewport_size().height);
                            this.press_editor_resizer(f32::from(e.position.y), vh);
                        }),
                    ));
                scroll::field(editor_box).into_any_element()
            }
            // `max-h-[70vh] overflow-y-auto scroll-thin` (PlanOverlay.tsx:98).
            _ => {
                let preview_focus = self
                    .preview_focus
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let prepared = self.prepare_draft();
                let body = if prepared.plain {
                    let note = if is_markdown_too_deep(&prepared.text) {
                        TOO_DEEP_NOTE
                    } else {
                        TOO_COSTLY_NOTE
                    };
                    let text = div().w_full().child(prepared.text);
                    with_note(text, Some(note), chat_text, &c)
                } else {
                    let state = self.preview_state(&prepared.text, cx);
                    let failed = state.read(cx).parse_failed();
                    let pictures = self.preview_pictures.clone();
                    let text = TextView::new(&state)
                        .selectable(true)
                        .image_source(move |url| pictures.source(url))
                        .style(TextViewStyle {
                            is_dark: c.dark,
                            ..Default::default()
                        })
                        // A right click on a link opens its menu (U18c).
                        .on_link_click(claudius_context_menu::on_link_click)
                        .w_full();
                    // Its headings, lists and links, as in the chat (GF924).
                    let nodes = window
                        .is_a11y_active()
                        .then(|| self.preview_nodes(&prepared.text));
                    let text =
                        claudius_a11y::block_a11y("plan-preview", text.into_any_element(), nodes)
                            .on_link_click(claudius_chat::view::link_click)
                            .on_link_menu(claudius_chat::view::link_menu);
                    with_note(
                        text,
                        failed.then_some(PlanView::UNFORMATTABLE_NOTE),
                        chat_text,
                        &c,
                    )
                };
                thin_scroll_y(
                    "plan-overlay-preview",
                    div()
                        .debug_selector(|| "plan-overlay-preview".into())
                        .max_h(vh * Self::PREVIEW_MAX_VH)
                        .px(px(16.))
                        .py(px(16.))
                        .text_size(chat_text)
                        .line_height(px(leading))
                        .child(
                            div()
                                .id("plan-overlay-preview-body")
                                .track_focus(&preview_focus)
                                .role(Role::Region)
                                .aria_label("Plan preview")
                                .on_mouse_down(MouseButton::Right, |e, window, cx| {
                                    claudius_context_menu::show_selection_menu(
                                        e.position, window, cx,
                                    );
                                })
                                .on_show_menu(|at, window, cx| {
                                    claudius_context_menu::show_selection_menu(at, window, cx);
                                })
                                .w_full()
                                .child(body),
                        ),
                )
                .bar_selector("plan-overlay-preview-scrollbar")
                .wrap_scroller(move |body, handle| {
                    body.scroll_focus_into_view(handle)
                        .keyboard_scroll(c.accent)
                        .into_any_element()
                })
                .into_any_element()
            }
        };

        let has_feedback = self.form.trimmed_feedback().is_some();
        // `border-t border-[var(--border)] bg-[var(--panel)]/60 px-4 pt-3`
        // (PlanOverlay.tsx:158): no bottom padding. Chromium's row is 89
        // px, 108 with the hint (U43a).
        let feedback_row = (!editing).then(|| {
            let input = self.ensure_feedback(window, cx);
            div()
                .debug_selector(|| "plan-feedback-row".into())
                .relative()
                .border_t_1()
                .border_color(gpui_kit::transparent_black())
                .px(px(16.))
                .pt(px(12.))
                .child(clipped_fill(a(c.panel, 60.), PANEL_RADIUS))
                .child(
                    div()
                        .absolute()
                        .top(px(-1.))
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .child(clipped_fill(h(c.border), PANEL_RADIUS)),
                )
                // The label and the 50 px box, the permission card's deny
                // feedback's (U43a1): the box at 32 px in the row, then the
                // 7 px its line descends below it, before the hint or the
                // row's end (the row has no bottom padding).
                .child(feedback::label(
                    "Tell Claude what to change (optional)",
                    "plan-feedback-label",
                    &c,
                ))
                .child(scroll::field(feedback::textarea(
                    &input,
                    "Tell Claude what to change (optional)",
                    "plan-feedback",
                    &c,
                    window,
                    cx,
                )))
                // `pb-1 text-[10px]` (PlanOverlay.tsx:182): 15 px lines,
                // 4 px under them.
                .when(has_feedback, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "plan-feedback-accept-hint".into())
                            .pb(px(4.))
                            .text_size(px(10.))
                            .line_height(relative(PAGE_LEADING))
                            .text_color(a(step(if c.dark { "amber-300" } else { "amber-700" }), 90.))
                            .child("Accepting runs the plan as is and doesn't send this \u{2014} use Send feedback & keep planning."),
                    )
                })
        });

        let accept_label = self.form.accept_label(&plan);
        let accept_auto_label = self.form.accept_auto_label(&plan);
        let reject_label = self.form.reject_label();
        let auto_mode_available = self.offers_auto_mode();
        let footer = div()
            .debug_selector(|| "plan-overlay-footer".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .on_key_down(cx.listener(Self::route_key_to_feedback))
            // `border-t border-[var(--border)]` (PlanOverlay.tsx:190): the
            // 1 px stays in the layout, and is painted below (GPUI would
            // paint it square).
            .border_t_1()
            .border_color(gpui_kit::transparent_black())
            .px(px(16.))
            .py(px(12.))
            // `bg-[var(--panel-2)]/50` (PlanOverlay.tsx:190), as the panel's
            // `overflow-hidden rounded-xl` clips it: round where the
            // panel's bottom cuts it, whether the footer ends there or the
            // body is scrolled short of it (U21c2y).
            .relative()
            .child(clipped_fill(a(c.panel_2, 50.), PANEL_RADIUS))
            // The border's row (above the padding box the fill covers),
            // clipped the same way: it ends on the panel's curve while it
            // passes the rounded bottom, a short window's body scrolled
            // (U21c2z).
            .child(
                div()
                    .absolute()
                    .top(px(-1.))
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .child(clipped_fill(h(c.border), PANEL_RADIUS)),
            )
            .when(auto_mode_available, |f| {
                f.child(
                    titled(icon_button(
                        "plan-overlay-accept-auto",
                        "Zap",
                        accept_auto_label,
                        Look::Primary,
                        false,
                        &c,
                    ), "Accept the plan and let Claude execute it in auto mode", "")
                    .on_click(cx.listener(|this, _, _, cx| this.accept_auto(cx))),
                )
            })
            .child(
                icon_button(
                    "plan-overlay-accept",
                    "Check",
                    accept_label,
                    if auto_mode_available {
                        Look::AccentOutline
                    } else {
                        Look::Primary
                    },
                    false,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.accept(cx))),
            )
            .map(|f| {
                if editing {
                    f.child(
                        titled(icon_button(
                            "plan-overlay-discard",
                            "X",
                            "Discard edits",
                            Look::Secondary,
                            false,
                            &c,
                        ), "Discard edits and return to the original markdown preview", "")
                        .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                    )
                } else {
                    f.child(
                        titled(icon_button(
                            "plan-overlay-edit",
                            "Pencil",
                            "Edit",
                            Look::Secondary,
                            false,
                            &c,
                        ), "Edit the plan before accepting \u{2014} your edits are sent to the SDK as the tool's input", "")
                        .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
                    )
                }
            })
            .child(
                icon_button(
                    "plan-overlay-reject",
                    if has_feedback { "MessageSquare" } else { "X" },
                    reject_label,
                    if has_feedback {
                        Look::Violet
                    } else {
                        Look::Secondary
                    },
                    false,
                    &c,
                )
                .map(|b| match has_feedback {
                    true => titled(b, SEND_FEEDBACK_TITLE, ""),
                    false => b,
                })
                .on_click(cx.listener(|this, _, _, cx| this.reject(cx))),
            )
            .child(
                div()
                    .ml_auto()
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(10.))
                    .text_color(h(c.muted))
                    .child(format!("tool_use_id={}", self.plan.tool_use_id)),
            );

        div()
            .id("plan-overlay-backdrop")
            .debug_selector(|| "plan-overlay".into())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // `flex items-start justify-center` (Overlay.tsx:137): a row,
            // so the panel's height is its own (up to 88vh), never what
            // the layer leaves under the 8vh (U21c2q).
            .flex()
            .items_start()
            .justify_center()
            .pt(vh * Self::TOP_VH)
            .px(px(16.))
            .bg(gpui_kit::black().opacity(0.6))
            .occlude()
            // The editor's `resize-y` drag, wherever the pointer goes.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                if this.drag_editor_resizer(f32::from(e.event.position.y)) {
                    cx.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, _, _, _| this.editor_press = None))
            .child(
                // `width: min(1024px, 92vw)` (Overlay.tsx:147): of the
                // window, not of the layer's padded box.
                panel(&c, f32::from(width * 0.92).min(1024.))
                    .max_w_auto()
                    .debug_selector(|| "plan-overlay-panel".into())
                    .max_h(vh * Self::PANEL_MAX_VH)
                    .child(header)
                    // `min-h-0 flex-1 overflow-auto scroll-thin`
                    // (Overlay.tsx:188): the note, the preview or the
                    // editor and the footer scroll together under the
                    // header when the panel's 88vh can't hold them.
                    .child(
                        thin_scroll_y(
                            "plan-overlay-body",
                            div()
                                .debug_selector(|| "plan-overlay-body".into())
                                .child(note)
                                .child(body)
                                .children(feedback_row)
                                .child(footer),
                        )
                        .frame(|f| f.flex().flex_col().flex_1().min_h_0())
                        .handle(self.body_scroll.clone())
                        .bar_selector("plan-overlay-body-scrollbar")
                        // Tab brings a control into view, as a browser does.
                        .wrap_scroller(|body, handle| {
                            body.scroll_focus_into_view(handle).into_any_element()
                        })
                        // Its thumb, at the end of its track, is cut on the
                        // `rounded-xl border` panel's curve, as the panel
                        // clips it (U21c2z).
                        .clip_to(PANEL_RADIUS, 1.),
                    )
                    .a11y_texts(),
            )
            .into_any_element()
    }
}

/// Where the note's icon sits: `inline h-3.5 w-3.5 align-middle` puts it
/// 10.08 px below the note's top in Chromium (its middle on the baseline
/// plus half the x-height, 2.08 px into the first 16.5 px line).
const NOTE_ICON_TOP: f32 = 10.08;

/// The no-break space, whose advance is the indents' unit.
const NBSP: &str = "\u{00A0}";

/// The note for a subagent's plan (GF790).
const NOTE_SUBAGENT: &str = "A subagent made this plan. Accepting it lets the subagent go on and leaves this chat's mode as it is.";

/// The note's sentence (PlanOverlay.tsx:111) around its `<code>`.
const NOTE_HEAD: &str = "Claude has produced a plan. Accepting will switch this session to ";
const NOTE_CODE: &str = "acceptEdits";
const NOTE_AUTO_HEAD: &str = " (or ";
const NOTE_AUTO_CODE: &str = "auto";
const NOTE_AUTO_TAIL: &str = ", with Accept & use auto mode)";
const NOTE_TAIL: &str = " so the agent can execute it.";
/// The editing span (PlanOverlay.tsx:120): `&apos;` is an apostrophe.
const NOTE_EDITING: &str =
    "\u{00B7} Editing \u{2014} your changes ship to the SDK as the tool's effective input.";

/// The preview, `<Markdown math>{draft}</Markdown>` (PlanOverlay.tsx:151).
/// When markdown-rs failed on the draft (I45: gpui-base then shows it as it
/// is, line breaks and spaces kept), `MarkdownErrorBoundary` puts its
/// `PlainMarkdownFallback` note under it (Markdown.tsx:396-405): `mt-1
/// text-[0.79em] italic text-[var(--muted)]`, 0.79 of the preview's
/// `--chat-text`, on its `leading-7` lines; the transcript's note (I45b).
fn with_note(
    preview: impl IntoElement,
    note: Option<&'static str>,
    text: gpui_kit::Pixels,
    c: &Colors,
) -> gpui_kit::AnyElement {
    let Some(note) = note else {
        return preview.into_any_element();
    };
    div()
        .debug_selector(|| "markdown-plain-fallback".into())
        .flex()
        .flex_col()
        .w_full()
        .child(preview)
        .child(
            div()
                .debug_selector(|| "markdown-plain-fallback-note".into())
                .mt(px(4.))
                .text_size(text * 0.79)
                .italic()
                .text_color(h(c.muted))
                .child(note),
        )
        .into_any_element()
}

/// The note as one run of text that wraps by word (PlanOverlay.tsx:109-124).
///
/// GPUI's text has no inline boxes, so the two gaps the TS's inline
/// elements leave are no-break spaces of Geist at the note's 11 px (no
/// break before or after them, as there is none around the TS's icon and
/// margin): the icon's `h-3.5 w-3.5` plus its `mr-1`, 18 px, are five
/// SemiBold and two Bold ones (2.596 and 2.508 px: 17.996 px) with the
/// icon drawn over them, and the editing span's `ml-2`, 8 px, two Regular
/// and one Bold (2.75 and 2.508 px: 8.008 px). Then the sentence, its
/// `<code className="font-mono">`, and the span in `text-violet-100/80`.
/// A subagent's plan has its own sentence ([`NOTE_SUBAGENT`]).
fn note_text(
    editing: bool,
    auto_mode_available: bool,
    subagent: bool,
    fg: Hsla,
    editing_fg: Hsla,
) -> StyledText {
    let sans = font(fonts::SANS);
    let weighted = |weight| Font {
        weight,
        ..sans.clone()
    };
    let mut parts: Vec<(String, Font, Hsla)> = vec![
        (NBSP.repeat(5), weighted(FontWeight::SEMIBOLD), fg),
        (NBSP.repeat(2), weighted(FontWeight::BOLD), fg),
    ];
    if subagent {
        parts.push((NOTE_SUBAGENT.into(), sans.clone(), fg));
    } else {
        parts.push((NOTE_HEAD.into(), sans.clone(), fg));
        parts.push((NOTE_CODE.into(), font(fonts::MONO), fg));
    }
    if auto_mode_available {
        parts.push((NOTE_AUTO_HEAD.into(), sans.clone(), fg));
        parts.push((NOTE_AUTO_CODE.into(), font(fonts::MONO), fg));
        parts.push((NOTE_AUTO_TAIL.into(), sans.clone(), fg));
    }
    if !subagent {
        parts.push((NOTE_TAIL.into(), sans.clone(), fg));
    }
    if editing {
        parts.push((NBSP.repeat(2), sans.clone(), editing_fg));
        parts.push((NBSP.into(), weighted(FontWeight::BOLD), editing_fg));
        parts.push((NOTE_EDITING.into(), sans, editing_fg));
    }
    let text: String = parts.iter().map(|p| p.0.as_str()).collect();
    let runs = parts
        .into_iter()
        .map(|(t, font, color)| TextRun {
            len: t.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        })
        .collect();
    StyledText::new(text).with_runs(runs)
}

/// The banner's text; its first two words are bold.
const BANNER: &str = "Plan mode \u{2014} Claude will produce a plan and propose it before any tool side effects. Use the plan overlay to accept (switches to acceptEdits) or stay in plan mode to iterate.";

/// The violet strip under the chat header while the session is in plan
/// mode (`PlanModeBanner`); "Exit" sets the mode to `default`.
pub struct PlanBanner {
    target: Arc<dyn PromptTarget>,
    pub(crate) mode: Option<String>,
    colors: Colors,
    _listen: Task<()>,
}

impl PlanBanner {
    pub fn new(target: Arc<dyn PromptTarget>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let listen = super::overlays::listen(&target, cx, Self::sync);
        let mut this = PlanBanner {
            target,
            mode: None,
            colors: Colors::of(theme),
            _listen: listen,
        };
        this.sync(cx);
        this
    }

    pub fn shows(&self) -> bool {
        crate::plan::plan_mode_banner(self.mode.as_deref())
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        self.colors = Colors::of(theme);
        cx.notify();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let mode = PromptState::read(&*self.target).permission_mode;
        if mode != self.mode {
            self.mode = mode;
            cx.notify();
        }
    }

    pub fn exit(&mut self) {
        self.target.act(Box::new(|s, env| {
            s.set_permission_mode(PLAN_EXIT_MODE, env)
        }));
    }
}

impl Render for PlanBanner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let fg = tint(&c, "violet-200", "violet-700");
        div().when(self.shows(), |d| {
            d.debug_selector(|| "plan-mode-banner".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(a(step("violet-500"), 30.))
                .bg(a(step("violet-500"), 10.))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(11.))
                .text_color(fg)
                .children(icon("ListChecks", 14., fg))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(StyledText::new(BANNER).with_highlights([(
                            0.."Plan mode".len(),
                            HighlightStyle {
                                font_weight: Some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        )])),
                )
                .child(
                    clickable("plan-mode-exit")
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("violet-500"), 30.))
                        .bg(a(step("violet-500"), 10.))
                        .hover(|s| s.bg(a(step("violet-500"), 20.)))
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(10.))
                        .pressable(Role::Button, "Exit plan mode", c.accent)
                        .children(icon("X", 12., fg))
                        .child("Exit")
                        .on_click(cx.listener(|this, _, _, _| this.exit()))
                        .a11y(),
                )
        })
    }
}
