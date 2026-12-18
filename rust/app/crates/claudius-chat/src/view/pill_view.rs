//! The rate-limit pill (`RateLimitPill`, `components/chat/SystemPill.tsx:537-801`)
//! with its live countdown ([`crate::rate_limit::pill_countdown`], U06e)
//! and the lines under its headline ([`crate::rate_limit::details`]), and
//! the compaction summary's tools line (`SystemPill.tsx:433-450`).

use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_client::RateLimitInfo;
use claudius_gpui_theme::fonts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{Colors, TranscriptView, a, h, icon, step, text_px};
use crate::rate_limit::{
    self, BurnChips, Details, NextSteps, OverageLine, PURCHASE_CREDITS_URL, UPGRADE_PLAN_URL,
    UPGRADE_TEAM_URL,
};
use crate::rows::RateTone;

/// The compaction summary's tools line (`SystemPill.tsx:441`).
pub(super) const COMPACT_TOOLS_LEAD: &str = "Tools called before this summary:";

/// What a pill's link or chip asks the host to do
/// ([`TranscriptView::set_on_pill_action`]).
#[derive(Clone, Debug, PartialEq, Eq)]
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
/// line is `{selector}`, its countdown `{selector}:{text}`.
pub(super) fn countdown_line(selector: &'static str, text: String, fg: Hsla) -> Div {
    let shown = text.clone();
    div()
        .debug_selector(move || selector.into())
        .mt(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .opacity(0.9)
        .children(icon("Timer", 12., fg))
        .child(
            div()
                .debug_selector(move || format!("{selector}:{shown}"))
                .font_family(fonts::MONO)
                .child(text),
        )
        .child(div().opacity(0.7).child("until reset"))
}

impl TranscriptView {
    pub(super) fn pill_act(
        &mut self,
        action: PillAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(f) = &self.on_pill_action {
            f(&action, window, cx);
        }
        self.pill_actions.push(action);
    }

    /// A link that runs `action`: underlined, medium. An `<a href>` /
    /// `<Link>` named by its text (SystemPill.tsx:155, :230,
    /// `RateLimitUpgradeLinks`).
    fn pill_link(
        &self,
        id: String,
        label: &'static str,
        action: PillAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = Colors::of(self.theme).accent;
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .pressable(AxRole::Link, label, accent)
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
    /// its `title` the description.
    #[allow(clippy::too_many_arguments)]
    fn pill_chip(
        &self,
        role: AxRole,
        id: &'static str,
        label: &'static str,
        title: &'static str,
        fg: Hsla,
        action: PillAction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = Colors::of(self.theme).accent;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .pressable(role, label, accent)
            .aria_description(title)
            .rounded(px(4.))
            .border_1()
            .border_color(faded(fg, 30.))
            .bg(faded(fg, 10.))
            .px(px(6.))
            .py(px(2.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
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
        let (border, bg, fg) = match tone {
            RateTone::Rejected => {
                let r = step("red-500");
                (a(r, 30.), a(r, 10.), h(step("red-200")))
            }
            RateTone::Warning => {
                let m = step("amber-500");
                (a(m, 30.), a(m, 10.), h(step("amber-200")))
            }
            RateTone::Plain => (h(c.border), a(c.panel, 40.), h(c.muted)),
        };
        let Details {
            overage,
            burn,
            next_steps,
        } = rate_limit::details(info, resets_at, self.clock_ms(), &self.opts.levers);
        let countdown = rate_limit::pill_countdown(info, resets_at, self.clock_ms());
        // `liveReset ? formatResetClock(liveReset) : null`.
        let clock = rate_limit::reset_clock(resets_at, rate_limit::format_reset_clock);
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
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(headline.to_owned()),
                    )
                    .when_some(clock, |d, t| {
                        d.child(
                            div()
                                .debug_selector(|| "rate-limit-resets".into())
                                .opacity(0.8)
                                .child(format!("· resets {t}")),
                        )
                    }),
            )
            .when_some(countdown, |d, t| {
                d.child(countdown_line("rate-limit-pill-countdown", t, fg))
            });
        if let Some(OverageLine {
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
            if switch_to_payg {
                line = line
                    .child(
                        "Need to keep going? Switch this session to pay-as-you-go billing in your",
                    )
                    .child(self.pill_link(
                        format!("rate-limit-cost-{uuid}"),
                        "cost settings",
                        PillAction::CostSettings,
                        cx,
                    ))
                    .child(".");
            }
            if let Some(t) = blocked {
                line = line.child(t);
            }
            if let Some((state, t)) = extra_usage {
                line = line.child(
                    div()
                        .debug_selector(move || {
                            format!("rate-limit-extra-usage-{}", state.as_str())
                        })
                        .child(t),
                );
            }
            pill = pill.child(line);
        }
        if let Some(BurnChips {
            sonnet,
            effort,
            threshold,
        }) = burn
        {
            pill = pill.child(
                section()
                    .debug_selector(|| "rate-limit-burn".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .gap_y(px(4.))
                    .child(div().opacity(0.7).child("Slow your burn:"))
                    .when(sonnet, |d| {
                        d.child(self.pill_chip(
                            AxRole::Button,
                            "rate-limit-try-sonnet",
                            "try /model sonnet",
                            "Switch this session to Sonnet",
                            fg,
                            PillAction::SwitchToSonnet,
                            cx,
                        ))
                    })
                    .when(effort, |d| {
                        d.child(self.pill_chip(
                            AxRole::Button,
                            "rate-limit-try-effort",
                            "try /effort medium",
                            "Step reasoning effort down to medium",
                            fg,
                            PillAction::StepEffortDown,
                            cx,
                        ))
                    })
                    .when(threshold, |d| {
                        d.child(self.pill_chip(
                            AxRole::Link,
                            "rate-limit-threshold",
                            "change the threshold",
                            "Change the utilization % at which this warning fires",
                            fg,
                            PillAction::Threshold,
                            cx,
                        ))
                    }),
            );
        }
        let muted_line = |sel: &'static str, t: &'static str| {
            section()
                .debug_selector(move || sel.into())
                .child(div().opacity(0.7).child(t))
        };
        let steps = match next_steps {
            None => None,
            Some(NextSteps::ResetNotice) => Some(muted_line(
                "rate-limit-pill-reset-notice",
                rate_limit::LIMIT_RESET_NOTICE,
            )),
            Some(NextSteps::CreditsContactAdmin) => Some(muted_line(
                "rate-limit-credits-contact-admin",
                "Credits required to continue — contact your administrator.",
            )),
            Some(NextSteps::GroupPoolContactAdmin) => Some(muted_line(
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
                    .child(div().opacity(0.7).child("Credits required to continue:"))
                    .child(self.pill_link(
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
                    .child(div().opacity(0.7).child(lead))
                    .when(get_more_usage, |d| {
                        d.child(self.pill_link(
                            "rate-limit-get-more-usage-link".into(),
                            "Get more usage",
                            PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()),
                            cx,
                        ))
                    })
                    .child(self.pill_link(
                        format!("rate-limit-upgrade-plan-{uuid}"),
                        "Upgrade your plan",
                        PillAction::OpenUrl(UPGRADE_PLAN_URL.into()),
                        cx,
                    ))
                    .child(self.pill_link(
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
