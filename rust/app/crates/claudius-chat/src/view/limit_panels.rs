//! The panels under an assistant message (U06e): `RateLimitHitPanel`
//! (`components/chat/RateLimitHitPanel.tsx:102`) under a hard rate-limit
//! hit, from [`crate::rate_limit::hit_panel`] at the view's clock, and
//! the static `OpusHighDemandPanel` (`OpusHighDemandPanel.tsx:22`) under
//! the backend's "high demand for Opus 4" prose (`AssistantMessage.tsx:269-279`).
//!
//! Their texts have nodes (U22f4a2, as the pills' have, U22f4a1): each
//! `<span>` and line of text, keyed `hit:<uuid>/<part>` and
//! `opus:<uuid>/<part>` under the reply `uuid`. The links and Cancel are
//! controls named by their text (U22e).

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
use crate::text_a11y::{self, TextShape};

/// "Now using <model>." (`RateLimitHitPanel.tsx:164`): the runs around the
/// model's `<span>`.
const FALLBACK_LEAD: &str = "Now using ";
const FALLBACK_END: &str = ".";

/// `text` at `pct`% of its alpha (`border-current/10`).
fn faded(c: Hsla, pct: f32) -> Hsla {
    Hsla {
        a: c.a * pct / 100.,
        ..c
    }
}

/// The panels' box: `my-1 rounded-md border px-3 py-2 text-[11px] leading-5`
/// (the reply's column puts the `my-1`, collapsed: U21p11j).
fn panel_box(border: Hsla, bg: Hsla, fg: Hsla) -> Div {
    text_px(div(), 11., 20.)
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
        let fg = h(step(rate_limit::hit_panel_text(self.theme)));
        // Its texts' nodes (U22f4a2): each `<span>`'s and line's
        // (RateLimitHitPanel.tsx:136-291).
        let hk = |part: &str| format!("hit:{uuid}/{part}");
        let title = match p.title {
            // :143-145.
            HitTitle::NeedsCredits(t) => {
                let el = div()
                    .debug_selector(|| "model-needs-credits-title".into())
                    .font_weight(FontWeight::MEDIUM)
                    .child(t.clone());
                head(fg).child(self.text_a11y(&hk("title"), &t, TextShape::Text, el))
            }
            // CC 2.1.328: credits ran out; not a plan window, so no tier or
            // reset clock.
            HitTitle::CreditsExhausted => {
                let t = "Out of usage credits";
                let el = div()
                    .debug_selector(|| "credits-exhausted-title".into())
                    .font_weight(FontWeight::MEDIUM)
                    .child(t);
                head(fg).child(self.text_a11y(&hk("title"), t, TextShape::Text, el))
            }
            // :148-149: one text "· resets <clock>", as the pill's.
            HitTitle::Limit { text, reset_clock } => {
                let el = div().font_weight(FontWeight::MEDIUM).child(text.clone());
                let title = self.text_a11y(&hk("title"), &text, TextShape::Text, el);
                let resets = reset_clock.map(|t| {
                    let text = format!("· resets {t}");
                    let el = div()
                        .debug_selector(|| "rate-limit-hit-resets".into())
                        .opacity(0.8)
                        .child(text.clone());
                    self.text_a11y(&hk("resets"), &text, TextShape::Text, el)
                });
                head(fg).child(title).children(resets)
            }
        };
        // :154-160: the countdown and "until reset".
        let countdown = p.countdown.map(|t| {
            countdown_line(
                "rate-limit-hit-countdown",
                t,
                fg,
                &mut |part: &str, text: &str, el: AnyElement| {
                    self.text_a11y(&hk(part), text, TextShape::Text, el)
                },
            )
        });
        // :162-166: "Now using ", the model's `<span>`, "." (runs).
        let fallback = p.fallback_model.map(|m| {
            let runs = text_a11y::runs_text([FALLBACK_LEAD, m.as_str(), FALLBACK_END]);
            let el = div()
                .debug_selector(|| "rate-limit-hit-fallback".into())
                .mt(px(4.))
                .opacity(0.9)
                .flex()
                .child(FALLBACK_LEAD)
                .child(div().font_family(fonts::MONO).child(m))
                .child(FALLBACK_END);
            self.text_a11y(&hk("fallback"), &runs, TextShape::Runs, el)
        });
        // :176: the notice's `<span>`.
        let auto_continue = p
            .auto_continue
            .map(|t| self.text_a11y(&hk("auto-continue"), &t, TextShape::Text, t.clone()));
        let cancel_id = SharedString::from(format!("auto-continue-cancel-{uuid}"));
        let accent = Colors::of(self.theme).accent;
        let next = self.next_line(uuid, p.next, fg, cx);
        panel_box(a(red, 30.), a(red, 10.), fg)
            .debug_selector(|| "rate-limit-hit-panel".into())
            .child(title)
            .children(countdown)
            .children(fallback)
            // CC 2.1.234: the engine resumes the turn at the reset; Cancel
            // turns the setting off (`onCancelAutoContinue` is always
            // passed by MessageList, so the button always shows).
            .when_some(auto_continue, |d, t| {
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
            .child(next)
    }

    /// The panel's last line (`mt-1.5 flex flex-wrap items-center gap-x-3
    /// gap-y-1 border-t border-current/10 pt-1.5`). Each muted `<span>`
    /// (the reset notice, a lead, the admin lines, the `/model` hint;
    /// :195-290) has its node, keyed `hit:<uuid>/next:<i>` by its place in
    /// the line, as its link neighbours' ids are.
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
                    let key = format!("hit:{uuid}/next:{i}");
                    row.child(self.text_a11y(&key, text, TextShape::Text, d))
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

    /// `OpusHighDemandPanel` under reply `uuid`: amber, the title and the
    /// `/model` hint. Its texts' nodes (U22f4a2): the title's `<span>`
    /// (OpusHighDemandPanel.tsx:27) and the hint's runs, the text either
    /// side of the `<code>` and the code (:29-32; each `{" "}` is the gap
    /// drawn, not a text).
    pub(super) fn opus_high_demand_panel(&mut self, uuid: &str) -> Div {
        let amber = step("amber-500");
        let fg = h(step(rate_limit::opus_high_demand_text(self.theme)));
        let [before, code, after] = rate_limit::OPUS_HIGH_DEMAND_BODY;
        let ok = |part: &str| format!("opus:{uuid}/{part}");
        let title = self.text_a11y(
            &ok("title"),
            rate_limit::OPUS_HIGH_DEMAND_TITLE,
            TextShape::Text,
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(rate_limit::OPUS_HIGH_DEMAND_TITLE),
        );
        let runs = text_a11y::runs_text([before.trim_end(), code, after.trim_start()]);
        let body = div()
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
            .child(after);
        let body = self.text_a11y(&ok("body"), &runs, TextShape::Runs, body);
        panel_box(a(amber, 30.), a(amber, 10.), fg)
            .debug_selector(|| "opus-high-demand-panel".into())
            .child(head(fg).child(title))
            .child(body)
    }
}
