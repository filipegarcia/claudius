//! [`MemoryScreen`]: the Memory page on screen over a [`MemoryData`]. The
//! host keeps one and tells it the workspace and its root whenever the
//! route shows the page ([`MemoryScreen::sync`]: `None` unmounts it, as
//! leaving the route does, so coming back reads everything again; another
//! workspace mounts a new page, even over the same root; the same
//! workspace over a new root keeps its page and reads again, U21p6i4);
//! the page's rules are [`MemoryPage`]'s, and this carries out its
//! [`Out`]s and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the two `<select>`s (a memory's type) are `claudius-select`'s
//!   drop-down (U37: Chromium's macOS keys; the list opens under the
//!   trigger, not over it as macOS's native menu does); which list is open
//!   is the view's ([`MemoryScreen::select_answer`]), as it is the
//!   browser's;
//! - `confirm()` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms);
//! - the read-only inputs (a file's name) are plain text in the input's
//!   frame; the textareas are gpui-kit's plain `Textarea` (no spell check
//!   either way, no resize handle);
//! - Enter in a form's one-line field submits it, as the browser's form.
//!
//! The fields are the TS's boxes (U13f4, through [`compact`]): the search
//! 26 px, the form fields and read-only fields 30 px (the type selects 32,
//! U13f5), with 12 px text on a 16 px line; the textareas 11 px text on 20
//! px lines,
//! the create forms' `rows={5}` / `rows={6}` 114 / 134 px; the CLAUDE.md
//! editor 12 px text on 20 px lines, 16 px in.
//!
//! The rest of the forms, the CLAUDE.md tab row and the file rows are on
//! the TS's lines too (U13f5; measured in Chromium over the classes,
//! Tailwind's preflight and Geist), not GPUI's 1.618: the buttons
//! (`px-3 py-1.5 text-xs`) 28 px, 30 with a border; the tabs and the
//! Resolved toggle (`px-2 py-1 text-xs`, bordered) 26 px and the tab row
//! 43, its Save 24; the file rows (`py-1.5 text-[11px]`) 28.5 px; the
//! labels, "Last modified" and the rule name hint (`text-[10px]`) on 15 px
//! lines; the form errors (`py-1 text-[11px]`) 26.5 px; the type selects
//! 32 px with their text on a 16 px line 8 px down (Chromium draws a
//! select's line `normal` and 1 px of its own above and below it). A
//! create form's `<textarea>` keeps its label's strut under it, 7 px, as
//! the browser's inline-block does.
//!
//! So is the page's other text (U13f6, measured the same way): the path
//! bar 25.5 px, 28 with the AGENTS.md badge (19); the CLAUDE.md error bars
//! 33 and the read-only notice 29.5; the resolved view's heads 28.5, its
//! "(file does not exist)" / "(empty)" lines 32.5 and an import's source
//! line 23; the file sections' heads 37 with their texts on 16 px lines,
//! their dir lines 24; the empty list and file loading lines 40.5, "Pick a
//! file" in the middle of the pane and the unparsed notice on 16.5 px
//! lines. The account side's note is three centered lines, as the TS's:
//! its section is a `flex-col`, so the text runs and the `<span>` between
//! them are three flex items.
//!
//! And so is the header (U13f7): Chat, the `·`, the title and the cwd on
//! `text-xs`'s 16 px line, 9.5 px down the 36 px header; the ScopeToggle's
//! `text-[10px]` on the line it inherits from `text-xs` (13.33 px; 13
//! here, [`TOGGLE_LINE`]), so its radios are 17 px and the toggle 23.
//!
//! Accessibility (U22j): every clickable is a `claudius-a11y` pressable
//! with the role and name the React page gives it (the citations are at
//! each site): the scope radios in their radio group, the Chat link, the
//! CLAUDE.md tabs, the resolved toggle, the Saves, each section's `+`, the
//! file rows and the forms' buttons; a `disabled` one is marked and leaves
//! the Tab order. The fields carry their `<label>`'s text (the search its
//! `aria-label`), the type selects theirs through `Spec::label`, and the
//! CLAUDE.md save error is an alert. The CLAUDE.md editor has no label in
//! the TS, so none here. A row, control or field Tab focuses is scrolled
//! into its file list or its file's pane, as a browser scrolls those
//! `overflow-y-auto` boxes (U22k2d1). The resolved view, an unparsed
//! file's raw `<pre>` (which scrolls a long file on its own under its
//! notice, U22k2d1a), a file's pane (MEMORY.md's), and the sideways
//! `<pre>`s inside MEMORY.md and the resolved segments (U22k2d1l) hold no
//! control: each is a Tab stop while it overflows, whose keys scroll it, as
//! Chromium's keyboard-focusable scrollers (U22k2d1b).

mod compact;

use std::collections::HashMap;
use std::sync::Arc;

use claudius_gpui_theme::selectable::{SelectableTabText, dragged, selectable, selectable_line};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Subscription, Window, div, px, relative,
};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Role, scroll,
    tab_leaves,
};
use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_select::{self as select, Answer, PageSelect};

use crate::data::MemoryData;
use crate::page::{CreateForm, EditForm, Field, Files, MemoryPage, Out, Section};
use crate::types::{
    self, IaScope, MEMORY_INDEX, MdFile, MemoryType, Resolved, Stamp, fmt_modified,
};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum MemoryEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
    /// Persist dismissal of the `CLAUDE_CONFIG_DIR` stranded-defaults notice
    /// (`useConfigDirNotice.ts`, CC 2.1.349).
    DismissConfigDirNotice(String),
}

/// The memory-type `<select>`s: the create form's (page.tsx:478) and the
/// edit form's (page.tsx:683).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeSelect {
    Create,
    Edit,
}

impl TypeSelect {
    /// The trigger's id; the options keep the chips' ids from before
    /// (`auto-create-type-feedback`).
    fn id(self) -> &'static str {
        match self {
            TypeSelect::Create => "auto-create-type",
            TypeSelect::Edit => "auto-edit-type",
        }
    }
}

/// The page's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Search,
    ClaudeMd,
    AutoName,
    AutoDescription,
    AutoFilename,
    AutoBody,
    AutoEditDescription,
    AutoEditBody,
    RulesFilename,
    RulesBody,
    RulesEditBody,
}

impl Slot {
    const LINES: [Slot; 6] = [
        Slot::Search,
        Slot::AutoName,
        Slot::AutoDescription,
        Slot::AutoFilename,
        Slot::AutoEditDescription,
        Slot::RulesFilename,
    ];
    const AREAS: [Slot; 5] = [
        Slot::ClaudeMd,
        Slot::AutoBody,
        Slot::AutoEditBody,
        Slot::RulesBody,
        Slot::RulesEditBody,
    ];

    /// The field's accessible name: the search's `aria-label`
    /// (page.tsx:52), a form field's `<label>` text (page.tsx:490, :500,
    /// :509, :524, :695, :703, :912, :929, :1011). The CLAUDE.md editor has
    /// neither (page.tsx:207-217): no name, as in the TS.
    fn label(self) -> Option<&'static str> {
        match self {
            Slot::Search => Some("Search memory files"),
            Slot::ClaudeMd => None,
            Slot::AutoName => Some("Name"),
            Slot::AutoDescription | Slot::AutoEditDescription => Some("Description"),
            Slot::AutoFilename | Slot::RulesFilename => Some("Filename"),
            Slot::AutoBody | Slot::AutoEditBody | Slot::RulesBody | Slot::RulesEditBody => {
                Some("Body")
            }
        }
    }

    /// Whether the field is one line (`<input>`), else a textarea.
    fn is_line(self) -> bool {
        Slot::LINES.contains(&self)
    }

    fn all() -> impl Iterator<Item = Slot> {
        Slot::LINES.into_iter().chain(Slot::AREAS)
    }

    /// The field's placeholder (page.tsx:51, :215, :494, :504, :516, :916,
    /// :934); the create body's follows the type.
    fn placeholder(self, p: &MemoryPage) -> &'static str {
        match self {
            Slot::Search => types::SEARCH_PLACEHOLDER,
            Slot::ClaudeMd => types::EDITOR_PLACEHOLDER,
            Slot::AutoName => "user_role",
            Slot::AutoDescription => "One-line description used in MEMORY.md",
            Slot::AutoFilename => "user_role.md",
            Slot::AutoBody => p
                .auto
                .create
                .as_ref()
                .map_or(MemoryType::User, |c| c.type_)
                .hint(),
            Slot::RulesFilename => "style.md",
            Slot::RulesBody => {
                "Markdown rule content \u{2014} the exact text Claude Code will read."
            }
            Slot::AutoEditDescription | Slot::AutoEditBody | Slot::RulesEditBody => "",
        }
    }

    /// The model's text for the field (empty when its form is closed).
    fn value(self, p: &MemoryPage) -> &str {
        let create = |s: Section, f: fn(&CreateForm) -> &String| {
            p.files(s).create.as_ref().map_or("", |c| f(c).as_str())
        };
        let edit = |s: Section, f: fn(&EditForm) -> &String| {
            p.files(s).edit.as_ref().map_or("", |e| f(e).as_str())
        };
        match self {
            Slot::Search => &p.query,
            Slot::ClaudeMd => &p.claude_md.draft,
            Slot::AutoName => create(Section::Auto, |c| &c.name),
            Slot::AutoDescription => create(Section::Auto, |c| &c.description),
            Slot::AutoFilename => create(Section::Auto, |c| &c.filename),
            Slot::AutoBody => create(Section::Auto, |c| &c.body),
            Slot::AutoEditDescription => edit(Section::Auto, |e| &e.description),
            Slot::AutoEditBody => edit(Section::Auto, |e| &e.body),
            Slot::RulesFilename => create(Section::Rules, |c| &c.filename),
            Slot::RulesBody => create(Section::Rules, |c| &c.body),
            Slot::RulesEditBody => edit(Section::Rules, |e| &e.body),
        }
    }

    /// Typing into the field.
    fn apply(self, p: &mut MemoryPage, text: &str) {
        match self {
            Slot::Search => p.set_query(text),
            Slot::ClaudeMd => p.edit_draft(text),
            Slot::AutoName => p.set_create_field(Section::Auto, Field::Name, text),
            Slot::AutoDescription => p.set_create_field(Section::Auto, Field::Description, text),
            Slot::AutoFilename => p.set_create_field(Section::Auto, Field::Filename, text),
            Slot::AutoBody => p.set_create_field(Section::Auto, Field::Body, text),
            Slot::AutoEditDescription => p.set_edit_field(Section::Auto, Field::Description, text),
            Slot::AutoEditBody => p.set_edit_field(Section::Auto, Field::Body, text),
            Slot::RulesFilename => p.set_create_field(Section::Rules, Field::Filename, text),
            Slot::RulesBody => p.set_create_field(Section::Rules, Field::Body, text),
            Slot::RulesEditBody => p.set_edit_field(Section::Rules, Field::Body, text),
        }
    }

    /// Enter in a form's one-line field: the form's submit.
    fn submit(self, p: &mut MemoryPage) -> Vec<Out> {
        match self {
            Slot::AutoName | Slot::AutoDescription | Slot::AutoFilename => {
                p.submit_create(Section::Auto)
            }
            Slot::RulesFilename => p.submit_create(Section::Rules),
            Slot::AutoEditDescription => p.submit_edit(Section::Auto),
            _ => Vec::new(),
        }
    }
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
    /// Shared with a draw, which reads it while it makes the fields.
    page: Arc<MemoryPage>,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// The text fields, made on the first frame of a mount.
struct Inputs {
    lines: Vec<(Slot, Entity<InputState>)>,
    areas: Vec<(Slot, Entity<TextareaState>)>,
    /// The create body's placeholder as last set.
    body_hint: &'static str,
    /// The delete `confirm()`, while open.
    dialog: Option<PageDialog>,
    /// The type selects, while their forms show.
    create_type: Option<PageSelect>,
    edit_type: Option<PageSelect>,
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn line(&self, slot: Slot) -> Option<Entity<InputState>> {
        self.lines
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, e)| e.clone())
    }

    fn area(&self, slot: Slot) -> Option<Entity<TextareaState>> {
        self.areas
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, e)| e.clone())
    }
}

/// See the module docs.
pub struct MemoryScreen {
    data: Arc<dyn MemoryData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    /// The pages left with unsaved text, by workspace (GF375).
    kept: HashMap<String, Arc<MemoryPage>>,
    generation: u64,
    inputs: Option<Inputs>,
    /// The type select whose list is open (the browser's state, not the
    /// page's).
    type_open: Option<TypeSelect>,
    /// Persisted dismissal for `CLAUDE_CONFIG_DIR` stranded-defaults notice.
    dismissed_config_dir: Option<String>,
}

impl EventEmitter<MemoryEvent> for MemoryScreen {}

impl MemoryScreen {
    pub fn new(data: Arc<dyn MemoryData>, _cx: &mut Context<Self>) -> Self {
        MemoryScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            kept: HashMap::new(),
            generation: 0,
            inputs: None,
            type_open: None,
            dismissed_config_dir: None,
        }
    }

    /// Syncs the persisted `CLAUDE_CONFIG_DIR` notice dismissal from the host's
    /// local storage (`useConfigDirNotice.ts`, CC 2.1.349).
    pub fn set_dismissed_config_dir(&mut self, dir: Option<String>, cx: &mut Context<Self>) {
        if self.dismissed_config_dir == dir {
            return;
        }
        self.dismissed_config_dir = dir.clone();
        if let Some(m) = self.mounted.as_mut() {
            Arc::make_mut(&mut m.page).set_dismissed_config_dir(dir);
        }
        cx.notify();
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
    /// WorkspaceRedirects.tsx:150-152, :183): only its `[cwd]` reads run
    /// again ([`MemoryPage::set_cwd`], U21p6i4). The sections' state and
    /// their inputs stay.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match route {
            None => {
                if self.unmount() {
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
                    let outs = Arc::make_mut(&mut m.page).set_cwd(&route.cwd);
                    if !outs.is_empty() {
                        self.run(outs, cx);
                        cx.notify();
                    }
                    return;
                }
                self.unmount();
                self.generation += 1;
                let (mut page, outs) = match self.kept.remove(&route.workspace) {
                    Some(page) => {
                        let mut page = Arc::unwrap_or_clone(page);
                        let outs = page.resume(&route.cwd);
                        (page, outs)
                    }
                    None => MemoryPage::mount(&route.cwd),
                };
                page.set_dismissed_config_dir(self.dismissed_config_dir.clone());
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page: Arc::new(page),
                    generation: self.generation,
                });
                self.inputs = None;
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The page goes; one with unsaved text is kept. Whether there was one.
    fn unmount(&mut self) -> bool {
        let Some(m) = self.mounted.take() else {
            return false;
        };
        if !m.page.unsaved().is_empty() {
            self.kept.insert(m.workspace, m.page);
        }
        true
    }

    /// The files with unsaved text, on the page shown and on those left.
    pub fn unsaved(&self) -> Vec<String> {
        let pages = self.page().into_iter();
        let pages = pages.chain(self.kept.values().map(|p| &**p));
        pages.flat_map(MemoryPage::unsaved).collect()
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&MemoryPage> {
        self.mounted.as_ref().map(|m| &*m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut MemoryPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(Arc::make_mut(&mut m.page));
        self.run(outs, cx);
        cx.notify();
    }

    /// [`MemoryScreen::act`] for an action that asks for nothing.
    pub fn update_page(&mut self, f: impl FnOnce(&mut MemoryPage), cx: &mut Context<Self>) {
        self.act(
            |p| {
                f(p);
                Vec::new()
            },
            cx,
        );
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut MemoryScreen,
            generation: u64,
            cx: &mut Context<MemoryScreen>,
            f: impl FnOnce(&mut MemoryPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        macro_rules! spawn {
            ($fut:expr, |$p:ident, $reply:ident| $body:expr) => {{
                let fut = $fut;
                cx.spawn(async move |this, cx| {
                    let $reply = fut.await;
                    this.update(cx, |this, cx| back(this, generation, cx, |$p| $body))
                        .ok();
                })
                .detach();
            }};
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::ReadClaudeMd { mount, read, cwd } => {
                    spawn!(data.claude_md(&cwd), |p, reply| p
                        .claude_md_settled(mount, read, reply))
                }
                Out::SaveClaudeMd {
                    mount,
                    scope,
                    cwd,
                    content,
                } => spawn!(data.save_claude_md(scope, &cwd, &content), |p, reply| p
                    .claude_md_saved(mount, reply)),
                Out::List {
                    section,
                    mount,
                    read,
                    kind,
                    cwd,
                } => spawn!(data.list(kind, &cwd), |p, reply| p
                    .list_settled(section, mount, read, reply)),
                Out::Read {
                    section,
                    mount,
                    reload_key,
                    kind,
                    cwd,
                    name,
                } => {
                    let fut = data.read(kind, &cwd, &name);
                    spawn!(fut, |p, reply| p
                        .read_settled(section, mount, &cwd, &name, reload_key, reply))
                }
                Out::Create {
                    section,
                    mount,
                    form,
                    kind,
                    cwd,
                    file,
                } => spawn!(data.create(kind, &cwd, &file), |p, reply| p
                    .create_settled(section, mount, form, reply)),
                Out::Update {
                    section,
                    mount,
                    form,
                    kind,
                    cwd,
                    filename,
                    patch,
                } => spawn!(data.update(kind, &cwd, &filename, &patch), |p, reply| p
                    .update_settled(section, mount, form, reply)),
                Out::Delete {
                    section,
                    mount,
                    form,
                    kind,
                    cwd,
                    filename,
                } => spawn!(data.delete(kind, &cwd, &filename), |p, reply| p
                    .delete_settled(section, mount, form, reply)),
                Out::Navigate(url) => cx.emit(MemoryEvent::Navigate(url)),
                Out::DismissConfigDirNotice(dir) => {
                    self.dismissed_config_dir = Some(dir.clone());
                    cx.emit(MemoryEvent::DismissConfigDirNotice(dir));
                }
            }
        }
    }

    /// Types `text` into a field (as the user would: its whole value).
    pub fn type_into(
        &mut self,
        slot: Slot,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let text = text.to_owned();
            if let Some(e) = i.line(slot) {
                e.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
            } else if let Some(e) = i.area(slot) {
                e.update(cx, |s, cx| s.set_value(text, window, cx));
            }
        }
        let text = text.to_owned();
        self.update_page(|p| slot.apply(p, &text), cx);
    }

    /// A field's text as drawn (`None` before the first frame).
    pub fn field_text(&self, slot: Slot, cx: &App) -> Option<String> {
        let i = self.inputs.as_ref()?;
        match i.line(slot) {
            Some(e) => Some(e.read(cx).value().to_string()),
            None => i.area(slot).map(|e| e.read(cx).value().to_string()),
        }
    }

    /// A field's editor as last laid out (tests, U13f4): its line height
    /// and where its whole text was drawn.
    #[doc(hidden)]
    pub fn field_text_layout(
        &self,
        slot: Slot,
        cx: &App,
    ) -> Option<(gpui_kit::Pixels, gpui_kit::Bounds<gpui_kit::Pixels>)> {
        let i = self.inputs.as_ref()?;
        match i.line(slot) {
            Some(e) => {
                let s = e.read(cx);
                Some((s.line_height()?, s.range_to_bounds(&(0..s.value().len()))?))
            }
            None => {
                let e = i.area(slot)?;
                let s = e.read(cx);
                Some((s.line_height()?, s.range_to_bounds(&(0..s.value().len()))?))
            }
        }
    }

    /// The type selects' look (tests, U13f4).
    #[doc(hidden)]
    pub fn type_look() -> select::Look {
        type_look()
    }

    /// The search field.
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.type_into(Slot::Search, text, window, cx);
    }

    /// Enter in a one-line field.
    pub fn press_enter(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.act(|p| slot.submit(p), cx);
    }

    /// A type select's answer: its list opened or closed, a type picked
    /// (the `<select>`'s `onChange`; the list closes), or Enter on the
    /// closed select (its form's implicit submission).
    pub fn select_answer(&mut self, which: TypeSelect, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => {
                self.type_open = Some(which);
                cx.notify();
            }
            Answer::Close => {
                if self.type_open == Some(which) {
                    self.type_open = None;
                }
                cx.notify();
            }
            Answer::Pick(i) => {
                if self.type_open == Some(which) {
                    self.type_open = None;
                }
                let Some(t) = MemoryType::ALL.get(i).copied() else {
                    cx.notify();
                    return;
                };
                self.update_page(
                    |p| match which {
                        TypeSelect::Create => p.set_create_type(t),
                        TypeSelect::Edit => p.set_edit_type(t),
                    },
                    cx,
                );
            }
            Answer::Submit => self.act(
                |p| match which {
                    TypeSelect::Create => p.submit_create(Section::Auto),
                    TypeSelect::Edit => p.submit_edit(Section::Auto),
                },
                cx,
            ),
        }
    }

    /// The type select whose list is open.
    pub fn type_open(&self) -> Option<TypeSelect> {
        self.type_open
    }

    /// The text fields, made on the first frame of a mount; each follows
    /// the model's text (a re-seed, a derived filename, a closed form).
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.mounted.as_ref().map(|m| m.page.clone()) else {
            self.inputs = None;
            return;
        };
        if self.inputs.is_none() {
            let mut lines = Vec::new();
            let mut areas = Vec::new();
            let mut subs = Vec::new();
            for slot in Slot::all() {
                let on_event = move |this: &mut Self,
                                     text: String,
                                     ev: &InputEvent,
                                     cx: &mut Context<Self>| {
                    match ev {
                        InputEvent::Change => this.update_page(|p| slot.apply(p, &text), cx),
                        InputEvent::PressEnter { .. } if slot.is_line() => {
                            this.act(|p| slot.submit(p), cx)
                        }
                        _ => {}
                    }
                };
                let placeholder = slot.placeholder(&page);
                if slot.is_line() {
                    let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                    subs.push(cx.subscribe(&e, move |this, input, ev: &InputEvent, cx| {
                        let text = input.read(cx).value().to_string();
                        on_event(this, text, ev, cx)
                    }));
                    lines.push((slot, e));
                } else {
                    let e = cx.new(|cx| TextareaState::new(window, cx).placeholder(placeholder));
                    subs.push(cx.subscribe(&e, move |this, input, ev: &InputEvent, cx| {
                        let text = input.read(cx).value().to_string();
                        on_event(this, text, ev, cx)
                    }));
                    areas.push((slot, e));
                }
            }
            self.inputs = Some(Inputs {
                lines,
                areas,
                body_hint: Slot::AutoBody.placeholder(&page),
                dialog: None,
                create_type: None,
                edit_type: None,
                _subscriptions: subs,
            });
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        for (slot, e) in &inputs.lines {
            let want = slot.value(&page);
            if *e.read(cx).text() != *want {
                e.update(cx, |s, cx| s.set_value(want.to_owned(), window, cx));
            }
        }
        for (slot, e) in &inputs.areas {
            let want = slot.value(&page);
            if *e.read(cx).text() != *want {
                e.update(cx, |s, cx| s.set_value(want.to_owned(), window, cx));
            }
        }
        // The create body's placeholder follows the type (TYPE_HINTS).
        let hint = Slot::AutoBody.placeholder(&page);
        if let Some(inputs) = self.inputs.as_mut()
            && inputs.body_hint != hint
        {
            inputs.body_hint = hint;
            if let Some(e) = inputs.area(Slot::AutoBody) {
                e.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
            }
        }
        // The delete `confirm()`, with the ids the page's own dialog had.
        let confirm = page
            .confirm
            .as_ref()
            .map(|c| Spec::confirm(c.message.clone(), Ids::page("memory", "confirm")));
        if let Some(inputs) = self.inputs.as_mut() {
            claudius_dialog::sync(&mut inputs.dialog, confirm, window, cx);
        }
        // The type selects, while their forms show (the edit form's only
        // over a parsed file).
        let create = page.auto.create.as_ref().map(|c| c.type_);
        let edit = page
            .auto
            .edit
            .as_ref()
            .filter(|e| e.parsed.is_some())
            .map(|e| e.type_);
        let open = self.type_open;
        if open.is_some_and(|w| match w {
            TypeSelect::Create => create.is_none(),
            TypeSelect::Edit => edit.is_none(),
        }) {
            self.type_open = None;
        }
        let open = self.type_open;
        if let Some(inputs) = self.inputs.as_mut() {
            let spec =
                |w: TypeSelect, t: Option<MemoryType>| t.map(|t| type_spec(w, t, open == Some(w)));
            select::sync(
                &mut inputs.create_type,
                spec(TypeSelect::Create, create),
                cx,
            );
            select::sync(&mut inputs.edit_type, spec(TypeSelect::Edit, edit), cx);
        }
    }
}

/// A type select: `user`, `feedback`, `project`, `reference` (page.tsx:483).
fn type_spec(which: TypeSelect, value: MemoryType, open: bool) -> select::Spec {
    let ids = select::Ids::new(which.id()).options(which.id());
    let options = MemoryType::ALL.map(|t| t.as_str());
    let at = MemoryType::ALL.iter().position(|t| *t == value);
    select::Spec::new(ids, options, at)
        .open(open)
        // page.tsx:476-488, :681-693: the `<label>`'s text.
        .label("Type")
        .look(type_look())
        // Chromium draws a select's line `normal`, whatever `text-xs`
        // says: 16 px for Geist at 12 px (U13f5).
        .line_height(compact::LINE)
        // Chromium draws a `<select>`'s text 4 px further in than an
        // `<input>`'s with the same padding: 13 px against 9 px at `px-2`
        // (U37c4).
        .text_inset(SELECT_INNER_X)
}

/// What Chromium adds inside a `<select>`'s padding, above and below its
/// line (U13f5): a select is 2 px taller than an `<input>` with the same
/// classes, its text 1 px lower (measured, Geist: 32 and 30 px).
const SELECT_INNER_Y: f32 = 1.;

/// What Chromium adds before a `<select>`'s text inside its padding (U37c4):
/// at `px-2` the text starts 13 px in against 9 px for an `<input>`.
const SELECT_INNER_X: f32 = 4.;

/// The type selects' box: `px-2 py-1.5 text-xs` (page.tsx:481, :686): 1 +
/// 6 + 1 + 16 + 1 + 6 + 1 = 32 px, 2 px taller than the Name field next to
/// it (U13f5: U13f4's 30 px was Chromium's select over the system font,
/// whose `normal` line is shorter than Geist's). Its text is 1 + 8 + 4 = 13
/// px in via [`SELECT_INNER_X`] (U37c4).
fn type_look() -> select::Look {
    select::Look {
        pad_x: compact::Pad::FORM.left,
        height: Some(compact::Pad::FORM.height() + 2. * SELECT_INNER_Y),
        ..select::Look::default()
    }
}

// ---- the page's lines (U13f5) --------------------------------------------------
//
// Tailwind's `text-xs` is 12 px on a 16 px line ([`compact::LINE`]); the
// page's arbitrary sizes set no line, so they keep the page's
// `line-height: 1.5` (preflight's, on `html`). GPUI's own line is 1.618
// times the text.

/// `text-[11px]`'s line: 1.5 * 11.
const LINE_11: f32 = 16.5;
/// `text-[10px]`'s line: 1.5 * 10.
const LINE_10: f32 = 15.;
/// A space in Geist Mono at 10 px (0.6 em): what separates an import's
/// source from its "depth" (page.tsx:242, `{seg.source} {…}`), measured 6
/// px in Chromium (U13f6).
const MONO_10_SPACE: f32 = 6.;
/// Where Chromium puts `text-xs`'s baseline in its 16 px line (Geist at 12
/// px: 12 px of ascent, no half-leading).
const XS_BASELINE: f32 = 12.;
/// A file row is `items-baseline` (page.tsx:343, :824): Chromium puts the
/// name's baseline 12 px down its 16.5 px line and the meta's 11 px down
/// its 15 px one, so the meta's line starts 1 px under the name's. GPUI's
/// flex layout has no text baselines (taffy would line up the boxes'
/// bottoms), so the meta is dropped by that much.
const ROW_META_DROP: f32 = 1.;
/// A create form's `<textarea>` (page.tsx:525-532, :930-937) is an
/// inline-block on its `<label className="block">`'s line, and its baseline
/// is its bottom edge: the label's strut (the page's 16 px text on its 1.5
/// line) hangs its descent under it, 7 px in Chromium. The `<input>`s and
/// `<select>`s have their text's baseline, inside them, and add none; the
/// edit forms' bodies are in `flex flex-col` labels (:702, :1010), with no
/// line.
const TEXTAREA_STRUT: f32 = 7.;
/// The header's ScopeToggle line (ScopeToggle.tsx:36, U13f7). Its
/// `text-[10px]` sets no line, so it keeps the header's `text-xs` one, a
/// unitless `calc(1 / 0.75)`: 13.33 px at 10 px, not the page's 1.5
/// (Chromium: the radios 17.33 px, the toggle 23.33, 5.83 down). GPUI
/// snaps a text's line to the device pixel before layout, so 13.33 would
/// be a 13.5 px line at 2x, and the toggle would draw 0.5 px taller and
/// higher than Chromium paints it. A 13 px line draws Chromium's edges at
/// 2x and 1x: the radios at 9..26 in the header, the toggle at 6..29.
const TOGGLE_LINE: f32 = 13.;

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
fn tag(selector: impl Into<String>) -> Div {
    let selector = selector.into();
    div().debug_selector(move || selector.clone())
}

/// A section's selector prefix.
fn pre(section: Section) -> &'static str {
    match section {
        Section::Auto => "auto",
        Section::Rules => "rules",
    }
}

/// A form field's label (`mb-1 text-[10px] uppercase tracking-wide`,
/// page.tsx:477, :490, :500, :509, :524, :657, :665, :682, :695, :703,
/// :912, :929, :1003, :1011), on its 15 px line (U13f5). No letter
/// spacing: GPUI has none.
fn label(text: &str, c: &Colors) -> Div {
    div()
        .mb(px(4.))
        .text_size(px(10.))
        .line_height(px(LINE_10))
        .text_color(h(c.muted))
        .child(text.to_uppercase())
}

/// An `<input>`'s or `<textarea>`'s frame (`rounded-md border
/// bg-panel-2 px-2 py-1.5`), its box [`compact::frame`]'s.
fn frame(c: &Colors, amber: bool) -> Div {
    compact::frame(div(), compact::Pad::FORM)
        .w_full()
        .rounded(px(6.))
        .border_color(if amber {
            a(step("amber-500"), 50.)
        } else {
            h(c.border)
        })
        .bg(h(c.panel_2))
}

/// A red box under a form (`mt-2 rounded-md border border-red-500/30
/// bg-red-500/10 px-2 py-1 text-[11px]`, page.tsx:534, :712, :939, :1020):
/// 26.5 px, its text on a 16.5 px line (U13f5).
fn form_error(selector: String, text: String) -> Div {
    tag(selector)
        .mt(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(a(step("red-500"), 30.))
        .bg(a(step("red-500"), 10.))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(11.))
        .line_height(px(LINE_11))
        .text_color(h(step("red-300")))
        .child(text)
}

/// A full-width red bar (the CLAUDE.md errors, `border-b px-3 py-2
/// text-xs`, page.tsx:182, :197): 33 px, its text on `text-xs`'s 16 px
/// line (U13f6).
fn error_bar(selector: &'static str, text: String) -> Div {
    tag(selector)
        .border_b_1()
        .border_color(a(step("red-500"), 30.))
        .bg(a(step("red-500"), 10.))
        .px(px(12.))
        .py(px(8.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .text_color(h(step("red-300")))
        .child(text)
}

/// The forms' buttons are `px-3 py-1.5 text-xs` on its 16 px line
/// (U13f5): 28 px, 30 with a border (Cancel, Delete). In the create forms'
/// row (`flex`, page.tsx:538, :943) Create stretches to Cancel's 30 px, its
/// text in the middle; the edit forms' row centers them (`items-center`,
/// :716, :1024).
///
/// The accent button (`bg-accent text-white disabled:opacity-40`,
/// page.tsx:549, :735, :954, :1043).
fn primary(selector: String, text: &'static str, enabled: bool, c: &Colors) -> Stateful<Div> {
    hit(selector)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .bg(h(c.accent))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .text_color(h(step("white")))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
        .when(!enabled, |d| d.opacity(0.4))
        .child(text)
}

/// The plain button (Cancel, page.tsx:542, :947).
fn secondary(selector: String, text: &'static str, c: &Colors) -> Stateful<Div> {
    let panel = h(c.panel);
    hit(selector)
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .cursor_pointer()
        .hover(move |d| d.bg(panel))
        .child(text)
}

/// The red Delete button (page.tsx:728, :1036).
fn danger(selector: String, text: &'static str, enabled: bool) -> Stateful<Div> {
    let red = h(step("red-300"));
    hit(selector)
        .flex_none()
        .mr_auto()
        .rounded(px(6.))
        .border_1()
        .border_color(a(step("red-500"), 30.))
        .bg(a(step("red-500"), 10.))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .text_color(red)
        .when(enabled, |d| {
            d.cursor_pointer().hover(|d| d.bg(a(step("red-500"), 20.)))
        })
        .when(!enabled, |d| d.opacity(0.4))
        .child(text)
}

/// Plain text in a monospace block (`<pre className="overflow-x-auto p-3
/// font-mono text-[11px] leading-5 whitespace-pre-wrap">`, page.tsx:366):
/// broken where Chromium breaks it, a run that can't break overflowing
/// whole, so the block scrolls it sideways (`overflow-x-auto`; the text's
/// box not stretched, so the text's widest line is the scroll's width;
/// U36c2n). A vertical wheel over it scrolls the pane, not the box sideways
/// (U36c2z). The text in a box of its own (`{selector}-text`), as the raw
/// file's: a test reads where it went.
fn pre_text(selector: String, text: String, c: &Colors) -> Stateful<Div> {
    pre_box(selector.clone(), c)
        .id(SharedString::from(selector.clone()))
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .flex()
        .flex_col()
        .items_start()
        .child(
            tag(format!("{selector}-text"))
                .flex_none()
                .child(SelectableTabText::new(
                    SharedString::from(format!("{selector}-copy")),
                    text,
                )),
        )
}

/// A resolved segment's text (`<pre className="overflow-x-auto px-3 py-2
/// font-mono text-[11px] leading-5 whitespace-pre-wrap scroll-thin">`,
/// page.tsx:245), the same kind of box as [`pre_text`] (U36c2s): the
/// theme's `tab_text` breaks the words where Chromium breaks them, sets a
/// tab at Chromium's stop and draws no line after the text's last `\n`; a
/// run that can't break overflows whole and the box scrolls it sideways,
/// the text in a box of its own (`{selector}-text`). The `<pre>` sets no
/// color: the text inherits the page's. A vertical wheel over it scrolls
/// the resolved list, not the box sideways, as over the browser's
/// `overflow-x: auto` box (GPUI's `overflow_x_scroll` alone would turn it
/// sideways).
fn segment_pre(selector: String, text: String) -> Stateful<Div> {
    tag(selector.clone())
        .id(SharedString::from(selector.clone()))
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .flex()
        .flex_col()
        .items_start()
        .px(px(12.))
        .py(px(8.))
        .font_family(fonts::MONO)
        .text_size(px(11.))
        .line_height(px(20.))
        .child(
            tag(format!("{selector}-text"))
                .flex_none()
                .child(SelectableTabText::new(
                    SharedString::from(format!("{selector}-copy")),
                    text,
                )),
        )
}

/// [`pre_text`]'s block, empty.
fn pre_box(selector: String, c: &Colors) -> Div {
    tag(selector)
        .p(px(12.))
        .font_family(fonts::MONO)
        .text_size(px(11.))
        .line_height(px(20.))
        .text_color(h(c.foreground))
}

// ---- the page -----------------------------------------------------------------

impl Render for MemoryScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("memory-screen")
            .debug_selector(|| "memory-screen".into())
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
        let p = m.page.clone();
        let header = self.header(&p, &c, cx);
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(self.claude_md_section(&p, &c, cx))
            .child(self.files_section(&p, Section::Auto, &c, window, cx))
            .child(self.files_section(&p, Section::Rules, &c, window, cx));
        let dialog = self.confirm(cx);
        root.child(header).child(body).children(dialog)
    }
}

impl MemoryScreen {
    fn header(&self, p: &MemoryPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let toggle_side = |side: IaScope, cx: &mut Context<Self>| {
            let on = p.ia_scope == side;
            hit(format!("memory-scope-{}", side.label().to_lowercase()))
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
            .id("memory-scope-toggle")
            .debug_selector(|| "memory-scope-toggle".into())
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
            // (U13f7).
            .text_size(px(10.))
            .line_height(px(TOGGLE_LINE))
            .child(toggle_side(IaScope::Workspace, cx))
            .child(toggle_side(IaScope::Account, cx))
            .a11y();
        let search = self.inputs.as_ref().and_then(|i| i.line(Slot::Search));
        let query_set = !p.query.is_empty();
        // page.tsx:53: `rounded-md border py-1 pl-8 pr-7 text-xs`, 26 px
        // (U13f4).
        let search_box = div().flex_1().min_w_0().px(px(12.)).child(
            compact::frame(div(), compact::Pad::SEARCH)
                .debug_selector(|| "memory-search".into())
                .relative()
                .mx_auto()
                .max_w(px(448.))
                .w_full()
                .flex()
                .items_center()
                .rounded(px(6.))
                .border_color(h(c.border))
                .bg(panel_2)
                // `absolute left-2.5 top-1/2 -translate-y-1/2` on the box's
                // wrapper: 10 px from the box's outer edge, 6 down. This box
                // draws the border, and an absolute child's insets start
                // inside it (U21p13n3).
                .child(
                    div()
                        .debug_selector(|| "memory-search-icon".into())
                        .absolute()
                        .left(px(9.))
                        .top(px(5.))
                        .child(icon("Search", 14., muted)),
                )
                .when_some(search, |d, s| {
                    d.child(
                        div().flex_1().min_w_0().child(
                            compact::line(Input::new(&s))
                                // page.tsx:52.
                                .aria_label("Search memory files"),
                        ),
                    )
                })
                .when(query_set, |d| {
                    d.child(
                        hit("memory-search-clear")
                            // page.tsx:56-63: `aria-label`.
                            .pressable(Role::Button, "Clear search", c.accent)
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
                            .on_click(
                                cx.listener(|this, _, window, cx| this.search("", window, cx)),
                            )
                            .a11y(),
                    )
                }),
        );
        let cwd = p.cwd().to_owned();
        // page.tsx:34: `flex h-9 items-center gap-3 border-b px-4 text-xs`:
        // Chat, the `·`, the title and the cwd on `text-xs`'s 16 px line,
        // 9.5 px down the 36 px header (U13f7).
        div()
            .debug_selector(|| "memory-header".into())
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
            .line_height(px(compact::LINE))
            .child(
                hit("memory-chat-link")
                    // page.tsx:35-37: a `<Link>` named by its text.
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
            .child(tag("memory-dot").opacity(0.5).child("\u{b7}"))
            .child(icon("BookText", 14., muted))
            .child(
                tag("memory-title")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Memory"),
            )
            .child(toggle)
            .when(!cwd.is_empty(), |d| {
                d.child(
                    tag("memory-cwd")
                        .ml(px(8.))
                        .max_w(px(240.))
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_color(muted)
                        .child(selectable_line("memory-cwd-text", cwd)),
                )
            })
            .child(search_box)
    }

    // ---- CLAUDE.md ------------------------------------------------------------

    fn claude_md_section(&self, p: &MemoryPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let cm = &p.claude_md;
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        // page.tsx:122: `py-2` around the 26 px tabs, 43 px with its
        // border (U13f5).
        let mut tabs = div()
            .debug_selector(|| "claudemd-tabs".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(12.))
            .py(px(8.));
        for &s in p.ia_scope.claude_md_scopes() {
            let on = cm.active == s;
            let exists = cm.file(s).is_some_and(|f| f.exists);
            let hint = cm.scope_hint(s);
            tabs = tabs.child(
                hit(format!("claudemd-tab-{}", s.as_str()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if on {
                        h(c.border)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    // page.tsx:130: `border px-2 py-1 text-xs`, 26 px
                    // (U13f5).
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .line_height(px(compact::LINE))
                    .cursor_pointer()
                    .when(on, |d| d.bg(panel_2))
                    .when(!on, |d| {
                        d.text_color(muted)
                            .hover(move |d| d.bg(panel_2).text_color(fg))
                    })
                    .tooltip(tooltip(hint.clone()))
                    .child(types::scope_label(s))
                    .child(
                        tag(format!(
                            "claudemd-dot-{}-{}",
                            s.as_str(),
                            if exists { "exists" } else { "missing" }
                        ))
                        // page.tsx:140: an `inline-block` on the text's
                        // baseline, its bottom there (U13f5).
                        .self_start()
                        .mt(px(XS_BASELINE - 6.))
                        .ml(px(4.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(if exists {
                            h(step("emerald-400"))
                        } else {
                            a(c.muted, 40.)
                        }),
                    )
                    // page.tsx:126-144: named by its text (the dot is an
                    // empty `<span>`), its `title` the description.
                    .pressable(Role::Button, types::scope_label(s), c.accent)
                    .aria_description(hint)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_page(|p| p.select_scope(s), cx)
                    }))
                    .a11y(),
            );
        }
        let can_save = cm.can_save();
        let save_label = if cm.saving { "Saving\u{2026}" } else { "Save" };
        let panel = h(c.panel);
        tabs = tabs.child(
            div()
                .ml_auto()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(
                    hit("claudemd-resolved-toggle")
                        // page.tsx:151: `border px-2 py-1 text-xs`, 26 px
                        // (U13f5).
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .line_height(px(compact::LINE))
                        .cursor_pointer()
                        .when(cm.show_resolved, |d| d.bg(panel))
                        .when(!cm.show_resolved, |d| {
                            d.bg(panel_2).hover(move |d| d.bg(panel))
                        })
                        .child(types::resolved_label(cm.show_resolved, cm.total_chars()))
                        // page.tsx:148-156: named by its text; the TS gives
                        // it no pressed state.
                        .pressable(
                            Role::Button,
                            types::resolved_label(cm.show_resolved, cm.total_chars()),
                            c.accent,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_page(MemoryPage::toggle_resolved, cx)
                        }))
                        .a11y(),
                )
                .child(
                    hit("claudemd-save")
                        // page.tsx:161: `px-2 py-1 text-xs`, no border: 24
                        // px (U13f5).
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .bg(h(c.accent))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .line_height(px(compact::LINE))
                        .text_color(h(step("white")))
                        .when(can_save, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
                        .when(!can_save, |d| d.opacity(0.4))
                        .child(icon("Save", 12., h(step("white"))))
                        .child(save_label)
                        // page.tsx:157-165: named by its text;
                        // `disabled={!dirty || saving}` (no tab stop). The
                        // ring is the foreground's: the accent's would not
                        // show on the accent button.
                        .clickable_or_disabled(
                            !can_save,
                            Role::Button,
                            save_label,
                            c.foreground,
                            cx.listener(|this, _, _, cx| this.act(MemoryPage::save_claude_md, cx)),
                        ),
                ),
        );
        let file = cm.active_file();
        let active_full_path = file.and_then(|f| f.path.clone());
        // page.tsx:168: `border-b px-3 py-1 font-mono text-[11px]`, the path
        // on a 16.5 px line: 25.5 px, 28 with the 19 px badge (U13f6).
        let path_bar = tag("claudemd-path-bar")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 30.))
            .px(px(12.))
            .py(px(4.))
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .line_height(px(LINE_11))
            .text_color(muted)
            .child(
                hit("claudemd-path")
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .when_some(active_full_path, |d, full| d.tooltip(tooltip(full)))
                    .child(selectable_line(
                        "claudemd-path-text",
                        cm.active_path_display(),
                    )),
            )
            .when(file.is_some_and(|f| f.using_agents_fallback), |d| {
                d.child(
                    hit("claudemd-agents-badge")
                        // page.tsx:174: `rounded border px-1.5 py-px
                        // font-sans text-[10px]`: 19 px (U13f6).
                        .flex_none()
                        .whitespace_nowrap()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .px(px(6.))
                        .py(px(1.))
                        .font_family(fonts::SANS)
                        .text_size(px(10.))
                        .line_height(px(LINE_10))
                        .text_color(muted)
                        .tooltip(tooltip(types::AGENTS_TITLE.into()))
                        .child(types::AGENTS_BADGE),
                )
            });
        // page.tsx:187: `border-b px-3 py-1.5 text-[11px]`: 29.5 px
        // (U13f6).
        let amber_bar = |selector: &'static str| {
            tag(selector)
                .flex()
                .flex_none()
                .items_start()
                .gap(px(6.))
                .border_b_1()
                .border_color(a(step("amber-500"), 30.))
                .bg(a(step("amber-500"), 10.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(11.))
                .line_height(px(LINE_11))
                .text_color(h(step("amber-100")))
                .child(div().flex_none().mt(px(1.)).child(icon(
                    "AlertTriangle",
                    14.,
                    h(step("amber-400")),
                )))
        };
        let notice = cm.read_only_notice().map(|text| {
            tag("claudemd-readonly-notice")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .border_b_1()
                .border_color(a(step("amber-500"), 30.))
                .bg(a(step("amber-500"), 10.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(11.))
                .line_height(px(LINE_11))
                .text_color(h(step("amber-100")))
                .child(icon("AlertTriangle", 14., h(step("amber-400"))))
                .child(text)
        });
        let tilde_notice = cm.config_dir_tilde_notice().map(|text| {
            amber_bar("claudemd-config-dir-tilde-notice")
                .id("claudemd-config-dir-tilde-notice")
                .a11y_message(Message::Status, Live::Polite, text.clone())
                .child(div().min_w_0().flex_1().child(text))
        });
        let config_dir_notice = p.stranded_config_dir_notice().map(|text| {
            amber_bar("claudemd-config-dir-notice")
                .id("claudemd-config-dir-notice")
                .a11y_message(Message::Status, Live::Polite, text.clone())
                .child(div().min_w_0().flex_1().child(text))
                .child(
                    hit("claudemd-config-dir-notice-dismiss")
                        .flex_none()
                        .rounded(px(4.))
                        .p(px(2.))
                        .cursor_pointer()
                        .hover(|d| d.bg(a(step("amber-500"), 20.)))
                        .tooltip(tooltip(types::DISMISS_CONFIG_DIR_TITLE.into()))
                        .child(icon("X", 12., h(step("amber-300"))))
                        .pressable(Role::Button, "Dismiss", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.act(MemoryPage::dismiss_config_dir_notice, cx)
                        }))
                        .a11y(),
                )
        });
        let encoding_notice = cm.encoding_notice().map(|text| {
            amber_bar("claudemd-encoding-notice").child(div().min_w_0().flex_1().child(text))
        });
        let content: AnyElement = if cm.loading {
            tag("claudemd-loading")
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child("Loading\u{2026}")
                .into_any_element()
        } else if cm.show_resolved {
            self.resolved_view(cm.resolved.as_ref(), c)
        } else {
            let area = self.inputs.as_ref().and_then(|i| i.area(Slot::ClaudeMd));
            // Tab and Shift-Tab leave the editor, as the `<textarea>`
            // (page.tsx:207, U22i1).
            tab_leaves(tag("claudemd-editor"))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .bg(h(c.background))
                .font_family(fonts::MONO)
                .child(match area {
                    // page.tsx:216: `p-4 font-mono text-xs leading-5`, the
                    // text 16 px in (U13f4).
                    Some(t) => compact::area(Textarea::new(&t), compact::TEXT, 20., None)
                        .px(px(16. - compact::KIT_PAD_X))
                        .py(px(16.))
                        .into_any_element(),
                    None => div()
                        .p(px(16.))
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .child(cm.draft.clone())
                        .into_any_element(),
                })
                .into_any_element()
        };
        // page.tsx:136: `flex min-w-0 flex-1 flex-col overflow-hidden`: at
        // 800 px the column gets ~144 px and its tab row, wider, is cut at
        // its border instead of running into the Auto-memory header (U36b).
        div()
            .debug_selector(|| "claudemd-section".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .border_r_1()
            .border_color(h(c.border))
            .child(tabs)
            .child(path_bar)
            .when_some(cm.error.clone(), |d, e| {
                d.child(error_bar("claudemd-error", e))
            })
            .children(notice)
            .children(tilde_notice)
            .children(config_dir_notice)
            .children(encoding_notice)
            .when_some(cm.save_error.clone(), |d, e| {
                // page.tsx:193-201: `role="alert"`.
                d.child(
                    error_bar("claudemd-save-error", e.clone())
                        .id("claudemd-save-error")
                        .a11y_message(Message::Alert, Live::Assertive, e),
                )
            })
            .child(content)
    }

    /// `ResolvedView` (page.tsx:223).
    fn resolved_view(&self, resolved: Option<&Resolved>, c: &Colors) -> AnyElement {
        let Some(r) = resolved else {
            return div().flex_1().into_any_element();
        };
        let muted = h(c.muted);
        let mut list = div()
            .id("claudemd-resolved")
            .debug_selector(|| "claudemd-resolved".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for s in &r.scopes {
            // page.tsx:229: `px-3 py-1.5 text-[11px]`: 28.5 px (U13f6).
            let head = tag(format!("claudemd-resolved-head-{}", s.scope.as_str()))
                .flex()
                .items_center()
                .justify_between()
                .bg(a(c.panel_2, 40.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(11.))
                .line_height(px(LINE_11))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(types::scope_label(s.scope)),
                )
                .child(
                    div()
                        .font_family(fonts::MONO)
                        .text_color(muted)
                        .child(selectable(
                            SharedString::from(format!("segment-path-{}", s.path)),
                            s.path.clone(),
                        )),
                );
            // page.tsx:234, :236: `px-3 py-2 text-[11px] italic`: 32.5 px
            // (U13f6).
            let italic = |text: &'static str, sel: String| {
                tag(sel)
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .line_height(px(LINE_11))
                    .italic()
                    .text_color(muted)
                    .child(text)
            };
            let mut block = div()
                .flex()
                .flex_none()
                .flex_col()
                .border_b_1()
                .border_color(h(c.border))
                .child(head);
            if !s.exists {
                block = block.child(italic(
                    "(file does not exist)",
                    format!("claudemd-resolved-missing-{}", s.scope.as_str()),
                ));
            } else if s.segments.is_empty() {
                block = block.child(italic(
                    "(empty)",
                    format!("claudemd-resolved-empty-{}", s.scope.as_str()),
                ));
            } else {
                for (i, seg) in s.segments.iter().enumerate() {
                    let mut item = div()
                        .flex()
                        .flex_col()
                        .border_t_1()
                        .border_color(a(c.border, 50.));
                    if seg.source != "(inline)" {
                        item = item.child(
                            // page.tsx:241-243: `px-3 py-1 font-mono
                            // text-[10px]`: 23 px; "depth" after the source
                            // and a space (U13f6).
                            tag(format!("claudemd-segment-source-{}-{i}", s.scope.as_str()))
                                .flex()
                                .gap(px(MONO_10_SPACE))
                                .bg(a(c.panel, 40.))
                                .px(px(12.))
                                .py(px(4.))
                                .font_family(fonts::MONO)
                                .text_size(px(10.))
                                .line_height(px(LINE_10))
                                .text_color(muted)
                                .child(seg.source.clone())
                                .when(seg.depth > 0.0, |d| {
                                    d.child(
                                        tag(format!(
                                            "claudemd-segment-depth-{}-{i}",
                                            s.scope.as_str()
                                        ))
                                        .opacity(0.6)
                                        .child(format!(
                                            "depth {}",
                                            claudius_agent::js::number_to_string(seg.depth)
                                        )),
                                    )
                                }),
                        );
                    }
                    item = item.child(
                        segment_pre(
                            format!("claudemd-segment-{}-{i}", s.scope.as_str()),
                            seg.content.clone(),
                        )
                        // page.tsx:245 `overflow-x-auto`: Chromium's
                        // keyboard scroller (U22k2d1l).
                        .a11y()
                        .keyboard_scroll(self.theme),
                    );
                    block = block.child(item);
                }
            }
            list = list.child(block);
        }
        // page.tsx:226 `overflow-y-auto`: Chromium's keyboard scroller
        // (U22k2d1b).
        list.a11y().keyboard_scroll(self.theme).into_any_element()
    }

    // ---- the file sections -------------------------------------------------------

    fn files_section(
        &self,
        p: &MemoryPage,
        section: Section,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let f = p.files(section);
        let shell = div()
            .debug_selector(move || format!("{}-section", pre(section)))
            .flex()
            .flex_col()
            .flex_none()
            .w(relative(0.3))
            .min_w(px(300.))
            .h_full()
            .when(section == Section::Auto, |d| {
                d.border_r_1().border_color(h(c.border))
            });
        if section == Section::Auto && p.ia_scope == IaScope::Account {
            // page.tsx:285-289: the section is `flex flex-col items-center
            // justify-center px-6 text-center text-[11px]`, so its two text
            // runs and the `<span>` between them are three flex items: three
            // centered 16.5 px lines, the sentence broken at the span
            // (U13f6). A line's edge spaces collapse, as the browser's.
            return shell.items_center().justify_center().px(px(24.)).child(
                tag("auto-account-note")
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .text_size(px(11.))
                    .line_height(px(LINE_11))
                    .text_color(muted)
                    .child(tag("auto-account-note-lead").child(types::AUTO_ACCOUNT_LEAD.trim_end()))
                    .child(
                        tag("auto-account-note-scope")
                            .font_weight(FontWeight::MEDIUM)
                            .child(IaScope::Workspace.label()),
                    )
                    .child(
                        tag("auto-account-note-tail").child(types::AUTO_ACCOUNT_TAIL.trim_start()),
                    ),
            );
        }
        let (icon_name, title) = match (section, f.kind) {
            (Section::Auto, _) => ("FileText", "Auto-memory"),
            (Section::Rules, crate::data::Kind::Rules(s)) => ("ScrollText", s.title()),
            (Section::Rules, _) => ("ScrollText", "Project rules"),
        };
        let creating = f.create.is_some();
        let can_toggle = p.can_toggle_create(section);
        let panel_2 = h(c.panel_2);
        let fg = h(c.foreground);
        let add_title = match (creating, section, f.loading) {
            (true, _, _) => "Cancel",
            (false, Section::Auto, true) => "Loading\u{2026}",
            (false, Section::Auto, false) => "Add memory",
            (false, Section::Rules, _) => "Add rule",
        };
        // page.tsx:294, :776: `border-b px-3 py-2 text-xs`: 37 px round the
        // 20 px `+`, the texts on 16 px lines (U13f6).
        let head = tag(format!("{}-head", pre(section)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.))
            .line_height(px(compact::LINE))
            .child(icon(icon_name, 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .child(
                tag(format!("{}-count", pre(section)))
                    .text_color(muted)
                    .child(format!("({})", f.files.len())),
            )
            .when(f.loading, |d| {
                d.child(
                    tag(format!("{}-loading", pre(section)))
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(f.error.clone(), |d, e| {
                d.child(
                    tag(format!("{}-error", pre(section)))
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(
                hit(format!("{}-add", pre(section)))
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .tooltip(tooltip(add_title.into()))
                    .when(can_toggle, |d| {
                        d.cursor_pointer()
                            .hover(move |d| d.bg(panel_2).text_color(fg))
                    })
                    .when(!can_toggle, |d| d.opacity(0.4))
                    .child(icon(if creating { "X" } else { "Plus" }, 14., muted))
                    // page.tsx:300-307, :782-788: an icon button, named by
                    // its `title`; the memory one is `disabled` while the
                    // list loads (no tab stop).
                    .clickable_or_disabled(
                        !can_toggle,
                        Role::Button,
                        add_title,
                        c.accent,
                        cx.listener(move |this, _, _, cx| {
                            this.update_page(|p| p.toggle_create(section), cx)
                        }),
                    ),
            );
        // page.tsx:309, :790: `border-b px-3 py-1 font-mono text-[10px]`:
        // 24 px (U13f6).
        let dir = tag(format!("{}-dir", pre(section)))
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 30.))
            .px(px(12.))
            .py(px(4.))
            .font_family(fonts::MONO)
            .text_size(px(10.))
            .line_height(px(LINE_10))
            .text_color(muted)
            .child(selectable(
                SharedString::from(format!("{}-dir-text", pre(section))),
                f.dir.clone().unwrap_or_else(|| types::DASH.into()),
            ));
        let create = f
            .create
            .as_ref()
            .map(|form| self.create_form(section, form, c, cx));
        let shown = p.shown(section);
        // The file list (page.tsx:329, :810, `overflow-y-auto`): a row Tab
        // focuses is scrolled into view, as a browser does (U22k2d1). Its
        // handle lives while the list is drawn: the auto-memory list is
        // not in the account scope.
        let list_scroll = scroll::area_handle(
            SharedString::from(format!("{}-list-scroll", pre(section))),
            window,
            cx,
        );
        let mut list = div()
            .id(ElementId::Name(format!("{}-list", pre(section)).into()))
            .debug_selector(move || format!("{}-list", pre(section)))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(144.))
            .h_full()
            .overflow_y_scroll()
            .scroll_focus_into_view(&list_scroll)
            .border_r_1()
            .border_color(h(c.border));
        if shown.is_empty() {
            // page.tsx:331, :812: `px-3 py-3 text-[11px]`: 40.5 px (U13f6).
            list = list.child(
                tag(format!("{}-empty", pre(section)))
                    .px(px(12.))
                    .py(px(12.))
                    .text_size(px(11.))
                    .line_height(px(LINE_11))
                    .text_color(muted)
                    .child(p.empty_line(section)),
            );
        } else {
            let now = types::now_ms();
            for file in shown {
                list = list.child(self.row(f, section, file, now, c, cx));
            }
        }
        let detail = self.detail(f, section, c, window, cx);
        let split = div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(list)
            .child(detail);
        shell.child(head).child(dir).children(create).child(split)
    }

    fn row(
        &self,
        f: &Files,
        section: Section,
        file: &MdFile,
        now: f64,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let panel_2 = h(c.panel_2);
        let active = f.active.as_deref() == Some(file.name.as_str());
        let index = section == Section::Auto && file.name == MEMORY_INDEX;
        let meta = match section {
            Section::Auto => format!(
                "{} \u{b7} {}",
                file.size_label(),
                fmt_modified(&chrono::Local, Stamp::Ms(file.modified_ms), now)
            ),
            Section::Rules => file.size_label(),
        };
        let name = file.name.clone();
        // page.tsx:337-353, :818-831: named by its text, the file's name
        // then its size (and age): flex items, so spaced.
        let row_name = format!("{} {meta}", file.name);
        // page.tsx:343, :824: `items-baseline … py-1.5 text-[11px]`: the
        // name on a 16.5 px line, the meta's `text-[10px]` on a 15 px one
        // [`ROW_META_DROP`] under it; 28.5 px (U13f5).
        hit(format!("{}-row-{}", pre(section), file.name))
            .flex()
            .w_full()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(11.))
            .line_height(px(LINE_11))
            .cursor_pointer()
            .hover(move |d| d.bg(panel_2))
            .when(active, |d| d.bg(panel_2))
            .when(index, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(
                tag(format!("{}-row-name-{}", pre(section), file.name))
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .child(selectable_line(
                        format!("{}-row-text-{}", pre(section), file.name),
                        file.name.clone(),
                    )),
            )
            .child(
                hit(format!("{}-row-meta-{}", pre(section), file.name))
                    .flex_none()
                    .mt(px(ROW_META_DROP))
                    .text_size(px(10.))
                    .line_height(px(LINE_10))
                    .text_color(h(c.muted))
                    .when(section == Section::Auto, |d| {
                        d.tooltip(tooltip("Last modified".into()))
                    })
                    .child(meta),
            )
            .pressable(Role::Button, row_name, c.accent)
            .on_click(cx.listener(move |this, ev, window, cx| {
                if dragged(ev, window, cx) {
                    return;
                }
                let name = name.clone();
                this.act(move |p| p.select_file(section, &name), cx)
            }))
            .a11y()
    }

    /// The right pane of a file section (page.tsx:358, :836).
    fn detail(
        &self,
        f: &Files,
        section: Section,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = h(c.muted);
        // `flex-1 overflow-y-auto` (page.tsx:358, :836): a control or field
        // of the edit form that Tab focuses is scrolled into view
        // (U22k2d1).
        let pane_scroll = scroll::area_handle(
            SharedString::from(format!("{}-detail-scroll", pre(section))),
            window,
            cx,
        );
        let pane = div()
            .id(ElementId::Name(format!("{}-detail", pre(section)).into()))
            .debug_selector(move || format!("{}-detail", pre(section)))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .scroll_focus_into_view(&pane_scroll)
            // A stop while it overflows and holds no control (MEMORY.md,
            // page.tsx:366): Chromium's keyboard scroller (U22k2d1b).
            .keyboard_scroll(self.theme);
        // page.tsx:360, :838: `flex h-full items-center justify-center px-3
        // py-6 text-center text-[11px]`: the pane's height, its 16.5 px line
        // in the middle (U13f6). `text-center` can't show: the line fits the
        // narrowest pane (131 px inside a 300 px section).
        let Some(active) = f.active.as_ref() else {
            return pane
                .child(
                    tag(format!("{}-pick", pre(section)))
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .px(px(12.))
                        .py(px(24.))
                        .text_size(px(11.))
                        .line_height(px(LINE_11))
                        .text_color(muted)
                        .child(
                            tag(format!("{}-pick-text", pre(section))).child(match section {
                                Section::Auto => "Pick a file to view.",
                                Section::Rules => "Pick a rule to edit.",
                            }),
                        ),
                )
                .into_any_element();
        };
        let Some(content) = f.content.as_ref() else {
            // page.tsx:364, :842: `px-3 py-3 text-[11px]`: 40.5 px (U13f6).
            return pane
                .child(
                    tag(format!("{}-file-loading", pre(section)))
                        .px(px(12.))
                        .py(px(12.))
                        .text_size(px(11.))
                        .line_height(px(LINE_11))
                        .text_color(muted)
                        .child("Loading\u{2026}"),
                )
                .into_any_element();
        };
        if section == Section::Auto && active == MEMORY_INDEX {
            return pane
                .child(
                    pre_text("auto-index".into(), content.clone(), c)
                        // page.tsx:366 `overflow-x-auto`: Chromium's
                        // keyboard scroller (U22k2d1l).
                        .a11y()
                        .keyboard_scroll(self.theme),
                )
                .into_any_element();
        }
        match f.edit.as_ref() {
            Some(e) => pane
                .child(self.edit_form(section, e, c, cx))
                .into_any_element(),
            None => pane.into_any_element(),
        }
    }

    /// A type `<select>`: `claudius-select`'s trigger and, when open, its
    /// list.
    fn type_select(&self, which: TypeSelect, cx: &mut Context<Self>) -> AnyElement {
        let select = self.inputs.as_ref().and_then(|i| match which {
            TypeSelect::Create => i.create_type.as_ref(),
            TypeSelect::Edit => i.edit_type.as_ref(),
        });
        match select {
            Some(sel) => sel.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
                this.select_answer(which, a, cx)
            }),
            None => div().into_any_element(),
        }
    }

    /// A one-line field in its frame. Tab's focus scrolls the frame into
    /// the scroll area around it (U22k2d1; the edit form's pane: the create
    /// forms sit in none, page.tsx:313, :794).
    fn line_input(
        &self,
        slot: Slot,
        selector: String,
        mono: bool,
        amber: bool,
        c: &Colors,
    ) -> scroll::FocusField {
        let input = self.inputs.as_ref().and_then(|i| i.line(slot));
        // A rule's Filename label also holds the hint under the field
        // while it shows (page.tsx:911-927).
        let name: Option<SharedString> = match (slot, amber) {
            (Slot::RulesFilename, true) => Some(
                format!(
                    "Filename {}{}{}",
                    types::RULE_FILENAME_HINT_LEAD,
                    types::RULE_FILENAME_PATTERN,
                    types::RULE_FILENAME_HINT_TAIL
                )
                .into(),
            ),
            _ => slot.label().map(Into::into),
        };
        // `px-2 py-1.5 text-xs` (page.tsx:495, :505, :518, :699, :918):
        // 30 px (U13f4).
        scroll::field(
            frame(c, amber)
                .debug_selector(move || selector.clone())
                .when(mono, |d| d.font_family(fonts::MONO))
                .when_some(input, |d, s| {
                    d.child(
                        compact::line(Input::new(&s)).when_some(name, |i, name| i.aria_label(name)),
                    )
                }),
        )
    }

    /// A textarea in its frame, scrolled into view as
    /// [`Self::line_input`]'s: `rows` lines tall (`<textarea rows>`), or
    /// `min-h-[200px] flex-1` (the edit forms').
    fn area_input(
        &self,
        slot: Slot,
        selector: String,
        rows: Option<u8>,
        c: &Colors,
    ) -> scroll::FocusField {
        let input = self.inputs.as_ref().and_then(|i| i.area(slot));
        // Tab and Shift-Tab leave the field, as the `<textarea>`s
        // (page.tsx:525, :704, :930, :1012; U22i1). `px-2 py-1.5 font-mono
        // text-[11px] leading-5` (:530, :708, :935, :1016): 11 px text on
        // 20 px lines, `rows * 20 + 14` px (U13f4).
        scroll::field(
            tab_leaves(frame(c, false))
                .debug_selector(move || selector.clone())
                .flex()
                .flex_col()
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .when(rows.is_none(), |d| d.flex_1().min_h(px(200.)))
                .when_some(input, |d, s| {
                    d.child(
                        compact::area(Textarea::new(&s), 11., 20., rows)
                            .when_some(slot.label(), |t, name| t.aria_label(name)),
                    )
                }),
        )
    }

    /// CreateMemoryForm (page.tsx:418) / CreateRuleForm (page.tsx:874).
    fn create_form(
        &self,
        section: Section,
        form: &CreateForm,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let sp = pre(section);
        let mut d = tag(format!("{sp}-create"))
            .flex()
            .flex_none()
            .flex_col()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 60.))
            .p(px(12.));
        match section {
            Section::Auto => {
                d = d
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(label("Type", c))
                                    .child(self.type_select(TypeSelect::Create, cx)),
                            )
                            .child(div().flex_1().min_w_0().child(label("Name", c)).child(
                                self.line_input(
                                    Slot::AutoName,
                                    "auto-create-name".into(),
                                    false,
                                    false,
                                    c,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .child(label("Description", c))
                            .child(self.line_input(
                                Slot::AutoDescription,
                                "auto-create-description".into(),
                                false,
                                false,
                                c,
                            )),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .child(label("Filename", c))
                            .child(self.line_input(
                                Slot::AutoFilename,
                                "auto-create-filename".into(),
                                true,
                                form.filename_flagged(section),
                                c,
                            )),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .pb(px(TEXTAREA_STRUT))
                            .child(label("Body", c))
                            .child(self.area_input(
                                Slot::AutoBody,
                                "auto-create-body".into(),
                                // page.tsx:528: `rows={5}`.
                                Some(5),
                                c,
                            )),
                    );
            }
            Section::Rules => {
                let flagged = form.filename_flagged(section);
                d = d
                    .child(
                        div()
                            .child(label("Filename", c))
                            .child(self.line_input(
                                Slot::RulesFilename,
                                "rules-create-filename".into(),
                                true,
                                flagged,
                                c,
                            ))
                            .when(flagged, |d| {
                                d.child(
                                    tag("rules-create-filename-hint")
                                        // page.tsx:923: `mt-1 text-[10px]`,
                                        // on its 15 px line (U13f5).
                                        .mt(px(4.))
                                        .flex()
                                        .flex_wrap()
                                        .text_size(px(10.))
                                        .line_height(px(LINE_10))
                                        .text_color(a(step("amber-300"), 80.))
                                        .child(types::RULE_FILENAME_HINT_LEAD)
                                        .child(
                                            div()
                                                .font_family(fonts::MONO)
                                                .child(types::RULE_FILENAME_PATTERN),
                                        )
                                        .child(types::RULE_FILENAME_HINT_TAIL),
                                )
                            }),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .pb(px(TEXTAREA_STRUT))
                            .child(label("Body", c))
                            .child(self.area_input(
                                Slot::RulesBody,
                                "rules-create-body".into(),
                                // page.tsx:933: `rows={6}`.
                                Some(6),
                                c,
                            )),
                    );
            }
        }
        let can = form.can_submit(section);
        let create_label = if form.submitting {
            "Creating\u{2026}"
        } else {
            "Create"
        };
        d.when_some(form.error.clone(), |d, e| {
            d.child(form_error(format!("{sp}-create-error"), e))
        })
        .child(
            div()
                .mt(px(12.))
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    secondary(format!("{sp}-create-cancel"), "Cancel", c)
                        // page.tsx:539-545, :944-950: named by its text.
                        .pressable(Role::Button, "Cancel", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_page(|p| p.cancel_create(section), cx)
                        }))
                        .a11y(),
                )
                .child(
                    primary(format!("{sp}-create-submit"), create_label, can, c)
                        // page.tsx:546-552, :951-957: named by its text;
                        // `disabled={!canSubmit}` (no tab stop). The ring
                        // is the foreground's, on the accent button.
                        .clickable_or_disabled(
                            !can,
                            Role::Button,
                            create_label,
                            c.foreground,
                            cx.listener(move |this, _, _, cx| {
                                this.act(|p| p.submit_create(section), cx)
                            }),
                        ),
                ),
        )
    }

    /// EditMemoryForm (page.tsx:593) / EditRuleForm (page.tsx:963).
    fn edit_form(&self, section: Section, e: &EditForm, c: &Colors, cx: &mut Context<Self>) -> Div {
        let sp = pre(section);
        let muted = h(c.muted);
        if section == Section::Auto && e.parsed.is_none() {
            // page.tsx:616-625: `flex h-full flex-col`, as tall as the pane,
            // the notice over a `<pre className="overflow-x-auto p-3 …">`.
            // `overflow-x: auto` makes the `<pre>`'s overflow-y `auto` too:
            // a scroll container, whose least height as a flex item is 0.
            // So it shrinks to what the notice leaves and a long file
            // scrolls in it, under the notice; the pane never scrolls
            // (Chromium: the pane's `scrollHeight` is its height). It holds
            // no control: a Tab stop when it overflows (U22k2d1b).
            return tag("auto-edit-unparsed")
                .flex()
                .flex_col()
                .size_full()
                .child(
                    // page.tsx:618: `border-b px-3 py-2 text-[11px]`, on
                    // 16.5 px lines (U13f6).
                    tag("auto-edit-unparsed-notice")
                        .border_b_1()
                        .border_color(a(step("amber-500"), 30.))
                        .bg(a(step("amber-500"), 10.))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(11.))
                        .line_height(px(LINE_11))
                        .text_color(h(step("amber-200")))
                        .child(types::UNPARSEABLE),
                )
                .child(
                    pre_box("auto-edit-raw".into(), c)
                        .id("auto-edit-raw")
                        // Taffy gives a scroll container the least height
                        // 0 too: it shrinks. Both ways (`overflow-x-auto`):
                        // a run that can't break scrolls sideways (U36c2n).
                        .overflow_scroll()
                        .flex()
                        .flex_col()
                        .items_start()
                        // The text in a box of its own, not stretched: a
                        // GPUI scroll area measures its children's boxes
                        // (gpui-pre `div.rs` ~2035-2062), and a test reads
                        // where it went.
                        .child(
                            tag("auto-edit-raw-text")
                                .flex_none()
                                .child(SelectableTabText::new("auto-edit-raw-copy", e.raw.clone())),
                        )
                        // Chromium's keyboard scroller (U22k2d1b).
                        .a11y()
                        .keyboard_scroll(self.theme),
                );
        }
        let read_only = |text: String, mono: bool, selector: String| {
            tag(selector)
                .w_full()
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .px(px(8.))
                .py(px(6.))
                // `px-2 py-1.5 text-xs` (page.tsx:661, :670, :1007): on
                // `text-xs`'s 16 px line, 30 px as the fields (U13f4).
                .text_size(px(compact::TEXT))
                .line_height(px(compact::LINE))
                .text_color(muted)
                .truncate()
                .when(mono, |d| d.font_family(fonts::MONO))
                .child(text)
        };
        // `flex h-full flex-col` (page.tsx:653, :1000): at least the pane's
        // height, and taller when its fields need more, so the pane can
        // scroll it (it doesn't shrink in the pane's flex column). A
        // browser scrolls the form's overflow inside the pane; GPUI's
        // scroll area measures only its own children's boxes (gpui-pre
        // `div.rs` ~2035-2062), so a form held to the pane's height never
        // scrolled (U22k2d1).
        let mut d = tag(format!("{sp}-edit"))
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .min_h_full()
            .p(px(12.));
        if let Some(parsed) = e.parsed.as_ref() {
            let modified = parsed.modified.clone();
            d = d
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(label("Filename", c)).child(
                            read_only(e.filename.clone(), true, "auto-edit-filename".into()),
                        ))
                        .child(
                            div()
                                .id("auto-edit-name-cell")
                                .flex_1()
                                .min_w_0()
                                .tooltip(tooltip(types::NAME_LOCKED_TITLE.into()))
                                .child(label("Name (read-only)", c))
                                .child(read_only(
                                    parsed.name.clone(),
                                    false,
                                    "auto-edit-name".into(),
                                )),
                        ),
                )
                .child(
                    div()
                        .id("memory-modified")
                        .debug_selector(|| "memory-modified".into())
                        // page.tsx:674-680: `mt-2 text-[10px]`, on its 15
                        // px line (U13f5).
                        .mt(px(8.))
                        .text_size(px(10.))
                        .line_height(px(LINE_10))
                        .text_color(muted)
                        .when(!modified.is_empty(), |d| {
                            d.tooltip(tooltip(modified.clone()))
                        })
                        .child(format!(
                            "Last modified: {}",
                            fmt_modified(&chrono::Local, Stamp::Text(&modified), types::now_ms())
                        )),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .child(label("Type", c))
                        .child(self.type_select(TypeSelect::Edit, cx)),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .child(label("Description", c))
                        .child(self.line_input(
                            Slot::AutoEditDescription,
                            "auto-edit-description".into(),
                            false,
                            false,
                            c,
                        )),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(label("Body", c))
                        .child(self.area_input(
                            Slot::AutoEditBody,
                            "auto-edit-body".into(),
                            None,
                            c,
                        )),
                );
        } else {
            d = d
                .child(div().child(label("Filename", c)).child(read_only(
                    e.filename.clone(),
                    true,
                    "rules-edit-filename".into(),
                )))
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(label("Body", c))
                        .child(self.area_input(
                            Slot::RulesEditBody,
                            "rules-edit-body".into(),
                            None,
                            c,
                        )),
                );
        }
        let can_save = e.can_save(section);
        let can_delete = e.can_delete();
        let delete_label = if e.deleting {
            "Deleting\u{2026}"
        } else {
            "Delete"
        };
        let save_label = if e.submitting {
            "Saving\u{2026}"
        } else {
            "Save"
        };
        d.when_some(e.error.clone(), |d, err| {
            d.child(form_error(format!("{sp}-edit-error"), err))
        })
        .when_some(e.conflict.clone(), |d, conflict| {
            d.child(
                tag("memory-save-conflict")
                    .id("memory-save-conflict")
                    .a11y_message(Message::Alert, Live::Assertive, conflict.clone())
                    .mt(px(8.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .line_height(px(LINE_11))
                    .text_color(h(step("amber-200")))
                    .child(div().flex_none().child(icon(
                        "AlertTriangle",
                        14.,
                        h(step("amber-400")),
                    )))
                    .child(div().min_w_0().flex_1().child(conflict))
                    .child(
                        hit("memory-save-conflict-reload")
                            .flex_none()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(a(step("amber-500"), 40.))
                            .px(px(8.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .line_height(px(LINE_11))
                            .text_color(h(step("amber-200")))
                            .cursor_pointer()
                            .hover(|d| d.bg(a(step("amber-500"), 20.)))
                            .child("Reload")
                            .pressable(Role::Button, "Reload", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(MemoryPage::ask_reload_conflict, cx)
                            }))
                            .a11y(),
                    )
                    .a11y(),
            )
        })
        .child(
            div()
                .mt(px(12.))
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(
                    danger(format!("{sp}-edit-delete"), delete_label, can_delete)
                        // page.tsx:717-731, :1025-1039: named by its text;
                        // `disabled={deleting || submitting}` (no tab stop).
                        .clickable_or_disabled(
                            !can_delete,
                            Role::Button,
                            delete_label,
                            c.accent,
                            cx.listener(move |this, _, _, cx| {
                                this.update_page(|p| p.ask_delete(section), cx)
                            }),
                        ),
                )
                .child(
                    primary(format!("{sp}-edit-save"), save_label, can_save, c)
                        // page.tsx:732-738, :1040-1046: named by its text;
                        // `disabled={!dirty || submitting}` (no tab stop).
                        // The ring is the foreground's, on the accent
                        // button.
                        .clickable_or_disabled(
                            !can_save,
                            Role::Button,
                            save_label,
                            c.foreground,
                            cx.listener(move |this, _, _, cx| {
                                this.act(|p| p.submit_edit(section), cx)
                            }),
                        ),
                ),
        )
    }

    /// The `confirm()` over the page (`claudius-dialog`): delete or
    /// reload-after-conflict.
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.inputs.as_ref()?.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            let ok = answer.ok();
            this.act(|p| p.answer_confirm(ok), cx)
        }))
    }
}
