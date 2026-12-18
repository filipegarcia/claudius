//! The plan approval on screen: `PlanOverlay.tsx` (the review panel and
//! its minimized pill) and `PlanModeBanner.tsx`.

use claudius_a11y::{A11yExt as _, Pressable as _, tab_leaves};
use claudius_context_menu::MenuKeys as _;
use gpui_kit::Focusable as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, Window, div, point, px,
};

use super::style::{Colors, Look, a, caps, clickable, h, icon, icon_button, panel, step, tint};
use std::sync::Arc;

use claudius_gpui_theme::resize::{self, ResizeY};
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use claudius_gpui_theme::{ThemeName, density};
use claudius_theme::chat::ChatSize;
use gpui_kit::Task;

use crate::plan::{PLAN_EXIT_MODE, PendingPlan, PlanForm, PlanResolution};
use crate::target::{PromptState, PromptTarget};

/// What the overlay asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanEvent {
    Resolve(PlanResolution),
}

/// The overlay over a pending plan. ChatSurface mounts it unkeyed while a
/// plan is pending, so its form outlives a plan that replaces the shown one.
pub struct PlanView {
    pub(crate) plan: PendingPlan,
    pub(crate) form: PlanForm,
    colors: Colors,
    /// Settings → Chat size: the preview's text is `--chat-text`.
    chat_size: ChatSize,
    editor: Option<Entity<TextareaState>>,
    /// Focus stop for the markdown preview region (Shift-F10 / VO-Shift-M, U22h2).
    preview_focus: Option<FocusHandle>,
    /// The editor's `resize-y` height: the inline `height` the browser's
    /// resizer last set (none until a drag: the textarea's own).
    editor_height: Option<f32>,
    /// The resizer's press in flight: the pointer's y and the editor's
    /// drawn height then.
    editor_press: Option<(f32, f32)>,
    /// The scroll box under the header (`overflow-auto`, Overlay.tsx:188).
    body_scroll: ScrollHandle,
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
    /// The layer's top padding (`pt-[8vh]`, Overlay.tsx:137).
    pub const TOP_VH: f32 = 0.08;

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
            chat_size: ChatSize::default(),
            editor: None,
            preview_focus: None,
            editor_height: None,
            editor_press: None,
            body_scroll: ScrollHandle::new(),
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

    /// The markdown preview's focus handle (created on first render).
    pub fn preview_focus_handle(&self) -> Option<FocusHandle> {
        self.preview_focus.clone()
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

    /// The pending plan changed (a re-emit or a replacement): the form stays.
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
        let r = self.form.accept(&self.plan.plan);
        self.emit(r, cx);
    }

    pub fn reject(&mut self, cx: &mut Context<Self>) {
        self.emit(PlanForm::reject(), cx);
    }

    /// The header's X (`onClose`): a soft reject.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.emit(PlanForm::dismiss(), cx);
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
                let e = cx.new(|cx| TextareaState::new(window, cx).rows(24).default_value(draft));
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

    fn render_pill(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let c = self.colors;
        div()
            .absolute()
            .bottom(px(96.))
            .right(px(24.))
            .child(
                clickable("plan-overlay-restore")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .border_1()
                    .border_color(a(step("violet-500"), 40.))
                    .bg(h(c.panel))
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
                    .a11y(),
            )
            .into_any_element()
    }
}

impl Render for PlanView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.form.minimized {
            return self.render_pill(cx);
        }
        let c = self.colors;
        let plan = self.plan.plan.clone();
        let editing = self.form.editing;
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
        let header_btn = |id: &'static str, name: &str| {
            clickable(id)
                .rounded(px(4.))
                .p(px(4.))
                .children(icon(name, 16., h(c.muted)))
        };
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
                div()
                    .min_w_0()
                    .flex_1()
                    .child(caps("ExitPlanMode", &c))
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Plan ready for review"),
                    ),
            )
            .child(
                header_btn("plan-overlay-minimize", "Minus")
                    .pressable(Role::Button, "Minimize", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.set_minimized(true, cx)))
                    .a11y(),
            )
            .child(
                header_btn("plan-overlay-close", "X")
                    .pressable(Role::Button, "Close", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                    .a11y(),
            );

        let mut note = div()
            .debug_selector(|| "plan-overlay-note".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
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
            .children(icon("ListChecks", 14., violet_fg))
            .child("Claude has produced a plan. Accepting will switch this session to")
            .child(
                div()
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .child("acceptEdits"),
            )
            .child("so the agent can execute it.");
        if editing {
            note = note.child(
                div()
                    .ml(px(8.))
                    .opacity(0.8)
                    .child("\u{00B7} Editing \u{2014} your changes ship to the SDK as the tool\u{2019}s effective input."),
            );
        }

        let body = match (&self.editor, editing) {
            // `block max-h-[70vh] min-h-[55vh] w-full resize-y px-4 py-4
            // font-mono text-xs` (PlanOverlay.tsx:91): 55vh until the
            // browser's corner drags it, then held between 55 and 70vh.
            (Some(editor), true) => tab_leaves(div())
                .debug_selector(|| "plan-overlay-editor".into())
                .relative()
                .h(px(Self::editor_height(self.editor_height, f32::from(vh))))
                .px(px(16.))
                .py(px(16.))
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(12.))
                .child(Textarea::new(editor).h_full())
                .child(resize::resizer("plan-overlay-editor-resize").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, window, _| {
                        let vh = f32::from(window.viewport_size().height);
                        this.press_editor_resizer(f32::from(e.position.y), vh);
                    }),
                ))
                .into_any_element(),
            // `max-h-[70vh] overflow-y-auto scroll-thin` (PlanOverlay.tsx:98).
            _ => {
                let preview_focus = self
                    .preview_focus
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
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
                                .child(
                                    TextView::markdown(
                                        "plan-overlay-markdown",
                                        SharedString::from(self.form.draft.clone()),
                                    )
                                    .selectable(true)
                                    .style(TextViewStyle {
                                        is_dark: c.dark,
                                        ..Default::default()
                                    })
                                    // A right click on a link opens its menu (U18c).
                                    .on_link_click(claudius_context_menu::on_link_click)
                                    .w_full(),
                                ),
                        ),
                )
                .bar_selector("plan-overlay-preview-scrollbar")
                .into_any_element()
            }
        };

        let accept_label = self.form.accept_label(&plan);
        let footer = div()
            .debug_selector(|| "plan-overlay-footer".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            .px(px(16.))
            .py(px(12.))
            .child(
                icon_button(
                    "plan-overlay-accept",
                    "Check",
                    accept_label,
                    Look::Primary,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.accept(cx))),
            )
            .map(|f| {
                if editing {
                    f.child(
                        icon_button(
                            "plan-overlay-discard",
                            "X",
                            "Discard edits",
                            Look::Secondary,
                            &c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                    )
                } else {
                    f.child(
                        icon_button("plan-overlay-edit", "Pencil", "Edit", Look::Secondary, &c)
                            .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
                    )
                }
            })
            .child(
                icon_button(
                    "plan-overlay-reject",
                    "X",
                    "Reject & iterate",
                    Look::Secondary,
                    &c,
                )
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
            .flex()
            .flex_col()
            .items_center()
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
                panel(&c, 1024.)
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
                                .child(footer),
                        )
                        .frame(|f| f.flex().flex_col().flex_1().min_h_0())
                        .handle(self.body_scroll.clone())
                        .bar_selector("plan-overlay-body-scrollbar"),
                    ),
            )
            .into_any_element()
    }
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
