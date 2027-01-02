//! [`SessionsScreen`]: the Sessions page and the one-session page on screen,
//! over a [`SessionsData`]. The shell keeps one, tells it the route
//! ([`sync`], after every state change), and draws it as the content area on
//! `/<ws>/sessions` and `/<ws>/sessions/<id>`. Its links go back through the
//! shell's redirect rules (`/?session=<id>` binds a chat tab, as the React
//! `router.push` does).
//!
//! The one-session page's transcript (`TranscriptViewer.tsx`) is a GPUI
//! `list` (virtualized, as the chat's): its rows are the viewer's, its
//! texts claudius-chat's markdown ([`MarkdownBlocks`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, ListRows, Live, Message, Messages as _, Pressable as _, Role};
use claudius_chat::markdown::MarkdownBlocks;
use claudius_dialog::{Answer, Ids, Look, PageDialog, Spec};
use claudius_gpui_theme::clamp::clamped_text;
use claudius_gpui_theme::part::Part;
use claudius_gpui_theme::selectable::selectable;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla};
use claudius_notifications::NotificationCenter;
use claudius_theme::{color, tailwind};
use claudius_workspaces_ui::types::shown_in_field;
use futures::StreamExt as _;
use gpui_kit::component::input::{Escape as InputEscape, Input, InputEvent, InputState};
use gpui_kit::component::{Icon, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Div, ElementId,
    Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ListAlignment, ListState, ParentElement as _, Render, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Task, WeakEntity, Window, assets::IconName, div, list, px,
};

use super::data::{SessionsChange, SessionsData};
use super::detail::{COPY_RESET_MS, CopyState, DetailCall, DetailEffect, SessionDetail};
use super::list::{EmptyState, ListCall, ListEffect, RowView, SessionsList, badge_count};
use super::transcript::{
    Block, COMPACTION_LABEL, Prose, Row, Shown, fold, prompt_prose, reply_prose, summary_parts,
};
use super::unread::CenterLink;
use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;
use crate::ui::Colors;

gpui_kit::actions!(
    sessions,
    [
        SelectNext,
        SelectPrev,
        SelectFirst,
        SelectLast,
        OpenSelected,
        FindSession,
        Dismiss
    ]
);

/// The screen's key context.
pub const CONTEXT: &str = "SessionsScreen";

/// The screen's keys: ↑ ↓ Home End move the selection, Enter opens it,
/// and Escape dismisses (the delete confirm's keys are `claudius-dialog`'s).
/// `nav.findSession` (⌘F by default) focuses the search box; it is a registry
/// shortcut, so the keymap binds it in this context (`shortcuts::bind`), under
/// the user's override.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrev, Some(CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(CONTEXT)),
        KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
    ]);
}

/// The page on screen.
#[derive(Clone, Debug)]
pub enum Page {
    None,
    List(Box<SessionsList>),
    Detail(Box<SessionDetail>),
}

/// The workspace the page belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    id: String,
    name: String,
    root: String,
}

/// How many prepared texts are kept before those off screen go.
const PROSE_KEPT: usize = 128;

pub struct SessionsScreen {
    data: Arc<dyn SessionsData>,
    shell: WeakEntity<Shell>,
    window: AnyWindowHandle,
    shell_focus: FocusHandle,
    focus: FocusHandle,
    page: Page,
    /// The route's workspace when [`Page::Detail`] opened (U21p6k).
    detail_workspace: String,
    /// Bumped with each new page: an answer for an older one is dropped.
    generation: u64,
    /// Bumped where the TS loads another document: that stops what the page
    /// before it was doing, which a route change doesn't (GF181).
    document: u64,
    scope: Option<Scope>,
    search: Entity<InputState>,
    rename: Entity<InputState>,
    dialog: Option<PageDialog>,
    content_timer: Option<Task<()>>,
    settle_timer: Option<Task<()>>,
    copy_timer: Option<Task<()>>,
    clock: Option<f64>,
    export_dir: Option<PathBuf>,
    /// The open compaction summaries, thinking and tool blocks, and the
    /// texts unfolded with "Show more".
    open: HashSet<String>,
    /// The list page's rows, drawn from their last picture until something
    /// [changed](Self::changed): the search box's caret blinks (GP06).
    rows: Part<SessionsScreen>,
    /// The theme of the last frame.
    theme: ThemeName,
    /// The one-session page's rows on screen (virtualized).
    transcript: ListRows,
    /// The page, rows and theme [`Self::transcript`] was last laid out for.
    transcript_for: Option<(u64, u64, ThemeName)>,
    /// The transcript's texts as `<Markdown>` gets them, by block.
    /// Each with the frame that drew it last.
    prose: HashMap<String, (Arc<Prose>, u64)>,
    frame: u64,
    md: MarkdownBlocks,
    /// The transcript rows whose last draw held a text still being parsed:
    /// their heights don't count yet (GF622, as the chat's).
    unparsed: Rc<RefCell<HashSet<usize>>>,
    /// The notifications center whose map badges the list's rows (U15a1),
    /// once the shell made it.
    notifications: CenterLink,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

/// Transcript rows laid out past each edge of the viewport (the chat's).
const TRANSCRIPT_OVERDRAW: f32 = 800.;

/// The viewer's text size (`text-sm`).
const TEXT_PX: f32 = 14.;

/// `Date.now()`.
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.)
}

impl SessionsScreen {
    /// The screen's own focus, where its keys are heard.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn new(
        data: Arc<dyn SessionsData>,
        shell: WeakEntity<Shell>,
        shell_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search titles… (n: names only)"));
        let rename = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(
                &search,
                |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.filter_changed(&text, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Page::List(l) = &mut this.page {
                            let effects = l.open_best();
                            this.run_list(effects, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe(
                &rename,
                |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        if let Page::Detail(d) = &mut this.page {
                            d.set_draft(&text);
                        }
                    }
                    InputEvent::PressEnter { .. } => this.save_rename(cx),
                    _ => {}
                },
            ),
        ];
        let mut changes = data.subscribe();
        let listen = cx.spawn(async move |this, cx| {
            while let Some(change) = changes.next().await {
                if this
                    .update(cx, |this, cx| this.on_change(change, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let unparsed: Rc<RefCell<HashSet<usize>>> = Rc::default();
        let transcript = ListState::new(0, ListAlignment::Top, px(TRANSCRIPT_OVERDRAW));
        transcript.set_item_measurement_readiness({
            let unparsed = unparsed.clone();
            move |ix, _| !unparsed.borrow().contains(&ix)
        });
        SessionsScreen {
            data,
            shell,
            window: window.window_handle(),
            shell_focus,
            focus: cx.focus_handle(),
            page: Page::None,
            detail_workspace: String::new(),
            generation: 0,
            document: 0,
            scope: None,
            search,
            rename,
            dialog: None,
            content_timer: None,
            settle_timer: None,
            copy_timer: None,
            clock: None,
            export_dir: None,
            open: HashSet::new(),
            rows: Part::new(Self::draw_rows, cx),
            theme: ThemeName::Dark,
            transcript: ListRows::new(transcript),
            transcript_for: None,
            prose: HashMap::new(),
            frame: 0,
            md: MarkdownBlocks::default(),
            unparsed,
            notifications: CenterLink::default(),
            _tasks: vec![listen],
            _subscriptions: subscriptions,
        }
    }

    // ---- reads (tests, the screenshots) ----------------------------------

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn list(&self) -> Option<&SessionsList> {
        match &self.page {
            Page::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn detail(&self) -> Option<&SessionDetail> {
        match &self.page {
            Page::Detail(d) => Some(d),
            _ => None,
        }
    }

    /// The one-session page's rows on screen.
    pub fn transcript_list(&self) -> &ListState {
        &self.transcript
    }

    /// The parsed state of a transcript text (`u:<row>` for a prompt,
    /// `t:<row>:<block>` for a reply's text, `fold:` before either while
    /// folded), while it has one.
    pub fn markdown_state(
        &self,
        key: &str,
    ) -> Option<Entity<gpui_kit::component::text::TextViewState>> {
        self.md.state(key)
    }

    /// How many of the transcript's texts are kept as prepared (for tests).
    pub fn prose_kept(&self) -> usize {
        self.prose.len()
    }

    /// What the transcript's markdown cache did.
    pub fn markdown_stats(&self) -> claudius_chat::markdown::MarkdownStats {
        self.md.stats()
    }

    /// Fixes the clock (the relative times), for tests and screenshots.
    pub fn set_clock(&mut self, now_ms: f64, cx: &mut Context<Self>) {
        self.clock = Some(now_ms);
        self.changed(cx);
    }

    /// Writes exports into `dir` instead of asking where.
    pub fn set_export_dir(&mut self, dir: PathBuf) {
        self.export_dir = Some(dir);
    }

    fn now(&self) -> f64 {
        self.clock.unwrap_or_else(now_ms)
    }

    fn now_year(&self) -> i32 {
        use chrono::{Datelike, TimeZone};
        match self.clock {
            Some(ms) => chrono::Local
                .timestamp_millis_opt(ms as i64)
                .single()
                .map_or_else(crate::tabs::current_year, |d| d.year()),
            None => crate::tabs::current_year(),
        }
    }

    // ---- the route --------------------------------------------------------

    /// The shell's route changed (or its workspaces did).
    ///
    /// A session's page under another workspace (`/<a>/sessions/<id>` to
    /// `/<b>/sessions/<id>`) is a new page: the TS's switch loads a new
    /// document (`select`, useWorkspaces.ts:157-181), so the transcript
    /// opens at its top and the open blocks close (U21p6k).
    fn sync_route(&mut self, route: &Route, scope: Option<Scope>, cx: &mut Context<Self>) {
        let root = scope.as_ref().map(|s| s.root.clone());
        self.scope = scope;
        match route {
            Route::Workspace {
                id,
                page: WorkspacePage::Sessions,
            } => {
                if let Page::List(l) = &mut self.page
                    && l.workspace_id() == id
                {
                    let effects = l.set_root(root.as_deref());
                    if !effects.is_empty() {
                        self.restart_content_timer(cx);
                    }
                    self.run_list(effects, cx);
                    return;
                }
                let mut list = SessionsList::new(id, root.as_deref());
                list.set_unread(self.notifications.per_session(id, cx));
                let effects = list.start();
                self.arrive(Page::List(Box::new(list)), cx);
                self.restart_content_timer(cx);
                self.run_list(effects, cx);
            }
            Route::Workspace {
                id: workspace,
                page: WorkspacePage::Session { id, dir },
            } => {
                if let Page::Detail(d) = &self.page
                    && self.detail_workspace == *workspace
                    && d.id() == id
                    && d.dir() == dir.as_deref()
                {
                    return;
                }
                let mut detail = SessionDetail::new(id, dir.as_deref());
                let effects = detail.load();
                self.detail_workspace.clone_from(workspace);
                self.arrive(Page::Detail(Box::new(detail)), cx);
                self.run_detail(effects, cx);
            }
            _ => {
                if !matches!(self.page, Page::None) {
                    self.page = Page::None;
                    self.generation += 1;
                    self.open.clear();
                    self.md.clear();
                    self.prose.clear();
                    self.content_timer = None;
                    self.settle_timer = None;
                    self.copy_timer = None;
                    // Hand the keyboard back to the shell.
                    let (focus, shell_focus, window) =
                        (self.focus.clone(), self.shell_focus.clone(), self.window);
                    cx.defer(move |cx| {
                        window
                            .update(cx, |_, window, cx| {
                                if focus.contains_focused(window, cx) {
                                    shell_focus.focus(window, cx);
                                }
                            })
                            .ok();
                    });
                }
            }
        }
    }

    /// A new page: fresh state (the React page remounts), the search box
    /// cleared, the keyboard on the screen.
    fn arrive(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.generation += 1;
        self.open.clear();
        self.md.clear();
        self.prose.clear();
        self.content_timer = None;
        self.settle_timer = None;
        self.copy_timer = None;
        let (focus, search, window) = (self.focus.clone(), self.search.clone(), self.window);
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    search.update(cx, |s, cx| s.set_value("", window, cx));
                    focus.focus(window, cx);
                })
                .ok();
        });
        self.changed(cx);
    }

    fn on_change(&mut self, change: SessionsChange, cx: &mut Context<Self>) {
        match (&mut self.page, change) {
            (Page::List(l), SessionsChange::List { dir }) => {
                if dir.is_none() || dir.as_deref() == l.root() {
                    let effects = l.changed();
                    self.run_list(effects, cx);
                }
            }
            (Page::Detail(d), SessionsChange::Session { id }) if id == d.id() => {
                let effects = d.load();
                self.run_detail(effects, cx);
            }
            _ => {}
        }
    }

    // ---- the unread badges (U15a1) ----------------------------------------

    /// Badges the list's rows from `center`'s map from now on: the shell
    /// hands over its notifications center when it makes it (see
    /// [`super::unread`]); the center's first change (the host the shell
    /// tells it in the same frame) is the first read.
    pub(crate) fn follow_notifications(
        &mut self,
        center: Entity<NotificationCenter>,
        cx: &mut Context<Self>,
    ) {
        let observe = cx.observe(&center, |this, _, cx| this.unread_moved(cx));
        self.notifications = CenterLink::new(center, observe);
    }

    /// The center changed: the list takes its workspace's counts when they
    /// moved (the provider's new context value re-rendering the page).
    fn unread_moved(&mut self, cx: &mut Context<Self>) {
        let Page::List(l) = &mut self.page else {
            return;
        };
        let unread = self.notifications.per_session(l.workspace_id(), cx);
        if *l.unread() == unread {
            return;
        }
        l.set_unread(unread);
        let effects = l.drive();
        self.run_list(effects, cx);
    }

    // ---- effects ----------------------------------------------------------

    fn open_url(&mut self, url: String, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // After this update: the shell's route change syncs this screen.
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| shell.open_url(&url, cx)).ok();
        });
    }

    /// Another document loaded (a workspace switch).
    pub(crate) fn document_loaded(&mut self) {
        self.document += 1;
    }

    /// Saves for the page of `generation`, which is told how it went.
    fn save(&self, generation: u64, filename: String, text: String, cx: &mut Context<Self>) {
        let fixed = self.export_dir.clone();
        let dialog = fixed.is_none().then(|| {
            let dir = std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Downloads"))
                .unwrap_or_else(std::env::temp_dir);
            cx.prompt_for_new_path(&dir, Some(&filename))
        });
        cx.spawn(async move |this, cx| {
            let path = match (fixed, dialog) {
                (Some(dir), _) => Some(dir.join(&filename)),
                (None, Some(rx)) => match rx.await {
                    Ok(Ok(Some(p))) => Some(p),
                    _ => None,
                },
                _ => None,
            };
            let Some(path) = path else {
                return;
            };
            let result = cx.background_spawn(async move {
                std::fs::write(&path, text)
                    .map(|()| path.display().to_string())
                    .map_err(|e| e.to_string())
            });
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    match &mut this.page {
                        Page::List(l) => l.saving(),
                        Page::Detail(d) => d.saving(),
                        Page::None => {}
                    }
                    this.changed(cx);
                }
            })
            .ok();
            let result = result.await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match &mut this.page {
                    Page::List(l) => l.saved(result),
                    Page::Detail(d) => d.saved(result),
                    Page::None => {}
                }
                this.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    fn new_chat(&self, text: String, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let start = |s: &mut Shell, cx: &mut Context<Shell>| {
                s.start_new_chat_with_text(&text, cx);
            };
            shell.update(cx, start).ok();
        });
    }

    /// What a reply does after its page (of `generation`) was left: the TS's
    /// handlers run on, so the file, the copy and the page to open still
    /// come. Its messages went with the page, and so does a refetch (GF181).
    fn list_left(&mut self, generation: u64, effects: Vec<ListEffect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                ListEffect::Open(url) => self.open_url(url, cx),
                ListEffect::Save { filename, text } => self.save(generation, filename, text, cx),
                ListEffect::NewChat(text) => self.new_chat(text, cx),
                ListEffect::Send(..) => {}
            }
        }
    }

    /// [`Self::list_left`] for a session's page.
    fn detail_left(&mut self, generation: u64, effects: Vec<DetailEffect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                DetailEffect::Open(url) => self.open_url(url, cx),
                DetailEffect::Save { filename, text } => self.save(generation, filename, text, cx),
                DetailEffect::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                DetailEffect::Send(..) | DetailEffect::ScheduleCopyReset => {}
            }
        }
    }

    fn run_list(&mut self, effects: Vec<ListEffect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                ListEffect::Send(call, request) => {
                    let fut = self.data.send(request);
                    let (generation, document) = (self.generation, self.document);
                    let sender = self.list().map(|l| l.workspace_id().to_owned());
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await.map_err(|e| e.to_string());
                        this.update(cx, |this, cx| {
                            if this.generation != generation {
                                let load = this.document != document;
                                if let Some(id) = sender
                                    && (!load || matches!(call, ListCall::Export { .. }))
                                {
                                    let more = SessionsList::new(&id, None).replied(call, reply);
                                    this.list_left(generation, more, cx);
                                }
                                return;
                            }
                            if let Page::List(l) = &mut this.page {
                                let more = l.replied(call, reply);
                                this.run_list(more, cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                ListEffect::Open(url) => self.open_url(url, cx),
                ListEffect::Save { filename, text } => {
                    self.save(self.generation, filename, text, cx);
                }
                ListEffect::NewChat(text) => self.new_chat(text, cx),
            }
        }
        if let Page::List(l) = &mut self.page {
            let more = l.drive();
            if !more.is_empty() {
                self.run_list(more, cx);
            }
        }
        self.changed(cx);
    }

    fn run_detail(&mut self, effects: Vec<DetailEffect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                DetailEffect::Send(DetailCall::Transcript { seq }, request) => {
                    let fut = self.data.transcript(request);
                    let generation = self.generation;
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await.map_err(|e| e.to_string());
                        this.update(cx, |this, cx| {
                            if this.generation == generation
                                && let Page::Detail(d) = &mut this.page
                            {
                                d.transcript_replied(seq, reply);
                                this.changed(cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                DetailEffect::Send(call, request) => {
                    let fut = self.data.send(request);
                    let (generation, document) = (self.generation, self.document);
                    let sender = self.detail().map(|d| SessionDetail::new(d.id(), d.dir()));
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await.map_err(|e| e.to_string());
                        this.update(cx, |this, cx| {
                            if this.generation != generation {
                                let load = this.document != document;
                                if let Some(mut sender) = sender
                                    && (!load || matches!(call, DetailCall::Export))
                                {
                                    let more = sender.replied(call, reply);
                                    this.detail_left(generation, more, cx);
                                }
                                return;
                            }
                            if let Page::Detail(d) = &mut this.page {
                                let renaming = d.renaming();
                                let more = d.replied(call, reply);
                                this.run_detail(more, cx);
                                // The rename box closed: keys back to the page.
                                if renaming && !this.detail().is_some_and(|d| d.renaming()) {
                                    this.refocus(cx);
                                }
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                DetailEffect::Open(url) => self.open_url(url, cx),
                DetailEffect::Save { filename, text } => {
                    self.save(self.generation, filename, text, cx);
                }
                DetailEffect::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if let Page::Detail(d) = &mut self.page {
                        let more = d.copied(Ok(()));
                        self.run_detail(more, cx);
                    }
                }
                DetailEffect::ScheduleCopyReset => self.restart_copy_timer(cx),
            }
        }
        self.changed(cx);
    }

    fn refocus(&self, cx: &mut Context<Self>) {
        let (focus, window) = (self.focus.clone(), self.window);
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| focus.focus(window, cx))
                .ok();
        });
    }

    // ---- the list's handlers ----------------------------------------------

    fn list_mut(&mut self) -> Option<&mut SessionsList> {
        match &mut self.page {
            Page::List(l) => Some(l),
            _ => None,
        }
    }

    fn filter_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(l) = self.list_mut() else {
            return;
        };
        if l.filter() == text {
            return;
        }
        l.set_filter(text);
        self.restart_content_timer(cx);
        self.restart_settle_timer(cx);
        self.run_list(Vec::new(), cx);
    }

    fn restart_content_timer(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.content_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Some(l) = this.list_mut() {
                    let effects = l.content_search_due();
                    this.run_list(effects, cx);
                }
            })
            .ok();
        }));
    }

    fn restart_settle_timer(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.settle_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Some(l) = this.list_mut() {
                    l.settle();
                    this.run_list(Vec::new(), cx);
                }
            })
            .ok();
        }));
    }

    fn restart_copy_timer(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.copy_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COPY_RESET_MS))
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                if let Page::Detail(d) = &mut this.page {
                    d.copy_reset();
                    this.changed(cx);
                }
            })
            .ok();
        }));
    }

    fn copy_conversation(&mut self, cx: &mut Context<Self>) {
        if let Page::Detail(d) = &mut self.page {
            if d.copy_state() == CopyState::Copying {
                return;
            }
            self.copy_timer = None;
            let effects = d.copy_conversation();
            self.run_detail(effects, cx);
        }
    }

    /// Types into the search box (as the keyboard would).
    pub fn type_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        self.filter_changed(text, cx);
    }

    fn list_action(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SessionsList) -> Vec<ListEffect>,
    ) {
        if let Some(l) = self.list_mut() {
            let effects = f(l);
            self.run_list(effects, cx);
        }
    }

    fn detail_action(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SessionDetail) -> Vec<DetailEffect>,
    ) {
        if let Page::Detail(d) = &mut self.page {
            let effects = f(d);
            self.run_detail(effects, cx);
        }
    }

    // ---- what a click or a key does, by name (the screenshots, tests) -----

    /// Selects the `i`-th listed row (as ↓ would reach it).
    pub fn select_row(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(l) = self.list_mut()
            && let Some(id) = l.filtered().get(i).map(|s| s.session_id.clone())
        {
            l.select(&id);
            self.changed(cx);
        }
    }

    /// "Search in transcripts".
    pub fn toggle_transcripts(&mut self, cx: &mut Context<Self>) {
        if let Some(l) = self.list_mut() {
            let on = l.search_transcripts();
            l.set_search_transcripts(!on);
        }
        self.restart_content_timer(cx);
        self.run_list(Vec::new(), cx);
    }

    /// A branch chip (`None`: "all").
    pub fn pick_branch(&mut self, branch: Option<&str>, cx: &mut Context<Self>) {
        self.list_action(cx, |l| {
            l.set_branch(branch);
            Vec::new()
        });
    }

    /// The `i`-th row's "Delete".
    pub fn ask_delete_row(&mut self, i: usize, cx: &mut Context<Self>) {
        self.list_action(cx, |l| {
            if let Some(id) = l.filtered().get(i).map(|s| s.session_id.clone()) {
                l.select(&id);
                l.ask_delete(&id);
            }
            Vec::new()
        });
    }

    /// Opens every compaction summary, thinking and tool block.
    pub fn open_all_blocks(&mut self, cx: &mut Context<Self>) {
        let Page::Detail(d) = &self.page else {
            return;
        };
        for row in d.rows() {
            match row {
                Row::Compaction { uuid, .. } => {
                    self.open.insert(format!("compaction:{uuid}"));
                }
                Row::Assistant { uuid, blocks } => {
                    for j in 0..blocks.len() {
                        self.open.insert(format!("block:{uuid}:{j}"));
                    }
                }
                _ => {}
            }
        }
        self.transcript.remeasure();
        self.changed(cx);
    }

    /// The pencil.
    pub fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_rename(window, cx);
    }

    /// The one-session page's "Delete".
    pub fn ask_delete_session(&mut self, cx: &mut Context<Self>) {
        self.detail_action(cx, |d| {
            d.ask_delete();
            Vec::new()
        });
    }

    /// "Raw" / "Pretty".
    pub fn toggle_raw(&mut self, cx: &mut Context<Self>) {
        self.detail_action(cx, |d| {
            d.toggle_raw();
            Vec::new()
        });
    }

    // ---- the detail's handlers --------------------------------------------

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Page::Detail(d) = &mut self.page else {
            return;
        };
        d.start_rename();
        let draft = d.title_draft().to_owned();
        self.rename.update(cx, |s, cx| {
            s.set_value(draft, window, cx);
            s.focus(window, cx);
        });
        self.changed(cx);
    }

    fn save_rename(&mut self, cx: &mut Context<Self>) {
        self.detail_action(cx, |d| d.save_rename());
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Page::Detail(d) = &mut self.page {
            d.cancel_rename();
            self.focus.focus(window, cx);
            self.changed(cx);
        }
    }

    fn answer_confirm(&mut self, yes: bool, cx: &mut Context<Self>) {
        match &mut self.page {
            Page::List(l) => {
                let effects = l.confirm_delete(yes);
                self.run_list(effects, cx);
            }
            Page::Detail(d) => {
                let effects = d.confirm_delete(yes);
                self.run_detail(effects, cx);
            }
            Page::None => {}
        }
    }

    // ---- keys -------------------------------------------------------------

    fn on_enter(&mut self, cx: &mut Context<Self>) {
        match &mut self.page {
            Page::List(l) if l.confirming_delete().is_some() => {
                self.answer_confirm(true, cx);
            }
            Page::List(l) => {
                let effects = l.open_selected();
                self.run_list(effects, cx);
            }
            Page::Detail(d) if d.confirming_delete() => {
                self.answer_confirm(true, cx);
            }
            _ => {}
        }
    }

    fn on_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.page {
            Page::List(l) if l.confirming_delete().is_some() => {
                self.answer_confirm(false, cx);
                return;
            }
            Page::Detail(d) if d.confirming_delete() => {
                self.answer_confirm(false, cx);
                return;
            }
            Page::Detail(d) if d.renaming() => {
                d.cancel_rename();
                self.focus.focus(window, cx);
            }
            _ => {}
        }
        self.changed(cx);
    }

    fn find_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::List(_)) {
            self.search.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
        }
    }
}

/// After every shell state change: the screen follows the route.
pub(crate) fn sync(shell: &Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.sessions.clone() else {
        return;
    };
    let state = shell.state();
    let route = state.route().clone();
    let scope = route.workspace().and_then(|id| {
        state
            .workspaces()
            .iter()
            .find(|w| w.id == id)
            .map(|w| Scope {
                id: w.id.clone(),
                name: w.display_name(),
                root: w.root_path.clone(),
            })
    });
    screen.update(cx, |screen, cx| screen.sync_route(&route, scope, cx));
}

impl Shell {
    /// Adds the sessions browser over `data` (the Sessions routes draw a
    /// placeholder without it).
    pub fn with_sessions(
        mut self,
        data: Arc<dyn SessionsData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shell = cx.weak_entity();
        let focus = self.focus.clone();
        self.sessions = Some(cx.new(|cx| SessionsScreen::new(data, shell, focus, window, cx)));
        self
    }

    /// The sessions browser, when the shell has one.
    pub fn sessions_screen(&self) -> Option<&Entity<SessionsScreen>> {
        self.sessions.as_ref()
    }
}

/// The shell made its notifications center: the Sessions page reads its
/// map (U15a1).
pub(crate) fn follow_notifications(
    shell: &Shell,
    center: &Entity<NotificationCenter>,
    cx: &mut Context<Shell>,
) {
    if let Some(screen) = shell.sessions.clone() {
        let center = center.clone();
        screen.update(cx, |s, cx| s.follow_notifications(center, cx));
    }
}

/// The content area on the Sessions routes, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell.sessions.clone().map(IntoElement::into_any_element)
}

// ---- drawing ---------------------------------------------------------------

/// A Tailwind step at an opacity (`bg-red-500/10`).
fn tw(name: &str, pct: f64) -> Hsla {
    let c = tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"));
    if pct >= 100. {
        hsla(c)
    } else {
        hsla(color::with_opacity(c, pct))
    }
}

/// The search box: `py-1 text-xs` (page.tsx:333).
const SEARCH_BOX: TextBox = TextBox::XS.pad(0., 4.);

fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn text_px<E: Styled>(size: f32, line: f32) -> impl Fn(E) -> E {
    move |d: E| d.text_size(px(size)).line_height(px(line))
}

fn dot(c: &Colors) -> Div {
    div().opacity(0.5).child("·").text_color(c.foreground)
}

/// A header button (`rounded-md border px-2 py-0.5`).
fn button(id: impl Into<ElementId>, selector: String, c: &Colors) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
}

/// [`button`] with the default hover.
fn plain_button(id: impl Into<ElementId>, selector: String, c: &Colors) -> gpui_kit::Stateful<Div> {
    let hover = c.panel;
    button(id, selector, c).hover(move |d| d.bg(hover))
}

impl Render for SessionsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self
            .shell
            .upgrade()
            .map_or(ThemeName::Dark, |s| s.read(cx).theme());
        if std::mem::replace(&mut self.theme, theme) != theme {
            self.rows.changed(cx);
        }
        self.sync_transcript(cx);
        self.transcript.follow_focus(window, cx);
        self.unparsed.borrow_mut().clear();
        // Last frame's rows drew their texts: the rest can go (GP08).
        self.md.evict(cx);
        if self.prose.len() > PROSE_KEPT {
            let last = self.frame;
            self.prose.retain(|_, (_, drawn)| *drawn == last);
        }
        self.frame += 1;
        let confirm = match &self.page {
            Page::List(l) => l.delete_question(),
            Page::Detail(d) if d.confirming_delete() => {
                Some(SessionDetail::DELETE_QUESTION.to_owned())
            }
            _ => None,
        }
        .map(confirm_spec);
        claudius_dialog::sync(&mut self.dialog, confirm, window, cx);
        let c = Colors::of(theme);
        let body = match &self.page {
            Page::List(_) => self.render_list(&c, window, cx),
            Page::Detail(_) => self.render_detail(&c, window, cx),
            Page::None => div().into_any_element(),
        };
        let dialog = self.dialog.as_ref().map(|d| {
            d.render(theme, cx, |this: &mut Self, answer: Answer, _, cx| {
                this.answer_confirm(answer.ok(), cx);
            })
        });
        div()
            .id("sessions-screen")
            .debug_selector(|| "sessions-screen".into())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .text_color(c.foreground)
            // List navigation would consume arrows and Home/End before
            // the detail page's focused scroller sees the key event.
            .when(matches!(self.page, Page::List(_)), |page| {
                page.on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                    if let Some(l) = this.list_mut() {
                        l.move_selection(true);
                        this.changed(cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                    if let Some(l) = this.list_mut() {
                        l.move_selection(false);
                        this.changed(cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                    if let Some(l) = this.list_mut() {
                        l.select_edge(false);
                        this.changed(cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                    if let Some(l) = this.list_mut() {
                        l.select_edge(true);
                        this.changed(cx);
                    }
                }))
            })
            // The one-session page's rows scroll for these keys, wherever in
            // the page the focus is (GF614).
            .on_key_down(cx.listener(|this, ev, window, cx| {
                let rows = matches!(&this.page, Page::Detail(d) if !d.show_raw());
                if rows && this.dialog.is_none() && this.transcript.scroll_key(ev, window) {
                    cx.stop_propagation();
                    this.changed(cx);
                }
            }))
            // A focused button or link takes its own Enter, as Space
            // (GF346); the page's opens the selected row.
            .on_action(cx.listener(|this, _: &OpenSelected, window, cx| {
                if this.focus.is_focused(window) {
                    this.on_enter(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.on_dismiss(window, cx)))
            .on_action(
                cx.listener(|this, _: &FindSession, window, cx| this.find_session(window, cx)),
            )
            .child(body)
            .children(dialog)
    }
}

impl SessionsScreen {
    /// The page shows something else now, its rows too.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.rows.changed(cx);
        cx.notify();
    }

    /// The search's clear button (page.tsx:336-345): `absolute right-1.5
    /// top-1/2 flex h-5 w-5 -translate-y-1/2 rounded`, 6 px from the box's
    /// right edge and 3 down, named by its `aria-label`, its `title` the
    /// tooltip; its `X` (`h-3 w-3`) takes the button's colour, muted, the
    /// foreground on hover. `setFilter("")`. Not gpui-component's
    /// `cleanable` button on the box's own 10 px end padding (U21p13n3).
    fn search_clear(&self, c: &Colors, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = c.foreground;
        div()
            .id("sessions-search-clear")
            .debug_selector(|| "sessions-search-clear".into())
            .pressable(Role::Button, "Clear search", c.accent)
            .absolute()
            .right(px(6.))
            .top(px((SEARCH_BOX.height() - 20.) / 2.))
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(c.muted)
            .hover(move |d| d.text_color(fg))
            .tooltip(tooltip("Clear search".into()))
            .child(Icon::new(IconName::X).size(px(12.)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.type_query("", window, cx);
                this.changed(cx);
            }))
            .a11y()
    }

    fn render_list(&self, c: &Colors, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Page::List(l) = &self.page else {
            return div().into_any_element();
        };
        let scoped = l.scoped().len();
        let muted = |s: String| div().flex_none().text_color(c.muted).child(s);
        let red = tw("red-400", 100.);
        let ws_name = self
            .scope
            .as_ref()
            .map(|s| (s.name.clone(), s.root.clone()));
        let header = div()
            .id("sessions-header")
            .debug_selector(|| "sessions-header".into())
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .gap(px(12.))
            .px(px(16.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel)
            .map(text_px(12., 16.))
            .child(
                div()
                    .id("sessions-back-chat")
                    .pressable(Role::Link, "Chat", c.accent)
                    .debug_selector(|| "sessions-back-chat".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(c.muted)
                    .hover(|d| d.text_color(c.foreground))
                    .child(icon(IconName::ArrowLeft, 14., c.muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.open_url("/".into(), cx)))
                    .a11y(),
            )
            .child(dot(c))
            .child(icon(IconName::FolderTree, 14., c.muted))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Sessions"),
            )
            .when_some(ws_name, |d, (name, root)| {
                d.child(
                    div()
                        .id("sessions-workspace")
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(name)
                        .tooltip(tooltip(root)),
                )
            })
            .child(muted(format!("({scoped})")))
            .when_some(l.unread_pill(), |d, (label, title)| {
                let on = l.filter_unread();
                d.child(
                    div()
                        .id("sessions-unread-filter")
                        .pressable(Role::Button, label.clone(), c.accent)
                        .toggle(on)
                        .debug_selector(|| "sessions-unread-filter".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_full()
                        .border_1()
                        .map(text_px(10., 12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.accent)
                        .when(on, |d| d.border_color(c.accent).bg(c.alpha(c.accent, 15.)))
                        .when(!on, |d| {
                            d.border_color(c.alpha(c.accent, 40.))
                                .hover(|d| d.bg(c.alpha(c.accent, 10.)))
                        })
                        .child(icon(IconName::Bell, 12., c.accent))
                        .child(label)
                        .tooltip(tooltip(title))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(l) = this.list_mut() {
                                l.toggle_unread_only();
                            }
                            this.run_list(Vec::new(), cx);
                        }))
                        .a11y(),
                )
            })
            .when(l.loading(), |d| d.child(muted("loading…".into())))
            .when(l.search_transcripts() && l.content_searching(), |d| {
                d.child(muted("searching transcripts…".into()))
            })
            .when_some(l.error(), |d, e| {
                d.child(
                    div()
                        .id("sessions-error")
                        .debug_selector(|| "sessions-error".into())
                        .min_w_0()
                        .truncate()
                        .text_color(red)
                        .child(e.to_owned())
                        .tooltip(tooltip(e.to_owned())),
                )
            })
            .when_some(l.action_error(), |d, e| {
                d.child(
                    div()
                        .id("sessions-action-error")
                        .a11y_message(Message::Alert, Live::Assertive, e.to_owned())
                        .debug_selector(|| "sessions-action-error".into())
                        .min_w_0()
                        .truncate()
                        .text_color(red)
                        .child(e.to_owned())
                        .tooltip(tooltip(e.to_owned())),
                )
            })
            .when_some(l.notice(), |d, n| {
                d.child(
                    div()
                        .debug_selector(|| "sessions-notice".into())
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(n.to_owned()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .child(
                        div()
                            .debug_selector(|| "sessions-search".into())
                            .relative()
                            .w_full()
                            .max_w(px(448.))
                            // `py-1 pl-8 pr-7 text-xs` (page.tsx:333): the
                            // text 33 px in (U21p13n), clear of the `pr-7`.
                            .child(
                                SEARCH_BOX
                                    .framed(
                                        Input::new(&self.search).aria_label("Search sessions"),
                                        c.border,
                                        c.panel_2,
                                    )
                                    .pl(px(32.))
                                    .pr(px(28.)),
                            )
                            // page.tsx:321: `pointer-events-none absolute
                            // left-2.5 top-1/2 -translate-y-1/2`, 10 px from
                            // the box's edge and 6 down; no hitbox, so a
                            // press on it reaches the box (U21p13n3).
                            .child(
                                div()
                                    .debug_selector(|| "sessions-search-icon".into())
                                    .absolute()
                                    .left(px(10.))
                                    .top(px((SEARCH_BOX.height() - 14.) / 2.))
                                    .size(px(14.))
                                    .child(icon(IconName::Search, 14., c.muted)),
                            )
                            .when(!self.search.read(cx).value().is_empty(), |d| {
                                d.child(self.search_clear(c, cx))
                            }),
                    )
                    .child(self.transcripts_toggle(l.search_transcripts(), c, cx)),
            )
            .child(
                plain_button("sessions-refresh", "sessions-refresh".into(), c)
                    .pressable(Role::Button, "Refresh", c.accent)
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.list_action(cx, |l| l.refresh())))
                    .a11y(),
            );

        let branches = l.branches();
        let branch_bar = (branches.len() > 1).then(|| {
            // `id`: by branch, as the web's `key` (GF594).
            let chip = |id: &str, sel: String, active: bool, c: &Colors| {
                div()
                    .id(ElementId::Name(format!("branch-chip-{id}").into()))
                    .debug_selector(move || sel.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .border_1()
                    .map(text_px(11., 16.))
                    .when(active, |d| d.border_color(c.accent).bg(c.panel_2))
                    .when(!active, |d| {
                        d.border_color(c.border)
                            .bg(c.panel)
                            .hover(|d| d.bg(c.panel_2))
                    })
            };
            div()
                .id("sessions-branches")
                .debug_selector(|| "sessions-branches".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(6.))
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .border_b_1()
                .border_color(c.border)
                .bg(c.alpha(c.panel, 30.))
                .child(
                    div()
                        .flex_none()
                        .map(text_px(10., 12.))
                        .text_color(c.muted)
                        .child("BRANCH"),
                )
                .child(
                    chip("", "branch-all".into(), l.branch().is_none(), c)
                        .pressable(Role::Button, "all", c.accent)
                        .toggle(l.branch().is_none())
                        .child("all")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.list_action(cx, |l| {
                                l.set_branch(None);
                                Vec::new()
                            })
                        }))
                        .a11y(),
                )
                .children(branches.into_iter().enumerate().map(|(i, (b, n))| {
                    let active = l.branch() == Some(b.as_str());
                    let pick = b.clone();
                    let label = format!("{b} {n}");
                    chip(&b, format!("branch-{i}"), active, c)
                        .pressable(Role::Button, label, c.accent)
                        .toggle(active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let pick = pick.clone();
                            this.list_action(cx, move |l| {
                                l.set_branch(Some(&pick));
                                Vec::new()
                            })
                        }))
                        .child(div().font_family(fonts::MONO).child(b))
                        .child(
                            div()
                                .ml(px(4.))
                                .map(text_px(10., 12.))
                                .text_color(c.muted)
                                .child(n.to_string()),
                        )
                        .a11y()
                }))
                .a11y()
                .keyboard_scroll(c.accent)
        });

        let rows = StyleRefinement::default().flex_1().min_h_0().w_full();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(header)
            .children(branch_bar)
            .child(self.rows.sized(rows))
            .into_any_element()
    }

    /// The list page's rows, or why there are none, and "Load more".
    fn draw_rows(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Page::List(l) = &self.page else {
            return div().into_any_element();
        };
        let c = &Colors::of(self.theme);
        let empty = l.empty_state();
        let list_body = match &empty {
            Some(state) => self.empty_state(state, c, cx),
            None => div()
                .flex()
                .flex_col()
                .children(
                    l.rows(self.now(), self.now_year())
                        .into_iter()
                        .enumerate()
                        .map(|(i, r)| self.row(i, r, c, cx)),
                )
                .into_any_element(),
        };
        let load_more = l.load_more_button().map(|enabled| {
            let label = if enabled {
                "Load more sessions"
            } else {
                "Loading…"
            };
            div().mt(px(12.)).mb(px(12.)).flex().justify_center().child(
                plain_button("sessions-load-more", "sessions-load-more".into(), c)
                    .px(px(12.))
                    .py(px(4.))
                    .text_color(c.muted)
                    .when(!enabled, |d| d.opacity(0.4))
                    .child(label)
                    // `disabled={loading}`: out of the Tab order meanwhile.
                    .clickable_or_disabled(
                        !enabled,
                        Role::Button,
                        label,
                        c.accent,
                        cx.listener(|this, _, _, cx| this.list_action(cx, |l| l.load_more())),
                    ),
            )
        });
        div()
            .id("sessions-list")
            .debug_selector(|| "sessions-list".into())
            .size_full()
            .overflow_y_scroll()
            .child(list_body)
            .children(load_more)
            // Tab shows the control it focuses (GF613).
            .a11y()
            .keyboard_scroll(c.accent)
            .into_any_element()
    }

    fn transcripts_toggle(&self, on: bool, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("sessions-search-transcripts")
            .pressable(Role::CheckBox, "Search in transcripts", c.accent)
            .cursor_pointer()
            .toggle(on)
            .debug_selector(|| "sessions-search-transcripts".into())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(l) = this.list_mut() {
                    l.set_search_transcripts(!on);
                }
                this.restart_content_timer(cx);
                this.run_list(Vec::new(), cx);
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .map(text_px(11., 16.))
            .text_color(c.muted)
            .hover(|d| d.text_color(c.foreground))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(12.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(if on { c.accent } else { c.border })
                    .when(on, |d| {
                        d.bg(c.accent)
                            .child(icon(IconName::Check, 10., Colors::white()))
                    }),
            )
            .child("Search in transcripts")
            .tooltip(tooltip("Also search inside message transcripts".into()))
            .a11y()
            .into_any_element()
    }

    fn empty_state(&self, state: &EmptyState, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .debug_selector(|| "sessions-search-status".into())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .py(px(64.))
            .map(text_px(14., 20.))
            .text_color(c.muted)
            .child(state.message())
            .when_some(state.button(), |d, label| {
                d.child(
                    plain_button("sessions-search-older", "sessions-search-older".into(), c)
                        .pressable(Role::Button, label, c.accent)
                        .px(px(12.))
                        .py(px(4.))
                        .map(text_px(12., 16.))
                        .child(label)
                        .on_click(
                            cx.listener(|this, _, _, cx| {
                                this.list_action(cx, |l| l.search_older())
                            }),
                        )
                        .a11y(),
                )
            })
            .into_any_element()
    }

    fn row(&self, i: usize, r: RowView, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        claudius_a11y::rows::count(1);
        let id = r.id.clone();
        let unread = r.unread;
        let sep = || div().opacity(0.5).child("·");
        let meta = div()
            .mt(px(2.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .map(text_px(11., 16.))
            .text_color(c.muted)
            .child(div().child(r.relative.clone()))
            .child(sep())
            .child(div().child(r.bytes.clone()))
            .when_some(r.branch.clone(), |d, b| {
                d.child(sep())
                    .child(div().font_family(fonts::MONO).child(b))
            })
            .when_some(r.cwd.clone(), |d, cwd| {
                d.child(sep()).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .child(cwd),
                )
            })
            .when_some(r.worktree.clone(), |d, w| {
                d.child(sep()).child(
                    div()
                        .debug_selector({
                            let s = format!("session-worktree-{i}");
                            move || s.clone()
                        })
                        .min_w_0()
                        .truncate()
                        .child(format!("worktree {w}")),
                )
            })
            .when(r.transcript_missing, |d| {
                d.child(sep()).child(
                    div()
                        .debug_selector({
                            let s = format!("session-missing-{i}");
                            move || s.clone()
                        })
                        .text_color(tw("amber-400", 100.))
                        .child("no transcript"),
                )
            })
            .when_some(r.account.clone(), |d, a| {
                d.child(sep()).child(
                    div()
                        .id(ElementId::Name(format!("account-{id}").into()))
                        .debug_selector({
                            let s = format!("session-account-{i}");
                            move || s.clone()
                        })
                        .min_w_0()
                        .truncate()
                        .child(a.clone())
                        .tooltip(tooltip(format!("This session runs under account: {a}"))),
                )
            });
        let title_line = div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .map(text_px(14., 20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(r.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .map(text_px(10., 14.))
                    .font_family(fonts::MONO)
                    .text_color(c.muted)
                    .child(r.short_id.clone()),
            )
            .when(unread > 0, |d| {
                d.child(
                    div()
                        .id(ElementId::Name(format!("unread-{id}").into()))
                        .debug_selector({
                            let s = format!("session-row-unread-{i}");
                            move || s.clone()
                        })
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .map(text_px(9., 10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(c.alpha(c.accent, 85.))
                        .text_color(c.background)
                        .child(format!("{} new", badge_count(unread)))
                        .tooltip(tooltip(format!(
                            "{unread} new notification{} — open the session to clear",
                            if unread == 1 { "" } else { "s" }
                        ))),
                )
            });
        let open_id = id.clone();
        let main = div()
            .id(ElementId::Name(format!("open-{id}").into()))
            .pressable(Role::Link, r.title.clone(), c.accent)
            .debug_selector({
                let s = format!("session-open-{i}");
                move || s.clone()
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = open_id.clone();
                this.list_action(cx, |l| l.open(&id))
            }))
            .flex_1()
            .min_w_0()
            .child(title_line)
            .child(meta)
            .when_some(r.first_prompt.clone(), |d, p| {
                // `line-clamp-2` (sessions/page.tsx:517), Chromium's last
                // line.
                d.child(
                    div()
                        .mt(px(4.))
                        .map(text_px(12., 16.))
                        .text_color(c.muted)
                        .child(clamped_text(p, 2)),
                )
            })
            .when_some(r.snippet.clone(), |d, s| {
                d.child(
                    div()
                        .debug_selector({
                            let s = format!("session-snippet-{i}");
                            move || s.clone()
                        })
                        .mt(px(4.))
                        .flex()
                        .gap(px(4.))
                        .items_start()
                        .map(text_px(12., 16.))
                        .text_color(c.muted)
                        .child(
                            div()
                                .flex_none()
                                .px(px(4.))
                                .rounded(px(4.))
                                .bg(c.panel_2)
                                .map(text_px(10., 14.))
                                .text_color(c.accent)
                                .child("IN TRANSCRIPT"),
                        )
                        // `line-clamp-2` (sessions/page.tsx:528).
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .font_family(fonts::MONO)
                                .child(clamped_text(s, 2)),
                        ),
                )
            })
            .a11y();
        let shown = r.selected;
        let action = |name: &str, label: &'static str, danger: bool| {
            let sel = format!("session-{name}-{i}");
            div()
                .id(ElementId::Name(format!("{name}-{id}").into()))
                .debug_selector(move || sel.clone())
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .map(text_px(11., 14.))
                .when(!danger, |d| {
                    d.border_color(c.border)
                        .bg(c.panel_2)
                        .hover(|d| d.bg(c.panel))
                })
                .when(danger, |d| {
                    d.border_color(tw("red-500", 30.))
                        .bg(tw("red-500", 10.))
                        .text_color(tw("red-300", 100.))
                        .hover(|d| d.bg(tw("red-500", 20.)))
                })
                .child(label)
        };
        let (resume_id, export_id, delete_id) = (id.clone(), id.clone(), id.clone());
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .when(!shown, |d| {
                d.opacity(0.).group_hover("session-row", |s| s.opacity(1.))
            })
            .when(r.has_draft, |d| {
                let id = id.clone();
                d.child(
                    action("draft", "Open draft", false)
                        .pressable(Role::Button, "Open draft", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = id.clone();
                            this.list_action(cx, |l| l.open_draft(&id))
                        }))
                        .a11y(),
                )
            })
            .child(
                action("resume", "Resume", false)
                    .pressable(Role::Button, "Resume", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = resume_id.clone();
                        this.list_action(cx, |l| l.resume(&id))
                    }))
                    .a11y(),
            )
            .child(
                action("export", "Export", false)
                    .pressable(Role::Button, "Export", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = export_id.clone();
                        this.list_action(cx, |l| l.export(&id))
                    }))
                    .a11y(),
            )
            .child(
                action("delete", "Delete", true)
                    .pressable(Role::Button, "Delete", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = delete_id.clone();
                        this.list_action(cx, |l| {
                            l.ask_delete(&id);
                            Vec::new()
                        })
                    }))
                    .a11y(),
            );
        let select_id = id.clone();
        div()
            .id(ElementId::Name(format!("row-{id}").into()))
            .debug_selector({
                let s = format!("session-row-{i}");
                move || s.clone()
            })
            .group("session-row")
            .flex()
            .items_start()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .relative()
            .border_b_1()
            .border_color(c.border)
            .when(unread > 0, |d| {
                // `border-l-2 border-l-[var(--accent)]`.
                d.bg(c.alpha(c.accent, 5.)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(c.accent),
                )
            })
            .when(shown, |d| d.bg(c.alpha(c.panel_2, 60.)))
            .hover(|d| d.bg(c.alpha(c.panel, 40.)))
            .child(main)
            .child(actions)
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(l) = this.list_mut() {
                        l.select(&select_id);
                        this.changed(cx);
                    }
                }),
            )
            .into_any_element()
    }

    fn render_detail(&self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Page::Detail(d) = &self.page else {
            return div().into_any_element();
        };
        // The title came while the box was open with nothing typed (GF668).
        if d.renaming() && self.rename.read(cx).value().as_ref() != shown_in_field(d.title_draft())
        {
            let title = shown_in_field(d.title_draft());
            self.rename
                .update(cx, |s, cx| s.set_value(title, window, cx));
        }
        let red = tw("red-400", 100.);
        let title_part = if d.renaming() {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .debug_selector(|| "session-rename-input".into())
                        .w(px(260.))
                        .on_action(cx.listener(|this, _: &InputEscape, window, cx| {
                            this.cancel_rename(window, cx)
                        }))
                        // `px-2 py-0.5 text-xs` ([id]/page.tsx:217, U21p13n).
                        .child(TextBox::XS.pad(8., 2.).framed(
                            Input::new(&self.rename).aria_label("Session title"),
                            c.border,
                            c.panel_2,
                        )),
                )
                .child(
                    div()
                        .id("session-rename-save")
                        .pressable(Role::Button, "Save", c.accent)
                        .debug_selector(|| "session-rename-save".into())
                        .text_color(c.accent)
                        .hover(|d| d.underline())
                        .child("Save")
                        .on_click(cx.listener(|this, _, _, cx| this.save_rename(cx)))
                        .a11y(),
                )
                .child(
                    div()
                        .id("session-rename-cancel")
                        .pressable(Role::Button, "Cancel", c.accent)
                        .debug_selector(|| "session-rename-cancel".into())
                        .text_color(c.muted)
                        .hover(|d| d.underline())
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_rename(window, cx)))
                        .a11y(),
                )
        } else {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .debug_selector(|| "session-title".into())
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(d.title(self.now_year())),
                )
                .child(
                    div()
                        .id("session-rename")
                        .pressable(Role::Button, "Rename", c.accent)
                        .debug_selector(|| "session-rename".into())
                        .flex_none()
                        .p(px(2.))
                        .rounded(px(4.))
                        .hover(|d| d.bg(c.panel_2))
                        .child(icon(IconName::Pen, 12., c.muted))
                        .tooltip(tooltip("Rename".into()))
                        .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx)))
                        .a11y(),
                )
        };
        let header_button =
            |name: &'static str, glyph: IconName, label: &'static str, c: &Colors| {
                plain_button(name, name.to_owned(), c)
                    .child(icon(glyph, 12., c.foreground))
                    .child(label)
            };
        let raw_label = if d.show_raw() { "Pretty" } else { "Raw" };
        let copy_state = d.copy_state();
        let copy_label = copy_state.label();
        let copying = copy_state == CopyState::Copying;
        let copy_failed = copy_state == CopyState::Failed;
        let copy_tooltip = d.copy_tooltip().into_owned();
        // The button's new name, or why it failed.
        let said = match copy_state {
            CopyState::Copied => copy_label.to_owned(),
            CopyState::Failed => copy_tooltip.clone(),
            CopyState::Idle | CopyState::Copying => String::new(),
        };
        let copy_icon = match copy_state {
            CopyState::Copied => icon(IconName::Check, 12., tw("emerald-400", 100.)),
            CopyState::Failed => icon(IconName::Copy, 12., tw("red-300", 100.)),
            CopyState::Idle | CopyState::Copying => icon(IconName::Copy, 12., c.foreground),
        };
        let actions = div()
            .ml_auto()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .child(
                button("session-resume", "session-resume".into(), c)
                    .pressable(Role::Button, "Resume", c.accent)
                    .bg(c.alpha(c.accent, 10.))
                    .text_color(c.accent)
                    .hover(|d| d.bg(c.alpha(c.accent, 20.)))
                    .child(icon(IconName::Play, 12., c.accent))
                    .child("Resume")
                    .on_click(cx.listener(|this, _, _, cx| this.detail_action(cx, |d| d.resume())))
                    .a11y(),
            )
            .child(
                header_button("session-fork", IconName::GitBranch, "Fork", c)
                    .pressable(Role::Button, "Fork", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.detail_action(cx, |d| d.fork())))
                    .a11y(),
            )
            .child(
                plain_button(
                    "session-copy-conversation",
                    "session-copy-conversation".into(),
                    c,
                )
                .when(copy_failed, |b| {
                    b.border_color(tw("red-500", 30.))
                        .text_color(tw("red-300", 100.))
                })
                .when(copying, |b| b.opacity(0.6))
                .child(copy_icon)
                .child(copy_label)
                .tooltip(tooltip(copy_tooltip))
                // `disabled={copyState === "copying"}`.
                .clickable_or_disabled(
                    copying,
                    Role::Button,
                    copy_label,
                    c.accent,
                    cx.listener(|this, _, _, cx| this.copy_conversation(cx)),
                )
                .a11y_live(Live::Polite, said),
            )
            .child(
                header_button("session-export", IconName::Download, "Export", c)
                    .pressable(Role::Button, "Export", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.detail_action(cx, |d| d.export())))
                    .a11y(),
            )
            .child(
                plain_button("session-raw", "session-raw".into(), c)
                    .pressable(Role::Button, raw_label, c.accent)
                    .when(d.show_raw(), |b| b.bg(c.panel))
                    .child(icon(IconName::FileBraces, 12., c.foreground))
                    .child(raw_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.detail_action(cx, |d| {
                            d.toggle_raw();
                            Vec::new()
                        })
                    }))
                    .a11y(),
            )
            .child(
                button("session-delete", "session-delete".into(), c)
                    .pressable(Role::Button, "Delete", c.accent)
                    .border_color(tw("red-500", 30.))
                    .bg(tw("red-500", 10.))
                    .text_color(tw("red-300", 100.))
                    .hover(|d| d.bg(tw("red-500", 20.)))
                    .child(icon(IconName::Trash, 12., tw("red-300", 100.)))
                    .child("Delete")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.detail_action(cx, |d| {
                            d.ask_delete();
                            Vec::new()
                        })
                    }))
                    .a11y(),
            );
        let header = div()
            .id("session-header")
            .debug_selector(|| "session-header".into())
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .gap(px(12.))
            .px(px(16.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel)
            .map(text_px(12., 16.))
            .child(
                div()
                    .id("session-back")
                    .pressable(Role::Link, "Sessions", c.accent)
                    .debug_selector(|| "session-back".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(c.muted)
                    .hover(|d| d.text_color(c.foreground))
                    .child(icon(IconName::ArrowLeft, 14., c.muted))
                    .child("Sessions")
                    .on_click(cx.listener(|this, _, _, cx| this.open_url("/sessions".into(), cx)))
                    .a11y(),
            )
            .child(dot(c))
            .child(title_part)
            .child(
                div()
                    .flex_none()
                    .map(text_px(10., 14.))
                    .font_family(fonts::MONO)
                    .text_color(c.muted)
                    .child(crate::tabs::short_id(d.id())),
            )
            .when_some(d.error(), |h, e| {
                h.child(
                    div()
                        .id("session-detail-error")
                        .a11y_message(Message::Alert, Live::Assertive, e.to_owned())
                        .debug_selector(|| "session-detail-error".into())
                        .min_w_0()
                        .truncate()
                        .text_color(red)
                        .child(e.to_owned()),
                )
            })
            .when_some(d.notice(), |h, n| {
                h.child(
                    div()
                        .debug_selector(|| "session-notice".into())
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(n.to_owned()),
                )
            })
            .when(d.loading(), |h| {
                h.child(div().flex_none().text_color(c.muted).child("loading…"))
            })
            .child(actions);
        let meta = d.meta();
        let meta_bar = (!meta.is_empty()).then(|| {
            let mono = |i: usize, s: &str| {
                i == 0 && !s.starts_with("updated ") && !s.starts_with("created ")
            };
            div()
                .debug_selector(|| "session-meta".into())
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(8.))
                .border_b_1()
                .border_color(c.border)
                .bg(c.alpha(c.panel, 40.))
                .map(text_px(11., 16.))
                .text_color(c.muted)
                .children(meta.into_iter().enumerate().map(|(i, s)| {
                    div()
                        .when(mono(i, &s) || s.starts_with("branch: "), |d| {
                            d.font_family(fonts::MONO)
                        })
                        .child(s)
                }))
        });
        let partial = d.history_error().map(|e| {
            const MSG: &str = "Showing only the messages since the last compaction. The earlier ones couldn't be read.";
            div()
                .id("session-history-partial")
                .a11y_message(Message::Status, Live::Polite, MSG)
                .debug_selector(|| "session-history-partial".into())
                .flex_none()
                .px(px(16.))
                .py(px(6.))
                .border_b_1()
                .border_color(c.border)
                .bg(tw("amber-500", 10.))
                .map(text_px(11., 16.))
                .text_color(tw("amber-300", 100.))
                .child(MSG)
                .tooltip(tooltip(e.to_owned()))
        });
        let body = if d.show_raw() {
            div()
                .debug_selector(|| "session-raw-text".into())
                // `whitespace-pre`: as wide as its longest line, so that
                // the body scrolls sideways to it (GF272). GPUI counts only
                // the box itself, so it isn't the web's centred column.
                .flex_none()
                .min_w_full()
                .whitespace_nowrap()
                .px(px(16.))
                .py(px(24.))
                .font_family(fonts::MONO)
                .map(text_px(10.5, 16.))
                .text_color(c.muted)
                .child(selectable("session-raw-copy", d.raw()))
                .into_any_element()
        } else {
            // `TranscriptViewer`'s `space-y-6 px-4 py-6` column, one list
            // item a row (`transcript_item`).
            div()
                .debug_selector(|| "session-transcript".into())
                .relative()
                .size_full()
                .child(
                    list(
                        self.transcript.state().clone(),
                        cx.processor(Self::transcript_item),
                    )
                    .size_full()
                    .py(px(24.)),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .w(px(12.))
                        .child(gpui_kit::component::scroll::Scrollbar::vertical(
                            self.transcript.state(),
                        )),
                )
                .into_any_element()
        };
        let raw = d.show_raw();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(header)
            .children(meta_bar)
            .children(partial)
            .child(
                div()
                    .id("session-body")
                    .flex_1()
                    .min_h_0()
                    .when(raw, |d| d.flex().items_start().overflow_scroll())
                    .child(body)
                    .a11y()
                    .keyboard_scroll(c.accent),
            )
            .into_any_element()
    }

    /// Lays the list out afresh for a new page, new rows or a new theme.
    /// A reload of the same page keeps the reader's place (React re-renders
    /// the same viewer): the rows it had are measured again and new ones
    /// appended; fewer rows start over.
    fn sync_transcript(&mut self, cx: &App) {
        let Page::Detail(d) = &self.page else {
            return;
        };
        let now = (self.generation, d.revision(), self.theme);
        let Some(was) = self.transcript_for.replace(now) else {
            self.transcript.reset(d.rows().len(), cx);
            return;
        };
        if was == now {
            return;
        }
        let (old, new) = (self.transcript.item_count(), d.rows().len());
        if (was.0, was.1) != (now.0, now.1) {
            self.prose.clear();
        }
        // (A splice at 0 would move the scroll top past what it inserts.)
        if was.0 != now.0 || new < old || old == 0 {
            self.transcript.reset(new, cx);
            return;
        }
        self.transcript.remeasure_items(0..old);
        if new > old {
            self.transcript.splice(old..old, new - old, cx);
        }
    }

    /// Opens or closes a block of row `ix` (a summary, thinking, a tool
    /// call, a folded text); the row is measured again.
    fn toggle_open(&mut self, key: String, ix: usize, cx: &mut Context<Self>) {
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        self.transcript.remeasure_items(ix..ix + 1);
        self.changed(cx);
    }

    /// List item `ix`: row `ix` in the viewer's column (`mx-auto w-full
    /// max-w-4xl px-4`, `space-y-6` above every row but the first).
    fn transcript_item(
        &mut self,
        ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(d) = self.detail() else {
            return div().into_any_element();
        };
        let rows = d.shared_rows();
        let rewinding = d.rewinding().map(str::to_owned);
        let Some(row) = rows.get(ix) else {
            return div().into_any_element();
        };
        let c = Colors::of(self.theme);
        self.unparsed.borrow_mut().remove(&ix);
        let el = self.transcript_row(ix, row, rewinding.as_deref(), &c, cx);
        let item = div()
            .w_full()
            .px(px(16.))
            .when(ix > 0, |d| d.pt(px(24.)))
            .child(div().mx_auto().w_full().max_w(px(896.)).child(el));
        self.transcript.row(ix, item).into_any_element()
    }

    /// A `<Markdown>` text of row `ix` (`u:<ix>` / `t:<ix>:<block>`), as
    /// the chat draws it: the pre-passes, the depth cap's plain text, the
    /// chat's fold behind "Show more" (`fold_key` in [`Self::open`] once
    /// clicked).
    #[allow(clippy::too_many_arguments)]
    fn prose_el(
        &mut self,
        ix: usize,
        key: String,
        fold_key: String,
        text: &str,
        reply: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (prose, drawn) = self.prose.entry(key.clone()).or_insert_with(|| {
            let prose = if reply {
                reply_prose(text)
            } else {
                prompt_prose(text)
            };
            (Arc::new(prose), 0)
        });
        *drawn = self.frame;
        let prose = prose.clone();
        let shown = fold(&prose, self.open.contains(&fold_key));
        let (md_key, md_text) = match &shown {
            Shown::Folded { text, .. } => (format!("fold:{key}"), text.clone()),
            _ => (key.clone(), prose.text.clone()),
        };
        let md = if prose.too_deep {
            plain_fallback(&md_text, &prose.text, c)
        } else {
            let el = self
                .md
                .element(&md_key, &md_text, reply, self.theme, TEXT_PX, cx);
            if self.md.unparsed(&md_key, cx) {
                self.unparsed.borrow_mut().insert(ix);
            }
            // I45: text markdown-rs panicked on shows as it is, with the note.
            if self.md.parse_failed(&md_key, cx) {
                unformattable(el, c)
            } else {
                el
            }
        };
        let (label, less) = match shown {
            Shown::Whole => return md,
            Shown::Expanded => ("Show less".to_owned(), true),
            Shown::Folded { hidden_bytes, .. } => (
                format!("Show more ({})", claudius_chat::view::kb(hidden_bytes)),
                false,
            ),
        };
        let foreground = c.foreground;
        div()
            .flex()
            .flex_col()
            .child(md)
            .child(
                div().flex().child(
                    div()
                        .id(ElementId::Name(format!("fold-{fold_key}").into()))
                        .pressable(Role::Button, label.clone(), c.accent)
                        .disclosure(less)
                        .debug_selector(move || {
                            if less {
                                "transcript-fold-less".into()
                            } else {
                                "transcript-fold-more".into()
                            }
                        })
                        .mt(px(4.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.panel_2)
                        .map(text_px(11., 16.))
                        .text_color(c.muted)
                        .hover(move |s| s.text_color(foreground))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !less {
                                this.md.takes_place_of(&key, &format!("fold:{key}"), cx);
                            }
                            this.toggle_open(fold_key.clone(), ix, cx)
                        }))
                        .a11y(),
                ),
            )
            .into_any_element()
    }

    fn transcript_row(
        &mut self,
        i: usize,
        row: &Row,
        rewinding: Option<&str>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            Row::Compaction {
                uuid,
                stats,
                summary,
            } => {
                // `SystemPill`'s `CompactBoundaryDivider` (SystemPill.tsx:
                // 386-452), drawn as the chat's (claudius-chat `system`).
                let key = format!("compaction:{uuid}");
                let expanded = self.open.contains(&key);
                let has_summary = summary.as_ref().is_some_and(|s| !s.is_empty());
                let parts = summary
                    .as_deref()
                    .filter(|_| expanded && has_summary)
                    .map(summary_parts);
                let line = || div().h(px(1.)).flex_1().bg(c.border);
                div()
                    .debug_selector({
                        let s = format!("transcript-compaction-{i}");
                        move || s.clone()
                    })
                    .w_full()
                    .flex()
                    .flex_col()
                    .map(text_px(11., 16.))
                    .text_color(c.muted)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(line())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon(IconName::GitMerge, 14., tw("violet-400", 100.)))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(COMPACTION_LABEL),
                                    )
                                    .when_some(stats.clone(), |d, s| {
                                        d.child(div().opacity(0.7).child(format!("· {s}")))
                                    })
                                    .when(has_summary, |d| {
                                        let a11y_label = if expanded {
                                            "hide summary"
                                        } else {
                                            "show summary"
                                        };
                                        d.child(
                                            div()
                                                .id(ElementId::Name(
                                                    format!("summary-{uuid}").into(),
                                                ))
                                                .pressable(Role::Button, a11y_label, c.accent)
                                                .disclosure(expanded)
                                                .debug_selector({
                                                    let s = format!("transcript-summary-{i}");
                                                    move || s.clone()
                                                })
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(c.border)
                                                .bg(c.panel_2)
                                                .map(text_px(10., 14.))
                                                .hover(|d| d.bg(c.panel))
                                                .child(if expanded {
                                                    "▾ hide summary"
                                                } else {
                                                    "▸ show summary"
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_open(key.clone(), i, cx)
                                                }))
                                                .a11y(),
                                        )
                                    }),
                            )
                            .child(line()),
                    )
                    .when_some(parts, |d, parts| {
                        d.child(
                            div()
                                .debug_selector(|| "compact-summary-body".into())
                                .mt(px(8.))
                                .p(px(12.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(c.border)
                                .bg(c.alpha(c.panel, 40.))
                                .map(text_px(11., 20.))
                                .text_color(c.alpha(c.foreground, 80.))
                                .whitespace_normal()
                                .when(!parts.tools.is_empty(), |d| {
                                    d.child(compact_tools(&parts.tools, c))
                                })
                                .child(parts.body),
                        )
                    })
                    .into_any_element()
            }
            Row::System { text, .. } => div()
                .debug_selector({
                    let s = format!("transcript-system-{i}");
                    move || s.clone()
                })
                .map(text_px(11., 16.))
                .text_color(c.muted)
                .child(div().opacity(0.6).child(text.clone()))
                .into_any_element(),
            Row::User { uuid, text } => {
                let busy = rewinding == Some(uuid.as_str());
                let rewind_uuid = uuid.clone();
                // `userText === "" ? userText : <Markdown …>`
                // (TranscriptViewer.tsx:158).
                let body = (!text.is_empty()).then(|| {
                    self.prose_el(
                        i,
                        format!("u:{i}"),
                        format!("fold:{uuid}:u"),
                        text,
                        false,
                        c,
                        cx,
                    )
                });
                div()
                    .id(ElementId::Name(format!("user-{uuid}").into()))
                    .debug_selector({
                        let s = format!("transcript-user-{i}");
                        move || s.clone()
                    })
                    .group("transcript-user")
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .debug_selector({
                                let s = format!("transcript-bubble-{i}");
                                move || s.clone()
                            })
                            .max_w(gpui_kit::relative(0.8))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .px(px(16.))
                            .py(px(8.))
                            .rounded(px(16.))
                            .border_1()
                            .border_color(c.border)
                            .bg(c.panel_2)
                            .map(text_px(TEXT_PX, 24.))
                            .children(body)
                            .child(
                                div().mt(px(8.)).flex().justify_end().child(
                                    div()
                                        .id(ElementId::Name(format!("rewind-{uuid}").into()))
                                        .debug_selector({
                                            let s = format!("transcript-rewind-{i}");
                                            move || s.clone()
                                        })
                                        .map(text_px(10., 14.))
                                        .text_color(c.muted)
                                        .when(busy, |d| d.opacity(0.4))
                                        .when(!busy, |d| {
                                            d.opacity(0.)
                                                .group_hover("transcript-user", |s| s.opacity(1.))
                                                .hover(|d| d.text_color(c.foreground))
                                        })
                                        .child(if busy {
                                            "Forking…"
                                        } else {
                                            "↺ Rewind here"
                                        })
                                        // `disabled={rewinding === m.uuid}`
                                        // (TranscriptViewer.tsx:188).
                                        .clickable_or_disabled(
                                            busy,
                                            Role::Button,
                                            if busy { "Forking…" } else { "Rewind here" },
                                            c.accent,
                                            cx.listener(move |this, _, _, cx| {
                                                let uuid = rewind_uuid.clone();
                                                this.detail_action(cx, |d| d.rewind(&uuid))
                                            }),
                                        ),
                                ),
                            ),
                    )
                    .into_any_element()
            }
            Row::Assistant { uuid, blocks } => {
                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .map(text_px(TEXT_PX, 28.));
                for (j, b) in blocks.iter().enumerate() {
                    let el = self.block(i, uuid, j, b, c, cx);
                    body = body.child(el);
                }
                div()
                    .debug_selector({
                        let s = format!("transcript-assistant-{i}");
                        move || s.clone()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .map(text_px(11., 16.))
                            .text_color(c.muted)
                            .child(div().size(px(6.)).rounded_full().bg(c.accent))
                            .child("Claude"),
                    )
                    .child(body)
                    .into_any_element()
            }
        }
    }

    /// Block `j` of reply row `i`: its text as markdown (`<Markdown math>`,
    /// TranscriptViewer.tsx:200-205), thinking and tool calls as closed
    /// `<details>` (:206-227).
    fn block(
        &mut self,
        i: usize,
        uuid: &str,
        j: usize,
        b: &Block,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Block::Text(t) = b {
            let md = self.prose_el(
                i,
                format!("t:{i}:{j}"),
                format!("fold:{uuid}:{j}"),
                t,
                true,
                c,
                cx,
            );
            return div()
                .debug_selector({
                    let s = format!("transcript-text-{i}-{j}");
                    move || s.clone()
                })
                .child(md)
                .into_any_element();
        }
        let key = format!("block:{uuid}:{j}");
        let expanded = self.open.contains(&key);
        let details = |summary_label: String, summary: AnyElement, inner: AnyElement, bg: f64| {
            let key = key.clone();
            div()
                .flex()
                .flex_col()
                .rounded(px(6.))
                .border_1()
                .border_color(c.border)
                .bg(c.alpha(c.panel, bg))
                .map(text_px(12., 16.))
                .child(
                    div()
                        .id(ElementId::Name(key.clone().into()))
                        .pressable(Role::DisclosureTriangle, summary_label, c.accent)
                        .disclosure(expanded)
                        .debug_selector({
                            let s = format!("transcript-details-{i}-{j}");
                            move || s.clone()
                        })
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(12.))
                        .py(px(6.))
                        .cursor_pointer()
                        .child(icon(
                            if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            12.,
                            c.muted,
                        ))
                        .child(summary)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_open(key.clone(), i, cx)),
                        )
                        .a11y(),
                )
                .when(expanded, |d| d.child(inner))
                .into_any_element()
        };
        match b {
            Block::Thinking(t) => details(
                "Thinking".to_owned(),
                div()
                    .text_color(c.muted)
                    .child("Thinking")
                    .into_any_element(),
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(c.border)
                    .font_family(fonts::MONO)
                    .text_color(c.muted)
                    .child(t.clone())
                    .into_any_element(),
                50.,
            ),
            // `max-h-60 overflow-auto`.
            Block::ToolUse { name, input, .. } => details(
                name.clone(),
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(IconName::Wrench, 12., c.accent))
                    .child(name.clone())
                    .into_any_element(),
                div()
                    .id(ElementId::Name(format!("tool-input-{uuid}-{j}").into()))
                    .debug_selector({
                        let s = format!("transcript-tool-input-{i}-{j}");
                        move || s.clone()
                    })
                    .p(px(8.))
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .bg(c.panel_2)
                    .font_family(fonts::MONO)
                    .child(input.clone())
                    .a11y()
                    .keyboard_scroll(c.accent)
                    .into_any_element(),
                40.,
            ),
            Block::Text(_) | Block::ToolResult { .. } => div().into_any_element(),
        }
    }
}

/// The open summary's tool chips (`SystemPill.tsx:432-449`, as the chat's
/// `compact_tools`).
fn compact_tools(tools: &[String], c: &Colors) -> Div {
    div()
        .debug_selector(|| "compact-summary-tools".into())
        .mb(px(8.))
        .pb(px(8.))
        .border_b_1()
        .border_color(c.border)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(6.))
        .gap_y(px(4.))
        .text_color(c.muted)
        .child(icon(IconName::Wrench, 12., c.muted))
        .child("Tools called before this summary:")
        .children(tools.iter().map(|t| {
            div()
                .rounded(px(4.))
                .bg(c.panel_2)
                .px(px(4.))
                .py(px(1.))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(c.alpha(c.foreground, 80.))
                .child(t.clone())
        }))
}

/// `PlainMarkdownFallback` with the depth note (`Markdown.tsx:389-398`,
/// `:514-519`), as the chat's.
fn plain_fallback(text: &str, full: &str, c: &Colors) -> AnyElement {
    div()
        .debug_selector(|| "markdown-plain-fallback".into())
        .flex()
        .flex_col()
        .child(div().whitespace_normal().child(text.to_owned()))
        .child(
            div()
                .mt(px(4.))
                .text_size(px(TEXT_PX * 0.79))
                .italic()
                .text_color(c.muted)
                .child(if claudius_chat::prepass::is_markdown_too_deep(full) {
                    claudius_chat::view::TOO_DEEP_NOTE
                } else {
                    claudius_chat::view::TOO_COSTLY_NOTE
                }),
        )
        .into_any_element()
}

/// `MarkdownErrorBoundary`'s `PlainMarkdownFallback` (`Markdown.tsx:431`,
/// I45), as the chat's: `el`, the text gpui-base shows as it is when
/// markdown-rs panicked on it, and the note under it.
fn unformattable(el: AnyElement, c: &Colors) -> AnyElement {
    div()
        .debug_selector(|| "markdown-plain-fallback".into())
        .flex()
        .flex_col()
        .child(el)
        .child(
            div()
                .mt(px(4.))
                .text_size(px(TEXT_PX * 0.79))
                .italic()
                .text_color(c.muted)
                .child(claudius_chat::view::UNFORMATTABLE_NOTE),
        )
        .into_any_element()
}

/// The delete confirm card's width, px (the screen's from before).
const CONFIRM_WIDTH: u16 = 380;

/// The delete confirm's ids: `sessions-confirm` on the backdrop,
/// `sessions-confirm-no` / `sessions-confirm-yes` on Cancel / OK.
fn confirm_ids() -> Ids {
    Ids {
        backdrop: "sessions-confirm".into(),
        card: "sessions-confirm-card".into(),
        message: "sessions-confirm-message".into(),
        input: "sessions-confirm-input".into(),
        cancel: "sessions-confirm-no".into(),
        ok: "sessions-confirm-yes".into(),
    }
}

/// The browser's `confirm()`, over the screen (U35c).
fn confirm_spec(message: String) -> Spec {
    Spec::confirm(message, confirm_ids()).look(Look {
        priority: None,
        width: CONFIRM_WIDTH,
        ..Look::default()
    })
}
