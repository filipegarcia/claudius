//! The overlays over the shell (U10a, claudius-overlays): the command
//! palette (`nav.commandPalette`, ⌘K), mounted for every route as
//! `app/layout.tsx` mounts it; the keyboard cheatsheet (`nav.cheatsheet`,
//! ⌘/); and the slash commands' help (ChatSurface's `overlay === "help"`,
//! [`Shell::open_help`]).
//!
//! U10b1 adds the slash commands' context (`/context`, `/skill-doctor`),
//! skills (`/skills`) and diff (`/diff`) overlays ([`Shell::open_named_overlay`]),
//! over the routes [`Shell::set_overlay_data`] gave (without, they stay
//! loading, as the TS without a session).
//!
//! One shows at a time: opening one replaces the other, and its chord
//! closes it again (`togglePalette`). Closing gives the focus back to what
//! had it before the first one opened, or to the shell when that left
//! with the page (a palette row's navigation goes through the shell's
//! router, [`Shell::open_url`], as `router.push`; [`sync`]'s fallback).

use claudius_chat::rows::{AssistantBlock, InlinePart, Pill, Row, ThinkingBody, UserSegment};
use claudius_chat::view::TranscriptView;
use claudius_overlays::diff::diff_refresh_token;
use claudius_overlays::help::{CheatsheetModel, HelpModel};
use claudius_overlays::palette::{build_items, workspace_id_from_pathname};
use claudius_overlays::skills::SkillsModel;
use claudius_overlays::slash::SLASH_COMMANDS;
use claudius_overlays::transcript_search::SearchEntry;
use claudius_overlays::transcript_viewer::{TranscriptBlock, TranscriptRow, TranscriptViewerModel};
use claudius_overlays::view::help::HelpContent;
use claudius_overlays::{
    CommandPaletteView, ContextOverlayView, DiffOverlayView, HelpEvent, HelpOverlayView,
    OverlayEvent, OverlaySources, PaletteEvent, SkillsOverlayView, TranscriptSearchEvent,
    TranscriptSearchView, TranscriptViewerEvent, TranscriptViewerOverlayView,
};
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, IntoElement as _,
    Subscription, Task, Window,
};

use crate::shell::Shell;

/// Which overlay is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Palette,
    Cheatsheet,
    Help,
    /// `/context`, `/skill-doctor` (U10b1).
    Context,
    /// `/skills` (U10b1).
    Skills,
    /// `/diff` (U10b1).
    Diff,
    /// Modal transcript viewer (`TranscriptViewer.tsx`, U10b2).
    TranscriptViewer,
}

enum OverlayView {
    Palette(Entity<CommandPaletteView>),
    Help(Entity<HelpOverlayView>),
    Context(Entity<ContextOverlayView>),
    Skills(Entity<SkillsOverlayView>),
    Diff(Entity<DiffOverlayView>),
    TranscriptViewer(Entity<TranscriptViewerOverlayView>),
}

/// Maximum older history pages the find bar will load for a single query
/// (matches `JUMP_PAGE_CAP` in `claudius-client`).
const MAX_SEARCH_PAGES: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchPagingKey {
    query: String,
    match_case: bool,
    use_regex: bool,
}

#[derive(Default)]
struct SearchPaging {
    /// Incremented whenever paging starts or resets so stale completions are ignored.
    generation: u64,
    /// Query + options currently being paged, if any.
    active_key: Option<SearchPagingKey>,
    /// True while a `load_older` request is in flight for `active_key`.
    in_flight: bool,
    /// Entry count and first entry uuid before the in-flight page load, to
    /// detect no-progress/failed loads and avoid infinite loops.
    baseline_len: usize,
    baseline_first_uuid: Option<String>,
    /// Pages loaded for `active_key` so far.
    pages_loaded: usize,
    /// Query + options for which paging already stopped (exhausted, failed,
    /// no progress, or page cap reached).
    exhausted_key: Option<SearchPagingKey>,
    /// Background task awaiting the current `load_older` oneshot; dropping it
    /// cancels the wait when the query changes or the find bar closes.
    task: Option<Task<()>>,
}

/// The shell's open overlay, and the focus to give back when it closes.
#[derive(Default)]
pub(crate) struct OverlaySlot {
    view: Option<(OverlayKind, OverlayView)>,
    restore: Option<FocusHandle>,
    _sub: Option<Subscription>,
    /// The shell's focus-lost fallback, once [`sync`] registered it.
    focus_lost: Option<Subscription>,
    /// The context / skills / diff overlays' routes (U10b1).
    sources: Option<OverlaySources>,
    /// In-session transcript find bar (`TranscriptSearch.tsx`, U10b2).
    search: Option<Entity<TranscriptSearchView>>,
    search_sub: Option<Subscription>,
    search_obs: Option<Subscription>,
    search_chat_obs: Option<Subscription>,
    search_restore: Option<FocusHandle>,
    search_tab: Option<String>,
    search_paging: SearchPaging,
    /// Last exported transcript `(filename, content)` from the viewer (tests / host).
    last_export: Option<(String, String)>,
}

fn mac() -> bool {
    cfg!(target_os = "macos")
}

impl Shell {
    /// The open overlay.
    pub fn overlay_kind(&self) -> Option<OverlayKind> {
        self.overlay.view.as_ref().map(|(k, _)| *k)
    }

    /// The command palette, while it's open.
    pub fn command_palette(&self) -> Option<Entity<CommandPaletteView>> {
        match &self.overlay.view {
            Some((_, OverlayView::Palette(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// The cheatsheet or the help overlay, while one is open.
    pub fn help_overlay(&self) -> Option<Entity<HelpOverlayView>> {
        match &self.overlay.view {
            Some((_, OverlayView::Help(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// The context overlay, while it's open.
    pub fn context_overlay(&self) -> Option<Entity<ContextOverlayView>> {
        match &self.overlay.view {
            Some((_, OverlayView::Context(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// The skills overlay, while it's open.
    pub fn skills_overlay(&self) -> Option<Entity<SkillsOverlayView>> {
        match &self.overlay.view {
            Some((_, OverlayView::Skills(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// The diff overlay, while it's open.
    pub fn diff_overlay(&self) -> Option<Entity<DiffOverlayView>> {
        match &self.overlay.view {
            Some((_, OverlayView::Diff(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// The transcript viewer overlay, while it's open (U10b2).
    pub fn transcript_viewer(&self) -> Option<Entity<TranscriptViewerOverlayView>> {
        match &self.overlay.view {
            Some((_, OverlayView::TranscriptViewer(v))) => Some(v.clone()),
            _ => None,
        }
    }

    /// Last transcript export emitted by the viewer `(filename, content)`.
    pub fn last_transcript_export(&self) -> Option<(&str, &str)> {
        self.overlay
            .last_export
            .as_ref()
            .map(|(f, c)| (f.as_str(), c.as_str()))
    }

    /// Whether the in-session transcript find bar is open (U10b2).
    pub fn transcript_search_open(&self) -> bool {
        self.overlay.search.is_some()
    }

    /// The in-session transcript find bar, while it's open (U10b2).
    pub fn transcript_search_view(&self) -> Option<Entity<TranscriptSearchView>> {
        self.overlay.search.clone()
    }

    /// Opens the in-session transcript find bar on the active chat tab, or
    /// re-focuses and selects its query if already open (`Cmd/Ctrl+F`).
    pub fn open_transcript_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.chat_tab() else {
            return false;
        };
        if let Some(existing) = self.overlay.search.clone() {
            existing.update(cx, |v, cx| v.focus_and_select(window, cx));
            return true;
        }
        let entries = self
            .chat_view(&tab)
            .map(|v| extract_search_entries(v.read(cx)))
            .unwrap_or_default();
        self.overlay.search_restore = window.focused(cx);
        let theme = self.theme;
        let view = cx.new(|cx| TranscriptSearchView::new(entries, theme, window, cx));
        let tab_for_sub = tab.clone();
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this: &mut Shell, _, e: &TranscriptSearchEvent, window, cx| match e {
                TranscriptSearchEvent::Close => this.close_transcript_search(window, cx),
                TranscriptSearchEvent::JumpTo { message_uuid } => {
                    if let Some(chat) = this.chat_view(&tab_for_sub) {
                        chat.update(cx, |v, cx| {
                            v.jump_to_row_uuid(message_uuid, cx);
                        });
                    }
                }
                TranscriptSearchEvent::QueryChanged { query } => {
                    if query.is_empty()
                        && let Some(chat) = this.chat_view(&tab_for_sub)
                    {
                        chat.update(cx, |v, cx| v.set_search_highlight(None, cx));
                    }
                    this.sync_transcript_search(cx);
                }
            },
        );
        let search_obs = cx.observe(&view, |this: &mut Shell, _, cx| {
            this.sync_transcript_search(cx);
        });
        let search_chat_obs = self.chat_view(&tab).map(|chat| {
            cx.observe(&chat, |this: &mut Shell, _, cx| {
                this.sync_transcript_search(cx);
            })
        });
        self.overlay.search = Some(view);
        self.overlay.search_sub = Some(sub);
        self.overlay.search_obs = Some(search_obs);
        self.overlay.search_chat_obs = search_chat_obs;
        self.overlay.search_tab = Some(tab);
        self.overlay.search_paging = SearchPaging::default();
        cx.notify();
        true
    }

    /// Closes the in-session transcript find bar, clears the highlight on the
    /// chat transcript, and restores focus.
    pub fn close_transcript_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.search.take().is_none() {
            return;
        }
        self.overlay.search_sub = None;
        self.overlay.search_obs = None;
        self.overlay.search_chat_obs = None;
        self.overlay.search_paging = SearchPaging::default();
        if let Some(tab) = self.overlay.search_tab.take()
            && let Some(chat) = self.chat_view(&tab)
        {
            chat.update(cx, |v, cx| v.set_search_highlight(None, cx));
        }
        let restore = self
            .overlay
            .search_restore
            .take()
            .unwrap_or_else(|| self.focus.clone());
        window.focus(&restore, cx);
        cx.notify();
    }

    /// Keeps the open find bar's entries in sync with the active chat
    /// transcript and drives older-history paging (`TranscriptSearch.tsx`,
    /// U10b2a) when a valid non-empty query has no matches in the loaded rows.
    fn sync_transcript_search(&mut self, cx: &mut Context<Self>) {
        let (Some(search), Some(tab)) =
            (self.overlay.search.clone(), self.overlay.search_tab.clone())
        else {
            return;
        };
        let Some(chat) = self.chat_view(&tab) else {
            return;
        };
        if self.overlay.search_chat_obs.is_none() {
            self.overlay.search_chat_obs = Some(cx.observe(&chat, |this: &mut Shell, _, cx| {
                this.sync_transcript_search(cx);
            }));
        }

        let (entries, has_more_above) = {
            let tv = chat.read(cx);
            let has_more = tv
                .transcript()
                .rows
                .iter()
                .any(|r| matches!(r, Row::Older { .. }));
            (extract_search_entries(tv), has_more)
        };
        let prev_match = search
            .read(cx)
            .model()
            .current_message_uuid()
            .map(str::to_owned);
        search.update(cx, |v, cx| v.set_entries(entries.clone(), cx));
        let (key, count, has_regex_error, current_uuid) = {
            let m = search.read(cx).model();
            (
                SearchPagingKey {
                    query: m.query().to_owned(),
                    match_case: m.match_case(),
                    use_regex: m.use_regex(),
                },
                m.count(),
                m.regex_error().is_some(),
                m.current_message_uuid().map(str::to_owned),
            )
        };

        if prev_match.is_none()
            && let Some(uuid) = current_uuid.as_deref()
        {
            chat.update(cx, |v, cx| {
                v.jump_to_row_uuid(uuid, cx);
            });
        } else if count == 0 && chat.read(cx).search_highlight().is_some() {
            chat.update(cx, |v, cx| v.set_search_highlight(None, cx));
        }

        if key.query.is_empty() || has_regex_error || count > 0 {
            self.stop_search_paging(&search, cx);
            if self.overlay.search_paging.exhausted_key.as_ref() != Some(&key) {
                self.overlay.search_paging.exhausted_key = None;
            }
            return;
        }

        if self.overlay.search_paging.active_key.as_ref() != Some(&key) {
            self.stop_search_paging(&search, cx);
            if self.overlay.search_paging.exhausted_key.as_ref() != Some(&key) {
                self.overlay.search_paging.exhausted_key = None;
            }
        }

        if self.overlay.search_paging.exhausted_key.as_ref() == Some(&key) {
            search.update(cx, |v, cx| v.set_loading_older(false, cx));
            return;
        }

        if !has_more_above {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.exhausted_key = Some(key);
            return;
        }

        if self.overlay.search_paging.in_flight {
            search.update(cx, |v, cx| v.set_loading_older(true, cx));
            return;
        }

        self.start_search_older_page(&tab, &search, key, &entries, cx);
    }

    fn start_search_older_page(
        &mut self,
        tab: &str,
        search: &Entity<TranscriptSearchView>,
        key: SearchPagingKey,
        entries: &[SearchEntry],
        cx: &mut Context<Self>,
    ) {
        if self.overlay.search_paging.pages_loaded >= MAX_SEARCH_PAGES {
            self.stop_search_paging(search, cx);
            self.overlay.search_paging.exhausted_key = Some(key);
            return;
        }
        let Some(done_rx) = self.transcripts.load_older(tab) else {
            self.stop_search_paging(search, cx);
            self.overlay.search_paging.exhausted_key = Some(key);
            return;
        };
        let paging = &mut self.overlay.search_paging;
        paging.generation = paging.generation.wrapping_add(1);
        let generation = paging.generation;
        paging.active_key = Some(key);
        paging.in_flight = true;
        paging.baseline_len = entries.len();
        paging.baseline_first_uuid = entries.first().map(|e| e.uuid.clone());
        paging.pages_loaded += 1;
        search.update(cx, |v, cx| v.set_loading_older(true, cx));
        paging.task = Some(cx.spawn(async move |this, cx| {
            let _ = done_rx.await;
            let _ = this.update(cx, |shell, cx| {
                shell.on_search_older_settled(generation, cx);
            });
        }));
    }

    fn on_search_older_settled(&mut self, generation: u64, cx: &mut Context<Self>) {
        if !self.overlay.search_paging.in_flight
            || self.overlay.search_paging.generation != generation
        {
            return;
        }
        let (Some(search), Some(tab)) =
            (self.overlay.search.clone(), self.overlay.search_tab.clone())
        else {
            return;
        };
        let Some(chat) = self.chat_view(&tab) else {
            self.stop_search_paging(&search, cx);
            return;
        };

        chat.update(cx, |v, cx| v.refresh(cx));

        let (entries, has_more_above) = {
            let tv = chat.read(cx);
            let has_more = tv
                .transcript()
                .rows
                .iter()
                .any(|r| matches!(r, Row::Older { .. }));
            (extract_search_entries(tv), has_more)
        };
        let prev_match = search
            .read(cx)
            .model()
            .current_message_uuid()
            .map(str::to_owned);
        search.update(cx, |v, cx| v.set_entries(entries.clone(), cx));
        let (key, count, has_regex_error, current_uuid) = {
            let m = search.read(cx).model();
            (
                SearchPagingKey {
                    query: m.query().to_owned(),
                    match_case: m.match_case(),
                    use_regex: m.use_regex(),
                },
                m.count(),
                m.regex_error().is_some(),
                m.current_message_uuid().map(str::to_owned),
            )
        };

        if prev_match.is_none()
            && let Some(uuid) = current_uuid.as_deref()
        {
            chat.update(cx, |v, cx| {
                v.jump_to_row_uuid(uuid, cx);
            });
        }

        if self.overlay.search_paging.active_key.as_ref() != Some(&key) {
            self.sync_transcript_search(cx);
            return;
        }

        if key.query.is_empty() || has_regex_error || count > 0 {
            self.stop_search_paging(&search, cx);
            return;
        }

        let first_uuid = entries.first().map(|e| e.uuid.as_str());
        let made_progress = entries.len() > self.overlay.search_paging.baseline_len
            || first_uuid != self.overlay.search_paging.baseline_first_uuid.as_deref();

        if !has_more_above || !made_progress {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.exhausted_key = Some(key);
            return;
        }

        self.overlay.search_paging.in_flight = false;
        self.overlay.search_paging.task = None;
        self.start_search_older_page(&tab, &search, key, &entries, cx);
    }

    fn stop_search_paging(
        &mut self,
        search: &Entity<TranscriptSearchView>,
        cx: &mut Context<Self>,
    ) {
        let paging = &mut self.overlay.search_paging;
        paging.generation = paging.generation.wrapping_add(1);
        paging.active_key = None;
        paging.in_flight = false;
        paging.baseline_len = 0;
        paging.baseline_first_uuid = None;
        paging.pages_loaded = 0;
        paging.task = None;
        search.update(cx, |v, cx| v.set_loading_older(false, cx));
    }

    /// Opens the modal transcript viewer overlay over `model` (U10b2).
    pub fn open_transcript_viewer(
        &mut self,
        model: TranscriptViewerModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| TranscriptViewerOverlayView::new(model, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, e: &TranscriptViewerEvent, window, cx| match e {
                TranscriptViewerEvent::Close => this.close_overlay(window, cx),
                TranscriptViewerEvent::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }
                TranscriptViewerEvent::Export { filename, content } => {
                    this.overlay.last_export = Some((filename.clone(), content.clone()));
                    cx.write_to_clipboard(ClipboardItem::new_string(content.clone()));
                    cx.notify();
                }
            },
        );
        self.show(
            OverlayKind::TranscriptViewer,
            OverlayView::TranscriptViewer(view),
            sub,
            window,
            cx,
        );
    }

    /// Opens the modal transcript viewer overlay over the active chat's
    /// transcript (U10b2).
    pub fn open_transcript_viewer_from_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.chat_tab() else {
            return false;
        };
        let (rows, raw_json) = self
            .chat_view(&tab)
            .map(|v| extract_viewer_rows(v.read(cx)))
            .unwrap_or_default();
        let title = self
            .tab_views()
            .into_iter()
            .find(|t| t.id == tab)
            .map(|t| t.label)
            .unwrap_or_default();
        let model = TranscriptViewerModel::from_rows(Some(tab), title, rows, raw_json);
        self.open_transcript_viewer(model, window, cx);
        true
    }

    /// The routes the context, skills and diff overlays read (U10b1).
    pub fn set_overlay_data(&mut self, sources: OverlaySources, cx: &mut Context<Self>) {
        self.overlay.sources = Some(sources);
        cx.notify();
    }

    /// The mounted chat's session (`session.sessionId`): the live chat's
    /// (none while resting, so `/context` and `/skills` don't resume the
    /// session server-side through `get_or_resume` outside the chat, U23d),
    /// else the chat route's bound tab (fixture mode).
    fn overlay_session(&self) -> Option<String> {
        match self.live_chat() {
            Some(c) if c.is_resting() => None,
            Some(c) => c.session_id(),
            None => self.chat_tab(),
        }
    }

    /// `diffRefreshToken(session.recentEdits)`.
    fn diff_token(&self) -> String {
        match self.live_chat() {
            Some(c) => diff_refresh_token(
                c.state()
                    .recent_edits
                    .iter()
                    .map(|e| e.done.unwrap_or(false)),
            ),
            None => diff_refresh_token(std::iter::empty()),
        }
    }

    /// ChatSurface's `setOverlay(name)` for the overlays U10b1 built
    /// (`context`, `skills`, `diff`); false for the others (still seams).
    pub fn open_named_overlay(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let theme = self.theme;
        let sources = self.overlay.sources.clone();
        let (kind, view) = match name {
            "context" => {
                let sid = self.overlay_session();
                let data = sources.map(|s| s.data);
                let v = cx.new(|cx| ContextOverlayView::new(sid, data, theme, cx));
                (OverlayKind::Context, OverlayView::Context(v))
            }
            "skills" => {
                let sid = self.overlay_session();
                let ws_root = self.state.active_workspace().map(|w| w.root_path.clone());
                let (agents, skills, commands, cwd) = match self.live_chat() {
                    Some(c) => {
                        let s = c.state();
                        (
                            s.agents.clone(),
                            s.skills.clone(),
                            s.slash_commands.clone(),
                            s.cwd.as_str().map(str::to_owned),
                        )
                    }
                    None => (Vec::new(), Vec::new(), Vec::new(), ws_root),
                };
                let model = SkillsModel::new(agents, skills, commands, cwd);
                let data = sources.map(|s| s.data);
                let v = cx.new(|cx| SkillsOverlayView::new(model, sid, data, theme, cx));
                (OverlayKind::Skills, OverlayView::Skills(v))
            }
            "diff" => {
                let ws = self.state.active_workspace().map(|w| w.id.clone());
                let token = self.diff_token();
                let git = sources.map(|s| s.git);
                let v = cx.new(|cx| DiffOverlayView::new(ws, &token, git, theme, cx));
                (OverlayKind::Diff, OverlayView::Diff(v))
            }
            "transcript" => {
                return self.open_transcript_viewer_from_chat(window, cx);
            }
            _ => return false,
        };
        self.remember_focus(window, cx);
        let sub = match &view {
            OverlayView::Context(v) => self.close_on(v, window, cx),
            OverlayView::Skills(v) => self.close_on(v, window, cx),
            OverlayView::Diff(v) => self.close_on(v, window, cx),
            _ => unreachable!("built above"),
        };
        self.show(kind, view, sub, window, cx);
        true
    }

    fn close_on<V: gpui_kit::EventEmitter<OverlayEvent>>(
        &mut self,
        v: &Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            v,
            window,
            |this: &mut Shell, _, e: &OverlayEvent, window, cx| match e {
                OverlayEvent::Close => this.close_overlay(window, cx),
            },
        )
    }

    /// `nav.commandPalette`: opens the palette fresh (an empty query, the
    /// first row), or closes it.
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay_kind() == Some(OverlayKind::Palette) {
            return self.close_overlay(window, cx);
        }
        // The workspace in the URL (`workspaceIdFromPathname`).
        let pathname = self.state.route().pathname();
        let items = build_items(
            workspace_id_from_pathname(&pathname),
            SLASH_COMMANDS,
            &crate::shortcuts::palette_rows(mac(), crate::shortcuts::active(cx)),
        );
        self.remember_focus(window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| CommandPaletteView::new(items, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, e: &PaletteEvent, window, cx| match e {
                PaletteEvent::Close => this.close_overlay(window, cx),
                PaletteEvent::Navigate(href) => {
                    let href = href.clone();
                    this.close_overlay(window, cx);
                    this.open_url(&href, cx);
                }
            },
        );
        self.show(
            OverlayKind::Palette,
            OverlayView::Palette(view),
            sub,
            window,
            cx,
        );
    }

    /// `nav.cheatsheet`: opens the keyboard cheatsheet, or closes it.
    pub fn toggle_cheatsheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay_kind() == Some(OverlayKind::Cheatsheet) {
            return self.close_overlay(window, cx);
        }
        let model = CheatsheetModel::new(crate::shortcuts::palette_rows(
            mac(),
            crate::shortcuts::active(cx),
        ));
        self.open_help_view(
            OverlayKind::Cheatsheet,
            HelpContent::Shortcuts(model),
            window,
            cx,
        );
    }

    /// ChatSurface's `setOverlay("help")` (`/help [command]`, `/<command>
    /// --help`): the slash commands' help over the mounted chat's SDK
    /// commands and skills, on `topic`'s usage when one is given.
    pub fn open_help(
        &mut self,
        topic: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (commands, skills) = match self.live_chat() {
            Some(chat) => {
                let s = chat.state();
                (s.slash_commands.clone(), s.skills.clone())
            }
            None => (Vec::new(), Vec::new()),
        };
        let model = HelpModel::new(commands, skills, topic);
        self.open_help_view(OverlayKind::Help, HelpContent::Commands(model), window, cx);
    }

    fn open_help_view(
        &mut self,
        kind: OverlayKind,
        content: HelpContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| HelpOverlayView::new(content, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, e: &HelpEvent, window, cx| match e {
                HelpEvent::Close => this.close_overlay(window, cx),
            },
        );
        self.show(kind, OverlayView::Help(view), sub, window, cx);
    }

    /// The focus to give back: what had it before the first overlay (the
    /// one being replaced has had it since). Read before the new overlay's
    /// field takes it.
    fn remember_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.view.is_none() {
            self.overlay.restore = window.focused(cx);
        }
    }

    fn show(
        &mut self,
        kind: OverlayKind,
        view: OverlayView,
        sub: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay.view = Some((kind, view));
        self.overlay._sub = Some(sub);
        self.overlay_focus(window, cx);
        cx.notify();
    }

    /// Focuses the open overlay's field.
    fn overlay_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match &self.overlay.view {
            Some((_, OverlayView::Palette(v))) => v.read(cx).focus(cx),
            Some((_, OverlayView::Help(v))) => v.read(cx).focus(cx),
            Some((_, OverlayView::Context(v))) => v.read(cx).focus(cx),
            Some((_, OverlayView::Skills(v))) => v.read(cx).focus(cx),
            Some((_, OverlayView::Diff(v))) => v.read(cx).focus(cx),
            Some((_, OverlayView::TranscriptViewer(v))) => v.read(cx).focus(cx),
            None => return,
        };
        window.focus(&focus, cx);
    }

    /// Closes the open overlay and gives the focus back.
    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.view.take().is_none() {
            return;
        }
        self.overlay._sub = None;
        let restore = self
            .overlay
            .restore
            .take()
            .unwrap_or_else(|| self.focus.clone());
        window.focus(&restore, cx);
        cx.notify();
    }
}

/// Registers the shell as the window's focus-lost fallback (once): when
/// the focused element leaves the tree (the composer as the chat route
/// unmounts it, an overlay's field), the shell's root takes the focus, so
/// its chords (⌘K, ⌘/, the nav shortcuts) keep answering. GPUI dispatches
/// an unrendered focus from the window's root view, outside the shell's
/// key context.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if shell.overlay.focus_lost.is_none() {
        let sub = cx.on_focus_lost(window, |this: &mut Shell, window, cx| {
            window.focus(&this.focus, cx);
        });
        shell.overlay.focus_lost = Some(sub);
    }
    // The open `/diff` follows the session's edits (`refreshToken`).
    if let Some(v) = shell.diff_overlay() {
        let token = shell.diff_token();
        v.update(cx, |v, cx| v.set_refresh_token(&token, cx));
    }
    // Keep the in-session find bar's entries in sync with the active chat
    // transcript (and close it if the user navigated away from chat).
    if shell.overlay.search.is_some() {
        if !shell.state.on_chat() {
            shell.close_transcript_search(window, cx);
        } else if let Some(tab) = shell.chat_tab() {
            if shell.overlay.search_tab.as_deref() != Some(tab.as_str()) {
                shell.close_transcript_search(window, cx);
            } else {
                shell.sync_transcript_search(cx);
            }
        }
    }
}

/// The in-session transcript search bar, when open on the chat route (U10b2).
pub(crate) fn transcript_search_element(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let theme = shell.theme;
    let v = shell.overlay.search.as_ref()?;
    v.update(cx, |v, cx| v.set_theme(theme, cx));
    Some(v.clone().into_any_element())
}

/// The open overlay, over the whole window (its theme follows the shell's).
pub(crate) fn element(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let theme = shell.theme;
    match &shell.overlay.view {
        Some((_, OverlayView::Palette(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        Some((_, OverlayView::Help(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        Some((_, OverlayView::Context(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        Some((_, OverlayView::Skills(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        Some((_, OverlayView::Diff(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        Some((_, OverlayView::TranscriptViewer(v))) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into_any_element())
        }
        None => None,
    }
}

/// Extracts searchable entries from a mounted `TranscriptView` (U10b2).
pub fn extract_search_entries(view: &TranscriptView) -> Vec<SearchEntry> {
    let mut out = Vec::new();
    for row in &view.transcript().rows {
        match row {
            Row::User(u) => {
                let text = user_row_text(u);
                if !text.is_empty() {
                    out.push(SearchEntry::new(u.uuid.clone(), "user", text));
                }
            }
            Row::Assistant(a) => {
                let text = assistant_row_text(a);
                if !text.is_empty() {
                    out.push(SearchEntry::new(a.uuid.clone(), "assistant", text));
                }
            }
            Row::System(s) => {
                let text = system_row_text(&s.pill);
                if !text.is_empty() {
                    out.push(SearchEntry::new(s.uuid.clone(), "system", text));
                }
            }
            Row::Older { .. } | Row::Beginning | Row::Working { .. } => {}
        }
    }
    out
}

/// Extracts [`TranscriptRow`]s and a JSONL summary from a mounted
/// `TranscriptView` for [`TranscriptViewerOverlayView`] (U10b2).
pub fn extract_viewer_rows(view: &TranscriptView) -> (Vec<TranscriptRow>, String) {
    let mut rows = Vec::new();
    let mut raw_lines = Vec::new();
    for row in &view.transcript().rows {
        match row {
            Row::User(u) => {
                let text = user_row_text(u);
                raw_lines.push(
                    serde_json::json!({
                        "type": "user",
                        "uuid": u.uuid,
                        "message": { "content": text }
                    })
                    .to_string(),
                );
                rows.push(TranscriptRow::User {
                    uuid: u.uuid.clone(),
                    text,
                });
            }
            Row::Assistant(a) => {
                let mut blocks = Vec::new();
                for b in &a.blocks {
                    match b {
                        AssistantBlock::Text { text, .. } => {
                            blocks.push(TranscriptBlock::Text(text.to_string()));
                        }
                        AssistantBlock::Thinking { body, .. } => match body {
                            ThinkingBody::Text(t) => {
                                blocks.push(TranscriptBlock::Thinking(t.to_string()));
                            }
                            ThinkingBody::Note(n) => {
                                blocks.push(TranscriptBlock::Thinking((*n).to_owned()));
                            }
                        },
                        AssistantBlock::Tool(tool) => {
                            blocks.push(TranscriptBlock::ToolUse {
                                id: tool.id.clone(),
                                name: tool.name.clone(),
                                input: String::new(),
                            });
                        }
                    }
                }
                raw_lines.push(
                    serde_json::json!({
                        "type": "assistant",
                        "uuid": a.uuid,
                        "message": { "content": assistant_row_text(a) }
                    })
                    .to_string(),
                );
                rows.push(TranscriptRow::Assistant {
                    uuid: a.uuid.clone(),
                    blocks,
                });
            }
            Row::System(s) => match &s.pill {
                Pill::Compaction { stats, summary, .. } => {
                    rows.push(TranscriptRow::Compaction {
                        uuid: s.uuid.clone(),
                        stats: stats.clone(),
                        summary: summary.as_deref().map(str::to_owned),
                    });
                }
                other => {
                    rows.push(TranscriptRow::System {
                        uuid: s.uuid.clone(),
                        text: system_row_text(other),
                    });
                }
            },
            Row::Older { .. } | Row::Beginning | Row::Working { .. } => {}
        }
    }
    (rows, raw_lines.join("\n"))
}

/// Converts `sessions::transcript::Row`s into overlay [`TranscriptRow`]s.
pub fn viewer_rows_from_session_rows(
    session_rows: &[crate::sessions::transcript::Row],
) -> Vec<TranscriptRow> {
    use crate::sessions::transcript::{Block as SBlock, Row as SRow};
    session_rows
        .iter()
        .map(|r| match r {
            SRow::Compaction {
                uuid,
                stats,
                summary,
            } => TranscriptRow::Compaction {
                uuid: uuid.clone(),
                stats: stats.clone(),
                summary: summary.clone(),
            },
            SRow::System { uuid, text } => TranscriptRow::System {
                uuid: uuid.clone(),
                text: text.clone(),
            },
            SRow::User { uuid, text } => TranscriptRow::User {
                uuid: uuid.clone(),
                text: text.clone(),
            },
            SRow::Assistant { uuid, blocks } => TranscriptRow::Assistant {
                uuid: uuid.clone(),
                blocks: blocks
                    .iter()
                    .map(|b| match b {
                        SBlock::Text(t) => TranscriptBlock::Text(t.clone()),
                        SBlock::Thinking(t) => TranscriptBlock::Thinking(t.clone()),
                        SBlock::ToolUse { id, name, input } => TranscriptBlock::ToolUse {
                            id: id.clone(),
                            name: name.clone(),
                            input: input.clone(),
                        },
                        SBlock::ToolResult { id, text, is_error } => TranscriptBlock::ToolResult {
                            id: id.clone(),
                            text: text.clone(),
                            is_error: *is_error,
                        },
                    })
                    .collect(),
            },
        })
        .collect()
}

fn user_row_text(u: &claudius_chat::rows::UserRow) -> String {
    if let Some(copy) = &u.copy {
        return copy.to_string();
    }
    u.body
        .iter()
        .filter_map(|seg| match seg {
            UserSegment::Markdown { text, .. } | UserSegment::Plain { text } => {
                Some(text.to_string())
            }
            UserSegment::Images { parts } => {
                let s: String = parts
                    .iter()
                    .filter_map(|p| match p {
                        InlinePart::Text(t) => Some(t.as_ref()),
                        InlinePart::Image(_) => None,
                    })
                    .collect();
                (!s.is_empty()).then_some(s)
            }
            UserSegment::Bash {
                command,
                stdout,
                stderr,
                ..
            } => {
                let mut s = format!("! {command}");
                if !stdout.is_empty() {
                    s.push('\n');
                    s.push_str(stdout);
                }
                if !stderr.is_empty() {
                    s.push('\n');
                    s.push_str(stderr);
                }
                Some(s)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assistant_row_text(a: &claudius_chat::rows::AssistantRow) -> String {
    a.blocks
        .iter()
        .filter_map(|b| match b {
            AssistantBlock::Text { text, .. } => Some(text.to_string()),
            AssistantBlock::Thinking { body, .. } => match body {
                ThinkingBody::Text(t) => Some(t.to_string()),
                ThinkingBody::Note(_) => None,
            },
            AssistantBlock::Tool(t) => Some(t.name.clone()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn system_row_text(pill: &Pill) -> String {
    match pill {
        Pill::Plain { label, detail, .. } => match detail {
            Some(d) => format!("{label} \u{2014} {d}"),
            None => label.clone(),
        },
        Pill::Compaction {
            label,
            stats,
            summary,
            ..
        } => {
            let mut s = label.clone();
            if let Some(st) = stats {
                s.push(' ');
                s.push_str(st);
            }
            if let Some(sum) = summary {
                s.push('\n');
                s.push_str(sum);
            }
            s
        }
        Pill::Reset { label, detail, .. }
        | Pill::HookFailure { label, detail, .. }
        | Pill::Refusal { label, detail } => match detail {
            Some(d) => format!("{label} \u{2014} {d}"),
            None => label.clone(),
        },
        Pill::RateLimit { headline, .. } => headline.clone(),
        Pill::Reminder { title, body, .. } => format!("{title}\n{body}"),
    }
}
