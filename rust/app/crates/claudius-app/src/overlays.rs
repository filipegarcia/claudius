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
//! U10d1 adds the slash commands' status (`/status`), rename (`/rename`),
//! worktrees (`/worktrees`), output-style (`/output-style`) and mobile
//! (`/mobile`) overlays through the same [`Shell::open_named_overlay`].
//!
//! Each pane of a split view and each pop-out has its own (GF570), as each
//! ChatSurface of the TS does; the palette and the cheatsheet are over the
//! whole window. Opening one replaces its pane's, and its chord
//! closes it again (`togglePalette`). Closing gives the focus back to what
//! had it before the first one opened, or to the shell when that left
//! with the page (a palette row's navigation goes through the shell's
//! router, [`Shell::open_url`], as `router.push`; [`sync`]'s fallback).

use std::collections::HashMap;
use std::sync::Arc;

use claudius_chat::FindHighlight;
use claudius_chat::TranscriptSource;
use claudius_chat::rows::{AssistantBlock, InlinePart, Pill, Row, ThinkingBody, UserSegment};
use claudius_chat::view::TranscriptView;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::types::DisplayBlock;
use claudius_composer::SessionCall;
use claudius_composer::dispatch::{Action, Settled, Then, settle};
use claudius_dialog::FocusLoan;
use claudius_overlays::cost::{AccountRef, CostAccount, CostFacts, PlanRateLimits, SessionUsage};
use claudius_overlays::diff::diff_refresh_token;
use claudius_overlays::help::{CheatsheetModel, HelpModel};
use claudius_overlays::palette::{build_items, workspace_id_from_pathname};
use claudius_overlays::skills::SkillsModel;
use claudius_overlays::slash::{SLASH_COMMANDS, SdkCommandInfo};
use claudius_overlays::status::{Account, StatusFacts};
use claudius_overlays::transcript_search::{SearchEntry, TranscriptSearchModel};
use claudius_overlays::transcript_viewer::{TranscriptBlock, TranscriptRow, TranscriptViewerModel};
use claudius_overlays::view::help::HelpContent;
use claudius_overlays::worktrees::opened_toast;
use claudius_overlays::{
    CommandPaletteView, ContextOverlayView, CostEvent, CostOverlayView, DiffOverlayView,
    FixtureOverlayData, HelpEvent, HelpOverlayView, MobileEvent, MobileQrOverlayView,
    OutputStyleEvent, OutputStyleOverlayView, OverlayData, OverlayEvent, OverlaySources,
    PaletteEvent, RenameEvent, RenameOverlayView, SkillsOverlayView, StatusEvent,
    StatusOverlayView, TranscriptSearchEvent, TranscriptSearchView, TranscriptViewerEvent,
    TranscriptViewerOverlayView, WorktreesEvent, WorktreesOverlayView,
};
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Entity,
    EntityId, FocusHandle, Focusable as _, IntoElement, Subscription, Task, Window,
};

use crate::chrome::FindKey;
use crate::pane::{Pane, PaneId};
use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;
use crate::split_view::SplitPaneId;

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
    /// `/status` (`StatusOverlay`, U10d1).
    Status,
    /// A bare `/rename` (`RenameOverlay`, U10d1).
    Rename,
    /// `/worktrees` (`WorktreesOverlay`, U10d1).
    Worktrees,
    /// A bare `/output-style` with a session (`OutputStyleOverlay`, U10d1).
    OutputStyle,
    /// `/mobile` (`MobileQrOverlay`, U10d1).
    Mobile,
    /// `/cost` (`CostOverlay`, U10d2).
    Cost,
}

impl OverlayKind {
    /// One of ChatSurface's `overlay` states, which its `setOverlay(null)`
    /// closes (the palette and the cheatsheet are the layout's own).
    pub fn is_chat_surface(self) -> bool {
        !matches!(self, OverlayKind::Palette | OverlayKind::Cheatsheet)
    }
}

enum OverlayView {
    Palette(Entity<CommandPaletteView>),
    Help(Entity<HelpOverlayView>),
    Context(Entity<ContextOverlayView>),
    Skills(Entity<SkillsOverlayView>),
    Diff(Entity<DiffOverlayView>),
    TranscriptViewer(Entity<TranscriptViewerOverlayView>),
    Status(Entity<StatusOverlayView>),
    Rename(Entity<RenameOverlayView>),
    Worktrees(Entity<WorktreesOverlayView>),
    OutputStyle(Entity<OutputStyleOverlayView>),
    Mobile(Entity<MobileQrOverlayView>),
    Cost(Entity<CostOverlayView>),
}

/// Maximum older history pages the find bar will load for a single query
/// (matches `JUMP_PAGE_CAP` in `claudius-client`).
const MAX_SEARCH_PAGES: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchPagingKey {
    tab: String,
    needle: String,
}

#[derive(Default)]
enum SearchPagingPhase {
    #[default]
    Idle,
    /// Querying `/api/sessions/<id>/search?q=<encoded>&limit=1` for the oldest
    /// matching message uuid (`ensureFindMatchesLoaded` in `ChatSurface.tsx`).
    SearchingServer,
    /// Paging older history via `load_older` until `target_uuid` is loaded.
    PagingOlder {
        target_uuid: String,
        /// [`Shell::loaded_messages`] before the in-flight page load, to
        /// detect no-progress/failed loads and avoid infinite loops.
        baseline: (usize, Option<String>),
        /// Pages loaded for `active_key` so far.
        pages_loaded: usize,
    },
}

#[derive(Default)]
struct SearchPaging {
    /// Monotonically incremented whenever a search/page starts or resets so
    /// stale completions are ignored.
    generation: u64,
    /// Tab + trimmed query currently being searched/paged, if any.
    active_key: Option<SearchPagingKey>,
    /// Current phase for `active_key`.
    phase: SearchPagingPhase,
    /// Tab + trimmed query for which server search / paging already completed
    /// (no hit, target loaded, history exhausted, no progress, or page cap).
    completed_key: Option<SearchPagingKey>,
    /// Background task awaiting the current server search or `load_older`
    /// oneshot; dropping it cancels the wait when the query changes or the
    /// find bar closes.
    task: Option<Task<()>>,
}

impl SearchPaging {
    /// Cancels any in-flight search or page load and clears per-session state
    /// while preserving the monotonic `generation` counter across close/reopen.
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.active_key = None;
        self.phase = SearchPagingPhase::Idle;
        self.completed_key = None;
        self.task = None;
    }
}

/// Parses `{ hits: [{ messageUuid }] }` from `GET /api/sessions/<id>/search?q=…&limit=1`
/// (`ChatSurface.tsx:1036-1044`). Returns `None` on non-OK status, network/JSON
/// errors, or an empty `hits` list.
fn parse_oldest_hit_uuid(outcome: &FetchOutcome) -> Option<String> {
    if !outcome.ok() {
        return None;
    }
    let val = outcome.read_json().ok()?;
    val.get("hits")?
        .as_array()?
        .first()?
        .get("messageUuid")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// How long the find bar waits between two reads of a chat that changes.
const SEARCH_READ_PAUSE: std::time::Duration = std::time::Duration::from_millis(500);

/// What the find bar last read of the chat ([`Shell::search_reads_chat`]).
#[derive(Default)]
struct SearchRead {
    /// The query it was for, the chat, and how often its rows were built.
    query: String,
    of: Option<(EntityId, usize)>,
    pause: Option<Task<()>>,
    /// The pause follows a read for new rows, and holds back the next one.
    held: bool,
    /// Read again at once.
    now: bool,
    /// The read at the end of a pause.
    last: bool,
}

/// An open overlay, and the focus to give back when it closes.
struct OpenOverlay {
    kind: OverlayKind,
    view: OverlayView,
    restore: Option<FocusHandle>,
    _sub: Subscription,
    /// What the open Context, Skills or Output style overlay reads: the
    /// chat's session (and for Skills, its lists), as last drawn (GF194).
    reads: Option<String>,
    /// The pane it opened in, which it reads and acts on (GF35).
    pane: PaneId,
}

/// The shell's open overlays.
#[derive(Default)]
pub(crate) struct OverlaySlot {
    /// At most one per pane, the newest last; a palette or cheatsheet
    /// (the main pane's) is after them all.
    open: Vec<OpenOverlay>,
    /// The next one's pane, and the focus to give back when it closes
    /// ([`Shell::remember_focus`]).
    opening: (PaneId, Option<FocusHandle>),
    /// The shell's focus-lost fallback, once [`sync`] registered it.
    focus_lost: Option<Subscription>,
    /// The context / skills / diff overlays' routes (U10b1).
    sources: Option<OverlaySources>,
    /// In-session transcript find bar (`TranscriptSearch.tsx`, U10b2).
    search: Option<Entity<TranscriptSearchView>>,
    search_sub: Option<Subscription>,
    search_obs: Option<Subscription>,
    search_chat_obs: Option<Subscription>,
    search_loan: Option<FocusLoan>,
    search_tab: Option<String>,
    search_pane: PaneId,
    search_paging: SearchPaging,
    search_read: SearchRead,
    /// Last query and `match_case` remembered across close and reopen
    /// (`TranscriptSearch.tsx:35-37`, U21p8).
    search_last_query: String,
    search_last_match_case: bool,
    /// Last exported transcript `(filename, content)` from the viewer (tests / host).
    last_export: Option<(String, String)>,
}

fn mac() -> bool {
    cfg!(target_os = "macos")
}

/// Whether the native app has the page a palette row opens or whose shortcut
/// it names: the web's list also has Customize, Docker, Tracker, Database and
/// Notebooks, which only ever drew the placeholder here (GF09).
fn leads_somewhere(item: &claudius_overlays::palette::Item) -> bool {
    if let Some(href) = &item.href {
        return Route::parse(href).is_none_or(|r| r.in_native_app());
    }
    let Some(action) = item.id.strip_prefix("shortcut:") else {
        return true;
    };
    !crate::nav::items()
        .iter()
        .any(|it| it.action_id == action && !it.page.in_native_app())
}

impl Shell {
    /// The open overlay, the newest of several.
    pub fn overlay_kind(&self) -> Option<OverlayKind> {
        self.overlay.open.last().map(|o| o.kind)
    }

    /// The pane the newest open overlay is in.
    pub fn overlay_pane(&self) -> PaneId {
        self.overlay.open.last().map(|o| o.pane).unwrap_or_default()
    }

    /// The overlay `pane` has open.
    pub fn overlay_kind_in(&self, pane: PaneId) -> Option<OverlayKind> {
        self.open_in(pane).map(|o| o.kind)
    }

    fn open_in(&self, pane: PaneId) -> Option<&OpenOverlay> {
        self.overlay.open.iter().find(|o| o.pane == pane)
    }

    /// The open palette or cheatsheet.
    fn layout_overlay(&self) -> Option<&OpenOverlay> {
        let mut open = self.overlay.open.iter();
        open.find(|o| !o.kind.is_chat_surface())
    }

    /// What holds the main window's keys: the palette or cheatsheet, else the
    /// overlay of the pane the user is in. Another pane's and a pop-out's
    /// don't.
    pub(crate) fn main_overlay_kind(&self) -> Option<OverlayKind> {
        self.main_overlay().map(|o| o.kind)
    }

    fn main_overlay(&self) -> Option<&OpenOverlay> {
        let at = PaneId::from(self.focused_pane());
        self.layout_overlay().or_else(|| self.open_in(at))
    }

    /// The newest open overlay that `f` takes.
    fn find_overlay<T>(&self, f: impl Fn(&OverlayView) -> Option<T>) -> Option<T> {
        self.overlay.open.iter().rev().find_map(|o| f(&o.view))
    }

    /// The command palette, while it's open.
    pub fn command_palette(&self) -> Option<Entity<CommandPaletteView>> {
        self.find_overlay(|v| match v {
            OverlayView::Palette(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The cheatsheet or the help overlay, while one is open.
    pub fn help_overlay(&self) -> Option<Entity<HelpOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Help(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The context overlay, while it's open.
    pub fn context_overlay(&self) -> Option<Entity<ContextOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Context(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The skills overlay, while it's open.
    pub fn skills_overlay(&self) -> Option<Entity<SkillsOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Skills(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The diff overlay, while it's open.
    pub fn diff_overlay(&self) -> Option<Entity<DiffOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Diff(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The transcript viewer overlay, while it's open (U10b2).
    pub fn transcript_viewer(&self) -> Option<Entity<TranscriptViewerOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::TranscriptViewer(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The status card, while it's open (U10d1).
    pub fn status_overlay(&self) -> Option<Entity<StatusOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Status(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The rename form, while it's open (U10d1).
    pub fn rename_overlay(&self) -> Option<Entity<RenameOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Rename(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The worktree picker, while it's open (U10d1).
    pub fn worktrees_overlay(&self) -> Option<Entity<WorktreesOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Worktrees(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The output-style picker, while it's open (U10d1).
    pub fn output_style_overlay(&self) -> Option<Entity<OutputStyleOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::OutputStyle(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The mobile QR card, while it's open (U10d1).
    pub fn mobile_overlay(&self) -> Option<Entity<MobileQrOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Mobile(v) => Some(v.clone()),
            _ => None,
        })
    }

    /// The session cost & usage card, while it's open (U10d2).
    pub fn cost_overlay(&self) -> Option<Entity<CostOverlayView>> {
        self.find_overlay(|v| match v {
            OverlayView::Cost(v) => Some(v.clone()),
            _ => None,
        })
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

    /// Which pane owns the open transcript find bar (U40).
    pub fn transcript_search_pane(&self) -> PaneId {
        self.overlay.search_pane
    }

    fn pane_chat_tab(&self, pane: PaneId, cx: &App) -> Option<String> {
        match pane {
            PaneId::Main => self.chat_tab(),
            PaneId::Split => self.split_chat_tab(),
            PaneId::Window(_) => self.pane(pane, cx)?.tab,
        }
    }

    fn pane_chat_view(&self, pane: PaneId, tab: &str, cx: &App) -> Option<Entity<TranscriptView>> {
        match pane {
            PaneId::Main => self.chat_view(tab),
            PaneId::Split => self.split_chat_view(tab),
            PaneId::Window(_) => self.pane_transcript(pane, cx),
        }
    }

    /// Where the searched pane's transcript comes from (GF47).
    fn searched(&self, cx: &App) -> Arc<dyn TranscriptSource> {
        let pane = self.pane(self.overlay.search_pane, cx);
        pane.map_or_else(|| self.transcripts.clone(), |p| p.transcripts)
    }

    /// A pop-out draws its own find bar.
    fn show_search(
        &self,
        pane: PaneId,
        search: Option<Entity<TranscriptSearchView>>,
        cx: &mut Context<Self>,
    ) {
        let PaneId::Window(id) = pane else { return };
        if let (Some(window), Some(view)) = (self.window_of(pane), self.detached_view(id)) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, _, cx| {
                    view.update(cx, |v, cx| v.set_search(search, cx));
                });
            });
        }
    }

    /// The window `pane` is in.
    fn window_of(&self, pane: PaneId) -> Option<AnyWindowHandle> {
        match pane {
            PaneId::Window(id) => {
                let mut open = self.detached_chats.values().map(|e| e.window);
                open.find(|w| w.window_id() == id)
            }
            _ => Some(self.main_window),
        }
    }

    /// Does what a key asked of `pane`'s find bar; `false`: there is no chat
    /// to search.
    pub(crate) fn find_in(
        &mut self,
        pane: PaneId,
        key: FindKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == FindKey::Open {
            return self.open_transcript_search_in(pane, window, cx);
        }
        let Some(search) = self
            .transcript_search_view()
            .filter(|_| self.overlay.search_pane == pane)
        else {
            return false;
        };
        match key {
            FindKey::Next => search.update(cx, |v, cx| v.next(cx)),
            FindKey::Prev => search.update(cx, |v, cx| v.prev(cx)),
            _ => self.close_transcript_search(window, cx),
        }
        true
    }

    /// Opens the in-session transcript find bar on the active chat pane, or
    /// re-focuses and selects its query if already open on that pane (`Cmd/Ctrl+F`).
    pub fn open_transcript_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_transcript_search_in(self.focused_pane().into(), window, cx)
    }

    /// [`Self::open_transcript_search`] on `pane`, which `window` draws. One
    /// find bar is open at a time, over all the windows.
    fn open_transcript_search_in(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.pane_chat_tab(pane, cx) else {
            return false;
        };
        let open = self.overlay.search_pane;
        if self.overlay.search.is_some() && open != pane {
            if open.in_main_window() && pane.in_main_window() {
                self.close_transcript_search(window, cx);
            } else {
                self.close_search_of(open, cx);
            }
        }
        if let Some(existing) = self.overlay.search.clone() {
            existing.update(cx, |v, cx| v.focus_and_select(window, cx));
            return true;
        }
        // With nothing to look for the chat isn't read (GF646).
        let entries = self
            .pane_chat_view(pane, &tab, cx)
            .filter(|_| !self.overlay.search_last_query.trim().is_empty())
            .map(|v| extract_search_entries(v.read(cx), cx))
            .unwrap_or_default();
        let before = window.focused(cx);
        let theme = self.theme;
        let last_query = self.overlay.search_last_query.clone();
        let last_match_case = self.overlay.search_last_match_case;
        let view = cx.new(|cx| {
            TranscriptSearchView::with_initial(
                entries,
                last_query,
                last_match_case,
                theme,
                window,
                cx,
            )
        });
        let loan = FocusLoan::of(&view.read(cx).bar_focus(), before, window);
        self.overlay.search_loan = Some(loan);
        let tab_for_sub = tab.clone();
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this: &mut Shell, _, e: &TranscriptSearchEvent, window, cx| match e {
                // `window` is the one that drew the shell: not a pop-out.
                TranscriptSearchEvent::Close if !pane.in_main_window() => {
                    this.close_search_of(pane, cx);
                }
                TranscriptSearchEvent::Close => this.close_transcript_search(window, cx),
                TranscriptSearchEvent::JumpTo { message_uuid } => {
                    if let Some(chat) = this.pane_chat_view(pane, &tab_for_sub, cx) {
                        chat.update(cx, |v, cx| {
                            v.jump_to_row_uuid(message_uuid, cx);
                        });
                    }
                }
                TranscriptSearchEvent::QueryChanged { query } => {
                    if query.is_empty()
                        && let Some(chat) = this.pane_chat_view(pane, &tab_for_sub, cx)
                    {
                        chat.update(cx, |v, cx| {
                            v.set_search_highlight(None, cx);
                            v.set_find_highlight(None, cx);
                        });
                    }
                    this.sync_transcript_search(cx);
                }
            },
        );
        let search_obs = cx.observe(&view, |this: &mut Shell, _, cx| {
            this.sync_transcript_search(cx);
        });
        let search_chat_obs = self.pane_chat_view(pane, &tab, cx).map(|chat| {
            cx.observe(&chat, |this: &mut Shell, _, cx| {
                this.sync_transcript_search(cx);
            })
        });
        let initial_uuid = view
            .read(cx)
            .model()
            .current_message_uuid()
            .map(str::to_owned);
        self.overlay.search = Some(view);
        self.overlay.search_sub = Some(sub);
        self.overlay.search_obs = Some(search_obs);
        self.overlay.search_chat_obs = search_chat_obs;
        self.overlay.search_tab = Some(tab.clone());
        self.overlay.search_pane = pane;
        self.overlay.search_paging.reset();
        self.overlay.search_read = SearchRead::default();
        self.show_search(pane, self.overlay.search.clone(), cx);
        if let Some(uuid) = initial_uuid
            && let Some(chat) = self.pane_chat_view(pane, &tab, cx)
        {
            chat.update(cx, |v, cx| {
                v.jump_to_row_uuid(&uuid, cx);
            });
        }
        self.sync_transcript_search(cx);
        cx.notify();
        true
    }

    /// Closes the in-session transcript find bar, clears the highlight on the
    /// chat transcript, and gives the focus back: only if the bar still has
    /// it, or nothing does (GF638).
    pub fn close_transcript_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loan) = self.end_search(cx) {
            loan.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes `pane`'s find bar from another window, or as its window goes.
    pub(crate) fn close_search_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if self.overlay.search_pane != pane {
            return;
        }
        if let Some(loan) = self.end_search(cx) {
            // Deferred: that window may be the one being updated.
            loan.give_back_later(cx);
            cx.notify();
        }
    }

    /// The find bar goes; the focus it took, if it was open.
    fn end_search(&mut self, cx: &mut Context<Self>) -> Option<FocusLoan> {
        let search = self.overlay.search.take()?;
        {
            let m = search.read(cx).model();
            self.overlay.search_last_query = m.query().to_owned();
            self.overlay.search_last_match_case = m.match_case();
        }
        self.overlay.search_sub = None;
        self.overlay.search_obs = None;
        self.overlay.search_chat_obs = None;
        self.overlay.search_paging.reset();
        self.overlay.search_read = SearchRead::default();
        let pane = self.overlay.search_pane;
        if let Some(tab) = self.overlay.search_tab.take()
            && let Some(chat) = self.pane_chat_view(pane, &tab, cx)
        {
            chat.update(cx, |v, cx| {
                v.set_search_highlight(None, cx);
                v.set_find_highlight(None, cx);
            });
        }
        self.show_search(pane, None, cx);
        let root = match pane {
            PaneId::Window(id) => self.detached_view(id).map(|v| v.read(cx).root_focus()),
            _ => None,
        };
        let loan = self.overlay.search_loan.take()?;
        Some(loan.or(root.unwrap_or_else(|| self.focus.clone())))
    }

    /// Keeps the open find bar's entries in sync with the active chat
    /// transcript and drives server-assisted older-history paging
    /// (`ensureFindMatchesLoaded` in `ChatSurface.tsx:1027-1046`, U10b2a/U21p7):
    /// queries `/api/sessions/<id>/search?q=<encoded>&limit=1` for the oldest
    /// hit, pages nothing when the server has no hit, and otherwise pages older
    /// history until that oldest hit's message uuid is loaded so every match in
    /// the session is counted.
    fn sync_transcript_search(&mut self, cx: &mut Context<Self>) {
        let (Some(search), Some(tab)) =
            (self.overlay.search.clone(), self.overlay.search_tab.clone())
        else {
            return;
        };
        let pane = self.overlay.search_pane;
        let Some(chat) = self.pane_chat_view(pane, &tab, cx) else {
            return;
        };
        if self.overlay.search_chat_obs.is_none() {
            self.overlay.search_chat_obs = Some(cx.observe(&chat, |this: &mut Shell, _, cx| {
                this.sync_transcript_search(cx);
            }));
        }

        let has_more_above = chat
            .read(cx)
            .transcript()
            .rows
            .iter()
            .any(|r| matches!(r, Row::Older { .. }));
        let prev_match = search
            .read(cx)
            .model()
            .current_message_uuid()
            .map(str::to_owned);
        if self.search_reads_chat(&search, &chat, cx) {
            let entries = extract_search_entries(chat.read(cx), cx);
            search.update(cx, |v, cx| v.set_entries(entries, cx));
        }
        let (needle, count, has_regex_error, current_uuid, find_highlight) = {
            let m = search.read(cx).model();
            (
                m.query().trim().to_owned(),
                m.count(),
                m.regex_error().is_some(),
                m.current_message_uuid().map(str::to_owned),
                find_highlight_from_model(m),
            )
        };

        let rebuilds = chat.read(cx).rebuilds();
        chat.update(cx, |v, cx| v.set_find_highlight(find_highlight, cx));
        if chat.read(cx).rebuilds() != rebuilds {
            // The query opened cards, whose text counts too.
            self.overlay.search_read.now = true;
        }

        if prev_match.is_none()
            && let Some(uuid) = current_uuid.as_deref()
        {
            chat.update(cx, |v, cx| {
                v.jump_to_row_uuid(uuid, cx);
            });
        } else if count == 0 && chat.read(cx).search_highlight().is_some() {
            chat.update(cx, |v, cx| v.set_search_highlight(None, cx));
        }

        if needle.is_empty() || has_regex_error {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = None;
            return;
        }

        let key = SearchPagingKey {
            tab: tab.clone(),
            needle,
        };

        if self.overlay.search_paging.active_key.as_ref() != Some(&key) {
            self.stop_search_paging(&search, cx);
            if self.overlay.search_paging.completed_key.as_ref() != Some(&key) {
                self.overlay.search_paging.completed_key = None;
            }
        }

        if self.overlay.search_paging.completed_key.as_ref() == Some(&key) {
            search.update(cx, |v, cx| v.set_loading_older(false, cx));
            return;
        }

        if !has_more_above {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        }

        if !matches!(self.overlay.search_paging.phase, SearchPagingPhase::Idle) {
            search.update(cx, |v, cx| v.set_loading_older(true, cx));
            return;
        }

        self.start_server_search(&tab, &search, key, cx);
    }

    /// Whether the find bar reads the chat's text now (GF646). It is read for
    /// a new query, and when the rows changed since, at most once in
    /// [`SEARCH_READ_PAUSE`]; once more after that pause, for the markdown
    /// the frames in between parsed. A redraw alone reads nothing.
    fn search_reads_chat(
        &mut self,
        search: &Entity<TranscriptSearchView>,
        chat: &Entity<TranscriptView>,
        cx: &mut Context<Self>,
    ) -> bool {
        let read = &mut self.overlay.search_read;
        let query = search.read(cx).model().query().trim();
        if query.is_empty() {
            *read = SearchRead::default();
            return false;
        }
        let of = (chat.entity_id(), chat.read(cx).rebuilds());
        let new_query = read.query != query || read.of.map(|(id, _)| id) != Some(of.0);
        let changed = read.of != Some(of);
        if !new_query && !read.now && !read.last && (!changed || read.held) {
            return false;
        }
        query.clone_into(&mut read.query);
        read.of = Some(of);
        // A new query's read doesn't hold back the first new rows.
        read.held = !std::mem::take(&mut read.now) && changed && !new_query;
        // The pause's own read starts another pause only for new rows.
        if !std::mem::take(&mut read.last) || changed {
            read.pause = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_READ_PAUSE).await;
                let _ = this.update(cx, |shell, cx| {
                    let read = &mut shell.overlay.search_read;
                    read.pause = None;
                    read.held = false;
                    read.last = true;
                    shell.sync_transcript_search(cx);
                });
            }));
        }
        true
    }

    /// True if `target_uuid` is already loaded in `tab`'s transcript (either
    /// as a message's primary uuid or inside its `folded_sdk_uuids`, matching
    /// `ChatState::resolve_uuid` / TS `jumpToUuid`).
    fn transcript_contains_uuid(
        &self,
        tab: &str,
        entries: &[SearchEntry],
        target_uuid: &str,
        cx: &App,
    ) -> bool {
        let mut found = false;
        self.searched(cx).read(tab, &mut |state| {
            found = state.messages.iter().any(|m| {
                m.uuid == target_uuid
                    || m.folded_sdk_uuids
                        .as_ref()
                        .is_some_and(|f| f.contains(target_uuid))
            });
        });
        found || entries.iter().any(|e| e.uuid == target_uuid)
    }

    /// How many messages `tab` has loaded, and the oldest one's uuid.
    fn loaded_messages(&self, tab: &str, cx: &App) -> (usize, Option<String>) {
        let mut loaded = (0, None);
        self.searched(cx).read(tab, &mut |s| {
            loaded = (s.messages.len(), s.messages.first().map(|m| m.uuid.clone()));
        });
        loaded
    }

    fn start_server_search(
        &mut self,
        tab: &str,
        search: &Entity<TranscriptSearchView>,
        key: SearchPagingKey,
        cx: &mut Context<Self>,
    ) {
        let url = format!(
            "/api/sessions/{}/search?q={}&limit=1",
            crate::route::encode_uri_component(tab),
            crate::route::encode_uri_component(&key.needle),
        );
        let req = FetchRequest {
            id: FetchId(0),
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
        };
        let Some(resp_rx) = self.searched(cx).fetch(req) else {
            self.stop_search_paging(search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        };
        let paging = &mut self.overlay.search_paging;
        paging.generation = paging.generation.wrapping_add(1);
        let generation = paging.generation;
        paging.active_key = Some(key);
        paging.phase = SearchPagingPhase::SearchingServer;
        search.update(cx, |v, cx| v.set_loading_older(true, cx));
        paging.task = Some(cx.spawn(async move |this, cx| {
            let outcome = resp_rx.await.ok();
            let _ = this.update(cx, |shell, cx| {
                shell.on_server_search_settled(generation, outcome, cx);
            });
        }));
    }

    fn on_server_search_settled(
        &mut self,
        generation: u64,
        outcome: Option<FetchOutcome>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(
            self.overlay.search_paging.phase,
            SearchPagingPhase::SearchingServer
        ) || self.overlay.search_paging.generation != generation
        {
            return;
        }
        let (Some(search), Some(tab)) =
            (self.overlay.search.clone(), self.overlay.search_tab.clone())
        else {
            return;
        };
        let pane = self.overlay.search_pane;
        let Some(chat) = self.pane_chat_view(pane, &tab, cx) else {
            self.stop_search_paging(&search, cx);
            return;
        };

        let (needle, has_regex_error) = {
            let m = search.read(cx).model();
            (m.query().trim().to_owned(), m.regex_error().is_some())
        };
        let key = SearchPagingKey {
            tab: tab.clone(),
            needle,
        };
        if self.overlay.search_paging.active_key.as_ref() != Some(&key) {
            self.sync_transcript_search(cx);
            return;
        }
        if key.needle.is_empty() || has_regex_error {
            self.stop_search_paging(&search, cx);
            return;
        }

        let Some(target_uuid) = outcome.as_ref().and_then(parse_oldest_hit_uuid) else {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        };

        let (entries, has_more_above) = {
            let tv = chat.read(cx);
            let has_more = tv
                .transcript()
                .rows
                .iter()
                .any(|r| matches!(r, Row::Older { .. }));
            (extract_search_entries(tv, cx), has_more)
        };

        if !has_more_above || self.transcript_contains_uuid(&tab, &entries, &target_uuid, cx) {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        }

        self.start_search_older_page(&tab, &search, key, target_uuid, 0, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn start_search_older_page(
        &mut self,
        tab: &str,
        search: &Entity<TranscriptSearchView>,
        key: SearchPagingKey,
        target_uuid: String,
        pages_loaded: usize,
        cx: &mut Context<Self>,
    ) {
        if pages_loaded >= MAX_SEARCH_PAGES {
            self.stop_search_paging(search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        }
        let Some(done_rx) = self.searched(cx).load_older(tab) else {
            self.stop_search_paging(search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        };
        let baseline = self.loaded_messages(tab, cx);
        let paging = &mut self.overlay.search_paging;
        paging.generation = paging.generation.wrapping_add(1);
        let generation = paging.generation;
        paging.active_key = Some(key);
        paging.phase = SearchPagingPhase::PagingOlder {
            target_uuid,
            baseline,
            pages_loaded: pages_loaded + 1,
        };
        search.update(cx, |v, cx| v.set_loading_older(true, cx));
        paging.task = Some(cx.spawn(async move |this, cx| {
            let _ = done_rx.await;
            let _ = this.update(cx, |shell, cx| {
                shell.on_search_older_settled(generation, cx);
            });
        }));
    }

    fn on_search_older_settled(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.overlay.search_paging.generation != generation {
            return;
        }
        let (target_uuid, baseline, pages_loaded) = match &self.overlay.search_paging.phase {
            SearchPagingPhase::PagingOlder {
                target_uuid,
                baseline,
                pages_loaded,
            } => (target_uuid.clone(), baseline.clone(), *pages_loaded),
            _ => return,
        };
        let (Some(search), Some(tab)) =
            (self.overlay.search.clone(), self.overlay.search_tab.clone())
        else {
            return;
        };
        let pane = self.overlay.search_pane;
        let Some(chat) = self.pane_chat_view(pane, &tab, cx) else {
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
            (extract_search_entries(tv, cx), has_more)
        };
        let prev_match = search
            .read(cx)
            .model()
            .current_message_uuid()
            .map(str::to_owned);
        search.update(cx, |v, cx| v.set_entries(entries.clone(), cx));
        let (needle, has_regex_error, current_uuid, find_highlight) = {
            let m = search.read(cx).model();
            (
                m.query().trim().to_owned(),
                m.regex_error().is_some(),
                m.current_message_uuid().map(str::to_owned),
                find_highlight_from_model(m),
            )
        };

        chat.update(cx, |v, cx| v.set_find_highlight(find_highlight, cx));

        if prev_match.is_none()
            && let Some(uuid) = current_uuid.as_deref()
        {
            chat.update(cx, |v, cx| {
                v.jump_to_row_uuid(uuid, cx);
            });
        }

        let key = SearchPagingKey {
            tab: tab.clone(),
            needle,
        };
        if self.overlay.search_paging.active_key.as_ref() != Some(&key) {
            self.sync_transcript_search(cx);
            return;
        }

        if key.needle.is_empty() || has_regex_error {
            self.stop_search_paging(&search, cx);
            return;
        }

        if self.transcript_contains_uuid(&tab, &entries, &target_uuid, cx) {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        }

        // `jumpToUuid`: a page with new messages goes on, whatever their text.
        let made_progress = self.loaded_messages(&tab, cx) != baseline;

        if !has_more_above || !made_progress {
            self.stop_search_paging(&search, cx);
            self.overlay.search_paging.completed_key = Some(key);
            return;
        }

        self.start_search_older_page(&tab, &search, key, target_uuid, pages_loaded, cx);
    }

    fn stop_search_paging(
        &mut self,
        search: &Entity<TranscriptSearchView>,
        cx: &mut Context<Self>,
    ) {
        let paging = &mut self.overlay.search_paging;
        paging.generation = paging.generation.wrapping_add(1);
        paging.active_key = None;
        paging.phase = SearchPagingPhase::Idle;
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
        self.open_viewer_in(PaneId::Main, model, window, cx);
    }

    fn open_viewer_in(
        &mut self,
        pane: PaneId,
        model: TranscriptViewerModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(pane, window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| TranscriptViewerOverlayView::new(model, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this: &mut Shell, _, e: &TranscriptViewerEvent, window, cx| match e {
                TranscriptViewerEvent::Close => this.close_overlay_in(pane, window, cx),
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
        self.open_overlay_in(PaneId::Main, "transcript", window, cx)
    }

    /// The routes the context, skills and diff overlays read (U10b1).
    pub fn set_overlay_data(&mut self, sources: OverlaySources, cx: &mut Context<Self>) {
        self.overlay.sources = Some(sources);
        cx.notify();
    }

    fn show_context(
        &mut self,
        pane: &Pane,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let sid = pane.awake_session();
        let data = self.overlay.sources.clone().map(|s| s.data);
        self.remember_focus(pane.id, window, cx);
        let v = cx.new(|cx| {
            let mut v = ContextOverlayView::new(sid, data, theme, cx);
            if let Some(e) = error {
                v.fail(e, cx);
            }
            v
        });
        let sub = self.close_on(pane.id, &v, window, cx);
        self.show(
            OverlayKind::Context,
            OverlayView::Context(v),
            sub,
            window,
            cx,
        );
    }

    /// ChatSurface's `setOverlay(name)` for the built overlays (`context`,
    /// `skills`, `diff`, `transcript`, `status`, `rename`, `worktrees`,
    /// `output-style`, `mobile`, `cost`).
    pub fn open_named_overlay(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_overlay_in(PaneId::Main, name, window, cx)
    }

    /// [`Self::open_named_overlay`] over the chat of `at`, in `window`.
    pub fn open_overlay_in(
        &mut self,
        at: PaneId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pane) = self.pane(at, cx) else {
            return false;
        };
        let theme = self.theme;
        let sources = self.overlay.sources.clone();
        match name {
            "context" => {
                // The breakdown needs the session: a restored tab wakes for
                // it, and the overlay loads once it is up
                // ([`Self::follow_session`]).
                let mut error = context_unavailable(&pane);
                let failed = error.is_some();
                if let Some(chat) = &pane.chat
                    && let Some(tab) = chat.resting()
                {
                    chat.switch_to(&tab.session);
                    error = None;
                }
                self.show_context(&pane, error, window, cx);
                if failed && let Some(o) = self.overlay.open.iter_mut().find(|o| o.pane == at) {
                    // Tried again: the same error counts as news.
                    o.reads = None;
                }
                true
            }
            "skills" => {
                let sid = pane.awake_session();
                let ws_root = self.state.active_workspace().map(|w| w.root_path.clone());
                let (agents, skills, commands, cwd) = match &pane.chat {
                    Some(c) => {
                        let s = c.page_state();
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
                self.remember_focus(at, window, cx);
                let v = cx.new(|cx| SkillsOverlayView::new(model, sid, data, theme, cx));
                let sub = self.close_on(at, &v, window, cx);
                self.show(OverlayKind::Skills, OverlayView::Skills(v), sub, window, cx);
                true
            }
            "diff" => {
                // The route's workspace (`workspaceId={activeWorkspaceId}`,
                // ChatSurface.tsx:390, :3039; U21p6i13), not the store's:
                // on a workspace another client deleted, its routes' 404
                // (`workspace not found`, the TS's red status error).
                let ws = self.pane_workspace(&pane);
                let token = diff_token(&pane);
                let (git, data) = match sources {
                    Some(s) => (Some(s.git), Some(s.data)),
                    None => (None, None),
                };
                self.remember_focus(at, window, cx);
                let root = ws.as_deref().and_then(|ws| {
                    let all = self.state.workspaces().iter();
                    let ws = all.into_iter().find(|w| w.id == ws)?;
                    Some(ws.root_path.clone())
                });
                let folder = root
                    .filter(|_| data.is_some())
                    .and_then(|root| crate::card_host::chat_folder(&pane, &root));
                let v = cx.new(|cx| {
                    let mut v = DiffOverlayView::with_data(ws, &token, git, data, theme, cx);
                    if let Some((folder, _)) = folder {
                        v.of_chat(folder, cx);
                    }
                    v
                });
                let sub = self.close_on(at, &v, window, cx);
                self.show(OverlayKind::Diff, OverlayView::Diff(v), sub, window, cx);
                true
            }
            "transcript" => {
                let Some(tab) = pane.tab.clone() else {
                    return false;
                };
                let (rows, raw_json) = pane
                    .view
                    .as_ref()
                    .map(|v| {
                        let inputs = pane.read(tool_inputs).unwrap_or_default();
                        extract_viewer_rows(v.read(cx), &inputs)
                    })
                    .unwrap_or_default();
                let title = match at {
                    PaneId::Window(_) => pane
                        .read(|s| s.session_title.as_str().map(str::to_owned))
                        .flatten()
                        .unwrap_or_else(|| crate::tabs::short_id(&tab)),
                    _ => self
                        .tab_views()
                        .into_iter()
                        .find(|t| t.id == tab)
                        .map(|t| t.label)
                        .unwrap_or_default(),
                };
                let model = TranscriptViewerModel::from_rows(Some(tab), title, rows, raw_json);
                self.open_viewer_in(at, model, window, cx);
                true
            }
            "status" => {
                let facts = self.status_facts(&pane, cx);
                let data = sources.map(|s| s.data);
                self.remember_focus(at, window, cx);
                let view =
                    cx.new(|cx| StatusOverlayView::with_data(facts, data, theme, window, cx));
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &StatusEvent, window, cx| match e {
                        StatusEvent::Close => this.close_overlay_in(at, window, cx),
                        StatusEvent::Navigate(href) => {
                            let href = href.clone();
                            this.close_overlay_in(at, window, cx);
                            this.open_page(at, &href, cx);
                        }
                    },
                );
                self.show(
                    OverlayKind::Status,
                    OverlayView::Status(view),
                    sub,
                    window,
                    cx,
                );
                true
            }
            "rename" => {
                self.remember_focus(at, window, cx);
                let view = cx.new(|cx| RenameOverlayView::new(theme, window, cx));
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &RenameEvent, window, cx| match e {
                        RenameEvent::Close => this.close_overlay_in(at, window, cx),
                        RenameEvent::Submit(title) => {
                            this.rename_submit(at, title.clone(), window, cx);
                        }
                    },
                );
                self.show(
                    OverlayKind::Rename,
                    OverlayView::Rename(view),
                    sub,
                    window,
                    cx,
                );
                true
            }
            "worktrees" => {
                let cwd = pane
                    .read_chat(cx, |s| s.cwd.as_str().map(str::to_owned))
                    .flatten();
                let data = self.overlay_data_arc();
                self.remember_focus(at, window, cx);
                let view =
                    cx.new(|cx| WorktreesOverlayView::new(cwd.as_deref(), data, theme, window, cx));
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &WorktreesEvent, window, cx| match e {
                        WorktreesEvent::Close => this.close_overlay_in(at, window, cx),
                        WorktreesEvent::Open(path) => {
                            this.open_worktree(at, path.clone(), window, cx)
                        }
                    },
                );
                self.show(
                    OverlayKind::Worktrees,
                    OverlayView::Worktrees(view),
                    sub,
                    window,
                    cx,
                );
                true
            }
            "output-style" => {
                // `overlay === "output-style" && session.sessionId`: the
                // command checked for a session first.
                let Some(sid) = pane.session(cx) else {
                    return true;
                };
                let data = self.overlay_data_arc();
                self.remember_focus(at, window, cx);
                let view = cx.new(|cx| OutputStyleOverlayView::new(&sid, data, theme, window, cx));
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &OutputStyleEvent, window, cx| match e {
                        OutputStyleEvent::Close => this.close_overlay_in(at, window, cx),
                        OutputStyleEvent::Notice(text) => {
                            this.pane_toast(at, text.clone(), None, cx)
                        }
                    },
                );
                self.show(
                    OverlayKind::OutputStyle,
                    OverlayView::OutputStyle(view),
                    sub,
                    window,
                    cx,
                );
                true
            }
            "mobile" => {
                self.remember_focus(at, window, cx);
                let view = cx.new(|cx| {
                    MobileQrOverlayView::new(claudius_overlays::mobile::URL, theme, window, cx)
                });
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &MobileEvent, window, cx| match e {
                        MobileEvent::Close => this.close_overlay_in(at, window, cx),
                        MobileEvent::OpenLink(url) => {
                            crate::link_target::open(url, cx);
                        }
                    },
                );
                self.show(
                    OverlayKind::Mobile,
                    OverlayView::Mobile(view),
                    sub,
                    window,
                    cx,
                );
                true
            }
            "cost" => {
                let facts = self.cost_facts(&pane, cx);
                let data = self.overlay_data_arc();
                self.remember_focus(at, window, cx);
                let view = cx.new(|cx| CostOverlayView::new(facts, Some(data), theme, window, cx));
                let sub = cx.subscribe_in(
                    &view,
                    window,
                    move |this: &mut Shell, _, e: &CostEvent, window, cx| match e {
                        CostEvent::Close => this.close_overlay_in(at, window, cx),
                        CostEvent::Navigate(href) => {
                            let href = href.clone();
                            this.close_overlay_in(at, window, cx);
                            this.open_page(at, &href, cx);
                        }
                    },
                );
                self.show(OverlayKind::Cost, OverlayView::Cost(view), sub, window, cx);
                true
            }
            _ => false,
        }
    }

    /// The workspace of `pane`'s chat: the route's for the main window's
    /// (`workspaceId={activeWorkspaceId}`, U21p6i13).
    pub(crate) fn pane_workspace(&self, pane: &Pane) -> Option<String> {
        match pane.id {
            PaneId::Window(_) => pane.workspace.clone(),
            _ => self.state.route().workspace().map(str::to_owned),
        }
    }

    /// The status card's facts now (a chat with no session: the hook's
    /// initial state), with the chat's workspace: `workspaceId=
    /// {activeWorkspaceId}`, `kind === "workspace" ? contextId : null`
    /// (ChatSurface.tsx:494, :3164), as the diff card's.
    fn status_facts(&self, pane: &Pane, cx: &App) -> StatusFacts {
        let mut facts = pane.read_chat(cx, status_facts_of).unwrap_or_default();
        facts.workspace_id = self.pane_workspace(pane);
        if facts.session_id.is_none() {
            // A restored tab's picture isn't in yet.
            facts.session_id = pane.session(cx);
        }
        facts
    }

    /// The cost overlay's facts now (ChatSurface.tsx:3027-3035).
    fn cost_facts(&self, pane: &Pane, cx: &App) -> CostFacts {
        let mut facts = pane.read_chat(cx, cost_facts_of).unwrap_or_default();
        if pane.chat.is_some() {
            // Its breakdown's route resumes the session.
            facts.session_id = pane.awake_session();
        }
        facts
    }

    /// The `OverlayData` for output-style / worktrees overlays: the shell's
    /// wired sources, else the demo fixture.
    fn overlay_data_arc(&self) -> Arc<dyn OverlayData> {
        self.overlay
            .sources
            .as_ref()
            .map(|s| s.data.clone())
            .unwrap_or_else(|| Arc::new(FixtureOverlayData::demo()))
    }

    /// [`Self::chat_toast_for`] in `pane`'s chat.
    pub(crate) fn pane_toast(
        &self,
        pane: PaneId,
        text: String,
        ms: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.pane(pane, cx) {
            p.toast(text, ms, cx);
        }
    }

    /// `showToast(text, ms)`.
    pub(crate) fn chat_toast_for(&self, text: String, ms: Option<f64>, cx: &mut Context<Self>) {
        self.pane_toast(PaneId::Main, text, ms, cx);
    }

    /// `onRenameSubmit(title)` (ChatSurface.tsx:2237-2246): with no
    /// session nothing happens (the form stays); otherwise
    /// `renameTitle(title)`, and once it settles `setOverlay(null)` (any
    /// of ChatSurface's overlays open then) and the toast `/rename <title>`
    /// shows (`Renamed`, the warning, or `Rename failed: …`).
    fn rename_submit(
        &mut self,
        at: PaneId,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        let (Some(target), Some(sid)) = (&pane.target, pane.session(cx)) else {
            return;
        };
        let rx = target.call(&sid, SessionCall::RenameTitle { title });
        cx.spawn_in(window, async move |this, cx| {
            let v = rx.await.ok();
            this.update_in(cx, |this, window, cx| {
                if this
                    .overlay_kind_in(at)
                    .is_some_and(OverlayKind::is_chat_surface)
                {
                    this.close_overlay_in(at, window, cx);
                }
                for a in settle(&Then::Renamed, Settled::Call(v.as_ref())) {
                    if let Action::Toast { text, ms } = a {
                        this.pane_toast(at, text, ms, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// WorktreesOverlay's `onOpen(path)` (ChatSurface.tsx:3083-3088):
    /// `setOverlay(null)`, `createSessionAt(path)` on the chat, the toast.
    fn open_worktree(
        &mut self,
        at: PaneId,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_overlay_in(at, window, cx);
        let toast = opened_toast(&path);
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        if let Some(chat) = &pane.chat {
            chat.start_fresh_at(&path);
        }
        pane.toast(toast, None, cx);
    }

    fn close_on<V: gpui_kit::EventEmitter<OverlayEvent>>(
        &mut self,
        at: PaneId,
        v: &Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            v,
            window,
            move |this: &mut Shell, _, e: &OverlayEvent, window, cx| match e {
                OverlayEvent::Close => this.close_overlay_in(at, window, cx),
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
        let advisor = self
            .pane(PaneId::Main, cx)
            .and_then(|p| p.chat.as_ref().map(|c| c.page_state().advisor_offered()))
            .unwrap_or_else(claudius_core::advisor::offered_here);
        let commands: Vec<_> = SLASH_COMMANDS
            .iter()
            .filter(|c| advisor || c.name != "advisor")
            .cloned()
            .collect();
        let mut items = build_items(
            workspace_id_from_pathname(&pathname),
            &commands,
            &crate::shortcuts::palette_rows(mac(), crate::shortcuts::active(cx)),
        );
        items.retain(leads_somewhere);
        self.remember_focus(PaneId::Main, window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| CommandPaletteView::new(items, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, e: &PaletteEvent, window, cx| match e {
                PaletteEvent::Close => this.close_overlay_in(PaneId::Main, window, cx),
                PaletteEvent::Navigate(href) => {
                    let href = href.clone();
                    this.close_overlay_in(PaneId::Main, window, cx);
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
        // Without the Electron-only actions (U18a6).
        let model = CheatsheetModel::new(crate::shortcuts::cheatsheet_rows(
            mac(),
            crate::shortcuts::active(cx),
        ));
        self.open_help_view(
            PaneId::Main,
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
        self.open_help_in(PaneId::Main, topic, window, cx);
    }

    /// [`Self::open_help`] over the chat of `at`.
    pub(crate) fn open_help_in(
        &mut self,
        at: PaneId,
        topic: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        let (commands, skills, hidden) = help_lists(&pane);
        let mut model = HelpModel::new(commands, skills, topic);
        if let Some(name) = hidden {
            model = model.without(name);
        }
        let content = HelpContent::Commands(model);
        self.open_help_view(at, OverlayKind::Help, content, window, cx);
        self.load_help_commands(&pane, window, cx);
    }

    /// `useSdkCommands(sessionId)` for the open `/help`: the composer's
    /// list at once, then the session's. A failed read keeps what shows.
    fn load_help_commands(&mut self, pane: &Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(OverlayView::Help(help)) = self.open_in(pane.id).map(|o| &o.view) else {
            return;
        };
        let help = help.downgrade();
        let loaded = pane
            .composer
            .as_ref()
            .and_then(|c| c.read(cx).model().sdk_commands().map(sdk_command_infos));
        if loaded.is_some() {
            let _ = help.update(cx, |v, cx| v.set_rich_commands(loaded, cx));
        }
        let Some(sid) = pane.session(cx) else {
            return;
        };
        let Some(rx) = pane.fetch(FetchRequest {
            id: FetchId(0),
            method: "GET",
            url: format!(
                "/api/sessions/{}/commands",
                crate::route::encode_uri_component(&sid)
            ),
            headers: Vec::new(),
            body: None,
        }) else {
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(FetchOutcome::Response { status, body }) = rx.await
                && (200..300).contains(&status)
                && let Ok(d) = serde_json::from_str(&body)
                && let Some(list) = claudius_composer::slash::sdk_commands_of(Some(&d))
            {
                let _ = help.update(cx, |v, cx| {
                    v.set_rich_commands(Some(sdk_command_infos(&list)), cx);
                });
            }
        })
        .detach();
    }

    fn open_help_view(
        &mut self,
        at: PaneId,
        kind: OverlayKind,
        content: HelpContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(at, window, cx);
        let theme = self.theme;
        let view = cx.new(|cx| HelpOverlayView::new(content, theme, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            move |this: &mut Shell, _, e: &HelpEvent, window, cx| match e {
                HelpEvent::Close => this.close_overlay_in(at, window, cx),
            },
        );
        self.show(kind, OverlayView::Help(view), sub, window, cx);
    }

    /// The pane the next overlay opens in, and the focus to give back: what
    /// had it before the pane's first overlay (the one being replaced has had
    /// it since). Read before the new overlay's field takes it. In the main
    /// window it replaces an open palette or cheatsheet too.
    fn remember_focus(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.open_in(at).or_else(|| {
            let layout = self.layout_overlay();
            layout.filter(|_| at.in_main_window())
        });
        let restore = match was {
            Some(o) => o.restore.clone(),
            None => window.focused(cx),
        };
        self.overlay.opening = (at, restore);
    }

    /// Takes the overlay of `pane` out.
    fn take_overlay(&mut self, pane: PaneId) -> Option<OpenOverlay> {
        let at = self.overlay.open.iter().position(|o| o.pane == pane)?;
        Some(self.overlay.open.remove(at))
    }

    /// Closes the overlay `pane` has open, from outside its window.
    pub(crate) fn close_overlay_of(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(closed) = self.take_overlay(pane) else {
            return;
        };
        let restore = closed.restore;
        let window = self.window_of(pane);
        // Deferred: that window may be the one being updated.
        cx.defer(move |cx| {
            if let (Some(window), Some(restore)) = (window, restore) {
                let _ = window.update(cx, |_, window, cx| window.focus(&restore, cx));
            }
        });
        self.draw_window_overlay(pane, cx);
        cx.notify();
    }

    /// Hands a pop-out the overlay it draws, or takes it away.
    fn draw_window_overlay(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let PaneId::Window(id) = pane else { return };
        let drawn = self
            .open_in(pane)
            .and_then(|open| overlay_view(self, open, cx));
        if let Some(view) = self.detached_view(id) {
            view.update(cx, |v, cx| v.set_overlay(drawn, cx));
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
        let (pane, restore) = std::mem::take(&mut self.overlay.opening);
        self.overlay
            .open
            .retain(|o| o.pane != pane && (o.kind.is_chat_surface() || !pane.in_main_window()));
        window.focus(&view.focus(cx), cx);
        self.overlay.open.push(OpenOverlay {
            kind,
            view,
            restore,
            _sub: sub,
            reads: None,
            pane,
        });
        // A palette stays over a pop-out's that opens after it.
        self.overlay.open.sort_by_key(|o| !o.kind.is_chat_surface());
        let reads = self.overlay_reads(pane, cx);
        if let Some(o) = self.overlay.open.iter_mut().find(|o| o.pane == pane) {
            o.reads = reads;
        }
        // The keys are in that pane now.
        match pane {
            PaneId::Main if kind.is_chat_surface() => {
                self.set_active_pane(SplitPaneId::Primary, cx)
            }
            PaneId::Split => self.set_active_pane(SplitPaneId::Split, cx),
            _ => {}
        }
        self.draw_window_overlay(pane, cx);
        cx.notify();
    }

    /// Focuses the overlay open in `pane`; whether there is one.
    pub(crate) fn refocus_overlay(
        &self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let focus = self.open_in(pane).map(|o| o.view.focus(cx));
        if let Some(focus) = &focus {
            window.focus(focus, cx);
        }
        focus.is_some()
    }

    /// Closes the chat's overlays in the main window (`ChatSurface`
    /// unmounted). The focus goes to the shell as their field leaves the tree
    /// ([`sync`]'s fallback).
    pub(crate) fn drop_chat_overlay(&mut self, cx: &mut Context<Self>) {
        let open = self.overlay.open.len();
        self.overlay
            .open
            .retain(|o| !(o.pane.in_main_window() && o.kind.is_chat_surface()));
        if self.overlay.open.len() != open {
            cx.notify();
        }
    }

    /// What `at`'s open overlay's props say it reads, for the ones that load
    /// it when they change (`sessionId`; Skills' lists too).
    fn overlay_reads(&self, at: PaneId, cx: &App) -> Option<String> {
        let kind = self.overlay_kind_in(at)?;
        let pane = self.pane(at, cx)?;
        match kind {
            OverlayKind::Context => Some(format!(
                "{:?} {:?}",
                pane.awake_session(),
                context_unavailable(&pane)
            )),
            OverlayKind::Skills => {
                let lists = pane.chat.as_ref().map(|c| {
                    let s = c.page_state();
                    (
                        s.agents.len(),
                        s.skills.len(),
                        s.slash_commands.len(),
                        s.cwd.clone(),
                    )
                });
                Some(format!("{:?} {lists:?}", pane.awake_session()))
            }
            OverlayKind::Help => Some(format!(
                "{:?} {:?}",
                pane.awake_session(),
                help_lists(&pane)
            )),
            // Its route answers once the session is up.
            OverlayKind::OutputStyle => pane
                .session(cx)
                .map(|id| format!("{id} {}", pane.awake_session().is_some())),
            _ => None,
        }
    }

    /// The chat went to another session under an open Context, Skills or
    /// Output style overlay of `at`: it opens again on that one, as the TS's
    /// loads for its new `sessionId` (GF194). The keyboard stays where it is.
    /// An open `/help` or `/worktrees` takes what the session says now and
    /// keeps what was typed in it (GF290).
    fn follow_session(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open_in(at) else {
            return;
        };
        let name = match (open.kind, &open.view) {
            (OverlayKind::Worktrees, OverlayView::Worktrees(v)) => {
                let cwd = self.pane(at, cx).and_then(|pane| {
                    pane.read_chat(cx, |s| s.cwd.as_str().map(str::to_owned))
                        .flatten()
                });
                if cwd.is_some() {
                    v.update(cx, |v, cx| v.set_cwd(cwd.as_deref(), cx));
                }
                return;
            }
            (OverlayKind::Help, OverlayView::Help(v)) => {
                let (v, reads) = (v.clone(), self.overlay_reads(at, cx));
                if reads.is_some()
                    && reads != open.reads
                    && let Some(pane) = self.pane(at, cx)
                {
                    if let Some(o) = self.overlay.open.iter_mut().find(|o| o.pane == at) {
                        o.reads = reads;
                    }
                    let (commands, skills, hidden) = help_lists(&pane);
                    v.update(cx, |v, cx| v.set_sdk(commands, skills, hidden, cx));
                    self.load_help_commands(&pane, window, cx);
                }
                return;
            }
            (OverlayKind::Context, _) => "context",
            (OverlayKind::Skills, _) => "skills",
            (OverlayKind::OutputStyle, _) => "output-style",
            _ => return,
        };
        // Under a palette it waits: opening one closes that.
        if at.in_main_window() && self.layout_overlay().is_some() {
            return;
        }
        let reads = self.overlay_reads(at, cx);
        if reads.is_some() && reads != open.reads {
            let elsewhere = window
                .focused(cx)
                .filter(|_| !open.view.focus(cx).contains_focused(window, cx));
            let active = self.focused_pane();
            if name != "context" {
                self.open_overlay_in(at, name, window, cx);
            } else if let Some(pane) = self.pane(at, cx) {
                // Never wakes the tab: only opening it does.
                self.show_context(&pane, context_unavailable(&pane), window, cx);
            }
            if let Some(focus) = elsewhere {
                window.focus(&focus, cx);
                self.set_active_pane(active, cx);
            }
        }
    }

    /// Closes the newest open overlay and gives the focus back.
    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay_in(self.overlay_pane(), window, cx);
    }

    /// Closes the overlay of `pane`, whose window is `window`.
    fn close_overlay_in(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.take_overlay(pane) else {
            return;
        };
        let own = match pane {
            PaneId::Window(id) => self.detached_view(id).map(|v| v.read(cx).root_focus()),
            _ => Some(self.focus.clone()),
        };
        if let Some(restore) = closed.restore.or(own) {
            window.focus(&restore, cx);
        }
        self.draw_window_overlay(pane, cx);
        cx.notify();
    }
}

impl OverlayView {
    /// Its field's focus.
    fn focus(&self, cx: &App) -> FocusHandle {
        match self {
            OverlayView::Palette(v) => v.read(cx).focus(cx),
            OverlayView::Help(v) => v.read(cx).focus(cx),
            OverlayView::Context(v) => v.read(cx).focus(cx),
            OverlayView::Skills(v) => v.read(cx).focus(cx),
            OverlayView::Diff(v) => v.read(cx).focus(cx),
            OverlayView::TranscriptViewer(v) => v.read(cx).focus(cx),
            OverlayView::Status(v) => v.read(cx).focus(cx),
            OverlayView::Rename(v) => v.read(cx).focus(cx),
            OverlayView::Worktrees(v) => v.read(cx).focus(cx),
            OverlayView::OutputStyle(v) => v.read(cx).focus(cx),
            OverlayView::Mobile(v) => v.read(cx).focus(cx),
            OverlayView::Cost(v) => v.read(cx).focus(cx),
        }
    }
}

/// `diffRefreshToken(session.recentEdits)`.
fn diff_token(pane: &Pane) -> String {
    match &pane.chat {
        Some(c) => diff_refresh_token(
            c.page_state()
                .recent_edits
                .iter()
                .map(|e| e.done.unwrap_or(false)),
        ),
        None => diff_refresh_token(std::iter::empty()),
    }
}

/// What `/help` lists from the pane's chat: its commands, its skills and
/// the command it leaves out.
fn help_lists(pane: &Pane) -> (Vec<String>, Vec<String>, Option<&'static str>) {
    let (commands, skills, advisor) = match &pane.chat {
        Some(chat) => {
            let s = chat.page_state();
            (
                s.slash_commands.clone(),
                s.skills.clone(),
                s.advisor_offered(),
            )
        }
        None => (
            Vec::new(),
            Vec::new(),
            claudius_core::advisor::offered_here(),
        ),
    };
    (commands, skills, (!advisor).then_some("advisor"))
}

/// Why `/context` has nothing to load: the tab's resume failed, or
/// another process runs the session.
fn context_unavailable(pane: &Pane) -> Option<String> {
    let chat = pane.chat.as_ref()?;
    if let Some(r) = chat.resting() {
        return r.error;
    }
    let s = chat.state();
    (s.resting() && s.is_owned_elsewhere())
        .then(|| "This session is running in another Claudius process.".to_owned())
}

/// The open overlay of `at` follows its pane's session.
fn follow(shell: &mut Shell, at: PaneId, window: &mut Window, cx: &mut Context<Shell>) {
    shell.follow_session(at, window, cx);
    // The open `/diff` follows the session's edits (`refreshToken`).
    if let Some(OverlayView::Diff(v)) = shell.open_in(at).map(|o| &o.view)
        && let Some(pane) = shell.pane(at, cx)
    {
        let v = v.clone();
        let token = diff_token(&pane);
        v.update(cx, |v, cx| v.set_refresh_token(&token, cx));
    }
}

/// The screen of the page on screen, if it has keys of its own.
fn page_focus(shell: &Shell, cx: &App) -> Option<FocusHandle> {
    let Route::Workspace { page, .. } = shell.state().route() else {
        return None;
    };
    match page {
        WorkspacePage::Git => shell.git.as_ref()?.read(cx).focus_handle(),
        WorkspacePage::Sessions => Some(shell.sessions.as_ref()?.read(cx).focus_handle()),
        WorkspacePage::Files { .. } => Some(shell.files_screen()?.read(cx).focus_handle(cx)),
        _ => None,
    }
}

/// [`sync`] for a pop-out: its chat changed.
pub(crate) fn sync_window(
    shell: &mut Shell,
    pane: PaneId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    if shell.open_in(pane).is_some() {
        follow(shell, pane, window, cx);
        shell.draw_window_overlay(pane, cx);
    }
    if shell.overlay.search.is_some() && shell.overlay.search_pane == pane {
        if shell.pane_chat_tab(pane, cx) != shell.overlay.search_tab {
            shell.close_transcript_search(window, cx);
        } else {
            shell.sync_transcript_search(cx);
        }
    }
}

/// Registers the shell as the window's focus-lost fallback (once): when
/// the focused element leaves the tree (the composer as the chat route
/// unmounts it, an overlay's field), the open overlay, else the page on
/// screen, else the shell's root takes the focus, so their keys and the
/// chords (⌘K, ⌘/, the nav shortcuts) keep answering, as the TS's
/// listeners on `window` do (GF476). GPUI dispatches an unrendered focus
/// from the window's root view, outside the shell's key context.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if shell.overlay.focus_lost.is_none() {
        let sub = cx.on_focus_lost(window, |this: &mut Shell, window, cx| {
            let at = (this.main_overlay().map(|o| o.view.focus(cx)))
                .or_else(|| page_focus(this, cx))
                .unwrap_or_else(|| this.focus.clone());
            window.focus(&at, cx);
            // A prompt card that just closed with the focus: the composer
            // (U22l3).
            crate::composer_host::land_after_cards(this, window, cx, false);
        });
        shell.overlay.focus_lost = Some(sub);
    }
    for at in [PaneId::Main, PaneId::Split] {
        follow(shell, at, window, cx);
    }
    // Keep the in-session find bar's entries in sync with the active chat
    // transcript (and close it if the user navigated away from chat).
    if shell.overlay.search.is_some() && shell.overlay.search_pane.in_main_window() {
        if !shell.state.on_chat() {
            shell.close_transcript_search(window, cx);
        } else if let Some(tab) = shell.pane_chat_tab(shell.overlay.search_pane, cx) {
            if shell.overlay.search_tab.as_deref() != Some(tab.as_str()) {
                shell.close_transcript_search(window, cx);
            } else {
                shell.sync_transcript_search(cx);
            }
        } else {
            shell.close_transcript_search(window, cx);
        }
    }
}

/// The in-session transcript search bar, when open on the chat route (U10b2).
pub(crate) fn transcript_search_element(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    transcript_search_element_for_pane(shell, PaneId::Main, cx)
}

/// The in-session transcript find bar for `pane` (only rendered in the pane
/// that owns it, U40).
pub(crate) fn transcript_search_element_for_pane(
    shell: &Shell,
    pane: PaneId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    if shell.overlay.search_pane != pane {
        return None;
    }
    let theme = shell.theme;
    let v = shell.overlay.search.as_ref()?;
    v.update(cx, |v, cx| v.set_theme(theme, cx));
    Some(v.clone().into_any_element())
}

/// The open ChatSurface overlay (`OverlayKind::is_chat_surface`, `z-50`,
/// `ChatSurface.tsx:3004-3089`), drawn before the chat's `z-50` prompt cards
/// (U21c2x).
pub(crate) fn chat_element(
    shell: &Shell,
    pane: PaneId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let open = shell.open_in(pane)?;
    (open.kind.is_chat_surface()).then(|| element(shell, open, cx))?
}

/// The open layout overlay (`CommandPalette` / `Cheatsheet`, `z-50`,
/// `app/layout.tsx:136`), drawn after ChatSurface and its `z-50` prompt cards
/// (U21c2x).
pub(crate) fn layout_element(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    element(shell, shell.layout_overlay()?, cx)
}

/// An open overlay, over its pane or the whole window (its theme follows the
/// shell's).
fn element(shell: &Shell, open: &OpenOverlay, cx: &mut Context<Shell>) -> Option<AnyElement> {
    overlay_view(shell, open, cx).map(IntoElement::into_any_element)
}

/// An open overlay's view, on its pane's facts of now.
fn overlay_view(shell: &Shell, open: &OpenOverlay, cx: &mut Context<Shell>) -> Option<AnyView> {
    let pane = shell.pane(open.pane, cx)?;
    let theme = shell.theme;
    match &open.view {
        OverlayView::Palette(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Help(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Context(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Skills(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Diff(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::TranscriptViewer(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Status(v) => {
            let facts = shell.status_facts(&pane, cx);
            v.update(cx, |v, cx| {
                v.set_theme(theme, cx);
                v.set_facts(facts, cx);
            });
            Some(v.clone().into())
        }
        OverlayView::Rename(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Worktrees(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        // `overlay === "output-style" && session.sessionId`.
        OverlayView::OutputStyle(v) => {
            pane.session(cx)?;
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Mobile(v) => {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
            Some(v.clone().into())
        }
        OverlayView::Cost(v) => {
            let facts = shell.cost_facts(&pane, cx);
            v.update(cx, |v, cx| {
                v.set_theme(theme, cx);
                v.set_facts(facts, cx);
            });
            Some(v.clone().into())
        }
    }
}

/// The composer's command rows as `/help` reads them.
fn sdk_command_infos(list: &[claudius_composer::slash::SdkCommand]) -> Vec<SdkCommandInfo> {
    list.iter()
        .map(|c| SdkCommandInfo {
            name: c.name.clone(),
            description: c.description.clone(),
            argument_hint: c.argument_hint.clone(),
            aliases: c.aliases.clone(),
            builtin: claudius_agent::js::truthy(&c.builtin),
        })
        .collect()
}

/// The status card's facts off a chat's state (ChatSurface.tsx:3161-3178),
/// through claudius-status's own reading of it (`StatusProps::of`, the
/// status line's props) and its worktree badge rule. The workspace id is
/// the route's, not the chat state's: the shell sets it.
pub fn status_facts_of(s: &ChatState) -> StatusFacts {
    let p = claudius_status::line::StatusProps::of(s);
    let worktree =
        claudius_status::line::worktree_badge(p.agent_cwd.as_deref(), p.session_root.as_deref())
            .is_some();
    StatusFacts {
        session_id: p.session_id,
        cwd: p.session_root,
        workspace_id: None,
        model: p.model,
        permission_mode: p.permission_mode,
        ready: p.ready,
        pending: p.pending,
        // `toolCount={0}`.
        tool_count: 0,
        agent_count: s.agents.len(),
        skill_count: s.skills.len(),
        slash_count: s.slash_commands.len(),
        main_agent: p.main_agent,
        worktree,
        account: p.account.map(|a| Account {
            label: a.label,
            drift_to: a.drift_to,
        }),
    }
}

/// The cost overlay's facts off a chat's state (`ChatSurface.tsx:2288-2294`,
/// `:3027-3035`): usage, model, planUsage, account (falling back to the
/// persisted pin in `session.sessions`), accountsConfigured, sessionId.
pub fn cost_facts_of(s: &ChatState) -> CostFacts {
    let usage = SessionUsage::from_json(&s.usage);
    let model = s
        .model
        .as_str()
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    let plan_usage = PlanRateLimits::from_json(&s.plan_usage);
    let account = cost_account_of(s);
    let accounts_configured = if s.accounts_configured.is_finite() && s.accounts_configured > 0.0 {
        s.accounts_configured as usize
    } else {
        0
    };
    CostFacts {
        usage,
        model,
        plan_usage,
        account,
        accounts_configured,
        session_id: s.session_id.clone(),
    }
}

fn cost_account_of(s: &ChatState) -> Option<CostAccount> {
    if let Some(obj) = s.account.as_ref().and_then(serde_json::Value::as_object) {
        let id = obj
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let label = obj
            .get("label")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if !label.is_empty() || !id.is_empty() {
            let drift_from_active = obj
                .get("driftFromActive")
                .and_then(serde_json::Value::as_object)
                .map(|d| AccountRef {
                    id: d
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    label: d
                        .get("label")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
            return Some(CostAccount {
                id,
                label,
                drift_from_active,
            });
        }
    }
    let sid = s.session_id.as_deref()?;
    let row = s
        .sessions
        .iter()
        .find(|r| r.get("id").and_then(serde_json::Value::as_str) == Some(sid))?;
    let id = row
        .get("accountId")
        .and_then(serde_json::Value::as_str)
        .filter(|v| !v.is_empty())?;
    let label = row
        .get("accountLabel")
        .and_then(serde_json::Value::as_str)
        .filter(|v| !v.is_empty())?;
    Some(CostAccount {
        id: id.to_owned(),
        label: label.to_owned(),
        drift_from_active: None,
    })
}

/// Extracts searchable entries from a mounted `TranscriptView` (U10b2).
/// Builds the inline [`FindHighlight`] state for [`TranscriptView`] from the
/// active [`TranscriptSearchModel`] (U21p9).
fn find_highlight_from_model(m: &TranscriptSearchModel) -> Option<FindHighlight> {
    if m.query().is_empty() || m.regex_error().is_some() {
        return None;
    }
    let (current_uuid, current_occurrence) = match (m.current_index(), m.current_match()) {
        (Some(idx), Some(cur)) => {
            let occ = m.matches()[..idx]
                .iter()
                .filter(|prev| prev.entry_index == cur.entry_index)
                .count();
            (Some(cur.message_uuid.clone()), occ)
        }
        _ => (None, 0),
    };
    Some(FindHighlight {
        query: m.query().to_owned(),
        match_case: m.match_case(),
        use_regex: m.use_regex(),
        current_uuid,
        current_occurrence,
    })
}

pub fn extract_search_entries(view: &TranscriptView, cx: &App) -> Vec<SearchEntry> {
    view.searchable_rows(cx)
        .into_iter()
        .filter_map(|row| {
            let text = row.segments.join("\n");
            (!text.is_empty()).then(|| SearchEntry::new(row.uuid, row.role, text))
        })
        .collect()
}

/// Each tool call's input by its id, as `TranscriptViewer` prints it
/// (`coerceToolInput(input)`), without the tags of pasted content: the
/// chat's own rows keep only what their cards show (GF1120).
fn tool_inputs(s: &ChatState) -> HashMap<String, serde_json::Value> {
    s.messages
        .iter()
        .flat_map(|m| &m.blocks)
        .filter_map(|b| match b {
            DisplayBlock::ToolUse { id, input, .. } => {
                let mut input = claudius_client::shared::coerce_tool_input(Some(input));
                strip_pasted_tags(&mut input);
                Some((id.clone(), input))
            }
            _ => None,
        })
        .collect()
}

fn strip_pasted_tags(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::String(s) => {
            *s = claudius_core::user_prompt::strip_pasted_content_tags(s);
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(strip_pasted_tags),
        serde_json::Value::Object(o) => o.values_mut().for_each(strip_pasted_tags),
        _ => {}
    }
}

/// Extracts [`TranscriptRow`]s and a JSONL summary from a mounted
/// `TranscriptView` for [`TranscriptViewerOverlayView`] (U10b2), with the
/// tool calls' inputs by id.
fn extract_viewer_rows(
    view: &TranscriptView,
    inputs: &HashMap<String, serde_json::Value>,
) -> (Vec<TranscriptRow>, String) {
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
                                input: inputs
                                    .get(&tool.id)
                                    .and_then(|v| serde_json::to_string_pretty(v).ok())
                                    .unwrap_or_default(),
                            });
                        }
                    }
                }
                raw_lines.push(
                    serde_json::json!({
                        "type": "assistant",
                        "uuid": a.uuid,
                        "message": { "content": assistant_row_text(a, inputs) }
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

fn assistant_row_text(
    a: &claudius_chat::rows::AssistantRow,
    inputs: &HashMap<String, serde_json::Value>,
) -> String {
    a.blocks
        .iter()
        .filter_map(|b| match b {
            AssistantBlock::Text { text, .. } => Some(text.to_string()),
            AssistantBlock::Thinking { body, .. } => match body {
                ThinkingBody::Text(t) => Some(t.to_string()),
                ThinkingBody::Note(_) => None,
            },
            AssistantBlock::Tool(t) => Some(match inputs.get(&t.id) {
                Some(input) => format!("{} {input}", t.name),
                None => t.name.clone(),
            }),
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
        | Pill::Refusal { label, detail, .. } => match detail {
            Some(d) => format!("{label} \u{2014} {d}"),
            None => label.clone(),
        },
        Pill::RateLimit { headline, .. } => headline.clone(),
        Pill::Reminder { title, body, .. } => format!("{title}\n{body}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// GF354: the excerpt's cut leaves half an emoji.
    #[test]
    fn the_oldest_hit_is_found_past_half_an_emoji() {
        let hit = |status: u16, body: &str| {
            parse_oldest_hit_uuid(&FetchOutcome::Response {
                status,
                body: body.to_owned(),
            })
        };
        let body = r#"{"hits":[{"messageUuid":"u-1","excerpt":"\ude80 launch \ud83d"}]}"#;
        assert_eq!(hit(200, body).as_deref(), Some("u-1"));
        assert_eq!(hit(500, body), None);
        assert_eq!(hit(200, "{"), None);
        assert_eq!(hit(200, r#"{"hits":[]}"#), None);
    }
    /// GF1120: a tool call's input, without the tags of pasted content.
    #[test]
    fn tool_inputs_read_as_objects_without_pasted_content_tags() {
        let mut s = ChatState::new("tab");
        let env = &mut claudius_client::FixedEnv::new(0.);
        let tool = |id: &str, input: serde_json::Value| json!({"type": "tool_use", "id": id, "name": "Write", "input": input});
        let pasted = "<pasted_content id=\"1a2b\">\nthe paste\n</pasted_content id=\"1a2b\">";
        let ev = json!({"type": "sdk", "at": 1, "message": {
            "type": "assistant", "uuid": "a1", "message": {"id": "m1", "role": "assistant", "content": [
                tool("t1", json!({"file": "a", "parts": [pasted]})), tool("t2", json!("plain")),
            ]},
        }});
        let _ = s.on_message(&ev.to_string(), env);
        let inputs = tool_inputs(&s);
        let part = inputs["t1"]["parts"][0].as_str().unwrap();
        assert_eq!(part.trim(), "the paste");
        assert_eq!(inputs["t2"], json!({"input": "plain"}));
    }
}
