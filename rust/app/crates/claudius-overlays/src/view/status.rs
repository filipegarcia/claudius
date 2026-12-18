//! [`StatusOverlayView`]: `StatusOverlay.tsx` on screen, in the
//! [`Overlay`] frame (520 wide): one row per fact, the label upper-cased
//! in the 140 px column, rules between the rows. The host hands it the
//! session's facts on every render ([`StatusOverlayView::set_facts`]), as
//! ChatSurface re-renders it with `useSession()`'s state.

use std::rc::Rc;

use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};

use super::frame::{Overlay, caps};
use super::style::{Colors, h, tagged};
use crate::frame::FrameProps;
use crate::status::{Row, SUBTITLE, StatusFacts, TITLE, Value, WIDTH, rows};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusEvent {
    Close,
}

pub struct StatusOverlayView {
    facts: StatusFacts,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<StatusEvent> for StatusOverlayView {}

impl StatusOverlayView {
    /// The card over `facts`, holding the focus (so Escape reaches its
    /// frame).
    pub fn new(
        facts: StatusFacts,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        StatusOverlayView {
            facts,
            colors: Colors::of(theme),
            focus,
        }
    }

    pub fn facts(&self) -> &StatusFacts {
        &self.facts
    }

    /// The session's facts now (a re-render with the hook's state).
    pub fn set_facts(&mut self, facts: StatusFacts, cx: &mut Context<Self>) {
        if facts != self.facts {
            self.facts = facts;
            cx.notify();
        }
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
        cx.emit(StatusEvent::Close);
    }

    fn row(&self, i: usize, row: Row) -> AnyElement {
        let c = self.colors;
        let code = |text: String| {
            div()
                .font_family(fonts::MONO)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let value = match row.value {
            Value::Text(t) => div().child(SharedString::from(t)).into_any_element(),
            Value::Code(t) => code(t),
            Value::Muted(t) => div()
                .text_color(h(c.muted))
                .child(SharedString::from(t))
                .into_any_element(),
            Value::Account { label, note } => {
                let mut d = div()
                    .debug_selector(|| "status-account".into())
                    .flex()
                    .flex_wrap()
                    .child(SharedString::from(label));
                if let Some(n) = note {
                    d = d.child(
                        div()
                            .ml(px(4.))
                            .text_color(h(c.muted))
                            .child(SharedString::from(n)),
                    );
                }
                d.into_any_element()
            }
        };
        let label = row.label;
        // `divide-y divide-[var(--border)]`: a rule over every row but the
        // first.
        tagged(SharedString::from(format!("status-row-{i}")))
            .flex()
            .gap(px(12.))
            .px(px(16.))
            .py(px(8.))
            .when(i > 0, |d| d.border_t_1().border_color(h(c.border)))
            .child(
                div()
                    .w(px(140.))
                    .flex_none()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(caps(label)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(value),
            )
            .into_any_element()
    }
}

impl Render for StatusOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let list: Vec<AnyElement> = rows(&self.facts)
            .into_iter()
            .enumerate()
            .map(|(i, r)| self.row(i, r))
            .collect();
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("status-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(
                tagged("status-list")
                    .flex()
                    .flex_col()
                    .text_size(px(14.))
                    .children(list),
            )
            .render(window, cx)
    }
}
