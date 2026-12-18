//! [`OutputStyleOverlayView`]: `OutputStyleOverlay.tsx` on screen, in the
//! [`Overlay`] frame (460 wide): "Loading…" while the session's styles
//! load, then a row per style (the current one checked, a description
//! under each name). A row's click PATCHes the session; while it's out
//! every row is disabled. The view runs its own requests over an
//! [`OverlayData`]; notices go to the host's toast
//! ([`OutputStyleEvent::Notice`], `onNotice`).

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};

use super::frame::Overlay;
use super::style::{Colors, h, icon, tagged};
use crate::data::OverlayData;
use crate::frame::FrameProps;
use crate::output_style::{
    Body, EMPTY, LOADING, OutputStyleModel, Picked, SUBTITLE, StyleRow, TITLE, WIDTH,
};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputStyleEvent {
    /// `onClose` (the X, Escape, the backdrop, a pick that landed).
    Close,
    /// `onNotice(message)`: the chat's toast.
    Notice(String),
}

pub struct OutputStyleOverlayView {
    model: OutputStyleModel,
    data: Arc<dyn OverlayData>,
    colors: Colors,
    focus: FocusHandle,
    /// The load (its `cancelled` flag: dropped with the view).
    _load: Option<Task<()>>,
    pick: Option<Task<()>>,
}

impl EventEmitter<OutputStyleEvent> for OutputStyleOverlayView {}

impl OutputStyleOverlayView {
    /// The picker for `session_id`, its load sent at once (the mount
    /// effect).
    pub fn new(
        session_id: &str,
        data: Arc<dyn OverlayData>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let model = OutputStyleModel::new(session_id);
        let reply = data.output_styles(model.session_id());
        let load = cx.spawn(async move |this, cx| {
            let fetched = reply.await;
            this.update(cx, |this, cx| {
                if let Some(notice) = this.model.on_loaded(&fetched) {
                    cx.emit(OutputStyleEvent::Notice(notice.to_owned()));
                }
                cx.notify();
            })
            .ok();
        });
        OutputStyleOverlayView {
            model,
            data,
            colors: Colors::of(theme),
            focus,
            _load: Some(load),
            pick: None,
        }
    }

    pub fn model(&self) -> &OutputStyleModel {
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

    pub fn focus(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(OutputStyleEvent::Close);
    }

    /// A row's click: `select(style)`.
    pub fn select(&mut self, style: &str, cx: &mut Context<Self>) {
        if self.model.select(style).is_none() {
            return;
        }
        cx.notify();
        let style = style.to_owned();
        let reply = self.data.set_output_style(self.model.session_id(), &style);
        self.pick = Some(cx.spawn(async move |this, cx| {
            let fetched = reply.await;
            this.update(cx, |this, cx| {
                match this.model.on_picked(&style, &fetched) {
                    Picked::Set { notice } => {
                        cx.emit(OutputStyleEvent::Notice(notice));
                        cx.emit(OutputStyleEvent::Close);
                    }
                    Picked::Failed => cx.emit(OutputStyleEvent::Notice(
                        crate::output_style::SET_FAILED.to_owned(),
                    )),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn row(&self, row: StyleRow, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let weak = cx.entity().downgrade();
        let style = row.style.clone();
        let label = row.style.clone();
        let check = icon("Check", 14., h(c.accent))
            .map(|i| i.flex_none().mt(px(2.)))
            .map(|i| if row.current { i } else { i.opacity(0.) });
        let row_id = SharedString::from(format!("output-style-row-{}", row.style));
        let row_sel = row_id.to_string();
        div()
            .id(row_id)
            .debug_selector(move || row_sel)
            .flex()
            .items_start()
            .gap(px(8.))
            .rounded(px(6.))
            .px(px(8.))
            .py(px(8.))
            // The current row's `bg-[var(--panel)]` and the hover's are the
            // panel's own color (the TS's tint doesn't show either).
            .when(row.current, |d| d.bg(h(c.panel)))
            .when(busy, |d| {
                d.opacity(0.5).role(Role::Button).aria_label(label.clone())
            })
            .when(!busy, |d| {
                d.pressable(Role::Button, label, c.accent)
                    .cursor_pointer()
                    .hover(|d| d.bg(h(c.panel)))
                    .on_click(move |_, _, cx| {
                        weak.update(cx, |v, cx| v.select(&style, cx)).ok();
                    })
            })
            .children(check)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .child(SharedString::from(row.style)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(h(c.muted))
                            .child(row.description),
                    ),
            )
            .a11y_disabled(busy)
            .into_any_element()
    }
}

impl Render for OutputStyleOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let note = |sel: &'static str, text: &'static str| {
            tagged(sel)
                .px(px(8.))
                .py(px(12.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(text)
                .into_any_element()
        };
        let busy = self.model.busy().is_some();
        let body: Vec<AnyElement> = match self.model.body() {
            Body::Loading => vec![note("output-style-loading", LOADING)],
            Body::Empty => vec![note("output-style-empty", EMPTY)],
            Body::Rows(rows) => rows.into_iter().map(|r| self.row(r, busy, cx)).collect(),
        };
        let weak = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            weak.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(
            "output-style-overlay-frame",
            FrameProps::with_width(WIDTH),
            c,
            on_close,
        )
        .title(TITLE)
        .subtitle(SUBTITLE)
        .track_focus(&self.focus)
        .child(
            tagged("output-style-overlay")
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(8.))
                .py(px(8.))
                .children(body),
        )
        .render(window, cx)
    }
}
