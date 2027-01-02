//! [`PermissionsScreen`]: the Permissions page on screen over a
//! [`PermissionsData`]. The host keeps one and tells it the workspace and
//! its root whenever the route shows the page ([`PermissionsScreen::sync`]:
//! `None` unmounts it, as leaving the route does, so coming back reads
//! everything again, and another workspace mounts a new page, even over the
//! same root: either opens its body at the top, U21p6i, U21p6i1; the same
//! workspace over a new root keeps its page and looks the session up again,
//! U21p6i2); the page's rules are [`PermissionsPage`]'s, and this carries
//! out its [`Out`]s and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the checkboxes are drawn boxes (the accent when on, faded while
//!   disabled), as the MCP page's;
//! - the reset `confirm()` is `claudius-dialog`'s dialog over the page,
//!   with the browser's keys (Escape cancels, Enter confirms, Tab cycles);
//! - `lg:grid-cols-3` and `sm:grid-cols-2` follow the window's width, as
//!   the viewport's media queries do;
//! - `resize-y` (the Auto mode lists' textareas) and `tracking-wide` (the
//!   upper-cased labels) are `claudius-gpui-theme`'s `resize` corner and
//!   `tracking::tracked`: GPUI has neither. A textarea's dragged height
//!   lasts as long as the Auto mode tab stays open, as the browser's
//!   inline height lasts until React remounts the section;
//! - the header's ScopeToggle is on a 13 px line where the browser's is
//!   13.33 (U13g5, [`TOGGLE_LINE`]): GPUI snaps a line to the device
//!   pixel, and 13 draws Chromium's edges at 2x and 1x.
//!
//! Accessibility (U22j): every control is a `claudius-a11y` pressable with
//! the role, name and state the React page gives it (the citations are at
//! each site): the Chat link, the scope radio group (ScopeToggle.tsx), the
//! file and tab buttons, the checkboxes (named by their `<label>`'s whole
//! text), each rule's Remove, the add button (no name in the TS) and the
//! reset. A `disabled` control is marked and leaves the Tab order. The
//! failed save's banner is an alert. A rule's Remove hides until its row
//! is hovered; a keyboard focus shows it. A control or text field Tab
//! focuses is scrolled into the page's body, as a browser scrolls the
//! `overflow-y-auto` body (U22k2d1).

use std::sync::Arc;

use claudius_gpui_theme::resize::{self, Heights, ResizeY};
use claudius_gpui_theme::selectable::selectable_line;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, ElementId, Entity,
    EventEmitter, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, StyledText, Subscription, TextRun, Window, div, font,
    px,
};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Invalid, Live, Message, Messages as _, Pressable as _, Ring,
    Role, scroll, tab_leaves,
};
use claudius_dialog::{Ids, PageDialog, Spec};

use crate::data::PermissionsData;
use crate::lint::{RuleLints, permission_rule_refusal_message, validate_permission_rule};
use crate::page::{AutoMode, Out, PermissionsPage};
use crate::types::{self, IaScope, RuleKind, SYNTAX_HINTS, Section, Tab};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum PermissionsEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
}

/// What the route shows: the workspace in its URL, and that workspace's
/// `rootPath` (`useActiveCwd`, which the page uses to find the live session
/// whose denials it shows). The workspace keys the page; a new root under
/// it only looks the session up again (U21p6i2).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: String,
}

struct Mounted {
    /// The workspace the page was mounted for. Its root is the page's
    /// `cwd`, which follows the workspace's (U21p6i2).
    workspace: String,
    page: PermissionsPage,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// The rule columns' inputs and the open Auto mode tab's textareas.
struct Inputs {
    rules: Vec<Entity<InputState>>,
    /// Each input's text as last read or set: a `Change` that brings no
    /// new text (one queued behind Enter's submit) is ignored, so it can't
    /// put a submitted draft back.
    rule_texts: Vec<String>,
    _subscriptions: Vec<Subscription>,
    /// The tab's mount generation and its four textareas.
    sections: Option<(u64, Vec<Entity<TextareaState>>)>,
    section_subscriptions: Vec<Subscription>,
}

/// An Auto mode textarea's height before any drag: `rows={4}` of 11 px
/// mono at 16.5 px, `py-1.5` and the border.
pub const AUTO_AREA_PX: f32 = 4. * 16.5 + 2. * 6. + 2.;

/// See the module docs.
pub struct PermissionsScreen {
    data: Arc<dyn PermissionsData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    generation: u64,
    inputs: Option<Inputs>,
    /// The auto-mode reset `confirm()`, while the page has one.
    dialog: Option<PageDialog>,
    /// The Auto mode textareas' `resize-y` heights, for the tab's mount
    /// generation.
    auto_heights: (u64, Heights),
}

impl EventEmitter<PermissionsEvent> for PermissionsScreen {}

fn kind_at(i: usize) -> RuleKind {
    RuleKind::ALL[i]
}

fn kind_index(kind: RuleKind) -> usize {
    RuleKind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

impl PermissionsScreen {
    pub fn new(data: Arc<dyn PermissionsData>, _cx: &mut Context<Self>) -> Self {
        PermissionsScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            generation: 0,
            inputs: None,
            dialog: None,
            auto_heights: (0, Heights::default()),
        }
    }

    /// Section `ix`'s textarea height in the open Auto mode tab:
    /// [`AUTO_AREA_PX`] until a drag of its corner.
    pub fn auto_area_height(&self, ix: usize) -> f32 {
        match self.page().and_then(|p| p.auto.as_ref()) {
            Some(a) if a.generation == self.auto_heights.0 => {
                self.auto_heights.1.height(ix, AUTO_AREA_PX)
            }
            _ => AUTO_AREA_PX,
        }
    }

    /// A press on section `ix`'s resizer at `y`: a drag starts there.
    fn press_resizer(&mut self, ix: usize, y: f32) {
        let generation = self
            .page()
            .and_then(|p| p.auto.as_ref())
            .map_or(0, |a| a.generation);
        if self.auto_heights.0 != generation {
            self.auto_heights = (generation, Heights::default());
        }
        self.auto_heights.1.press(ix, y, AUTO_AREA_PX);
    }

    /// The route's workspace and its root (`None` off the page): mounts the
    /// page for a new workspace, unmounts it off the route; the same
    /// workspace again keeps the page.
    ///
    /// A mount is a new page, as the browser's: another workspace's page
    /// is a new document in the TS (`select`, useWorkspaces.ts:157-181),
    /// even when the two share a root, which `createWorkspace` allows
    /// (workspaces-store.ts:385-413) (U21p6i1); and coming back to the
    /// route is a new React page. So its body opens at the top (the body's
    /// scroll handle is the mount's, see `render`) and its Auto mode
    /// textareas at their `rows={4}` (U21p6i).
    ///
    /// The same workspace over a new root (another client's save, another
    /// window's move) keeps the page, as the TS's stays mounted once
    /// `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136; the
    /// `WorkspaceIdGuard` keeps a known id's children mounted,
    /// WorkspaceRedirects.tsx:150-152, :183): only its `[cwd]` effect runs
    /// again, the session lookup ([`PermissionsPage::set_cwd`], U21p6i2).
    /// The scope, the tab, the drafts, the scroll and the replies in flight
    /// stay.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match route {
            None => {
                if self.mounted.take().is_some() {
                    self.inputs = None;
                    cx.notify();
                }
            }
            Some(route) => {
                if let Some(m) = self
                    .mounted
                    .as_mut()
                    .filter(|m| m.workspace == route.workspace)
                {
                    let outs = m.page.set_cwd(&route.cwd);
                    if !outs.is_empty() {
                        self.run(outs, cx);
                        cx.notify();
                    }
                    return;
                }
                self.generation += 1;
                let (page, outs) = PermissionsPage::mount(&route.cwd);
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page,
                    generation: self.generation,
                });
                self.inputs = None;
                // The new page's Auto mode tab counts its mounts from 1
                // again: a drag of the last page's would match it.
                self.auto_heights = (0, Heights::default());
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&PermissionsPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(
        &mut self,
        f: impl FnOnce(&mut PermissionsPage) -> Vec<Out>,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut PermissionsScreen,
            generation: u64,
            cx: &mut Context<PermissionsScreen>,
            f: impl FnOnce(&mut PermissionsPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        macro_rules! spawn {
            ($fut:expr, |$p:ident, $reply:ident| $apply:expr) => {{
                let fut = $fut;
                cx.spawn(async move |this, cx| {
                    let $reply = fut.await;
                    this.update(cx, |this, cx| back(this, generation, cx, |$p| $apply))
                        .ok();
                })
                .detach();
            }};
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::Rules { cwd, ticket } => {
                    spawn!(data.rules(&cwd), |p, reply| p.rules_settled(ticket, reply))
                }
                Out::Save(save) => {
                    spawn!(data.save(&save), |p, reply| p.save_settled(&save, reply))
                }
                Out::Sessions { cwd, ticket } => {
                    spawn!(data.session_id(&cwd), |p, reply| p
                        .session_settled(ticket, reply))
                }
                Out::Denials { session_id, ticket } => {
                    spawn!(data.denials(&session_id), |p, reply| p
                        .denials_settled(ticket, reply))
                }
                Out::AutoMode {
                    generation: g,
                    ticket,
                } => spawn!(data.auto_mode(), |p, reply| p
                    .auto_settled(g, ticket, reply)),
                Out::AutoSave {
                    generation: g,
                    key,
                    value,
                    base,
                } => spawn!(
                    data.update_auto_mode(&key, &value, base.as_ref()),
                    |p, reply| p.auto_save_settled(g, reply)
                ),
                Out::AutoReset { generation: g } => {
                    spawn!(data.reset_auto_mode(), |p, reply| p
                        .auto_reset_settled(g, reply))
                }
                Out::Navigate(url) => cx.emit(PermissionsEvent::Navigate(url)),
            }
        }
    }

    /// Types `text` into a rule column's input (as the user would).
    pub fn type_rule(
        &mut self,
        kind: RuleKind,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.to_owned();
        self.act(|p| p.set_draft(kind, &text), cx);
        self.ensure_inputs(window, cx);
    }

    /// Types `text` over an Auto mode list's textarea.
    pub fn type_section(
        &mut self,
        s: Section,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.to_owned();
        self.act(|p| p.edit_section(s, &text), cx);
        self.ensure_inputs(window, cx);
    }

    /// The inputs, made on the first frame and kept in step with the
    /// page's drafts (a submitted rule clears its input; a re-read list
    /// shows in its textarea).
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page() else {
            self.inputs = None;
            return;
        };
        let drafts: Vec<String> = RuleKind::ALL
            .iter()
            .map(|k| page.draft(*k).to_owned())
            .collect();
        let auto = page
            .auto
            .as_ref()
            .map(|a| (a.generation, a.sections.clone()));
        if self.inputs.is_none() {
            let mut rules = Vec::new();
            let mut subs = Vec::new();
            for (i, draft) in drafts.iter().enumerate() {
                let kind = kind_at(i);
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("add rule")
                        .default_value(draft.clone())
                });
                subs.push(cx.subscribe(
                    &input,
                    move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            let fresh = this
                                .inputs
                                .as_mut()
                                .map(|i| &mut i.rule_texts[kind_index(kind)])
                                .filter(|seen| **seen != text)
                                .map(|seen| *seen = text.clone())
                                .is_some();
                            if fresh {
                                this.act(|p| p.set_draft(kind, &text), cx);
                            }
                        }
                        InputEvent::PressEnter { .. } => this.act(|p| p.submit(kind), cx),
                        _ => {}
                    },
                ));
                rules.push(input);
            }
            self.inputs = Some(Inputs {
                rules,
                rule_texts: drafts.clone(),
                _subscriptions: subs,
                sections: None,
                section_subscriptions: Vec::new(),
            });
        }
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        for ((input, seen), draft) in inputs.rules.iter().zip(&mut inputs.rule_texts).zip(&drafts) {
            if input.read(cx).value().as_ref() != draft.as_str() {
                *seen = draft.clone();
                let draft = draft.clone();
                input.update(cx, |s, cx| s.set_value(draft, window, cx));
            }
        }
        match auto {
            None => {
                inputs.sections = None;
                inputs.section_subscriptions.clear();
            }
            Some((generation, sections)) => {
                if inputs.sections.as_ref().map(|(g, _)| *g) != Some(generation) {
                    let mut areas = Vec::new();
                    let mut subs = Vec::new();
                    for s in Section::ALL {
                        let draft = sections[s.index()].draft.clone();
                        let area = cx.new(|cx| {
                            TextareaState::new(window, cx)
                                .placeholder(types::SECTION_PLACEHOLDER)
                                .default_value(draft)
                        });
                        subs.push(cx.subscribe(
                            &area,
                            move |this: &mut Self, area, ev: &InputEvent, cx| match ev {
                                InputEvent::Change => {
                                    let text = area.read(cx).value().to_string();
                                    let differs = this
                                        .page()
                                        .and_then(|p| p.auto.as_ref())
                                        .is_some_and(|a| a.section(s).draft != text);
                                    if differs {
                                        this.act(|p| p.edit_section(s, &text), cx);
                                    }
                                }
                                InputEvent::Blur => this.act(|p| p.blur_section(s), cx),
                                _ => {}
                            },
                        ));
                        areas.push(area);
                    }
                    inputs.sections = Some((generation, areas));
                    inputs.section_subscriptions = subs;
                } else if let Some((_, areas)) = &inputs.sections {
                    for (area, s) in areas.iter().zip(Section::ALL) {
                        let draft = &sections[s.index()].draft;
                        if area.read(cx).value().as_ref() != draft.as_str() {
                            let draft = draft.clone();
                            area.update(cx, |a, cx| a.set_value(draft, window, cx));
                        }
                    }
                }
            }
        }
    }
}

// ---- colors and small pieces ------------------------------------------------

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

/// The header's `text-xs` line (page.tsx:118, U13g5): Chat, the `·`, the
/// title, the error and "loading…" on 16 px, 9.5 px down the 36 px header.
const HEADER_LINE: f32 = 16.;
/// The header's ScopeToggle line (ScopeToggle.tsx:36, U13g5). Its
/// `text-[10px]` sets no line, so it keeps the header's `text-xs` one, a
/// unitless `calc(1 / 0.75)`: 13.33 px at 10 px, not the 16 px of the
/// header's other text (Chromium: the radios 17.33 px, the toggle 23.33,
/// 5.83 down). GPUI snaps a text's line to the device pixel before layout,
/// so 13.33 would be a 13.5 px line at 2x, and the toggle would draw 0.5 px
/// taller and higher than Chromium paints it. A 13 px line draws Chromium's
/// edges at 2x and 1x: the radios at 9..26 in the header, the toggle at
/// 6..29 (as Memory's, U13f7).
const TOGGLE_LINE: f32 = 13.;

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

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A test selector on a plain element.
fn tag(d: Div, selector: impl Into<String>) -> Div {
    let selector = selector.into();
    d.debug_selector(move || selector.clone())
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

/// A checkbox (the browser's 13 px box; the accent when checked, faded
/// while disabled).
fn checkbox(id: &str, checked: bool, disabled: bool, c: &Colors) -> Stateful<Div> {
    hit(id.to_owned())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(13.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.muted) })
        .when(checked, |d| {
            d.bg(h(c.accent))
                .child(icon("Check", 10., h(step("white"))))
        })
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| d.cursor_pointer())
}

/// A checkbox's `<label>`: a click on it, outside the box, is a click on the
/// box, which keeps its own click (and stops it there), focus and Tab stop
/// (GF574).
fn label(
    of: &str,
    disabled: bool,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    hit(format!("{of}-label")).when(!disabled, |d| d.on_click(toggle))
}

/// A flag's accessible name: its `<label>`'s whole text, the title then
/// the note (page.tsx:220-229).
fn flag_name(flag: types::Flag) -> String {
    format!("{} {}", flag.title(), flag.note())
}

/// A checkbox's focus ring: the accent, or the foreground on a checked
/// box (the accent fills it, so an accent ring would not show).
fn box_ring(checked: bool, c: &Colors) -> Ring {
    Ring::from(if checked { c.foreground } else { c.accent })
}

/// A card: `rounded-lg border border-[var(--border)] bg-[var(--panel)]/40`.
fn card(c: &Colors) -> Div {
    div()
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
}

/// A scope or tab button (page.tsx:146-158, :176-188).
fn pill(id: String, label: &str, on: bool, c: &Colors) -> Stateful<Div> {
    let fg = h(c.foreground);
    hit(id)
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(14.))
        .line_height(px(20.))
        .cursor_pointer()
        .when(on, |d| d.bg(h(c.panel_2)).text_color(fg))
        .when(!on, |d| {
            d.bg(h(c.panel))
                .text_color(h(c.muted))
                .hover(move |d| d.text_color(fg))
        })
        .child(label.to_owned())
}

// ---- the page -----------------------------------------------------------------

impl Render for PermissionsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let confirm = self
            .mounted
            .as_ref()
            .and_then(|m| m.page.auto.as_ref())
            .is_some_and(|a| a.confirm_reset)
            .then(reset_spec);
        claudius_dialog::sync(&mut self.dialog, confirm, window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("permissions-screen")
            .debug_selector(|| "permissions-screen".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                if this.auto_heights.1.drag(f32::from(e.event.position.y)) {
                    cx.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, _, _, _| this.auto_heights.1.release()));
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = m.page.clone();
        let generation = m.generation;
        let width = window.viewport_size().width;
        let lg = width >= px(1024.);
        let sm = width >= px(640.);
        let mut content = div()
            .mx_auto()
            .w_full()
            .max_w(px(896.))
            .px(px(24.))
            .py(px(24.))
            .child(self.scope_row(&p, &c, cx));
        if p.shows_tabs() {
            content = content.child(self.tabs(&p, &c, cx));
        }
        content = match p.auto.as_ref().filter(|_| p.shows_auto_mode()) {
            Some(auto) => content.child(self.auto_mode(auto, &c, window, cx)),
            None => content
                .child(self.flags(&p, &c, cx))
                .child(syntax(sm, &c))
                .child(self.columns(&p, lg, &c, window, cx))
                .child(denials(&p, &c)),
        };
        let dialog = self.dialog(cx);
        // A control or field Tab focuses is scrolled into view (U22k2d1),
        // as a browser does in the TS's `overflow-y-auto` body
        // (page.tsx:142). The handle is the mount's (U21p6i): another
        // workspace's page (U21p6i1: even over the same root) is drawn in
        // the next frame with no frame off the route between, so a handle
        // kept by name would keep the last page's offset; the frames of one
        // page keep it, a new root under it included (U21p6i2).
        let body_scroll =
            scroll::area_handle(("permissions-scroll-handle", generation), window, cx);
        root.child(self.header(&p, &c, cx))
            .children(
                p.save_error
                    .clone()
                    .map(|e| save_banner("permissions-save-error", e)),
            )
            .children(
                p.rules
                    .managed_not_read
                    .clone()
                    .map(|e| save_banner("permissions-managed-not-read", e)),
            )
            .children(
                p.auto_mode_save_error
                    .clone()
                    .map(|e| save_banner("auto-mode-save-error", e)),
            )
            .child(
                div()
                    .id("permissions-scroll")
                    .debug_selector(|| "permissions-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scroll_focus_into_view(&body_scroll)
                    .child(content),
            )
            .children(dialog)
    }
}

/// `SaveErrorStrip` (page.tsx:372-383, CC 2.1.326 / CC 2.1.327): out of the
/// scroll area so a failed rule or Auto mode save is seen wherever the edit
/// was made.
fn save_banner(test_id: &'static str, e: String) -> impl IntoElement {
    let red = h(step("red-300"));
    tag(div(), test_id)
        .id(test_id)
        // page.tsx:375: `role="alert"`.
        .a11y_message(Message::Alert, Live::Assertive, e.clone())
        .flex()
        .flex_none()
        .items_start()
        .gap(px(8.))
        .border_b_1()
        .border_color(a(step("red-500"), 30.))
        .bg(a(step("red-500"), 10.))
        .px(px(16.))
        .py(px(8.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(red)
        .child(
            div()
                .mt(px(1.))
                .flex_none()
                .child(icon("AlertTriangle", 14., red)),
        )
        .child(div().min_w_0().flex_1().child(e))
}

/// The rule syntax card (page.tsx:287-300).
fn syntax(sm: bool, c: &Colors) -> Div {
    let muted = h(c.muted);
    let fg = h(c.foreground);
    let hint = |(example, note): (&str, &str)| {
        div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(
                div()
                    .font_family(fonts::MONO)
                    .text_color(fg)
                    .child(example.to_owned()),
            )
            .child(div().text_color(muted).child(note.to_owned()))
    };
    let grid = if sm {
        let (left, right): (Vec<_>, Vec<_>) = SYNTAX_HINTS
            .iter()
            .enumerate()
            .partition(|(i, _)| i % 2 == 0);
        let col = |items: Vec<(usize, &(&str, &str))>| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .children(items.into_iter().map(|(_, h)| hint(*h)))
        };
        div().flex().gap(px(4.)).child(col(left)).child(col(right))
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(SYNTAX_HINTS.iter().map(|h| hint(*h)))
    };
    tag(card(c), "permissions-syntax")
        .mb(px(24.))
        .p(px(12.))
        .text_size(px(12.))
        .line_height(px(16.))
        .child(
            div()
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(muted)
                .child(icon("Info", 14., muted))
                .child("Rule syntax"),
        )
        .child(grid)
}

/// Recent Denials (page.tsx:317-350), the newest first.
fn denials(p: &PermissionsPage, c: &Colors) -> Div {
    let muted = h(c.muted);
    let shown = p.denials_newest_first();
    let mut head = div()
        .mb(px(12.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(icon("Clock", 14., muted))
        .child("Recent Denials");
    if !shown.is_empty() {
        head = head.child(
            tag(div(), "recent-denials-count")
                .ml(px(4.))
                .opacity(0.7)
                .child(format!("({})", shown.len())),
        );
    }
    let body = if shown.is_empty() {
        tag(div(), "recent-denials-empty")
            .text_size(px(11.))
            .text_color(muted)
            .child(types::NO_DENIALS)
    } else {
        let mut list = div().flex().flex_col().gap(px(6.));
        for (i, d) in shown.into_iter().enumerate() {
            list = list.child(
                tag(div(), format!("recent-denial-entry-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("red-500"), 20.))
                    .bg(a(step("red-500"), 5.))
                    .px(px(10.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(
                        div()
                            .font_family(fonts::MONO)
                            .text_color(h(step("red-200")))
                            .child(d.tool_name.clone()),
                    )
                    .child(div().text_color(muted).child("\u{b7}"))
                    .child(div().text_color(muted).child(d.reason_type.clone()))
                    .child(
                        div()
                            .ml_auto()
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(types::denial_time(d.at, &chrono::Local)),
                    ),
            );
        }
        list
    };
    tag(card(c), "recent-denials-section")
        .mt(px(24.))
        .p(px(16.))
        .child(head)
        .child(body)
}

impl PermissionsScreen {
    fn header(&self, p: &PermissionsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let toggle_side = |side: IaScope, cx: &mut Context<Self>| {
            let on = p.ia_scope == side;
            hit(format!("permissions-scope-{}", side.label().to_lowercase()))
                // ScopeToggle.tsx:43-72: `role="radio"`, `aria-checked`,
                // named by its text.
                .pressable(Role::RadioButton, side.label(), c.accent)
                .toggle(on)
                .rounded(px(4.))
                .px(px(8.))
                .py(px(2.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(on, |d| d.bg(panel).text_color(fg).shadow_sm())
                .when(!on, |d| {
                    d.text_color(muted).hover(move |d| d.text_color(fg))
                })
                .child(side.label())
                .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_ia_scope(side), cx)))
                .a11y()
        };
        let toggle = div()
            .id("permissions-scope-toggle")
            .debug_selector(|| "permissions-scope-toggle".into())
            // ScopeToggle.tsx:32-42: `role="radiogroup"`, labelled by its
            // `sr-only` "Scope".
            .role(Role::RadioGroup)
            .aria_label("Scope")
            .ml(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel_2)
            .p(px(2.))
            // ScopeToggle.tsx:36: `text-[10px]`, on the header's line
            // (U13g5).
            .text_size(px(10.))
            .line_height(px(TOGGLE_LINE))
            .child(toggle_side(IaScope::Workspace, cx))
            .child(toggle_side(IaScope::Account, cx))
            .a11y();
        // page.tsx:118: `flex h-9 items-center gap-3 border-b px-4
        // text-xs`, its text on `text-xs`'s 16 px line (U13g5).
        div()
            .debug_selector(|| "permissions-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(panel)
            .px(px(16.))
            .text_size(px(12.))
            .line_height(px(HEADER_LINE))
            .child(
                hit("permissions-chat-link")
                    // page.tsx:119-121: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
            )
            .child(tag(div(), "permissions-dot").opacity(0.5).child("\u{b7}"))
            .child(
                tag(div(), "permissions-title")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Permissions"),
            )
            .child(toggle)
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    hit("permissions-error")
                        .ml(px(12.))
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .when(p.loading, |d| {
                d.child(
                    div()
                        .debug_selector(|| "permissions-loading".into())
                        .ml(px(12.))
                        .flex_none()
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
    }

    /// The scope buttons and the file's path (page.tsx:144-163).
    fn scope_row(&self, p: &PermissionsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut row = div().mb(px(16.)).flex().items_center().gap(px(8.));
        for &scope in p.visible_scopes() {
            row = row.child(
                pill(
                    format!("permissions-file-{}", scope.as_str()),
                    scope.label(),
                    p.scope == scope,
                    c,
                )
                // page.tsx:146-158: named by its text, its `title` (the
                // file's path) the description.
                .pressable(Role::Button, scope.label(), c.accent)
                .aria_description(scope.path())
                .tooltip(tooltip(scope.path().into()))
                .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_scope(scope), cx)))
                .a11y(),
            );
        }
        row.child(
            tag(div(), "permissions-file-path")
                .ml(px(8.))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(h(c.muted))
                .child(p.scope.path()),
        )
    }

    /// The account side's Rules / Auto mode tabs (page.tsx:168-191).
    fn tabs(&self, p: &PermissionsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut row = div().mb(px(16.)).flex().items_center().gap(px(8.));
        for tab in Tab::ALL {
            row = row.child(
                pill(
                    format!("permissions-tab-{}", tab.id()),
                    tab.label(),
                    p.tab == tab,
                    c,
                )
                // page.tsx:176-188: plain buttons (the TS gives them no
                // tab role or pressed state).
                .pressable(Role::Button, tab.label(), c.accent)
                .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_tab(tab), cx)))
                .a11y(),
            );
        }
        row
    }

    /// The working-directory toggles and "Deny instead of prompting"
    /// (page.tsx:205-285).
    fn flags(&self, p: &PermissionsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let mut box_ = card(c)
            .mb(px(16.))
            .p(px(12.))
            .text_size(px(12.))
            .line_height(px(16.));
        for (i, flag) in p.flags().into_iter().enumerate() {
            let on = p.flag(flag);
            let disabled = p.loading;
            box_ = box_.child(
                label(
                    flag.id(),
                    disabled,
                    cx.listener(move |this, _, _, cx| this.act(|p| p.set_flag(flag, !on), cx)),
                )
                .when(i > 0, |d| d.mt(px(12.)))
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    checkbox(flag.id(), on, disabled, c)
                        .mt(px(2.))
                        // page.tsx:206-230, :235-256, :261-283: a
                        // checkbox in a `<label>`, named by the label's
                        // whole text; `disabled={loading}` (no tab stop).
                        .toggle(on)
                        .clickable_or_disabled(
                            disabled,
                            Role::CheckBox,
                            flag_name(flag),
                            box_ring(on, c),
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.act(|p| p.set_flag(flag, !on), cx)
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(h(c.foreground))
                                .child(flag.title()),
                        )
                        .child(
                            div()
                                .mt(px(2.))
                                .text_size(px(10.))
                                .line_height(px(14.))
                                .text_color(muted)
                                .child(flag.note()),
                        ),
                ),
            );
        }
        box_
    }

    /// The three `RuleColumn`s (page.tsx:302-314).
    fn columns(
        &self,
        p: &PermissionsPage,
        lg: bool,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut grid = div().flex().gap(px(16.)).when(!lg, |d| d.flex_col());
        for (i, kind) in RuleKind::ALL.into_iter().enumerate() {
            let input = self.inputs.as_ref().map(|inp| inp.rules[i].clone());
            grid = grid.child(self.column(p, kind, input, lg, c, window, cx));
        }
        grid
    }

    #[allow(clippy::too_many_arguments)]
    fn column(
        &self,
        p: &PermissionsPage,
        kind: RuleKind,
        input: Option<Entity<InputState>>,
        lg: bool,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let k = kind.as_str();
        let palette = kind.palette();
        let tone_text = step(&format!("{palette}-200"));
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let amber = h(step("amber-400"));
        let accent = c.accent;
        let rules = p.list(kind);
        let allow = kind == RuleKind::Allow;
        let head = tag(div(), format!("permissions-column-head-{k}"))
            .border_b_1()
            .border_color(a(tone_text, 30.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .child(tracked(kind.label().to_uppercase(), TRACKING_WIDE))
            .child(
                div()
                    .ml(px(4.))
                    .opacity(0.7)
                    .child(tracked(format!("({})", rules.len()), TRACKING_WIDE)),
            );
        let mut body = div().flex().flex_col().gap(px(6.)).p(px(12.));
        if rules.is_empty() {
            body = body.child(
                tag(div(), format!("permissions-empty-{k}"))
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(types::NO_RULES),
            );
        }
        // Which of a rule's copies the one at `i` is.
        let same = |i: usize, r: &str| rules[..i].iter().filter(|other| *other == r).count();
        for (i, r) in rules.iter().enumerate() {
            let lints = RuleLints::of(r, allow);
            let value = r.clone();
            let mut row = tag(div(), format!("permission-rule-{k}-{i}"))
                .group("permission-rule")
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel_2, 60.))
                .px(px(8.))
                .py(px(4.));
            if let Some(reason) =
                permission_rule_refusal_message(&validate_permission_rule(r, kind))
            {
                row = row.child(
                    hit(format!("permission-rule-skipped-icon-{k}-{i}"))
                        .flex_none()
                        .tooltip(tooltip(format!(
                            "Claude Code skips this rule at start: {reason}"
                        )))
                        .child(icon("XCircle", 12., h(step("red-400")))),
                );
            }
            for (sel, title) in lints.icons() {
                row = row.child(
                    hit(format!("{sel}-{k}-{i}"))
                        .flex_none()
                        .tooltip(tooltip(title))
                        .child(icon("AlertTriangle", 12., amber)),
                );
            }
            row = row
                .child(
                    tag(div(), format!("permission-rule-text-{k}-{i}"))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(fg)
                        .child(selectable_line(
                            SharedString::from(format!("permission-rule-text-{k}-{i}")),
                            r.clone(),
                        )),
                )
                .child(
                    // Named by its rule (`key={r}`, page.tsx:627), so that a
                    // press or the focus stays with it.
                    tag(div(), format!("permission-rule-remove-{k}-{i}"))
                        .id(ElementId::Name(
                            format!("permission-rule-remove-{k}-{}-{r}", same(i, r)).into(),
                        ))
                        // page.tsx:628-634: an icon button, named by its
                        // `title`. It hides until the row is hovered; a
                        // keyboard focus shows it too.
                        .pressable(Role::Button, "Remove", c.accent)
                        .focus_visible(move |s| Ring::from(accent).style(s).opacity(1.))
                        .flex_none()
                        .rounded(px(4.))
                        .p(px(2.))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover("permission-rule", |s| s.opacity(1.))
                        .hover(|s| s.bg(h(c.panel)))
                        .tooltip(tooltip("Remove".into()))
                        .child(icon("X", 12., muted))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let value = value.clone();
                            this.act(move |p| p.remove(kind, &value), cx)
                        }))
                        .a11y(),
                );
            body = body.child(row);
        }
        let can = p.can_submit(kind);
        let invalid = p.refusal(kind).is_some();
        let input_focused = input
            .as_ref()
            .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
        let field = div()
            .id(ElementId::Name(format!("permission-rule-input-{k}").into()))
            .debug_selector(move || format!("permission-rule-input-{k}"))
            .when(invalid, |d| d.role(Role::Group))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .h(px(26.))
            .rounded(px(6.))
            .border_1()
            .border_color(focus_accent_60(c, input_focused))
            .bg(h(c.panel_2))
            .font_family(fonts::MONO)
            .when_some(input, |d, i| {
                // `px-2 py-1 font-mono text-xs` (page.tsx:700): the input's
                // own padding is the `px-2`, its line the `text-xs` (U21p13n).
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextBox::XS.mono().bare(Input::new(&i)).px(px(8.))),
                )
            })
            .a11y_invalid(invalid.then_some(Invalid::True));
        let white = h(step("white"));
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .pt(px(4.))
                // (Tab's focus scrolls the field's frame into view, U22k2d1.)
                .child(scroll::field(field))
                .child(
                    hit(format!("permission-rule-add-{k}"))
                        .flex_none()
                        .rounded(px(6.))
                        .bg(h(c.accent))
                        .p(px(4.))
                        .when(can, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
                        .when(!can, |d| d.opacity(0.4))
                        .child(icon("Plus", 14., white))
                        // page.tsx:652-658: the submit button holds an icon
                        // and has no `aria-label`, text or `title`, so no
                        // name (mirrored); `disabled` for a blank draft. The
                        // ring is the foreground's: the accent's would not
                        // show on the accent button.
                        .clickable_or_disabled(
                            !can,
                            Role::Button,
                            "",
                            c.foreground,
                            cx.listener(move |this, _, _, cx| this.act(|p| p.submit(kind), cx)),
                        ),
                ),
        );
        if let Some(refusal) = p.refusal(kind) {
            let red_300 = h(step("red-300"));
            let mut text = format!(
                "Not added \u{2014} Claude Code would skip this rule at the next start: {}.",
                refusal.error
            );
            if let Some(s) = &refusal.suggestion {
                text.push(' ');
                text.push_str(s);
                text.push('.');
            }
            let sel = format!("permission-rule-refused-{k}");
            body = body.child(
                tag(div(), sel.clone())
                    .id(ElementId::Name(sel.into()))
                    .a11y_message(Message::Alert, Live::Assertive, text.clone())
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(red_300)
                    .child(
                        div()
                            .mt(px(1.))
                            .flex_none()
                            .child(icon("XCircle", 12., red_300)),
                    )
                    .child(div().flex_1().min_w_0().child(text)),
            );
        }
        let draft = p.draft(kind);
        let trimmed = claudius_agent::js::trim(draft);
        let draft_would_be_skipped =
            !trimmed.is_empty() && !validate_permission_rule(trimmed, kind).is_valid();
        for (sel, pieces) in RuleLints::of(draft, allow).warnings(draft_would_be_skipped) {
            let parts: Vec<(&str, bool, Hsla)> = pieces
                .iter()
                .map(|(t, code)| (t.as_str(), *code, amber))
                .collect();
            body = body.child(
                tag(div(), format!("{sel}-{k}"))
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(amber)
                    .child(
                        div()
                            .mt(px(1.))
                            .flex_none()
                            .child(icon("AlertTriangle", 12., amber)),
                    )
                    .child(div().flex_1().min_w_0().child(runs(&parts))),
            );
        }
        tag(div(), format!("permissions-column-{k}"))
            .when(lg, |d| d.flex_1().min_w_0())
            .rounded(px(8.))
            .border_1()
            .border_color(a(step(&format!("{palette}-500")), 30.))
            .bg(a(step(&format!("{palette}-500")), 5.))
            .text_color(h(tone_text))
            .child(head)
            .child(body)
    }

    /// `AutoModeTab` (page.tsx:369-455).
    fn auto_mode(
        &self,
        auto: &AutoMode,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let has = auto.has_config();
        let reset_title = if has {
            "Restore the default auto-mode configuration"
        } else {
            "Already at defaults"
        };
        let reset = hit("auto-mode-reset")
            .ml_auto()
            .flex_none()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .px(px(8.))
            .py(px(2.))
            .text_size(px(11.))
            .font_weight(FontWeight::NORMAL)
            .text_color(muted)
            .when(has, |d| d.cursor_pointer().hover(move |d| d.text_color(fg)))
            .when(!has, |d| d.opacity(0.4))
            .tooltip(tooltip(reset_title.into()))
            .child("Reset to defaults")
            // page.tsx:382-397: named by its text, its `title` the
            // description; `disabled={!hasConfig}` (no tab stop).
            .aria_description(reset_title)
            .clickable_or_disabled(
                !has,
                Role::Button,
                "Reset to defaults",
                c.accent,
                cx.listener(|this, _, _, cx| this.act(|p| p.ask_reset(), cx)),
            );
        let mut intro: Vec<(&str, bool, Hsla)> = vec![
            (types::AUTO_MODE_INTRO, false, muted),
            ("~/.claude/settings.json", true, fg),
            (".", false, muted),
        ];
        if auto.loading {
            intro.push(("  loading\u{2026}", false, muted));
        }
        let error = auto.error.clone().map(|e| format!("  {e}"));
        if let Some(e) = &error {
            intro.push((e.as_str(), false, h(step("red-400"))));
        }
        let head = tag(card(c), "auto-mode-card")
            .p(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(muted)
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(icon("Info", 14., fg))
                    .child(types::AUTO_MODE_TITLE)
                    .child(reset),
            )
            .child(div().child(runs(&intro)));
        let classify = types::classify_all_shell(&auto.config);
        let classify_row = tag(card(c), "auto-mode-classify-all-shell-row").child(
            label(
                "auto-mode-classify-all-shell",
                false,
                cx.listener(move |this, _, _, cx| {
                    this.act(|p| p.set_classify_all_shell(!classify), cx)
                }),
            )
            .flex()
            .items_start()
            .gap(px(8.))
            .p(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                checkbox("auto-mode-classify-all-shell", classify, false, c)
                    .mt(px(2.))
                    // page.tsx:407-424: named by its `<label>`'s whole text.
                    .pressable(
                        Role::CheckBox,
                        format!(
                            "{} {}",
                            types::CLASSIFY_ALL_SHELL_TITLE,
                            types::CLASSIFY_ALL_SHELL_NOTE
                        ),
                        box_ring(classify, c),
                    )
                    .toggle(classify)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.act(|p| p.set_classify_all_shell(!classify), cx)
                    }))
                    .a11y(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(types::CLASSIFY_ALL_SHELL_TITLE),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(muted)
                            .child(types::CLASSIFY_ALL_SHELL_NOTE),
                    ),
            ),
        );
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head)
            .child(classify_row);
        for s in Section::ALL {
            col = col.child(self.section(auto, s, c, window, cx));
        }
        col
    }

    /// `AutoModeSection` (page.tsx:473-527).
    fn section(
        &self,
        auto: &AutoMode,
        s: Section,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let keep = auto.keep_defaults(s);
        let area = self
            .inputs
            .as_ref()
            .and_then(|i| i.sections.as_ref())
            .filter(|(g, _)| *g == auto.generation)
            .map(|(_, a)| a[s.index()].clone());
        let id = s.id();
        let ix = s.index();
        let area_focused = area
            .as_ref()
            .is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window));
        card(c)
            .p(px(12.))
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.foreground))
                            .child(tracked(s.title().to_uppercase(), TRACKING_WIDE)),
                    )
                    .child(
                        label(
                            &format!("auto-mode-{id}-keep-defaults"),
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.act(|p| p.set_keep_defaults(s, !keep), cx)
                            }),
                        )
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(
                            checkbox(&format!("auto-mode-{id}-keep-defaults"), keep, false, c)
                                // page.tsx:505-513: named by its
                                // `<label>`'s text.
                                .pressable(Role::CheckBox, "Keep built-in rules", box_ring(keep, c))
                                .toggle(keep)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.act(|p| p.set_keep_defaults(s, !keep), cx)
                                }))
                                .a11y(),
                        )
                        .child("Keep built-in rules"),
                    ),
            )
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(muted)
                    .child(s.description()),
            )
            .child(scroll::field(
                // Tab and Shift-Tab leave the field, as the `<textarea>`
                // (page.tsx:516, U22i1); Tab's focus scrolls its frame into
                // view (U22k2d1).
                tab_leaves(tag(div(), format!("auto-mode-{id}")))
                    .relative()
                    .w_full()
                    .h(px(self.auto_area_height(ix)))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(focus_accent_60(c, area_focused))
                    .bg(h(c.panel_2))
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .line_height(px(16.5))
                    .text_color(h(c.foreground))
                    .child(match area {
                        // `Small`: the editor's own 8 px side padding
                        // (`px-2`).
                        Some(t) => Textarea::new(&t)
                            .appearance(false)
                            .small()
                            .h_full()
                            .text_size(px(11.))
                            .line_height(px(16.5))
                            .into_any_element(),
                        None => div()
                            .px(px(8.))
                            .py(px(6.))
                            .child(auto.section(s).draft.clone())
                            .into_any_element(),
                    })
                    .child(
                        resize::resizer(format!("auto-mode-{id}-resize")).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, _| {
                                this.press_resizer(ix, f32::from(e.position.y))
                            }),
                        ),
                    ),
            ))
    }

    /// The reset `confirm()` (page.tsx:386-390), `claudius-dialog`'s.
    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            let ok = answer.ok();
            this.act(|p| p.answer_reset(ok), cx)
        }))
    }
}

/// `border-[var(--border)] focus:border-[var(--accent)]/60` (page.tsx:523, 650).
fn focus_accent_60(c: &Colors, focused: bool) -> Hsla {
    if focused {
        a(c.accent, 60.)
    } else {
        h(c.border)
    }
}

/// The reset `confirm()` as the shared dialog, with the page's own ids.
fn reset_spec() -> Spec {
    Spec::confirm(
        types::RESET_CONFIRM,
        Ids {
            backdrop: "permissions-dialog".into(),
            card: "auto-mode-reset-confirm".into(),
            message: "auto-mode-reset-confirm-message".into(),
            input: "auto-mode-reset-confirm-input".into(),
            cancel: "auto-mode-reset-cancel".into(),
            ok: "auto-mode-reset-ok".into(),
        },
    )
}
