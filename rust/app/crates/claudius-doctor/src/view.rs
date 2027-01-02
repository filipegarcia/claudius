//! [`DoctorScreen`]: the Doctor page on screen over a [`DoctorData`]. The
//! host keeps one, tells it whenever the route shows the page and its
//! `?section=` ([`DoctorScreen::sync`]: not shown unmounts it, as leaving
//! the route does), and draws it as the content area. The rules are
//! [`DoctorPage`]'s; this sends its [`Req`]s and draws, top to bottom
//! (page.tsx:104):
//!
//! - the header: Chat, the stethoscope and "Doctor", "running checks…",
//!   the run's error, "Fix failed: …" and Re-run;
//! - once a report is in: the runtime stats (Node, Platform, Arch, Agent
//!   SDK), "Checks" (every check but the prompt audits) and "Prompt audit"
//!   (its checks, or the empty note), each row tinted and iconed by its
//!   status, with its Fix or its link button while not ok.
//!
//! The Electron section (`{bridge && <ElectronSection …/>}`, shown only
//! when the Electron preload bridge `window.claudius` is mounted) is not
//! drawn: the native app has no preload bridge, IPC contract or Chromium,
//! which is all that section reports; it renders what the web build does
//! (the bridge is `null` there).
//!
//! `?section=prompt-audit` scrolls the Prompt audit section to the top of
//! the body (`scrollIntoView({ block: "start" })`) each time a report
//! lands. A `title` is a tooltip.
//!
//! Accessibility (U22i), through claudius-a11y: Chat and a check's link are
//! Links, Re-run and Fix are Buttons, each named by its text (Fix is
//! described by its `title`, and disabled while its fix runs); "Doctor" is
//! the page's level-1 Heading and the sections' `<h2>`s are level 2. Tab
//! visits them in the DOM's order.

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Div, ElementId, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    Stateful, StatefulInteractiveElement as _, Styled, Window, div, point, px,
};

use crate::data::DoctorData;
use crate::page::{AUDIT_EMPTY, CONNECTIVITY_TESTING, DoctorPage, Reply, Req, ScrollTarget};
use crate::types::{Check, ConnectivityState, Status};

/// What the screen asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DoctorEvent {
    /// A `<Link href>` into the app: Chat (`/`), a check's link (`/<ws>/memory`,
    /// `/settings`, …).
    Navigate(String),
}

/// The body's children once a report is in:
/// 0: stats, 1: "Checks", 2: "API connectivity", 3: "Config files",
/// 4: "Prompt audit". The deep links scroll to 3 or 4.
const CONFIG_FILES_CHILD: usize = 3;
const AUDIT_CHILD: usize = 4;

/// Tailwind's `sm:` breakpoint: the stats go from two columns to four.
const SM: f32 = 640.;

struct Mounted {
    page: DoctorPage,
    generation: u64,
}

/// The Doctor page's screen.
pub struct DoctorScreen {
    data: Arc<dyn DoctorData>,
    mounted: Option<Mounted>,
    generation: u64,
    theme: ThemeName,
    scroll: ScrollHandle,
    /// The page's `scroll_seq` the body last scrolled for.
    scrolled: u64,
    /// The deep link's scrolls so far, and where the last one ended: what
    /// lands later only corrects a place the reader hasn't left (GF477).
    linked: (u64, Option<Point<Pixels>>),
}

impl EventEmitter<DoctorEvent> for DoctorScreen {}

fn request(data: &Arc<dyn DoctorData>, req: Req) -> BoxFuture<'static, Reply> {
    match req {
        Req::Report { ticket } => data.report().map(move |r| Reply::Report(ticket, r)).boxed(),
        Req::Connectivity { ticket } => data
            .connectivity()
            .map(move |r| Reply::Connectivity(ticket, r))
            .boxed(),
        Req::Fix { id } => data.fix(&id).map(Reply::Fix).boxed(),
    }
}

impl DoctorScreen {
    /// The screen over `data`, showing nothing until [`Self::sync`].
    pub fn new(data: Arc<dyn DoctorData>, _cx: &mut Context<Self>) -> Self {
        DoctorScreen {
            data,
            mounted: None,
            generation: 0,
            theme: ThemeName::DEFAULT,
            scroll: ScrollHandle::new(),
            scrolled: 0,
            linked: (0, None),
        }
    }

    /// The page state, when mounted.
    pub fn page(&self) -> Option<&DoctorPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The body's scroll offset from its top, in px (tests).
    pub fn scroll_top(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    /// Scrolls the body to `y` px from its top (tests, the screenshots).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// The route shows the page (`Some`, with its `?section=`) or left it
    /// (`None`): showing it again mounts a new one (a new run). A section
    /// change on the mounted page only updates what the next report reads.
    pub fn sync(
        &mut self,
        route: Option<Option<String>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match (route, self.mounted.as_mut()) {
            (None, Some(_)) => {
                self.mounted = None;
                cx.notify();
            }
            (Some(section), None) => {
                self.generation += 1;
                let (page, out) = DoctorPage::new(section);
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                self.scroll = ScrollHandle::new();
                self.scrolled = 0;
                self.linked = (0, None);
                self.run(out, cx);
                cx.notify();
            }
            (Some(section), Some(m)) if m.page.section != section => {
                m.page.set_section(section);
            }
            _ => {}
        }
    }

    /// Runs `f` on the mounted page, then its requests.
    pub fn act(&mut self, f: impl FnOnce(&mut DoctorPage) -> Vec<Req>, cx: &mut Context<Self>) {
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
                    // An answer after the page unmounted is dropped (React's
                    // setState on an unmounted component).
                    if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                        this.act(|p| p.reply(reply), cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }
}

// ---- drawing --------------------------------------------------------------

/// The page's palette colors.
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

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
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
fn tagged(id: impl Into<String>) -> Div {
    let id: String = id.into();
    div().debug_selector(move || id.clone())
}

/// A status's tint: `(border-X-500/30, bg-X-500/5, text-X-400)`, none for
/// a status the page has no class for.
fn tint(status: Status) -> Option<(Hsla, Hsla, Hsla, &'static str)> {
    let (hue, glyph) = match status {
        Status::Ok => ("emerald", "CheckCircle2"),
        Status::Warn => ("amber", "AlertTriangle"),
        Status::Fail => ("red", "XCircle"),
        Status::Other => return None,
    };
    let c500 = step(&format!("{hue}-500"));
    Some((
        a(c500, 30.),
        a(c500, 5.),
        h(step(&format!("{hue}-400"))),
        glyph,
    ))
}

/// `rounded-md border bg-[var(--panel-2)] px-2 py-0.5 text-[11px]
/// hover:bg-[var(--panel)]`: a row's Fix or link button.
fn row_button(id: String, label: &str, enabled: bool, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel);
    hit(id)
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(2.))
        .map(text_px(11., 15.))
        .child(label.to_owned())
        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
        .when(!enabled, |d| d.opacity(0.5))
}

/// The sections' `h2` (`mb-2 text-[11px] font-medium uppercase
/// tracking-wide text-muted`).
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

/// `Stat`.
fn stat(label: &str, value: &str, c: &Colors) -> Div {
    tagged(format!(
        "doctor-stat-{}",
        label.to_lowercase().replace(' ', "-")
    ))
    .min_w_0()
    .rounded(px(6.))
    .border_1()
    .border_color(h(c.border))
    .bg(a(c.panel_2, 40.))
    .px(px(12.))
    .py(px(8.))
    .child(
        div()
            .map(text_px(10., 13.5))
            .text_color(h(c.muted))
            .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
    )
    .child(
        div()
            .mt(px(2.))
            .font_family(fonts::MONO)
            .map(text_px(12., 16.))
            .child(value.to_owned()),
    )
}

impl DoctorScreen {
    fn header(&self, p: &DoctorPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let red = h(step("red-400"));
        let hover = h(c.panel);
        div()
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
                hit("doctor-back")
                    // page.tsx:111: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(DoctorEvent::Navigate("/".into()));
                    }))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("Stethoscope", 14., muted))
            .child(
                // page.tsx:116 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("doctor-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Doctor")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Doctor")
                    .a11y(),
            )
            .when(p.loading, |d| {
                d.child(
                    tagged("doctor-loading")
                        .text_color(muted)
                        .child("running checks\u{2026}"),
                )
            })
            .when_some(p.error_shown().map(str::to_owned), |d, e| {
                d.child(tagged("doctor-error").min_w_0().text_color(red).child(e))
            })
            .when_some(p.fix_error_shown(), |d, e| {
                d.child(
                    tagged("doctor-fix-error")
                        .min_w_0()
                        .text_color(red)
                        .child(e),
                )
            })
            .child(
                hit("doctor-rerun")
                    // page.tsx:120-125: a `<button>` named by its text.
                    .pressable(Role::Button, "Re-run", c.accent)
                    .ml_auto()
                    .flex()
                    .flex_none()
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
                    .child(icon("RefreshCw", 12., fg))
                    .child("Re-run")
                    .on_click(cx.listener(|this, _, _, cx| this.act(DoctorPage::refresh, cx)))
                    .a11y(),
            )
    }

    fn stats(&self, p: &DoctorPage, wide: bool, c: &Colors) -> Div {
        let r = p.report.as_ref().expect("drawn with a report");
        tagged("doctor-stats")
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .p(px(16.))
            .map(text_px(12., 16.))
            .child(
                div()
                    .grid()
                    .grid_cols(if wide { 4 } else { 2 })
                    .gap(px(8.))
                    .child(stat("Node", &r.runtime.node, c))
                    .child(stat("Platform", &r.runtime.platform, c))
                    .child(stat("Arch", &r.runtime.arch, c))
                    .child(stat("Agent SDK", r.sdk_shown(), c)),
            )
    }

    /// `CheckRow`.
    fn row(&self, p: &DoctorPage, check: &Check, c: &Colors, cx: &mut Context<Self>) -> Div {
        let tinted = tint(check.status);
        let mut li = tagged(format!("doctor-check-{}", check.id))
            .flex()
            .items_start()
            .gap(px(12.))
            .rounded(px(6.))
            .border_1()
            .px(px(12.))
            .py(px(8.))
            .map(text_px(12., 16.));
        li = match tinted {
            Some((border, bg, _, _)) => li.border_color(border).bg(bg),
            None => li.border_color(h(c.border)),
        };
        if let Some((_, _, fg, glyph)) = tinted {
            li = li.child(div().flex_none().mt(px(2.)).child(icon(glyph, 16., fg)));
        }
        li = li.child(
            div()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(check.label.clone()),
                )
                .when_some(check.detail.clone(), |d, detail| {
                    d.child(
                        tagged(format!("doctor-detail-{}", check.id))
                            .mt(px(2.))
                            .font_family(fonts::MONO)
                            .map(text_px(11., 15.))
                            .text_color(h(c.muted))
                            .child(detail),
                    )
                }),
        );
        if DoctorPage::shows_fix(check) {
            let busy = p.fixing(check);
            let id = check.id.clone();
            li = li.child(
                row_button(
                    format!("doctor-fix-{}", check.id),
                    p.fix_label(check),
                    !busy,
                    c,
                )
                // page.tsx:241-249: named by its text, described by its
                // `title`; `disabled` (no tab stop) while its fix runs.
                .aria_description(DoctorPage::fix_title(check))
                .tooltip(tooltip(DoctorPage::fix_title(check)))
                .clickable_or_disabled(
                    busy,
                    Role::Button,
                    p.fix_label(check),
                    c.accent,
                    cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.act(|p| p.fix(&id), cx);
                    }),
                ),
            );
        }
        if DoctorPage::shows_link(check)
            && let Some(link) = &check.link
        {
            let href = link.href.clone();
            li = li.child(
                row_button(format!("doctor-link-{}", check.id), &link.label, true, c)
                    // page.tsx:252-258: a `<Link>` named by its label.
                    .pressable(Role::Link, link.label.clone(), c.accent)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(DoctorEvent::Navigate(href.clone()));
                    }))
                    .a11y(),
            );
        }
        li
    }

    fn list(
        &self,
        id: &str,
        p: &DoctorPage,
        checks: &[&Check],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut ul = tagged(id).flex().flex_col().gap(px(6.));
        for check in checks {
            ul = ul.child(self.row(p, check, c, cx));
        }
        ul
    }

    /// `ApiConnectivitySection` (CC 2.1.331, `app/doctor/page.tsx:231-281`).
    fn api_connectivity(&self, p: &DoctorPage, c: &Colors) -> Div {
        let state = p.connectivity_state();
        let (border, bg, icon_name, icon_color) = match state {
            ConnectivityState::Ok => {
                let c500 = step("emerald-500");
                (
                    a(c500, 30.),
                    a(c500, 5.),
                    "CheckCircle2",
                    h(step("emerald-400")),
                )
            }
            ConnectivityState::Fail | ConnectivityState::Error => {
                let c500 = step("red-500");
                (a(c500, 30.), a(c500, 5.), "XCircle", h(step("red-400")))
            }
            ConnectivityState::Testing | ConnectivityState::Skipped => {
                (h(c.border), a(c.panel, 40.), "MinusCircle", h(c.muted))
            }
        };
        let mut content = div().min_w_0().flex_1().flex().flex_col().gap(px(2.));
        match state {
            ConnectivityState::Testing => {
                content = content.child(
                    tagged("doctor-api-connectivity-testing")
                        .text_color(h(c.muted))
                        .child(CONNECTIVITY_TESTING),
                );
            }
            ConnectivityState::Error => {
                if let Some(err) = p.connectivity_error() {
                    content = content.child(
                        tagged("doctor-api-connectivity-error")
                            .text_color(h(step("red-300")))
                            .child(err),
                    );
                }
            }
            ConnectivityState::Skipped | ConnectivityState::Ok | ConnectivityState::Fail => {
                if let Some(report) = p.connectivity_report() {
                    for (i, line) in report.lines.iter().enumerate() {
                        content = content.child(
                            tagged(format!("doctor-api-connectivity-line-{i}"))
                                .font_family(fonts::MONO)
                                .map(text_px(11., 15.))
                                .child(line.clone()),
                        );
                    }
                    if let Some(hint) = &report.hint {
                        content = content.child(
                            tagged("doctor-api-connectivity-hint")
                                .pt(px(4.))
                                .map(text_px(11., 15.))
                                .text_color(h(c.muted))
                                .child(hint.clone()),
                        );
                    }
                }
            }
        }
        let card = tagged(format!("doctor-api-connectivity-state-{}", state.as_str()))
            .flex()
            .items_start()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .px(px(12.))
            .py(px(8.))
            .map(text_px(12., 16.))
            .child(
                div()
                    .flex_none()
                    .mt(px(2.))
                    .child(icon(icon_name, 16., icon_color)),
            )
            .child(content);
        tagged("doctor-api-connectivity-section")
            .w_full()
            .child(heading(
                "doctor-api-connectivity-heading",
                "API connectivity",
                c,
            ))
            .child(card)
    }

    fn body(&self, p: &DoctorPage, wide: bool, c: &Colors, cx: &mut Context<Self>) -> Vec<Div> {
        if p.report.is_none() {
            return Vec::new();
        }
        let general = p.general();
        let config_files = p.config_files();
        let audit = p.audit();
        let checks = tagged("doctor-checks-section")
            .w_full()
            .child(heading("doctor-checks-heading", "Checks", c))
            .child(self.list("doctor-checks-list", p, &general, c, cx));
        let connectivity = self.api_connectivity(p, c);
        let config_files_section = tagged("doctor-config-files-section")
            .w_full()
            .child(heading("doctor-config-files-heading", "Config files", c))
            .child(self.list("doctor-config-files-list", p, &config_files, c, cx));
        let audit_section = tagged("doctor-prompt-audit-section")
            .w_full()
            .child(heading("doctor-prompt-audit-heading", "Prompt audit", c))
            .child(if audit.is_empty() {
                tagged("doctor-prompt-audit-empty")
                    .map(text_px(11., 16.))
                    .text_color(h(c.muted))
                    .child(AUDIT_EMPTY)
            } else {
                self.list("doctor-prompt-audit-list", p, &audit, c, cx)
            });
        vec![
            self.stats(p, wide, c),
            checks,
            connectivity,
            config_files_section,
            audit_section,
        ]
    }
}

impl Render for DoctorScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let root = div()
            .id("doctor-screen")
            .debug_selector(|| "doctor-screen".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        let Some(m) = self.mounted.as_ref() else {
            return root;
        };
        let page = m.page.clone();
        if page.scroll_seq != self.scrolled {
            // The `[report]` effect's `scrollIntoView({ block: "start" })`.
            self.scrolled = page.scroll_seq;
            let links = page.audit_scrolls + page.config_files_scrolls;
            let (seen, ended) = self.linked;
            let stayed = ended == Some(self.scroll.offset());
            match page.scroll_target.filter(|_| links != seen || stayed) {
                Some(ScrollTarget::ConfigFiles) => {
                    self.scroll.scroll_to_top_of_item(CONFIG_FILES_CHILD);
                }
                Some(ScrollTarget::PromptAudit) => {
                    self.scroll.scroll_to_top_of_item(AUDIT_CHILD);
                }
                None => {}
            }
            self.linked = (links, None);
            if links != seen || stayed {
                // Where it ends is known once this frame is laid out.
                let this = cx.entity();
                cx.defer(move |cx| {
                    this.update(cx, |this, _| {
                        if this.linked == (links, None) {
                            this.linked.1 = Some(this.scroll.offset());
                        }
                    });
                });
            }
        }
        let wide = f32::from(window.viewport_size().width) >= SM;
        // `mx-auto max-w-3xl space-y-5 px-6 py-6`: the sections are the
        // scrolled box's own children, so the deep link can scroll to one.
        let mut body = div()
            .id("doctor-scroll")
            .debug_selector(|| "doctor-scroll".into())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(20.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(24.))
            // A control Tab focuses is scrolled into view (U22k2a), as a
            // browser does in the TS's `overflow-auto`. (It tracks the
            // handle, as `track_scroll`.)
            .scroll_focus_into_view(&self.scroll);
        for section in self.body(&page, wide, &c, cx) {
            body = body.child(section.max_w(px(768. - 48.)));
        }
        root.child(self.header(&page, &c, cx))
            .child(body.keyboard_scroll(c.accent))
    }
}
