//! [`CostScreen`]: the Cost page on screen over a [`CostData`]. The host
//! keeps one, tells it the workspace and its cwd whenever the route shows
//! the page ([`CostScreen::sync`]: `None` unmounts it, as leaving the route
//! does; coming back, or another workspace's page, opens the body at the
//! top), and draws it as the content area. The rules are [`CostPage`]'s;
//! this sends its [`Req`]s, runs the 30 s poll, and draws:
//!
//! - the header (page.tsx:73): Chat, the Spend / Limits toggle, the
//!   Workspace / Account `ScopeToggle`, "refreshing…", the error, View
//!   account usage and Refresh;
//! - Spend + Workspace: the four tiles, `CostChart` (gpui-component's
//!   `BarChart`, see [`chart`]), `SessionCostTable`, `ModelBreakdown`,
//!   `LoopsBreakdown` and the footer (the note, the org-pricing badge, the
//!   price line, Refresh prices and its message);
//! - Spend + Account: the account-wide card;
//! - Limits: `LimitsPanel` (the breach banner, the four inputs, Save, the
//!   audit log).
//!
//! Links ask the host ([`CostEvent`]): app routes (`/`, `/?session=`) and
//! the Anthropic dashboard (a new browser tab in the TS).
//!
//! Accessibility (U22i), through claudius-a11y: every control is a Link or
//! a Button named by its TS text and described by its `title`; the
//! `ScopeToggle` is a RadioGroup named "Scope" of two RadioButtons with
//! their checked state; "Cost" is the page's level-1 Heading, the `<h2>`s
//! and the `<h3>` Headings of their level; the two `<table>`s are Tables of
//! Rows, ColumnHeaders and Cells named by their text; the limits fields
//! are named by their `<label>`. Tab visits the controls in the DOM's
//! order.
//!
//! Table semantics (U22i4, `claudius_a11y::table`): each Table carries its
//! row count (the header row and the rows drawn, the page's for the paged
//! sessions) and its column count, each Row its index (0 the header row),
//! each ColumnHeader and Cell its column, a `colSpan` cell its span, and
//! the sortable headers their sort direction: the sorted column's
//! ascending or descending (its arrow, SessionCostTable.tsx:85-86), the
//! others none. The TS's `<th>`s have no `aria-sort`; the browser derives
//! the rest from the `<table>`.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::table::{SortDirection, TableExt as _};
use claudius_a11y::{
    A11yExt as _, A11yExtra, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Role,
    scroll,
};
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, density, fonts, hsla, icons, inner_radius};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::component::Icon;
use gpui_kit::component::chart::BarChart;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Corners, Div, ElementId, Entity,
    EventEmitter, FontWeight, Hsla, InteractiveElement as _, InteractiveText, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, StyledText, Subscription, Task, TextRun, Window, div,
    font, point, px,
};

use crate::data::CostData;
use crate::fixture::now_ms;
use crate::format::{self, DASH};
use crate::page::{CostPage, LIMIT_FIELDS, Reply, Req, Scope, SessionTable, SortKey, View};
use crate::types::{ByDay, ByModel, BySession, LoopRow};

/// The Anthropic usage dashboard (`ACCOUNT_USAGE_URL`).
pub const ACCOUNT_USAGE_URL: &str = "https://claude.ai/settings/usage";

/// `useCost`'s background poll.
pub const POLL: Duration = Duration::from_secs(30);

/// The chart's window (`<CostChart days={60} />`).
pub const CHART_DAYS: u32 = 60;

/// What the screen asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum CostEvent {
    /// A `<Link href>` into the app (`/`, `/?session=<id>`).
    Navigate(String),
    /// A `target="_blank"` link (the Anthropic dashboard).
    External(String),
}

/// What the route shows: the workspace and its `rootPath` (none while the
/// workspaces load).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: Option<String>,
}

struct Mounted {
    workspace: String,
    page: CostPage,
    generation: u64,
}

/// The Cost page's screen.
pub struct CostScreen {
    data: Arc<dyn CostData>,
    mounted: Option<Mounted>,
    generation: u64,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    theme: ThemeName,
    /// The limits panel's four fields, made on the first frame that shows
    /// them (they need the window).
    inputs: Option<[Entity<InputState>; LIMIT_FIELDS]>,
    /// The `(generation, panel, hydrated)` the fields were last filled
    /// from.
    shown: Option<(u64, u64, u64)>,
    poll: Option<Task<()>>,
    clock: fn() -> f64,
    scroll: ScrollHandle,
    /// The sessions table's and the loops table's sideways scroll.
    tables: [ScrollHandle; 2],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CostEvent> for CostScreen {}

/// LimitsPanel's fields: label, hint, placeholder, wide, test id.
const FIELDS: [(&str, &str, &str, bool, &str); LIMIT_FIELDS] = [
    (
        "Project daily cap (USD)",
        "Soft warning at the project header; does not auto-pause sessions today.",
        "0 (disabled)",
        false,
        "limits-project-daily-usd",
    ),
    (
        "Per-session cap (USD)",
        "When a session's accumulated cost exceeds this, Send is disabled until you click Continue (override) on the chat banner.",
        "0 (disabled)",
        false,
        "limits-session-usd",
    ),
    (
        "Max web searches per session",
        "A safety net against loops. Once a session has made this many WebSearch calls, further ones are denied with a message the model can read; a call that was denied doesn't count. Start a new session or use /clear to reset the count.",
        "0 (disabled)",
        true,
        "limits-max-web-searches",
    ),
    (
        "Max subagent spawns per session",
        "Caps how many subagents a session can start before further ones are denied; one that was denied doesn't count. /clear resets the count.",
        "0 (disabled)",
        true,
        "limits-max-subagents",
    ),
];

fn request(data: &Arc<dyn CostData>, req: Req) -> BoxFuture<'static, Reply> {
    match req {
        Req::Cost { ticket, cwd } => data.cost(&cwd).map(move |r| Reply::Cost(ticket, r)).boxed(),
        Req::Loops { ticket, cwd } => data
            .loops(&cwd)
            .map(move |r| Reply::Loops(ticket, r))
            .boxed(),
        Req::PriceStatus => data.price_status().map(Reply::PriceStatus).boxed(),
        Req::RefreshPrices => data.refresh_prices().map(Reply::RefreshPrices).boxed(),
        Req::Limits { ticket, cwd } => data
            .limits(&cwd)
            .map(move |r| Reply::Limits(ticket, r))
            .boxed(),
        Req::SaveLimits {
            ticket,
            cwd,
            limits,
        } => data
            .save_limits(&cwd, limits)
            .map(move |r| Reply::SaveLimits(ticket, r))
            .boxed(),
    }
}

impl CostScreen {
    /// The screen over `data`, showing nothing until [`Self::sync`].
    pub fn new(data: Arc<dyn CostData>, _cx: &mut Context<Self>) -> Self {
        CostScreen {
            data,
            mounted: None,
            generation: 0,
            sm: true,
            theme: ThemeName::Dark,
            inputs: None,
            shown: None,
            poll: None,
            clock: now_ms,
            scroll: ScrollHandle::new(),
            tables: Default::default(),
            _subscriptions: Vec::new(),
        }
    }

    /// `Date.now()` for the relative times and the chart's window (tests,
    /// the screenshots).
    pub fn set_clock(&mut self, clock: fn() -> f64) {
        self.clock = clock;
    }

    /// Scrolls the page's body to `y` px from its top (the screenshots).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// The limits fields' text, as shown (tests).
    pub fn field_values(&self, cx: &App) -> Vec<String> {
        self.inputs
            .as_ref()
            .map(|i| i.iter().map(|e| e.read(cx).value().to_string()).collect())
            .unwrap_or_default()
    }

    /// The page state, when mounted.
    pub fn page(&self) -> Option<&CostPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The route showed (`Some`) or left (`None`) the Cost page: another
    /// workspace mounts a new page (the body at the top), the same one
    /// follows its cwd.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match (route, self.mounted.as_mut()) {
            (None, None) => {}
            (None, Some(_)) => {
                self.mounted = None;
                self.poll = None;
                cx.notify();
            }
            (Some(r), Some(m)) if m.workspace == r.workspace => {
                let out = m.page.set_cwd(r.cwd);
                if !out.is_empty() {
                    self.run(out, cx);
                    cx.notify();
                }
            }
            (Some(r), _) => {
                // A new page's body opens at the top (U21p6c): coming back,
                // as the browser mounts a fresh page (its `overflow-y-auto`
                // body, page.tsx:128, is new DOM), or another workspace's,
                // which the TS's switch loads as a new document (`select`,
                // useWorkspaces.ts:157-181; a link remounts the
                // `[workspaceId]` segment too). The handle outlives the page
                // it scrolled.
                self.scroll.set_offset(point(px(0.), px(0.)));
                self.generation += 1;
                let (page, out) = CostPage::new(r.cwd);
                self.mounted = Some(Mounted {
                    workspace: r.workspace,
                    page,
                    generation: self.generation,
                });
                self.run(out, cx);
                let generation = self.generation;
                self.poll = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(POLL).await;
                        let alive = this.update(cx, |this, cx| {
                            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                                this.act(CostPage::refresh, cx);
                            }
                        });
                        if alive.is_err() {
                            break;
                        }
                    }
                }));
                cx.notify();
            }
        }
    }

    /// Runs `f` on the mounted page, then its requests.
    pub fn act(&mut self, f: impl FnOnce(&mut CostPage) -> Vec<Req>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let out = f(&mut m.page);
        self.run(out, cx);
        cx.notify();
    }

    fn run(&mut self, out: Vec<Req>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        for req in out {
            let fut = request(&self.data, req);
            cx.spawn(async move |this, cx| {
                let reply = fut.await;
                this.update(cx, |this, cx| {
                    if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                        this.act(|p| p.reply(reply), cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// The limits fields: made once, then filled from the panel's inputs
    /// whenever a panel mounts (empty) or its state brings new values
    /// (LimitsPanel's hydration); typing goes the other way.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let Some(l) = m.page.limits.as_ref() else {
            return;
        };
        let want = (m.generation, l.mount_id(), l.hydrated);
        let values = l.inputs.clone();
        if self.inputs.is_none() {
            let inputs: [Entity<InputState>; LIMIT_FIELDS] = std::array::from_fn(|i| {
                cx.new(|cx| InputState::new(window, cx).placeholder(FIELDS[i].2))
            });
            self._subscriptions = inputs
                .iter()
                .enumerate()
                .map(|(i, input)| {
                    cx.subscribe(input, move |this: &mut Self, input, ev: &InputEvent, cx| {
                        if let InputEvent::Change = ev {
                            let text = input.read(cx).value().to_string();
                            if let Some(m) = this.mounted.as_mut() {
                                m.page.set_input(i, &text);
                            }
                            cx.notify();
                        }
                    })
                })
                .collect();
            self.inputs = Some(inputs);
        }
        if self.shown == Some(want) {
            return;
        }
        self.shown = Some(want);
        if let Some(inputs) = &self.inputs {
            for (input, v) in inputs.iter().zip(values) {
                if input.read(cx).value().as_ref() != v {
                    input.update(cx, |s, cx| s.set_value(v, window, cx));
                }
            }
        }
    }

    fn emit(&mut self, ev: CostEvent, cx: &mut Context<Self>) {
        cx.emit(ev);
    }
}

// ---- drawing --------------------------------------------------------------

/// The page's palette colors and the Tailwind steps it uses.
#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`); GPUI stills it under reduced motion, as `globals.css` does.
fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    match icons::icon(name) {
        Some(i) => {
            claudius_gpui_theme::motion::spin(Icon::new(i).size(px(size)).text_color(color), id)
                .into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    }
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn text_px<E: Styled>(size: f32, line: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(line))
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// An element with a test selector.
fn tagged(id: &'static str) -> Div {
    div().debug_selector(move || id.into())
}

/// `rounded-md border bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]`.
fn outline_button(id: &str, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel);
    hit(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(2.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

/// One side of a segmented toggle (`rounded px-2 py-0.5 font-medium`).
fn segment(id: &str, label: &str, active: bool, c: &Colors) -> Stateful<Div> {
    let fg = h(c.foreground);
    hit(id)
        .rounded(px(4.))
        .px(px(8.))
        .py(px(2.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(label.to_owned())
        .when(active, |d| d.bg(h(c.panel)).text_color(fg).shadow_xs())
        .when(!active, |d| {
            d.text_color(h(c.muted)).hover(move |s| s.text_color(fg))
        })
}

/// The segmented toggles' line (page.tsx:82 and the ScopeToggle, :108,
/// ScopeToggle.tsx:36; U14a1). Their `text-[10px]` sets no line, so they
/// keep the header's `text-xs` one, a unitless `calc(1 / 0.75)`: 13.33 px
/// at 10 px, not the header's 16 (Chromium: the buttons 17.33 px, the
/// toggles 23.33, 5.83 down). GPUI snaps a text's line to the device pixel
/// before layout, so 13.33 would be a 13.5 px line at 2x, and the toggles
/// would draw 0.5 px taller and higher than Chromium paints them. A 13 px
/// line draws Chromium's edges at 2x and 1x: the buttons at 9..26 in the
/// header, the toggles at 6..29 (as Memory's ScopeToggle, U13f7).
const TOGGLE_LINE: f32 = 13.;

/// The segmented toggle's frame (page.tsx:82, ScopeToggle.tsx:36: `ml-2
/// inline-flex items-center rounded-md border p-0.5 text-[10px]`).
fn segments(c: &Colors) -> Div {
    div()
        .ml(px(8.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .p(px(2.))
        .text_size(px(10.))
        .line_height(px(TOGGLE_LINE))
}

/// `rounded-md border bg-[var(--panel)]/40 px-4 py-N text-center text-sm`.
fn notice(text: &str, py: f32, color: Hsla, c: &Colors) -> Div {
    div()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
        .px(px(16.))
        .py(px(py))
        .flex()
        .justify_center()
        .text_color(color)
        .map(text_px(14., 20.))
        .child(text.to_owned())
}

/// A section heading (`mb-2 text-[11px] font-medium uppercase tracking-wide`),
/// an `<h2>`.
fn heading(id: &'static str, text: &str, c: &Colors) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(text.to_owned())
        .mb(px(8.))
        .map(text_px(11., 16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(c.muted))
        .child(tracked(text.to_uppercase(), TRACKING_WIDE))
        .a11y()
}

/// `d` as a table part (a Row, a ColumnHeader or a Cell) the probe sees,
/// named by its text where it has one.
fn part(d: Div, role: Role, id: String, name: Option<String>) -> A11yExtra<Stateful<Div>> {
    d.id(ElementId::Name(id.into()))
        .role(role)
        .when_some(name, |d, n| d.aria_label(n))
        .a11y()
}

/// Text in runs: `(text, mono, color)`.
fn runs(parts: &[(&str, bool, Hsla)]) -> StyledText {
    let text: String = parts.iter().map(|p| p.0).collect();
    let runs = parts
        .iter()
        .filter(|p| !p.0.is_empty())
        .map(|&(t, mono, color)| TextRun {
            len: t.len(),
            font: font(if mono { fonts::MONO } else { fonts::SANS }),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        })
        .collect();
    StyledText::new(text).with_runs(runs)
}

/// A chart band: the day, labelled when recharts puts a tick on it.
#[derive(Clone, Debug)]
struct Band {
    index: usize,
    label: SharedString,
}

impl PartialEq for Band {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl Eq for Band {}

impl Hash for Band {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl From<Band> for SharedString {
    fn from(b: Band) -> SharedString {
        b.label
    }
}

/// CostChart (components/cost/CostChart.tsx): a bar per day of the last
/// [`CHART_DAYS`], zero bars for the days without spend, the `MM-DD` ticks
/// every `interval + 1`th day from the first, the value axis in
/// `fmtUsdShort`, a dashed grid, and the hover's date and cost. The bars
/// are gpui-component's `BarChart` (the TS draws with recharts).
pub fn chart(data: &[ByDay], today_ms: f64, accent: Hsla) -> impl IntoElement {
    let series = format::chart_series(data, today_ms, CHART_DAYS, &chrono::Local);
    let interval = format::chart_interval(series.len());
    let rows: Vec<(Band, ByDay)> = series
        .into_iter()
        .enumerate()
        .map(|(index, d)| {
            let label = if format::chart_labels(index, interval) {
                format::chart_tick(&d.date).into()
            } else {
                SharedString::default()
            };
            (Band { index, label }, d)
        })
        .collect();
    BarChart::new(rows)
        .id("cost-chart")
        .band(|(b, _): &(Band, ByDay)| b.clone())
        .value(|(_, d): &(Band, ByDay)| d.usd)
        .value_axis(true)
        .value_tick_count(5)
        .value_tick_format(format::fmt_usd_short)
        .grid(true)
        .grid_dashed(true)
        .padding_inner(0.2)
        .padding_outer(0.1)
        .corner_radii(Corners {
            top_left: px(2.),
            top_right: px(2.),
            bottom_right: px(0.),
            bottom_left: px(0.),
        })
        .fill(move |_, _, _, _| accent)
        .name("Cost")
        .tooltip_title(|(_, d): &(Band, ByDay)| d.date.clone().into())
        .tooltip_value(|_, v| format::fmt_usd_short(v).into())
        .appear(false)
}

impl CostScreen {
    fn header(&self, p: &CostPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        div()
            .debug_selector(|| "cost-header".into())
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(16.))
            .map(text_px(12., 16.))
            .child(
                hit("cost-back")
                    // page.tsx:76: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit(CostEvent::Navigate("/".into()), cx);
                    }))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("BarChart3", 14., muted))
            .child(
                // page.tsx:81 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("cost-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Cost")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Cost")
                    .a11y(),
            )
            .child(
                segments(c)
                    .debug_selector(|| "cost-view".into())
                    .child(
                        // page.tsx:83-106: two plain `<button>`s (no pressed
                        // state in the TS).
                        segment("cost-view-spend", "Spend", p.view == View::Spend, c)
                            .pressable(Role::Button, "Spend", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(|p| p.set_view(View::Spend), cx)
                            }))
                            .a11y(),
                    )
                    .child(
                        segment("cost-view-limits", "Limits", p.view == View::Limits, c)
                            .pressable(Role::Button, "Limits", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(|p| p.set_view(View::Limits), cx)
                            }))
                            .a11y(),
                    ),
            )
            .when(p.view == View::Spend, |d| {
                d.child(
                    // ScopeToggle.tsx:31-73: `role="radiogroup"` labelled
                    // "Scope", two `role="radio"` with `aria-checked`.
                    segments(c)
                        .id("cost-scope")
                        .debug_selector(|| "cost-scope".into())
                        .role(Role::RadioGroup)
                        .aria_label("Scope")
                        .child(
                            segment(
                                "cost-scope-workspace",
                                "Workspace",
                                p.scope == Scope::Workspace,
                                c,
                            )
                            .pressable(Role::RadioButton, "Workspace", c.accent)
                            .toggle(p.scope == Scope::Workspace)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(|p| p.set_scope(Scope::Workspace), cx)
                            }))
                            .a11y(),
                        )
                        .child(
                            segment(
                                "cost-scope-account",
                                "Account",
                                p.scope == Scope::Account,
                                c,
                            )
                            .pressable(Role::RadioButton, "Account", c.accent)
                            .toggle(p.scope == Scope::Account)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(|p| p.set_scope(Scope::Account), cx)
                            }))
                            .a11y(),
                        )
                        .a11y(),
                )
            })
            .when(p.loading, |d| {
                d.child(
                    tagged("cost-refreshing")
                        .text_color(muted)
                        .child("refreshing\u{2026}"),
                )
            })
            .when_some(p.error.clone().filter(|e| !e.is_empty()), |d, e| {
                d.child(
                    hit("cost-error")
                        // In the smallest window the link gives way first.
                        .min_w(px(48.))
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(
                outline_button("cost-account-usage", c)
                    // page.tsx:110-118: an `<a>` named by its text, described
                    // by its `title`.
                    .pressable(Role::Link, "View account usage", c.accent)
                    .aria_description("Open Anthropic account usage in a new tab")
                    .ml_auto()
                    .min_w_0()
                    .tooltip(tooltip("Open Anthropic account usage in a new tab".into()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit(CostEvent::External(ACCOUNT_USAGE_URL.into()), cx);
                    }))
                    .child(div().min_w_0().truncate().child("View account usage"))
                    .child(icon("ExternalLink", 12., fg))
                    .a11y(),
            )
            .child(
                outline_button("cost-refresh", c)
                    // page.tsx:119-124: a `<button>` named by its text.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.act(CostPage::refresh, cx)))
                    .a11y(),
            )
    }

    fn account(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        div().flex().justify_center().child(
            tagged("cost-account-card")
                .w_full()
                .max_w(px(672.))
                .px(px(24.))
                .py(px(48.))
                .flex()
                .flex_col()
                .items_center()
                .child(
                    // page.tsx:132: an `<h2>`.
                    div()
                        .id("cost-account-heading")
                        .role(Role::Heading)
                        .aria_level(2)
                        .aria_label("Account-wide usage")
                        .mb(px(8.))
                        .map(text_px(18., 28.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Account-wide usage")
                        .a11y(),
                )
                .child(
                    div()
                        .mb(px(24.))
                        .map(text_px(14., 20.))
                        .text_color(h(c.muted))
                        .text_center()
                        .child(
                            "Account-wide totals (across all projects, machines, and sessions) live on the Anthropic usage dashboard. Open it in a new tab.",
                        ),
                )
                .child(
                    hit("cost-account-open")
                        // page.tsx:137-144: an `<a>` named by its text.
                        .pressable(Role::Link, "Open Anthropic usage dashboard", c.foreground)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .bg(h(c.accent))
                        .px(px(12.))
                        .py(px(8.))
                        .map(text_px(14., 20.))
                        .text_color(h(step("white")))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .child("Open Anthropic usage dashboard")
                        .child(icon("ExternalLink", 12., h(step("white"))))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.emit(CostEvent::External(ACCOUNT_USAGE_URL.into()), cx);
                        }))
                        .a11y(),
                ),
        )
    }

    fn spend(&self, p: &CostPage, today_ms: f64, c: &Colors, cx: &mut Context<Self>) -> Div {
        let data = p.data.as_ref();
        let usd = |f: fn(&crate::types::CostReport) -> f64| {
            data.map_or_else(|| DASH.to_owned(), |d| format::fmt_usd_tile(f(d)))
        };
        let tiles = div()
            .grid()
            .grid_cols(if self.sm { 4 } else { 2 })
            .gap(px(12.))
            .child(tile("Total", usd(|d| d.total_usd), false, c))
            .child(tile("Today", usd(|d| d.today_usd), true, c))
            .child(tile("Last 7d", usd(|d| d.week_usd), false, c))
            .child(tile("Last 30d", usd(|d| d.month_usd), false, c));
        let chart_box = match data {
            Some(d) if d.by_day.is_empty() => notice(
                "No spend recorded yet \u{2014} your first turn will appear here.",
                32.,
                h(c.muted),
                c,
            )
            .debug_selector(|| "cost-chart-empty".into()),
            Some(d) => tagged("cost-chart-box")
                .h(px(280.))
                .w_full()
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .p(px(12.))
                .child(chart(&d.by_day, today_ms, h(c.accent))),
            None => tagged("cost-chart-pending")
                .h(px(280.))
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.)),
        };
        let sessions = data.map(|d| d.by_session.as_slice()).unwrap_or_default();
        let accounts = data.map_or(0.0, |d| d.accounts_configured);
        let table = p
            .spend
            .as_ref()
            .map(|b| b.table.clone())
            .unwrap_or_default();
        let loops = p
            .spend
            .as_ref()
            .map(|b| b.loops.clone())
            .unwrap_or_default();
        let now = (self.clock)();
        div().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(1152.))
                .px(px(24.))
                .py(px(24.))
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(tiles)
                .child(
                    div()
                        .child(heading(
                            "cost-heading-daily",
                            "Daily spend (last 60 days)",
                            c,
                        ))
                        .child(chart_box),
                )
                .child(
                    div()
                        .child(heading("cost-heading-sessions", "Per session", c))
                        .child(session_table(
                            sessions,
                            accounts,
                            &table,
                            now,
                            &self.tables[0],
                            c,
                            cx,
                        )),
                )
                .child(
                    div()
                        .child(heading("cost-heading-models", "Per model", c))
                        .child(model_breakdown(
                            data.map(|d| d.by_model.as_slice()).unwrap_or_default(),
                            self.sm,
                            c,
                        )),
                )
                .child(
                    div()
                        .child(heading("cost-heading-loops", "Loops", c))
                        .child(loops_table(
                            &loops.rows,
                            loops.error.as_deref(),
                            now,
                            &self.tables[1],
                            c,
                            cx,
                        )),
                )
                .child(self.footer(p, c, cx)),
        )
    }

    fn footer(&self, p: &CostPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let accent = h(c.accent);
        let note = p
            .data
            .as_ref()
            .and_then(|d| d.note.clone())
            .unwrap_or_else(|| DASH.to_owned());
        let lead = format!(
            "{note} Numbers above are this project, on this machine. For account-wide totals, see "
        );
        let link = "your Anthropic usage dashboard \u{2197}";
        let start = lead.len();
        let end = start + link.len();
        // page.tsx:207-215: the paragraph's inline `<a>`. The text is one
        // `InteractiveText` (the pointer clicks the link's range), so the
        // paragraph's box is the Link the keyboard reaches: Enter / Space
        // (and VoiceOver's press) open it, a pointer click outside the
        // link's words still does nothing.
        let paragraph = hit("cost-footer-link")
            .pressable(Role::Link, link, c.accent)
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                if matches!(ev, ClickEvent::Keyboard(_)) {
                    this.emit(CostEvent::External(ACCOUNT_USAGE_URL.into()), cx);
                }
            }))
            .child(
                InteractiveText::new(
                    "cost-footer-note",
                    runs(&[
                        (&lead, false, muted),
                        (link, false, accent),
                        (".", false, muted),
                    ]),
                )
                .on_click(std::iter::once(start..end).collect(), {
                    let this = cx.entity().downgrade();
                    move |_, _, cx| {
                        this.update(cx, |this, cx| {
                            this.emit(CostEvent::External(ACCOUNT_USAGE_URL.into()), cx);
                        })
                        .ok();
                    }
                }),
            )
            .a11y();
        let busy = p.price_busy;
        let fg = h(c.foreground);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .border_t_1()
            .border_color(h(c.border))
            .pt(px(12.))
            .map(text_px(11., 16.))
            .text_color(muted)
            .child(tagged("cost-footer-note").child(paragraph))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .when(p.data.as_ref().is_some_and(|d| d.pricing_override_active), |d| {
                        d.child(
                            hit("cost-pricing-override-badge")
                                .rounded(px(4.))
                                .border_1()
                                .border_color(a(c.accent, 40.))
                                .bg(a(c.accent, 10.))
                                .px(px(6.))
                                .py(px(2.))
                                .text_color(accent)
                                .tooltip(tooltip("A modelPricing override in settings.json is replacing list price for matching models and/or applying a discount multiplier.".into()))
                                .child("Using org pricing"),
                        )
                    })
                    .child(
                        tagged("cost-price-line")
                            .child(format::price_line(p.price_status.as_ref(), &chrono::Local)),
                    )
                    .child(
                        outline_button("cost-refresh-prices", c)
                            .aria_description("Fetch the latest model list prices from LiteLLM")
                            .text_color(fg)
                            .tooltip(tooltip("Fetch the latest model list prices from LiteLLM".into()))
                            .when(busy, |d| d.opacity(0.5).cursor_default())
                            .child(if busy {
                                let id = "cost-refresh-prices-spin";
                                tagged(id)
                                    .child(spinning_icon("RefreshCw", 12., fg, id))
                                    .into_any_element()
                            } else {
                                icon("RefreshCw", 12., fg)
                            })
                            .child(if busy { "Fetching\u{2026}" } else { "Refresh prices" })
                            // page.tsx:238-247: named by its text, described
                            // by its `title`; `disabled` (no tab stop) while
                            // the fetch runs.
                            .clickable_or_disabled(
                                busy,
                                Role::Button,
                                if busy { "Fetching\u{2026}" } else { "Refresh prices" },
                                c.accent,
                                cx.listener(|this, _, _, cx| {
                                    this.act(CostPage::refresh_prices, cx);
                                }),
                            ),
                    )
                    .when_some(p.price_msg.clone(), |d, m| {
                        d.child(tagged("cost-price-msg").child(m))
                    }),
            )
    }

    fn limits(&self, p: &CostPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let outer = div().flex().justify_center();
        if p.cwd.is_none() {
            return outer.child(
                tagged("limits-no-workspace")
                    .px(px(24.))
                    .py(px(48.))
                    .map(text_px(14., 20.))
                    .text_color(h(c.muted))
                    .child("No active workspace."),
            );
        }
        let Some(l) = p.limits.as_ref() else {
            return outer;
        };
        let muted = h(c.muted);
        let cap = l.project_cap();
        let today = p.today_usd();
        let mut fields = div()
            .mb(px(20.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .p(px(16.))
            .flex()
            .flex_col();
        for (i, (label, hint, _, wide, id)) in FIELDS.iter().enumerate() {
            if i > 0 {
                fields = fields.child(
                    div()
                        .my(px(12.))
                        .border_t_1()
                        .border_color(a(c.border, 50.)),
                );
            }
            let input = self.inputs.as_ref().map(|inputs| {
                // (Tab's focus scrolls the field's frame into view, U22k2c.)
                scroll::field(
                    div()
                        .w(px(if *wide { 256. } else { 128. }))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .px(px(8.))
                        .py(px(4.))
                        .debug_selector(move || (*id).into())
                        .child(
                            // `px-2 py-1 font-mono text-sm` (LimitsPanel.tsx:105):
                            // 30 px around a bare line (U21p13n).
                            // LimitsPanel.tsx:214-218: the `<label>` wraps
                            // the field; its first line names it.
                            TextBox::SM
                                .mono()
                                .bare(Input::new(&inputs[i]).aria_label(*label)),
                        ),
                )
            });
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(px(4.))
                            .map(text_px(11., 16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(*label),
                    )
                    .child(
                        div()
                            .mb(px(8.))
                            .map(text_px(10., 14.))
                            .text_color(muted)
                            .child(*hint),
                    )
                    .children(input),
            );
        }
        let blocked = l.saving || l.loading;
        fields = fields.child(
            div()
                .mt(px(16.))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .when(l.saved_tick > 0, |d| {
                    d.child(
                        tagged("limits-saved")
                            .map(text_px(11., 16.))
                            .text_color(h(step("emerald-400")))
                            .child("Saved."),
                    )
                })
                .child(
                    hit("limits-save")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .bg(h(c.accent))
                        .px(px(12.))
                        .py(px(6.))
                        .map(text_px(12., 16.))
                        .text_color(h(step("white")))
                        .when(blocked, |d| d.opacity(0.4))
                        .when(!blocked, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)))
                        .child(icon("Save", 12., h(step("white"))))
                        .child(if l.saving { "Saving\u{2026}" } else { "Save" })
                        // LimitsPanel.tsx:157-163: named by its text;
                        // `disabled` (no tab stop) while saving or loading.
                        .clickable_or_disabled(
                            blocked,
                            Role::Button,
                            if l.saving { "Saving\u{2026}" } else { "Save" },
                            c.foreground,
                            cx.listener(|this, _, _, cx| this.act(CostPage::save_limits, cx)),
                        ),
                ),
        );
        let audit = l.audit_rows();
        let audit_list = if audit.is_empty() {
            tagged("limits-audit-empty")
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .px(px(12.))
                .py(px(16.))
                .flex()
                .justify_center()
                .map(text_px(11., 16.))
                .text_color(muted)
                .child("No breaches or overrides yet.")
        } else {
            let mut list = tagged("limits-audit")
                .flex()
                .flex_col()
                .gap(px(4.))
                .map(text_px(11., 16.));
            for ev in audit {
                let breach = ev.kind == "breach";
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(a(c.panel, 30.))
                        .px(px(8.))
                        .py(px(4.))
                        .child(div().font_family(fonts::MONO).text_color(muted).child(
                            format::locale_string(&chrono::Local, format::parse_iso(&ev.ts)),
                        ))
                        .child(
                            div()
                                .rounded(px(4.))
                                .px(px(6.))
                                .py(px(1.))
                                .bg(a(
                                    step(if breach { "amber-500" } else { "emerald-500" }),
                                    15.,
                                ))
                                .text_color(h(step(if breach {
                                    "amber-200"
                                } else {
                                    "emerald-200"
                                })))
                                .child(ev.kind.clone()),
                        )
                        .child(
                            div()
                                .text_color(muted)
                                .child(format::audit_scope(&ev.scope, ev.target.as_deref())),
                        )
                        .child(
                            div()
                                .ml_auto()
                                .font_family(fonts::MONO)
                                .child(format::audit_amounts(ev.spent_usd, ev.cap_usd)),
                        ),
                );
            }
            list
        };
        outer.child(
            tagged("limits-panel")
                .w_full()
                .max_w(px(672.))
                .px(px(24.))
                .py(px(24.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .mb(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("Shield", 16., h(c.accent)))
                        .child(
                            // LimitsPanel.tsx:66: an `<h2>`.
                            div()
                                .id("limits-heading")
                                .role(Role::Heading)
                                .aria_level(2)
                                .aria_label("Spending limits")
                                .map(text_px(16., 24.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Spending limits")
                                .a11y(),
                        )
                        .when_some(l.error.clone().filter(|e| !e.is_empty()), |d, e| {
                            d.child(
                                // LimitsPanel.tsx:70-74 (`7f30ba2a`): `role="alert"`.
                                div()
                                    .id("limits-error")
                                    .debug_selector(|| "limits-error".into())
                                    .a11y_message(Message::Alert, Live::Assertive, e.clone())
                                    .ml_auto()
                                    .map(text_px(12., 16.))
                                    .text_color(h(step("red-400")))
                                    .child(e),
                            )
                        }),
                )
                .child(
                    div().mb(px(16.)).map(text_px(12., 20.)).child(runs(&[
                        ("The USD caps below are enforced client-side using the per-turn ", false, muted),
                        ("total_cost_usd", true, muted),
                        (" the SDK already reports \u{2014} they do not affect Anthropic-side billing or rate limits, for that see your account dashboard. The web-search and subagent caps hold in every permission mode, Bypass permissions included, and for tools you always allow: a call past the cap is denied. A change applies to a chat the next time it starts.", false, muted),
                    ])),
                )
                .when(l.project_breached(today), |d| {
                    d.child(
                        tagged("limits-breach")
                            .mb(px(16.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(a(step("red-500"), 30.))
                            .bg(a(step("red-500"), 10.))
                            .px(px(12.))
                            .py(px(8.))
                            .map(text_px(12., 16.))
                            .text_color(h(step("red-300")))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon("AlertTriangle", 14., h(step("red-300"))))
                            .child(format::cap_reached(today, cap)),
                    )
                })
                .child(fields)
                .child(
                    div()
                        .child(
                            // LimitsPanel.tsx:168-170: an `<h3>`.
                            div()
                                .id("limits-audit-heading")
                                .role(Role::Heading)
                                .aria_level(3)
                                .aria_label("Audit log")
                                .mb(px(8.))
                                .map(text_px(11., 16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted)
                                .child(tracked("AUDIT LOG", TRACKING_WIDE))
                                .a11y(),
                        )
                        .child(audit_list),
                ),
        )
    }
}

fn tile(label: &str, value: String, accent: bool, c: &Colors) -> Div {
    let id: &'static str = match label {
        "Total" => "cost-tile-total",
        "Today" => "cost-tile-today",
        "Last 7d" => "cost-tile-week",
        _ => "cost-tile-month",
    };
    tagged(id)
        .rounded(px(8.))
        .border_1()
        .p(px(16.))
        .when(accent, |d| {
            d.border_color(a(c.accent, 40.)).bg(a(c.accent, 5.))
        })
        .when(!accent, |d| d.border_color(h(c.border)).bg(a(c.panel, 40.)))
        .child(
            div()
                .map(text_px(10., 14.))
                .text_color(h(c.muted))
                .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
        )
        .child(
            div()
                .mt(px(4.))
                .font_family(fonts::MONO)
                .map(text_px(24., 32.))
                .child(value),
        )
}

/// A session's cell: the title over the short id, or the short id (both a
/// link to the chat). The Link is named by its text and described by its
/// `title` (SessionCostTable.tsx:99-114, LoopsBreakdown.tsx:107-122).
fn session_cell(
    id_prefix: &str,
    session_id: &str,
    title: Option<&str>,
    tip: String,
    c: &Colors,
    cx: &mut Context<CostScreen>,
) -> A11yExtra<Stateful<Div>> {
    let short = format::first_units(session_id, 8);
    let name = match title {
        Some(t) => format!("{t} {short}"),
        None => short.clone(),
    };
    let url = format!("/?session={session_id}");
    let accent = h(c.accent);
    hit(format!("{id_prefix}-{session_id}"))
        .flex()
        .flex_col()
        .min_w_0()
        .cursor_pointer()
        .hover(move |s| s.text_color(accent))
        .tooltip(tooltip(tip.clone()))
        .map(|d| match title {
            Some(t) => d
                .child(div().max_w(px(220.)).truncate().child(t.to_owned()))
                .child(
                    div()
                        .font_family(fonts::MONO)
                        .map(text_px(10., 14.))
                        .text_color(h(c.muted))
                        .child(short),
                ),
            None => d.child(div().font_family(fonts::MONO).child(short)),
        })
        .pressable(Role::Link, name, c.accent)
        .aria_description(tip)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.emit(CostEvent::Navigate(url.clone()), cx);
        }))
        .a11y()
}

/// A table cell (`px-3 py-1.5`), `width` px or the rest.
fn cell(width: Option<f32>, right: bool) -> Div {
    div()
        .px(px(12.))
        .py(px(6.))
        .flex()
        .flex_col()
        .when(right, |d| d.items_end())
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.flex_1().min_w_0(),
        })
}

/// The tables' frame (`rounded-lg border bg-[var(--panel)]/40`).
fn table_frame(c: &Colors) -> Div {
    div()
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
        .overflow_hidden()
        .map(text_px(12., 16.))
}

/// The header row (`border-b text-[10px] uppercase tracking-wide`).
fn head_row(c: &Colors) -> Div {
    div()
        .flex()
        .border_b_1()
        .border_color(h(c.border))
        .map(text_px(10., 14.))
        .text_color(h(c.muted))
}

/// A body row (`border-b last:border-b-0 hover:bg-[var(--panel-2)]/40`).
fn body_row(last: bool, flush_bottom: bool, c: &Colors) -> Div {
    let hover = a(c.panel_2, 40.);
    div()
        .flex()
        .items_center()
        .when(!last, |d| d.border_b_1().border_color(h(c.border)))
        .when(flush_bottom, |d| d.rounded_b(inner_radius(px(8.), px(1.))))
        .hover(move |s| s.bg(hover))
}

/// The sessions table's column widths: model, account, the two dates,
/// turns, cost.
const W_MODEL: f32 = 190.;
const W_ACCOUNT: f32 = 130.;
const W_DATE: f32 = 110.;
const W_TURNS: f32 = 70.;
const W_COST: f32 = 90.;
/// The least a Session column takes: under it the table scrolls sideways.
const W_SESSION_MIN: f32 = 160.;

/// The tables' `overflow-x-auto` box.
fn sideways(id: &'static str, handle: &ScrollHandle, table: impl IntoElement) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .overflow_x_scroll()
        .child(table)
        .scroll_focus_into_view(handle)
}

/// SessionCostTable (components/cost/SessionCostTable.tsx).
fn session_table(
    sessions: &[BySession],
    accounts: f64,
    table: &SessionTable,
    now: f64,
    scroll: &ScrollHandle,
    c: &Colors,
    cx: &mut Context<CostScreen>,
) -> Div {
    let show_accounts = accounts > 1.0;
    // The columns: Session, Model, (Account), then the four sortable ones.
    let sortable_from = if show_accounts { 3 } else { 2 };
    let columns = sortable_from + SortKey::COLUMNS.len();
    let muted = h(c.muted);
    let th = |d: Div, key: &str, label: &str, col: usize| {
        part(
            d.child(tracked(label.to_uppercase(), TRACKING_WIDE)),
            Role::ColumnHeader,
            format!("cost-sessions-th-{key}"),
            Some(label.to_owned()),
        )
        .aria_column_index(col)
    };
    let mut head = head_row(c)
        .child(th(cell(None, false), "session", "Session", 0))
        .child(th(cell(Some(W_MODEL), false), "model", "Model", 1))
        .when(show_accounts, |d| {
            d.child(th(cell(Some(W_ACCOUNT), false), "account", "Account", 2))
        });
    for (col, (key, label, right)) in (sortable_from..).zip(SortKey::COLUMNS) {
        let width = match key {
            SortKey::LastSeenMs | SortKey::FirstSeenMs => W_DATE,
            SortKey::NumTurns => W_TURNS,
            SortKey::TotalUsd => W_COST,
        };
        let arrow = (table.sort_key == key).then(|| {
            icon(
                if table.dir == 1 {
                    "ArrowUp"
                } else {
                    "ArrowDown"
                },
                12.,
                muted,
            )
        });
        // The arrow's direction, said (U22i4): `dir` 1 sorts ascending
        // (SessionCostTable.tsx:53, `(a - b) * dir`).
        let sort = (table.sort_key == key).then_some(if table.dir == 1 {
            SortDirection::Ascending
        } else {
            SortDirection::Descending
        });
        head = head.child(
            hit(format!("cost-sort-{}", key.id()))
                .px(px(12.))
                .py(px(6.))
                .w(px(width))
                .flex_none()
                .flex()
                .when(right, |d| d.justify_end())
                .cursor_pointer()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(tracked(label.to_uppercase(), TRACKING_WIDE))
                        .children(arrow),
                )
                // SessionCostTable.tsx:79-91: a `<th onClick>` named by
                // its label. The DOM's has no tab stop; here the keyboard
                // reaches it (U22i).
                .pressable(Role::ColumnHeader, label, c.accent)
                .aria_column_index(col)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(
                        |p| {
                            p.table(|t, _| t.toggle(key));
                            Vec::new()
                        },
                        cx,
                    );
                }))
                .a11y()
                .a11y_sort(sort),
        );
    }
    let total_pages = SessionTable::total_pages(sessions.len());
    let slice = table.slice(sessions);
    let n = slice.len();
    let mut body = tagged("cost-sessions").flex().flex_col();
    for (i, s) in slice.into_iter().enumerate() {
        let tip = s.title.clone().unwrap_or_else(|| s.session_id.clone());
        let td = |d: Div, key: &str, text: Option<String>, col: usize| {
            part(d, Role::Cell, format!("cost-sessions-{i}-{key}"), text).aria_column_index(col)
        };
        let sc = sortable_from;
        let model = s.model.clone().unwrap_or_else(|| DASH.into());
        let account = s.account_label.clone().unwrap_or_else(|| DASH.into());
        let last_seen = format::fmt_rel(&chrono::Local, s.last_seen_ms, now);
        let first_seen = format::fmt_rel(&chrono::Local, s.first_seen_ms, now);
        let turns = claudius_agent::js::number_to_string(s.num_turns);
        let cost = format::fmt_usd(s.total_usd);
        body = body.child(
            part(
                body_row(i + 1 == n, i + 1 == n && total_pages <= 1, c)
                    .child(td(
                        cell(None, false).child(session_cell(
                            "cost-session",
                            &s.session_id,
                            s.title.as_deref(),
                            tip,
                            c,
                            cx,
                        )),
                        "session",
                        None,
                        0,
                    ))
                    .child(td(
                        cell(Some(W_MODEL), false)
                            .font_family(fonts::MONO)
                            .text_color(muted)
                            .child(div().truncate().child(model.clone())),
                        "model",
                        Some(model),
                        1,
                    ))
                    .when(show_accounts, |d| {
                        d.child(td(
                            cell(Some(W_ACCOUNT), false)
                                .text_color(muted)
                                .child(div().truncate().child(account.clone())),
                            "account",
                            Some(account),
                            2,
                        ))
                    })
                    .child(td(
                        cell(Some(W_DATE), false).child(last_seen.clone()),
                        "last",
                        Some(last_seen),
                        sc,
                    ))
                    .child(td(
                        cell(Some(W_DATE), false).child(first_seen.clone()),
                        "first",
                        Some(first_seen),
                        sc + 1,
                    ))
                    .child(td(
                        cell(Some(W_TURNS), true)
                            .font_family(fonts::MONO)
                            .child(turns.clone()),
                        "turns",
                        Some(turns),
                        sc + 2,
                    ))
                    .child(td(
                        cell(Some(W_COST), true)
                            .font_family(fonts::MONO)
                            .child(cost.clone()),
                        "cost",
                        Some(cost),
                        sc + 3,
                    )),
                Role::Row,
                format!("cost-sessions-row-{i}"),
                None,
            )
            // Row 0 is the header row.
            .aria_row_index(i + 1),
        );
    }
    if n == 0 {
        // SessionCostTable.tsx:131-137: a row of one `colSpan` cell.
        body = body.child(
            part(
                div().child(
                    part(
                        tagged("cost-sessions-empty")
                            .px(px(12.))
                            .py(px(32.))
                            .flex()
                            .justify_center()
                            .text_color(muted)
                            .child("No sessions."),
                        Role::Cell,
                        "cost-sessions-empty-cell".into(),
                        Some("No sessions.".into()),
                    )
                    .aria_column_index(0)
                    .a11y_column_span(columns),
                ),
                Role::Row,
                "cost-sessions-empty-row".into(),
                None,
            )
            .aria_row_index(1),
        );
    }
    // The header row and the rows drawn (the page's, or the empty one).
    let row_count = 1 + n.max(1);
    let page = table.page;
    table_frame(c)
        // The `<table>` (it has no caption or name in the TS); the pager
        // under it is outside it, as in the DOM.
        .child(sideways(
            "cost-sessions-scroll",
            scroll,
            div()
                .id("cost-sessions-table")
                .min_w(px(W_SESSION_MIN
                    + W_MODEL
                    + if show_accounts { W_ACCOUNT } else { 0. }
                    + 2. * W_DATE
                    + W_TURNS
                    + W_COST))
                .role(Role::Table)
                .aria_row_count(row_count)
                .aria_column_count(columns)
                .child(part(head, Role::Row, "cost-sessions-head".into(), None).aria_row_index(0))
                .child(body)
                .a11y(),
        ))
        .when(total_pages > 1, |d| {
            let first = page == 0;
            let last = page >= total_pages - 1;
            d.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(h(c.border))
                    .rounded_b(inner_radius(px(8.), px(1.)))
                    .bg(a(c.panel_2, 30.))
                    .px(px(12.))
                    .py(px(6.))
                    .map(text_px(11., 16.))
                    .child(tagged("cost-pager").child(format::pager_text(
                        page,
                        total_pages,
                        sessions.len(),
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                outline_button("cost-page-prev", c)
                                    .when(first, |d| d.opacity(0.4).cursor_default())
                                    .child("Prev")
                                    // SessionCostTable.tsx:147-153: named
                                    // by its text; `disabled` on the
                                    // first page.
                                    .clickable_or_disabled(
                                        first,
                                        Role::Button,
                                        "Prev",
                                        c.accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.act(
                                                |p| {
                                                    p.table(|t, _| t.prev());
                                                    Vec::new()
                                                },
                                                cx,
                                            );
                                        }),
                                    ),
                            )
                            .child(
                                outline_button("cost-page-next", c)
                                    .when(last, |d| d.opacity(0.4).cursor_default())
                                    .child("Next")
                                    // SessionCostTable.tsx:154-160: the
                                    // same, on the last page.
                                    .clickable_or_disabled(
                                        last,
                                        Role::Button,
                                        "Next",
                                        c.accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.act(
                                                |p| {
                                                    p.table(|t, n| t.next(n));
                                                    Vec::new()
                                                },
                                                cx,
                                            );
                                        }),
                                    ),
                            ),
                    ),
            )
        })
}

/// ModelBreakdown (components/cost/ModelBreakdown.tsx).
fn model_breakdown(models: &[ByModel], sm: bool, c: &Colors) -> Div {
    if models.is_empty() {
        return notice("No model usage recorded.", 24., h(c.muted), c)
            .debug_selector(|| "cost-models-empty".into());
    }
    let muted = h(c.muted);
    let stat = |label: &str, n: f64| {
        div()
            .flex()
            .gap(px(4.))
            .child(div().opacity(0.7).child(label.to_owned()))
            .child(div().font_family(fonts::MONO).child(format::fmt_tok(n)))
    };
    let mut grid = tagged("cost-models")
        .grid()
        .grid_cols(if sm { 2 } else { 1 })
        .gap(px(8.));
    for m in models {
        grid = grid.child(
            div()
                .rounded(px(8.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .p(px(12.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(fonts::MONO)
                                .map(text_px(12., 16.))
                                .child(m.model.clone()),
                        )
                        .child(
                            div()
                                .font_family(fonts::MONO)
                                .map(text_px(14., 20.))
                                .child(format::fmt_usd(m.usd)),
                        ),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .grid()
                        .grid_cols(2)
                        .gap(px(4.))
                        .map(text_px(10., 14.))
                        .text_color(muted)
                        .child(stat("in", m.input_tokens))
                        .child(stat("out", m.output_tokens))
                        .child(stat("cache read", m.cache_read_tokens))
                        .child(stat("cache write", m.cache_write_tokens)),
                ),
        );
    }
    grid
}

/// LoopsBreakdown (components/cost/LoopsBreakdown.tsx).
fn loops_table(
    rows: &Option<Vec<LoopRow>>,
    error: Option<&str>,
    now: f64,
    scroll: &ScrollHandle,
    c: &Colors,
    cx: &mut Context<CostScreen>,
) -> Div {
    if let Some(e) = error {
        return notice(e, 24., h(step("red-400")), c)
            .debug_selector(|| "loops-breakdown-error".into());
    }
    if rows.as_ref().is_some_and(Vec::is_empty) {
        return notice("No dynamic loops (/loop) recorded yet.", 24., h(c.muted), c)
            .debug_selector(|| "loops-breakdown-empty".into());
    }
    let muted = h(c.muted);
    const W_NUM: f32 = 120.;
    const W_RUNS: f32 = 80.;
    // LoopsBreakdown.tsx:89-93: five columns, none sortable.
    const COLUMNS: usize = 5;
    let th = |d: Div, key: &str, label: &str, col: usize| {
        part(
            d.child(tracked(label.to_uppercase(), TRACKING_WIDE)),
            Role::ColumnHeader,
            format!("loops-th-{key}"),
            Some(label.to_owned()),
        )
        .aria_column_index(col)
    };
    let head = head_row(c)
        .child(th(cell(None, false), "session", "Session", 0))
        .child(th(cell(Some(W_RUNS), true), "runs", "Runs", 1))
        .child(th(cell(Some(W_NUM), true), "total", "Total tokens", 2))
        .child(th(cell(Some(W_NUM), true), "per-run", "Tokens / run", 3))
        .child(th(cell(Some(W_DATE), false), "last", "Last run", 4));
    let list = rows.as_deref().unwrap_or_default();
    let n = list.len();
    let mut body = div().flex().flex_col();
    for (i, r) in list.iter().enumerate() {
        let tip = if r.last_prompt.is_empty() {
            r.session_id.clone()
        } else {
            r.last_prompt.clone()
        };
        let td = |d: Div, key: &str, text: Option<String>, col: usize| {
            part(d, Role::Cell, format!("loops-{i}-{key}"), text).aria_column_index(col)
        };
        let runs = claudius_agent::js::number_to_string(r.run_count);
        let total = format::fmt_tok(r.total_tokens);
        let per_run = format::fmt_tok(r.tokens_per_run);
        let last_run = format::fmt_rel(&chrono::Local, r.last_run, now);
        body = body.child(
            part(
                body_row(
                    i + 1 == n && rows.is_some(),
                    i + 1 == n && rows.is_some(),
                    c,
                )
                .debug_selector(|| "loops-breakdown-row".into())
                .child(td(
                    cell(None, false).child(session_cell(
                        "loops-session",
                        &r.session_id,
                        r.session_title.as_deref().filter(|t| !t.is_empty()),
                        tip,
                        c,
                        cx,
                    )),
                    "session",
                    None,
                    0,
                ))
                .child(td(
                    cell(Some(W_RUNS), true)
                        .font_family(fonts::MONO)
                        .child(runs.clone()),
                    "runs",
                    Some(runs),
                    1,
                ))
                .child(td(
                    cell(Some(W_NUM), true)
                        .font_family(fonts::MONO)
                        .child(total.clone()),
                    "total",
                    Some(total),
                    2,
                ))
                .child(td(
                    cell(Some(W_NUM), true)
                        .font_family(fonts::MONO)
                        .child(per_run.clone()),
                    "per-run",
                    Some(per_run),
                    3,
                ))
                .child(td(
                    cell(Some(W_DATE), false).child(last_run.clone()),
                    "last",
                    Some(last_run),
                    4,
                )),
                Role::Row,
                format!("loops-row-{i}"),
                None,
            )
            // Row 0 is the header row.
            .aria_row_index(i + 1),
        );
    }
    if rows.is_none() {
        // LoopsBreakdown.tsx:129-135: a row of one `colSpan` cell.
        body = body.child(
            part(
                div().child(
                    part(
                        tagged("loops-breakdown-loading")
                            .px(px(12.))
                            .py(px(32.))
                            .flex()
                            .justify_center()
                            .text_color(muted)
                            .child("Loading\u{2026}"),
                        Role::Cell,
                        "loops-loading-cell".into(),
                        Some("Loading\u{2026}".into()),
                    )
                    .aria_column_index(0)
                    .a11y_column_span(COLUMNS),
                ),
                Role::Row,
                "loops-loading-row".into(),
                None,
            )
            .aria_row_index(1),
        );
    }
    // The header row and the loops (or the loading row; an empty list
    // draws no table).
    let row_count = 1 + n.max(1);
    table_frame(c)
        .debug_selector(|| "loops-breakdown-table".into())
        // The `<table>` (no caption or name in the TS).
        .child(sideways(
            "loops-scroll",
            scroll,
            div()
                .id("loops-table")
                .min_w(px(W_SESSION_MIN + W_RUNS + 2. * W_NUM + W_DATE))
                .role(Role::Table)
                .aria_row_count(row_count)
                .aria_column_count(COLUMNS)
                .child(part(head, Role::Row, "loops-head".into(), None).aria_row_index(0))
                .child(body)
                .a11y(),
        ))
}

impl Render for CostScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sm = density::is_sm(window.viewport_size().width);
        self.sync_inputs(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("cost-screen")
            .debug_selector(|| "cost-screen".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        // CostChart pins "today" the first time it draws.
        let now = (self.clock)();
        let today = match self.mounted.as_mut() {
            Some(m) => {
                let has_days = m.page.data.as_ref().is_some_and(|d| !d.by_day.is_empty());
                match m.page.spend.as_mut() {
                    Some(b) => {
                        if b.chart_today.is_none() && has_days {
                            b.chart_today = Some(now);
                        }
                        b.chart_today.unwrap_or(now)
                    }
                    None => now,
                }
            }
            None => now,
        };
        let Some(m) = self.mounted.as_ref() else {
            return root;
        };
        let page = m.page.clone();
        let content = match (page.view, page.scope) {
            (View::Limits, _) => self.limits(&page, &c, cx),
            (View::Spend, Scope::Account) => self.account(&c, cx),
            (View::Spend, Scope::Workspace) => self.spend(&page, today, &c, cx),
        };
        root.child(self.header(&page, &c, cx)).child(
            div()
                .id("cost-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                // A control or field Tab focuses is scrolled into view
                // (U22k2a), as a browser does in the TS's `overflow-auto`.
                .scroll_focus_into_view(&self.scroll)
                .child(content),
        )
    }
}
