//! [`StatusLineView`]: the status line on screen, with the classes of
//! `StatusLine.tsx` (`h-9`, `gap-3`, `px-4`, `text-xs`, the chips'
//! `text-[10px]` and tints), its mode selector's menu
//! (`ModeSelector.tsx`) and the model picker's popover
//! (`ModelPicker.tsx`), both opening under their trigger and closing on a
//! click outside.
//!
//! The view reads its [`StatusTarget`]'s state on each change, and keeps
//! what the hooks around `StatusLine` keep: the context poll
//! (`useContextWatcher`), the user settings (`useDisableAutoMode`,
//! `useMaxEffortLevel`) and the model list (fetched each time the picker
//! opens). It ticks once a second while a turn or a hook runs (the
//! elapsed timers). The row's width is measured each frame for the
//! right-cluster text labels ([`WIDE_PX`], 1024 px and up).
//!
//! The seams (U09c: the workspace chip, the session picker, the agent
//! picker's menu, the notification menu, copy session ID, the focus toggle
//! and the verbosity selector) draw from [`crate::seams_view`], over the
//! page's [`StatusHost`]; what only the page does goes out as a
//! [`StatusEvent`].
//!
//! The Clear button (U07j) draws once the host hands it the page's
//! handler ([`StatusLineView::set_on_clear`], `onClear`), and so does
//! Compact (U09h, [`StatusLineView::set_on_compact`]: the page's
//! `startCompaction`, the [`crate::compact`] latch kept here).
//!
//! The model picker has the advisor section and "More models" (U09d,
//! [`crate::advisor`], [`crate::more`]). Every popover closes on Escape
//! (each one's window `keydown` listener), and a press on an open
//! popover's trigger closes it (U09j: the click outside that closed it
//! doesn't reopen it). The open picker refetches its list when the
//! session changes under it (its `fetchUrl`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, A11yExtra, Live, Message, Messages as _, Pressable as _, Role};
use claudius_client::prompt_cache::PromptCacheTtl;
use claudius_client::state::ChatState;
use claudius_gpui_theme::motion::spinning;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::StreamExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, WindowId,
    deferred, div, px,
};

use crate::advisor::{self, AdvisorBadge};
use crate::compact::{self, Compaction};
use crate::line::{CtxLevel, RowItem, StatusLineModel, StatusProps, label_max_w, status_line};
use crate::modes;
pub use crate::modes::{MODE_LIVE_ID, ModeLive};
use crate::more::{self, Probe};
use crate::picker::{
    self, ContextSummary, ModelList, Pick, PickerInputs, StatusSettings, context_summary_from,
    models_from, settings_from,
};
use crate::seams::Focus;
use crate::seams_view::{self as sv, Seams};
pub use crate::seams_view::{StatusEvent, StatusHost};
use crate::target::{StatusTarget, get};
use crate::tone::{Chip, Tone};

/// Row width at and above which right-cluster buttons show text labels
/// (`64rem` / `@5xl`). Below this (e.g. 880 px at 1280×800 with both side
/// rails open) the right cluster collapses to icon-only so
/// `mode-selector-trigger` stays inside the row instead of clipping under
/// the right rail (U21g1).
pub const WIDE_PX: f32 = 1024.;

/// What the model picker hangs off (U09p).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerAnchor {
    /// The status line's model chip (native: the TS's chip is a label).
    #[default]
    Chip,
    /// The rail's SessionCard header (`anchorRef={modelButtonRef}`,
    /// SessionCard.tsx:311): drawn by the rail ([`StatusLineView::card_picker`]).
    Card,
}

impl PickerAnchor {
    /// The anchor a picker opened by `opener` draws at: the card header's
    /// and the chip's own (SessionCard.tsx:311 hosts its ModelPicker under
    /// the header); a toggle from elsewhere (a bare `/model`) under the card
    /// while it's on screen, else the chip.
    pub fn for_opener(opener: Option<PickerAnchor>, card_shown: bool) -> PickerAnchor {
        opener.unwrap_or(if card_shown {
            PickerAnchor::Card
        } else {
            PickerAnchor::Chip
        })
    }
}

/// The popover that's open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Mode,
    Model,
    /// The workspace chip's switcher (U09c).
    Workspace,
    /// The session picker.
    Session,
    /// The agent picker's menu.
    Agent,
    /// The notification menu.
    Notify,
    /// The verbosity selector's menu.
    Verbose,
}

pub(crate) struct Colors {
    pub(crate) foreground: Rgba,
    pub(crate) panel: Rgba,
    pub(crate) panel_2: Rgba,
    pub(crate) border: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }

    fn tone(&self, t: Tone) -> Hsla {
        match t {
            Tone::Muted => hsla(self.muted),
            Tone::Accent => hsla(self.accent),
            Tone::Foreground => hsla(self.foreground),
            other => step(other.step().expect("a Tailwind tone")),
        }
    }
}

pub(crate) fn step(name: &str) -> Hsla {
    hsla(tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step")))
}

/// Tailwind's `/N` on a color.
pub(crate) fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step_a(name: &str, pct: f64) -> Hsla {
    a(
        tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step")),
        pct,
    )
}

pub(crate) fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)).text_color(color))
}

pub(crate) fn sel(name: impl Into<String>) -> impl Fn() -> String + 'static {
    let name = name.into();
    move || name.clone()
}

pub(crate) fn id(name: impl Into<String>) -> ElementId {
    ElementId::Name(SharedString::from(name.into()))
}

/// A chip's border, background and text (`rounded border px-1.5 py-0.5
/// font-mono text-[10px]`).
fn chip(c: &Colors, look: Chip, name: &str) -> gpui_kit::Stateful<Div> {
    let (border, bg, text) = match look {
        Chip::Panel => (hsla(c.border), hsla(c.panel_2), hsla(c.muted)),
        Chip::Amber => (
            step_a("amber-500", 40.),
            step_a("amber-500", 10.),
            step("amber-200"),
        ),
        Chip::Red => (
            step_a("red-500", 40.),
            step_a("red-500", 10.),
            step("red-200"),
        ),
    };
    div()
        .id(id(name))
        .debug_selector(sel(name))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(6.))
        .py(px(2.))
        .font_family(fonts::MONO)
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(text)
}

/// `<span className="opacity-50">·</span>`, named for what it follows.
fn sep(after: &'static str) -> Div {
    div()
        .debug_selector(move || format!("status-line-sep-{after}"))
        .flex_none()
        .opacity(0.5)
        .child("\u{b7}")
}

/// The status line of one chat.
pub struct StatusLineView {
    pub(crate) target: Arc<dyn StatusTarget>,
    theme: ThemeName,
    now_ms: Option<f64>,
    pub(crate) utc: bool,
    pub(crate) props: Option<StatusProps>,
    width: f32,
    /// The window's width at the last render (Tailwind's `sm:`).
    pub(crate) viewport: f32,
    /// Its height.
    viewport_h: f32,
    /// The window it was last drawn in, whose Escape closes its popover.
    drawn_in: Option<WindowId>,
    pub(crate) open: Option<Popup>,
    /// Where the model picker draws while it's open.
    picker_anchor: PickerAnchor,
    /// The seams' state and the page's parts (U09c).
    pub(crate) seams: Seams,
    models: ModelList,
    models_task: Option<Task<()>>,
    /// The last list that loaded and the session it was for
    /// (SessionCard's `fastModelsRef`, U09g).
    fast_models: Option<(Option<String>, Vec<picker::ModelInfo>)>,
    /// The settings and the cwd they were read for.
    settings: (Option<String>, StatusSettings),
    settings_task: Option<Task<()>>,
    /// The last context reading and its session.
    context: Option<(String, ContextSummary)>,
    /// Each reading's number: every poll lands a new `ctxSummary` object,
    /// whatever it reads.
    context_seq: u64,
    /// `ctxSettling` (U09n): since a compaction finished, the reading it
    /// finished on (`ctxSettleBaselineRef`) and the 4 s cap.
    settle: Option<(Option<u64>, Task<()>)>,
    /// The poll and the `(session, pending)` it runs for.
    context_task: Option<((String, bool), Task<()>)>,
    ticker: Option<Task<()>>,
    ticks: usize,
    /// The page's `onClear` (the Clear button shows with it).
    on_clear: Option<Handler>,
    /// The page's `onCompact` (the Compact button shows with it).
    on_compact: Option<Handler>,
    /// `compacting` and what its completion effect reads now.
    compaction: Compaction,
    turn: compact::TurnFacts,
    /// The two-minute safety net while compacting.
    compact_timer: Option<Task<()>>,
    /// The session the model list was asked for (the picker's `fetchUrl`).
    models_for: Option<Option<String>>,
    /// "More models": the probe while the picker is open.
    probe: Probe,
    probe_task: Option<Task<()>>,
    /// `session.advisorModel`.
    advisor_model: Option<String>,
    /// The picker has the advisor's section (`ChatState::advisor_offered`).
    advisor_offered: bool,
    /// `session.observedPromptCacheTtl` (CC 2.1.347).
    observed_prompt_cache_ttl: Option<PromptCacheTtl>,
    /// Minute-aligned wake-up for the idle prompt-cache countdown (CC 2.1.347).
    cache_timer: Option<Task<()>>,
    /// Model picker search box state (> 25 models, CC 2.1.334).
    model_search: Option<Entity<InputState>>,
    model_search_query: String,
    _model_search_sub: Option<Subscription>,
    /// ModeSelector's screen-reader live region (U22g / U22g3).
    mode_live: ModeLive,
    /// Escape closes the open popover.
    _keys: Subscription,
    _listen: Task<()>,
}

/// What a page button runs (`onClear`, `onCompact`).
type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

impl StatusLineView {
    pub fn new(target: Arc<dyn StatusTarget>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let mut changes = target.changes();
        let listen = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        // Each popover's window `keydown` listener: Escape closes it. The
        // key goes on to whatever has focus (an interceptor that doesn't
        // stop it).
        let weak = cx.entity().downgrade();
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if ev.keystroke.key == "escape" {
                let at = window.window_handle().window_id();
                weak.update(cx, |v, cx| {
                    // The window's own listener: not another window's key.
                    if v.drawn_in == Some(at) {
                        v.close(cx);
                    }
                })
                .ok();
            }
        });
        let mut view = StatusLineView {
            target,
            theme,
            now_ms: None,
            utc: false,
            props: None,
            width: 0.,
            viewport: 0.,
            viewport_h: 0.,
            drawn_in: None,
            open: None,
            picker_anchor: PickerAnchor::Chip,
            models: ModelList::Loading,
            models_task: None,
            fast_models: None,
            settings: (None, StatusSettings::default()),
            settings_task: None,
            context: None,
            context_seq: 0,
            settle: None,
            context_task: None,
            ticker: None,
            ticks: 0,
            on_clear: None,
            on_compact: None,
            compaction: Compaction::default(),
            turn: compact::TurnFacts::default(),
            compact_timer: None,
            models_for: None,
            probe: Probe::default(),
            probe_task: None,
            advisor_model: None,
            advisor_offered: true,
            observed_prompt_cache_ttl: None,
            cache_timer: None,
            model_search: None,
            model_search_query: String::new(),
            _model_search_sub: None,
            mode_live: ModeLive::default(),
            seams: Seams::default(),
            _keys: keys,
            _listen: listen,
        };
        view.refresh(cx);
        view
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// Fixes the clock (the elapsed timers' now) and shows clock times in
    /// UTC: the tests and the screenshots.
    pub fn set_now(&mut self, now_ms: f64, cx: &mut Context<Self>) {
        self.now_ms = Some(now_ms);
        self.utc = true;
        cx.notify();
    }

    /// Fixes the clock as [`Self::set_now`] does, its clock times staying
    /// in local time, as the transcript's are: the site shots (T07b2c).
    pub fn set_now_local(&mut self, now_ms: f64, cx: &mut Context<Self>) {
        self.now_ms = Some(now_ms);
        self.utc = false;
        cx.notify();
    }

    /// The page's `onClear` (StatusLine.tsx:620, ChatSurface.tsx:2481): the
    /// Clear button shows (outside zen) and runs it.
    pub fn set_on_clear(
        &mut self,
        f: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.on_clear = Some(Rc::new(f));
        cx.notify();
    }

    /// The page's `onCompact` (StatusLine.tsx:602, ChatSurface.tsx:2483):
    /// the Compact button shows (outside zen) and runs it through
    /// [`StatusLineView::compact`].
    pub fn set_on_compact(
        &mut self,
        f: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.on_compact = Some(Rc::new(f));
        cx.notify();
    }

    /// The Compact button (`startCompaction`, ChatSurface.tsx:2150): the
    /// disabled button takes no press (not ready, or mid-turn); one
    /// already compacting does nothing; else `compacting` latches and the
    /// page sends `/compact`. `false` when nothing was sent.
    pub fn compact(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &self.props else { return false };
        if compact::compact_disabled(p.ready, p.pending) {
            return false;
        }
        self.start_compaction(window, cx)
    }

    /// `startCompaction` itself, which the context banner's button runs
    /// too (ContextWarningBanner's `onCompact`, U09n): nothing while one
    /// runs or mid-turn; else `compacting` latches and the page sends
    /// `/compact`. `false` when nothing was sent.
    pub fn start_compaction(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(on_compact) = self.on_compact.clone() else {
            return false;
        };
        if self.props.is_none() || !self.compaction.start(self.turn) {
            return false;
        }
        self.compact_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(compact::COMPACTING_TIMEOUT_MS))
                .await;
            this.update(cx, |this, cx| {
                this.compaction.time_out();
                cx.notify();
            })
            .ok();
        }));
        on_compact(window, cx);
        cx.notify();
        true
    }

    /// `compacting` (the context banner's "Compacting…").
    pub fn compacting(&self) -> bool {
        self.compaction.compacting()
    }

    /// `ctxSettling` (ChatSurface.tsx:371): from a compaction's end until
    /// a fresh context reading lands (or [`compact::SETTLE_CAP_MS`]), the
    /// context banner stays hidden so it doesn't flash the old percent.
    pub fn settling(&self) -> bool {
        self.settle.is_some()
    }

    /// `ctxSummary?.percentage` for the shown session: `None` before its
    /// first reading (or after a switch), and for a reading whose
    /// `percentage` isn't a number.
    pub fn context_percent(&self) -> Option<f64> {
        self.props.as_ref().and_then(|p| p.context_percent)
    }

    /// `ctxSummary` for the shown session (`None` before its first
    /// reading or after a switch): the "Resume from summary" offer reads
    /// its `totalTokens` and `readAt` (U09r).
    pub fn context_summary(&self) -> Option<ContextSummary> {
        match (&self.context, self.props.as_ref()) {
            (Some((sid, c)), Some(p)) if p.session_id.as_deref() == Some(sid.as_str()) => Some(*c),
            _ => None,
        }
    }

    /// Calls `f` with the chat's state, the `session` the page's banners
    /// read beside this line's (U09r); `false` (and no call) without one.
    pub fn read_chat(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.target.read(f)
    }

    /// The shown session's reading, by number (`None`: no reading for this
    /// session, `ctxSummary === null`).
    fn context_reading(&self) -> Option<u64> {
        match (&self.context, self.props.as_ref()) {
            (Some((sid, _)), Some(p)) if p.session_id.as_deref() == Some(sid.as_str()) => {
                Some(self.context_seq)
            }
            _ => None,
        }
    }

    /// The completion effect's tail (ChatSurface.tsx:2171): the reading it
    /// finished on is the baseline, the banner hides until another lands
    /// (or 4 s), and the watcher re-polls (`setCtxRefreshSignal`: a new
    /// loop whose first poll is 1.5 s in).
    fn start_settle(&mut self, cx: &mut Context<Self>) {
        let base = self.context_reading();
        let cap = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(compact::SETTLE_CAP_MS))
                .await;
            this.update(cx, |this, cx| {
                this.settle = None;
                cx.notify();
            })
            .ok();
        });
        self.settle = Some((base, cap));
        self.context_task = None;
    }

    /// The view's clock: the fixed one, else the wall clock.
    pub fn clock_ms(&self) -> f64 {
        self.now_ms
            .unwrap_or_else(|| claudius_core::now_ms() as f64)
    }

    /// The props as last read, the host's parts in (`None`: no chat).
    pub fn props(&self) -> Option<&StatusProps> {
        self.props.as_ref()
    }

    /// The permission mode's live region text (empty until a change, U22g3).
    pub fn mode_announcement(&self) -> &str {
        self.mode_live.said()
    }

    /// The status line as it draws now.
    pub fn model(&self) -> Option<StatusLineModel> {
        let p = self.props.as_ref()?;
        let now = self.clock_ms();
        Some(if self.utc {
            status_line(p, now, &chrono::Utc)
        } else {
            status_line(p, now, &chrono::Local)
        })
    }

    pub fn open(&self) -> Option<Popup> {
        self.open
    }

    /// The model picker's list.
    pub fn models(&self) -> &ModelList {
        &self.models
    }

    pub fn settings(&self) -> &StatusSettings {
        &self.settings.1
    }

    /// Whether the one-second tick runs.
    pub fn ticking(&self) -> bool {
        self.ticker.is_some()
    }

    pub fn ticks(&self) -> usize {
        self.ticks
    }

    /// The row is at least [`WIDE_PX`] wide (right-cluster labels shown).
    pub fn wide(&self) -> bool {
        self.width >= WIDE_PX
    }

    /// Opens a popover, or closes the one open (`setOpen((o) => !o)`).
    /// The model picker opens under the rail card's header while the card
    /// is on screen (the TS's only picker is the card's: a bare `/model`
    /// or `/advisor` opens it there), else under the model chip.
    pub fn toggle(&mut self, popup: Popup, cx: &mut Context<Self>) {
        self.toggle_at(popup, None, cx);
    }

    /// The rail card's header (`setPickerOpen((o) => !o)`,
    /// SessionCard.tsx:247): the picker opens under the header, whether or
    /// not the chat knows its model yet.
    pub fn toggle_from_card(&mut self, cx: &mut Context<Self>) {
        self.toggle_at(Popup::Model, Some(PickerAnchor::Card), cx);
    }

    /// Where the open picker draws.
    pub fn picker_anchor(&self) -> PickerAnchor {
        self.picker_anchor
    }

    pub(crate) fn toggle_at(
        &mut self,
        popup: Popup,
        anchor: Option<PickerAnchor>,
        cx: &mut Context<Self>,
    ) {
        if self.props.is_none() {
            return;
        }
        if self.open == Some(popup) {
            self.open = None;
            self.closed(popup);
        } else {
            if let Some(was) = self.open.take() {
                self.closed(was);
            }
            self.open = Some(popup);
            if popup == Popup::Model {
                self.picker_anchor = PickerAnchor::for_opener(anchor, self.seams.host.card_shown);
                // The picker mounts afresh: no probe or search query yet.
                self.probe = Probe::default();
                self.probe_task = None;
                self.model_search = None;
                self.model_search_query.clear();
                self._model_search_sub = None;
                self.load_models(cx);
            }
            self.opened(popup, cx);
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(was) = self.open.take() {
            self.closed(was);
            cx.notify();
        }
    }

    /// Picks a permission mode (`onModeChange(m)`, then the menu closes).
    /// A mode the menu doesn't list (a disabled one) isn't picked.
    pub fn pick_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let Some(p) = &self.props else { return };
        let listed = modes::menu(&p.permission_mode, &p.disabled_modes)
            .iter()
            .any(|o| o.meta.mode == mode);
        if !listed {
            return;
        }
        let m = mode.to_owned();
        self.target
            .act(Box::new(move |s, env| s.set_permission_mode(&m, env)));
        self.open = None;
        cx.notify();
    }

    /// Shift+Tab's `nextPermissionMode` (ChatSurface.tsx:1210). `false`
    /// with no chat. The next mode counts from the shown one, so nothing is
    /// picked while that isn't known or the tab is still waking.
    pub fn cycle_mode(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = &self.props else { return false };
        if p.permission_mode == modes::UNKNOWN_MODE.mode || self.target.waking() {
            return true;
        }
        let next = modes::next_permission_mode(&p.permission_mode, &p.disabled_modes);
        self.target
            .act(Box::new(move |s, env| s.set_permission_mode(next, env)));
        cx.notify();
        true
    }

    /// An advisor row (`onPickAdvisor(choice)` → `setAdvisorModel`,
    /// SessionCard.tsx:350); the picker stays open. `None`: no advisor.
    pub fn pick_advisor(&mut self, choice: Option<&'static str>, cx: &mut Context<Self>) {
        self.target
            .act(Box::new(move |s, env| s.set_advisor_model(choice, env)));
        cx.notify();
    }

    /// The advisor section as the open picker draws it.
    pub fn advisor_section(&self) -> advisor::AdvisorSection {
        let models = match &self.models {
            ModelList::Loading => None,
            ModelList::Failed(_) => Some(&[][..]),
            ModelList::Loaded(l) => Some(l.as_slice()),
        };
        advisor::advisor_section(
            models,
            self.picker_inputs().current_model.as_deref(),
            self.advisor_model.as_deref(),
        )
    }

    /// "More models" as the open picker draws it (`None`: hidden).
    pub fn more_section(&self) -> Option<more::MoreSection> {
        let models = match &self.models {
            ModelList::Loaded(l) => Some(l.as_slice()),
            _ => None,
        };
        more::more_section(
            models,
            &self.probe,
            self.picker_inputs().current_model.as_deref(),
        )
    }

    /// The picker closed: a probe still running is dropped and the search
    /// query resets (as the TS picker unmounts on close).
    pub(crate) fn drop_probe(&mut self) {
        self.probe_task = None;
        self.model_search = None;
        self.model_search_query.clear();
        self._model_search_sub = None;
    }

    /// The model picker's current search query (CC 2.1.334).
    pub fn model_query(&self) -> &str {
        &self.model_search_query
    }

    /// Sets the model picker's search query programmatically (for tests).
    pub fn set_model_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.model_search_query = query.into();
        cx.notify();
    }

    /// Lazily builds and focuses the search input when the open model picker
    /// has more than 25 models (CC 2.1.334).
    /// What each frame of its window starts with. A host that draws only
    /// the picker, under the rail's card, calls it itself (a pop-out).
    pub fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A press's click-outside and its trigger have both run by now.
        self.seams.downed_out = None;
        let viewport = window.viewport_size();
        self.viewport = f32::from(viewport.width);
        self.viewport_h = f32::from(viewport.height);
        self.drawn_in = Some(window.window_handle().window_id());
        self.ensure_model_search(window, cx);
    }

    fn ensure_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wants = self.open == Some(Popup::Model)
            && matches!(&self.models, ModelList::Loaded(list) if picker::needs_model_search(list.len()));
        if !wants {
            return;
        }
        if self.model_search.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            // `placeholder:text-[var(--muted)]` (ModelPicker.tsx:425, U43a2).
            let mut s = InputState::new(window, cx)
                .placeholder("Search models")
                .placeholder_color(claudius_gpui_theme::placeholder_muted(100.));
            if !self.model_search_query.is_empty() {
                s.set_value(self.model_search_query.clone(), window, cx);
            }
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&input, |this, entity, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.model_search_query = entity.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.model_search = Some(input);
        self._model_search_sub = Some(sub);
    }

    /// The probe's state.
    pub fn probe(&self) -> &Probe {
        &self.probe
    }

    /// "More models"' header: expands (probing the first time) or
    /// collapses (dropping a probe still running: the effect's abort).
    pub fn toggle_more(&mut self, cx: &mut Context<Self>) {
        self.probe.expanded = !self.probe.expanded;
        self.probe_task = None;
        if self.probe.wants_fetch() {
            let rx = self.target.fetch(get(more::PROBE_URL));
            self.probe_task = Some(cx.spawn(async move |this, cx| {
                let Ok(outcome) = rx.await else { return };
                this.update(cx, |this, cx| {
                    match more::probe_from(&outcome) {
                        Ok(rows) => this.probe.results = Some(rows),
                        Err(e) => this.probe.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// A probed row: one that answered picks its model (the picker stays
    /// open); a failed one is disabled.
    pub fn pick_probed(&mut self, value: &str, cx: &mut Context<Self>) {
        let ok = self
            .probe
            .results
            .iter()
            .flatten()
            .any(|r| r.value == value && r.ok);
        if ok {
            self.pick(Pick::Model(value.to_owned()), cx);
        }
    }

    /// A choice in the model picker.
    pub fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let closes = pick.closes();
        self.target.act(Box::new(move |s, env| match pick {
            Pick::Model(v) => s.set_model(Some(&v), None, env),
            Pick::Effort(l) => s.set_effort(&l, false, env),
            Pick::Ultracode(on) => s.set_ultracode(on, env),
            Pick::Fast(on) => s.set_fast(on, env),
        }));
        if closes {
            self.open = None;
        }
        cx.notify();
    }

    /// The list SessionCard remembers for a bare `/fast` (its
    /// `fastModelsRef`): the last one that loaded, and its session.
    pub fn fast_models(&self) -> Option<&(Option<String>, Vec<picker::ModelInfo>)> {
        self.fast_models.as_ref()
    }

    /// SessionCard's claim of a bare `/fast` (SessionCard.tsx:216; the
    /// toggle is always wired): declined only when a list loaded for this
    /// session and the session's model (`findModelEntry`) has no fast
    /// mode. Before a list loaded for this session, support is unknown
    /// and the card claims it.
    pub fn claims_fast(&self) -> bool {
        let session = self.props.as_ref().and_then(|p| p.session_id.clone());
        match &self.fast_models {
            Some((sid, models)) if *sid == session => {
                picker::find_model_entry(models, self.picker_inputs().current_model.as_deref())
                    .is_some_and(|m| m.supports_fast_mode)
            }
            _ => true,
        }
    }

    /// The picker's inputs from the props (SessionCard.tsx:308).
    pub fn picker_inputs(&self) -> PickerInputs {
        let mut i = PickerInputs {
            max_effort_level: self.settings.1.max_effort_level.clone(),
            now_ms: self.clock_ms(),
            query: self.model_search_query.clone(),
            ..PickerInputs::default()
        };
        self.target.read(&mut |s: &ChatState| {
            i.current_model = s.model.as_str().map(str::to_owned);
            i.ultracode = s.ultracode;
            i.fast_mode = s.effective_fast_mode();
            i.fast_mode_active = s.fast_mode_state.as_str() == Some("on");
        });
        i
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        let sid = self.props.as_ref().and_then(|p| p.session_id.clone());
        self.models_for = Some(sid.clone());
        let for_session = sid.clone();
        // A resting tab has no session to ask: the list the workspace form
        // picks from.
        let resting = self.props.as_ref().is_some_and(|p| p.resting);
        let url = if resting {
            Some(picker::GLOBAL_MODELS_URL.to_owned())
        } else {
            picker::models_url(sid.as_deref())
        };
        let Some(url) = url else {
            self.models = picker::no_session();
            self.models_task = None;
            return;
        };
        self.models = ModelList::Loading;
        let rx = self.target.fetch(get(url));
        self.models_task = Some(cx.spawn(async move |this, cx| {
            let outcome = rx.await.unwrap_or_else(|_| {
                claudius_client::effect::FetchOutcome::Failed("Failed to fetch".into())
            });
            let _ = this.update(cx, |this, cx| {
                this.models = models_from(&outcome);
                // `onModelsLoaded(list)` (SessionCard.tsx:335): a list that
                // loaded is remembered with the session it's for.
                // A switch while it loaded aborted the TS's fetch.
                let current = this.props.as_ref().and_then(|p| p.session_id.clone());
                if let ModelList::Loaded(list) = &this.models
                    && current == for_session
                {
                    this.fast_models = Some((for_session, list.clone()));
                }
                cx.notify();
            });
        }));
    }

    /// Re-reads the chat, then syncs the polls and the tick to it.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let mut next = None;
        let mut advisor_offered = true;
        let (mut turn, mut advisor_model, mut observed_ttl) =
            (compact::TurnFacts::default(), None, None);
        self.target.read(&mut |s: &ChatState| {
            next = Some(StatusProps::of(s));
            turn = compact::TurnFacts {
                pending: s.pending,
                boundaries: compact::compact_boundaries(&s.system_entries),
                completed_at: s.last_turn_completed_at,
            };
            advisor_model = s.advisor_model.clone();
            advisor_offered = s.advisor_offered();
            observed_ttl = s.observed_prompt_cache_ttl;
        });
        self.turn = turn;
        self.advisor_model = advisor_model;
        self.advisor_offered = advisor_offered;
        self.observed_prompt_cache_ttl = observed_ttl;
        if let Some(p) = next.as_mut() {
            p.disabled_modes = self.settings.1.disabled_modes();
            p.clock = self.settings.1.clock.clone();
            p.prompt_cache_ttl_ms = crate::line::resolve_prompt_cache_ttl(
                self.settings.1.prompt_cache_ttl,
                self.observed_prompt_cache_ttl,
            )
            .map(crate::line::prompt_cache_ttl_ms);
            p.zen = self.seams.host.focus == Focus::Zen;
            p.context_percent = match (&self.context, &p.session_id) {
                (Some((sid, c)), Some(cur)) if sid == cur => c.percentage,
                _ => None,
            };
        }
        // A restored tab woke: what its session answers is asked again.
        let asleep = |p: &Option<StatusProps>| p.as_ref().is_some_and(|p| p.resting);
        if asleep(&self.props) && !asleep(&next) {
            self.models_for = None;
            self.seams.agents = None;
            self.seams.agents_task = None;
            self.seams.notify.key = None;
            self.retry_verbose(cx);
        } else if self.props.is_none() && next.is_some() {
            self.retry_verbose(cx);
        }
        self.props = next;
        // ModeSelector's live region (ModeSelector.tsx:91-97, :120-127, U22g3):
        // silent for the mode it mounts with, announces each later change,
        // and drops when unmounted (zen or no chat).
        match &self.props {
            Some(p) if !p.zen => {
                self.mode_live.observe(&p.permission_mode, |m| {
                    modes::announcement(modes::trigger_meta(m))
                });
            }
            _ => {
                self.mode_live.unmount();
            }
        }
        if self.props.is_none()
            && let Some(was) = self.open.take()
        {
            self.closed(was);
        }
        // `startCompaction`'s completion effect.
        if self.compaction.observe(turn) {
            self.compact_timer = None;
            self.start_settle(cx);
        }
        // The settle ends once another reading replaces its baseline
        // (`ctxSummary !== ctxSettleBaselineRef.current`).
        if let Some((base, _)) = &self.settle
            && self.context_reading() != *base
        {
            self.settle = None;
        }
        // The open picker's `fetchUrl` follows the session (U09j).
        if self.open == Some(Popup::Model) {
            let sid = self.props.as_ref().and_then(|p| p.session_id.clone());
            if self.models_for.as_ref() != Some(&sid) {
                self.load_models(cx);
            }
        }
        // The open agent menu's effect runs again once the session is known.
        if self.open == Some(Popup::Agent) {
            self.load_agents(cx);
        }
        self.sync_notify(cx);
        self.sync_settings(cx);
        self.sync_context(cx);
        self.sync_ticker(cx);
        self.sync_cache_timer(cx);
        cx.notify();
    }

    fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let cwd = self.props.as_ref().and_then(|p| p.session_root.clone());
        if cwd == self.settings.0 {
            return;
        }
        self.settings = (cwd.clone(), StatusSettings::default());
        self.settings_task = None;
        let Some(url) = picker::settings_url(cwd.as_deref()) else {
            return;
        };
        let rx = self.target.fetch(get(url));
        self.settings_task = Some(cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.settings.0 == cwd {
                    this.settings.1 = settings_from(&outcome);
                    this.refresh(cx);
                }
            });
        }));
    }

    /// `useContextWatcher(sessionId, pending)`: a new poll loop on each
    /// change of either, its first poll 1.5 s in. None on a resting tab
    /// (ChatSurface.tsx:404): the route would resume it.
    fn sync_context(&mut self, cx: &mut Context<Self>) {
        let key = self.props.as_ref().filter(|p| !p.resting).and_then(|p| {
            p.session_id
                .clone()
                .filter(|s| !s.is_empty())
                .map(|s| (s, p.pending))
        });
        if key.as_ref() == self.context_task.as_ref().map(|(k, _)| k) {
            return;
        }
        self.context_task = None;
        let Some((sid, pending)) = key.clone() else {
            return;
        };
        let target = self.target.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut delay = picker::CONTEXT_FIRST_POLL_MS;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let rx = target.fetch(get(picker::context_url(&sid)));
                if let Ok(outcome) = rx.await
                    && let Some(reading) = context_summary_from(&outcome, 0.0)
                {
                    let sid = sid.clone();
                    let alive = this.update(cx, |this, cx| {
                        // `readAt: Date.now()` as it lands.
                        let read_at = this.clock_ms();
                        this.context = Some((sid, ContextSummary { read_at, ..reading }));
                        this.context_seq += 1;
                        this.refresh(cx);
                    });
                    if alive.is_err() {
                        break;
                    }
                }
                delay = picker::context_poll_delay_ms(pending);
            }
        });
        self.context_task = Some((key.expect("checked"), task));
    }

    /// Ticks while the turn's or a hook's timer shows.
    fn sync_ticker(&mut self, cx: &mut Context<Self>) {
        let needs = self
            .model()
            .is_some_and(|m| m.elapsed.is_some() || m.hook.is_some());
        if needs == self.ticker.is_some() {
            return;
        }
        self.ticker = needs.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let alive = this.update(cx, |this, cx| {
                        this.ticks += 1;
                        cx.notify();
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
        });
    }

    /// Minute-aligned wake-up for the idle prompt-cache countdown
    /// (`usePromptCacheMinutesLeft`, StatusLine.tsx, CC 2.1.347): wakes at the
    /// next boundary where `ceil(leftMs / 60s)` drops (+50ms), and stops once
    /// expired or while starting/working.
    fn sync_cache_timer(&mut self, cx: &mut Context<Self>) {
        self.cache_timer = None;
        let Some(p) = self.props.as_ref() else { return };
        let Some(m) = self.model() else { return };
        if m.prompt_cache.is_none() {
            return;
        }
        let (Some(last), Some(ttl)) = (p.prompt_cache_last_activity_at, p.prompt_cache_ttl_ms)
        else {
            return;
        };
        let now = self.clock_ms();
        let left_ms = last + ttl - now;
        if left_ms <= 0.0 || !left_ms.is_finite() {
            return;
        }
        let rem = left_ms % 60_000.0;
        let until_next = (if rem == 0.0 { 60_000.0 } else { rem }) + 50.0;
        self.cache_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(until_next.max(50.0) as u64))
                .await;
            this.update(cx, |this, cx| {
                this.sync_cache_timer(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn measured(&mut self, width: f32, cx: &mut Context<Self>) {
        let was = self.wide();
        self.width = width;
        if was != self.wide() {
            // Called while drawing, where a redraw asked for is lost (GF657).
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                this.update(cx, |_, cx| cx.notify()).ok();
            });
        }
    }
}

impl Render for StatusLineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame(window, cx);
        let c = Colors::of(self.theme);
        let Some(m) = self.model() else {
            return div().into_any_element();
        };
        let wide = self.wide();
        let entity = cx.entity().downgrade();
        let left = left_cluster(self, &m, &c, cx);
        let right = right_cluster(self, &m, &c, wide, cx);
        div()
            .on_children_prepainted(move |bounds, _, cx| {
                if let Some(b) = bounds.first() {
                    let w = f32::from(b.size.width);
                    entity.update(cx, |this, cx| this.measured(w, cx)).ok();
                }
            })
            .w_full()
            .flex_none()
            .child(
                div()
                    .id("status-line")
                    .debug_selector(|| "status-line".into())
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(hsla(c.border))
                    .bg(hsla(c.panel))
                    .px(px(16.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(hsla(c.muted))
                    // The `clip-path` backstop (StatusLine.tsx:321): what
                    // runs past the row's edge is cut off; the popovers
                    // are deferred and paint whole.
                    .overflow_x_hidden()
                    .children(left)
                    .child(right),
            )
            .into_any_element()
    }
}

fn left_cluster(
    this: &StatusLineView,
    m: &StatusLineModel,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = Vec::new();
    // The workspace breadcrumb and switcher (StatusLine.tsx:302).
    if let Some(w) = &this.seams.host.workspace {
        out.push(sv::workspace_chip(this, w, c, cx));
        out.push(sep("workspace").into_any_element());
    }
    let tone = c.tone(m.status.tone());
    let status = m.status.as_str();
    // The dot (`status-line-dot`); busy, the ping's halo around it.
    out.push(
        div()
            .debug_selector(sel(format!("status-line-dot-{status}")))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(10.))
            .when(m.busy, |d| {
                d.child(
                    div()
                        .debug_selector(|| "status-line-dot-halo".into())
                        .absolute()
                        .size_full()
                        .rounded_full()
                        .bg(Hsla { a: 0.35, ..tone }),
                )
            })
            .child(
                div()
                    .size(px(if m.busy { 7. } else { 10. }))
                    .rounded_full()
                    .bg(tone),
            )
            .into_any_element(),
    );
    out.push(sv::session_picker(this, c, cx));
    if let Some(w) = &m.worktree {
        out.push(
            chip(c, Chip::Amber, "status-line-worktree")
                .children(icon("GitBranch", 12., step("amber-200")))
                .child(div().max_w(px(192.)).truncate().child(w.text.clone()))
                .tooltip(tip(w.title.clone()))
                .into_any_element(),
        );
    }
    if let Some(title) = m.reconnecting {
        out.push(
            chip(c, Chip::Amber, "status-line-stream")
                .children(icon("WifiOff", 12., step("amber-200")))
                .child("Reconnecting")
                .tooltip(tip(title.to_owned()))
                .into_any_element(),
        );
    }
    out.push(sep("session").into_any_element());
    out.push(
        div()
            .id("status-line-text")
            .debug_selector(|| "status-line-text".into())
            .flex_none()
            .whitespace_nowrap()
            .child(m.label.clone())
            .when_some(m.label_title.clone(), |d, t| d.tooltip(tip(t)))
            .into_any_element(),
    );
    if let Some(model) = &m.model {
        out.push(sep("label").into_any_element());
        let open = this.open == Some(Popup::Model);
        let item = if model.deprecated {
            RowItem::DeprecatedModel
        } else {
            RowItem::Model
        };
        let trigger = if model.deprecated {
            chip(c, Chip::Amber, "status-line-model-deprecated")
                .children(icon("AlertTriangle", 12., step("amber-200")))
                .child(div().max_w(px(224.)).truncate().child(model.text.clone()))
        } else {
            // `max-w-[10rem] truncate … sm:max-w-[14rem]` (:448):
            // `truncate`'s `overflow: hidden` makes its automatic minimum
            // 0, so it gives up width before the chips beside it.
            div()
                .id("status-line-model")
                .debug_selector(|| "status-line-model".into())
                .max_w(px(label_max_w(this.viewport)))
                .truncate()
                .font_family(fonts::MONO)
                .opacity(if open { 1. } else { 0.8 })
                .hover(|d| d.opacity(1.))
                .child(model.text.clone())
        };
        // The deprecation chip's `aria-label` (CC 2.1.353) names it; the
        // plain label has none, so the trigger says what it opens.
        let name = model
            .aria_label
            .clone()
            .unwrap_or_else(|| format!("Model: {}", model.text));
        let trigger = trigger
            .cursor_pointer()
            .pressable(Role::Button, name, c.accent)
            .disclosure(open)
            .tooltip(tip(model.title.clone()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.trigger(Popup::Model, cx)),
            )
            .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
                if e.is_keyboard() {
                    this.trigger(Popup::Model, cx);
                }
            }))
            .a11y();
        out.push(
            div()
                .relative()
                .flex()
                .map(|d| {
                    if item.shrinks() {
                        d.min_w_0()
                    } else {
                        d.flex_none()
                    }
                })
                .child(trigger)
                .when(open && this.picker_anchor == PickerAnchor::Chip, |d| {
                    d.child(model_panel(this, c, PickerAnchor::Chip, cx))
                })
                .into_any_element(),
        );
    }
    out.push(sep("model").into_any_element());
    let agent = &m.agent;
    let pill = chip(c, Chip::Panel, "status-line-agent")
        .px(px(4.))
        .opacity(if agent.named { 0.8 } else { 0.5 })
        .children(icon("Bot", 12., hsla(c.muted)))
        .child(div().max_w(px(128.)).truncate().child(agent.text.clone()))
        .tooltip(tip(agent.title.clone()));
    out.push(sv::agent_picker(this, pill, &agent.text, c, cx));
    if let Some(acct) = &m.account {
        out.push(sep("agent").into_any_element());
        let name = if acct.drift {
            "status-line-account-drift"
        } else {
            "status-line-account"
        };
        let look = if acct.drift { Chip::Amber } else { Chip::Panel };
        let target = this.target.clone();
        out.push(
            chip(c, look, name)
                .children(icon(
                    "Users",
                    12.,
                    if acct.drift {
                        step("amber-200")
                    } else {
                        hsla(c.muted)
                    },
                ))
                .child(div().max_w(px(128.)).truncate().child(acct.text.clone()))
                .tooltip(tip(acct.title.clone()))
                .when(acct.drift, |d| {
                    d.cursor_pointer()
                        .pressable(Role::Button, format!("Account: {}", acct.text), c.accent)
                        .on_click(move |_, _, _| {
                            target.act(Box::new(|s, env| s.move_to_active_account(env)));
                        })
                })
                .a11y()
                .into_any_element(),
        );
    }
    out
}

fn right_cluster(
    this: &StatusLineView,
    m: &StatusLineModel,
    c: &Colors,
    wide: bool,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let mut row = div()
        .debug_selector(|| "status-line-right".into())
        .ml_auto()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.));
    if m.zen {
        // Zen: only the focus toggle (StatusLine.tsx:533).
        if this.seams.host.cycle_focus {
            row = row.child(sv::focus_toggle(this, wide, c, cx));
        }
        return row.into_any_element();
    }
    if let Some(cost) = &m.cost {
        let label = match &cost.tokens {
            Some(t) => format!("Session cost: {} {t}", cost.cost),
            None => format!("Session cost: {}", cost.cost),
        };
        row = row.child(
            chip(c, Chip::Panel, "status-line-cost")
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|d| d.bg(hsla(c.panel)))
                .child(cost.cost.clone())
                .when_some(cost.tokens.clone(), |d, t| {
                    d.child(div().ml(px(0.)).opacity(0.7).child(t))
                })
                .tooltip(tip(crate::line::COST_TITLE.into()))
                .pressable(Role::Button, label, c.accent)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(StatusEvent::OpenCost)))
                .a11y(),
        );
    }
    if let Some(f) = &m.fast {
        let look = if f.on { Chip::Amber } else { Chip::Panel };
        row = row.child(
            chip(c, look, "status-line-fast")
                .rounded(px(6.))
                .child(f.text.clone())
                .when(f.on && wide, |d| {
                    d.child(div().text_size(px(9.)).opacity(0.8).child("\u{b7} credits"))
                })
                .tooltip(tip(f.title.clone())),
        );
    }
    if let Some(ctx) = &m.context {
        let (hover, panel) = (ctx.level, c.panel);
        row = row.child(
            chip(c, ctx.level.chip(), "status-line-context")
                .rounded(px(6.))
                .when(ctx.level != CtxLevel::Ok, |d| {
                    let col = if ctx.level == CtxLevel::Danger {
                        step("red-200")
                    } else {
                        step("amber-200")
                    };
                    d.children(icon("AlertTriangle", 12., col))
                })
                .child(ctx.text.clone())
                .cursor_pointer()
                .hover(move |d| {
                    d.bg(match hover {
                        CtxLevel::Ok => hsla(panel),
                        CtxLevel::Warn => step_a("amber-500", 20.),
                        CtxLevel::Danger => step_a("red-500", 20.),
                    })
                })
                .tooltip(tip(ctx.level.title().into()))
                .pressable(Role::Button, ctx.text.clone(), c.accent)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(StatusEvent::OpenContext)))
                .a11y(),
        );
    }
    // `{onCompact && <button …>}` (StatusLine.tsx:602): disabled until the
    // chat is ready and while a turn runs; the label only on a wide row.
    if this.on_compact.is_some() {
        let disabled = this
            .props
            .as_ref()
            .is_none_or(|p| compact::compact_disabled(p.ready, p.pending));
        row = row.child(
            div()
                .id("status-line-compact")
                .debug_selector(sel(if disabled {
                    "status-line-compact-disabled"
                } else {
                    "status-line-compact"
                }))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(hsla(c.border))
                .bg(hsla(c.panel_2))
                .px(px(6.))
                .py(px(2.))
                .children(icon("Minimize2", 12., hsla(c.muted)))
                .when(wide, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "status-line-compact-label".into())
                            .text_size(px(10.))
                            .child("Compact"),
                    )
                })
                .tooltip(tip(compact::COMPACT_TITLE.into()))
                .map(|d| {
                    if disabled {
                        d.opacity(0.4)
                    } else {
                        d.cursor_pointer().hover(|d| d.bg(hsla(c.panel)))
                    }
                })
                // `<button disabled>`: out of the Tab order while disabled.
                .clickable_or_disabled(
                    disabled,
                    Role::Button,
                    "Compact",
                    c.accent,
                    cx.listener(|this, _, window, cx| {
                        this.compact(window, cx);
                    }),
                ),
        );
    }
    // `{onClear && <button …>}` (StatusLine.tsx:620): after Compact, the
    // label only on a wide row.
    if let Some(on_clear) = this.on_clear.clone() {
        row = row.child(
            div()
                .id("status-line-clear")
                .debug_selector(|| "status-line-clear".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(hsla(c.border))
                .bg(hsla(c.panel_2))
                .hover(|d| d.bg(hsla(c.panel)))
                .px(px(6.))
                .py(px(2.))
                .cursor_pointer()
                .children(icon("Eraser", 12., hsla(c.muted)))
                .when(wide, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "status-line-clear-label".into())
                            .text_size(px(10.))
                            .child("Clear"),
                    )
                })
                .tooltip(tip(crate::line::CLEAR_TITLE.into()))
                .pressable(Role::Button, "Clear", c.accent)
                .on_click(move |_, window, cx| on_clear(window, cx))
                .a11y(),
        );
    }
    if this.seams.host.notifications.is_some() {
        row = row.child(sv::notify_menu(this, c, cx));
    }
    row = row.children(sv::copy_button(this, wide, c, cx));
    if this.seams.host.cycle_focus {
        row = row.child(sv::focus_toggle(this, wide, c, cx));
    }
    row = row.child(sv::verbose_selector(this, wide, c, cx));
    row = row.child(mode_selector(this, m, c, wide, cx));
    if let Some(e) = m.elapsed.as_ref().filter(|_| wide) {
        row = row.child(
            div()
                .id("status-line-elapsed")
                .debug_selector(|| "status-line-elapsed".into())
                .flex_none()
                .whitespace_nowrap()
                .font_family(fonts::MONO)
                .opacity(0.7)
                .child(e.clone())
                .tooltip(tip(crate::line::ELAPSED_TITLE.into())),
        );
    }
    if let Some(h) = &m.hook {
        row = row.child(
            div()
                .id("status-line-hook")
                .debug_selector(|| "status-line-hook".into())
                .flex_none()
                .whitespace_nowrap()
                .text_color(step("sky-400"))
                .child(h.text.clone())
                .tooltip(tip(h.title.clone())),
        );
    }
    if let Some(d) = m.done_at.as_ref().filter(|_| wide) {
        row = row.child(
            div()
                .id("status-line-done")
                .debug_selector(|| "status-line-done".into())
                .flex_none()
                .whitespace_nowrap()
                .opacity(0.7)
                .child(format!("done {d}"))
                .tooltip(tip(crate::line::DONE_TITLE.into())),
        );
    }
    if let Some(pc) = m.prompt_cache.as_ref().filter(|_| wide) {
        row = row.child(
            div()
                .id("status-line-prompt-cache")
                .debug_selector(|| "status-line-prompt-cache".into())
                .flex_none()
                .whitespace_nowrap()
                .opacity(0.7)
                .child(pc.text.clone())
                .tooltip(tip(pc.title.clone())),
        );
    }
    row.into_any_element()
}

fn mode_selector(
    this: &StatusLineView,
    m: &StatusLineModel,
    c: &Colors,
    wide: bool,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let meta = m.mode.meta;
    let open = this.open == Some(Popup::Mode);
    let trigger = div()
        .id("mode-selector-trigger")
        .debug_selector(|| "mode-selector-trigger".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(hsla(c.border))
        .bg(hsla(if open { c.panel } else { c.panel_2 }))
        .hover(|d| d.bg(hsla(c.panel)))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(12.))
        .cursor_pointer()
        .children(icon(meta.icon, 14., c.tone(meta.tone)))
        .when(wide, |d| {
            d.child(
                div()
                    .debug_selector(|| "mode-selector-label".into())
                    .text_color(hsla(c.foreground))
                    .child(meta.label),
            )
        })
        .children(icon("ChevronDown", 12., a(c.muted, 60.)))
        .tooltip(tip(m.mode.title.clone()))
        .pressable(Role::Button, format!("Mode: {}", meta.label), c.accent)
        .disclosure(open)
        // On press, so the click outside that just closed the menu leaves
        // it closed (U09j).
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Mode, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Mode, cx);
            }
        }))
        .a11y();
    div()
        .relative()
        .flex_none()
        .child(mode_live_region(this.mode_live.said()))
        .child(trigger)
        .when(open, |d| d.child(mode_menu(this, c, cx)))
        .into_any_element()
}

/// ModeSelector's `sr-only` polite live region (ModeSelector.tsx:120-127, U22g3).
fn mode_live_region(text: &str) -> A11yExtra<Stateful<Div>> {
    let value: SharedString = text.to_owned().into();
    div()
        .id(MODE_LIVE_ID)
        .a11y_message(Message::Status, Live::Polite, value)
        .absolute()
        .w(px(1.))
        .h(px(1.))
        .overflow_hidden()
}

/// The open mode menu (`w-72`, under the trigger, right-aligned).
fn mode_menu(this: &StatusLineView, c: &Colors, cx: &mut Context<StatusLineView>) -> AnyElement {
    let (mode, disabled) = this
        .props
        .as_ref()
        .map(|p| (p.permission_mode.clone(), p.disabled_modes.clone()))
        .unwrap_or_default();
    let options = modes::menu(&mode, &disabled);
    let last_idx = options.len().saturating_sub(1);
    let menu_inner = inner_radius(px(8.), px(1.));
    let rows = options.into_iter().enumerate().map(|(i, o)| {
        let m = o.meta.mode;
        let name = format!("mode-selector-option-{m}");
        div()
            .id(id(name.clone()))
            .debug_selector(sel(name))
            .flex()
            .items_start()
            .gap(px(8.))
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.))
            .line_height(px(16.))
            .cursor_pointer()
            .when(i == last_idx, |d| d.rounded_b(menu_inner))
            .when(o.active, |d| d.bg(hsla(c.panel_2)))
            .hover(|d| d.bg(hsla(c.panel_2)))
            .child(div().mt(px(1.)).flex_none().children(icon(
                o.meta.icon,
                14.,
                c.tone(o.meta.tone),
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.foreground))
                            .child(o.meta.label),
                    )
                    .child(div().text_color(hsla(c.muted)).child(o.meta.description)),
            )
            .when(o.active, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .text_color(hsla(c.accent))
                        .child("\u{25cf}"),
                )
            })
            .pressable(Role::MenuItem, o.meta.label, c.accent)
            .aria_selected(o.active)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_mode(m, cx)))
            .a11y()
    });
    deferred(
        div()
            .id("mode-selector-menu")
            .debug_selector(|| "mode-selector-menu".into())
            .occlude()
            .absolute()
            .right_0()
            .top_full()
            .mt(px(4.))
            .w(px(288.))
            .rounded(px(8.))
            .border_1()
            .border_color(hsla(c.border))
            .bg(hsla(c.panel))
            .shadow_2xl()
            .overflow_hidden()
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(10.))
                    .text_color(hsla(c.muted))
                    .child(modes::MENU_HEADER.to_uppercase()),
            )
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.down_out(Popup::Mode, cx))),
    )
    .with_priority(1)
    .into_any_element()
}

impl StatusLineView {
    /// The model picker as the rail card draws it under its header, while
    /// it's open there (U09p). The card's header is the containing block:
    /// the panel is `fixed` at `top: rect.bottom + 4`, `width:
    /// max(rect.width, 280)`, its right edge on the header's
    /// (ModelPicker.tsx:206–214).
    pub fn card_picker(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.open != Some(Popup::Model) || self.picker_anchor != PickerAnchor::Card {
            return None;
        }
        let c = Colors::of(self.theme);
        Some(model_panel(self, &c, PickerAnchor::Card, cx))
    }
}

/// The card's picker: at least 280 px wide (`Math.max(rect.width, 280)`).
pub const CARD_PICKER_MIN_W: f32 = 280.;

/// The model picker's panel (`ModelPicker.tsx`), under the model chip or
/// the rail card's header.
fn model_panel(
    this: &StatusLineView,
    c: &Colors,
    anchor: PickerAnchor,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let header = |icon_name: &str, label: &str| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(8.))
            .children(icon(icon_name, 12., hsla(c.accent)))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.muted))
                    .child(label.to_uppercase()),
            )
    };
    let panel = div()
        .id("model-picker-panel")
        .debug_selector(|| "model-picker-panel".into())
        .occlude()
        .absolute()
        .top_full()
        .mt(px(4.));
    let mut panel = match anchor {
        PickerAnchor::Chip => panel.left_0().w(px(320.)),
        PickerAnchor::Card => panel.right_0().w_full().min_w(px(CARD_PICKER_MIN_W)),
    }
    // `max-h-[70vh]` (ModelPicker.tsx).
    .max_h(px(this.viewport_h * 0.7))
    .overflow_y_scroll()
    .rounded(px(6.))
    .border_1()
    .border_color(hsla(c.border))
    .bg(hsla(c.panel))
    .shadow_lg()
    .py(px(4.))
    .text_size(px(12.))
    .line_height(px(16.))
    .child(
        header("Cpu", "Model")
            .border_b_1()
            .border_color(a(c.border, 60.)),
    );
    let mut loaded: Option<picker::PickerModel> = None;
    match &this.models {
        ModelList::Loading => {
            panel = panel.child(
                div()
                    .debug_selector(|| "model-picker-loading".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(16.))
                    .children(
                        icon("Loader2", 12., hsla(c.muted))
                            .map(|i| spinning(i, "model-picker-loading-spin")),
                    )
                    .child("Loading models\u{2026}"),
            );
        }
        ModelList::Failed(e) => {
            panel = panel.child(
                div()
                    .debug_selector(|| "model-picker-error".into())
                    .px(px(12.))
                    .py(px(12.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.foreground))
                            .child("Couldn't load models"),
                    )
                    .child(div().mt(px(4.)).text_size(px(10.)).child(e.clone())),
            );
        }
        ModelList::Loaded(list) if list.is_empty() => {
            panel = panel.child(div().px(px(12.)).py(px(12.)).child("No models available."));
        }
        ModelList::Loaded(list) => {
            let pm = picker::picker(list, &this.picker_inputs());
            if pm.show_search {
                let mut field = div()
                    .debug_selector(|| "model-picker-search".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(hsla(c.border))
                    .bg(hsla(c.panel_2))
                    .px(px(8.))
                    .py(px(4.))
                    .children(icon("Search", 12., hsla(c.muted)));
                if let Some(input) = &this.model_search {
                    // A `text-[11px]` line on the panel's 1.5: the label is
                    // 26.5 px (ModelPicker.tsx:414-425, U21p13n).
                    field = field.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(TextBox::PX11.bare(Input::new(input))),
                    );
                } else {
                    field = field.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(if this.model_search_query.is_empty() {
                                hsla(c.muted)
                            } else {
                                hsla(c.foreground)
                            })
                            .child(if this.model_search_query.is_empty() {
                                "Search models".to_owned()
                            } else {
                                this.model_search_query.clone()
                            }),
                    );
                }
                panel = panel.child(
                    div()
                        .border_b_1()
                        .border_color(a(c.border, 60.))
                        .px(px(12.))
                        .py(px(8.))
                        .child(field),
                );
            }
            if pm.rows.is_empty() {
                panel = panel.child(
                    div()
                        .debug_selector(|| "model-picker-no-match".into())
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(11.))
                        .text_color(hsla(c.muted))
                        .child("No models match."),
                );
            }
            for row in pm.rows.clone() {
                let name = format!("model-picker-option-{}", row.value);
                let row_pick = row.pick.clone();
                panel = panel.child(
                    div()
                        .id(id(name.clone()))
                        .debug_selector(sel(name))
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .cursor_pointer()
                        .when(row.current, |d| d.bg(a(c.panel_2, 40.)))
                        .hover(|d| d.bg(a(c.panel_2, 60.)))
                        .child(div().mt(px(2.)).flex_none().children(icon(
                            "Check",
                            12.,
                            if row.current {
                                hsla(c.accent)
                            } else {
                                Hsla::transparent_black()
                            },
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(hsla(c.foreground))
                                                .child(row.label.clone()),
                                        )
                                        .when(row.effort_tag, |d| {
                                            d.child(tag(c, Chip::Panel, "effort"))
                                        })
                                        .when(row.fast_tag, |d| {
                                            d.child(tag(c, Chip::Amber, "fast"))
                                        }),
                                )
                                .when(!row.description.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .mt(px(2.))
                                            .truncate()
                                            .text_size(px(10.))
                                            .child(row.description.clone()),
                                    )
                                })
                                .when(row.credits, |d| {
                                    d.child(
                                        div()
                                            .mt(px(2.))
                                            .text_size(px(9.))
                                            .text_color(step_a("amber-200", 80.))
                                            .child("Draws from usage credits"),
                                    )
                                })
                                .child(
                                    div()
                                        .mt(px(2.))
                                        .truncate()
                                        .font_family(fonts::MONO)
                                        .text_size(px(9.))
                                        .text_color(a(c.muted, 80.))
                                        .child(row.value.clone()),
                                ),
                        )
                        .pressable(Role::MenuItem, row.label.clone(), c.accent)
                        .aria_selected(row.current)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // CC 2.1.354: a re-pick of the current
                            // setting saves nothing.
                            if let Some(p) = row_pick.clone() {
                                this.pick(p, cx)
                            }
                        }))
                        .a11y(),
                );
            }
            loaded = Some(pm);
        }
    }
    // "More models" (ModelPicker.tsx:515), whatever the list's state.
    if let Some(more) = this.more_section() {
        panel = panel.child(more_models(more, c, cx));
    }
    if let Some(pm) = &loaded {
        if let Some((name, chips)) = pm.effort.clone() {
            panel = panel.child(
                header("Gauge", "Effort")
                    .border_t_1()
                    .border_color(a(c.border, 60.))
                    .child(
                        div()
                            .ml_auto()
                            .truncate()
                            .font_family(fonts::MONO)
                            .text_size(px(9.))
                            .text_color(a(c.muted, 80.))
                            .child(name),
                    ),
            );
            let chips = chips.into_iter().map(|ch| effort_chip(ch, c, cx));
            panel = panel
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .px(px(12.))
                        .pt(px(4.))
                        .pb(px(12.))
                        .children(chips),
                )
                .child(
                    div()
                        .px(px(12.))
                        .pb(px(8.))
                        .text_size(px(10.))
                        .child(picker::EFFORT_NOTE),
                );
        }
        if let Some(u) = pm.ultracode.clone() {
            let p = u.pick.clone();
            panel = panel.child(toggle_row(
                c,
                "model-picker-ultracode",
                (
                    "Workflow",
                    if u.enabled {
                        hsla(c.accent)
                    } else {
                        hsla(c.muted)
                    },
                ),
                "Dynamic Workflows",
                &["Parallel subagents at any effort. Needs a Workflows-enabled plan."],
                None,
                u.enabled,
                hsla(c.accent),
                cx.listener(move |this, _, _, cx| this.pick(p.clone(), cx)),
            ));
        }
    }
    // The advisor (ModelPicker.tsx:738), whatever the list's state.
    if this.advisor_offered {
        panel = panel.child(advisor_block(this.advisor_section(), c, cx));
    }
    if let Some(f) = loaded.and_then(|pm| pm.fast) {
        let p = f.pick.clone();
        panel = panel.child(toggle_row(
            c,
            "model-picker-fast",
            (
                "Zap",
                if f.enabled {
                    step("amber-300")
                } else {
                    hsla(c.muted)
                },
            ),
            &f.label,
            &["Accelerated responses from the same model."],
            Some("Draws from usage credits."),
            f.enabled,
            step("amber-500"),
            cx.listener(move |this, _, _, cx| this.pick(p.clone(), cx)),
        ));
        if let Some(d) = f.deprecation {
            panel = panel.child(
                div().px(px(12.)).pb(px(8.)).child(
                    div()
                        .debug_selector(|| "model-picker-fast-deprecation".into())
                        .rounded(px(4.))
                        .border_1()
                        .border_color(step_a("amber-500", 30.))
                        .bg(step_a("amber-500", 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(10.))
                        .text_color(step("amber-200"))
                        .child(d),
                ),
            );
        }
    }
    // Tab shows the control it focuses in the panel (GF613).
    deferred(
        panel
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.down_out(Popup::Model, cx)))
            .a11y()
            .keyboard_scroll(c.accent),
    )
    .with_priority(1)
    .into_any_element()
}

/// "More models" (ModelPicker.tsx:515): the header toggles the section;
/// expanded, the probe's progress, its error, the rows the main list
/// lacks and the footnote.
fn more_models(m: more::MoreSection, c: &Colors, cx: &mut Context<StatusLineView>) -> AnyElement {
    let header = div()
        .id("model-picker-more")
        .debug_selector(sel(if m.expanded {
            "model-picker-more-expanded"
        } else {
            "model-picker-more-collapsed"
        }))
        .flex()
        .items_center()
        .gap(px(6.))
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .cursor_pointer()
        .hover(|d| d.bg(a(c.panel_2, 40.)))
        .children(icon(
            if m.expanded {
                "ChevronDown"
            } else {
                "ChevronRight"
            },
            12.,
            hsla(c.muted),
        ))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.foreground))
                .child("More models"),
        )
        .when(m.probing, |d| {
            d.child(
                div()
                    .debug_selector(|| "model-picker-more-spinner".into())
                    .ml_auto()
                    .children(
                        icon("Loader2", 12., hsla(c.muted))
                            .map(|i| spinning(i, "model-picker-more-spin")),
                    ),
            )
        })
        .pressable(Role::Button, "More models", c.accent)
        .disclosure(m.expanded)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_more(cx)))
        .a11y();
    let mut body = div().px(px(12.)).pb(px(12.));
    if m.expanded {
        if m.probing {
            body = body.child(
                div()
                    .debug_selector(|| "model-picker-more-probing".into())
                    .text_size(px(10.))
                    .text_color(hsla(c.muted))
                    .child(more::PROBING_TEXT),
            );
        }
        if let Some(e) = m.error {
            body = body.child(
                div()
                    .debug_selector(|| "model-picker-more-error".into())
                    .text_size(px(10.))
                    .text_color(step("amber-300"))
                    .child(e),
            );
        }
        if let Some(rows) = m.rows {
            let rows = rows.into_iter().map(|r| {
                let name = format!("model-picker-more-option-{}", r.value);
                let v = r.value.clone();
                let mark = if r.current {
                    icon("Check", 12., hsla(c.accent))
                } else if r.ok {
                    icon("Check", 12., step("emerald-400"))
                } else {
                    icon("X", 12., step("red-400"))
                };
                div()
                    .id(id(name.clone()))
                    .debug_selector(sel(name))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .w_full()
                    .rounded(px(4.))
                    .px(px(8.))
                    .py(px(6.))
                    .map(|d| {
                        if r.ok && !r.current {
                            d.cursor_pointer().hover(|d| d.bg(a(c.panel_2, 60.)))
                        } else if r.current {
                            d.bg(a(c.panel_2, 40.))
                        } else {
                            d.opacity(0.5)
                        }
                    })
                    .child(div().mt(px(2.)).flex_none().children(mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(c.foreground))
                                    .child(r.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(fonts::MONO)
                                    .text_size(px(9.))
                                    .text_color(a(c.muted, 80.))
                                    .child(r.value.clone()),
                            )
                            .when_some(r.error.clone(), |d, e| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(9.))
                                        .text_color(step_a("red-300", 80.))
                                        .child(e),
                                )
                            }),
                    )
                    .when_some(r.title.clone(), |d, t| d.tooltip(tip(t)))
                    .aria_selected(r.current)
                    // `disabled={!r.ok}` (ModelPicker.tsx:603).
                    .clickable_or_disabled(
                        !r.ok,
                        Role::MenuItem,
                        r.label.clone(),
                        c.accent,
                        cx.listener(move |this, _, _, cx| this.pick_probed(&v, cx)),
                    )
            });
            body = body.child(
                div()
                    .mt(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows),
            );
        }
        body = body.child(
            div()
                .mt(px(8.))
                .text_size(px(9.))
                .line_height(px(12.))
                .text_color(a(c.muted, 70.))
                .child(more::MORE_NOTE),
        );
    }
    div()
        .border_t_1()
        .border_color(a(c.border, 60.))
        .child(header)
        .when(m.expanded, |d| d.child(body))
        .into_any_element()
}

/// The advisor section (ModelPicker.tsx:778): the header, the copy, a
/// radio row per option (checked, refused or recommended), the custom
/// row, the pairing warning, the recommendation and "Learn more".
fn advisor_block(
    sec: advisor::AdvisorSection,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let rows = sec.rows.into_iter().map(|r| {
        let key = r.value.unwrap_or("none");
        let name = format!("model-picker-advisor-{key}");
        let value = r.value;
        div()
            .id(id(name.clone()))
            .debug_selector(sel(if r.current {
                format!("{name}-current")
            } else {
                name
            }))
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .rounded(px(4.))
            .border_1()
            .px(px(8.))
            .py(px(6.))
            .cursor_pointer()
            .map(|d| {
                if r.current {
                    d.border_color(a(c.accent, 40.)).bg(a(c.accent, 10.))
                } else {
                    d.border_color(hsla(c.border))
                        .bg(hsla(c.panel_2))
                        .hover(|d| d.bg(hsla(c.panel)))
                }
            })
            .children(icon(
                "Check",
                12.,
                if r.current {
                    hsla(c.accent)
                } else {
                    Hsla::transparent_black()
                },
            ))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(hsla(c.foreground))
                    .child(r.label),
            )
            .children(r.badge.map(|b| {
                match b {
                    AdvisorBadge::Rejected(t) => div()
                        .debug_selector(|| "model-picker-advisor-rejected".into())
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(step_a("amber-500", 40.))
                        .bg(step_a("amber-500", 10.))
                        .px(px(4.))
                        .text_size(px(9.))
                        .line_height(px(12.))
                        .text_color(step("amber-300"))
                        .child(t),
                    AdvisorBadge::Recommended => div()
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(a(c.accent, 40.))
                        .bg(a(c.accent, 10.))
                        .px(px(4.))
                        .text_size(px(9.))
                        .line_height(px(12.))
                        .text_color(hsla(c.accent))
                        .child("recommended"),
                }
            }))
            .when_some(r.title, |d, t| d.tooltip(tip(t)))
            .pressable(Role::MenuItem, r.label, c.accent)
            .aria_selected(r.current)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_advisor(value, cx)))
            .a11y()
    });
    let custom = sec.custom.map(|v| {
        div()
            .id("model-picker-advisor-custom")
            .debug_selector(|| "model-picker-advisor-custom".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(4.))
            .border_1()
            .border_color(step_a("amber-500", 30.))
            .bg(step_a("amber-500", 5.))
            .px(px(8.))
            .py(px(6.))
            .children(icon("Check", 12., step("amber-300")))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(step("amber-200"))
                    .child(v),
            )
            .child(
                div()
                    .flex_none()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(step_a("amber-500", 30.))
                    .bg(step_a("amber-500", 10.))
                    .px(px(4.))
                    .text_size(px(9.))
                    .line_height(px(12.))
                    .text_color(step("amber-200"))
                    .child("custom"),
            )
            .tooltip(tip(advisor::ADVISOR_CUSTOM_TITLE.into()))
    });
    let note = |text: &'static str| {
        div()
            .mt(px(6.))
            .text_size(px(10.))
            .line_height(px(13.))
            .text_color(hsla(c.muted))
            .child(text)
    };
    div()
        .debug_selector(|| "model-picker-advisor-section".into())
        .border_t_1()
        .border_color(a(c.border, 60.))
        .px(px(12.))
        .py(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(icon("Lightbulb", 12., hsla(c.accent)))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.muted))
                        .child(advisor::ADVISOR_HEADER.to_uppercase()),
                ),
        )
        .child(note(advisor::ADVISOR_PARAGRAPH))
        .child(
            note(advisor::ADVISOR_PER_SESSION_NOTE)
                .italic()
                .text_color(a(c.muted, 80.)),
        )
        .child(
            div()
                .mt(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(rows)
                .children(custom),
        )
        .when_some(sec.warning, |d, w| {
            d.child(
                div()
                    .debug_selector(|| "model-picker-advisor-pairing-warning".into())
                    .mt(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(step_a("amber-500", 30.))
                    .bg(step_a("amber-500", 10.))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(10.))
                    .line_height(px(13.))
                    .text_color(step("amber-200"))
                    .child(w),
            )
        })
        .child(note(advisor::ADVISOR_RECOMMENDED).mt(px(8.)))
        .child(
            div()
                .id("model-picker-advisor-learn-more")
                .debug_selector(|| "model-picker-advisor-learn-more".into())
                .mt(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.))
                .text_color(hsla(c.accent))
                .cursor_pointer()
                .hover(|d| d.underline())
                .pressable(Role::Link, advisor::ADVISOR_LEARN_MORE_LABEL, c.accent)
                .child(advisor::ADVISOR_LEARN_MORE_LABEL)
                .children(icon("ExternalLink", 10., hsla(c.accent)))
                .on_click(|_, _, cx| {
                    claudius_context_menu::open_app_url(
                        advisor::ADVISOR_LEARN_MORE_URL,
                        &["https"],
                        cx,
                    );
                })
                .a11y(),
        )
        .into_any_element()
}

fn tag(c: &Colors, look: Chip, text: &'static str) -> Div {
    let (border, bg, fg) = match look {
        Chip::Amber => (
            step_a("amber-500", 30.),
            step_a("amber-500", 10.),
            step("amber-200"),
        ),
        _ => (hsla(c.border), hsla(c.panel_2), hsla(c.muted)),
    };
    div()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(4.))
        .text_size(px(9.))
        .line_height(px(12.))
        .text_color(fg)
        .child(text)
}

/// An effort chip's tint (`EffortChip`'s `toneClass`): `adaptive` is the
/// neutral chip (`None`), and any tone the chain doesn't name falls to
/// its last branch, ultracode's fuchsia.
fn effort_tint(tone: &str) -> Option<&'static str> {
    Some(match tone {
        "adaptive" => return None,
        "low" => "sky",
        "medium" => "violet",
        "high" => "emerald",
        "xhigh" => "amber",
        "max" => "red",
        _ => "fuchsia",
    })
}

fn effort_chip(ch: picker::EffortChip, c: &Colors, cx: &mut Context<StatusLineView>) -> AnyElement {
    let name = format!("model-picker-effort-{}", ch.tone);
    let base = div()
        .id(id(name.clone()))
        .debug_selector(sel(name))
        .rounded(px(4.))
        .border_1()
        .px(px(8.))
        .py(px(4.))
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer();
    let styled = match effort_tint(&ch.tone) {
        Some(t) => {
            let hover = step_a(&format!("{t}-500"), 20.);
            base.border_color(step_a(&format!("{t}-500"), 30.))
                .bg(step_a(&format!("{t}-500"), 10.))
                .text_color(step(&format!("{t}-200")))
                .hover(move |d| d.bg(hover))
        }
        None => base
            .border_color(hsla(c.border))
            .bg(hsla(c.panel_2))
            .text_color(hsla(c.muted))
            .hover(|d| d.text_color(hsla(c.foreground))),
    };
    let pick = ch.pick.clone();
    styled
        .pressable(Role::Button, ch.label, c.accent)
        .child(ch.label)
        .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx)))
        .a11y()
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn toggle_row(
    c: &Colors,
    name: &str,
    (icon_name, icon_color): (&str, Hsla),
    label: &str,
    lines: &[&str],
    credits: Option<&str>,
    enabled: bool,
    on_color: Hsla,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let knob = div()
        .relative()
        .flex_none()
        .w(px(28.))
        .h(px(16.))
        .rounded_full()
        .bg(if enabled { on_color } else { hsla(c.border) })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if enabled { 14. } else { 2. }))
                .size(px(12.))
                .rounded_full()
                .bg(step("white")),
        );
    div()
        .border_t_1()
        .border_color(a(c.border, 60.))
        .px(px(12.))
        .py(px(8.))
        .child(
            div()
                .id(id(name))
                .debug_selector(sel(format!(
                    "{name}-{}",
                    if enabled { "on" } else { "off" }
                )))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(4.))
                .border_1()
                .border_color(if enabled {
                    Hsla { a: 0.4, ..on_color }
                } else {
                    hsla(c.border)
                })
                .bg(if enabled {
                    Hsla { a: 0.1, ..on_color }
                } else {
                    hsla(c.panel_2)
                })
                .px(px(8.))
                .py(px(6.))
                .cursor_pointer()
                .children(icon(icon_name, 14., icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(c.foreground))
                                .child(label.to_owned()),
                        )
                        .children(lines.iter().map(|l| {
                            div()
                                .text_size(px(9.))
                                .line_height(px(12.))
                                .text_color(hsla(c.muted))
                                .child((*l).to_owned())
                        }))
                        .when_some(credits, |d, t| {
                            d.child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(9.))
                                    .line_height(px(12.))
                                    .text_color(step_a("amber-200", 80.))
                                    .child(t.to_owned()),
                            )
                        }),
                )
                .child(knob)
                .pressable(Role::Switch, label.to_owned(), c.accent)
                .toggle(enabled)
                .on_click(on_click)
                .a11y(),
        )
        .into_any_element()
}
