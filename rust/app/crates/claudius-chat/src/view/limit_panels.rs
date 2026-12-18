//! The panels under an assistant message (U06e): `RateLimitHitPanel`
//! (`components/chat/RateLimitHitPanel.tsx:102`) under a hard rate-limit
//! hit, from [`crate::rate_limit::hit_panel`] at the view's clock, and
//! the static `OpusHighDemandPanel` (`OpusHighDemandPanel.tsx:22`) under
//! the backend's "high demand for Opus 4" prose (`AssistantMessage.tsx:269-279`).

use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_client::RateLimitHit;
use claudius_gpui_theme::fonts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::pill_view::{PillAction, countdown_line};
use super::{Colors, TranscriptView, a, h, icon, step, text_px};
use crate::rate_limit::{self, HitTitle, NextLine, Part};

/// `text` at `pct`% of its alpha (`border-current/10`).
fn faded(c: Hsla, pct: f32) -> Hsla {
    Hsla {
        a: c.a * pct / 100.,
        ..c
    }
}

/// The panels' box: `my-1 rounded-md border px-3 py-2 text-[11px] leading-5`.
fn panel_box(border: Hsla, bg: Hsla, fg: Hsla) -> Div {
    text_px(div(), 11., 20.)
        .mb(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(12.))
        .py(px(8.))
        .text_color(fg)
        .flex()
        .flex_col()
}

/// The heading row: the AlertTriangle and what follows it (`flex
/// items-center gap-2`).
fn head(fg: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .children(icon("AlertTriangle", 14., fg))
}

impl TranscriptView {
    /// `RateLimitHitPanel` for message `uuid`'s hit.
    pub(super) fn rate_limit_hit_panel(
        &mut self,
        uuid: &str,
        hit: &RateLimitHit,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = rate_limit::hit_panel(
            hit,
            self.clock_ms(),
            self.opts.auto_continue,
            rate_limit::format_reset_clock,
        );
        let red = step("red-500");
        let fg = h(step("red-200"));
        let title = match p.title {
            HitTitle::NeedsCredits(t) => head(fg).child(
                div()
                    .debug_selector(|| "model-needs-credits-title".into())
                    .font_weight(FontWeight::MEDIUM)
                    .child(t),
            ),
            HitTitle::Limit { text, reset_clock } => head(fg)
                .child(div().font_weight(FontWeight::MEDIUM).child(text))
                .when_some(reset_clock, |d, t| {
                    d.child(
                        div()
                            .debug_selector(|| "rate-limit-hit-resets".into())
                            .opacity(0.8)
                            .child(format!("· resets {t}")),
                    )
                }),
        };
        let cancel_id = SharedString::from(format!("auto-continue-cancel-{uuid}"));
        let accent = Colors::of(self.theme).accent;
        panel_box(a(red, 30.), a(red, 10.), fg)
            .debug_selector(|| "rate-limit-hit-panel".into())
            .child(title)
            .when_some(p.countdown, |d, t| {
                d.child(countdown_line(
                    "rate-limit-hit-countdown",
                    t,
                    fg,
                    &mut |_: &str, _: &str, el: AnyElement| el,
                ))
            })
            .when_some(p.fallback_model, |d, m| {
                d.child(
                    div()
                        .debug_selector(|| "rate-limit-hit-fallback".into())
                        .mt(px(4.))
                        .opacity(0.9)
                        .flex()
                        .child("Now using ")
                        .child(div().font_family(fonts::MONO).child(m))
                        .child("."),
                )
            })
            // CC 2.1.234: the engine resumes the turn at the reset; Cancel
            // turns the setting off (`onCancelAutoContinue` is always
            // passed by MessageList, so the button always shows).
            .when_some(p.auto_continue, |d, t| {
                d.child(
                    div()
                        .debug_selector(|| "auto-continue-notice".into())
                        .mt(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .opacity(0.9)
                        .child(t)
                        .child(
                            div()
                                .id(cancel_id)
                                .debug_selector(|| "auto-continue-cancel".into())
                                // RateLimitHitPanel.tsx:178-185: a button
                                // named by its text.
                                .pressable(AxRole::Button, "Cancel", accent)
                                .underline()
                                .hover(|s| s.opacity(0.8))
                                .child("Cancel")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pill_act(PillAction::CancelAutoContinue, window, cx)
                                }))
                                .a11y(),
                        ),
                )
            })
            .child(self.next_line(uuid, p.next, fg, cx))
    }

    /// The panel's last line (`mt-1.5 flex flex-wrap items-center gap-x-3
    /// gap-y-1 border-t border-current/10 pt-1.5`).
    fn next_line(&mut self, uuid: &str, line: NextLine, fg: Hsla, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .mt(px(6.))
            .pt(px(6.))
            .border_t_1()
            .border_color(faded(fg, 10.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.))
            .gap_y(px(4.));
        let accent = Colors::of(self.theme).accent;
        if let Some(t) = line.testid {
            row = row.debug_selector(move || t.into());
        }
        for (i, part) in line.parts.into_iter().enumerate() {
            row = match part {
                Part::Muted { text, testid } => {
                    let mut d = div().opacity(0.7).child(text);
                    if let Some(t) = testid {
                        d = d.debug_selector(move || t.into());
                    }
                    row.child(d)
                }
                Part::Link { text, url, testid } => {
                    // The selector: the TS's test id, else the label.
                    let sel: String =
                        testid.map_or_else(|| format!("rate-limit-hit-link:{text}"), Into::into);
                    let action = PillAction::OpenUrl(url.into());
                    row.child(
                        div()
                            .id(SharedString::from(format!("hit-link-{uuid}-{i}")))
                            .debug_selector(move || sel)
                            // An `<a href>` named by its text
                            // (RateLimitHitPanel.tsx:61-86, :218-281).
                            .pressable(AxRole::Link, text, accent)
                            .font_weight(FontWeight::MEDIUM)
                            .underline()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.8))
                            .child(text)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pill_act(action.clone(), window, cx)
                            }))
                            .a11y(),
                    )
                }
            };
        }
        row
    }

    /// `OpusHighDemandPanel`: amber, the title and the `/model` hint.
    pub(super) fn opus_high_demand_panel() -> Div {
        let amber = step("amber-500");
        let fg = h(step("amber-200"));
        let [before, code, after] = rate_limit::OPUS_HIGH_DEMAND_BODY;
        panel_box(a(amber, 30.), a(amber, 10.), fg)
            .debug_selector(|| "opus-high-demand-panel".into())
            .child(
                head(fg).child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(rate_limit::OPUS_HIGH_DEMAND_TITLE),
                ),
            )
            .child(
                div()
                    .mt(px(4.))
                    .opacity(0.9)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .child(before)
                    .child(
                        div()
                            .rounded(px(4.))
                            .bg(a(amber, 15.))
                            .px(px(4.))
                            .font_family(fonts::MONO)
                            .text_size(px(11.))
                            .child(code),
                    )
                    .child(after),
            )
    }
}
