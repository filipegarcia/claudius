//! The icon section (WorkspaceForm.tsx:350-477) as an element over an
//! [`IconPicker`]: the Letter / Image toggle, then the letter swatch, its
//! field and the eight colors, or the image preview and "Choose image…".
//! Its host owns the letter field and handles the [`IconAction`]s; the
//! Workspace settings page (U25) draws the same section.

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role, scroll};
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{fonts, inner_radius};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, Entity, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, px,
};

use super::{Colors, h, hex, hit, icon, input_frame, label, step, tag, tooltip};
use crate::form::{IconKind, IconPicker};
use crate::types::PRESET_COLORS;

/// A click in the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconAction {
    Kind(IconKind),
    Color(String),
    /// "Choose image…": the platform's open dialog.
    ChooseImage,
    /// The pending image's ✕.
    RemoveImage,
}

/// The handler the host gives.
pub type OnIcon = Rc<dyn Fn(IconAction, &mut Window, &mut App)>;

/// The section. `pending` is the picked image decoded, `current` the
/// workspace's uploaded one (edit).
pub fn icon_section(
    p: &IconPicker,
    letter: Option<&Entity<InputState>>,
    pending: Option<Picture>,
    current: Option<Picture>,
    c: &Colors,
    on: OnIcon,
) -> Div {
    icon_section_with(
        p,
        letter,
        pending,
        current,
        c,
        on,
        label("Icon", c),
        "PNG / JPEG / WebP, \u{2264}2 MB",
    )
}

/// [`icon_section`] under the host's own label and image hint: the
/// Workspace settings page (U25) titles it `text-[11px] font-medium` and
/// writes "PNG / JPEG / WebP, ≤ 2 MB" (page.tsx:476, 596).
#[allow(clippy::too_many_arguments)]
pub fn icon_section_with(
    p: &IconPicker,
    letter: Option<&Entity<InputState>>,
    pending: Option<Picture>,
    current: Option<Picture>,
    c: &Colors,
    on: OnIcon,
    title: Div,
    hint: &'static str,
) -> Div {
    let kind_button = |kind: IconKind, glyph: &'static str, text: &'static str| {
        let on = on.clone();
        let sel = p.kind == kind;
        let id = if kind == IconKind::Letter {
            "icon-kind-letter"
        } else {
            "icon-kind-image"
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(if sel { h(c.accent) } else { h(c.border) })
            .bg(if sel { h(c.panel_2) } else { h(c.panel) })
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .cursor_pointer()
            .child(icon(glyph, 12., h(c.foreground)))
            .child(text)
            // WorkspaceForm.tsx:353-374 (page.tsx:479-502): named by its text.
            .pressable(Role::Button, text, c.accent)
            .on_click(move |_, window, cx| on(IconAction::Kind(kind), window, cx))
            .a11y()
    };
    let toggle = div()
        .flex()
        .gap(px(8.))
        .child(kind_button(IconKind::Letter, "Type", "Letter"))
        .child(kind_button(IconKind::Image, "ImageIcon", "Image"));
    let body = match p.kind {
        IconKind::Letter => {
            let mut swatches = div().flex().gap(px(4.));
            for col in PRESET_COLORS {
                let on = on.clone();
                let chosen = col == p.color;
                let fill = hex(col).unwrap_or(h(c.accent));
                swatches = swatches.child(
                    hit(format!("icon-color-{}", &col[1..]))
                        .size(px(16.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(fill)
                        .bg(fill)
                        .cursor_pointer()
                        .when(chosen, |d| {
                            // `ring-2 ring-[var(--foreground)] ring-offset-2`.
                            d.relative().child(
                                div()
                                    .absolute()
                                    .left(px(-4.))
                                    .top(px(-4.))
                                    .size(px(24.))
                                    .rounded(px(6.))
                                    .border_2()
                                    .border_color(h(c.foreground)),
                            )
                        })
                        // WorkspaceForm.tsx:392-400 (page.tsx:520-530): a
                        // `<button>` with no text, label or title, so it
                        // has no name. The swatch fills its box: the ring
                        // goes around it.
                        .pressable(Role::Button, "", Ring::from(c.accent).outer())
                        .on_click(move |_, window, cx| {
                            on(IconAction::Color(col.to_owned()), window, cx)
                        })
                        .a11y(),
                );
            }
            // (Tab's focus scrolls the letter field's frame into view, U22k2e.)
            let field = letter.map(|i| {
                // `w-16 px-2 py-1 font-mono text-xs` (WorkspaceForm.tsx:406):
                // the frame draws the box around a bare line (U21p13n).
                scroll::field(
                    input_frame("icon-letter", c)
                        .w(px(64.))
                        .px(px(8.))
                        .py(px(4.))
                        .font_family(fonts::MONO)
                        .child(TextBox::XS.mono().bare(Input::new(i))),
                )
            });
            div()
                .mt(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    tag(div(), "icon-swatch")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(48.))
                        .rounded(px(8.))
                        .bg(hex(&p.color).unwrap_or(h(c.accent)))
                        .text_color(h(step("white")))
                        .text_size(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(p.swatch_text().to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(field)
                        .child(swatches),
                )
        }
        IconKind::Image => {
            let frame = |d: Div| {
                d.size(px(48.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(h(c.border))
                    .overflow_hidden()
            };
            let frame_inner = inner_radius(px(8.), px(1.));
            // A picture that can't be drawn.
            let muted = h(c.muted);
            let broken = move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("ImageIcon", 20., muted))
                    .into_any_element()
            };
            let preview = match (&p.pending, pending, current) {
                (Some(_), Some(image), _) => {
                    let on = on.clone();
                    tag(div(), "icon-pending")
                        .relative()
                        .child(
                            frame(div()).child(
                                image
                                    .img()
                                    .size_full()
                                    .rounded(frame_inner)
                                    .object_fit(gpui_kit::ObjectFit::Cover)
                                    .with_fallback(broken),
                            ),
                        )
                        .child(
                            hit("icon-remove")
                                .absolute()
                                .right(px(-6.))
                                .top(px(-6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(16.))
                                .rounded_full()
                                .border_1()
                                .border_color(h(c.border))
                                .bg(h(c.panel))
                                .cursor_pointer()
                                .child(icon("X", 10., h(c.muted)))
                                .tooltip(tooltip("Remove".into()))
                                // WorkspaceForm.tsx:430-440 (page.tsx:563-573):
                                // an icon button, named by its `title`.
                                .pressable(Role::Button, "Remove", c.accent)
                                .on_click(move |_, window, cx| {
                                    on(IconAction::RemoveImage, window, cx)
                                })
                                .a11y(),
                        )
                }
                (None, _, Some(image)) => tag(frame(div()), "icon-current").child(
                    image
                        .img()
                        .size_full()
                        .rounded(frame_inner)
                        .object_fit(gpui_kit::ObjectFit::Cover)
                        .with_fallback(broken),
                ),
                _ => tag(div(), "icon-empty")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(48.))
                    .rounded(px(8.))
                    .border_1()
                    .border_dashed()
                    .border_color(h(c.border))
                    .child(icon("ImageIcon", 20., h(c.muted))),
            };
            let on = on.clone();
            let (panel, panel_2) = (h(c.panel), h(c.panel_2));
            div()
                .mt(px(8.))
                .flex()
                .items_start()
                .gap(px(12.))
                .child(preview)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            hit("icon-choose")
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(panel_2)
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .hover(move |d| d.bg(panel))
                                .child("Choose image\u{2026}")
                                // WorkspaceForm.tsx:455-461 (page.tsx:588-594).
                                .pressable(Role::Button, "Choose image\u{2026}", c.accent)
                                .on_click(move |_, window, cx| {
                                    on(IconAction::ChooseImage, window, cx)
                                })
                                .a11y(),
                        )
                        .child(div().text_size(px(11.)).text_color(h(c.muted)).child(hint)),
                )
        }
    };
    div().child(title).child(toggle).child(body)
}
