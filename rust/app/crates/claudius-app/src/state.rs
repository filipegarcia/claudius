//! The shell's state without GPUI: the workspaces, the route and its
//! history, each workspace's tab strip and live sessions, focus mode. Every
//! user action is a method; what it needs from the data source comes back
//! as [`Effect`]s, which [`crate::shell::Shell`] runs against
//! [`crate::data::ShellData`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::data::{ActiveSessionState, OpenTabs, SessionSummary, Workspace, WorkspaceList};
use crate::nav::{self, FocusLevel, NavItem};
use crate::route::{self, Route, WorkspacePage};
use crate::tabs::{TabStrip, TabView};

thread_local! {
    static TAB_VIEW_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often this thread built a view of each tab (GF659's test).
#[doc(hidden)]
pub fn tab_view_builds() -> u64 {
    TAB_VIEW_BUILDS.with(std::cell::Cell::get)
}

/// Work for the data source.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// `POST /api/workspaces/<id>/select`.
    SelectWorkspace(String),
    /// Read a workspace's strip and live sessions, then
    /// [`ShellState::workspace_loaded`].
    LoadWorkspace(String),
    /// Re-read a workspace's live sessions ([`ShellState::sessions_loaded`]).
    LoadSessions(String),
    /// Re-read the workspace list, whose first read failed
    /// ([`ShellState::workspaces_loaded`] or
    /// [`ShellState::workspaces_load_failed`]).
    ReloadWorkspaces,
    /// Re-read a workspace's strip, whose read failed
    /// ([`ShellState::tabs_reread`]).
    RereadTabs(String),
    /// `PUT /api/sessions/open-tabs` for a workspace.
    PersistTabs(String, crate::data::OpenTabsPut),
    /// `POST /api/sessions` in a workspace, then
    /// [`ShellState::session_created`].
    CreateSession(String),
    /// Ask before closing the unpinned tabs (`confirm()`), then
    /// [`ShellState::close_all_confirmed`].
    ConfirmCloseAll { workspace: String, message: String },
    /// `GET /api/workspaces/<id>` for the route's workspace, which the list
    /// doesn't hold (`WorkspaceIdGuard`), then
    /// [`ShellState::workspace_checked`] with `ask`.
    CheckWorkspace { id: String, ask: u64 },
    /// A history traversal crossed documents (U21p6i7: Back/Forward onto an
    /// entry recorded before a document load or workspace switch).
    DocumentLoad,
    /// Back or Forward landed on another conversation of the chat on screen:
    /// it goes there (GF327).
    ShowSession(String),
}

/// The `[workspaceId]` layout's `WorkspaceIdGuard`
/// (components/nav/WorkspaceRedirects.tsx:154-184), mounted while the route
/// stays under `[workspaceId]` (Next 16.4.6 keys the segment `workspaceId|d`,
/// so client-side moves between workspace ids keep the layout mounted with
/// one `seenId` and one `checkedId`, U21p6i9). Leaving workspace routes or
/// loading a new document unmounts it.
#[derive(Debug, Default)]
struct Guard {
    /// The route's workspace (`pathSegment(pathname, 0)`).
    id: String,
    /// `seenId` (:162-163): the last workspace id the list held while the
    /// guard stayed mounted, so its pages stay mounted whatever the list
    /// does later (U21p6i6, U21p6i9(b)).
    seen_id: Option<String>,
    /// `checkedId` (:166): the last workspace id whose ask was answered with
    /// anything but a 404, or not at all (the `catch`), so its pages render
    /// even after visiting a listed workspace and going Back (U21p6i9(a)).
    checked_id: Option<String>,
    /// The id's last list entry (U21p6i8), which the chat route reads once
    /// the list drops the id ([`ShellState::chat_workspace`]): the latest
    /// list that held it, or a bare entry (the id alone) for an id its ask
    /// let through that no list held. `None` until either.
    entry: Option<Workspace>,
    /// The ask out (`waiting`), by number: its pages render nothing until
    /// the answer. `None`: none out.
    asking: Option<u64>,
    /// Whether arrival came from a forward navigation (bumps the entry's
    /// document number on a workspace switch) rather than Back/Forward.
    bump_on_switch: bool,
}

impl Guard {
    /// Whether it renders its pages without the list holding the id
    /// (:183's `seenId === id || checkedId === id`).
    fn keeps(&self) -> bool {
        self.seen_id.as_deref() == Some(self.id.as_str())
            || self.checked_id.as_deref() == Some(self.id.as_str())
    }

    /// The entry it keeps for its id: [`Self::entry`] while it renders its
    /// pages without the list.
    fn kept(&self, id: &str) -> Option<&Workspace> {
        self.entry
            .as_ref()
            .filter(|_| self.id == id && self.keeps())
    }
}

/// A page of the route's workspace and the workspace it reads
/// ([`ShellState::page_workspace`], U21p6b7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageWorkspace<'a> {
    /// The route's workspace id (`pathSegment(pathname, 0)`): the
    /// `[workspaceId]` segment, which keys the page (another id is another
    /// page) and is its URL's.
    pub route: &'a str,
    /// What the page reads as `activeId`: the route's list entry while the
    /// list holds it, else the active workspace; `None` when the list
    /// holds none.
    pub active: Option<&'a Workspace>,
}

impl<'a> PageWorkspace<'a> {
    /// `useActiveCwd()` (lib/client/useActiveCwd.ts:30-35): the active
    /// workspace's `rootPath`, `""` without one (the server then reads its
    /// own `process.cwd()`).
    pub fn cwd(&self) -> String {
        self.active.map(|w| w.root_path.clone()).unwrap_or_default()
    }

    /// The route's own list entry (`routeWorkspace`,
    /// lib/shared/route-params.ts), `None` once the list drops it: what the
    /// pages that act on the route's workspace, never `activeId`, read
    /// (U21p6b11: Files and Git; the Workspace page reads the list
    /// itself). On a kept workspace another client deleted they show "No
    /// active workspace." and write nothing, where [`Self::active`] is
    /// the store's other workspace.
    pub fn listed(&self) -> Option<&'a Workspace> {
        self.active.filter(|w| w.id == self.route)
    }
}

/// A workspace the guard let through that no list held (U21p6i3's 200):
/// its id, no name and no root. The TS's `ChatSurface` has no entry for it
/// either (`activeWorkspace` is `null`, ChatSurface.tsx:391-392).
fn bare_entry(id: &str) -> Workspace {
    Workspace {
        id: id.to_owned(),
        name: String::new(),
        root_path: String::new(),
        icon: serde_json::Value::Null,
        created_at: 0.,
        updated_at: 0.,
        last_opened_at: None,
        kind: None,
        nav_order: None,
        extra: serde_json::Map::new(),
    }
}

#[derive(Debug, Default)]
struct WorkspaceData {
    strip: TabStrip,
    sessions: Vec<SessionSummary>,
    loaded: bool,
    loading: bool,
    /// The strip's read failed: what the strip shows isn't the saved one,
    /// so nothing of it is saved until a read lands (GF355).
    unread: bool,
    /// A re-read of it is out.
    rereading: bool,
    /// The strip as it was when it was last the saved one: what a re-read
    /// tells the tabs added since by (GF145).
    known: TabStrip,
    /// The strip as last read or saved, and as last sent to be saved.
    saved: TabStrip,
    sent: TabStrip,
    /// Its last save failed: the server doesn't have the strip (GF976).
    unsaved: bool,
    /// The same for the labels' width, which is saved alone.
    unsaved_width: bool,
    /// The strip's active tab as first read, until the chat first boots.
    saved_active: Option<String>,
}

/// A history entry: the page, its URL's `#fragment` (`location.hash`
/// without the `#`; [`route::fragment`]), and the document number it was
/// recorded under (U21p6i7).
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    route: Route,
    hash: Option<String>,
    document: u64,
    /// The tab the chat was on when this entry was left, for a URL that
    /// names none (a restored tab's).
    left_on: Option<String>,
}

#[derive(Debug)]
pub struct ShellState {
    workspaces: Vec<Workspace>,
    /// The store's answer (`resolveActiveWorkspace`).
    store_active: Option<String>,
    /// The workspace the user is in (the `claudius.workspace` cookie).
    selected: Option<String>,
    history: Vec<Entry>,
    index: usize,
    /// Next monotonic document number to assign on a hard document load or
    /// workspace switch (U21p6i7).
    next_document: u64,
    /// When `Some(doc)`, the next pushed or replaced entry carries `doc`
    /// (or the current entry takes it if the load reloads the same URL).
    pending_document: Option<u64>,
    data: HashMap<String, WorkspaceData>,
    /// Per-workspace route memory (`workspace-route-memory.ts`).
    last_page: HashMap<String, WorkspacePage>,
    focus: FocusLevel,
    listed: bool,
    /// `useWorkspaces`'s `loading` flag during an explicit `refresh()`
    /// (U21p6i9(c)): while true, the guard aborts any in-flight ask and
    /// withholds an unlisted route until the refreshed list arrives.
    workspaces_loading: bool,
    /// `useWorkspaces`'s `error` flag after a failed `GET /api/workspaces`
    /// (U21p6i9(d)): keeps `workspaces` intact and lets the guard render
    /// the page (`WorkspaceRedirects.tsx:167, :183`) until a read succeeds.
    /// Holds the message.
    workspaces_error: Option<String>,
    /// The last list read sent, and the latest-sent one applied (GF195).
    reads_sent: u64,
    read_applied: u64,
    /// The workspace whose chat is on screen, which has read its saved
    /// strip (or is reading it) since it came there.
    chat_mounted: Option<String>,
    /// The published customizations' names (`None`: not known yet).
    enabled_customizations: Option<Vec<String>>,
    /// A live chat boots each workspace's strip (U04b): the shell's own
    /// boot stands aside, and [`ShellState::chat_bound`] follows the chat.
    live_chat: bool,
    /// The route's `WorkspaceIdGuard`, on a workspace route.
    guard: Option<Guard>,
    /// The last guard ask's number: a late answer to an earlier one (its
    /// `AbortController` aborted) matches no ask out.
    asks: u64,
    /// The list's entries, by identity (U21p6b12): bumped each time a read
    /// brings a list that isn't the one held, as `useWorkspaces` swaps its
    /// `items` for the answer's freshly parsed entries unless the answer is
    /// byte-identical (useWorkspaces.ts:104-109). An optimistic edit keeps
    /// them ([`Self::workspaces_edited`]).
    workspaces_stamp: u64,
    /// [`Self::status_entries`], of the list held now.
    status_entries: std::cell::OnceCell<Arc<Vec<claudius_status::seams::WorkspaceEntry>>>,
}

impl Default for ShellState {
    fn default() -> Self {
        ShellState {
            workspaces: Vec::new(),
            store_active: None,
            selected: None,
            history: vec![Entry {
                route: Route::Welcome,
                hash: None,
                document: 0,
                left_on: None,
            }],
            index: 0,
            next_document: 1,
            pending_document: None,
            data: HashMap::new(),
            last_page: HashMap::new(),
            focus: FocusLevel::Off,
            listed: false,
            workspaces_loading: false,
            workspaces_error: None,
            reads_sent: 0,
            read_applied: 0,
            chat_mounted: None,
            enabled_customizations: None,
            live_chat: false,
            guard: None,
            asks: 0,
            workspaces_stamp: 0,
            status_entries: Default::default(),
        }
    }
}

impl route::Workspaces for ShellState {
    fn exists(&self, id: &str) -> bool {
        self.workspaces.iter().any(|w| w.id == id)
    }
    fn active(&self) -> Option<String> {
        self.selected
            .clone()
            .filter(|s| self.exists(s))
            .or_else(|| self.store_active.clone().filter(|s| self.exists(s)))
            .or_else(|| self.first())
    }
    fn first(&self) -> Option<String> {
        self.workspaces.first().map(|w| w.id.clone())
    }
}

impl ShellState {
    pub fn new() -> Self {
        Self::default()
    }

    // ---- reads ------------------------------------------------------------

    pub fn route(&self) -> &Route {
        &self.history[self.index].route
    }

    /// The current entry's `#fragment` (`/usage#accounts`: `accounts`),
    /// which the page it shows scrolls to.
    pub fn hash(&self) -> Option<&str> {
        self.history[self.index].hash.as_deref()
    }

    /// The current history entry's document number (U21p6i7).
    pub fn document(&self) -> u64 {
        self.history[self.index].document
    }

    /// Whether the workspace list has arrived.
    pub fn is_listed(&self) -> bool {
        self.listed
    }

    /// Whether the last `GET /api/workspaces` read failed (U21p6i9(d)).
    pub fn has_workspaces_error(&self) -> bool {
        self.workspaces_error.is_some()
    }

    /// Why the list was never read (`RedirectError`,
    /// WorkspaceRedirects.tsx:91-100): the last read's message, while no
    /// read has answered. After a good one, a failure keeps the list.
    pub fn workspaces_never_read(&self) -> Option<&str> {
        self.workspaces_error.as_deref().filter(|_| !self.listed)
    }

    /// Whether the route's workspace is being asked about (U21p6i3) or
    /// waiting on a workspace list refresh (U21p6i9(c)): the list doesn't
    /// hold its id, and `WorkspaceIdGuard` renders nothing until
    /// `GET /api/workspaces/<id>` answers (WorkspaceRedirects.tsx:167,
    /// :183). No page of it is drawn or mounted meanwhile, and arriving there
    /// waits ([`Self::workspace_checked`]).
    pub fn is_checking_workspace(&self) -> bool {
        self.guard.as_ref().is_some_and(|g| {
            g.asking.is_some()
                || (self.listed
                    && self.workspaces_loading
                    && self.workspaces_error.is_none()
                    && !route::Workspaces::exists(self, &g.id)
                    && !g.keeps())
        })
    }

    pub fn workspaces(&self) -> &[Workspace] {
        &self.workspaces
    }

    /// The list's entries' identity (U21p6b12): a new stamp is a new
    /// object for every entry, `activeId`'s included, so code keyed on the
    /// active workspace's object runs again, the Files page's roots read
    /// (files/page.tsx:110-131) among it, even when its id and root stay.
    /// It moves when a read brings any change to any entry, another
    /// workspace's or the order included; a byte-identical answer (a
    /// refetch on focus, another window's select), a failed read and an
    /// optimistic edit ([`Self::workspaces_edited`]) keep it.
    pub fn workspaces_stamp(&self) -> u64 {
        self.workspaces_stamp
    }

    /// The workspaces as the status line lists them, made once per list: it
    /// asks at every draw (GP05).
    pub fn status_entries(&self) -> Arc<Vec<claudius_status::seams::WorkspaceEntry>> {
        let make = || self.workspaces.iter().map(crate::status::workspace_entry);
        self.status_entries
            .get_or_init(|| Arc::new(make().collect()))
            .clone()
    }

    /// The workspace the rails and shortcuts act on.
    pub fn active_workspace(&self) -> Option<&Workspace> {
        let id = route::Workspaces::active(self)?;
        self.workspaces.iter().find(|w| w.id == id)
    }

    /// The workspace the chat route reads (U21p6i8): the route's, as
    /// `ChatSurface` takes its id from the route (app/[workspaceId]/page.tsx,
    /// ChatSurface.tsx:390), never the store's choice. Its list entry; once
    /// the list drops an id the guard keeps (another client's delete), or
    /// never held one its ask let through, the entry the guard keeps
    /// ([`Guard::entry`]). So the chat's screen, its strip, the status line
    /// and the composer stay on the workspace whose chat is mounted, where
    /// [`Self::active_workspace`] moves to the store's (the rails, as the
    /// TS's `activeId`). `None` while the guard asks. On a page outside any
    /// workspace, where no route names one: the active workspace.
    ///
    /// On a listed workspace's page it is that workspace's entry, the
    /// active one unless the selection moved under the page (once
    /// `selected` follows the store's hint, U21p6i10, another window's
    /// select moves it): the chat stays on the route's, as the TS's does.
    pub fn chat_workspace(&self) -> Option<&Workspace> {
        let Some(id) = self.route().workspace() else {
            return self.active_workspace();
        };
        self.workspaces
            .iter()
            .find(|w| w.id == id)
            .or_else(|| self.guard.as_ref()?.kept(id))
    }

    /// A page of the route's workspace, as the TS's pages read it
    /// (U21p6b7): `None` while no page of it renders, that is off workspace
    /// routes and for an id the list doesn't hold that the guard hasn't let
    /// through, the one it asks about included (`WorkspaceIdGuard` renders
    /// `null` unless `known || seenId === id || checkedId === id || error`,
    /// WorkspaceRedirects.tsx:183; it only asks while none holds).
    ///
    /// The pages read `activeId` (`useActiveCwd`, `useWorkspaces`), not the
    /// route: the route's workspace while the list holds it (`urlMatch`,
    /// useWorkspaces.ts:72-75), else the active one, the cookie's, the
    /// server's hint or the first ([`Self::active_workspace`]). So on a
    /// kept workspace another client deleted, or an unlisted one the
    /// guard's ask let through, the page reads and writes the store's
    /// other workspace while the URL still names the route's.
    pub fn page_workspace(&self) -> Option<PageWorkspace<'_>> {
        let id = self.route().workspace()?;
        if let Some(w) = self.workspaces.iter().find(|w| w.id == id) {
            return Some(PageWorkspace {
                route: id,
                active: Some(w),
            });
        }
        let let_through = self.workspaces_error.is_some()
            || self.guard.as_ref().is_some_and(|g| g.id == id && g.keeps());
        let_through.then(|| PageWorkspace {
            route: id,
            active: self.active_workspace(),
        })
    }

    /// The guard's entry (U21p6i8) follows the list while the list holds
    /// the guard's id, and stays as it last was once the list drops it. An
    /// id its ask let through that no list held gets a bare one.
    fn keep_entry(&mut self) {
        let Some(g) = self.guard.as_mut() else {
            return;
        };
        // The guard outlives a move to another id (U21p6i9): an entry is
        // its own id's only.
        if g.entry.as_ref().is_some_and(|w| w.id != g.id) {
            g.entry = None;
        }
        if let Some(w) = self.workspaces.iter().find(|w| w.id == g.id) {
            g.entry = Some(w.clone());
        } else if g.checked_id.as_deref() == Some(g.id.as_str()) && g.entry.is_none() {
            g.entry = Some(bare_entry(&g.id));
        }
    }

    pub fn focus(&self) -> FocusLevel {
        self.focus
    }

    /// The rails' focus level on this route: only the chat applies it.
    pub fn effective_focus(&self) -> FocusLevel {
        if self.on_chat() {
            self.focus
        } else {
            FocusLevel::Off
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.history.len()
    }

    /// The chat of a workspace is on screen (where the strip, its shortcuts
    /// and focus mode live).
    pub fn on_chat(&self) -> bool {
        matches!(
            self.route(),
            Route::Workspace {
                page: WorkspacePage::Chat { .. },
                ..
            }
        )
    }

    /// Whether any workspace's strip has the tab.
    pub(crate) fn is_open_tab(&self, id: &str) -> bool {
        self.data
            .values()
            .any(|d| d.strip.tabs().iter().any(|t| t == id))
    }

    pub fn strip(&self, workspace: &str) -> Option<&TabStrip> {
        self.data.get(workspace).map(|d| &d.strip)
    }

    pub fn sessions(&self, workspace: &str) -> &[SessionSummary] {
        self.data
            .get(workspace)
            .map(|d| d.sessions.as_slice())
            .unwrap_or_default()
    }

    pub fn is_loaded(&self, workspace: &str) -> bool {
        self.data.get(workspace).is_some_and(|d| d.loaded)
    }

    /// Whether the server currently holds `id` live in `workspace` (a row
    /// with a live `status`; a disk-only row has `status: None`).
    pub fn is_session_held(&self, workspace: &str, id: &str) -> bool {
        self.data
            .get(workspace)
            .is_some_and(|d| d.sessions.iter().any(|s| s.id == id && s.status.is_some()))
    }

    /// The restored tab a live chat mounting on `workspace` should rest on
    /// rather than resume (U23): the session its boot would resume from the
    /// strip (its bound tab, else the saved `activeId`: the boot's
    /// `/api/sessions/open-tabs` fallback), when the server doesn't hold it
    /// (no live row). `None` for an explicit `?session=` (the user asked
    /// for it), a strip with nothing to resume (the boot makes a new
    /// session) and a session already live here (resuming it starts no
    /// CLI).
    pub fn restored_tab(&self, workspace: &str) -> Option<String> {
        let explicit = match self.route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { session },
            } if id == workspace => session.is_some(),
            _ => return None,
        };
        let d = self.data.get(workspace).filter(|d| d.loaded && !explicit)?;
        // Neither is ever empty: `workspace_loaded` drops an empty saved id,
        // and the chat never binds one.
        let id = match d.strip.bound() {
            // The last tab stays bound when it's closed (GF307).
            Some(_) => d.strip.active(),
            None => d.saved_active.as_deref(),
        }?;
        (!self.is_session_held(workspace, id)).then(|| id.to_owned())
    }

    /// The chat's workspace's tabs, in strip order, labelled from the
    /// session list alone ([`Self::tab_views_titled`] without a live title).
    pub fn tab_views(
        &self,
        bound_state: Option<ActiveSessionState>,
        now_year: i32,
    ) -> Vec<TabView> {
        self.tab_views_titled(bound_state, None, now_year)
    }

    /// The chat's workspace's active tab ([`Self::chat_workspace`]), without
    /// building a view of each tab (GF659).
    pub fn active_tab_id(&self) -> Option<&str> {
        let ws = self.chat_workspace()?;
        self.data.get(&ws.id)?.strip.shown()
    }

    /// The same tab as drawn, by the session list alone.
    pub fn active_tab_view(
        &self,
        bound_state: Option<ActiveSessionState>,
        now_year: i32,
    ) -> Option<TabView> {
        let d = self.data.get(&self.chat_workspace()?.id)?;
        let id = d.strip.shown()?;
        Some(
            d.strip
                .view_titled(id, &d.sessions, bound_state, None, now_year),
        )
    }

    /// The chat's workspace's tabs as drawn ([`Self::chat_workspace`]: on
    /// a kept, deleted workspace its own strip, as `ChatSurface` keeps its
    /// `openTabs`), in strip order: the chat's session's tab is labelled by
    /// its live title ([`TabStrip::view_titled`]).
    pub fn tab_views_titled(
        &self,
        bound_state: Option<ActiveSessionState>,
        live_title: Option<(&str, &str)>,
        now_year: i32,
    ) -> Vec<TabView> {
        let Some(ws) = self.chat_workspace() else {
            return Vec::new();
        };
        let Some(d) = self.data.get(&ws.id) else {
            return Vec::new();
        };
        TAB_VIEW_BUILDS.with(|n| n.set(n.get() + 1));
        d.strip
            .views_titled(&d.sessions, bound_state, live_title, now_year)
    }

    /// The nav-icon rail's tiles for the active workspace.
    pub fn nav_items(&self) -> Vec<NavItem> {
        let order = self.active_workspace().and_then(|w| w.nav_order.as_deref());
        nav::visible_items(self.enabled_customizations.as_deref(), order)
    }

    /// Sets the published customizations (`/api/customizations`).
    pub fn set_enabled_customizations(&mut self, names: Vec<String>) {
        self.enabled_customizations = Some(names);
    }

    /// The published customizations' names, once known.
    pub fn enabled_customizations(&self) -> Option<&[String]> {
        self.enabled_customizations.as_deref()
    }

    /// A live chat (`useSession`) picks each workspace's session at boot
    /// and on "+": the shell no longer boots the strip itself, and binds
    /// what the chat binds ([`Self::chat_bound`]).
    pub fn set_live_chat(&mut self, on: bool) {
        self.live_chat = on;
    }

    pub fn is_live_chat(&self) -> bool {
        self.live_chat
    }

    /// A remembered page for a workspace (the stored route memory).
    pub fn remember_page(&mut self, workspace: &str, page: WorkspacePage) {
        self.last_page
            .insert(workspace.to_owned(), page.without_query());
    }

    // ---- data -------------------------------------------------------------

    /// `GET /api/workspaces` answered. The first answer opens `/`. A later
    /// one never moves the route itself (U21p6i6): the guard keeps an id
    /// it has seen in the list, or let through, mounted whatever the list
    /// does later (`seenId`, WorkspaceRedirects.tsx:150-152, :162-163,
    /// :183). Another client's delete leaves the route on the page until
    /// the user moves; this window's own deletes navigate (the tile menu's
    /// `/`, the Workspace page's `router.push("/")`).
    ///
    /// When the server's `activeId` hint changes to another known workspace
    /// (e.g. another tab or window selected it; U21p6i10), `selected` follows
    /// it so global pages like `/plugins` see the new workspace's root on
    /// their next sync, matching `useWorkspaces.ts`'s `resolveActiveId`; a
    /// re-read with the same hint, `None`, or an unknown id keeps this
    /// window's local selection, and so does any hint while a listed
    /// workspace's page is on screen (GF195).
    ///
    /// A route whose workspace the guard is asking about, and which the
    /// list now holds, arrives at once: the guard renders a `known` id
    /// without waiting for its ask (:159, :183). One the list still lacks
    /// waits for the ask, whose 404 sends it to `/` (:167-181).
    /// `useWorkspaces`'s `refresh()` started (`loading: true`, U21p6i9(c)):
    /// aborts any in-flight `CheckWorkspace` ask so a late answer is ignored
    /// and re-evaluates once [`Self::workspaces_loaded`] or
    /// [`Self::workspaces_load_failed`] settles.
    pub fn begin_workspaces_refresh(&mut self) {
        self.workspaces_loading = true;
        if let Some(g) = self.guard.as_mut() {
            g.asking = None;
        }
    }

    /// A read of the workspace list goes out: its number, for
    /// [`Self::workspaces_read_lands`].
    pub fn workspaces_read_sent(&mut self) -> u64 {
        self.reads_sent += 1;
        self.reads_sent
    }

    /// The workspace the guard is asking about.
    fn guard_id(&self) -> Option<String> {
        self.guard.as_ref().map(|g| g.id.clone())
    }

    /// Whether read `n`'s answer (`ok`: a list) still counts: not once a
    /// list sent after it was applied, which is newer (GF195).
    pub fn workspaces_read_lands(&mut self, n: u64, ok: bool) -> bool {
        if n < self.read_applied {
            return false;
        }
        if ok {
            self.read_applied = n;
        }
        true
    }

    /// `GET /api/workspaces` failed (U21p6i9(d)): keeps the existing
    /// workspace list (`useWorkspaces.ts:104`) and records the error so the
    /// guard stops withholding the page (`WorkspaceRedirects.tsx:167, :183`).
    pub fn workspaces_load_failed(&mut self, error: impl Into<String>) -> Vec<Effect> {
        let was_withheld = self.is_checking_workspace();
        self.workspaces_loading = false;
        self.workspaces_error = Some(error.into());
        if let Some(g) = self.guard.as_mut() {
            g.asking = None;
            if was_withheld {
                let bump = g.bump_on_switch;
                return self.arrive(bump);
            }
        }
        Vec::new()
    }

    /// `GET /api/workspaces` answered: the list, the store's hint, and the
    /// guard's next step. A list that isn't the one held moves
    /// [`Self::workspaces_stamp`] (useWorkspaces.ts:104-109).
    pub fn workspaces_loaded(&mut self, list: WorkspaceList) -> Vec<Effect> {
        if list.workspaces != self.workspaces {
            self.workspaces_stamp += 1;
        }
        let was_withheld = self.is_checking_workspace();
        let prev_active = self.store_active.clone();
        self.workspaces = list.workspaces;
        self.status_entries.take();
        self.store_active = list.active_id;
        self.workspaces_loading = false;
        let failed_before = self.workspaces_error.take().is_some();
        self.keep_entry();
        let first = !self.listed;
        self.listed = true;
        // After a failed first read the user may have gone on to a page
        // that needs no workspace: they stay there.
        if first && (!failed_before || matches!(self.route(), Route::Welcome)) {
            return self.replace_url("/");
        }
        // On a listed workspace's page the URL wins (`urlMatch`,
        // useWorkspaces.ts), and its visit is what the cookie says after it:
        // a late answer to an earlier select moves nothing (GF195).
        let on_listed = self
            .route()
            .workspace()
            .is_some_and(|id| route::Workspaces::exists(self, id));
        if !on_listed
            && self.store_active != prev_active
            && let Some(id) = self.store_active.as_deref()
            && route::Workspaces::exists(self, id)
        {
            self.selected = Some(id.to_owned());
        }
        let Some(guard_id) = self.guard.as_ref().map(|g| g.id.clone()) else {
            return Vec::new();
        };
        let known = route::Workspaces::exists(self, &guard_id);
        let g = self.guard.as_mut().expect("checked above");
        if known {
            g.seen_id = Some(guard_id);
            if g.asking.take().is_some() || was_withheld {
                let bump = g.bump_on_switch;
                return self.arrive(bump);
            }
            return Vec::new();
        }
        if !g.keeps() && g.asking.is_none() {
            self.asks += 1;
            g.asking = Some(self.asks);
            return vec![Effect::CheckWorkspace {
                id: guard_id,
                ask: self.asks,
            }];
        }
        Vec::new()
    }

    /// An optimistic edit of the list, ahead of the write and the re-read
    /// that follow it: [`Self::workspaces_loaded`] keeping
    /// [`Self::workspaces_stamp`]. A rail reorder is
    /// `useWorkspaces.reorder`'s, which lists the same entry objects in the
    /// new order (useWorkspaces.ts:244-247), and a rail's new tile order is
    /// `SideNav`'s own state until `update`'s re-read brings the entry back
    /// with a new `updatedAt` (SideNav.tsx:398-399, workspaces-store.ts
    /// `updateWorkspace`): neither makes a new `active`.
    pub fn workspaces_edited(&mut self, list: WorkspaceList) -> Vec<Effect> {
        let stamp = self.workspaces_stamp;
        // A read already out would bring the old list back.
        self.read_applied = self.workspaces_read_sent();
        let effects = self.workspaces_loaded(list);
        self.workspaces_stamp = stamp;
        effects
    }

    /// `GET /api/workspaces/<id>` answered the guard's ask `ask` with
    /// `status` (`None`: no answer, the `catch`;
    /// WorkspaceRedirects.tsx:168-181). A 404 replaces the route with `/`
    /// (`router.replace("/")`), which resolves to the active workspace's
    /// chat (R1): Back doesn't return to the missing workspace's page. Any
    /// other status, or none, lets its pages render (`setCheckedId`): the
    /// route arrives. An answer to an ask the route has since left (the
    /// effect's `AbortController`) does nothing.
    pub fn workspace_checked(&mut self, ask: u64, status: Option<u16>) -> Vec<Effect> {
        let Some(g) = self.guard.as_mut().filter(|g| g.asking == Some(ask)) else {
            return Vec::new();
        };
        g.asking = None;
        if status == Some(404) {
            return self.replace_url("/");
        }
        g.checked_id = Some(g.id.clone());
        let bump = g.bump_on_switch;
        self.arrive(bump)
    }

    /// A workspace's strip and sessions arrived: hydrate, then boot its chat
    /// if it's on screen.
    pub fn workspace_loaded(
        &mut self,
        workspace: &str,
        tabs: OpenTabs,
        sessions: Vec<SessionSummary>,
    ) -> Vec<Effect> {
        let d = self.data.entry(workspace.to_owned()).or_default();
        // The chat mounted again: the saved strip replaces the one shown
        // before, which may be older (another client's changes, GF145).
        let again = d.strip.is_hydrated();
        // What a failed save left out counts as added since (GF976).
        let known = if d.unsaved { &d.saved } else { &d.known };
        let unsaved = again && (d.strip.refresh(&tabs, known) || d.unsaved);
        if !again {
            d.strip.hydrate(&tabs);
        }
        d.saved = d.strip.clone();
        d.sessions = sessions;
        d.loaded = true;
        d.loading = false;
        d.unread = false;
        d.saved_active = tabs.active_id.filter(|a| !a.is_empty());
        let mut out = Vec::new();
        if unsaved {
            out = self.persist(workspace);
        }
        out.extend(self.boot(workspace));
        out
    }

    /// [`Self::workspace_loaded`] when the strip's read failed: the chat
    /// boots over an empty strip, as the TS's `catch` leaves it (over the
    /// one it had, when the chat mounted again), but nothing is saved over
    /// the stored one ([`Effect::RereadTabs`]).
    pub fn workspace_loaded_without_tabs(
        &mut self,
        workspace: &str,
        sessions: Vec<SessionSummary>,
    ) -> Vec<Effect> {
        let d = self.data.entry(workspace.to_owned()).or_default();
        if !d.strip.is_hydrated() {
            d.strip.hydrate(&OpenTabs::default());
        }
        d.unread = true;
        d.sessions = sessions;
        d.loaded = true;
        d.loading = false;
        self.boot(workspace)
    }

    /// The strip's re-read answered (`None`: it failed again, and the next
    /// strip change or window focus asks once more): the saved tabs, then
    /// those opened meanwhile, which are now saved with them.
    pub fn tabs_reread(&mut self, workspace: &str, tabs: Option<OpenTabs>) -> Vec<Effect> {
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        d.rereading = false;
        let Some(tabs) = tabs.filter(|_| d.unread) else {
            return Vec::new();
        };
        d.unread = false;
        // The chat is on its tab, saved or not.
        let known = d.known.without_bound(d.strip.bound());
        d.strip.refresh(&tabs, &known);
        self.persist(workspace)
    }

    /// Asks again for every strip whose read failed, and saves those whose
    /// save failed (the window is active again).
    pub fn retry_tabs(&mut self) -> Vec<Effect> {
        let again: Vec<(String, bool)> = self
            .data
            .iter()
            .filter(|(_, d)| (d.unread || d.unsaved || d.unsaved_width) && d.loaded)
            .map(|(id, d)| (id.clone(), d.unread))
            .collect();
        let again = again.into_iter();
        again
            .flat_map(|(id, unread)| match unread {
                true => self.persist(&id),
                false => self.save_tabs_again(&id),
            })
            .collect()
    }

    /// A save of `workspace`'s strip ended (`width`: of its labels' width
    /// alone); `last`: no later one is out. They end in the order they were
    /// sent. Whether something of it isn't saved.
    pub fn tabs_saved(&mut self, workspace: &str, width: bool, landed: bool, last: bool) -> bool {
        let Some(d) = self.data.get_mut(workspace) else {
            return false;
        };
        if width {
            d.unsaved_width = !landed;
        } else {
            d.unsaved = !landed;
            if landed && last {
                d.saved = d.sent.clone();
            }
        }
        d.unsaved || d.unsaved_width
    }

    /// What of the strip couldn't be saved, as it is now, while the
    /// workspace is still there (GF976).
    pub fn save_tabs_again(&mut self, workspace: &str) -> Vec<Effect> {
        let Some(d) = self.data.get(workspace) else {
            return Vec::new();
        };
        let (strip, width) = (d.unsaved, d.unsaved_width);
        let mut out = Vec::new();
        if !self.workspaces.iter().any(|w| w.id == workspace) {
            return out;
        }
        if width {
            let w = d.strip.label_max_width();
            out.push(Effect::PersistTabs(
                workspace.to_owned(),
                crate::data::OpenTabsPut {
                    label_max_width: Some(w),
                    ..Default::default()
                },
            ));
        }
        if strip {
            out.extend(self.persist(workspace));
        }
        out
    }

    /// A workspace's live sessions were re-read.
    pub fn sessions_loaded(&mut self, workspace: &str, sessions: Vec<SessionSummary>) {
        self.data.entry(workspace.to_owned()).or_default().sessions = sessions;
    }

    /// `POST /api/sessions` answered: the chat binds it, and it joins the
    /// strip.
    pub fn session_created(&mut self, workspace: &str, id: &str) -> Vec<Effect> {
        let d = self.data.entry(workspace.to_owned()).or_default();
        d.strip.bind(id);
        let mut out = vec![Effect::LoadSessions(workspace.to_owned())];
        out.extend(self.persist(workspace));
        out
    }

    /// A tab for a session the chat isn't on, at the strip's end.
    pub fn add_tab_in(&mut self, workspace: &str, id: &str) -> Vec<Effect> {
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        d.strip.add_tab(id);
        let mut out = vec![Effect::LoadSessions(workspace.to_owned())];
        out.extend(self.persist(workspace));
        out
    }

    /// A live chat mounts on `workspace`'s strip ([`TabStrip::mounted`]).
    pub fn chat_mounted(&mut self, workspace: &str) {
        if let Some(d) = self.data.get_mut(workspace) {
            d.strip.mounted();
        }
    }

    /// The live chat bound `id` (its boot, a switch, a new session): the
    /// strip follows, as `ChatSurface` adds `session.sessionId` to the
    /// strip and persists it.
    pub fn chat_bound(&mut self, workspace: &str, id: &str) -> Vec<Effect> {
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        if !d.loaded {
            return Vec::new();
        }
        let before = d.strip.clone();
        d.strip.bind(id);
        if d.strip == before {
            return Vec::new();
        }
        self.persist(workspace)
    }

    /// The chat's boot (`useSession`), each time the chat comes on screen:
    /// `?session=` if the URL has one, else the strip's active tab (at the
    /// first boot, the one the route saved), else a new session. A live
    /// chat boots itself.
    fn boot(&mut self, workspace: &str) -> Vec<Effect> {
        if self.live_chat {
            return Vec::new();
        }
        let explicit = match self.route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { session },
            } if id == workspace => session.clone(),
            _ => return Vec::new(),
        };
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        if !d.loaded {
            return Vec::new();
        }
        let resume = explicit.or_else(|| match d.strip.bound() {
            None => d.saved_active.take(),
            Some(_) => d.strip.active().map(str::to_owned),
        });
        match resume {
            Some(id) => {
                d.strip.select(&id);
                self.persist(workspace)
            }
            None => vec![Effect::CreateSession(workspace.to_owned())],
        }
    }

    /// The strip's `PUT /api/sessions/open-tabs`, through the workspace's
    /// page (its cookie: the server resolves the cwd, the body names none).
    /// Its tabs are filtered by `contextRoot`, the root of the list's entry
    /// (ChatSurface.tsx:395, :775-783), not the guard's kept one: a
    /// workspace the list no longer holds has `""`, which filters nothing,
    /// as `activeWorkspace` is `null` there (U21p6i8).
    ///
    /// A strip whose read failed is asked for again instead: saved, it
    /// would replace the stored tabs.
    fn persist(&mut self, workspace: &str) -> Vec<Effect> {
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        // The saved strip is being read again: what is added until it
        // arrives is saved with it (`workspace_loaded`).
        if d.loading {
            return Vec::new();
        }
        if d.unread {
            if std::mem::replace(&mut d.rereading, true) {
                return Vec::new();
            }
            return vec![Effect::RereadTabs(workspace.to_owned())];
        }
        d.sent = d.strip.clone();
        let d = &*d;
        let root = self
            .workspaces
            .iter()
            .find(|w| w.id == workspace)
            .map(|w| w.root_path.as_str())
            .unwrap_or_default();
        d.strip
            .persist(root, &d.sessions)
            .map(|body| Effect::PersistTabs(workspace.to_owned(), body))
            .into_iter()
            .collect()
    }

    // ---- navigation -------------------------------------------------------

    fn bump_document(&mut self) -> u64 {
        let doc = self.next_document;
        self.next_document += 1;
        doc
    }

    /// Records that a hard document load is taking place (U21p6i7): the next
    /// pushed or replaced history entry carries the new document number, or
    /// if the load reloads the current URL without pushing
    /// (`location.reload()`), the current entry takes the new number.
    pub fn begin_document_load(&mut self) {
        let doc = self.bump_document();
        self.pending_document = Some(doc);
        self.guard = None;
        self.chat_mounted = None;
    }

    /// Opens a URL through the redirect rules, as a new history entry that
    /// keeps the URL's `#fragment`.
    pub fn open_url(&mut self, url: &str) -> Vec<Effect> {
        let (route, hash) = route::resolve_location(url, self);
        self.push(route, hash)
    }

    /// `history.replaceState` from the chat (its `?session=` writer): the
    /// current entry becomes `url`.
    ///
    /// No document or router fetch goes out, so no front-door rule runs: a
    /// URL under the guard's id stays there, as the guard decides, where
    /// `resolve`'s R4 would send a kept, deleted workspace's chat to `/`
    /// (U21p6i6).
    pub fn replace_location(&mut self, url: &str) -> Vec<Effect> {
        if let Some(route) = Route::parse(url)
            && let Some(g) = &self.guard
            && route.workspace() == Some(g.id.as_str())
        {
            let document = self.history[self.index].document;
            self.history[self.index] = Entry {
                route,
                hash: route::fragment(url),
                document,
                left_on: None,
            };
            // The chat's own URL: it stays mounted.
            self.chat_mounted = self.on_chat().then(|| self.guard_id()).flatten();
            return self.arrive(true);
        }
        self.replace_url(url)
    }

    /// The same, replacing the current entry (`router.replace`).
    fn replace_url(&mut self, url: &str) -> Vec<Effect> {
        let (route, hash) = route::resolve_location(url, self);
        let document = self
            .pending_document
            .take()
            .unwrap_or(self.history[self.index].document);
        self.history[self.index] = Entry {
            route,
            hash,
            document,
            left_on: None,
        };
        self.arrive(true)
    }

    /// A new history entry for a page (a link, a tile, a shortcut). The
    /// same page again adds none.
    pub fn navigate(&mut self, route: Route) -> Vec<Effect> {
        self.push(route, None)
    }

    /// A new entry (`pushState`), unless it is the current one: the same
    /// URL again adds none. One that only changes the `#fragment` keeps the
    /// page where it is (Next's hash-only navigation,
    /// `app-router-state.js:362-364`): nothing arrives, and the page reads
    /// the new [`Self::hash`].
    fn push(&mut self, route: Route, hash: Option<String>) -> Vec<Effect> {
        let pending = self.pending_document.take();
        let current = &self.history[self.index];
        if current.route == route && current.hash == hash {
            if let Some(doc) = pending {
                self.history[self.index].document = doc;
                return self.arrive(false);
            }
            return Vec::new();
        }
        let same_page = current.route == route;
        let document = pending.unwrap_or(current.document);
        self.leave_entry();
        self.history.truncate(self.index + 1);
        self.history.push(Entry {
            route,
            hash,
            document,
            left_on: None,
        });
        self.index = self.history.len() - 1;
        if same_page {
            return Vec::new();
        }
        self.arrive(true)
    }

    /// Back (⌘[), as the browser's. Traversing across documents (an entry
    /// recorded before a document load or workspace switch; U21p6i7) emits
    /// [`Effect::DocumentLoad`].
    pub fn back(&mut self) -> Vec<Effect> {
        if !self.can_go_back() {
            return Vec::new();
        }
        self.pending_document = None;
        let prev_doc = self.history[self.index].document;
        self.leave_entry();
        self.index -= 1;
        let crossed = self.history[self.index].document != prev_doc;
        self.traverse(crossed)
    }

    /// Forward (⌘]). Traversing across documents emits
    /// [`Effect::DocumentLoad`] (U21p6i7).
    pub fn forward(&mut self) -> Vec<Effect> {
        if !self.can_go_forward() {
            return Vec::new();
        }
        self.pending_document = None;
        let prev_doc = self.history[self.index].document;
        self.leave_entry();
        self.index += 1;
        let crossed = self.history[self.index].document != prev_doc;
        self.traverse(crossed)
    }

    /// The current entry keeps the tab its chat is on.
    fn leave_entry(&mut self) {
        let on = self.on_chat().then(|| self.active_tab_id()).flatten();
        self.history[self.index].left_on = on.map(str::to_owned);
    }

    fn traverse(&mut self, crossed_document: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        let before = self.chat_mounted.clone();
        if crossed_document {
            self.chat_mounted = None;
            out.push(Effect::DocumentLoad);
        }
        out.extend(self.arrive(false));
        // The chat stayed mounted: nothing else reads the entry's session.
        if !crossed_document && before.is_some() && before == self.chat_mounted {
            let entry = &self.history[self.index];
            let session = match &entry.route {
                Route::Workspace {
                    page: WorkspacePage::Chat { session: Some(s) },
                    ..
                } => Some(s),
                _ => entry.left_on.as_ref(),
            };
            if let Some(id) = session.filter(|s| self.active_tab_id() != Some(s.as_str())) {
                out.push(Effect::ShowSession(id.clone()));
            }
        }
        out
    }

    /// What landing on the current route does: a workspace page selects its
    /// workspace (the front door's cookie) and is remembered for it; the
    /// workspace's data loads once; its chat boots.
    ///
    /// Once the list is in, a workspace it doesn't hold is first asked
    /// about (U21p6i3, `WorkspaceIdGuard`): Back, Forward or a `navigate`
    /// can land on one, where an opened URL goes through `resolve`'s R4.
    /// The guard renders nothing meanwhile, and no page of the route mounts
    /// (WorkspaceRedirects.tsx:183): the arrival waits for
    /// [`Self::workspace_checked`]. Its state lasts while the route stays
    /// under the id, as the `[workspaceId]` layout stays mounted: a page of
    /// the same id waits for the same ask, and one it let through needs no
    /// other. An id it has seen in the list stays let through when the list
    /// drops it (U21p6i6, `seenId`); leaving the id and coming back asks.
    fn arrive(&mut self, bump_on_switch: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        // Another page or another workspace's chat, also one the guard still
        // asks about: the chat that was here is gone.
        let here = self.route().workspace().filter(|_| self.on_chat());
        if here != self.chat_mounted.as_deref() {
            self.chat_mounted = None;
        }
        // `useWorkspaceRedirect` reads the list again on each path until
        // one read answers (its effect's `[pathname]`).
        if self.workspaces_never_read().is_some() {
            out.push(Effect::ReloadWorkspaces);
        }
        let Route::Workspace { id, page } = self.route().clone() else {
            self.guard = None;
            return out;
        };
        match self.guard.as_mut() {
            None => {
                self.guard = Some(Guard {
                    id: id.clone(),
                    bump_on_switch,
                    ..Guard::default()
                });
            }
            Some(g) if g.id != id => {
                // Next's `[workspaceId]` layout stays mounted across
                // client-side moves between workspace ids (U21p6i9), keeping
                // `seen_id` and `checked_id`, while the effect's cleanup
                // aborts any in-flight ask for the previous id.
                g.id = id.clone();
                g.asking = None;
                g.bump_on_switch = bump_on_switch;
            }
            Some(_) => {}
        }
        self.keep_entry();
        let known = route::Workspaces::exists(self, &id);
        let g = self.guard.as_mut().expect("mounted above");
        // `if (known && seenId !== id) setSeenId(id)` (:163).
        if known {
            g.seen_id = Some(id.clone());
        }
        if self.listed && !known && !g.keeps() && self.workspaces_error.is_none() {
            if !self.workspaces_loading && g.asking.is_none() {
                self.asks += 1;
                g.asking = Some(self.asks);
                out.push(Effect::CheckWorkspace { id, ask: self.asks });
            }
            return out;
        }
        let checked = g.checked_id.as_deref() == Some(id.as_str());
        // A kept id the list dropped (another client deleted it) isn't
        // selected again: the TS's `resolveActiveId` skips a cookie the list
        // doesn't hold, so its rails stay on the store's choice, where
        // U21p6i10 may have moved `selected`. An id a 200 let through is.
        let selects = known || !self.listed || checked;
        if selects && self.selected.as_deref() != Some(id.as_str()) {
            if bump_on_switch && self.selected.is_some() {
                let doc = self.bump_document();
                self.history[self.index].document = doc;
            }
            self.selected = Some(id.clone());
            out.push(Effect::SelectWorkspace(id.clone()));
        }
        // The Git file page has no WorkspaceSwitcher to remember it (U31).
        if !self.route().is_git_file() {
            self.last_page.insert(id.clone(), page.without_query());
        }
        let mounts = self.on_chat() && self.chat_mounted.as_deref() != Some(id.as_str());
        if mounts {
            self.chat_mounted = Some(id.clone());
            // Before the read below, which waits for it.
            out.extend(self.save_tabs_again(&id));
        }
        let d = self.data.entry(id.clone()).or_default();
        // Each chat mount reads the saved strip (ChatSurface.tsx's
        // `/api/sessions/open-tabs` effect): another client may have
        // changed it since (GF145).
        if mounts && d.loaded {
            d.loaded = false;
            if !d.unread {
                d.known = d.strip.clone();
            }
        }
        if !d.loaded {
            if !d.loading {
                d.loading = true;
                out.push(Effect::LoadWorkspace(id));
            }
            return out;
        }
        out.extend(self.boot(&id));
        out
    }

    /// Where a workspace tile goes: the page last visited in it, else its
    /// chat.
    pub fn workspace_target(&self, id: &str) -> Route {
        Route::page(
            id,
            self.last_page
                .get(id)
                .cloned()
                .unwrap_or(WorkspacePage::Chat { session: None }),
        )
    }

    /// A workspace tile click.
    pub fn select_workspace(&mut self, id: &str) -> Vec<Effect> {
        if !route::Workspaces::exists(self, id) {
            return Vec::new();
        }
        let target = self.workspace_target(id);
        self.navigate(target)
    }

    /// ⌘⇧] / ⌘⇧[: the next / previous workspace in the rail, wrapping.
    pub fn cycle_workspace(&mut self, forward: bool) -> Vec<Effect> {
        let len = self.workspaces.len() as isize;
        if len == 0 {
            return Vec::new();
        }
        let active = route::Workspaces::active(self);
        let cur = self
            .workspaces
            .iter()
            .position(|w| Some(&w.id) == active.as_ref())
            .map_or(-1, |i| i as isize);
        let dir = if forward { 1 } else { -1 };
        let target = self.workspaces[(cur + dir + len).rem_euclid(len) as usize]
            .id
            .clone();
        if Some(&target) == active.as_ref() {
            return Vec::new();
        }
        self.select_workspace(&target)
    }

    /// ⌘⌥1 … ⌘⌥9: the workspace at that place in the rail, if another.
    pub fn go_workspace(&mut self, n: usize) -> Vec<Effect> {
        let Some(target) = n
            .checked_sub(1)
            .and_then(|i| self.workspaces.get(i))
            .map(|w| w.id.clone())
        else {
            return Vec::new();
        };
        if route::Workspaces::active(self).as_deref() == Some(target.as_str()) {
            return Vec::new();
        }
        self.select_workspace(&target)
    }

    /// A nav tile or its ⌘⌥ shortcut: the page under the active workspace,
    /// when the tile is on the rail.
    pub fn nav(&mut self, action_id: &str) -> Vec<Effect> {
        let Some(ws) = self.active_workspace().map(|w| w.id.clone()) else {
            return Vec::new();
        };
        let Some(item) = self
            .nav_items()
            .into_iter()
            .find(|it| it.action_id == action_id)
        else {
            return Vec::new();
        };
        self.navigate(Route::page(&ws, item.page))
    }

    /// ⌘. on the chat: off → focus → zen.
    pub fn cycle_focus(&mut self) {
        if self.on_chat() {
            self.focus = self.focus.next();
        }
    }

    /// Sets focus mode (the status line's toggle).
    pub fn set_focus(&mut self, level: FocusLevel) {
        self.focus = level;
    }

    // ---- tabs -------------------------------------------------------------

    /// Runs a strip change on the chat's workspace and persists it. Off the
    /// chat there is no strip, so the tab shortcuts do nothing.
    fn on_strip(&mut self, f: impl FnOnce(&mut TabStrip)) -> Vec<Effect> {
        if !self.on_chat() {
            return Vec::new();
        }
        let Some(ws) = self.route().workspace().map(str::to_owned) else {
            return Vec::new();
        };
        let Some(d) = self.data.get_mut(&ws) else {
            return Vec::new();
        };
        if !d.loaded {
            return Vec::new();
        }
        let before = d.strip.clone();
        f(&mut d.strip);
        if d.strip == before {
            return Vec::new();
        }
        self.persist(&ws)
    }

    pub fn select_tab(&mut self, id: &str) -> Vec<Effect> {
        self.on_strip(|s| s.select(id))
    }

    pub fn close_tab(&mut self, id: &str) -> Vec<Effect> {
        self.on_strip(|s| s.close(id))
    }

    /// Close `id`, skipping `skip` (the split pane's tab) when choosing a
    /// neighbor for the primary pane (U40).
    pub fn close_tab_skipping(&mut self, id: &str, skip: Option<&str>) -> Vec<Effect> {
        self.on_strip(|s| s.close_skipping(id, skip))
    }

    /// Add a session created in the split pane to the workspace's strip
    /// without changing the primary pane's bound session (U40).
    pub fn add_split_tab(&mut self, workspace: &str, id: &str) -> Vec<Effect> {
        let Some(ws) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        ws.strip.add_tab(id);
        self.persist(workspace)
    }

    /// The header Clear's tab filter ([`TabStrip::drop_tab`]).
    pub fn drop_tab(&mut self, id: &str) -> Vec<Effect> {
        self.on_strip(|s| s.drop_tab(id))
    }

    pub fn close_active_tab(&mut self) -> Vec<Effect> {
        self.on_strip(TabStrip::close_active)
    }

    pub fn reopen_tab(&mut self) -> Vec<Effect> {
        self.on_strip(TabStrip::reopen)
    }

    pub fn toggle_pin(&mut self, id: &str) -> Vec<Effect> {
        self.on_strip(|s| s.toggle_pin(id))
    }

    pub fn reorder_tab(&mut self, from: usize, to: usize) -> Vec<Effect> {
        self.on_strip(|s| s.reorder(from, to))
    }

    pub fn cycle_tab(&mut self, forward: bool) -> Vec<Effect> {
        self.on_strip(|s| s.cycle(forward))
    }

    pub fn go_tab(&mut self, n: usize) -> Vec<Effect> {
        self.on_strip(|s| s.go_to(n))
    }

    pub fn last_tab(&mut self) -> Vec<Effect> {
        self.on_strip(TabStrip::go_to_last)
    }

    pub fn select_tab_by_number(&mut self, n: usize) -> Vec<Effect> {
        self.on_strip(|s| s.select_by_number(n))
    }

    /// `+` / ⌘T on the chat: a new session.
    pub fn new_tab(&mut self) -> Vec<Effect> {
        match self.route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } if self.is_loaded(id) => vec![Effect::CreateSession(id.clone())],
            _ => Vec::new(),
        }
    }

    /// "Close all tabs": asks first (`confirm()`), naming what stays.
    pub fn close_all_tabs(&mut self) -> Vec<Effect> {
        if !self.on_chat() {
            return Vec::new();
        }
        let Some(ws) = self.route().workspace().map(str::to_owned) else {
            return Vec::new();
        };
        let Some(strip) = self.strip(&ws) else {
            return Vec::new();
        };
        let closable = strip.closable().len();
        if closable == 0 {
            return Vec::new();
        }
        let kept = strip.tabs().len() - closable;
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let message = if kept > 0 {
            format!(
                "Close {closable} unpinned tab{}? {kept} pinned tab{} and sessions on disk remain.",
                s(closable),
                s(kept)
            )
        } else {
            format!("Close all {closable} tabs? Sessions remain on disk.")
        };
        vec![Effect::ConfirmCloseAll {
            workspace: ws,
            message,
        }]
    }

    /// The confirm said yes.
    pub fn close_all_confirmed(&mut self, workspace: &str) -> Vec<Effect> {
        let tabs = self.strip(workspace).map(|s| s.closable());
        self.close_counted(workspace, &tabs.unwrap_or_default())
    }

    /// The confirm said yes to closing `tabs`: not one opened or pinned
    /// since (GF201).
    pub fn close_counted(&mut self, workspace: &str, tabs: &[String]) -> Vec<Effect> {
        let Some(d) = self.data.get_mut(workspace) else {
            return Vec::new();
        };
        d.strip.close_these(tabs);
        self.persist(workspace)
    }

    /// The labels' width after a resize drag: `PUT {labelMaxWidth}`.
    pub fn set_label_width(&mut self, width: f64) -> Vec<Effect> {
        let Some(ws) = self.route().workspace().map(str::to_owned) else {
            return Vec::new();
        };
        let Some(d) = self.data.get_mut(&ws) else {
            return Vec::new();
        };
        let w = d.strip.set_label_max_width(width);
        vec![Effect::PersistTabs(
            ws,
            crate::data::OpenTabsPut {
                label_max_width: Some(w),
                ..Default::default()
            },
        )]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W1: &str = "wks_111111111111";
    const W2: &str = "wks_222222222222";
    const W3: &str = "wks_333333333333";

    fn ws(id: &str, name: &str, root: &str) -> Workspace {
        Workspace {
            id: id.into(),
            name: name.into(),
            root_path: root.into(),
            icon: serde_json::json!({"kind": "letter", "color": "#000"}),
            created_at: 0.,
            updated_at: 0.,
            last_opened_at: None,
            kind: None,
            nav_order: None,
            extra: Default::default(),
        }
    }

    fn list(active_id: Option<&str>) -> WorkspaceList {
        WorkspaceList {
            workspaces: vec![
                ws(W1, "one", "/tmp/one"),
                ws(W2, "two", "/tmp/two"),
                ws(W3, "three", "/tmp/three"),
            ],
            active_id: active_id.map(str::to_owned),
        }
    }

    /// U21p6b12: the entries' identity moves on any change to the list
    /// a read brings, as `useWorkspaces` keeps its `items` only for a
    /// byte-identical answer (useWorkspaces.ts:104-109); an optimistic
    /// reorder keeps it (`reorder` lists the same entries, :244-247).
    #[test]
    fn the_workspaces_stamp_moves_on_any_change_a_read_brings() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        let stamp = s.workspaces_stamp();

        // ── the same list (another window's select), a failed read: kept
        s.workspaces_loaded(list(Some(W2)));
        s.workspaces_load_failed("HTTP 500");
        assert_eq!(s.workspaces_stamp(), stamp);

        // ── another entry, a field the shell doesn't read, the order
        let mut l = list(Some(W1));
        l.workspaces[2].name = "Three".into();
        s.workspaces_loaded(l.clone());
        assert_eq!(s.workspaces_stamp(), stamp + 1);
        l.workspaces[0].extra.insert(
            "defaults".into(),
            serde_json::json!({ "additionalDirectories": ["/tmp/shared"] }),
        );
        s.workspaces_loaded(l.clone());
        assert_eq!(s.workspaces_stamp(), stamp + 2);
        l.workspaces.swap(0, 1);
        s.workspaces_loaded(l.clone());
        assert_eq!(s.workspaces_stamp(), stamp + 3);

        // ── an optimistic reorder, and the re-read that confirms it: kept
        l.workspaces.swap(0, 1);
        s.workspaces_edited(l.clone());
        assert_eq!(s.workspaces()[0].id, W1);
        s.workspaces_loaded(l);
        assert_eq!(s.workspaces_stamp(), stamp + 3);
    }

    #[test]
    fn initial_load_uses_server_hint_then_local_selection_wins() {
        let mut s = ShellState::new();
        let effects = s.workspaces_loaded(list(Some(W2)));
        assert_eq!(s.route(), &Route::chat(W2));
        assert_eq!(s.active_workspace().unwrap().id, W2);
        assert!(effects.contains(&Effect::SelectWorkspace(W2.into())));

        // Explicit local selection moves active_workspace immediately.
        let effects = s.select_workspace(W3);
        assert_eq!(s.route(), &Route::chat(W3));
        assert_eq!(s.active_workspace().unwrap().id, W3);
        assert!(effects.contains(&Effect::SelectWorkspace(W3.into())));
    }

    #[test]
    fn changed_server_hint_on_reread_moves_active_workspace_on_global_pages() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        assert_eq!(s.active_workspace().unwrap().root_path, "/tmp/one");

        // Navigate to `/plugins` (global page).
        assert!(s.navigate(Route::Plugins).is_empty());
        assert_eq!(s.route(), &Route::Plugins);
        assert_eq!(s.active_workspace().unwrap().id, W1);

        // Another tab/window selects W2 -> next list re-read carries active_id = W2.
        assert!(s.workspaces_loaded(list(Some(W2))).is_empty());
        assert_eq!(s.route(), &Route::Plugins, "page stays on /plugins");
        assert_eq!(s.active_workspace().unwrap().id, W2);
        assert_eq!(s.active_workspace().unwrap().root_path, "/tmp/two");

        // Another tab/window selects W3 -> follows again.
        assert!(s.workspaces_loaded(list(Some(W3))).is_empty());
        assert_eq!(s.route(), &Route::Plugins);
        assert_eq!(s.active_workspace().unwrap().id, W3);

        // Navigating back to W1's chat emits SelectWorkspace(W1) since server had W3.
        let effects = s.select_workspace(W1);
        assert!(effects.contains(&Effect::SelectWorkspace(W1.into())));
        assert_eq!(s.active_workspace().unwrap().id, W1);
    }

    /// GF195: C is on screen when the answers to B's select arrive.
    #[test]
    fn a_late_answer_leaves_the_page_s_workspace_active() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        s.select_workspace(W2);
        s.select_workspace(W3);
        s.workspaces_loaded(list(Some(W2)));
        assert_eq!(s.route(), &Route::chat(W3));
        assert_eq!(s.active_workspace().unwrap().id, W3);
        s.navigate(Route::Plugins);
        assert_eq!(s.active_workspace().unwrap().id, W3);
    }

    #[test]
    fn an_older_list_read_never_replaces_a_newer_one() {
        let mut s = ShellState::new();
        let (first, second, third) = (
            s.workspaces_read_sent(),
            s.workspaces_read_sent(),
            s.workspaces_read_sent(),
        );
        assert!(s.workspaces_read_lands(second, true));
        assert!(!s.workspaces_read_lands(first, true));
        assert!(!s.workspaces_read_lands(first, false));
        // A failure replaces nothing: the list of an older read counts.
        let fourth = s.workspaces_read_sent();
        assert!(s.workspaces_read_lands(fourth, false));
        assert!(s.workspaces_read_lands(third, true));
        // An optimistic edit is newer than a read already out.
        let out = s.workspaces_read_sent();
        s.workspaces_edited(list(Some(W1)));
        assert!(!s.workspaces_read_lands(out, true));
        let next = s.workspaces_read_sent();
        assert!(s.workspaces_read_lands(next, true));
    }

    #[test]
    fn unchanged_or_missing_server_hint_preserves_local_selection() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        s.select_workspace(W2);
        assert_eq!(s.active_workspace().unwrap().id, W2);

        // Same server hint as before (e.g. in-flight refresh before POST /select settled).
        assert!(s.workspaces_loaded(list(Some(W1))).is_empty());
        assert_eq!(s.active_workspace().unwrap().id, W2);

        // Server hint omitted (`None`).
        assert!(s.workspaces_loaded(list(None)).is_empty());
        assert_eq!(s.active_workspace().unwrap().id, W2);

        // Unknown workspace id in server hint.
        assert!(
            s.workspaces_loaded(list(Some("wks_000000000000")))
                .is_empty()
        );
        assert_eq!(s.active_workspace().unwrap().id, W2);
    }

    #[test]
    fn initial_none_hint_still_follows_later_server_hint() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(None));
        // Falls back to first workspace on initial load.
        assert_eq!(s.active_workspace().unwrap().id, W1);
        s.navigate(Route::Settings);

        // Later server hint appears -> active_workspace follows it.
        assert!(s.workspaces_loaded(list(Some(W3))).is_empty());
        assert_eq!(s.route(), &Route::Settings);
        assert_eq!(s.active_workspace().unwrap().id, W3);
    }

    #[test]
    fn same_document_back_and_forward_stay_client_side() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        let doc0 = s.document();
        assert_eq!(doc0, 0);

        assert!(!s.nav("nav.git").contains(&Effect::DocumentLoad));
        assert_eq!(s.document(), doc0);
        assert!(!s.navigate(Route::Settings).contains(&Effect::DocumentLoad));
        assert_eq!(s.document(), doc0);
        assert!(
            !s.open_url("/usage#accounts")
                .contains(&Effect::DocumentLoad)
        );
        assert_eq!(s.document(), doc0);
        // Hash-only push stays in the same document.
        assert!(s.open_url("/usage#limits").is_empty());
        assert_eq!(s.document(), doc0);

        for _ in 0..4 {
            let effects = s.back();
            assert!(
                !effects.contains(&Effect::DocumentLoad),
                "same-doc back should be client-side: {effects:?}"
            );
            assert_eq!(s.document(), doc0);
        }
        assert!(!s.can_go_back());

        for _ in 0..4 {
            let effects = s.forward();
            assert!(
                !effects.contains(&Effect::DocumentLoad),
                "same-doc forward should be client-side: {effects:?}"
            );
            assert_eq!(s.document(), doc0);
        }
        assert!(!s.can_go_forward());
    }

    #[test]
    fn back_and_forward_across_workspace_switch_trigger_document_load() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        let doc0 = s.document();
        s.navigate(Route::Settings);
        assert_eq!(s.document(), doc0);

        // Switching to W2 starts a new document.
        s.select_workspace(W2);
        let doc1 = s.document();
        assert!(doc1 > doc0);
        s.nav("nav.git");
        assert_eq!(s.document(), doc1);

        // Back within W2 stays client-side.
        let effects = s.back();
        assert!(!effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::chat(W2));
        assert_eq!(s.document(), doc1);

        // Back across the switch to Settings (global page, selected stays W2)
        // crosses documents and emits DocumentLoad.
        let effects = s.back();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::Settings);
        assert_eq!(s.document(), doc0);

        // Back from Settings to W1's chat stays within doc0 (client-side).
        let effects = s.back();
        assert!(!effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::chat(W1));
        assert_eq!(s.document(), doc0);

        // Forward to Settings stays within doc0.
        let effects = s.forward();
        assert!(!effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::Settings);

        // Forward across the switch to W2's chat crosses documents.
        let effects = s.forward();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::chat(W2));
        assert_eq!(s.document(), doc1);

        // Forward within W2 stays client-side.
        let effects = s.forward();
        assert!(!effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::page(W2, WorkspacePage::Git));
        assert_eq!(s.document(), doc1);
    }

    #[test]
    fn back_and_forward_across_document_load_and_reload_trigger_document_load() {
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        let doc0 = s.document();
        s.nav("nav.workspace");
        assert_eq!(s.document(), doc0);

        // Hard navigation to another route (e.g. community toast / AssignUrl).
        s.begin_document_load();
        s.navigate(Route::Community);
        let doc1 = s.document();
        assert!(doc1 > doc0);

        // Back crosses doc1 -> doc0.
        let effects = s.back();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::page(W1, WorkspacePage::Workspace));
        assert_eq!(s.document(), doc0);

        // Forward crosses doc0 -> doc1.
        let effects = s.forward();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::Community);
        assert_eq!(s.document(), doc1);

        // Same-URL reload (location.reload(), e.g. long-context Restart)
        // updates the current entry's document without pushing a new entry.
        let mut s = ShellState::new();
        s.workspaces_loaded(list(Some(W1)));
        let doc0 = s.document();
        s.nav("nav.workspace");
        assert_eq!(s.document(), doc0);
        let path = s.route().path();
        s.begin_document_load();
        assert!(s.open_url(&path).is_empty());
        let doc1 = s.document();
        assert!(doc1 > doc0);

        // Back onto W1's chat (still doc0) crosses documents.
        let effects = s.back();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::chat(W1));
        assert_eq!(s.document(), doc0);

        // Forward onto the reloaded Workspace page (doc1) crosses documents.
        let effects = s.forward();
        assert!(effects.contains(&Effect::DocumentLoad));
        assert_eq!(s.route(), &Route::page(W1, WorkspacePage::Workspace));
        assert_eq!(s.document(), doc1);
    }
}
