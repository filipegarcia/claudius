//! `overflow-y-auto scroll-thin` (app/globals.css:231-242) for a box GPUI
//! draws: a box that scrolls up and down and, while its content is taller
//! than it, shows the stylesheet's tight scrollbar.
//!
//! ```css
//! .scroll-thin::-webkit-scrollbar { width: 8px; height: 8px; }
//! .scroll-thin::-webkit-scrollbar-thumb { background: var(--border); border-radius: 4px; }
//! .scroll-thin::-webkit-scrollbar-thumb:hover { background: color-mix(…) }
//! ```
//!
//! A scrollbar styled this way is not an overlay: it stands inside the
//! box's border, at its right edge, and takes its [`THIN_PX`] from the
//! content's width, so the text wraps that much narrower while the box
//! scrolls. There is no track. The thumb's colours are the theme's
//! `scrollbar_thumb` and `scrollbar_thumb_hover`, which `colors.rs` maps
//! from the same two rules.
//!
//! GPUI knows whether a box scrolls only once it is laid out. So
//! [`ThinScroll`] reads the last frame's answer from the box's scroll
//! handle, and asks for one more frame when this frame's layout gives
//! another.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, DefiniteLength, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window,
    canvas, div, px,
};

/// `.scroll-thin::-webkit-scrollbar { width: 8px }`.
pub const THIN_PX: f32 = 8.;

/// `.scroll-thin::-webkit-scrollbar-thumb { border-radius: 4px }`.
pub const THIN_RADIUS_PX: f32 = 4.;

/// A box that is `overflow-y-auto scroll-thin`: see [`thin_scroll_y`].
#[derive(IntoElement)]
pub struct ThinScroll {
    id: ElementId,
    frame: Div,
    body: Div,
    border: f32,
    bar_selector: Option<SharedString>,
}

/// `body` as an `overflow-y-auto scroll-thin` box: it scrolls up and down
/// (give it its `max_h`), and draws the thin scrollbar while it does.
///
/// `id` is the box's element id, and must be the box's own among all the
/// boxes drawn (it keys the scroll position). The box is drawn inside a
/// frame of its size: a margin of the box goes on the frame
/// ([`ThinScroll::frame`]), and a border's width is told with
/// [`ThinScroll::border`], so the scrollbar stands inside it.
pub fn thin_scroll_y(id: impl Into<ElementId>, body: Div) -> ThinScroll {
    ThinScroll {
        id: id.into(),
        frame: div(),
        body,
        border: 0.,
        bar_selector: None,
    }
}

impl ThinScroll {
    /// Styles the frame around the box: where its margins go.
    pub fn frame(mut self, style: impl FnOnce(Div) -> Div) -> Self {
        self.frame = style(self.frame);
        self
    }

    /// The width of the box's border, which the scrollbar stays inside.
    pub fn border(mut self, width: f32) -> Self {
        self.border = width;
        self
    }

    /// A debug selector for the scrollbar's strip, drawn only while the
    /// box scrolls.
    pub fn bar_selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.bar_selector = Some(selector.into());
        self
    }
}

/// Whether the box `handle` tracks had more content than height when it
/// was last laid out.
fn overflows(handle: &ScrollHandle) -> bool {
    handle.max_offset().y > px(0.)
}

impl RenderOnce for ThinScroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state((self.id.clone(), "thin-scroll"), cx, |_, _| {
                ScrollHandle::default()
            })
            .read(cx)
            .clone();
        let scrolls = overflows(&handle);
        let (thumb, hover) = (cx.theme().scrollbar_thumb, cx.theme().scrollbar_thumb_hover);
        let border = px(self.border);

        let mut body = self.body;
        if scrolls {
            // The scrollbar's width comes off the content's.
            let pad = match body.style().padding.right {
                Some(DefiniteLength::Absolute(pad)) => pad.to_pixels(window.rem_size()),
                _ => px(0.),
            };
            body = body.pr(pad + px(THIN_PX));
        }
        let bar = scrolls.then(|| {
            let selector = self.bar_selector.clone();
            div()
                .absolute()
                .top(border)
                .right(border)
                .bottom(border)
                .w(px(THIN_PX))
                .when_some(selector, |d, s| d.debug_selector(move || s.to_string()))
                .child(
                    Scrollbar::vertical(&handle)
                        .id((self.id.clone(), "thin-scrollbar"))
                        .viewport_from_layout()
                        .mode(ScrollbarMode::Always)
                        .styles(|s| {
                            s.track(|t| t.bg(gpui_kit::transparent_black()).width(px(THIN_PX)))
                                .thumb(|t| {
                                    t.bg(thumb)
                                        .width(px(THIN_PX))
                                        .inset(px(0.))
                                        .radius(px(THIN_RADIUS_PX))
                                        .min_length(px(THIN_PX))
                                })
                                .thumb_hover(|t| t.bg(hover))
                                .thumb_active(|t| t.bg(hover))
                        }),
                )
        });
        // After the box is laid out: a frame that drew the wrong answer
        // is followed by one that draws the right one.
        let check = canvas(
            {
                let handle = handle.clone();
                move |_, window, _| {
                    if overflows(&handle) != scrolls {
                        window.request_animation_frame();
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        self.frame
            .relative()
            .child(body.id(self.id).overflow_y_scroll().track_scroll(&handle))
            .children(bar)
            .child(check)
    }
}
