//! [`RenameOverlayView`]: `RenameOverlay.tsx` on screen, in the
//! [`Overlay`] frame (460 wide): the title field (focused as it opens,
//! `autoFocus`), Cancel and Save. Enter in the field or Save submits the
//! trimmed title ([`RenameEvent::Submit`]); the host renames and closes
//! the overlay once the rename settles. Cancel, the X, Escape or the
//! backdrop close it ([`RenameEvent::Close`]).

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::frame::Overlay;
use super::style::{Colors, a, h, tagged};
use crate::frame::FrameProps;
use crate::rename::{CANCEL, PLACEHOLDER, RenameModel, SAVE, SUBTITLE, TITLE, WIDTH};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameEvent {
    /// `onClose` (Cancel, the X, Escape, the backdrop).
    Close,
    /// `onSubmit(title.trim())`.
    Submit(String),
}

pub struct RenameOverlayView {
    model: RenameModel,
    colors: Colors,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<RenameEvent> for RenameOverlayView {}

impl RenameOverlayView {
    /// The form, its field empty (`initial = ""`) and focused.
    pub fn new(theme: ThemeName, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = RenameModel::default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .default_value(model.title().to_owned())
        });
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.model.set_title(&text);
                    cx.notify();
                }
                // The form's implicit submission.
                InputEvent::PressEnter { .. } => this.submit(cx),
                _ => {}
            },
        );
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        RenameOverlayView {
            model,
            colors: Colors::of(theme),
            input,
            _subs: vec![sub],
        }
    }

    pub fn model(&self) -> &RenameModel {
        &self.model
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    /// The title field's focus.
    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    /// Types into the field (as the keyboard would).
    pub fn type_title(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        self.model.set_title(text);
        cx.notify();
    }

    /// The form's submit (Save, Enter): the trimmed title, if any.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(title) = self.model.submit() {
            cx.emit(RenameEvent::Submit(title));
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(RenameEvent::Close);
    }
}

impl Render for RenameOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let focused = self.input.focus_handle(cx).is_focused(window);
        let can_save = self.model.can_save();
        let weak = cx.entity().downgrade();
        let field = div()
            .debug_selector(|| "rename-field".into())
            .rounded(px(6.))
            .border_1()
            // `focus:border-[var(--accent)]/60`.
            .border_color(if focused {
                a(c.accent, 60.)
            } else {
                h(c.border)
            })
            .bg(h(c.panel_2))
            .px(px(12.))
            .py(px(8.))
            .child(Input::new(&self.input).appearance(false).text_size(px(14.)));
        let cancel = {
            let weak = weak.clone();
            tagged("rename-cancel")
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .pressable(Role::Button, CANCEL, c.accent)
                .cursor_pointer()
                .hover(|d| d.bg(h(c.panel)))
                .child(SharedString::from(CANCEL))
                .on_click(move |_, _, cx| {
                    weak.update(cx, |v, cx| v.close(cx)).ok();
                })
        };
        let save = {
            let weak = weak.clone();
            tagged("rename-save")
                .rounded(px(6.))
                .bg(h(c.accent))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(gpui_kit::white())
                // `disabled:opacity-40`, `hover:opacity-90`.
                .when(!can_save, |d| {
                    d.opacity(0.4).role(Role::Button).aria_label(SAVE)
                })
                .when(can_save, |d| {
                    d.pressable(Role::Button, SAVE, c.accent)
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.9))
                        .on_click(move |_, _, cx| {
                            weak.update(cx, |v, cx| v.submit(cx)).ok();
                        })
                })
                .child(SharedString::from(SAVE))
                .a11y_disabled(!can_save)
        };
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            weak.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("rename-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .child(
                tagged("rename-form")
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(16.))
                    .child(field)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(cancel)
                            .child(save),
                    ),
            )
            .render(window, cx)
    }
}
