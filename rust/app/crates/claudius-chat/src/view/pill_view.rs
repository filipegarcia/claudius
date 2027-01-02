//! The rate-limit pill (`RateLimitPill`, `components/chat/SystemPill.tsx:537-801`)
//! with its live countdown ([`crate::rate_limit::pill_countdown`], U06e)
//! and the lines under its headline ([`crate::rate_limit::details`]), and
//! the compaction summary's tools line (`SystemPill.tsx:433-450`).

use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_client::{AttachedImage, RateLimitInfo};
use claudius_gpui_theme::fonts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::{Colors, TranscriptView, a, h, icon, step, text_px};
use crate::rate_limit::{
    self, BurnChips, Details, NextSteps, OverageLine, PURCHASE_CREDITS_URL, UPGRADE_PLAN_URL,
    UPGRADE_TEAM_URL,
};
use crate::rows::{self, RateTone};
use crate::text_a11y::TextShape;

/// The compaction summary's tools line (`SystemPill.tsx:441`).
pub(super) const COMPACT_TOOLS_LEAD: &str = "Tools called before this summary:";

/// After a countdown (`SystemPill.tsx:682`, `RateLimitHitPanel.tsx:158`).
const UNTIL_RESET: &str = "until reset";

/// Before the "cost settings" link (`SystemPill.tsx:690`).
const PAYG_LEAD: &str = "Need to keep going? Switch this session to pay-as-you-go billing in your";

/// "Slow your burn:" (`SystemPill.tsx:717`).
const BURN_LEAD: &str = "Slow your burn:";

/// A refusal's button (`SystemPill.tsx:217`, `Edit &amp; retry`).
pub const EDIT_AND_RETRY: &str = "Edit & retry";

/// What a pill's link or chip asks the host to do
/// ([`TranscriptView::set_on_pill_action`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PillAction {
    /// An external link (upgrade, credits): the browser.
    OpenUrl(String),
    /// "cost settings": the workspace's cost page (`/{workspaceId}/cost`,
    /// else `/cost`).
    CostSettings,
    /// "change the threshold": `/settings#rate-limit-warning`
    /// ([`rate_limit::THRESHOLD_HREF`]).
    Threshold,
    /// "try /model sonnet" (`levers.onSwitchToSonnet`).
    SwitchToSonnet,
    /// "try /effort medium" (`levers.onStepEffortDown`).
    StepEffortDown,
    /// The hit panel's "Cancel" by "Continuing automatically at …"
    /// (`onCancelAutoContinue`, U06e): turn the user-scope
    /// `autoContinueAtUsageLimit` off (`MessageList.tsx:229`: a one-key
    /// `PUT /api/settings/full` patch for the workspace's cwd).
    CancelAutoContinue,
    /// A refusal's "Edit & retry" (`levers.onEditAndRetry`, U21p1): the
    /// refused prompt's text ([`crate::rows::refused_prompt`]), for
    /// the composer as a recalled prompt (`setDraftInjection({text, mode:
    /// "replace", recalled: true})`, ChatSurface.tsx:2796-2818). The view
    /// reads the text from the state it draws, which is ChatSurface's
    /// `session.messages`.
    EditAndRetry(String, Vec<AttachedImage>),
}

/// `text` at `pct`% of its alpha (`border-current/10`).
fn faded(c: Hsla, pct: f32) -> Hsla {
    Hsla {
        a: c.a * pct / 100.,
        ..c
    }
}

/// The live countdown under a rate-limit headline (`mt-1 flex items-center
/// gap-1.5 opacity-90`): the Timer icon, the mono countdown, "until reset"
/// at 70% (`SystemPill.tsx:678-684`, `RateLimitHitPanel.tsx:154-160`). The
/// line is `{selector}`, its countdown `{selector}:{text}`. `texts` gets
/// each of its two texts' elements, as `("countdown", text, el)` and
/// `("until", text, el)`, and returns what to draw: the pill and the hit
/// panel wrap them with their nodes (U22f4a1, U22f4a2).
pub(super) fn countdown_line(
    selector: &'static str,
    text: String,
    fg: Hsla,
    texts: &mut dyn FnMut(&str, &str, AnyElement) -> AnyElement,
) -> Div {
    let shown = text.clone();
    let countdown = div()
        .debug_selector(move || format!("{selector}:{shown}"))
        .font_family(fonts::MONO)
        .child(text.clone());
    let until = div().opacity(0.7).child(UNTIL_RESET);
    div()
        .debug_selector(move || selector.into())
        .mt(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .opacity(0.9)
        .children(icon("Timer", 12., fg))
        .child(texts("countdown", &text, countdown.into_any_element()))
        .child(texts("until", UNTIL_RESET, until.into_any_element()))
}

impl TranscriptView {
    /// A pill's `<span className="opacity-…">` text, with its node
    /// (U22f4a1) under `key`.
    pub(super) fn pill_text(&mut self, key: &str, text: String, opacity: f32) -> AnyElement {
        let el = div().opacity(opacity).child(text.clone());
        self.text_a11y(key, &text, TextShape::Text, el)
    }

    /// Runs (and records) a pill's action, as its click does.
    pub fn pill_act(&mut self, action: PillAction, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.on_pill_action {
            f(&action, window, cx);
        }
        self.pill_actions.push(action);
    }

    /// A refusal's "Edit & retry" (SystemPill.tsx:209-218), for the
    /// refused prompt `refused`: `shrink-0 rounded-md border
    /// border-red-500/40 bg-red-500/10 px-2 py-0.5 font-medium
    /// text-red-300 hover:bg-red-500/20`, a `<button>` named by its text.
    pub(super) fn edit_and_retry_button(
        &mut self,
        row: &str,
        refused: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = Colors::of(self.theme).accent;
        let red = step("red-500");
        let focus = self.pin_focus_handle(format!("refusal-retry:{row}"), cx);
        div()
            .id(SharedString::from(format!("refusal-retry-{row}")))
            .debug_selector(|| "model-refusal-edit-retry".into())
            .pressable(AxRole::Button, EDIT_AND_RETRY, accent)
            .when_some(focus, |d, f| d.track_focus(&f))
            .flex_none()
            .rounded(px(6.))
            .border_1()
            .border_color(a(red, 40.))
            .bg(a(red, 10.))
            .px(px(8.))
            .py(px(2.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(h(step("red-300")))
            .hover(move |s| s.bg(a(red, 20.)))
            .child(EDIT_AND_RETRY)
            .on_click(
                cx.listener(move |this, _, window, cx| this.edit_and_retry(&refused, window, cx)),
            )
            .a11y()
    }

    /// "Edit & retry"'s click, `onEditAndRetry(uuid)` (ChatSurface.tsx:
    /// 2798-2807): the refused prompt from the state the view
    /// draws, for the host; one that is empty asks nothing.
    fn edit_and_retry(&mut self, refused: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut prompt = None;
        self.source.read(&self.session_id, &mut |s| {
            prompt = rows::refused_prompt(s, refused);
        });
        if let Some((text, images)) = prompt {
            self.pill_act(PillAction::EditAndRetry(text, images), window, cx);
        }
    }

    /// A link that runs `action`: underlined, medium. An `<a href>` /
    /// `<Link>` named by its text (SystemPill.tsx:155, :230,
    /// `RateLimitUpgradeLinks`).
    fn pill_link(
        &mut self,
        uuid: &str,
        id: String,
        label: &'static str,
        action: PillAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = Colors::of(self.theme).accent;
        let focus = self.pin_focus_handle(format!("pill-link:{uuid}:{id}"), cx);
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .pressable(AxRole::Link, label, accent)
            .when_some(focus, |d, f| d.track_focus(&f))
            .font_weight(FontWeight::MEDIUM)
            .underline()
            .cursor_pointer()
            .hover(|s| s.opacity(0.8))
            .child(label)
            .on_click(
                cx.listener(move |this, _, window, cx| this.pill_act(action.clone(), window, cx)),
            )
            .a11y()
    }

    /// A "Slow your burn:" chip (`rounded border border-current/30
    /// bg-current/10 px-1.5 py-0.5 font-medium`): a `<button>`, or for the
    /// threshold a `<Link>` (SystemPill.tsx:719-745), named by its text,
    /// its `title` the description. Only the link has the pointer.
    #[allow(clippy::too_many_arguments)]
    fn pill_chip(
        &mut self,
        role: AxRole,
        uuid: &str,
        id: &'static str,
        label: &'static str,
        title: &'static str,
        fg: Hsla,
        action: PillAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = Colors::of(self.theme).accent;
        let focus = self.pin_focus_handle(format!("pill-chip:{uuid}:{id}"), cx);
        div()
            .id(id)
            .debug_selector(move || id.into())
            .pressable(role, label, accent)
            .when_some(focus, |d, f| d.track_focus(&f))
            .aria_description(title)
            .rounded(px(4.))
            .border_1()
            .border_color(faded(fg, 30.))
            .bg(faded(fg, 10.))
            .px(px(6.))
            .py(px(2.))
            .text_color(fg)
            .font_weight(FontWeight::MEDIUM)
            // The `<Link>` shows the pointer, the `<button>`s the arrow
            // (U21p11k).
            .when(role == AxRole::Link, |d| d.cursor_pointer())
            .hover(move |s| s.bg(faded(fg, 20.)))
            .tooltip(super::tip(title.into()))
            .child(label)
            .on_click(
                cx.listener(move |this, _, window, cx| this.pill_act(action.clone(), window, cx)),
            )
            .a11y()
    }

    /// `RateLimitPill` after its threshold gate (the row model's).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn rate_limit_pill(
        &mut self,
        uuid: &str,
        headline: &str,
        tone: RateTone,
        resets_at: Option<f64>,
        info: &RateLimitInfo,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let fg = rate_limit::pill_text(tone, self.theme).map_or(h(c.muted), |s| h(step(s)));
        let (border, bg) = match tone {
            RateTone::Rejected => {
                let r = step("red-500");
                (a(r, 30.), a(r, 10.))
            }
            RateTone::Warning => {
                let m = step("amber-500");
                (a(m, 30.), a(m, 10.))
            }
            RateTone::Plain => (h(c.border), a(c.panel, 40.)),
        };
        // The chips' own colour (U22e1a): the pill's, or their step.
        let chip_fg = rate_limit::pill_chip_text(self.theme).map_or(fg, |s| h(step(s)));
        let Details {
            overage,
            burn,
            next_steps,
        } = rate_limit::details(info, resets_at, self.clock_ms(), &self.opts.levers);
        // Its texts' nodes (U22f4a1), under `pill:<uuid>/<part>`: each
        // `<span>`'s (SystemPill.tsx:666-801), the links and chips aside
        // (U22e named them).
        let pk = |part: &str| format!("pill:{uuid}/{part}");
        let mut row_occ = 0usize;
        let headline_styled =
            self.pill_find_styled_text(&pk("headline"), uuid, "", headline, &mut row_occ);
        let headline = self.text_a11y(
            &pk("headline"),
            headline,
            TextShape::Text,
            div().font_weight(FontWeight::MEDIUM).child(headline_styled),
        );
        let countdown = rate_limit::pill_countdown(info, resets_at, self.clock_ms()).map(|t| {
            countdown_line(
                "rate-limit-pill-countdown",
                t,
                fg,
                &mut |part: &str, text: &str, el: AnyElement| {
                    self.text_a11y(&pk(part), text, TextShape::Text, el)
                },
            )
        });
        // `liveReset ? formatResetClock(liveReset) : null`.
        let clock = rate_limit::reset_clock(resets_at, rate_limit::format_reset_clock).map(|t| {
            let text = format!("· resets {t}");
            let el = div()
                .debug_selector(|| "rate-limit-resets".into())
                .opacity(0.8)
                .child(text.clone());
            self.text_a11y(&pk("resets"), &text, TextShape::Text, el)
        });
        // `mt-1.5 border-t border-current/10 pt-1.5`.
        let section = || {
            div()
                .mt(px(6.))
                .pt(px(6.))
                .border_t_1()
                .border_color(faded(fg, 10.))
        };
        let mut pill = text_px(div(), 11., 20.)
            .debug_selector(|| "rate-limit-pill".into())
            .my(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .px(px(12.))
            .py(px(8.))
            .text_color(fg)
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(icon("AlertTriangle", 14., fg))
                    .child(headline)
                    .children(clock),
            )
            .children(countdown);
        if let Some(OverageLine {
            on_usage_credits,
            switch_to_payg,
            blocked,
            extra_usage,
        }) = overage
        {
            let mut line = section()
                .debug_selector(|| "rate-limit-overage".into())
                .opacity(0.9)
                .flex()
                .flex_wrap()
                .gap_x(px(4.));
            if on_usage_credits {
                let t = rate_limit::ON_USAGE_CREDITS_COPY;
                let el = div()
                    .debug_selector(|| "rate-limit-on-usage-credits".into())
                    .child(t);
                line = line.child(self.text_a11y(&pk("on-usage-credits"), t, TextShape::Text, el));
            }
            if switch_to_payg {
                // `<span>` lead, `<Link>`, ".": a text each side.
                let lead = self.text_a11y(&pk("payg"), PAYG_LEAD, TextShape::Text, PAYG_LEAD);
                let end = self.text_a11y(&pk("payg-end"), ".", TextShape::Text, ".");
                line = line
                    .child(lead)
                    .child(self.pill_link(
                        uuid,
                        format!("rate-limit-cost-{uuid}"),
                        "cost settings",
                        PillAction::CostSettings,
                        cx,
                    ))
                    .child(end);
            }
            if let Some(t) = blocked {
                line = line.child(self.text_a11y(&pk("blocked"), t, TextShape::Text, t));
            }
            if let Some((state, t)) = extra_usage {
                let el = div()
                    .debug_selector(move || format!("rate-limit-extra-usage-{}", state.as_str()))
                    .child(t);
                line = line.child(self.text_a11y(&pk("extra-usage"), t, TextShape::Text, el));
            }
            pill = pill.child(line);
        }
        if let Some(BurnChips {
            sonnet,
            effort,
            threshold,
        }) = burn
        {
            let lead = self.pill_text(&pk("burn"), BURN_LEAD.into(), 0.7);
            pill = pill.child(
                section()
                    .debug_selector(|| "rate-limit-burn".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .gap_y(px(4.))
                    .child(lead)
                    .when(sonnet, |d| {
                        d.child(self.pill_chip(
                            AxRole::Button,
                            uuid,
                            "rate-limit-try-sonnet",
                            "try /model sonnet",
                            "Switch this session to Sonnet",
                            chip_fg,
                            PillAction::SwitchToSonnet,
                            cx,
                        ))
                    })
                    .when(effort, |d| {
                        d.child(self.pill_chip(
                            AxRole::Button,
                            uuid,
                            "rate-limit-try-effort",
                            "try /effort medium",
                            "Step reasoning effort down to medium",
                            chip_fg,
                            PillAction::StepEffortDown,
                            cx,
                        ))
                    })
                    .when(threshold, |d| {
                        d.child(self.pill_chip(
                            AxRole::Link,
                            uuid,
                            "rate-limit-threshold",
                            "change the threshold",
                            "Change the utilization % at which this warning fires",
                            chip_fg,
                            PillAction::Threshold,
                            cx,
                        ))
                    }),
            );
        }
        // The next steps' lead `<span>`: one at most, so one key.
        let muted_line = |this: &mut Self, sel: &'static str, t: &'static str| {
            section()
                .debug_selector(move || sel.into())
                .child(this.pill_text(&pk("steps"), t.into(), 0.7))
        };
        let steps = match next_steps {
            None => None,
            Some(NextSteps::ResetNotice) => Some(muted_line(
                self,
                "rate-limit-pill-reset-notice",
                rate_limit::LIMIT_RESET_NOTICE,
            )),
            Some(NextSteps::CreditsContactAdmin) => Some(muted_line(
                self,
                "rate-limit-credits-contact-admin",
                "Credits required to continue — contact your administrator.",
            )),
            Some(NextSteps::GroupPoolContactAdmin) => Some(muted_line(
                self,
                "rate-limit-group-pool-contact-admin",
                "This is a shared team limit — contact your administrator to increase it.",
            )),
            Some(NextSteps::BuyCredits { label }) => Some(
                section()
                    .debug_selector(|| "rate-limit-credits".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.))
                    .gap_y(px(4.))
                    .child(self.pill_text(
                        &pk("steps"),
                        "Credits required to continue:".into(),
                        0.7,
                    ))
                    .child(self.pill_link(
                        uuid,
                        "rate-limit-buy-credits-link".into(),
                        label,
                        PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()),
                        cx,
                    )),
            ),
            Some(NextSteps::Upgrade {
                lead,
                get_more_usage,
            }) => Some(
                section()
                    .debug_selector(|| "rate-limit-upgrade".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.))
                    .gap_y(px(4.))
                    .child(self.pill_text(&pk("steps"), lead.into(), 0.7))
                    .when(get_more_usage, |d| {
                        d.child(self.pill_link(
                            uuid,
                            "rate-limit-get-more-usage-link".into(),
                            "Get more usage",
                            PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()),
                            cx,
                        ))
                    })
                    .child(self.pill_link(
                        uuid,
                        format!("rate-limit-upgrade-plan-{uuid}"),
                        "Upgrade your plan",
                        PillAction::OpenUrl(UPGRADE_PLAN_URL.into()),
                        cx,
                    ))
                    .child(self.pill_link(
                        uuid,
                        format!("rate-limit-upgrade-team-{uuid}"),
                        "Upgrade to Team plan",
                        PillAction::OpenUrl(UPGRADE_TEAM_URL.into()),
                        cx,
                    )),
            ),
        };
        pill.children(steps)
    }

    /// [`COMPACT_TOOLS_LEAD`] and a chip per tool, over the expanded
    /// compaction summary (`compact-summary-tools`).
    pub(super) fn compact_tools(tools: &[String], c: &Colors) -> Div {
        div()
            .debug_selector(|| "compact-summary-tools".into())
            .w_full()
            .mb(px(8.))
            .pb(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(6.))
            .gap_y(px(4.))
            .text_color(h(c.muted))
            .children(icon("Wrench", 12., h(c.muted)))
            .child(COMPACT_TOOLS_LEAD)
            .children(tools.iter().map(|t| {
                div()
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .px(px(4.))
                    .py(px(1.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(a(c.foreground, 80.))
                    .child(t.clone())
            }))
    }
}
