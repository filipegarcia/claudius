//! [`CostOverlayView`]: `CostOverlay.tsx` on screen, in the [`Overlay`]
//! frame (520 wide):
//! - 2-column stat grid (8 stats: Total cost, Turns, API time, Wall time,
//!   Input tokens, Output tokens, Cache read, Cache writes)
//! - Prompt cache hit ratio / misses
//! - Plan usage (subscription badge, stale "as of …" cue, rate-limit window
//!   bars + model-scoped weekly bars, gateway spend limit, usage credits)
//! - Usage behaviours & recommendations (fetched once per `session_id` via
//!   `GET /api/sessions/<id>/usage-behaviors`, Day / Week toggle)
//! - Account attribution (`Billed to` + drift warning when `accounts_configured > 1`)
//! - Footer with model note and `"View all cost →"` link to `/cost`.

use std::rc::Rc;
use std::sync::Arc;

use chrono::Local;
use claudius_a11y::{Pressable as _, Role};
use claudius_core::image_size::js_round;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px, relative,
};

use super::frame::{Overlay, caps};
use super::style::{Colors, a, h, step, tagged, tooltip};
use crate::cost::{
    BEHAVIORS_EMPTY, BEHAVIORS_HEADING, BEHAVIORS_SUBTITLE, CostFacts, EXTRA_USAGE_CAPTION,
    FOOTER_NOTE, GATEWAY_SPEND_LIMIT_CAPTION, NONE, PlanRateLimits, RATE_LIMITS_UNAVAILABLE,
    STALE_TOOLTIP, SUBTITLE, StatCell, TITLE, USAGE_FLAG_THRESHOLD_PCT, UsageBehaviors,
    UsagePeriod, VIEW_ALL_COST_HREF, VIEW_ALL_COST_LABEL, WIDTH, bar_fraction, bar_tone,
    capitalize_first, compute_prompt_cache_stats, filter_usage_flags, fmt_as_of, fmt_cache_ratio,
    fmt_resets_at, fmt_spend_pair, format_plan_utilization, parse_usage_behaviors_response,
    stat_grid, usage_flag_copy, window_label,
};
use crate::data::OverlayData;
use crate::frame::FrameProps;

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CostEvent {
    Close,
    /// `"View all cost →"` link (`href="/cost"`).
    Navigate(String),
}

pub struct CostOverlayView {
    facts: CostFacts,
    data: Option<Arc<dyn OverlayData>>,
    behaviors: Option<UsageBehaviors>,
    period: UsagePeriod,
    fetched_session_id: Option<String>,
    _load_task: Option<Task<()>>,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<CostEvent> for CostOverlayView {}

impl CostOverlayView {
    /// Opens the cost overlay over `facts`, focusing its frame so Escape
    /// closes it, and kicks off the one-shot `/usage-behaviors` fetch when
    /// `facts.session_id` and `data` are present.
    pub fn new(
        facts: CostFacts,
        data: Option<Arc<dyn OverlayData>>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = CostOverlayView {
            facts,
            data,
            behaviors: None,
            period: UsagePeriod::Day,
            fetched_session_id: None,
            _load_task: None,
            colors: Colors::of(theme),
            focus,
        };
        view.sync_behaviors_fetch(cx);
        view
    }

    pub fn facts(&self) -> &CostFacts {
        &self.facts
    }

    pub fn behaviors(&self) -> Option<&UsageBehaviors> {
        self.behaviors.as_ref()
    }

    pub fn period(&self) -> UsagePeriod {
        self.period
    }

    /// Updates the live session facts (called on host re-render). If the
    /// session id changed, resets behaviours and period (matching React's
    /// `key={sessionId}`) and re-fetches.
    pub fn set_facts(&mut self, facts: CostFacts, cx: &mut Context<Self>) {
        if facts != self.facts {
            self.facts = facts;
            self.sync_behaviors_fetch(cx);
            cx.notify();
        }
    }

    pub fn set_period(&mut self, period: UsagePeriod, cx: &mut Context<Self>) {
        if self.period != period {
            self.period = period;
            cx.notify();
        }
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
        cx.emit(CostEvent::Close);
    }

    pub fn navigate_all_cost(&mut self, cx: &mut Context<Self>) {
        cx.emit(CostEvent::Navigate(VIEW_ALL_COST_HREF.to_owned()));
    }

    fn sync_behaviors_fetch(&mut self, cx: &mut Context<Self>) {
        if self.facts.session_id == self.fetched_session_id {
            return;
        }
        self.fetched_session_id = self.facts.session_id.clone();
        self.behaviors = None;
        self.period = UsagePeriod::Day;
        self._load_task = None;

        let (Some(sid), Some(data)) = (self.facts.session_id.clone(), self.data.clone()) else {
            return;
        };
        let fut = data.usage_behaviors(&sid);
        self._load_task = Some(cx.spawn(async move |this, cx| {
            let fetched = fut.await;
            let parsed = fetched
                .ok()
                .and_then(|r| parse_usage_behaviors_response(&r));
            let _ = this.update(cx, |v, cx| {
                if v.fetched_session_id.as_deref() == Some(sid.as_str()) {
                    v.behaviors = parsed;
                    cx.notify();
                }
            });
        }));
    }

    fn stat_card(&self, id: impl Into<SharedString>, cell: StatCell) -> AnyElement {
        let c = self.colors;
        tagged(id)
            .flex_1()
            .min_w_0()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 0.4))
            .px(px(12.))
            .py(px(8.))
            .child(
                div()
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(h(c.muted))
                    .child(caps(cell.label)),
            )
            .child(
                div()
                    .mt(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(h(c.foreground))
                    .child(SharedString::from(cell.value)),
            )
            .into_any_element()
    }

    fn usage_bar(&self, utilization: Option<f64>) -> AnyElement {
        let c = self.colors;
        let tone = bar_tone(utilization);
        let frac = bar_fraction(utilization);
        div()
            .mt(px(6.))
            .h(px(6.))
            .w_full()
            .overflow_hidden()
            .rounded_full()
            .bg(h(c.border))
            .child(
                div()
                    .h_full()
                    .w(relative(frac))
                    .rounded_full()
                    .bg(h(step(tone.tailwind_step()))),
            )
            .into_any_element()
    }

    fn render_stat_grid(&self) -> AnyElement {
        let cells = stat_grid(self.facts.usage.as_ref());
        let mut rows = Vec::with_capacity(4);
        let mut iter = cells.into_iter().enumerate();
        while let (Some((i0, c0)), Some((i1, c1))) = (iter.next(), iter.next()) {
            rows.push(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(self.stat_card(format!("cost-stat-{i0}"), c0))
                    .child(self.stat_card(format!("cost-stat-{i1}"), c1)),
            );
        }
        tagged("cost-stat-grid")
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(16.))
            .py(px(16.))
            .children(rows)
            .into_any_element()
    }

    fn render_prompt_cache(&self) -> Option<AnyElement> {
        let usage = self.facts.usage.as_ref()?;
        let c = self.colors;
        let stats = compute_prompt_cache_stats(usage);
        Some(
            tagged("prompt-cache-section")
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(h(c.border))
                .px(px(16.))
                .py(px(12.))
                .child(
                    div()
                        .mb(px(8.))
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h(c.muted))
                        .child(caps("Prompt cache")),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(self.stat_card(
                            "prompt-cache-hit-ratio",
                            StatCell {
                                label: "Hit ratio",
                                value: fmt_cache_ratio(stats.hit_ratio_pct),
                            },
                        ))
                        .child(self.stat_card(
                            "prompt-cache-misses",
                            StatCell {
                                label: "Misses",
                                value: fmt_cache_ratio(stats.miss_ratio_pct),
                            },
                        )),
                )
                .into_any_element(),
        )
    }

    fn render_plan_usage(&self) -> Option<AnyElement> {
        let plan = self.facts.plan_usage.as_ref()?;
        Some(self.render_plan_usage_inner(plan))
    }

    fn render_plan_usage_inner(&self, plan: &PlanRateLimits) -> AnyElement {
        let c = self.colors;
        let tz = Local;
        let is_stale = plan.stale;

        let badge = match &plan.subscription_type {
            Some(sub) => tagged("subscription-type-badge")
                .rounded(px(4.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .px(px(6.))
                .py(px(2.))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(h(c.foreground))
                .child(SharedString::from(capitalize_first(sub))),
            None => tagged("subscription-type-badge")
                .rounded(px(4.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .px(px(6.))
                .py(px(2.))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(h(c.muted))
                .child("API key"),
        };

        let header = div()
            .mb(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.muted))
                    .child(caps("Plan")),
            )
            .child(badge)
            .when(is_stale, |d| {
                let as_of = fmt_as_of(plan.fetched_at, &tz);
                d.child(
                    tagged("plan-usage-stale-note")
                        .ml_auto()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .tooltip(tooltip(STALE_TOOLTIP))
                        .child(SharedString::from(format!("as of {as_of}"))),
                )
            });

        let windows_block: Option<AnyElement> = if plan.has_windows() {
            let mut rows = Vec::new();
            for (key, w) in &plan.rate_limits {
                let label = window_label(key).to_owned();
                let pct_text = format_plan_utilization(w.utilization, w.utilization_precise);
                let resets_text = fmt_resets_at(w.resets_at.as_deref(), &tz);
                rows.push(
                    tagged(format!("plan-usage-window-{key}"))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .child(
                                    div()
                                        .text_color(h(c.muted))
                                        .child(SharedString::from(label)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .font_family(fonts::MONO)
                                        .text_color(h(c.foreground))
                                        .child(SharedString::from(pct_text))
                                        .when(!resets_text.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_color(h(c.muted))
                                                    .child(SharedString::from(resets_text)),
                                            )
                                        }),
                                ),
                        )
                        .child(self.usage_bar(w.utilization))
                        .into_any_element(),
                );
            }
            for (i, ms) in plan.model_scoped.iter().enumerate() {
                let label = format!("7-day ({})", ms.display_name);
                let pct_text = format_plan_utilization(ms.utilization, ms.utilization_precise);
                let resets_text = fmt_resets_at(ms.resets_at.as_deref(), &tz);
                rows.push(
                    tagged(format!("model-scoped-window-{i}"))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .child(
                                    div()
                                        .text_color(h(c.muted))
                                        .child(SharedString::from(label)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .font_family(fonts::MONO)
                                        .text_color(h(c.foreground))
                                        .child(SharedString::from(pct_text))
                                        .when(!resets_text.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_color(h(c.muted))
                                                    .child(SharedString::from(resets_text)),
                                            )
                                        }),
                                ),
                        )
                        .child(self.usage_bar(ms.utilization))
                        .into_any_element(),
                );
            }
            Some(
                tagged("plan-usage-windows")
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(is_stale, |d| d.opacity(0.6))
                    .children(rows)
                    .into_any_element(),
            )
        } else if !plan.rate_limits_available {
            Some(
                tagged("rate-limits-unavailable")
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(RATE_LIMITS_UNAVAILABLE)
                    .into_any_element(),
            )
        } else {
            None
        };

        let spend_block = plan.spend_limit.as_ref().map(|sl| {
            let pair = fmt_spend_pair(sl.used_usd, sl.limit_usd, sl.currency.as_deref());
            tagged("spend-limit-bar")
                .mt(px(12.))
                .border_t_1()
                .border_color(a(c.border, 0.5))
                .pt(px(12.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .child(div().text_color(h(c.muted)).child("Gateway spend limit"))
                        .child(
                            div()
                                .font_family(fonts::MONO)
                                .text_color(h(c.foreground))
                                .child(SharedString::from(pair)),
                        ),
                )
                .child(self.usage_bar(sl.utilization))
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .child(GATEWAY_SPEND_LIMIT_CAPTION),
                )
                .into_any_element()
        });

        let extra_block = plan
            .extra_usage
            .as_ref()
            .filter(|e| e.is_enabled)
            .map(|eu| {
                let pair =
                    fmt_spend_pair(eu.used_credits, eu.monthly_limit, eu.currency.as_deref());
                tagged("extra-usage-bar")
                    .mt(px(12.))
                    .border_t_1()
                    .border_color(a(c.border, 0.5))
                    .pt(px(12.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .child(div().text_color(h(c.muted)).child("Usage credits"))
                            .child(
                                div()
                                    .font_family(fonts::MONO)
                                    .text_color(h(c.foreground))
                                    .child(SharedString::from(pair)),
                            ),
                    )
                    .child(self.usage_bar(Some(eu.utilization.unwrap_or(0.0))))
                    .child(
                        div()
                            .mt(px(4.))
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(h(c.muted))
                            .child(EXTRA_USAGE_CAPTION),
                    )
                    .into_any_element()
            });

        tagged("plan-usage-section")
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(header)
            .children(windows_block)
            .children(spend_block)
            .children(extra_block)
            .into_any_element()
    }

    fn render_usage_behaviors(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let behaviors = self.behaviors.as_ref()?;
        if !behaviors.has_visible_content() {
            return None;
        }
        let c = self.colors;
        let period = self.period;
        let win = behaviors.window(period);
        let flags = filter_usage_flags(&win.behaviors, USAGE_FLAG_THRESHOLD_PCT);
        let recs = &win.recommendations;
        let weak = cx.entity().downgrade();

        let period_btn = |p: UsagePeriod| {
            let selected = period == p;
            let weak = weak.clone();
            let id = match p {
                UsagePeriod::Day => "usage-behaviors-period-day",
                UsagePeriod::Week => "usage-behaviors-period-week",
            };
            div()
                .id(id)
                .debug_selector(move || id.into())
                .pressable(Role::Button, p.label(), c.accent)
                .aria_selected(selected)
                .cursor_pointer()
                .px(px(8.))
                .py(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .when(selected, |d| {
                    d.bg(h(c.panel_2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h(c.foreground))
                })
                .when(!selected, |d| {
                    d.text_color(h(c.muted)).hover(|d| d.bg(a(c.panel_2, 0.6)))
                })
                .child(p.label())
                .on_click(move |_, _, cx| {
                    weak.update(cx, |v, cx| v.set_period(p, cx)).ok();
                })
        };

        let header = div()
            .mb(px(4.))
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.muted))
                            .child(caps(BEHAVIORS_HEADING)),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(h(c.muted))
                            .child(BEHAVIORS_SUBTITLE),
                    ),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .child(period_btn(UsagePeriod::Day))
                    .child(period_btn(UsagePeriod::Week)),
            );

        let body: AnyElement = if flags.is_empty() && recs.is_empty() {
            tagged("usage-behaviors-empty")
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(BEHAVIORS_EMPTY)
                .into_any_element()
        } else {
            let items: Vec<AnyElement> = flags
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let copy = usage_flag_copy(f);
                    tagged(format!("usage-behavior-flag-{i}"))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(h(c.foreground))
                                .child(SharedString::from(copy.headline)),
                        )
                        .child(
                            div()
                                .mt(px(2.))
                                .pl(px(8.))
                                .text_size(px(10.))
                                .line_height(px(16.))
                                .text_color(h(c.muted))
                                .child(copy.body),
                        )
                        .into_any_element()
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(items)
                .into_any_element()
        };

        let recs_block = (!recs.is_empty()).then(|| {
            let items: Vec<AnyElement> = recs
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let share = format!("~{}% of usage", js_round(r.pct) as i64);
                    tagged(format!("usage-recommendation-{i}"))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .gap(px(6.))
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(h(c.foreground))
                                .child(SharedString::from(r.title.clone()))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .line_height(px(14.))
                                        .text_color(h(c.muted))
                                        .child(SharedString::from(share)),
                                ),
                        )
                        .when_some(r.detail.clone(), |d, detail| {
                            d.child(
                                div()
                                    .mt(px(2.))
                                    .pl(px(8.))
                                    .text_size(px(10.))
                                    .line_height(px(16.))
                                    .text_color(h(c.muted))
                                    .child(SharedString::from(detail)),
                            )
                        })
                        .into_any_element()
                })
                .collect();
            tagged("usage-recommendations")
                .mt(px(12.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .mb(px(4.))
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h(c.muted))
                        .child(caps("Recommended changes")),
                )
                .child(div().flex().flex_col().gap(px(6.)).children(items))
                .into_any_element()
        });

        Some(
            tagged("usage-behaviors-section")
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(h(c.border))
                .px(px(16.))
                .py(px(12.))
                .child(header)
                .child(
                    div()
                        .mb(px(8.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .child(period.window_note()),
                )
                .child(body)
                .children(recs_block)
                .into_any_element(),
        )
    }

    fn render_account_attribution(&self) -> Option<AnyElement> {
        if !self.facts.show_account_attribution() {
            return None;
        }
        let account = self.facts.account.as_ref()?;
        let c = self.colors;
        Some(
            tagged("cost-overlay-account")
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.))
                .gap_y(px(4.))
                .border_t_1()
                .border_color(h(c.border))
                .px(px(16.))
                .py(px(8.))
                .text_size(px(11.))
                .line_height(px(16.))
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .child(caps("Billed to")),
                )
                .child(
                    div()
                        .font_family(fonts::MONO)
                        .text_color(h(c.foreground))
                        .child(SharedString::from(account.label.clone())),
                )
                .when_some(account.drift_from_active.as_ref(), |d, drift| {
                    d.child(
                        tagged("cost-overlay-account-drift")
                            .text_color(h(step("amber-400")))
                            .child(SharedString::from(format!(
                                "· not your current default ({})",
                                drift.label
                            ))),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_footer(&self, cx: &Context<Self>) -> AnyElement {
        let c = self.colors;
        let model = self.facts.model.as_deref().unwrap_or(NONE);
        let weak = cx.entity().downgrade();
        let link = div()
            .id("cost-overlay-view-all")
            .debug_selector(|| "cost-overlay-view-all".into())
            .pressable(Role::Link, VIEW_ALL_COST_LABEL, c.accent)
            .ml_auto()
            .flex_none()
            .cursor_pointer()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(8.))
            .py(px(2.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.foreground))
            .hover(|d| d.bg(h(c.panel_2)))
            .child(VIEW_ALL_COST_LABEL)
            .on_click(move |_, _, cx| {
                weak.update(cx, |v, cx| v.navigate_all_cost(cx)).ok();
            });

        tagged("cost-overlay-footer")
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 0.4))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.muted))
            .child(div().min_w_0().flex_1().child(SharedString::from(format!(
                "Model: {model} · {FOOTER_NOTE}"
            ))))
            .child(link)
            .into_any_element()
    }
}

impl Render for CostOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("cost-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(self.render_stat_grid())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(self.render_prompt_cache())
                    .children(self.render_plan_usage())
                    .children(self.render_usage_behaviors(cx))
                    .children(self.render_account_attribution())
                    .child(self.render_footer(cx)),
            )
            .render(window, cx)
    }
}
