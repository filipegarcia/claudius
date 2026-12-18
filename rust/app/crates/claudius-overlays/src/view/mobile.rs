//! [`MobileQrOverlayView`]: `MobileQrOverlay.tsx` on screen, in the
//! [`Overlay`] frame (360 wide): the hint, the QR code on its white card
//! (the SVG's modules painted 176 px square inside `p-3`), and the URL as a
//! link ([`MobileEvent::OpenLink`]: `target="_blank"`, the platform's
//! browser).

use std::rc::Rc;

use claudius_a11y::{Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui_kit::{
    App, Bounds, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, fill, point, px, size,
};

use super::frame::Overlay;
use super::style::{Colors, h, tagged};
use crate::frame::FrameProps;
use crate::mobile::{DRAWN, HINT, PAD, QrMatrix, SUBTITLE, TITLE, WIDTH, qr};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MobileEvent {
    /// `onClose` (the X, Escape, the backdrop).
    Close,
    /// The link's click: open `url` in the platform's browser.
    OpenLink(String),
}

pub struct MobileQrOverlayView {
    url: String,
    /// `useMemo(() => qrSvgTag(url, 5), [url])`.
    code: Option<QrMatrix>,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<MobileEvent> for MobileQrOverlayView {}

impl MobileQrOverlayView {
    pub fn new(url: &str, theme: ThemeName, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        MobileQrOverlayView {
            url: url.to_owned(),
            code: qr(url),
            colors: Colors::of(theme),
            focus,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The code's modules.
    pub fn code(&self) -> Option<&QrMatrix> {
        self.code.as_ref()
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
        cx.emit(MobileEvent::Close);
    }

    /// The link's click.
    pub fn open_link(&mut self, cx: &mut Context<Self>) {
        cx.emit(MobileEvent::OpenLink(self.url.clone()));
    }
}

impl Render for MobileQrOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let code = self.code.clone();
        // The SVG: its white rect, then a square per dark module.
        let picture = canvas(
            |_, _, _| {},
            move |bounds: Bounds<gpui_kit::Pixels>, _, window, _| {
                window.paint_quad(fill(bounds, gpui_kit::white()));
                let Some(q) = &code else { return };
                let (module, margin) = q.scale();
                for (row, col, len) in q.runs() {
                    let at = point(
                        bounds.origin.x + px(margin + col as f32 * module),
                        bounds.origin.y + px(margin + row as f32 * module),
                    );
                    let sz = size(px(module * len as f32), px(module));
                    window.paint_quad(fill(Bounds::new(at, sz), gpui_kit::black()));
                }
            },
        )
        .size(px(DRAWN));
        let weak = cx.entity().downgrade();
        let link = {
            let weak = weak.clone();
            div()
                .id("mobile-link")
                .debug_selector(|| "mobile-link".into())
                .max_w_full()
                .text_center()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(h(c.accent))
                .pressable(Role::Link, self.url.clone(), c.accent)
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(SharedString::from(self.url.clone()))
                .on_click(move |_, _, cx| {
                    weak.update(cx, |v, cx| v.open_link(cx)).ok();
                })
        };
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            weak.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("mobile-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(20.))
                    .child(
                        div()
                            .text_center()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(h(c.muted))
                            .child(HINT),
                    )
                    .child(
                        tagged("mobile-qr")
                            .rounded(px(8.))
                            .bg(gpui_kit::white())
                            .p(px(PAD))
                            .child(picture),
                    )
                    .child(link),
            )
            .render(window, cx)
    }
}
