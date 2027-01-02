//! `MoveSessionsPrompt` (MoveSessionsPrompt.tsx) as an element over a
//! [`MoveSessionsPreview`], for the Workspace settings page (U25): its host
//! handles the three answers.

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::fonts;
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, FocusHandle, FontWeight, HighlightStyle, InteractiveElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, px,
};

use super::{Colors, a, h, hit, icon, step, tag};
use crate::move_sessions::MoveSessionsPreview;
use claudius_theme::Rgba;

/// An answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveAnswer {
    Move,
    Keep,
    Cancel,
}

pub type OnMove = Rc<dyn Fn(MoveAnswer, &mut Window, &mut App)>;

fn warning(selector: &str, text: String) -> Div {
    tag(div(), selector)
        .flex()
        .items_start()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(a(step("amber-500"), 40.))
        .bg(a(step("amber-500"), 10.))
        .px(px(12.))
        .py(px(8.))
        .text_color(h(step("amber-200")))
        .child(
            div()
                .mt(px(2.))
                .child(icon("AlertTriangle", 14., h(step("amber-200")))),
        )
        .child(div().flex_1().min_w_0().child(text))
}

/// The prompt (`Overlay` 520px, "Root folder changed").
pub fn move_sessions_prompt(
    p: &MoveSessionsPreview,
    c: &Colors,
    on: OnMove,
    // `moveRef`: the Move button, which the host focuses as it opens.
    confirm: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (before, bold, after) = p.lead();
    let close = on.clone();
    // One paragraph, the count in semibold (`<span className="font-semibold">`).
    let text = format!("{before}{bold}{after} {}", MoveSessionsPreview::LEAD_TAIL);
    let bold_run = before.len()..before.len() + bold.len();
    let lead = div()
        .text_color(h(c.foreground))
        .child(StyledText::new(text).with_highlights([(
            bold_run,
            HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )]));
    let paths = div()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(12.))
        .py(px(8.))
        .font_family(fonts::MONO)
        .text_size(px(11.))
        .child(
            div()
                .id("move-sessions-from")
                .debug_selector(|| "move-sessions-from".into())
                .truncate()
                .text_color(h(c.muted))
                .child(p.from.clone())
                .tooltip(super::tooltip(p.from.clone())),
        )
        .child(div().my(px(4.)).child(icon("ArrowDown", 12., h(c.muted))))
        .child(
            div()
                .id("move-sessions-to")
                .debug_selector(|| "move-sessions-to".into())
                .truncate()
                .child(p.to.clone())
                .tooltip(super::tooltip(p.to.clone())),
        );
    let (panel, panel_2, muted, fg) = (h(c.panel), h(c.panel_2), h(c.muted), h(c.foreground));
    // MoveSessionsPrompt.tsx:79-104: three `<button>`s, named by their
    // text. `ring`: the focus ring's color.
    let b = |id: &'static str, name: String, ring: Rgba, answer: MoveAnswer| {
        let on = on.clone();
        hit(id)
            .rounded(px(6.))
            .px(px(12.))
            .py(px(6.))
            .cursor_pointer()
            .pressable(Role::Button, name, ring)
            .on_click(move |_, window, cx| on(answer, window, cx))
            .a11y()
    };
    let buttons = div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .pt(px(4.))
        .child(
            b(
                "move-sessions-cancel",
                "Cancel".into(),
                c.accent,
                MoveAnswer::Cancel,
            )
            .text_color(muted)
            .hover(move |d| d.bg(panel_2).text_color(fg))
            .child("Cancel"),
        )
        .child(
            b(
                "move-sessions-keep",
                "Don\u{2019}t move".into(),
                c.accent,
                MoveAnswer::Keep,
            )
            .border_1()
            .border_color(h(c.border))
            .bg(panel)
            .hover(move |d| d.bg(panel_2))
            .child("Don\u{2019}t move"),
        )
        .child(
            // The foreground's ring: the accent's would not show on the
            // accent button.
            b(
                "move-sessions-confirm",
                p.move_label(),
                c.foreground,
                MoveAnswer::Move,
            )
            .when_some(confirm, |d, f| d.track_focus(f))
            .flex()
            .items_center()
            .gap(px(4.))
            .bg(h(c.accent))
            .text_color(h(step("white")))
            .child(icon("FolderInput", 12., h(step("white"))))
            .child(p.move_label()),
        );
    let body = tag(div(), "move-sessions-prompt")
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(16.))
        .py(px(16.))
        .text_size(px(12.))
        .child(lead)
        .child(paths)
        .child(div().text_color(muted).child(MoveSessionsPreview::NOTE))
        .when_some(p.busy_text(), |d, t| {
            d.child(warning("move-sessions-busy", t))
        })
        .when_some(p.shared_text(), |d, t| {
            d.child(warning("move-sessions-shared", t))
        })
        .child(buttons);
    Overlay::new(
        "move-sessions",
        FrameProps::with_width(520.),
        c.frame(),
        Rc::new(move |window, cx| close(MoveAnswer::Cancel, window, cx)),
    )
    .title("Move sessions to the new root folder?")
    .subtitle("Root folder changed")
    .child(body)
    .render(window, cx)
}
