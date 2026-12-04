//! The prompt thumbnails' lightbox (U05h): `ImageLightbox`
//! (`components/chat/ImageLightbox.tsx:33`), which `InlineUserText` opens
//! when a `[Image #N]` thumbnail is clicked (`UserMessage.tsx:273-278`,
//! `:325-331`). The image shows over the whole window at up to 92% × 86%
//! of it (`max-w-[92vw] max-h-[86vh] object-contain`), its `Image #N`
//! label top left and an X top right; Escape, the X or a click outside
//! the image closes it.
//!
//! The composer has its own (U07c, `claudius-composer`'s `lightbox_view`):
//! the two crates don't depend on each other, so this is a second small
//! copy of the same element.

use std::sync::Arc;

use claudius_gpui_theme::fonts;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, Context, FocusHandle, Image, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, anchored, deferred, div, img, point, px,
};

use super::{TranscriptView, icon};
use crate::rows::{Row, Thumb};

/// What the lightbox shows: a prompt's attached image.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Zoom {
    /// The prompt's message uuid (the lightbox is `InlineUserText`'s state:
    /// it goes when the message does).
    pub uuid: String,
    pub thumb: Thumb,
}

/// `Image #N` (`label={`Image #${lightbox.ordinal}`}`).
pub fn label(ordinal: f64) -> String {
    format!("Image #{}", claudius_core::js_num(ordinal))
}

impl TranscriptView {
    /// A thumbnail's click: its image over the window.
    pub fn open_lightbox(&mut self, uuid: &str, thumb: Thumb, cx: &mut Context<Self>) {
        self.lightbox = Some(Zoom {
            uuid: uuid.to_owned(),
            thumb,
        });
        cx.notify();
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            cx.notify();
        }
    }

    /// The open lightbox's label (`Image #N`).
    pub fn lightbox(&self) -> Option<String> {
        self.lightbox.as_ref().map(|z| label(z.thumb.ordinal))
    }

    /// The lightbox's focus (a thumbnail's click moves the window's there).
    pub fn lightbox_focus(&self) -> &FocusHandle {
        &self.lightbox_focus
    }

    /// Whether the prompt that opened the lightbox is still in the rows
    /// (else the React component holding it unmounted). Like that state,
    /// the image is the one clicked, whatever the prompt shows later.
    pub(super) fn lightbox_still_shown(&self) -> bool {
        let Some(z) = &self.lightbox else {
            return true;
        };
        self.transcript
            .rows
            .iter()
            .any(|r| matches!(r, Row::User(u) if u.uuid == z.uuid))
    }

    /// The overlay (`fixed inset-0 z-[60] bg-black/85 p-4`, portaled to
    /// the body), over everything else in the window.
    pub(super) fn lightbox_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let zoom = self.lightbox.clone()?;
        let image: Option<Arc<Image>> = self.thumb_image(&zoom.thumb);
        let vp = window.viewport_size();
        let white80 = gpui_kit::white().opacity(0.8);
        let black = |pct: f32| gpui_kit::black().opacity(pct / 100.);
        let close = cx.listener(|this, _, _, cx| this.close_lightbox(cx));
        let close_x = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.close_lightbox(cx);
        });
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .id("transcript-lightbox")
                            .debug_selector(|| "transcript-lightbox".into())
                            .track_focus(&self.lightbox_focus)
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(black(85.))
                            .p(px(16.))
                            .on_click(close)
                            .child(
                                div()
                                    .debug_selector(|| "transcript-lightbox-label".into())
                                    .absolute()
                                    .left(px(16.))
                                    .top(px(16.))
                                    .rounded(px(6.))
                                    .bg(black(60.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .font_family(fonts::MONO)
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(white80)
                                    .child(label(zoom.thumb.ordinal)),
                            )
                            .child(
                                div()
                                    .id("transcript-lightbox-close")
                                    .debug_selector(|| "transcript-lightbox-close".into())
                                    .absolute()
                                    .right(px(16.))
                                    .top(px(16.))
                                    .rounded_full()
                                    .bg(black(60.))
                                    .p(px(6.))
                                    .hover(|d| d.bg(black(80.)))
                                    .children(icon("X", 20., white80))
                                    .on_click(close_x),
                            )
                            .child(
                                div()
                                    .id("transcript-lightbox-image")
                                    .debug_selector(|| "transcript-lightbox-image".into())
                                    .rounded(px(8.))
                                    .overflow_hidden()
                                    .shadow_2xl()
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .children(image.map(|i| {
                                        img(i)
                                            .max_w(vp.width * 0.92)
                                            .max_h(vp.height * 0.86)
                                            .object_fit(ObjectFit::Contain)
                                    })),
                            ),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
