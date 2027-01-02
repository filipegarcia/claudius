//! One lightbox for the transcript and the composer (U05h, U05n):
//! `ImageLightbox` (`components/chat/ImageLightbox.tsx:33`). The TS mounts
//! the same component from a prompt's `[Image #N]` thumbnail
//! (`UserMessage.tsx:273-278`, `:325-331`) and from the composer's
//! attached-image chip (`PromptInput.tsx:1978`, `:2006-2011`), both with
//! `src` (the image), `label` (`Image #N`) and `onClose`.
//! [`image_lightbox`] is that element, and claudius-composer draws it too.
//!
//! The image shows over the whole window (`fixed inset-0`, portaled to the
//! body: a deferred element anchored at the window's origin) at up to
//! 92% × 86% of it ([`image_max`]), its label top left and an X top right.
//! The X or a click outside the image closes it; a click on the image
//! doesn't. Escape closes it in the window it is drawn in, and goes no
//! further ([`closes_on`]). Each caller moves the window's focus to the
//! element on the click that opens it, as the clicked `<button>` takes it
//! in the TS (so a focused composer box doesn't see the keys meanwhile).

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role as AxRole};
use claudius_dialog::FocusLoan;
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::{fonts, icons};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, App, Context, FocusHandle, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, anchored, deferred,
    div, point, px, size,
};

use super::TranscriptView;
use crate::cards::Card;
use crate::rows::{AssistantBlock, Row, Thumb};

/// What the transcript's lightbox shows: a prompt's attached image
/// (`UserMessage.tsx:325`) or a tool card's file preview
/// (`FilePreview.tsx:104`).
#[derive(Clone, Debug)]
pub(super) enum Zoom {
    Thumb {
        /// The prompt's message uuid (the lightbox is `InlineUserText`'s
        /// state: it goes when the message does).
        uuid: String,
        thumb: Thumb,
    },
    FilePreview {
        /// The preview card's key (`FilePreviewCard::key`): the lightbox
        /// goes when that preview leaves the rows.
        key: String,
        /// The file basename (`FilePreview.tsx:106` `label={fileName}`).
        file_name: String,
        /// The card's picture URL: its image is the cards' (GF285).
        url: String,
    },
    /// A reply image card's zoom (`MarkdownFilePreview`, Markdown.tsx:271,
    /// U21p11f2b): `<ImageLightbox src={imageSrc} label={alt ||
    /// fileName}>`.
    Markdown {
        /// The reply's uuid (the card's state goes when the row does).
        row: String,
        /// The card's preview URL: its image is the cards' (it shows once
        /// fetched).
        url: String,
        label: String,
    },
}

/// `Image #N`: both callers' `label={`Image #${lightbox.ordinal}`}`
/// (`UserMessage.tsx:328`, `PromptInput.tsx:2009`), the number as JS
/// prints it.
pub fn label(ordinal: f64) -> String {
    let n = if ordinal.is_nan() {
        "NaN".to_owned()
    } else if ordinal.is_infinite() {
        if ordinal > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned()
    } else {
        claudius_agent::js::number_to_string(ordinal)
    };
    format!("Image #{n}")
}

/// The corner label (`{label && …}`, ImageLightbox.tsx:55): none for a
/// missing or empty one.
pub fn corner_label(label: Option<&str>) -> Option<&str> {
    label.filter(|l| !l.is_empty())
}

/// The X's name (`aria-label="Close"`, ImageLightbox.tsx:67).
pub const CLOSE_NAME: &str = "Close";

/// The dialog's name: `aria-label={label ? `Image preview ${label}` :
/// "Image preview"}` (ImageLightbox.tsx:53), `label` being the corner
/// label ([`corner_label`]: an empty one is falsy too).
pub fn dialog_name(label: Option<&str>) -> String {
    match corner_label(label) {
        Some(l) => format!("Image preview {l}"),
        None => "Image preview".to_owned(),
    }
}

/// The image's largest size in a `viewport`: `max-w-[92vw] max-h-[86vh]`
/// (ImageLightbox.tsx:76), its aspect kept (`object-contain`).
pub fn image_max(viewport: Size<Pixels>) -> Size<Pixels> {
    size(viewport.width * 0.92, viewport.height * 0.86)
}

/// The picture's size for its `intrinsic` one: `max-w-[92vw] max-h-[86vh]`
/// on an `<img>` (ImageLightbox.tsx:76) scale a replaced element down with
/// its aspect kept, and never up (CSS 2.1 §10.4). GPUI's `img` would keep
/// its intrinsic height under a narrower `max_w`, leaving a letterboxed
/// box (its shadow, its click) bigger than the picture.
pub fn picture_size(intrinsic: Size<Pixels>, viewport: Size<Pixels>) -> Size<Pixels> {
    let max = image_max(viewport);
    let scale = (max.width / intrinsic.width)
        .min(max.height / intrinsic.height)
        .min(1.0);
    size(intrinsic.width * scale, intrinsic.height * scale)
}

/// An image's intrinsic size from its bytes (claudius-core's `image-size`
/// port), upright, `None` when it can't tell or a side isn't a positive
/// number.
fn intrinsic(picture: &Picture) -> Option<Size<Pixels>> {
    let s = claudius_core::image_size::image_size(picture.image().bytes()).ok()?;
    let (mut w, mut h) = (s.width?, s.height?);
    if picture.is_turned() {
        std::mem::swap(&mut w, &mut h);
    }
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then(|| size(px(w as f32), px(h as f32)))
}

/// The lightbox's window `keydown` listener (ImageLightbox.tsx:34-39):
/// `e.key === "Escape"` closes it, in the window that listener is on: the
/// one the lightbox is drawn in (`drawn_in`; `None` before its first frame,
/// as the listener is an effect registered after the first commit).
pub fn closes_on<W: PartialEq>(key: &str, drawn_in: Option<W>, pressed_in: W) -> bool {
    key == "escape" && drawn_in == Some(pressed_in)
}

/// `ImageLightbox` (ImageLightbox.tsx:47-80): the backdrop
/// (`fixed inset-0 z-[60] flex items-center justify-center bg-black/85
/// p-4`) over everything in the window, which closes on a click
/// (`onClick={onClose}`); the label (`absolute left-4 top-4 rounded-md
/// bg-black/60 px-2 py-1 font-mono text-xs text-white/80`, clicks pass
/// through it); the X (`absolute right-4 top-4 rounded-full bg-black/60
/// p-1.5 text-white/80 hover:bg-black/80 hover:text-white`, a 20 px icon,
/// its click going no further); the image (`rounded-lg shadow-2xl`, a
/// click on it kept from the backdrop). `image` is `None` when its bytes are
/// no picture GPUI reads. `id` names the element and its parts for
/// tests (`<id>`, `<id>-label`, `<id>-close`, `<id>-image`); `focus` is
/// the handle the opening click moved the window's focus to.
///
/// To VoiceOver and the keyboard (U22e1) it is the TS's markup: the
/// backdrop a modal Dialog named `Image preview <label>` (`role="dialog"
/// aria-modal="true" aria-label`, :51-53), and the X a Button named
/// "Close" (`aria-label="Close"`, :67), the next tab stop after `focus`.
/// The backdrop's own click and the image's swallow are no controls in the
/// TS either (`<div onClick>`, `<img onClick>`): they stay plain clicks.
/// The X's ring is the lightbox's white, on its black in every theme.
pub fn image_lightbox(
    id: &'static str,
    image: Option<Picture>,
    label: Option<SharedString>,
    focus: &FocusHandle,
    window: &Window,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let vp = window.viewport_size();
    let max = image_max(vp);
    let white = gpui_kit::white();
    let white80 = white.opacity(0.8);
    let black = |pct: f32| gpui_kit::black().opacity(pct / 100.);
    let on_close = Rc::new(on_close);
    let close = on_close.clone();
    let label = corner_label(label.as_deref()).map(str::to_owned);
    let name = dialog_name(label.as_deref());
    let alt = label.clone().unwrap_or_default();
    // In place of a picture that can't be drawn: its label.
    let broken = move || {
        div()
            .debug_selector(move || format!("{id}-broken"))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(8.))
            .text_size(px(12.))
            .text_color(white80)
            .child(alt.clone())
            .into_any_element()
    };
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(px(0.), px(0.)))
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .track_focus(focus)
                    .role(AxRole::Dialog)
                    .aria_label(name)
                    .occlude()
                    .w(vp.width)
                    .h(vp.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(black(85.))
                    .p(px(16.))
                    .on_click(move |_, window, cx| close(window, cx))
                    .children(label.map(|l| {
                        div()
                            .debug_selector(move || format!("{id}-label"))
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
                            .child(l)
                    }))
                    .child(
                        div()
                            .id((id, 1usize))
                            .debug_selector(move || format!("{id}-close"))
                            .pressable(AxRole::Button, CLOSE_NAME, Ring::from(white))
                            .absolute()
                            .right(px(16.))
                            .top(px(16.))
                            .rounded_full()
                            .bg(black(60.))
                            .p(px(6.))
                            // The icon takes the text colour, so the hover
                            // whitens it.
                            .text_color(white80)
                            .hover(move |d| d.bg(black(80.)).text_color(white))
                            .children(icons::icon("X").map(|i| Icon::new(i).size(px(20.))))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                on_close(window, cx);
                            })
                            .a11y(),
                    )
                    .child(
                        div()
                            .id((id, 2usize))
                            .debug_selector(move || format!("{id}-image"))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .shadow_2xl()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(match image {
                                Some(i) => {
                                    let fit = intrinsic(&i).map(|n| picture_size(n, vp));
                                    i.img()
                                        .max_w(max.width)
                                        .max_h(max.height)
                                        .rounded(px(8.))
                                        .when_some(fit, |img, s| img.w(s.width).h(s.height))
                                        .object_fit(ObjectFit::Contain)
                                        .with_fallback(broken)
                                        .into_any_element()
                                }
                                None => broken(),
                            }),
                    )
                    .a11y_modal(true),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

impl TranscriptView {
    /// A thumbnail's click: its image over the window.
    pub fn open_lightbox(&mut self, uuid: &str, thumb: Thumb, cx: &mut Context<Self>) {
        self.lightbox = Some(Zoom::Thumb {
            uuid: uuid.to_owned(),
            thumb,
        });
        cx.notify();
    }

    /// A file preview's zoom button (`FilePreview.tsx:77`, `:104`): its
    /// image over the window, labelled with its file name.
    pub fn open_file_preview_lightbox(
        &mut self,
        key: String,
        file_name: String,
        url: String,
        cx: &mut Context<Self>,
    ) {
        self.lightbox = Some(Zoom::FilePreview {
            key,
            file_name,
            url,
        });
        cx.notify();
    }

    /// A reply image card's zoom button: its image over the window,
    /// labelled `alt || fileName`.
    pub fn open_markdown_lightbox(
        &mut self,
        row: String,
        url: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.lightbox = Some(Zoom::Markdown { row, url, label });
        cx.notify();
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            if let Some(loan) = self.lightbox_loan.take() {
                loan.give_back_later(cx);
            }
            cx.notify();
        }
    }

    /// A click opened the lightbox: it takes the focus until it closes
    /// (GF628).
    pub(super) fn focus_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lightbox_loan = Some(FocusLoan::take(&self.lightbox_focus, window, cx));
    }

    /// The open lightbox's label (`Image #N` for a prompt thumbnail, or the
    /// file basename for a file preview).
    pub fn lightbox(&self) -> Option<String> {
        self.lightbox.as_ref().map(|z| match z {
            Zoom::Thumb { thumb, .. } => label(thumb.ordinal),
            Zoom::FilePreview { file_name, .. } => file_name.clone(),
            Zoom::Markdown { label, .. } => label.clone(),
        })
    }

    /// The lightbox's focus (a thumbnail's click moves the window's there).
    pub fn lightbox_focus(&self) -> &FocusHandle {
        &self.lightbox_focus
    }

    /// Whether `key` pressed in `window` closes the open lightbox
    /// ([`closes_on`]).
    pub(super) fn lightbox_closes_on(&self, key: &str, window: &Window) -> bool {
        self.lightbox.is_some() && closes_on(key, self.window, window.window_handle())
    }

    /// Whether the prompt or file preview that opened the lightbox is still
    /// in the rows (else the React component holding it unmounted). Like
    /// that state, the image is the one clicked, whatever the row shows later.
    pub(super) fn lightbox_still_shown(&self) -> bool {
        let Some(z) = &self.lightbox else {
            return true;
        };
        match z {
            Zoom::Thumb { uuid, .. } => self
                .transcript
                .rows
                .iter()
                .any(|r| matches!(r, Row::User(u) if u.uuid == *uuid)),
            Zoom::Markdown { row, .. } => self
                .transcript
                .rows
                .iter()
                .any(|r| matches!(r, Row::Assistant(a) if a.uuid == *row)),
            Zoom::FilePreview { key, .. } => self.transcript.rows.iter().any(|r| {
                let Row::Assistant(a) = r else {
                    return false;
                };
                a.blocks.iter().any(|b| {
                    matches!(
                        b,
                        AssistantBlock::Tool(t)
                            if matches!(
                                &t.card,
                                Card::Call(c) if c.preview.as_ref().is_some_and(|p| p.key == *key)
                            )
                    )
                })
            }),
        }
    }

    /// The open lightbox ([`image_lightbox`]).
    pub(super) fn lightbox_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(zoom) = self.lightbox.clone() else {
            self.lightbox_picture = None;
            return None;
        };
        let (image, lbl) = match zoom {
            Zoom::Thumb { thumb, .. } => (self.thumb_image(&thumb, cx), label(thumb.ordinal)),
            Zoom::FilePreview {
                url,
                file_name: label,
                ..
            }
            | Zoom::Markdown { url, label, .. } => (
                super::preview_view::lock(&self.previews).image(&url, cx),
                label,
            ),
        };
        self.lightbox_picture = image.map(|p| p.full(cx));
        let image = self.lightbox_picture.clone();
        let this = cx.entity().downgrade();
        Some(image_lightbox(
            "transcript-lightbox",
            image,
            Some(lbl.into()),
            &self.lightbox_focus,
            window,
            move |_, cx| {
                let _ = this.update(cx, |v, cx| v.close_lightbox(cx));
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_image_and_the_ordinal_as_js_prints_it() {
        // `label={`Image #${lightbox.ordinal}`}` (UserMessage.tsx:328,
        // PromptInput.tsx:2009).
        assert_eq!(label(1.0), "Image #1");
        assert_eq!(label(12.0), "Image #12");
        assert_eq!(label(-0.0), "Image #0");
        assert_eq!(label(1.5), "Image #1.5");
        assert_eq!(label(1e21), "Image #1e+21");
        assert_eq!(label(f64::NAN), "Image #NaN");
        assert_eq!(label(f64::INFINITY), "Image #Infinity");
        assert_eq!(label(f64::NEG_INFINITY), "Image #-Infinity");
    }

    #[test]
    fn the_corner_label_shows_only_a_non_empty_label() {
        // `{label && <span …>{label}</span>}` (ImageLightbox.tsx:55).
        assert_eq!(corner_label(Some("Image #3")), Some("Image #3"));
        assert_eq!(corner_label(Some("")), None);
        assert_eq!(corner_label(None), None);
    }

    #[test]
    fn the_dialog_is_named_image_preview_and_its_label() {
        // ImageLightbox.tsx:53.
        assert_eq!(dialog_name(Some("Image #3")), "Image preview Image #3");
        assert_eq!(dialog_name(Some("")), "Image preview");
        assert_eq!(dialog_name(None), "Image preview");
    }

    #[test]
    fn the_picture_scales_down_with_its_aspect_and_never_up() {
        // An `<img>` under `max-w-[92vw] max-h-[86vh]` (ImageLightbox.tsx:76):
        // 920 x 430 at most in a 1000 x 500 viewport.
        let vp = size(px(1000.), px(500.));
        let fit = |w: f32, h: f32| picture_size(size(px(w), px(h)), vp);
        assert_eq!(fit(400., 300.), size(px(400.), px(300.)), "fits: as is");
        assert_eq!(fit(1840., 460.), size(px(920.), px(230.)), "too wide");
        assert_eq!(fit(500., 1000.), size(px(215.), px(430.)), "too tall");
        assert_eq!(
            fit(2000., 1000.),
            size(px(860.), px(430.)),
            "both, the height wins"
        );
        assert_eq!(
            fit(4600., 1000.),
            size(px(920.), px(200.)),
            "both, the width wins"
        );
    }

    #[test]
    fn escape_closes_it_in_the_window_it_is_drawn_in() {
        // `if (e.key === "Escape") onClose()` on that window's `keydown`
        // (ImageLightbox.tsx:35-38), registered once it has committed.
        assert!(closes_on("escape", Some(1), 1));
        assert!(!closes_on("escape", Some(1), 2), "another window's key");
        assert!(!closes_on("escape", None, 1), "not drawn yet");
        assert!(!closes_on("enter", Some(1), 1));
        assert!(
            !closes_on("Escape", Some(1), 1),
            "GPUI's key names are lower case"
        );
    }

    #[test]
    fn the_image_is_at_most_92_by_86_percent_of_the_viewport() {
        // `max-h-[86vh] max-w-[92vw]` (ImageLightbox.tsx:76).
        assert_eq!(
            image_max(size(px(1000.), px(500.))),
            size(px(920.), px(430.))
        );
    }
}
