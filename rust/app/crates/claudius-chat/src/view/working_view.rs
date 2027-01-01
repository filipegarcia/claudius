//! The working row (U27): `WorkingRow` (`MessageList.tsx:792-821`), its
//! "Claude is working…" line and `SpinnerTip` under it.
//!
//! The tip line reads what the rows don't: the session's `tips` and
//! `apiRetry` (read with the rows, [`Spin::observe`]), and what the host
//! knows ([`TipContext`]: the open tabs, the plan-mode latch, the launch
//! count and the two `localStorage` maps). It always takes one line (the
//! list never empties: `DEFAULT_TIPS` backs it), so the row's height
//! holds as the tip turns.
//!
//! `SpinnerTip` mounts with the row: a random start each time the row
//! appears, the 9 s rotation while it shows ([`TIP_INTERVAL_MS`]; the
//! effect's `[list, dismissed]` restart it, here when the list or the
//! dismissals change), × steps on at once. A cooldown tip on screen is
//! recorded as the frame draws (the TS's effect runs after the commit),
//! which hides it from the next list.

use std::time::Duration;

use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_client::api_retry::ApiRetryState;
use claudius_client::state::ChatState;
use claudius_gpui_theme::fonts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Task, Window, div, px,
};
use indexmap::IndexSet;
use serde_json::Value;

use super::{Colors, RowAction, TranscriptView, a, h, icon, spinning_icon, step, text_px, tip};
use crate::rows::{Placeholder, Row};
use crate::spinner::{self, Line, STATUS_LINK_TEXT, SpinnerTip, TIP_INTERVAL_MS};
use crate::text_a11y::{self, TextShape};
use crate::tips::{self, Tip, TipContext};

/// A plain, non-crypto roll in `[0, 1)` (`Math.random`): the tips are
/// cosmetic (see CLAUDE.md). xorshift64*, seeded from the clock.
fn default_rng() -> Box<dyn FnMut() -> f64> {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
        | 1;
    let mut x = seed;
    Box::new(move || {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (r >> 11) as f64 / (1u64 << 53) as f64
    })
}

/// The tip's × (`aria-label` and `title`, SpinnerTip.tsx:161-162).
pub const DISMISS_TIP_NAME: &str = "Show this tip less often";

/// The spinner's inputs and state.
pub(super) struct Spin {
    pub(super) ctx: TipContext,
    /// `session.tips` as last read.
    raw: Option<Value>,
    session_tips: Vec<Tip>,
    /// `session.spinnerVerbs` as last read (CC 2.1.332).
    raw_verbs: Value,
    pub(super) spinner_verbs: Option<spinner::SpinnerVerbs>,
    /// Roll in `[0, 1)` for picking the working row's verb (one per turn).
    verb_roll: f64,
    pub(super) api_retry: Option<ApiRetryState>,
    /// What the spinner rotates through ([`tips::rotation`]).
    pub(super) list: Vec<Tip>,
    /// `Some` while the working row shows (the mounted `SpinnerTip`).
    pub(super) tip: Option<SpinnerTip>,
    timer: Option<Task<()>>,
    /// What the running timer was started for (the effect's deps).
    timer_for: Option<(Vec<Tip>, IndexSet<String>)>,
    rng: Box<dyn FnMut() -> f64>,
    /// Cooldown tips shown and not yet recorded (the effect, after the frame).
    shown: Vec<(String, f64)>,
    pub(super) rotations: usize,
}

impl Default for Spin {
    fn default() -> Self {
        Spin {
            ctx: TipContext::default(),
            raw: None,
            session_tips: Vec::new(),
            raw_verbs: Value::Null,
            spinner_verbs: None,
            verb_roll: 0.0,
            api_retry: None,
            list: tips::rotation(&[], &TipContext::default()),
            tip: None,
            timer: None,
            timer_for: None,
            rng: default_rng(),
            shown: Vec::new(),
            rotations: 0,
        }
    }
}

impl Spin {
    /// Reads the session's tips and retry; whether either changed.
    pub(super) fn observe(&mut self, state: &ChatState) -> bool {
        let mut changed = false;
        if self.raw != state.tips {
            self.raw = state.tips.clone();
            self.session_tips = tips::tips_from_json(self.raw.as_ref());
            changed = true;
        }
        if self.raw_verbs != state.spinner_verbs {
            self.raw_verbs = state.spinner_verbs.clone();
            self.spinner_verbs = spinner::normalize_spinner_verbs(&self.raw_verbs);
            changed = true;
        }
        if self.api_retry != state.api_retry {
            self.api_retry = state.api_retry.clone();
            changed = true;
        }
        changed
    }

    fn relist(&mut self) {
        self.list = tips::rotation(&self.session_tips, &self.ctx);
    }

    /// The line to draw now.
    pub(super) fn line(&self, now_ms: f64) -> Option<Line> {
        let tip = self.tip.as_ref()?;
        spinner::line_at(self.api_retry.as_ref(), &self.list, tip, now_ms)
    }

    /// The working row's label while connected (CC 2.1.332 `spinnerVerbs`).
    pub(super) fn working_label(&self) -> String {
        match spinner::pick_spinner_verb(self.spinner_verbs.as_ref(), self.verb_roll) {
            Some(verb) => format!("{verb}…"),
            None => "Claude is working…".to_owned(),
        }
    }
}

impl TranscriptView {
    /// What `ChatSurface` hands the rotation besides the session (open
    /// tabs, the plan-mode latch, the launch count, the stored maps).
    pub fn set_tip_context(&mut self, ctx: TipContext, cx: &mut Context<Self>) {
        if self.spin.ctx == ctx {
            return;
        }
        self.spin.ctx = ctx;
        self.spin.relist();
        self.sync_tip_timer(cx);
        self.note_shown();
        cx.notify();
    }

    /// The rolls the spinner uses (a fixed sequence in tests). A tip
    /// already up (a view that opened on a running turn rolled it as it
    /// read the rows) is rolled again with them, so it is theirs too.
    pub fn set_tip_rng(&mut self, rng: Box<dyn FnMut() -> f64>) {
        self.spin.rng = rng;
        if self.spin.tip.is_some() {
            let roll = (self.spin.rng)();
            self.spin.verb_roll = roll;
            self.spin.tip = Some(SpinnerTip::new(self.spin.list.len(), roll));
        }
    }

    pub fn tip_context(&self) -> &TipContext {
        &self.spin.ctx
    }

    /// The tips the spinner rotates through.
    pub fn tip_list(&self) -> &[Tip] {
        &self.spin.list
    }

    /// The working row's tip line, while it shows.
    pub fn tip_line(&self) -> Option<Line> {
        self.spin.line(self.clock_ms())
    }

    /// The working row's label while connected (CC 2.1.332 `spinnerVerbs`).
    pub fn working_label(&self) -> String {
        self.spin.working_label()
    }

    /// Whether the rotation's timer runs.
    pub fn tip_rotating(&self) -> bool {
        self.spin.timer.is_some()
    }

    /// The rotation's ticks so far.
    pub fn tip_rotations(&self) -> usize {
        self.spin.rotations
    }

    /// After the rows were read: the spinner mounts with the working row
    /// (a random start) and unmounts with it; new inputs relist it.
    pub(super) fn sync_spinner(&mut self, inputs_changed: bool, cx: &mut Context<Self>) {
        let t = &self.transcript;
        let working = t.placeholder == Placeholder::List
            && matches!(t.rows.last(), Some(Row::Working { .. }));
        if inputs_changed {
            self.spin.relist();
        }
        match (working, self.spin.tip.is_some()) {
            (true, false) => {
                let roll = (self.spin.rng)();
                self.spin.verb_roll = roll;
                self.spin.tip = Some(SpinnerTip::new(self.spin.list.len(), roll));
            }
            (false, true) => self.spin.tip = None,
            _ => {}
        }
        self.sync_tip_timer(cx);
        self.note_shown();
        if inputs_changed && working {
            let r = self.transcript.rows.len() - 1;
            self.list.remeasure_items(r..r + 1);
            cx.notify();
        }
    }

    /// Starts, restarts or stops the rotation (`if (list.length <= 1)
    /// return`; a new list or new dismissals restart it).
    fn sync_tip_timer(&mut self, cx: &mut Context<Self>) {
        let spin = &mut self.spin;
        if !self.shown || spin.tip.is_none() || !SpinnerTip::rotates(&spin.list) {
            spin.timer = None;
            spin.timer_for = None;
            return;
        }
        let key = (spin.list.clone(), spin.ctx.dismissed.clone());
        if spin.timer.is_some() && spin.timer_for.as_ref() == Some(&key) {
            return;
        }
        spin.timer_for = Some(key);
        spin.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(TIP_INTERVAL_MS))
                    .await;
                if this.update(cx, |v, cx| v.rotate_tip(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// The view came on screen or left it ([`Self::set_shown`]).
    pub(super) fn spinner_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown {
            self.spin.shown.clear();
        }
        self.sync_tip_timer(cx);
        self.note_shown();
    }

    /// One interval tick.
    fn rotate_tip(&mut self, cx: &mut Context<Self>) {
        let spin = &mut self.spin;
        let Some(tip) = spin.tip.as_mut() else {
            return;
        };
        tip.rotate(&spin.list, &spin.ctx.dismissed, &mut spin.rng);
        spin.rotations += 1;
        self.note_shown();
        cx.notify();
    }

    /// × on the tip: on to the next at once, the dismissal stored
    /// ([`RowAction::DismissTip`]; kept here too, as the hook's store
    /// event re-renders with it).
    pub fn dismiss_tip(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let spin = &mut self.spin;
        let Some(tip) = spin.tip.as_mut() else {
            return;
        };
        let Some(id) = tip.dismiss(&spin.list, &spin.ctx.dismissed, &mut spin.rng) else {
            return;
        };
        spin.ctx.dismissed.insert(id.clone());
        self.sync_tip_timer(cx);
        self.note_shown();
        self.row_action(RowAction::DismissTip(id), window, cx);
        cx.notify();
    }

    /// The tip's command: `onRunCommand("/<command>")`.
    pub fn run_tip_command(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(Line::Tip {
            command: Some(c), ..
        }) = self.spin.line(self.clock_ms())
        {
            self.row_action(RowAction::RunCommand(c), window, cx);
        }
    }

    /// The tip on screen carries a cooldown not yet recorded at this launch.
    fn note_shown(&mut self) {
        if !self.shown {
            return;
        }
        let spin = &mut self.spin;
        let Some(shown) = spin.tip.as_ref().and_then(|t| t.shown(&spin.list)) else {
            return;
        };
        if !shown.has_cooldown() {
            return;
        }
        let at = spin.ctx.startup_count;
        let pending = (shown.id.clone(), at);
        if spin.ctx.last_shown_at.get(&shown.id) != Some(&at) && !spin.shown.contains(&pending) {
            spin.shown.push(pending);
        }
    }

    /// The effect after the frame: each cooldown tip drawn is recorded
    /// ([`RowAction::TipShown`]), and the next list leaves it out.
    pub(super) fn flush_tip_records(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.spin.shown.is_empty() {
            return;
        }
        for (id, startup_count) in std::mem::take(&mut self.spin.shown) {
            self.spin
                .ctx
                .last_shown_at
                .insert(id.clone(), startup_count);
            self.row_action(
                RowAction::TipShown { id, startup_count },
                Some(&mut *window),
                cx,
            );
        }
        self.spin.relist();
        self.sync_tip_timer(cx);
        self.note_shown();
        cx.notify();
    }

    /// `WorkingRow`: the spinner (or, reconnecting, the Wi-Fi icon) and
    /// its label, then the tip line.
    pub(super) fn working(
        &mut self,
        c: &Colors,
        disconnected: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (lead, label) = if disconnected {
            (
                icon("WifiOff", 14., h(step("amber-300"))).map(IntoElement::into_any_element),
                "Disconnected — reconnecting…".to_owned(),
            )
        } else {
            (
                Some(spinning_icon(
                    "Loader2",
                    14.,
                    h(c.accent),
                    "working-row-spinner",
                    "working-row-spinner",
                    &self.frames,
                )),
                self.spin.working_label(),
            )
        };
        // The `<span>`'s text (U22f4a).
        let label = self.text_a11y(
            "working/label",
            &label,
            TextShape::Text,
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(a(c.foreground, 80.))
                .child(label.clone()),
        );
        let head = div()
            .debug_selector(move || {
                if disconnected {
                    "working-row-disconnected".into()
                } else {
                    "working-row-head".into()
                }
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .children(lead)
            .child(label);
        text_px(div(), 12., 16.)
            .debug_selector(|| "working-row".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_color(h(c.muted))
            .child(head)
            .children(
                self.spin
                    .line(self.clock_ms())
                    .map(|l| self.tip_line_el(l, c, cx)),
            )
    }

    /// `SpinnerTip`'s line (`flex min-w-0 items-center gap-1.5
    /// pl-[1.375rem] text-[11px]`).
    fn tip_line_el(&mut self, line: Line, c: &Colors, cx: &mut Context<Self>) -> Div {
        let row = div()
            .debug_selector(|| "spinner-tip".into())
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .pl(px(22.))
            .text_size(px(11.))
            .line_height(px(16.));
        match line {
            Line::Retry(d) => {
                let amber = h(step("amber-400"));
                // The `<span>`'s text (U22f4a, SpinnerTip.tsx:102).
                let message = self.text_a11y(
                    "working/tip",
                    &d.message,
                    TextShape::Text,
                    div().min_w_0().truncate().child(d.message.clone()),
                );
                row.text_color(amber)
                    .children(icon("AlertTriangle", 12., amber))
                    .child(message)
                    .when(d.show_status_link, |r| {
                        r.child(
                            div()
                                .id("spinner-tip-status-link")
                                .debug_selector(|| "spinner-tip-status-link".into())
                                // SpinnerTip.tsx:105-113: an `<a href>`
                                // named by its text.
                                .pressable(AxRole::Link, STATUS_LINK_TEXT, c.accent)
                                .flex_none()
                                .underline()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.8))
                                .child(STATUS_LINK_TEXT)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.row_action(
                                        RowAction::OpenUrl(spinner::ANTHROPIC_STATUS_URL.into()),
                                        Some(window),
                                        cx,
                                    )
                                }))
                                .a11y(),
                        )
                    })
            }
            Line::Tip {
                prefix,
                text,
                command,
                ..
            } => {
                // `<span font-medium opacity-80>{label}:</span> {text}`, one
                // truncating run.
                let head = format!("{prefix}:");
                let body: SharedString = format!("{head} {text}").into();
                let prefix_style = HighlightStyle {
                    font_weight: Some(FontWeight::MEDIUM),
                    color: Some(a(c.muted, 80.)),
                    ..Default::default()
                };
                let styled = StyledText::new(body).with_highlights([(0..head.len(), prefix_style)]);
                // Its runs (U22f4a): the inner `<span>`'s "Tip:", then the
                // text after it (SpinnerTip.tsx:140-145).
                let text = self.text_a11y(
                    "working/tip",
                    &text_a11y::runs_text([head.as_str(), text.as_str()]),
                    TextShape::Runs,
                    div().min_w_0().truncate().child(styled),
                );
                row.text_color(h(c.muted))
                    .children(icon("Lightbulb", 12., a(c.muted, 70.)))
                    .child(text)
                    .children(command.map(|cmd| {
                        div()
                            .id("spinner-tip-command")
                            .debug_selector(|| "spinner-tip-command".into())
                            // SpinnerTip.tsx:148-155: a button named by
                            // its `/command`.
                            .pressable(AxRole::Button, cmd.clone(), c.accent)
                            .flex_none()
                            .font_family(fonts::MONO)
                            .text_color(h(c.accent))
                            .hover(|s| s.underline())
                            .child(cmd)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_tip_command(Some(window), cx)
                            }))
                            .a11y()
                    }))
                    .child(
                        div()
                            .id("spinner-tip-dismiss")
                            .debug_selector(|| "spinner-tip-dismiss".into())
                            // SpinnerTip.tsx:157-166: `aria-label`.
                            .pressable(AxRole::Button, DISMISS_TIP_NAME, c.accent)
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .opacity(0.5)
                            .text_color(h(c.muted))
                            .hover(|s| s.bg(h(c.panel)).text_color(h(c.foreground)).opacity(1.))
                            .tooltip(tip(DISMISS_TIP_NAME.into()))
                            .children(
                                claudius_gpui_theme::icons::icon("X")
                                    .map(|i| gpui_kit::component::Icon::new(i).size(px(12.))),
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.dismiss_tip(Some(window), cx)
                                }),
                            )
                            .a11y(),
                    )
            }
        }
    }
}
