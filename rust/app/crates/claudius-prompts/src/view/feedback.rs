//! The cards' feedback fields (U43a1, U43b): the plan card's "Tell Claude
//! what to change" (PlanOverlay.tsx:159-180) and the permission card's
//! deny feedback (PermissionPrompt.tsx:672-685), which have the same label
//! and textarea classes and `rows={2}`:
//!
//! - the label, `mb-1 block text-[10px] uppercase tracking-wide
//!   text-[var(--muted)]`;
//! - the box, `w-full resize-none rounded-md border border-[var(--border)]
//!   bg-[var(--panel-2)] p-2 text-xs focus:border-[var(--accent)]/60
//!   focus:outline-none`, an inline-block in a line of the page's 16 px
//!   Geist at 1.5.
//!
//! Headless Chromium (`rust/scripts/plan-editor-clip.test.mjs`, both cards
//! on static pages over the compiled globals.css and the bundled Geist):
//! the label 15 px tall with 0.25 px after each character; the box 50 px
//! tall (1 + 8 + 2 x 16 + 8 + 1), 6 px corners, its text 12 px Geist on 16
//! px lines from 9 px in, `color: inherit` (--foreground) on --panel-2,
//! the border --border and, with the focus, `--accent` at 60% over the
//! box's background, no outline; then the 7 px the line descends below the
//! box. Natively the box was gpui-component's default Medium input (10 /
//! 8 px of padding, 14 px text on 20 px lines, the input theme's colours
//! and focus ring) and the label had no tracking.
//!
//! U21c2t: scrolled, Chromium's text runs through the box's padding to the
//! border, and it wraps 18 px inside the box (the border and the padding;
//! macOS's overlay scrollbar takes no width). The input pads its text
//! itself (gpui-base's caller padding), so it fills the box inside the
//! border: it clipped its text, and drew its scrollbar, 6 px inside the
//! box when the box padded part of the 8, and wrapped 10 px short.

use claudius_a11y::tab_leaves;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::{
    App, Div, Edges, Entity, Focusable as _, Hsla, InteractiveElement as _, MouseButton,
    ParentElement as _, Pixels, SharedString, Styled as _, Window, div, px, relative,
};

use super::style::{Colors, PAGE_LEADING, a, h};

/// The label's size (`text-[10px]`; the page's 1.5 makes its line 15 px).
pub const LABEL_TEXT: f32 = 10.;
/// The label's `mb-1`.
pub const LABEL_GAP: f32 = 4.;
/// The box's height: `rows={2}` of `text-xs` (16 px lines) inside `p-2`
/// and a 1 px `border`, 50 px in Chromium (U43a).
pub const BOX_H: f32 = 50.;
/// What the field's line box adds under its box: the textarea is
/// `inline-block` with its baseline at its bottom edge, so the parent's
/// line (the page's 16 px Geist at 1.5) descends 7 px below it, before
/// what follows (the plan's hint or the row's end, the deny panel's `mt-2`
/// buttons). Chromium: the plan's row 89 px, the deny panel 139 (132 with
/// the box a block).
pub const LINE_DESCENT: f32 = 7.;
/// `text-xs`: 12 px on 16 px lines.
pub const TEXT: f32 = 12.;
pub const LEADING: f32 = 16.;
/// The box's 1 px `border`.
pub const BORDER: f32 = 1.;
/// `p-2`, all round.
pub const PADDING: f32 = 8.;
/// `rounded-md`.
pub const RADIUS: f32 = 6.;
/// Where the text starts, from the box's outer edges: the border and `p-2`.
pub const INSET: f32 = BORDER + PADDING;

/// The input's padding, the box's `p-2`: the input pads its own text (a
/// caller padding, U21c2t), so its text scrolls through the padding to the
/// border, its scrollbar runs down the border's inside, and it wraps at the
/// box less the border and padding, as the textarea. (gpui-component pads
/// by its size, and no size pads 8 px all round.) Set on the state:
/// `TextareaState::padding`.
pub fn padding() -> Edges<Pixels> {
    Edges::all(px(PADDING))
}

/// The box's border: `border-[var(--border)]`, and
/// `focus:border-[var(--accent)]/60` while the textarea has the focus
/// (Chromium draws it over the box's own background, as GPUI does).
pub fn border(c: &Colors, focused: bool) -> Hsla {
    if focused {
        a(c.accent, 60.)
    } else {
        h(c.border)
    }
}

/// The label over a box: `text`, upper-cased and tracked, in a box
/// `selector` names; its text alone is `{selector}-text` (it sits in a
/// flex row, so that box is the text's width).
pub fn label(text: &str, selector: &'static str, c: &Colors) -> Div {
    div()
        .debug_selector(move || selector.into())
        .flex()
        .mb(px(LABEL_GAP))
        .text_size(px(LABEL_TEXT))
        .line_height(relative(PAGE_LEADING))
        .text_color(h(c.muted))
        .child(
            div()
                .debug_selector(move || format!("{selector}-text"))
                .child(tracked(
                    SharedString::from(text.to_uppercase()),
                    TRACKING_WIDE,
                )),
        )
}

/// The box `selector` names around `input` (`name` to a screen reader, its
/// `<label>`), in its line box (padded
/// [`LINE_DESCENT`] below: a margin would collapse through a parent's
/// bottom). The input draws no frame of its own (`appearance(false)`: no
/// border, ring or background): the box paints them, and the input fills
/// it inside the border, padding its text [`PADDING`] itself
/// ([`padding`], set on `input`). Its type is set on the textarea: the
/// input's frame takes only its own style. A press on the box's border
/// focuses the input too.
pub fn textarea(
    input: &Entity<TextareaState>,
    name: &'static str,
    selector: &'static str,
    c: &Colors,
    window: &Window,
    cx: &App,
) -> Div {
    let handle = input.focus_handle(cx);
    let focused = handle.is_focused(window);
    div().pb(px(LINE_DESCENT)).child(
        tab_leaves(div())
            .debug_selector(move || selector.into())
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&handle, cx);
            })
            .h(px(BOX_H))
            .border_1()
            .border_color(border(c, focused))
            .rounded(px(RADIUS))
            .bg(h(c.panel_2))
            .child(
                Textarea::new(input)
                    .aria_label(name)
                    .appearance(false)
                    .text_size(px(TEXT))
                    .line_height(px(LEADING))
                    .text_color(h(c.foreground))
                    .h_full(),
            ),
    )
}
