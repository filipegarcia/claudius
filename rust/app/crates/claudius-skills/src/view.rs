//! [`SkillsScreen`]: the Skills page on screen over a [`SkillsData`]. The
//! host keeps one and tells it the workspace and its root whenever the
//! route shows the page ([`SkillsScreen::sync`]: `None` unmounts it, as
//! leaving the route does, so coming back reads everything again; another
//! workspace mounts a new page, even over the same root; the same
//! workspace over a new root keeps its page and runs its `[cwd]` effects
//! again, U21p6i4); the page's rules are [`SkillsPage`]'s, and this
//! carries out its [`Out`]s and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - `prompt()`, `alert()` and `confirm()` are `claudius-dialog`'s dialog
//!   over the page (the browser's keys: Escape, Enter, Tab, `my-skill`
//!   starts selected);
//! - the row's description is cut at two lines (`line-clamp-2`) by GPUI's
//!   own line clamp;
//! - the textarea is gpui-kit's plain `Textarea` (no spell check either
//!   way);
//! - the header's ScopeToggle is on a 13 px line where the browser's is
//!   13.33 (U13c3, [`TOGGLE_LINE`]): GPUI snaps a line to the device
//!   pixel, and 13 draws Chromium's edges at 2x and 1x.

use std::collections::HashMap;
use std::sync::Arc;

use claudius_a11y::{
    A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role, scroll, tab_leaves,
};
use claudius_gpui_theme::clamp::clamped_text;
use claudius_gpui_theme::part::Part;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription, Window, div, px,
};

use claudius_dialog::{Answer, Ids, PageDialog, Spec};

use crate::data::SkillsData;
use crate::page::{Dialog, Out, SkillsPage};
use crate::types::{
    self, IaScope, NOT_OFFERED_BADGE, PICK_A_SKILL, ScopeFiles, SkillFile, SkillScope,
};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum SkillsEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
}

/// What the route shows: the workspace in its URL, and that workspace's
/// `rootPath` (`useActiveCwd`, the cwd the page reads). The workspace keys
/// the page; a new root under it runs the page's `[cwd]` code again
/// (U21p6i4).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: String,
}

struct Mounted {
    /// The workspace the page was mounted for. Its root is the page's
    /// `cwd`, which follows the workspace's (U21p6i4).
    workspace: String,
    page: SkillsPage,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// The search field, the editor's textarea and the open dialog.
struct Inputs {
    search: Entity<InputState>,
    editor: Option<(u64, Entity<TextareaState>)>,
    dialog: Option<PageDialog>,
    _subscriptions: Vec<Subscription>,
    editor_subscription: Option<Subscription>,
}

/// See the module docs.
pub struct SkillsScreen {
    data: Arc<dyn SkillsData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    /// The pages left with unsaved text, by workspace (GF375).
    kept: HashMap<String, SkillsPage>,
    generation: u64,
    /// The list at the left.
    aside: Part<SkillsScreen>,
    inputs: Option<Inputs>,
}

impl EventEmitter<SkillsEvent> for SkillsScreen {}

impl SkillsScreen {
    pub fn new(data: Arc<dyn SkillsData>, cx: &mut Context<Self>) -> Self {
        SkillsScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            kept: HashMap::new(),
            generation: 0,
            aside: Part::new(Self::draw_aside, cx),
            inputs: None,
        }
    }

    /// The route's workspace and its root (`None` off the page): mounts the
    /// page for a new workspace, unmounts it off the route; the same
    /// workspace again keeps the page.
    ///
    /// A mount is a new page, as the browser's: another workspace's page
    /// is a new document in the TS (`select`, useWorkspaces.ts:157-181),
    /// even when the two share a root, which `createWorkspace` allows
    /// (workspaces-store.ts:385-413); and coming back to the route is a new
    /// React page.
    ///
    /// The same workspace over a new root (another client's save, another
    /// window's move) keeps the page, as the TS's stays mounted once
    /// `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136;
    /// `WorkspaceIdGuard` keeps a known id's children,
    /// WorkspaceRedirects.tsx:150-152, :183): only its `[cwd]` effects run
    /// again ([`SkillsPage::set_cwd`], U21p6i4).
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.changed(cx);
        }
        match route {
            None => {
                if self.unmount() {
                    self.inputs = None;
                    self.changed(cx);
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
                        self.changed(cx);
                    }
                    return;
                }
                self.unmount();
                self.generation += 1;
                let (page, outs) = match self.kept.remove(&route.workspace) {
                    Some(mut page) => {
                        let outs = page.resume(&route.cwd);
                        (page, outs)
                    }
                    None => SkillsPage::mount(&route.cwd),
                };
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page,
                    generation: self.generation,
                });
                self.inputs = None;
                self.run(outs, cx);
                self.changed(cx);
            }
        }
    }

    /// The page goes; one with unsaved text is kept. Whether there was one.
    fn unmount(&mut self) -> bool {
        let Some(m) = self.mounted.take() else {
            return false;
        };
        if m.page.unsaved().is_some() {
            self.kept.insert(m.workspace, m.page);
        }
        true
    }

    /// What has unsaved text, on the page shown and on those left.
    pub fn unsaved(&self) -> Vec<String> {
        let pages = self.page().into_iter().chain(self.kept.values());
        let names = pages.filter_map(SkillsPage::unsaved);
        names.map(str::to_owned).collect()
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&SkillsPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut SkillsPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        self.changed(cx);
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut SkillsScreen,
            generation: u64,
            cx: &mut Context<SkillsScreen>,
            f: impl FnOnce(&mut SkillsPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::List {
                    cwd,
                    ia_scope,
                    after,
                } => {
                    let fut = data.list(&cwd);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.list_settled(&cwd, ia_scope, reply, after)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Put {
                    put,
                    scope,
                    cwd,
                    name,
                    raw,
                } => {
                    let fut = data.put(scope, &cwd, &name, &raw);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.put_settled(put, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Delete { scope, cwd, name } => {
                    let fut = data.delete(scope, &cwd, &name);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.delete_settled(scope, &name, reply)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Navigate(url) => cx.emit(SkillsEvent::Navigate(url)),
            }
        }
    }

    /// Types into the search field.
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let text = text.to_owned();
            i.search
                .update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        }
        let text = text.to_owned();
        self.act(
            |p| {
                p.set_query(&text);
                Vec::new()
            },
            cx,
        );
    }

    /// Types `text` over the editor's draft (as the user would).
    pub fn edit(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some((_, e)) = self.inputs.as_ref().and_then(|i| i.editor.as_ref()) {
            let text = text.to_owned();
            e.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let text = text.to_owned();
        self.act(
            |p| {
                p.edit(&text);
                Vec::new()
            },
            cx,
        );
    }

    /// Types into the create prompt's field.
    pub fn fill_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(d) = self.inputs.as_ref().and_then(|i| i.dialog.as_ref()) {
            d.set_text(text, window, cx);
        }
        self.changed(cx);
    }

    /// The create prompt's OK: its field's text.
    pub fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let text = self
            .inputs
            .as_ref()
            .and_then(|i| i.dialog.as_ref())
            .and_then(|d| d.text(cx))
            .unwrap_or_default();
        self.act(|p| p.answer_create(Some(&text)), cx);
    }

    /// The text fields, made on the first frame; the textarea follows the
    /// open editor and the dialog the page's pending one.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted.is_none() {
            self.inputs = None;
            return;
        }
        if self.inputs.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search skills"));
            let sub = cx.subscribe(&search, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    this.act(
                        |p| {
                            p.set_query(&text);
                            Vec::new()
                        },
                        cx,
                    );
                }
            });
            self.inputs = Some(Inputs {
                search,
                editor: None,
                dialog: None,
                _subscriptions: vec![sub],
                editor_subscription: None,
            });
        }
        let editor = self
            .page()
            .and_then(|p| p.editor.as_ref())
            .map(|e| (e.generation, e.draft.clone()));
        let dialog = self.page().and_then(|p| dialog_spec(p.dialog.as_ref()?));
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        match editor {
            None => {
                inputs.editor = None;
                inputs.editor_subscription = None;
            }
            Some((generation, draft)) => {
                if inputs.editor.as_ref().map(|(g, _)| *g) != Some(generation) {
                    // `spellCheck={false}` (skills/page.tsx:462).
                    let e = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .default_value(draft)
                            .spellcheck(false)
                    });
                    let sub = cx.subscribe(&e, |this: &mut Self, input, ev: &InputEvent, cx| {
                        if let InputEvent::Change = ev {
                            let text = input.read(cx).value().to_string();
                            this.act(
                                |p| {
                                    p.edit(&text);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    });
                    inputs.editor = Some((generation, e));
                    inputs.editor_subscription = Some(sub);
                }
            }
        }
        claudius_dialog::sync(&mut inputs.dialog, dialog, window, cx);
    }
}

/// The page's `prompt()` / `alert()` / `confirm()` as the shared dialog,
/// with the ids the page's own dialog had.
fn dialog_spec(d: &Dialog) -> Option<Spec> {
    Some(match d {
        Dialog::Create { .. } => Spec::prompt(
            types::CREATE_PROMPT,
            types::CREATE_DEFAULT,
            Ids::page("skills", "prompt"),
        ),
        Dialog::Alert { message } => Spec::alert(message.clone(), Ids::page("skills", "alert")),
        Dialog::Delete { message, .. } | Dialog::Discard { message, .. } => {
            Spec::confirm(message.clone(), Ids::page("skills", "confirm"))
        }
    })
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

/// The header's `text-xs` line (page.tsx:222, U13c3): Chat, the `·`, the
/// title, the count, "loading…" and the error on 16 px, 9.5 px down the 36
/// px header; Refresh (`border px-2 py-0.5`) 22 px, 6.5 down.
const HEADER_LINE: f32 = 16.;
/// The header's ScopeToggle line (ScopeToggle.tsx:36, U13c3). Its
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
fn tag(d: Div, selector: String) -> Div {
    d.debug_selector(move || selector.clone())
}

/// A row's selector part: `<scope>-<folder name>`.
fn key(scope: SkillScope, name: &str) -> String {
    format!("{}-{name}", scope.as_str())
}

/// `NotOfferedBadge` (page.tsx:28).
fn not_offered_badge(selector: String) -> Stateful<Div> {
    let amber = step("amber-300");
    hit(selector)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .whitespace_nowrap()
        .rounded(px(6.))
        .border_1()
        .border_color(a(step("amber-500"), 30.))
        .bg(a(step("amber-500"), 10.))
        .px(px(4.))
        .py(px(2.))
        .font_family(fonts::SANS)
        .text_size(px(9.))
        .text_color(h(amber))
        .tooltip(tooltip(types::not_offered_title()))
        .child(icon("EyeOff", 10., h(amber)))
        .child(NOT_OFFERED_BADGE)
}

/// `IgnoredMdName` (page.tsx:42): ` · name: ~~shown~~ ignored`.
fn ignored_md_name(name: &str, selector: String) -> Stateful<Div> {
    // Its pieces wrap onto the next line as the inline spans do.
    hit(selector)
        .flex()
        .flex_wrap()
        .min_w_0()
        .text_color(h(step("amber-300")))
        .tooltip(tooltip(types::ignored_name_title()))
        .child("\u{a0}\u{b7} name:\u{a0}")
        .child(
            div()
                .line_through()
                .opacity(0.7)
                .child(types::ignored_name_shown(name)),
        )
        .child("\u{a0}ignored")
}

/// A row button's name: its text content in the DOM's order (page.tsx:318-362):
/// the name line (the folder name, ` · <SKILL.md name>`, ` · name: <ignored>
/// ignored`), the not-offered badge, the description, the first five tools
/// and `+N`.
fn row_name(f: &SkillFile) -> String {
    let mut line = types::visualized(&f.name);
    if let Some(md) = f.shown_md_name() {
        line.push_str(&format!(" \u{b7} {md}"));
    }
    if let Some(ignored) = f.ignored_md_name() {
        line.push_str(&format!(
            " \u{b7} name: {} ignored",
            types::ignored_name_shown(&ignored)
        ));
    }
    let mut said = vec![line];
    if f.not_offered {
        said.push(NOT_OFFERED_BADGE.to_owned());
    }
    said.extend(f.description());
    let tools = f.tools();
    said.extend(tools.iter().take(5).cloned());
    if tools.len() > 5 {
        said.push(format!("+{}", tools.len() - 5));
    }
    said.join(" ")
}

// ---- the page -----------------------------------------------------------------

impl Render for SkillsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("skills-screen")
            .debug_selector(|| "skills-screen".into())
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
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let header = self.header(p, &c, cx);
        let aside = StyleRefinement::default().flex_none().w(px(288.)).h_full();
        let aside = self.aside.sized(aside);
        let right = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.editor(p, &c, cx));
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(aside)
            .child(right);
        let dialog = self.dialog(cx);
        root.child(header).child(body).children(dialog)
    }
}

impl SkillsScreen {
    /// The page and its list changed.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.aside.changed(cx);
        cx.notify();
    }

    fn draw_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = Colors::of(self.theme);
        let Some(m) = &self.mounted else {
            return div().into_any_element();
        };
        let p = &m.page;
        let mut aside = div()
            .id("skills-aside")
            .debug_selector(|| "skills-aside".into())
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 60.))
            // A row Tab focuses is scrolled into view (U22k2a), as a
            // browser does in the TS's `overflow-auto` aside.
            .scroll_focus_into_view(&scroll::area_handle("skills-aside-scroll", window, cx));
        for scope in p.visible_scopes() {
            aside = aside.child(self.scope_section(p, scope, &c, cx));
        }
        aside.into_any_element()
    }

    fn header(&self, p: &SkillsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let toggle_side = |side: IaScope, cx: &mut Context<Self>| {
            let on = p.ia_scope == side;
            hit(format!("skills-scope-{}", side.label().to_lowercase()))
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
                // ScopeToggle.tsx:46-73: `role="radio"` with `aria-checked`,
                // named by its text.
                .pressable(Role::RadioButton, side.label(), c.accent)
                .toggle(on)
                .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_ia_scope(side), cx)))
                .a11y()
        };
        // ScopeToggle.tsx:35-44: a `radiogroup` labelled by its sr-only
        // "Scope".
        let toggle = div()
            .id("skills-scope-toggle")
            .role(Role::RadioGroup)
            .aria_label("Scope")
            .debug_selector(|| "skills-scope-toggle".into())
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
            // (U13c3).
            .text_size(px(10.))
            .line_height(px(TOGGLE_LINE))
            .child(toggle_side(IaScope::Workspace, cx))
            .child(toggle_side(IaScope::Account, cx))
            .a11y();
        let search = self.inputs.as_ref().map(|i| i.search.clone());
        let query_set = !p.query.is_empty();
        let search_box = div().flex_1().min_w_0().px(px(12.)).child(
            div()
                .debug_selector(|| "skills-search".into())
                .relative()
                .mx_auto()
                .max_w(px(448.))
                .w_full()
                .flex()
                .items_center()
                .h(px(26.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(panel_2)
                .pl(px(32.))
                .pr(px(28.))
                // `absolute left-2.5 top-1/2 -translate-y-1/2` on the box's
                // wrapper: 10 px from the box's outer edge, 6 down. This box
                // draws the border, and an absolute child's insets start
                // inside it (U21p13n3).
                .child(
                    div()
                        .debug_selector(|| "skills-search-icon".into())
                        .absolute()
                        .left(px(9.))
                        .top(px(5.))
                        .child(icon("Search", 14., muted)),
                )
                .when_some(search, |d, s| {
                    d.child(
                        // The box's `pl-8 pr-7`, its `text-xs` line (U21p13n).
                        div().flex_1().min_w_0().child(
                            TextBox::XS.bare(
                                Input::new(&s)
                                    // page.tsx:238: `aria-label`.
                                    .aria_label("Search skills"),
                            ),
                        ),
                    )
                })
                .when(query_set, |d| {
                    d.child(
                        hit("skills-search-clear")
                            .absolute()
                            // `absolute right-1.5 top-1/2 -translate-y-1/2`: 6 px
                            // from the box's outer edge, 3 down, inside its
                            // 1 px border (U21p13n3).
                            .right(px(5.))
                            .top(px(2.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .tooltip(tooltip("Clear search".into()))
                            .child(icon("X", 12., muted))
                            // page.tsx:242-250: `aria-label` (its `title` is
                            // the same text).
                            .pressable(Role::Button, "Clear search", c.accent)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.search("", window, cx)),
                            )
                            .a11y(),
                    )
                }),
        );
        // page.tsx:222: `flex h-9 items-center gap-3 border-b px-4
        // text-xs`, its text on `text-xs`'s 16 px line (U13c3).
        div()
            .debug_selector(|| "skills-header".into())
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
                hit("skills-chat-link")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    // page.tsx:222: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
            )
            .child(tag(div(), "skills-dot".into()).opacity(0.5).child("\u{b7}"))
            .child(icon("Sparkles", 14., muted))
            .child(
                // page.tsx:227 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("skills-title")
                    .debug_selector(|| "skills-title".into())
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Skills")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Skills")
                    .a11y(),
            )
            .child(toggle)
            .child(
                div()
                    .debug_selector(|| "skills-count".into())
                    .flex_none()
                    .text_color(muted)
                    .child(format!("({})", p.total_files())),
            )
            .when(p.loading, |d| {
                d.child(
                    div()
                        .debug_selector(|| "skills-loading".into())
                        .flex_none()
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    hit("skills-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(search_box)
            .child(
                hit("skills-refresh")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel_2)
                    .px(px(8.))
                    .py(px(2.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel))
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    // page.tsx:255-260.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(SkillsPage::refresh, cx)))
                    .a11y(),
            )
    }

    fn scope_section(
        &self,
        p: &SkillsPage,
        scope: &ScopeFiles,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let s = scope.scope;
        let shown = p.shown(scope);
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.))
            .child(div().font_weight(FontWeight::MEDIUM).child(s.label()))
            .child(
                tag(div(), format!("skills-scope-count-{}", s.as_str()))
                    .text_color(muted)
                    .child(format!("({})", scope.files.len())),
            )
            .child(div().flex_1())
            .child(
                hit(format!("skills-new-{}", s.as_str()))
                    .rounded(px(4.))
                    .p(px(2.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2))
                    .tooltip(tooltip("New skill".into()))
                    .child(icon("FilePlus", 14., muted))
                    // page.tsx:281-287: an icon button, named by its `title`.
                    .pressable(Role::Button, "New skill", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.act(
                            |p| {
                                p.start_create(s);
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            );
        let mut list = div().flex().flex_col();
        if shown.is_empty() {
            list = list.child(
                tag(div(), format!("skills-empty-{}", s.as_str()))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .italic()
                    .text_color(muted)
                    .child(p.empty_line()),
            );
        } else {
            for f in shown {
                list = list.child(self.row(p, f, c, cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .child(head)
            .child(list)
    }

    fn row(
        &self,
        p: &SkillsPage,
        f: &SkillFile,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> A11yExtra<Stateful<Div>> {
        claudius_a11y::rows::count(1);
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let k = key(f.scope, &f.name);
        let active = p.is_active(f);
        let md = f.shown_md_name();
        let ignored = f.ignored_md_name();
        let tools = f.tools();
        let mut name_line = div()
            .flex()
            .flex_wrap()
            .font_family(fonts::MONO)
            .text_size(px(12.))
            // A long name wraps in the column (GF907).
            .child(
                tag(div(), format!("skill-row-name-{k}"))
                    .min_w_0()
                    .child(types::visualized(&f.name)),
            );
        if let Some(md) = md {
            name_line = name_line.child(
                hit(format!("skill-md-name-{k}"))
                    .min_w_0()
                    .text_color(muted)
                    .tooltip(tooltip(types::MD_NAME_TITLE.into()))
                    .child(format!("\u{a0}\u{b7} {md}")),
            );
        }
        if let Some(ignored) = ignored {
            name_line = name_line.child(ignored_md_name(
                &ignored,
                format!("skill-md-name-ignored-{k}"),
            ));
        }
        let said = row_name(f);
        let (scope, name) = (f.scope, f.name.clone());
        hit(format!("skill-row-{k}"))
            .flex()
            .flex_col()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .cursor_pointer()
            .hover(move |d| d.bg(panel_2))
            .when(active, |d| d.bg(panel_2))
            .child(name_line)
            .when(f.not_offered, |d| {
                d.child(
                    div()
                        .mt(px(4.))
                        .flex()
                        .child(not_offered_badge(format!("skill-row-not-offered-{k}"))),
                )
            })
            .when_some(f.description(), |d, desc| {
                d.child(
                    div()
                        .mt(px(2.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(muted)
                        // `line-clamp-2` (skills/page.tsx:342): two lines,
                        // the second ending in "…" when there is more
                        // (Chromium's last line).
                        .child(clamped_text(desc, 2)),
                )
            })
            .when(!tools.is_empty(), |d| {
                let mut chips = div().mt(px(4.)).flex().flex_wrap().gap(px(4.));
                for t in tools.iter().take(5) {
                    chips = chips.child(
                        div()
                            .rounded(px(6.))
                            .bg(a(c.panel, 60.))
                            .px(px(4.))
                            .py(px(2.))
                            .font_family(fonts::MONO)
                            .text_size(px(9.))
                            .text_color(muted)
                            .child(t.clone()),
                    );
                }
                if tools.len() > 5 {
                    chips = chips.child(
                        tag(div(), format!("skill-row-more-tools-{k}"))
                            .text_size(px(9.))
                            .text_color(muted)
                            .child(format!("+{}", tools.len() - 5)),
                    );
                }
                d.child(chips)
            })
            // page.tsx:308-317: a `<button>` named by its text; the TS
            // marks the open one with a class only.
            .pressable(Role::Button, said, c.accent)
            .on_click(cx.listener(move |this, _, _, cx| {
                let name = name.clone();
                this.act(
                    move |p| {
                        p.select(scope, &name);
                        Vec::new()
                    },
                    cx,
                )
            }))
            .a11y()
    }

    /// The right pane: `SkillEditor` (page.tsx:399), or the empty line.
    fn editor(&self, p: &SkillsPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let muted = h(c.muted);
        let (Some(e), Some(file)) = (p.editor.as_ref(), p.active_file()) else {
            return div()
                .debug_selector(|| "skills-pick".into())
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_size(px(14.))
                .text_color(muted)
                .child(PICK_A_SKILL)
                .into_any_element();
        };
        let md = file.shown_md_name();
        let ignored = file.ignored_md_name();
        let can_save = p.can_save();
        let red = step("red-300");
        let head = div()
            .debug_selector(|| "skill-editor-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(12.))
            .py(px(8.))
            .child(
                div()
                    .debug_selector(|| "skill-editor-name".into())
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(types::visualized(&file.name)),
            )
            .when(file.not_offered, |d| {
                d.child(not_offered_badge("skill-editor-not-offered".into()))
            })
            .when_some(md, |d, md| {
                d.child(
                    hit("skill-editor-md-name")
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .text_color(muted)
                        .tooltip(tooltip(types::MD_NAME_TITLE.into()))
                        .child(format!("name: {md}")),
                )
            })
            .when_some(ignored, |d, n| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .child(ignored_md_name(&n, "skill-editor-md-name-ignored".into())),
                )
            })
            // The scope label is the one that gives way (no `shrink-0`,
            // page.tsx:432): it wraps before the buttons leave the row.
            .child(
                div()
                    .debug_selector(|| "skill-editor-scope".into())
                    .min_w_0()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(file.scope.label()),
            )
            .child(
                div()
                    .debug_selector(|| "skill-editor-path".into())
                    .ml(px(8.))
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(file.path.clone()),
            )
            .child(
                hit("skill-delete-button")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("red-500"), 30.))
                    .bg(a(step("red-500"), 10.))
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(11.))
                    .text_color(h(red))
                    .cursor_pointer()
                    .hover(|d| d.bg(a(step("red-500"), 20.)))
                    .tooltip(tooltip("Delete skill".into()))
                    .child(icon("Trash2", 12., h(red)))
                    .child("Delete")
                    // page.tsx:438-445: named by its text, described by
                    // its `title`.
                    .pressable(Role::Button, "Delete", c.accent)
                    .aria_description("Delete skill")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| {
                                p.ask_delete();
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            )
            .child(
                hit("skill-save-button")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(h(c.accent))
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(11.))
                    .text_color(h(step("white")))
                    .when(can_save, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
                    .when(!can_save, |d| d.opacity(0.4))
                    .child(icon("Save", 12., h(step("white"))))
                    .child(if e.saving { "Saving\u{2026}" } else { "Save" })
                    // page.tsx:446-457: `disabled` (no tab stop) until the
                    // draft is dirty and while it saves. The foreground
                    // ring: the accent's would not show on the accent button.
                    .clickable_or_disabled(
                        !can_save,
                        Role::Button,
                        if e.saving { "Saving\u{2026}" } else { "Save" },
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(SkillsPage::save, cx)),
                    ),
            );
        let area = self
            .inputs
            .as_ref()
            .and_then(|i| i.editor.as_ref())
            .filter(|(g, _)| *g == e.generation)
            .map(|(_, t)| t.clone());
        // The `<textarea>` has no label in the TS (page.tsx:459-467).
        let text = tab_leaves(div())
            .debug_selector(|| "skill-editor-text".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(h(c.background))
            .font_family(fonts::MONO)
            .child(match area {
                Some(t) => Textarea::new(&t)
                    .appearance(false)
                    .h_full()
                    .p(px(16.))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .into_any_element(),
                None => div()
                    .p(px(16.))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .child(e.draft.clone())
                    .into_any_element(),
            });
        div()
            .debug_selector(|| "skill-editor".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(head)
            .child(text)
            .into_any_element()
    }

    /// The open `prompt()` / `alert()` / `confirm()` (`claudius-dialog`).
    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.inputs.as_ref()?.dialog.as_ref()?;
        Some(d.render(
            self.theme,
            cx,
            |this: &mut Self, answer, _, cx| match answer {
                Answer::Prompt(text) => this.act(|p| p.answer_create(text.as_deref()), cx),
                Answer::Alert => this.act(
                    |p| {
                        p.dismiss_alert();
                        Vec::new()
                    },
                    cx,
                ),
                Answer::Confirm(ok) => this.act(|p| p.answer_confirm(ok), cx),
            },
        ))
    }
}
