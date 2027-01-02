//! The window's root view: [`ShellState`] on screen, its actions bound to
//! the shortcuts, its [`Effect`]s run against the [`ShellData`].
//!
//! **The live chat (U04b).** Over a data source with an engine behind it
//! ([`ShellData::open_chat`]), the chat route mounts one [`LiveChat`] for
//! its workspace, as `ChatSurface` mounts `useSession` once per page: at
//! the page's URL when the chat comes on screen, unmounted when the route
//! leaves it. The strip and the chat follow each other: a tab the user
//! picks (or a close that moves the strip) is the chat's `switchSession`,
//! and a session the chat binds (its boot, "+", a switch) joins the strip
//! ([`ShellState::chat_bound`]). A snapshot older than the shell's last
//! switch is not followed back ([`ChatSync`]). The bound tab's dot reads the chat's state
//! (`activeTabStatus`); the chat's `?session=` writer replaces the route's
//! URL, and a page load it asks for remounts it there. Every chat the
//! window mounts shares the window's `sessionStorage` ([`WindowTab`],
//! U04f).
//!
//! **A restored tab rests (U23).** A chat mounting where its boot would
//! resume a strip's restored tab that the server doesn't hold
//! ([`ShellState::restored_tab`]: at launch, every tab) mounts resting on
//! it ([`ShellData::open_resting_chat`]): the strip binds the tab, the
//! transcript shows it off disk, and no CLI starts until the user acts in
//! it (a send, the composer's calls); a tab click while resting rests on
//! that tab, and "+" boots a fresh session without resuming it. The desktop
//! app may be running that session: resuming it here would start a second
//! CLI on it.
//!
//! **The workspace guard (U21p6i3).** A route onto a workspace the list
//! doesn't hold (Back, Forward or a `navigate` onto a deleted one's page)
//! asks `GET /api/workspaces/<id>` ([`ShellData::workspace_status`]), as
//! `WorkspaceIdGuard` does. Meanwhile the window draws no rails, tabs or
//! page, mounts no chat and keeps no route memory; a 404 replaces the
//! route with `/`, any other answer lets it arrive
//! ([`ShellState::workspace_checked`]). An id the guard has seen in the
//! list, or let through, stays on screen when a later list read drops it
//! (U21p6i6, `seenId`): another client's delete doesn't move the route.
//! Its chat stays whole (U21p6i8): the screen, the strip, the status line
//! and the composer read the route's workspace, its entry kept by the guard
//! ([`ShellState::chat_workspace`]), while the rails follow the store's
//! ([`ShellState::active_workspace`]), as the TS's `ChatSurface` reads the
//! route's id and `SideNav` the store's `activeId`.
//!
//! The window coming to the front re-reads the workspaces and the
//! customizations (`useWorkspaces`' focus refetch); its visibility is the
//! chat's `document.hidden`, and a return after five minutes asks for a
//! recap (`away_recap.rs`, GF07). Focus mode and the route memory persist in
//! the [`LocalStore`].

use std::collections::HashMap;
use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_client::effect::Effect as ChatEffect;
use claudius_composer::focus::FocusAt;
use claudius_composer::view::focus_where;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_context_menu::MenuKeys as _;
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::picture::{CHIP, Picture, picture_format};
use claudius_prompts::{ChatPrompts, PromptSource};
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Image, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, Task, Window,
    WindowAppearance, WindowVisibility, div,
};

use crate::chat::{ChatPage, ChatSync, LiveChat, PickNotice, bound_tab_state};
use crate::data::{ActiveSessionState, ShellChange, ShellData, WorkspaceIcon, active_tab_status};
use crate::nav::FocusLevel;
use crate::pane::{Claim, PaneId};
use crate::rail::LiveRail;
use crate::route::{Route, WorkspacePage};
use crate::shortcuts::{self, *};
use crate::state::{Effect, ShellState};
use crate::status::LiveStatus;
use crate::store::LocalStore;
use crate::tab_store::{TabStore, WindowTab};
use crate::targets::{LiveComposer, LivePromptSource};
use crate::transcripts::LiveTranscripts;

/// The origin the chat's page URL is on (`window.location.origin`).
pub const PAGE_ORIGIN: &str = claudius_transport::in_process::IN_PROCESS_ORIGIN;

/// Stored under `claudius.chatColRem` for the fill-the-pane column (CC 2.1.349).
pub use claudius_theme::chat::CHAT_COL_FULL;

/// Settings → Chat size (`COL_KEY` and `TEXT_KEY`, `lib/client/chat-size.ts`).
pub(crate) const CHAT_COL_KEY: &str = "claudius.chatColRem";
pub(crate) const CHAT_TEXT_KEY: &str = "claudius.chatTextPx";

/// The palette the user picked (`STORAGE_KEY`, `lib/client/theme.ts`);
/// absent while the app follows the system.
pub const THEME_KEY: &str = "claudius.theme";

/// The rate-limit warning threshold (`STORAGE_KEY`,
/// `lib/client/useRateLimitWarning.ts`).
pub(crate) const RATE_LIMIT_KEY: &str = claudius_panels::usage::RATE_LIMIT_WARNING_KEY;

/// The mounted chat of the workspace on screen.
pub(crate) struct ChatSlot {
    pub(crate) workspace: String,
    pub(crate) chat: LiveChat,
    pub(crate) sync: ChatSync,
    pub(crate) _task: Task<()>,
}

/// A workspace's uploaded icon: which upload, and its image once read.
struct IconEntry {
    key: String,
    image: Option<Picture>,
}

/// Light and dark: the system's, or a palette the user picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    /// `light` or `dark` as the window's appearance says.
    System,
    Fixed(ThemeName),
}

impl Appearance {
    /// `CLAUDIUS_APP_THEME`: `system`, or a `data-theme` id (`dark`,
    /// `paper`, …).
    pub fn parse(s: &str) -> Option<Appearance> {
        if s == "system" {
            return Some(Appearance::System);
        }
        ThemeName::from_id(s).map(Appearance::Fixed)
    }

    /// The palette for a window appearance.
    pub fn theme(self, window: WindowAppearance) -> ThemeName {
        match self {
            Appearance::Fixed(name) => name,
            Appearance::System => match window {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeName::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeName::Light,
            },
        }
    }

    /// The title bar toggle: system → light → dark → system.
    pub fn next(self) -> Appearance {
        match self {
            Appearance::System => Appearance::Fixed(ThemeName::Light),
            Appearance::Fixed(ThemeName::Light) => Appearance::Fixed(ThemeName::Dark),
            Appearance::Fixed(_) => Appearance::System,
        }
    }

    /// The appearance a launch starts with (GF108): `CLAUDIUS_APP_THEME`
    /// when set (`Err` for one that names nothing), else the palette the
    /// user picked last ([`THEME_KEY`]), else the system's. The TS falls
    /// back to `dark`; the native app follows the system.
    pub fn at_launch(env: Option<&str>, store: &LocalStore) -> Result<Appearance, String> {
        match env {
            Some(s) => Appearance::parse(s)
                .ok_or_else(|| format!("CLAUDIUS_APP_THEME={s}: not `system` or a theme id")),
            None => Ok(store
                .get(THEME_KEY)
                .and_then(ThemeName::from_id)
                .map_or(Appearance::System, Appearance::Fixed)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System appearance",
            Appearance::Fixed(name) => name.label(),
        }
    }
}

/// The shell's question on screen. It is the app's own dialog: under a
/// macOS sheet (`window.prompt`) the app can't be quit (GF870).
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub message: String,
    pub yes: OnYes,
}

/// What a yes to a [`Confirm`] does.
#[derive(Clone, Debug, PartialEq)]
pub enum OnYes {
    /// "Close all tabs" of this workspace: these, which the question counted.
    CloseAll(String, Vec<String>),
    /// Leaves the unsaved text (`unsaved.rs`).
    Leave(crate::unsaved::Leaving),
    /// The header's Clear of this session, in its pane (`chat_banners.rs`).
    Clear(PaneId, String),
    /// "Move to main window" of the chat in this window goes on
    /// (`chat_window.rs`).
    Dock(gpui_kit::AnyWindowHandle),
    /// A new chat in this workspace, asked for in a pop-out.
    NewChat { workspace: String, text: String },
    /// Nothing: About only tells (`menu_bar.rs`).
    About,
}

/// Transcript views kept for recently shown tabs (each keeps its scroll
/// position and parsed markdown while you switch away and back).
const KEPT_CHAT_VIEWS: usize = 8;

/// How the user came back to the window ([`Shell::returned`]).
#[derive(Clone, Copy, PartialEq)]
enum Return {
    /// `focus`.
    Active,
    /// `visibilitychange`.
    Seen,
}

/// A window that is shown and focused within this came back once.
pub(crate) const RETURN_PAIR: std::time::Duration = std::time::Duration::from_secs(1);

pub struct Shell {
    pub(crate) state: ShellState,
    pub(crate) data: Arc<dyn ShellData>,
    /// The chat transcripts' states (U05; U04b's live transport).
    pub(crate) transcripts: Arc<dyn TranscriptSource>,
    /// Over a live chat, the mounted chat's transcripts (U04h); then
    /// `transcripts` is this.
    pub(crate) live_transcripts: Option<LiveTranscripts>,
    /// Over a live chat, the composer's target (U07e): the mounted chat.
    pub(crate) live_composer: Option<Arc<LiveComposer>>,
    /// One view per recently shown tab, most recent last.
    chat_views: Vec<(String, Entity<TranscriptView>)>,
    /// The settings the pop-outs' transcripts last got (GF45).
    pub(crate) display: Option<crate::status::Display>,
    /// What the transcripts' cards read from their host (U06a).
    pub(crate) cards: crate::card_host::CardHost,
    /// What the transcripts' working row and prompts read (U27).
    pub(crate) row_host: crate::row_host::RowHost,
    /// Over a live chat, the mounted chat for the status line (U09a), and
    /// its view once the chat route showed it.
    live_status: Option<LiveStatus>,
    /// A pick wasn't made ([`Self::pick_unsent`]), and the page is yet to
    /// say so.
    pick_not_sent: bool,
    /// Hears of the picks that aren't made, by their pane.
    pub(crate) unsent_picks: UnboundedSender<PaneId>,
    /// New chats' prompts that got no reply, for their tabs' boxes: the
    /// session and the text.
    lost_seeds: Vec<(String, String)>,
    /// The sessions another Claudius process had when this window last showed
    /// them: going back to one asks again (GF385).
    owned_elsewhere: std::collections::HashSet<String>,
    /// Without a live chat, the status line's target (U09e: the fixture's).
    pub(crate) status_target: Option<Arc<dyn claudius_status::StatusTarget>>,
    status_view: Option<Entity<claudius_status::StatusLineView>>,
    /// Over a live chat, the rail's and the goal banner's target (U09b),
    /// and their views, made with the status line's.
    live_rail: Option<Arc<LiveRail>>,
    /// Without a live chat, their target (T07b2a: the fixture's).
    pub(crate) rail_target: Option<Arc<dyn claudius_panels::RailTarget>>,
    rail_view: Option<Entity<claudius_panels::RailPanel>>,
    goal_view: Option<Entity<claudius_panels::GoalBannerView>>,
    _rail_subs: Vec<gpui_kit::Subscription>,
    /// The chat route's composer (U07), once a target is set: one view,
    /// bound to whichever tab is shown.
    pub(crate) composer_target: Option<Arc<dyn ComposerTarget>>,
    composer: Option<Entity<ComposerView>>,
    /// The chats' prompt cards (U08a), when a source is set.
    pub(crate) prompt_source: Option<Arc<dyn PromptSource>>,
    pub(crate) prompts: Vec<(String, ChatPrompts)>,
    pub(crate) focus: FocusHandle,
    pub(crate) appearance: Appearance,
    pub(crate) theme: ThemeName,
    pub(crate) overflow_open: bool,
    /// The chat's status line left out ([`Shell::set_chat_chrome_hidden`]).
    pub(crate) status_line_hidden: bool,
    /// The chat's session header left out ([`Shell::set_chat_chrome_hidden`]).
    pub(crate) session_header_hidden: bool,
    pub(crate) confirm: Option<Confirm>,
    /// The alerts that wait for the open question ([`Self::alert`]).
    alerts: std::collections::VecDeque<String>,
    /// `confirm` on screen: `claudius-dialog`'s confirm (U35a).
    pub(crate) confirm_dialog: Option<claudius_dialog::PageDialog>,
    /// The Git page's new chat until it mounts ([`Shell::open_git_url`]):
    /// its workspace and its URL's query.
    new_chat: Option<(String, String)>,
    /// The workspace whose only tab went to a window of its own: its page
    /// shows no chat until one is asked for or the page is left (GF329).
    pub(crate) emptied: Option<String>,
    /// Each tab's last measured width, px (kept while it's hidden).
    pub(crate) tab_widths: HashMap<String, f32>,
    pub(crate) strip_width: f32,
    pub(crate) hidden: Vec<String>,
    pub(crate) now_year: i32,
    /// The sessions browser (U11), when [`Shell::with_sessions`] added it.
    pub(crate) sessions: Option<gpui_kit::Entity<crate::sessions::view::SessionsScreen>>,
    /// The Git page (U12a), when [`Shell::set_git_data`] added it.
    pub(crate) git: Option<Entity<claudius_git::view::GitScreen>>,
    /// The Settings page (U13), once [`Shell::set_settings_data`] gave it data.
    pub(crate) settings: Option<Entity<crate::settings::SettingsScreen>>,
    /// Keeps the Settings page's "Web app theme" events reaching the shell.
    settings_subscription: Option<gpui_kit::Subscription>,
    /// The Files page (U12c), once [`Shell::set_files_data`] gave it data.
    pub(crate) files: crate::files::FilesSlot,
    /// The MCP page (U13a), once [`Shell::set_mcp_data`] gave it data.
    pub(crate) mcp: crate::mcp::McpSlot,
    /// The Skills page (U13c), once [`Shell::set_skills_data`] gave it data.
    pub(crate) skills: crate::skills::SkillsSlot,
    /// The Cost page (U14a), once [`Shell::set_cost_data`] gave it data.
    pub(crate) cost: crate::cost::CostSlot,
    /// The native updater (U19f), once [`Shell::set_updater`] gave it one.
    pub(crate) updater: crate::updater::UpdaterSlot,
    /// The other computer's server the app is on (GF455).
    pub(crate) remote: crate::remote::RemoteSlot,
    /// The Plugins page (U13p), once [`Shell::set_plugins_data`] gave it data.
    pub(crate) plugins: crate::plugins::PluginsSlot,
    /// The Git file page (U31), while `/<ws>/git/file` shows it.
    pub(crate) git_file: crate::git_file::GitFileSlot,
    /// OS notifications and the dock badge (U15b), once
    /// [`Shell::set_os_delivery`] gave it a delivery.
    pub(crate) os_notifications: crate::os_notifications::OsNotificationsSlot,
    /// The Community page (U16a), once [`Shell::set_community_data`] gave
    /// it data.
    pub(crate) community: crate::community::CommunitySlot,
    /// The community notifications (U16c), once
    /// [`Shell::set_community_notifications_data`] gave them data.
    pub(crate) community_notifications: crate::community_notifications::CommunityNotificationsSlot,
    /// macOS file-permission priming (U18f): the bridge and the modal.
    pub(crate) file_permissions: crate::file_permissions::FilePermissionsSlot,
    /// The notifications center (U15a), once
    /// [`Shell::set_notifications_data`] gave it data.
    pub(crate) notifications: crate::notifications::NotificationsSlot,
    /// The Assets page (U12d), once [`Shell::set_assets_data`] gave it data.
    pub(crate) assets: crate::assets::AssetsSlot,
    /// The Release notes page (U14e), once [`Shell::set_release_notes_data`]
    /// gave it data.
    pub(crate) release_notes: crate::release_notes::ReleaseNotesSlot,
    /// The Workspace settings page (U25), once
    /// [`Shell::set_workspace_page_data`] gave it data.
    pub(crate) workspace_page: crate::workspace_page::WorkspacePageSlot,
    /// The Doctor page (U14d), once [`Shell::set_doctor_data`] gave it data.
    pub(crate) doctor: crate::doctor::DoctorSlot,
    /// The Schedule page (U14c), once [`Shell::set_schedule_data`] gave it data.
    pub(crate) schedule: crate::schedule::ScheduleSlot,
    /// Workspace management (U24), once [`Shell::set_workspaces_data`]
    /// gave it data: the new-workspace form, the tile menu, `/welcome`.
    pub(crate) workspaces_ui: crate::workspaces::WorkspacesSlot,
    /// The Permissions page (U13g), once [`Shell::set_permissions_data`]
    /// gave it data.
    pub(crate) permissions: crate::permissions::PermissionsSlot,
    /// The Keybindings page (U13h), once [`Shell::set_keybindings_data`] gave it data.
    pub(crate) keybindings: crate::keybindings::KeybindingsSlot,
    /// The Account page (U14b), once [`Shell::set_usage_data`] gave it data.
    pub(crate) usage: crate::usage::UsageSlot,
    /// The Hooks page (U13e), once [`Shell::set_hooks_data`] gave it data.
    pub(crate) hooks: crate::hooks::HooksSlot,
    /// The Memory page (U13f), once [`Shell::set_memory_data`] gave it data.
    pub(crate) memory: crate::memory::MemorySlot,
    /// The Agents page (U13d), once [`Shell::set_agents_data`] gave it data.
    pub(crate) agents: crate::agents::AgentsSlot,
    /// The open overlay (U10a): the palette, the cheatsheet or the help.
    pub(crate) overlay: crate::overlays::OverlaySlot,
    /// The pane-name overlay (U32).
    pub(crate) pane_labels: crate::pane_labels::PaneLabels,
    /// A rail shell row's output viewer (U28a).
    pub(crate) bash_viewer: crate::rail_links::BashViewerSlot,
    /// The tab drags, the nav glyph and the workspaces drawer (U04c).
    pub(crate) chrome: crate::chrome::Chrome,
    /// The composer's slash commands' host half (U07d).
    pub(crate) slash: crate::composer_host::SlashHost,
    /// `/export`'s downloads (U07i).
    pub(crate) downloads: crate::download::Downloads,
    /// The chat's notice panels (U04m).
    pub(crate) notices: crate::chat_banners::Notices,
    /// The chat's surface banners (U26).
    pub(crate) surface_banners: crate::chat_surface_banners::SurfaceBanners,
    /// The session cost cap (U07g).
    pub(crate) limits: crate::limits::Limits,
    /// `claudius://` links (U18b): the ones waiting for the workspaces.
    pub(crate) deep_links: crate::deep_links::DeepLinksSlot,
    /// The rate-limit pills' setting and Cancel (U33).
    pub(crate) pills: crate::pill_host::PillHost,
    /// `CLAUDIUS_A11Y_DUMP=<path>` post-frame tree dumper (U22n).
    pub(crate) a11y_dump: crate::a11y_dump::A11yDumpSlot,
    pub(crate) chat: Option<ChatSlot>,
    /// The workspace whose chat page is on screen, as `run` last saw it.
    chat_shown: Option<String>,
    /// The last workspace the route was in, as `run` last saw it.
    workspace_shown: Option<String>,
    /// Split-view secondary pane state (U40).
    pub(crate) split: crate::split_view::SplitPaneState,
    /// Handle to the main window (for focusing on dock-back, U41).
    pub(crate) main_window: gpui_kit::AnyWindowHandle,
    /// Detached / pop-out chat windows keyed by session id (U41).
    pub(crate) detached_chats: crate::chat_window::DetachedChatRegistry,
    /// The session the user just moved to the main pane (`requestClaim`).
    pub(crate) claim: Option<Claim>,
    /// The window's `sessionStorage` and page loads, which its chats
    /// share (U04f).
    pub(crate) tab: WindowTab,
    icons: HashMap<String, IconEntry>,
    pub(crate) store: LocalStore,
    /// The reads the shell was made with have no answer yet.
    starting: bool,
    pub(crate) window_hidden: bool,
    /// How and when the user last came back ([`Self::returned`]).
    last_return: Option<(Return, std::time::Instant)>,
    /// The workspace list's read and the customizations': one of each at a
    /// time, the last one asked for (GF648).
    list_read: Option<Task<()>>,
    customizations_read: Option<Task<()>>,
    /// Whether the window is the active one, as last told or drawn.
    pub(crate) window_active: bool,
    /// Per workspace, the last save of its strip sent: saves go out one
    /// after another, and a read after them.
    tab_saves: std::collections::HashMap<String, TabSaves>,
    /// Per workspace, the saves of its strip that failed since one landed,
    /// and the wait for the next (GF976).
    tab_retries: std::collections::HashMap<String, (u32, Task<()>)>,
    /// The mounted chat's `useAwayRecap` (GF07).
    pub(crate) away_recap: crate::away_recap::AwayRecap,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

/// The shell's store as the `localStorage` `claudius_theme`'s readers
/// take: reads only. The writes and the DOM half of [`ThemeHost`] are the
/// shell's own (`SettingsEvent`), so they do nothing here.
///
/// [`ThemeHost`]: claudius_theme::client::Host
struct StoreHost<'a>(&'a LocalStore);

impl claudius_theme::client::Host for StoreHost<'_> {
    fn get_item(
        &mut self,
        key: &str,
    ) -> Result<Option<String>, claudius_theme::client::StorageError> {
        Ok(self.0.get(key).map(str::to_owned))
    }

    fn set_item(&mut self, _: &str, _: &str) -> Result<(), claudius_theme::client::StorageError> {
        Ok(())
    }

    fn remove_item(&mut self, _: &str) -> Result<(), claudius_theme::client::StorageError> {
        Ok(())
    }

    fn set_dataset(&mut self, _: &str, _: &str) {}

    fn set_style_property(&mut self, _: &str, _: &str) {}

    fn remove_style_property(&mut self, _: &str) {}

    fn dispatch_event(&mut self, _: &str) {}
}

impl Shell {
    /// The shell with no transcripts: every session shows the splash.
    pub fn new(
        data: Arc<dyn ShellData>,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_parts(
            data,
            Arc::new(FixtureTranscripts::new()),
            appearance,
            LocalStore::in_memory(),
            window,
            cx,
        )
    }

    /// The shell over a data source and the transcripts' source.
    pub fn with_transcripts(
        data: Arc<dyn ShellData>,
        transcripts: Arc<dyn TranscriptSource>,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_parts(
            data,
            transcripts,
            appearance,
            LocalStore::in_memory(),
            window,
            cx,
        )
    }

    /// The shell with its `localStorage` (focus mode, route memory).
    pub fn with_store(
        data: Arc<dyn ShellData>,
        appearance: Appearance,
        store: LocalStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_parts(
            data,
            Arc::new(FixtureTranscripts::new()),
            appearance,
            store,
            window,
            cx,
        )
    }

    /// The shell over a data source, the transcripts' source and its
    /// `localStorage`.
    pub fn with_parts(
        data: Arc<dyn ShellData>,
        transcripts: Arc<dyn TranscriptSource>,
        appearance: Appearance,
        store: LocalStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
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
        let observe = cx.observe_window_appearance(window, |this: &mut Shell, window, cx| {
            this.apply_theme(window, cx);
        });
        let activation = cx.observe_window_activation(window, |this: &mut Shell, window, cx| {
            this.window_active = window.is_window_active();
            if !this.window_active {
                this.close_tab_menu(cx);
            }
            // Now, not on the next frame: a covered window gets none.
            crate::notifications::sync(this, cx);
            // The start's own reads are still out: these are the same.
            if this.window_active && !this.starting {
                this.returned(Return::Active, cx);
                this.load_customizations(cx);
                this.refresh_motion_setting(cx);
                let effects = this.state.retry_tabs();
                if !effects.is_empty() {
                    this.run(effects, cx);
                }
            }
        });
        let visibility =
            cx.observe_window_visibility(window, |this: &mut Shell, v, _window, cx| {
                this.set_window_hidden(v == WindowVisibility::Hidden, cx);
            });
        let detached_closed = cx.on_window_closed({
            let shell = cx.entity().downgrade();
            move |cx, window_id| {
                let _ = shell.update(cx, |this, cx| {
                    this.on_detached_window_closed(window_id, cx);
                });
            }
        });
        let theme = appearance.theme(window.appearance());
        claudius_gpui_theme::apply(theme, cx);
        crate::link_target::set(
            crate::link_target::LinkTarget::from_stored(store.get(crate::link_target::STORAGE_KEY)),
            cx,
        );
        // The View menu's zoom (U18a1): the level the store kept, on this
        // window at once (each window opened later opens at it); the shell
        // keeps every change.
        crate::zoom::restore(store.get(crate::zoom::STORAGE_KEY), window, cx);
        cx.observe_global::<crate::zoom::ZoomLevel>(
            |this: &mut Shell, cx| match crate::zoom::stored(crate::zoom::level(cx)) {
                Some(level) => this.store.set(crate::zoom::STORAGE_KEY, &level),
                None => this.store.remove(crate::zoom::STORAGE_KEY),
            },
        )
        .detach();
        let mut state = ShellState::new();
        state.set_live_chat(data.has_live_chat());
        crate::unsaved::watch(cx);
        let tab = WindowTab::new();
        crate::quit::watch(tab.lanes(), cx);
        // Over a live chat, the transcripts are the mounted chat's (U04h).
        let live_transcripts = data.has_live_chat().then(LiveTranscripts::new);
        let live_status = data.has_live_chat().then(LiveStatus::new);
        let (unsent_picks, mut unsent) = unbounded();
        let transcripts = match &live_transcripts {
            Some(l) => Arc::new(l.clone()) as Arc<dyn TranscriptSource>,
            None => transcripts,
        };
        // And so are the composer's target (U07e) and the prompt cards'
        // (U08c).
        let live_composer = live_transcripts
            .clone()
            .map(|l| Arc::new(LiveComposer::new(l).with_lanes(tab.lanes())));
        let live_rail = live_status
            .clone()
            .map(|s| Arc::new(LiveRail::new(s, live_composer.clone())));
        let live_prompts = live_transcripts
            .clone()
            .zip(live_composer.clone())
            .map(|(l, c)| Arc::new(LivePromptSource::new(l, c)) as Arc<dyn PromptSource>);
        let split_live_transcripts = data.has_live_chat().then(LiveTranscripts::new);
        let split_live_composer = split_live_transcripts
            .clone()
            .map(|l| Arc::new(LiveComposer::new(l).with_lanes(tab.lanes())));
        let split_live_prompts = split_live_transcripts
            .clone()
            .zip(split_live_composer.clone())
            .map(|(l, c)| Arc::new(LivePromptSource::new(l, c)) as Arc<dyn PromptSource>);
        let split = crate::split_view::SplitPaneState {
            live_transcripts: split_live_transcripts,
            live_composer: split_live_composer,
            prompt_source: split_live_prompts,
            ..Default::default()
        };
        state.set_focus(store.focus());
        for (id, page) in store.remembered_pages() {
            state.remember_page(&id, page);
        }
        // The user's shortcut overrides (Settings → App shortcuts), bound
        // over the defaults `init` bound.
        shortcuts::apply(
            shortcuts::Overrides::parse(store.get(shortcuts::STORAGE_KEY)),
            cx,
        );
        let mut shell = Shell {
            state,
            data,
            transcripts,
            live_transcripts,
            composer_target: live_composer.clone().map(|c| c as Arc<dyn ComposerTarget>),
            live_composer,
            chat_views: Vec::new(),
            display: None,
            cards: Default::default(),
            row_host: Default::default(),
            live_status,
            pick_not_sent: false,
            unsent_picks,
            lost_seeds: Vec::new(),
            owned_elsewhere: Default::default(),
            status_target: None,
            status_view: None,
            live_rail,
            rail_target: None,
            rail_view: None,
            goal_view: None,
            _rail_subs: Vec::new(),
            composer: None,
            prompt_source: live_prompts,
            prompts: Vec::new(),
            focus,
            appearance,
            theme,
            overflow_open: false,
            status_line_hidden: false,
            session_header_hidden: false,
            confirm: None,
            alerts: Default::default(),
            confirm_dialog: None,
            tab_retries: HashMap::new(),
            new_chat: None,
            emptied: None,
            tab_widths: HashMap::new(),
            strip_width: 0.,
            hidden: Vec::new(),
            now_year: crate::tabs::current_year(),
            sessions: None,
            git: None,
            settings: None,
            settings_subscription: None,
            files: Default::default(),
            mcp: Default::default(),
            skills: Default::default(),
            cost: Default::default(),
            updater: Default::default(),
            remote: Default::default(),
            plugins: Default::default(),
            git_file: Default::default(),
            os_notifications: Default::default(),
            community: Default::default(),
            community_notifications: Default::default(),
            file_permissions: Default::default(),
            notifications: Default::default(),
            assets: Default::default(),
            release_notes: Default::default(),
            workspace_page: Default::default(),
            doctor: Default::default(),
            schedule: Default::default(),
            workspaces_ui: Default::default(),
            permissions: Default::default(),
            keybindings: Default::default(),
            usage: Default::default(),
            hooks: Default::default(),
            memory: Default::default(),
            agents: Default::default(),
            overlay: Default::default(),
            pane_labels: Default::default(),
            bash_viewer: Default::default(),
            chrome: Default::default(),
            slash: Default::default(),
            downloads: Default::default(),
            notices: Default::default(),
            surface_banners: Default::default(),
            limits: Default::default(),
            deep_links: crate::deep_links::DeepLinksSlot::new(window.window_handle()),
            pills: Default::default(),
            a11y_dump: crate::a11y_dump::A11yDumpSlot::from_env(),
            chat: None,
            chat_shown: None,
            workspace_shown: None,
            split,
            main_window: window.window_handle(),
            detached_chats: Default::default(),
            claim: None,
            tab,
            icons: HashMap::new(),
            store,
            starting: true,
            window_hidden: false,
            last_return: None,
            list_read: None,
            customizations_read: None,
            window_active: window.is_window_active(),
            tab_saves: Default::default(),
            away_recap: Default::default(),
            _tasks: vec![listen],
            _subscriptions: vec![
                observe,
                activation,
                visibility,
                detached_closed,
                // Shift+Tab cycles the permission mode (U09d).
                shortcuts::intercept_shift_tab(cx),
                // ⌘. and Esc for the pane-name overlay (U32).
                crate::pane_labels::observe_keys(window, cx),
                // Esc on the Restore files dialog closes the find bar too (U27c).
                crate::chrome::intercept_dialog_escape(window, cx),
            ],
        };
        let notice = |pane| PickNotice {
            tx: shell.unsent_picks.clone(),
            pane,
        };
        if let Some(l) = &shell.live_status {
            l.report_to(notice(PaneId::Main));
        }
        if let Some(c) = &shell.live_composer {
            c.report_to(notice(PaneId::Main));
        }
        if let Some(c) = &shell.split.live_composer {
            c.report_to(notice(PaneId::Split));
        }
        shell.split.status.report_to(notice(PaneId::Split));
        shell._tasks.push(cx.spawn(async move |this, cx| {
            while let Some(pane) = unsent.next().await {
                if this.update(cx, |s, cx| s.pick_unsent(pane, cx)).is_err() {
                    break;
                }
            }
        }));
        shell.load_workspaces(cx);
        shell.load_customizations(cx);
        shell
    }

    /// A pick made in `pane` didn't reach its session: the pane says so, or
    /// the page does once the pane is gone (GF386).
    fn pick_unsent(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        match self.pane(pane, cx) {
            Some(p) if pane != PaneId::Main && p.tab.is_some() && p.composer.is_some() => {
                p.toast(crate::status::PICK_NOT_SENT.to_owned(), None, cx);
            }
            _ => {
                self.pick_not_sent = true;
                cx.notify();
            }
        }
    }

    /// Overrides the `CLAUDIUS_A11Y_DUMP` output path for this window (U22n).
    pub fn set_a11y_dump_path(&mut self, path: Option<std::path::PathBuf>) {
        self.a11y_dump.set_path(path);
    }

    /// The chat route's bound session: the active tab of the chat's
    /// workspace ([`ShellState::chat_workspace`], the route's), when the
    /// route is the chat.
    pub fn chat_tab(&self) -> Option<String> {
        let state = &self.state;
        if !matches!(
            state.route(),
            Route::Workspace {
                page: crate::route::WorkspacePage::Chat { .. },
                ..
            }
        ) {
            return None;
        }
        state.active_tab_id().map(str::to_owned)
    }

    /// The session whose prompts the chat page shows: the shown tab's, or
    /// with every tab closed the one the live chat still runs. Its
    /// permission, plan or MCP prompt waits for an answer all the same
    /// (GF394; `paneOverlays` is outside ChatSurface's no-tabs branch).
    pub(crate) fn prompt_tab(&self) -> Option<String> {
        self.chat_tab().or_else(|| {
            let chat = self
                .shown_live_chat()
                .filter(|c| self.state.on_chat() && !c.is_resting())?;
            // In its own window it has its own prompts.
            chat.shown_session()
                .filter(|id| self.detached_chats.get(id).is_none())
        })
    }

    /// Whether the transcripts' source holds the session (else the chat
    /// route shows the live chat's state).
    pub fn has_transcript(&self, session_id: &str) -> bool {
        self.transcripts.read(session_id, &mut |_| {})
    }

    /// The transcript view of a tab, when it was shown recently.
    pub fn chat_view(&self, tab_id: &str) -> Option<Entity<TranscriptView>> {
        self.chat_views
            .iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, v)| v.clone())
    }

    /// Shows each chat's prompt cards from `source` (U04b's live chats).
    pub fn set_prompt_source(&mut self, source: Arc<dyn PromptSource>, cx: &mut Context<Self>) {
        self.prompt_source = Some(source);
        self.prompts.clear();
        self.split.prompts.clear();
        cx.notify();
    }

    /// The prompt cards of a tab, when it was shown recently (none on a
    /// resting tab, U23d).
    pub fn chat_prompts(&self, tab_id: &str) -> Option<ChatPrompts> {
        if self.live_chat().is_some_and(|c| c.is_resting()) {
            return None;
        }
        self.tab_prompts(tab_id)
    }

    /// [`Self::chat_prompts`], a resting tab's too: a question reopened
    /// there shows, and its answers wake the tab (GF184). Nothing else is
    /// pending on one.
    pub(crate) fn tab_prompts(&self, tab_id: &str) -> Option<ChatPrompts> {
        self.prompts
            .iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, p)| p.clone())
    }

    /// Makes the bound tab's prompt cards (and keeps the recent ones).
    fn sync_chat_prompts(&mut self, cx: &mut Context<Self>) {
        let (Some(tab), Some(source)) = (self.prompt_tab(), self.prompt_source.clone()) else {
            return;
        };
        let theme = self.theme;
        // The plan overlay's preview and the inline ask's column follow
        // Settings → Chat size (U21c2, U21c2a).
        let chat_size = self.chat_size();
        if let Some(i) = self.prompts.iter().position(|(id, _)| *id == tab) {
            let entry = self.prompts.remove(i);
            entry.1.set_theme(theme, cx);
            entry.1.set_chat_size(chat_size, cx);
            self.prompts.push(entry);
            return;
        }
        let Some(target) = source.target(&tab) else {
            return;
        };
        let prompts = ChatPrompts::new(target, theme, cx);
        // What the focused field holds, for the cards' focus (U08e).
        let probe = crate::composer_host::field_probe(&self.slash);
        prompts.overlays.update(cx, |v, _| {
            v.set_field_probe(probe);
            // U21c2x: the shell mounts the `z-40` resurrected ask before
            // `PaneLabelsOverlay` (`z-40`) and the `z-50` prompt cards after.
            v.set_split_ask(true);
        });
        prompts.set_chat_size(chat_size, cx);
        crate::composer_host::watch_cards(&prompts, tab.clone(), cx);
        self.prompts.push((tab, prompts));
        if self.prompts.len() > KEPT_CHAT_VIEWS {
            self.prompts.remove(0);
        }
    }

    /// The bound tab's live ask as its transcript's last item, after the
    /// rows (MessageList's `ask-user-question-inline`, T07b2b); none while
    /// the tab has no prompt cards (a resting tab, U23d).
    fn sync_chat_tail(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.chat_tab() else { return };
        let Some(view) = self.chat_view(&tab) else {
            return;
        };
        let inline = self.chat_prompts(&tab).map(|p| p.inline);
        view.update(cx, |v, cx| v.set_tail(inline, cx));
    }

    /// The views of closed tabs go, and one that isn't shown rests: no
    /// timer, no decoded pictures (GF647, GF1122).
    fn sync_kept_views(&mut self, cx: &mut Context<Self>) {
        // With every tab closed, the live chat's prompts stay (GF394).
        let (tab, prompt_tab) = (self.chat_tab(), self.prompt_tab());
        let split = self.split_chat_tab();
        let state = &self.state;
        self.prompts
            .retain(|(id, _)| prompt_tab.as_ref() == Some(id) || state.is_open_tab(id));
        self.split.prompts.retain(|(id, _)| state.is_open_tab(id));
        let lists = [
            (tab, &mut self.chat_views),
            (split, &mut self.split.chat_views),
        ];
        for (tab, views) in lists {
            views.retain(|(id, _)| tab.as_ref() == Some(id) || state.is_open_tab(id));
            for (id, view) in views {
                let shown = tab.as_ref() == Some(id);
                view.update(cx, |v, cx| v.set_shown(shown, cx));
            }
        }
    }

    /// A key the window saw: the shown chat's prompt cards answer Escape
    /// (and the resurrected ask its shortcuts), as their `window` listeners.
    fn prompt_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A web page's keys are its own (GF847).
        if focus_where(window, cx, None) == FocusAt::Page {
            return;
        }
        // An open overlay (U10a) is modal: its field keeps the keys. So is
        // the file-permissions modal (U18f), and a question that stands in
        // for a `confirm()` (U35a).
        if self.main_overlay_kind().is_some()
            || self.confirm_open(cx)
            || self.file_permissions_modal().is_some()
            || self.bash_viewer().is_some()
        {
            return;
        }
        if e.keystroke.key == "escape" && self.recap_editing() {
            self.cancel_recap_edit(cx);
            cx.stop_propagation();
            return;
        }
        let prompts = match self.focused_pane() {
            crate::split_view::SplitPaneId::Primary => {
                self.prompt_tab().and_then(|t| self.tab_prompts(&t))
            }
            crate::split_view::SplitPaneId::Split => self
                .split_chat_tab()
                .and_then(|t| self.split_chat_prompts(&t)),
        };
        if prompts.is_some_and(|p| p.key_down(e, window, cx)) {
            cx.stop_propagation();
        }
    }

    /// Makes the bound tab's transcript view (and keeps the recent ones),
    /// and hands it what its cards read from the host (U06a).
    fn sync_chat_view(&mut self, cx: &mut Context<Self>) {
        let on_chat = self.state.on_chat();
        if !on_chat {
            crate::card_host::left_chat(self);
        }
        let split = &self.split.prompt_source;
        for source in self.prompt_source.iter().chain(split) {
            source.set_shown(on_chat);
        }
        let Some(tab) = self.chat_tab() else { return };
        let theme = self.theme;
        let view = if let Some(i) = self.chat_views.iter().position(|(id, _)| *id == tab) {
            let entry = self.chat_views.remove(i);
            entry.1.update(cx, |v, cx| v.set_theme(theme, cx));
            let view = entry.1.clone();
            self.chat_views.push(entry);
            view
        } else {
            let source = self.transcripts.clone();
            let on_action =
                crate::card_host::on_action(cx.entity().downgrade(), PaneId::Main, tab.clone());
            let on_row_action =
                crate::row_host::on_row_action(cx.entity().downgrade(), PaneId::Main);
            let on_pill_action =
                crate::pill_host::on_pill_action(cx.entity().downgrade(), PaneId::Main);
            let on_inject_draft =
                crate::card_host::on_inject_draft(cx.entity().downgrade(), PaneId::Main);
            let id = tab.clone();
            let view = cx.new(|cx| {
                let mut v = TranscriptView::new(source, id, theme, cx);
                v.set_on_action(on_action);
                v.set_on_row_action(on_row_action);
                v.set_on_pill_action(on_pill_action);
                v.set_on_inject_draft(on_inject_draft);
                v
            });
            self.chat_views.push((tab, view.clone()));
            if self.chat_views.len() > KEPT_CHAT_VIEWS {
                self.chat_views.remove(0);
            }
            view
        };
        crate::card_host::sync(self, PaneId::Main, &view, cx);
        crate::row_host::sync(self, PaneId::Main, &view, cx);
        crate::webview_host::sync(self, &view, cx);
    }

    /// The status line's view (U09a): over a live chat, made the first
    /// time the chat route shows a session; its theme follows the shell's.
    pub fn status_view(&self) -> Option<Entity<claudius_status::StatusLineView>> {
        self.status_view.clone()
    }

    /// The status line of `at`, while it shows a session.
    pub fn pane_status(
        &self,
        at: PaneId,
        cx: &App,
    ) -> Option<Entity<claudius_status::StatusLineView>> {
        match at {
            PaneId::Main => self.status_view().filter(|_| self.chat_tab().is_some()),
            PaneId::Split => (self.split.status_view.clone())
                .filter(|_| self.split_open() && self.split_chat_tab().is_some()),
            PaneId::Window(id) => self.detached_view(id)?.read(cx).status_view(),
        }
    }

    /// Runs `f` with `at`'s window: `window`, or the pop-out's, which comes
    /// to the front.
    fn in_window_of(
        &mut self,
        at: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let PaneId::Window(id) = at else {
            return f(self, window, cx);
        };
        let mut open = self.detached_chats.values().map(|e| e.window);
        let Some(own) = open.find(|w| w.window_id() == id) else {
            return;
        };
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = own.update(cx, |_, window, cx| {
                window.activate_window();
                let _ = this.update(cx, |s, cx| f(s, window, cx));
            });
        });
    }

    /// The status line's target without a live chat (U09e: the
    /// fixture's); a live chat's is its own.
    pub fn set_status_target(
        &mut self,
        target: Arc<dyn claudius_status::StatusTarget>,
        cx: &mut Context<Self>,
    ) {
        self.status_target = Some(target);
        cx.notify();
    }

    /// The active status target: the live chat's when live, else the
    /// fixture/test target set by [`Self::set_status_target`].
    pub(crate) fn active_status_target(&self) -> Option<Arc<dyn claudius_status::StatusTarget>> {
        match (&self.live_status, &self.status_target) {
            (Some(l), _) => Some(Arc::new(l.clone())),
            (None, Some(t)) => Some(t.clone()),
            (None, None) => None,
        }
    }

    fn sync_status_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme;
        match &self.status_view {
            Some(v) => {
                // The page's parts (U09c).
                let host = crate::status::host(self);
                v.update(cx, |v, cx| {
                    v.set_theme(theme, cx);
                    v.set_host(host, cx);
                })
            }
            None if self.chat_tab().is_some() => {
                let Some(target) = self.active_status_target() else {
                    return;
                };
                let host = crate::status::host(self);
                let shell = cx.entity().downgrade();
                let view = crate::status::view(shell, PaneId::Main, target, theme, host, cx);
                self._subscriptions.push(cx.subscribe_in(
                    &view,
                    window,
                    |this, _, ev, window, cx| this.on_status_event(ev, window, cx),
                ));
                self._subscriptions.push(cx.observe(&view, |this, _, cx| {
                    crate::status::sync_transcripts(this, cx);
                }));
                self.status_view = Some(view);
            }
            None => {}
        }
    }

    /// The rail (U09b): over a live chat, made with the status line.
    pub fn rail_view(&self) -> Option<Entity<claudius_panels::RailPanel>> {
        self.rail_view.clone()
    }

    /// The session header's goal row (U09b), made with the rail.
    pub fn goal_view(&self) -> Option<Entity<claudius_panels::GoalBannerView>> {
        self.goal_view.clone()
    }

    /// The live chat the rail reads (U28a: the output viewer follows it).
    pub(crate) fn live_rail_target(&self) -> Option<Arc<dyn claudius_status::StatusTarget>> {
        self.live_rail
            .clone()
            .map(|r| r as Arc<dyn claudius_status::StatusTarget>)
    }

    /// The rail's `setGoal` calls still waiting, over a live chat.
    pub fn live_rail_waiting(&self) -> Option<usize> {
        self.live_rail.as_ref().map(|r| r.waiting())
    }

    /// The rail's and the goal banner's target without a live chat
    /// (T07b2a: the fixture's, [`crate::rail::FixtureShellRail`]); a live
    /// chat's is its own. Without either they don't mount.
    pub fn set_rail_target(
        &mut self,
        target: Arc<dyn claudius_panels::RailTarget>,
        cx: &mut Context<Self>,
    ) {
        self.rail_target = Some(target);
        if self.live_rail.is_none() {
            self.rail_view = None;
            self.goal_view = None;
            self._rail_subs.clear();
        }
        cx.notify();
    }

    /// [`Self::set_rail_target`] over the fixture: the rail and the goal
    /// row read the shown tab's transcript from the shell's transcripts,
    /// their requests going to the status line's target (set that first;
    /// without one they get no answers).
    pub fn set_fixture_rail(&mut self, cx: &mut Context<Self>) {
        let status = self.status_target.clone().unwrap_or_else(|| {
            claudius_status::FixtureStatus::with_state(None)
                as Arc<dyn claudius_status::StatusTarget>
        });
        let target = crate::rail::FixtureShellRail::new(self.transcripts.clone(), status);
        self.set_rail_target(target, cx);
    }

    /// The rail and the goal banner over the live chat, or over the
    /// fixture's target ([`Self::set_rail_target`]) reading the shown tab,
    /// once the status line is (the card opens its model picker): their
    /// prefs read from the store and written back, "Message" drafting into
    /// the composer; their theme follows the shell's.
    fn sync_rail_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target: Arc<dyn claudius_panels::RailTarget> =
            match (&self.live_rail, &self.rail_target) {
                (Some(live), _) => live.clone(),
                (None, Some(t)) => {
                    t.show(self.chat_tab().as_deref());
                    t.clone()
                }
                (None, None) => return,
            };
        let fixture = self.live_rail.is_none();
        let theme = self.theme;
        let viewport = f32::from(window.viewport_size().width);
        if let Some(r) = &self.rail_view {
            let threshold = self.store.get(RATE_LIMIT_KEY).map(str::to_owned);
            r.update(cx, |r, cx| {
                r.sync_pref(RATE_LIMIT_KEY, threshold, cx);
                r.set_theme(theme, cx);
                r.set_viewport_width(viewport);
            });
            if let Some(g) = &self.goal_view {
                let chat_size = self.chat_size();
                g.update(cx, |g, cx| {
                    g.set_theme(theme, cx);
                    g.set_chat_size(chat_size, cx);
                });
            }
            return;
        }
        let Some(status) = self.status_view.clone() else {
            return;
        };
        let prefs: claudius_panels::rail::Prefs = claudius_panels::rail::pref_keys()
            .into_iter()
            .filter_map(|k| self.store.get(&k).map(|v| (k.clone(), v.to_owned())))
            .collect();
        let hidden = self
            .store
            .get(claudius_panels::goal::GOAL_HIDDEN_KEY)
            .map(str::to_owned);
        let t = target.clone();
        let rail = cx.new(|cx| {
            let mut r = claudius_panels::RailPanel::new(t, Some(status), theme, prefs, cx);
            r.set_message_wired(true, cx);
            r.set_viewport_width(viewport);
            // The fixture's status line reads its rows, not the
            // transcripts the rail reads.
            if fixture {
                r.follow_target(cx);
            }
            r
        });
        let goal =
            cx.new(|cx| claudius_panels::GoalBannerView::new(target, theme, hidden.as_deref(), cx));
        self._rail_subs = vec![
            cx.subscribe_in(&rail, window, |this, _, ev, window, cx| {
                this.on_rail_event(ev, window, cx)
            }),
            cx.subscribe_in(&goal, window, |this, _, ev, window, cx| {
                this.on_rail_event(ev, window, cx)
            }),
        ];
        self.rail_view = Some(rail);
        self.goal_view = Some(goal);
    }

    fn on_rail_event(
        &mut self,
        ev: &claudius_panels::RailEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            // The goal row's × (its `"1"`; a `"0"` would be `removeItem`):
            // the one write path, which the other readers follow.
            claudius_panels::RailEvent::Pref { key, value }
                if key == claudius_panels::goal::GOAL_HIDDEN_KEY =>
            {
                self.set_goal_banner_hidden(
                    claudius_panels::goal::goal_hidden(Some(value.as_str())),
                    cx,
                )
            }
            claudius_panels::RailEvent::Pref { key, value }
                if key == claudius_panels::rail::ACTIVITY_PANEL_COLLAPSED_KEY =>
            {
                self.set_activity_panel_collapsed(value == "1", cx);
            }
            claudius_panels::RailEvent::Pref { key, value } => self.store.set(key, value),
            claudius_panels::RailEvent::Draft(text) => {
                if let Some(c) = self.composer.clone() {
                    c.update(cx, |c, cx| c.inject(text, window, cx));
                }
            }
            // The goal banner's `startGoal` toasts (ChatSurface's
            // `showToast`, the composer's).
            claudius_panels::RailEvent::Toast(text) => {
                if let Some(c) = self.composer.clone() {
                    c.update(cx, |c, cx| c.show_toast(text.clone(), cx));
                }
            }
            // The transcript jump, the output viewer, the context overlay.
            ev => crate::rail_links::on_link(self, ev, window, cx),
        }
    }

    /// Puts the composer under the chat's transcript, over `target` (the
    /// view is made on the next render).
    pub fn set_composer_target(&mut self, target: Arc<dyn ComposerTarget>, cx: &mut Context<Self>) {
        self.composer_target = Some(target);
        self.composer = None;
        self.slash.sub = None;
        self.split.composer = None;
        self.split.composer_sub = None;
        cx.notify();
    }

    /// The calls the live composer still waits on (U07e), over a live
    /// chat.
    pub fn live_composer_waiting(&self) -> Option<usize> {
        self.live_composer.as_ref().map(|c| c.waiting())
    }

    /// The composer, once shown.
    pub fn composer(&self) -> Option<Entity<ComposerView>> {
        self.composer.clone()
    }

    /// Context menu "Start New Chat With …" and Quick Actions (U18c2):
    /// opens a fresh session seeded with `text` via `initialDraftText`
    /// (`createNewSessionWithDraft`).
    pub fn start_new_chat_with_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(ws) = self
            .state
            .route()
            .workspace()
            .map(str::to_owned)
            .or_else(|| self.state.active_workspace().map(|w| w.id.clone()))
        else {
            return;
        };
        self.start_new_chat_in(&ws, text, cx);
    }

    /// [`Self::start_new_chat_with_text`] in `ws`, the main window on its chat.
    pub(crate) fn start_new_chat_in(&mut self, ws: &str, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let ws = ws.to_owned();
        if self.chat_page().as_deref() != Some(ws.as_str()) {
            let ws_nav = ws.clone();
            self.act(cx, move |s| {
                s.navigate(Route::page(&ws_nav, WorkspacePage::Chat { session: None }))
            });
        }
        if let Some(slot) = self.chat.as_ref().filter(|c| c.workspace == ws) {
            slot.chat.start_fresh_with_draft(text);
            return;
        }
        let fut = self.data.create_session_with_draft(&ws, text);
        cx.spawn(async move |this, cx| {
            if let Ok(session) = fut.await {
                this.update(cx, |this, cx| {
                    let effects = this.state.session_created(&ws, &session);
                    this.run(effects, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Context menu "Append Selection to Current Chat" (U18c2): appends
    /// `text` onto the active composer's draft without replacing it.
    pub fn append_to_composer(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() || !self.state.on_chat() {
            return;
        }
        if let Some(c) = self
            .pane(self.focused_pane().into(), cx)
            .and_then(|p| p.composer)
        {
            c.update(cx, |c, cx| c.append(text, window, cx));
        }
    }

    /// Binds the composer to the shown tab (none off the chat route).
    fn sync_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.composer_target.clone() else {
            return;
        };
        let theme = self.theme;
        if self.composer.is_none() {
            let view = cx.new(|cx| ComposerView::new(target, theme, window, cx));
            // `/clear`'s `cleared:<id>` keys in the window's storage (U07k).
            let storage = Arc::new(self.tab_store().clone());
            let probe = crate::composer_host::focus_probe(cx);
            let next = crate::composer_host::next_stop_for_pane(PaneId::Main, cx);
            // The resize handle's pinned height (U21c2l), from the
            // window's `localStorage` as PromptInput's mount reads it.
            let max_height = self
                .store
                .get(claudius_composer::resize::STORAGE_KEY)
                .map(str::to_owned);
            view.update(cx, |v, cx| {
                v.set_session_storage(storage);
                // What its focus frame asks the page (U07f).
                v.set_focus_probe(probe);
                v.set_next_stop(next);
                v.set_stored_max_height(max_height.as_deref(), cx);
            });
            // A slash command's host half (U07d).
            self.slash.sub =
                Some(
                    cx.subscribe_in(&view, window, |this: &mut Shell, _, e, window, cx| {
                        this.on_composer_event(PaneId::Main, e, window, cx)
                    }),
                );
            // What the cards' field probe reads (U08e).
            self.slash.track(&view);
            self.watch_box_focus(&view, crate::split_view::SplitPaneId::Primary, window, cx);
            self.composer = Some(view);
            self.send_prompts_from_the_box(window, cx);
        }
        let composer = self.composer.clone().expect("made above");
        // The chat container's drops (U07c4) and dictation (U07c3).
        crate::composer_host::sync_composer_host(self, &composer, cx);
        let tab = self.chat_tab();
        let host = self.composer_host_facts(PaneId::Main, cx);
        // With no tabs the page draws no box: the next one is a new one
        // (GF396).
        let page = self.chat_page().filter(|ws| {
            !self.state.is_loaded(ws) || self.state.strip(ws).is_none_or(|s| !s.tabs().is_empty())
        });
        let gone = self.take_page_gone();
        let chat_size = self.chat_size();
        composer.update(cx, |v, cx| {
            v.set_theme(theme, cx);
            v.set_chat_size(chat_size, cx);
            v.set_host_facts(host);
            // A page load or a `RootPage` push remounts PromptInput (U07o),
            // as leaving ChatSurface's page does (U07n).
            if gone {
                v.leave_page(window, cx);
            }
            v.set_page(page.as_deref(), window, cx);
            v.set_session(tab.as_deref(), window, cx);
        });
        // A new chat's prompt that got no reply (GF518), once its tab shows.
        let lost = std::mem::take(&mut self.lost_seeds);
        for (session, text) in lost {
            if tab.as_deref() == Some(session.as_str()) {
                composer.update(cx, |c, cx| c.append(&text, window, cx));
            } else {
                self.lost_seeds.push((session, text));
            }
        }
        if tab.is_some() && std::mem::take(&mut self.pick_not_sent) {
            composer.update(cx, |c, cx| {
                c.show_toast(crate::status::PICK_NOT_SENT, cx);
            });
        }
    }

    /// A reopened question's answers go out from the box, as ChatSurface's
    /// `handleSend(text)` (GF184): answers that can't be sent come back to
    /// it, or to their session's draft.
    fn send_prompts_from_the_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.live_composer.clone() else {
            return;
        };
        let mut sends = live.page_sends();
        cx.spawn_in(window, async move |this, cx| {
            while let Some((session, text)) = sends.next().await {
                let taken = this
                    .update_in(cx, |this, window, cx| {
                        this.composer.clone().is_some_and(|c| {
                            c.update(cx, |c, cx| c.send_prompt(&session, &text, window, cx))
                        })
                    })
                    .unwrap_or(false);
                if !taken {
                    live.send_without_box(&session, text);
                }
            }
        })
        .detach();
    }

    /// The mounted chat (the workspace on screen's), if any.
    pub fn live_chat(&self) -> Option<&LiveChat> {
        self.chat.as_ref().map(|c| &c.chat)
    }

    /// The live chat when it is mounted on the chat route's workspace
    /// ([`ShellState::chat_workspace`], the route's: U21p6i8): the chat
    /// the route shows, under its status line, beside its rail and card.
    pub fn shown_live_chat(&self) -> Option<&LiveChat> {
        let ws = self.state.chat_workspace()?;
        self.live_chat().filter(|l| l.workspace_id() == ws.id)
    }

    /// The live chat while it shows `session_id`, awake or not
    /// ([`LiveChat::shown_session`]): `tell` wakes a restored tab,
    /// `on_shown` doesn't.
    pub fn chat_for_session(&self, session_id: &str) -> Option<LiveChat> {
        self.live_chat()
            .filter(|c| c.shown_session().as_deref() == Some(session_id))
            .cloned()
    }

    /// The window's `sessionStorage`, which every chat it mounts shares
    /// (U04f).
    pub fn tab_store(&self) -> &TabStore {
        self.tab.storage()
    }

    /// The `localStorage` the shell writes.
    pub fn store(&self) -> &LocalStore {
        &self.store
    }

    /// The decoded icon of a workspace with an uploaded one.
    pub fn icon_image(&self, workspace: &str) -> Option<Picture> {
        self.icons.get(workspace).and_then(|e| e.image.clone())
    }

    /// The bound session's state for the active tab's dot: the live
    /// chat's (`starting` while it isn't bound to the strip's session
    /// yet), else over the fixture the bound tab's transcript's
    /// ([`Self::fixture_bound_state`]), else the data source's.
    pub fn bound_state(&self, workspace: &str) -> Option<ActiveSessionState> {
        let Some(slot) = self.chat.as_ref().filter(|c| c.workspace == workspace) else {
            return self
                .fixture_bound_state(workspace)
                .or_else(|| self.data.active_session_state(workspace));
        };
        // A resting chat's tab isn't held by the server (U23): its row's
        // dot ("background").
        if slot.chat.is_resting() {
            return None;
        }
        let bound = self.state.strip(workspace).and_then(|s| s.bound());
        Some(bound_tab_state(&slot.chat.state(), bound))
    }

    /// The live chat's session and its title (`session.sessionId`,
    /// `session.sessionTitle`) while it has both: what labels that
    /// session's tab ahead of the session list (ChatSurface.tsx:2358).
    pub fn live_title(&self, workspace: &str) -> Option<(String, String)> {
        let slot = self.chat.as_ref().filter(|c| c.workspace == workspace)?;
        let st = slot.chat.page_state();
        let id = st.session_id.clone()?;
        let title = st.session_title.as_str()?.to_owned();
        Some((id, title))
    }

    /// Over the fixture (no live chat), the bound tab's session and the
    /// title its transcript holds: the fixture's `session.sessionTitle`,
    /// which labels that tab as [`Self::live_title`] labels the chat's
    /// (T07b2c).
    pub fn fixture_title(&self, workspace: &str) -> Option<(String, String)> {
        if self.state.is_live_chat() {
            return None;
        }
        let bound = self.state.strip(workspace)?.bound()?.to_owned();
        let mut title = None;
        self.transcripts.read(&bound, &mut |s| {
            title = s.session_title.as_str().map(str::to_owned);
        });
        Some((bound, title?))
    }

    /// Over the fixture (no live chat), the bound tab's session as its
    /// transcript holds it: what the chat route draws, which the tab's dot
    /// reads as [`Self::bound_state`] reads a live chat's (T07b2f). `None`
    /// for a session the transcripts don't hold (the data source's state,
    /// else its row, as before).
    pub fn fixture_bound_state(&self, workspace: &str) -> Option<ActiveSessionState> {
        if self.state.is_live_chat() {
            return None;
        }
        let bound = self.state.strip(workspace)?.bound()?;
        let mut state = None;
        self.transcripts.read(bound, &mut |s| {
            state = Some(crate::chat::tab_state(s));
        });
        state
    }

    /// The chat's workspace's tabs as the strip draws them
    /// ([`ShellState::chat_workspace`]): the dot of the bound one from
    /// [`Self::bound_state`], the label of the chat's from
    /// [`Self::live_title`] (over the fixture, [`Self::fixture_title`]).
    pub fn tab_views(&self) -> Vec<crate::tabs::TabView> {
        let Some(ws) = self.state.chat_workspace() else {
            return Vec::new();
        };
        let live = self
            .live_title(&ws.id)
            .or_else(|| self.fixture_title(&ws.id));
        let split_id = self.split_session_id();
        let mut views = self.state.tab_views_titled(
            self.bound_state(&ws.id),
            live.as_ref().map(|(id, t)| (id.as_str(), t.as_str())),
            self.now_year,
        );
        if let Some(sid) = split_id.as_deref() {
            for t in &mut views {
                t.split = t.id == sid;
            }
            self.follow_split_tab(sid, &mut views);
        }
        views
    }

    /// The split pane's tab shows the live state and title that pane has
    /// (`splitLive`, ChatSurface.tsx:2990), from its own stream.
    fn follow_split_tab(&self, sid: &str, views: &mut [crate::tabs::TabView]) {
        let Some(tab) = views.iter_mut().find(|t| t.id == sid) else {
            return;
        };
        let (state, title) = match &self.split.chat {
            Some(slot) => {
                let shown = slot.chat.page_state();
                if shown.session_id.as_deref() != Some(sid) {
                    return;
                }
                let state = (!slot.chat.is_resting()).then(|| crate::chat::tab_state(&shown));
                (state, shown.session_title.as_str().map(str::to_owned))
            }
            None => return,
        };
        if let Some(state) = state {
            tab.status = active_tab_status(state);
        }
        let Some(ws) = self.state.chat_workspace().filter(|_| title.is_some()) else {
            return;
        };
        if let (Some(strip), Some(title)) = (self.state.strip(&ws.id), title) {
            let sessions = self.state.sessions(&ws.id);
            let live = Some((sid, title.as_str()));
            tab.label = strip
                .view_titled(sid, sessions, None, live, self.now_year)
                .label;
        }
    }

    /// The state, for tests and the screens.
    pub fn state(&self) -> &ShellState {
        &self.state
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    pub fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    pub fn overflow_open(&self) -> bool {
        self.overflow_open
    }

    /// Leaves the chat's status line and/or session header out (the
    /// screenshots, framed as React's: customize-drawer-closed, whose
    /// overlay covered both, T07b3e; ask-user-question, whose preview has
    /// no session header, T07b2b1). Nothing else changes: the views stay,
    /// still read their session, and come back when shown again.
    pub fn set_chat_chrome_hidden(
        &mut self,
        status_line: bool,
        session_header: bool,
        cx: &mut Context<Self>,
    ) {
        if (self.status_line_hidden, self.session_header_hidden) != (status_line, session_header) {
            self.status_line_hidden = status_line;
            self.session_header_hidden = session_header;
            cx.notify();
        }
    }

    /// The tabs the strip hides behind its overflow menu.
    pub fn hidden_tabs(&self) -> &[String] {
        &self.hidden
    }

    /// The window loads a new document (U04f, U07o, U21p6b4, U21p6b5):
    /// the mounted chat drops so it remounts even on the same route, the
    /// composer remounts on the next frame (`page_gone`), the window tab
    /// renews its page load (`tab.reload()`, `performance.timeOrigin` for
    /// the boot guard), the Workspace settings page stops any save or
    /// delete it left in flight (`workspace_page::document_loaded`), and the
    /// Schedule page mounts anew, reading the new URL's `?job=&run=`
    /// (`schedule::document_loaded`, U15a4).
    ///
    /// Called by the hard navigations in the TS:
    /// - the chat's `location.assign` ("Open anyway", `ChatEffect::AssignUrl`)
    /// - the long-context panel's Restart (`location.reload()`,
    ///   `restart_from_long_context`)
    /// - a finished run's notification (`location.assign`, `Jump::Path`)
    /// - a community toast's `/community` (`location.href = "/community"`,
    ///   `os_notification_clicked`)
    ///
    /// A client-side route change does not call this.
    pub(crate) fn document_load(&mut self, cx: &mut Context<Self>) {
        self.state.begin_document_load();
        self.apply_document_load(cx);
    }

    /// Runs the document-load teardown without advancing the history's
    /// document counter (used both by [`Self::document_load`] and when
    /// Back/Forward traverses across documents, U21p6i7).
    fn apply_document_load(&mut self, cx: &mut Context<Self>) {
        self.chat_left(cx);
        self.workspace_left(cx);
        self.chat = None;
        self.split.teardown_chat();
        self.page_gone();
        self.tab.reload();
        crate::workspace_page::document_loaded(self, cx);
        crate::schedule::document_loaded(self, cx);
    }

    /// Opens a URL as a link would (the redirect rules apply).
    pub fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let effects = self.state.open_url(url);
        self.run(effects, cx);
    }

    /// [`Self::open_url`] for the Git page's links. Its conflict question
    /// opens `/?new=1&prompt=…`: that chat boots a new session and sends it
    /// the prompt. The route carries neither, so the boot is this mount's
    /// only, not Back's or a return's.
    fn open_git_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let effects = self.state.open_url(url);
        if let Route::Workspace {
            id,
            page: WorkspacePage::Chat { .. },
        } = self.state.route()
        {
            self.new_chat = crate::route::new_chat_query(url).map(|q| (id.clone(), q));
        }
        self.run(effects, cx);
    }

    /// Goes to a page.
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        let effects = self.state.navigate(route);
        self.run(effects, cx);
    }

    /// `useTabPlacement().placement`: where the session tabs dock, read
    /// from the store as `readSnapshot` reads `localStorage`.
    pub fn tab_placement(&self) -> crate::tabs::TabPlacement {
        self.store.tab_placement()
    }

    /// `setPlacement(next)`: stored, and every reader (the strip, its
    /// right-click menu, the Settings page's Layout section) follows. The
    /// column hides no tab (it scrolls), so the fit is recomputed.
    pub fn set_tab_placement(
        &mut self,
        placement: crate::tabs::TabPlacement,
        cx: &mut Context<Self>,
    ) {
        self.chrome.tab_menu = None;
        self.overflow_open = false;
        self.store.set_tab_placement(placement);
        self.refit();
        self.sync_settings(cx);
        cx.notify();
    }

    /// Opens or closes the hidden tabs' menu.
    pub fn toggle_overflow(&mut self, cx: &mut Context<Self>) {
        self.overflow_open = !self.overflow_open;
        cx.notify();
    }

    /// Changes the state, then runs the effects it asked for (and closes
    /// the overflow menu, as any click outside it does).
    pub fn update_state(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ShellState) -> Vec<Effect>,
    ) {
        let effects = f(&mut self.state);
        self.overflow_open = false;
        self.run(effects, cx);
    }

    /// History Back (titlebar button and `⌘[`): gives the active Schedule
    /// form a chance to confirm before dropping unsaved edits (`3e05f6df`).
    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.state.can_go_back() && crate::schedule::intercept_back(self, cx) {
            return;
        }
        self.update_state(cx, |s| s.back());
    }

    /// The answer to list read `sent` ([`ShellState::workspaces_read_sent`]):
    /// taken unless a newer one was, which it never replaces (GF195).
    /// Whether the read worked.
    pub(crate) fn workspaces_answered(
        &mut self,
        sent: u64,
        res: anyhow::Result<crate::data::WorkspaceList>,
        cx: &mut Context<Self>,
    ) -> bool {
        let read = res.is_ok();
        self.starting = false;
        if self.state.workspaces_read_lands(sent, read) {
            let effects = match res {
                Ok(list) => {
                    let effects = self.state.workspaces_loaded(list);
                    self.load_icons(cx);
                    effects
                }
                Err(e) => self.state.workspaces_load_failed(e.to_string()),
            };
            self.run(effects, cx);
        }
        read
    }

    fn load_workspaces(&mut self, cx: &mut Context<Self>) {
        let sent = self.state.workspaces_read_sent();
        let fut = self.data.workspaces();
        // An earlier one still out ends here (`load(true)`'s `abort()`).
        self.list_read = Some(cx.spawn(async move |this, cx| {
            let res = fut.await;
            this.update(cx, |this, cx| {
                this.workspaces_answered(sent, res, cx);
                crate::deep_links::flush(this, cx);
            })
            .ok();
        }));
    }

    /// `SideNav`'s `/api/customizations` read: the gated tiles' names.
    fn load_customizations(&mut self, cx: &mut Context<Self>) {
        let fut = self.data.customizations();
        self.customizations_read = Some(cx.spawn(async move |this, cx| {
            let names = match fut.await {
                Ok(Some(names)) => names,
                Ok(None) => return,
                Err(_) => Vec::new(),
            };
            this.update(cx, |this, cx| {
                this.state.set_enabled_customizations(names);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads the uploaded icons not read yet (or re-uploaded: the
    /// workspace's `updatedAt` moved).
    pub(crate) fn load_icons(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(String, String, String)> = self
            .state
            .workspaces()
            .iter()
            .filter_map(|w| match w.icon() {
                WorkspaceIcon::Image { ext } => {
                    Some((w.id.clone(), format!("{ext}:{}", w.updated_at), ext))
                }
                WorkspaceIcon::Letter { .. } => None,
            })
            .collect();
        self.icons
            .retain(|id, _| wanted.iter().any(|(w, _, _)| w == id));
        for (id, key, ext) in wanted {
            if self.icons.get(&id).is_some_and(|e| e.key == key) {
                continue;
            }
            self.icons.insert(
                id.clone(),
                IconEntry {
                    key: key.clone(),
                    image: None,
                },
            );
            let fut = self.data.workspace_icon(&id);
            cx.spawn(async move |this, cx| {
                let image = fut.await.ok().flatten().and_then(|icon| {
                    let format = picture_format(&icon.bytes, &[&icon.content_type, &ext])?;
                    Some(Arc::new(Image::from_bytes(format, icon.bytes)))
                });
                this.update(cx, |this, cx| {
                    let Some(image) = image else {
                        // Not read: the next list asks again (GF150).
                        if this.icons.get(&id).is_some_and(|e| e.key == key) {
                            this.icons.remove(&id);
                        }
                        return;
                    };
                    let image = Picture::open(image, CHIP, cx);
                    if let Some(e) = this.icons.get_mut(&id).filter(|e| e.key == key) {
                        e.image = Some(image);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn load_sessions(&mut self, workspace: String, cx: &mut Context<Self>) {
        // The mounted chat's workspace reads the chat's merged list, as
        // `ChatSurface` reads `session.sessions` (U04e); the others ask the
        // data source. A resting chat has none until it polled.
        let list = self
            .chat
            .as_ref()
            .filter(|c| c.workspace == workspace)
            .map(|c| c.chat.snapshot())
            .filter(|s| s.resting.is_none() || !s.state.sessions.is_empty());
        if let Some(snap) = list {
            let rows = crate::chat::session_rows(&snap.state.sessions);
            self.state.sessions_loaded(&workspace, rows);
            cx.notify();
            return;
        }
        let fut = self.data.sessions(&workspace);
        cx.spawn(async move |this, cx| {
            if let Ok(rows) = fut.await {
                this.update(cx, |this, cx| {
                    this.state.sessions_loaded(&workspace, rows);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// The chat's `refreshSessions()`: an awake one reads its own list
    /// again (the shell follows it, `ShellChange::Sessions`), a resting or
    /// absent one's workspace is asked for.
    pub(crate) fn refresh_chat_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.chat_page() else {
            return;
        };
        match self
            .chat
            .as_ref()
            .filter(|c| c.workspace == ws && !c.chat.is_resting())
        {
            Some(slot) => {
                slot.chat.observe(|s, env| s.refresh_session_list(env));
            }
            None => self.load_sessions(ws, cx),
        }
    }

    fn on_change(&mut self, change: ShellChange, cx: &mut Context<Self>) {
        match change {
            ShellChange::Workspaces => self.load_workspaces(cx),
            ShellChange::Sessions { workspace_id } => self.load_sessions(workspace_id, cx),
            // The shell writes the strip; the chat doesn't re-read it either.
            ShellChange::OpenTabs { .. } => {}
        }
    }

    /// `ChatSurface` unmounted (another page or workspace, a page load):
    /// its overlay, the goal being typed, the rail's form and a reopened
    /// question go with it (GF193, GF194, GF196, GF221), and so do the tab
    /// menu, the notifications drawer, a command's output viewer, the
    /// feedback strip and the limits read for it (GF197, GF397).
    fn chat_left(&mut self, cx: &mut Context<Self>) {
        self.drop_chat_overlay(cx);
        self.chrome.tab_menu = None;
        // The strip mounts anew, and shows its active tab (GF478).
        self.chrome.tab_scroll.manual_scroll = false;
        if let Some(center) = self.notification_center() {
            center.update(cx, |c, cx| c.close(cx));
        }
        self.bash_viewer = Default::default();
        self.surface_banners.drop_feedback();
        for at in [PaneId::Main, PaneId::Split] {
            self.limits.drop_pane(at);
        }
        // The split pane goes too: back on the page the main pane is the
        // active one, and a chat that never started isn't asked for again
        // (GF395, GF525).
        self.split.page_left();
        if let Some(goal) = self.goal_view.clone() {
            goal.update(cx, |g, cx| g.leave(cx));
        }
        if let Some(rail) = self.rail_view.clone() {
            rail.update(cx, |r, cx| r.leave(cx));
        }
        for (_, prompts) in &self.prompts {
            prompts.overlays.update(cx, |o, cx| o.leave(cx));
        }
    }

    /// The window went to another workspace, or loads a new document: the
    /// TS's `select` loads one (useWorkspaces.ts). What its modules and the
    /// layout hold goes: the dismissed "Auto memory" warnings (GF222) and
    /// the workspace menu (GF417).
    fn workspace_left(&mut self, cx: &mut Context<Self>) {
        self.notices.memory.loaded();
        self.close_workspace_menu(cx);
        if let Some(screen) = self.sessions_screen() {
            screen.clone().update(cx, |s, _| s.document_loaded());
        }
    }

    /// `GET /api/sessions/open-tabs`, once the saves already sent for the
    /// workspace are done: read before them, it would bring back what they
    /// change.
    fn read_open_tabs(&self, id: &str) -> crate::data::DataFuture<crate::data::OpenTabs> {
        let Some(saves) = self.tab_saves_out(id) else {
            return self.data.open_tabs(id);
        };
        let (data, id) = (self.data.clone(), id.to_owned());
        Box::pin(async move {
            let _ = saves.await;
            data.open_tabs(&id).await
        })
    }

    /// The last save of the workspace's strip, while it isn't done.
    fn tab_saves_out(&self, id: &str) -> Option<TabSaves> {
        let saves = self.tab_saves.get(id)?;
        saves
            .clone()
            .now_or_never()
            .is_none()
            .then(|| saves.clone())
    }

    /// A save of a workspace's strip failed: it is sent again in a while,
    /// as the strip is by then, later each time (GF976).
    fn retry_tab_save(&mut self, id: String, cx: &mut Context<Self>) {
        let failed = self.tab_retries.remove(&id).map_or(0, |(n, _)| n);
        let wait = TAB_RETRY.saturating_mul(1 << failed.min(4));
        let timer = cx.background_executor().timer(wait);
        let ws = id.clone();
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                let effects = this.state.save_tabs_again(&ws);
                this.run(effects, cx);
            })
            .ok();
        });
        self.tab_retries.insert(id, (failed + 1, task));
    }

    /// Runs what the state asked for.
    pub(crate) fn run(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::SelectWorkspace(id) => {
                    let fut = self.data.select_workspace(&id);
                    cx.background_spawn(async move {
                        let _ = fut.await;
                    })
                    .detach();
                }
                Effect::LoadWorkspace(id) => {
                    let tabs = self.read_open_tabs(&id);
                    let sessions = self.data.sessions(&id);
                    cx.spawn(async move |this, cx| {
                        let (tabs, sessions) = futures::join!(tabs, sessions);
                        this.update(cx, |this, cx| {
                            let sessions =
                                sessions.unwrap_or_else(|_| this.state.sessions(&id).to_vec());
                            let effects = match tabs {
                                Ok(tabs) => this.state.workspace_loaded(&id, tabs, sessions),
                                Err(_) => this.state.workspace_loaded_without_tabs(&id, sessions),
                            };
                            this.run(effects, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Effect::LoadSessions(id) => self.load_sessions(id, cx),
                Effect::ReloadWorkspaces => self.load_workspaces(cx),
                Effect::RereadTabs(id) => {
                    let tabs = self.read_open_tabs(&id);
                    cx.spawn(async move |this, cx| {
                        let tabs = tabs.await.ok();
                        this.update(cx, |this, cx| {
                            let effects = this.state.tabs_reread(&id, tabs);
                            this.run(effects, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Effect::PersistTabs(id, body) => {
                    let width = body.tabs.is_none();
                    let put = match self.tab_saves_out(&id) {
                        None => self.data.put_open_tabs(&id, body),
                        Some(saves) => {
                            let (data, id) = (self.data.clone(), id.clone());
                            Box::pin(async move {
                                let _ = saves.await;
                                data.put_open_tabs(&id, body).await
                            })
                        }
                    };
                    let (done, wait) = futures::channel::oneshot::channel::<()>();
                    let wait = wait.shared();
                    self.tab_saves.insert(id.clone(), wait.clone());
                    let landed = cx.background_spawn(async move {
                        let landed = put.await.is_ok();
                        let _ = done.send(());
                        landed
                    });
                    cx.spawn(async move |this, cx| {
                        let landed = landed.await;
                        this.update(cx, |this, cx| {
                            let last = this.tab_saves.get(&id).is_some_and(|s| s.ptr_eq(&wait));
                            let unsaved = this.state.tabs_saved(&id, width, landed, last);
                            if !unsaved {
                                this.tab_retries.remove(&id);
                            } else if last {
                                this.retry_tab_save(id, cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Effect::CreateSession(id)
                    if self.chat.as_ref().is_some_and(|c| c.workspace == id) =>
                {
                    // "+" on a live chat: `session.createNewSession()`; the
                    // strip follows what it binds.
                    if let Some(slot) = &self.chat {
                        slot.chat.start_fresh();
                    }
                }
                Effect::CreateSession(id) if self.emptied.as_ref() == Some(&id) => {
                    // The page mounts on a new chat ([`Self::sync_chat`]).
                    self.new_chat = Some((id, "new=1".into()));
                }
                Effect::CreateSession(id) => {
                    let fut = self.data.create_session(&id);
                    cx.spawn(async move |this, cx| {
                        if let Ok(session) = fut.await {
                            this.update(cx, |this, cx| {
                                let effects = this.state.session_created(&id, &session);
                                this.run(effects, cx);
                            })
                            .ok();
                        }
                    })
                    .detach();
                }
                Effect::ConfirmCloseAll { workspace, message } => {
                    let strip = self.state.strip(&workspace);
                    let tabs = strip.map(|s| s.closable()).unwrap_or_default();
                    self.confirm = Some(Confirm {
                        message,
                        yes: OnYes::CloseAll(workspace, tabs),
                    });
                }
                Effect::CheckWorkspace { id, ask } => {
                    let fut = self.data.workspace_status(&id);
                    cx.spawn(async move |this, cx| {
                        // An error is no answer (the guard's `catch`).
                        let status = fut.await.ok();
                        this.update(cx, |this, cx| {
                            let effects = this.state.workspace_checked(ask, status);
                            this.run(effects, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Effect::DocumentLoad => self.apply_document_load(cx),
                Effect::ShowSession(id) => {
                    // One in a window of its own stays there.
                    if self.split_session_id().as_ref() == Some(&id) {
                        self.focus_pane(crate::split_view::SplitPaneId::Split, cx);
                    } else if !self.detached_chats.contains(&id) {
                        self.update_state(cx, |s| s.select_tab(&id));
                    }
                }
            }
        }
        let chat = self.chat_page();
        if chat != self.chat_shown {
            self.chat_shown = chat;
            self.chat_left(cx);
        }
        // A page outside any keeps the last one's document.
        let workspace = self.state.route().workspace();
        if workspace.is_some() && workspace != self.workspace_shown.as_deref() {
            self.workspace_shown = workspace.map(str::to_owned);
            self.workspace_left(cx);
        }
        crate::sessions::view::sync(self, cx);
        self.sync_git(cx);
        self.sync_settings(cx);
        self.sync_chat(cx);
        self.sync_split_chat(cx);
        self.persist_ui();
        cx.notify();
    }

    /// Adds the Git page over `data` (its route draws a placeholder
    /// without it); its links go through [`Shell::open_url`].
    /// Adds the Settings page over `data`, reading `cwd`'s settings until
    /// the workspaces arrive; then it follows the active workspace (U29).
    pub fn set_settings_data(
        &mut self,
        data: Arc<dyn claudius_settings::SettingsData>,
        cwd: String,
        cx: &mut Context<Self>,
    ) {
        let screen = crate::settings::new_screen(data, cwd, cx);
        self.settings_subscription = Some(cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &crate::settings::SettingsEvent, cx| match ev {
                crate::settings::SettingsEvent::Theme(theme) => {
                    this.keep_appearance(Appearance::Fixed(*theme));
                    this.show_theme(*theme, cx);
                }
                crate::settings::SettingsEvent::ChatSize { col, text } => {
                    for (key, value) in [(CHAT_COL_KEY, col), (CHAT_TEXT_KEY, text)] {
                        match value {
                            Some(v) => this.store.set(key, &v.to_string()),
                            None => this.store.remove(key),
                        }
                    }
                    this.sync_settings(cx);
                    cx.notify();
                }
                // `setColRem` and `setTextPx` each write their own key
                // (chat-size.ts; GF110).
                crate::settings::SettingsEvent::ChatCol(rem) => {
                    this.store.set(CHAT_COL_KEY, &rem.to_string());
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::ChatText(px) => {
                    this.store.set(CHAT_TEXT_KEY, &px.to_string());
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::ChatColFull(on) => {
                    if *on {
                        this.store.set(CHAT_COL_KEY, CHAT_COL_FULL);
                    } else {
                        this.store.remove(CHAT_COL_KEY);
                    }
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::RateLimitPct(pct) => {
                    this.store.set(RATE_LIMIT_KEY, &pct.to_string());
                    this.sync_detached_rate_limits(cx);
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::ContextPct(pct) => {
                    this.store
                        .set("claudius.contextWarningPct", &pct.to_string());
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::ResumeSummary(shown) => {
                    this.store.set(
                        crate::chat_banners::RESUME_SUMMARY_KEY,
                        if *shown { "true" } else { "false" },
                    );
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::GoalBanner(shown) => {
                    // `setHidden(!e.target.checked)` (GoalBannerSection.tsx:36),
                    // which the mounted goal row re-reads.
                    this.set_goal_banner_hidden(!*shown, cx);
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::Acked(v) => this.keep_acked_folders(v),
                crate::settings::SettingsEvent::TabPlacement(placement) => {
                    this.set_tab_placement(*placement, cx);
                }
                crate::settings::SettingsEvent::ActivityPanelShown(shown) => {
                    this.set_activity_panel_collapsed(!*shown, cx);
                }
                crate::settings::SettingsEvent::LinkTarget(target) => {
                    this.store.set(crate::link_target::STORAGE_KEY, target);
                    crate::link_target::set_from_raw(target, cx);
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::Editor(id) => {
                    this.store.set("claudius.editor", id);
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::ShowPreviews(on) => {
                    this.store
                        .set("claudius.showPreviews", if *on { "true" } else { "false" });
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::Shortcut(edit) => {
                    // `useShortcutRegistry`'s mutations: read the stored
                    // overrides, change them, write them back (an empty set
                    // removes the key), and rebind the keymap live.
                    let mut overrides =
                        shortcuts::Overrides::parse(this.store.get(shortcuts::STORAGE_KEY));
                    overrides.edit(*edit);
                    match overrides.to_storage() {
                        Some(text) => this.store.set(shortcuts::STORAGE_KEY, &text),
                        None => this.store.remove(shortcuts::STORAGE_KEY),
                    }
                    shortcuts::apply(overrides, cx);
                    this.sync_settings(cx);
                    cx.notify();
                }
                crate::settings::SettingsEvent::Navigate(url) => this.open_url(url, cx),
                crate::settings::SettingsEvent::OpenFilePermissions => {
                    this.open_file_permissions(cx)
                }
            },
        ));
        self.observe_settings_for_pills(&screen, cx);
        self.settings = Some(screen);
        self.sync_settings(cx);
        cx.notify();
    }

    /// Whether Toggle Sidebar (⌘B, `nav.toggleSidebar`) has the left
    /// navigation rail hidden (`useSidebarHidden.ts`), on every page.
    pub fn sidebar_hidden(&self) -> bool {
        self.store.sidebar_hidden()
    }

    /// ⌘B / View → Toggle Sidebar (`toggleSidebar()`): hides or shows the
    /// left navigation rail, remembered in the store. The workspace rail,
    /// the title bar and the rail's shortcuts stay.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let hidden = !self.store.sidebar_hidden();
        self.store.set_sidebar_hidden(hidden);
        cx.notify();
    }

    /// Whether the right-hand Activity panel is collapsed to its slim stripe
    /// (`useActivityPanelCollapsed.ts`).
    pub fn activity_panel_collapsed(&self) -> bool {
        self.store.activity_panel_collapsed()
    }

    /// Collapse or expand the Activity panel, persisting in `LocalStore` and
    /// keeping the mounted rail and Settings > Layout in sync.
    pub fn set_activity_panel_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.store.set_activity_panel_collapsed(collapsed);
        if let Some(rail) = self.rail_view() {
            rail.update(cx, |r, cx| r.set_collapsed(collapsed, cx));
        }
        for window in self.detached_chats.values().map(|e| e.window) {
            self.tell_pop_out(window, cx);
        }
        self.sync_settings(cx);
        cx.notify();
    }

    /// Whether Settings → Chat size is set to Full (`claudius.chatColRem == "full"`).
    pub fn chat_col_full(&self) -> bool {
        self.store.get(CHAT_COL_KEY) == Some(CHAT_COL_FULL)
    }

    /// Settings → Chat size as the Settings page shows it: the column in
    /// rem and the text in px, each `None` while automatic (or `col` `None`
    /// while Full) ([`Self::chat_size`]).
    fn stored_chat_size(&self) -> (Option<f32>, Option<f32>) {
        let size = claudius_theme::chat::read_chat_size(&mut StoreHost(&self.store));
        (
            if self.chat_col_full() {
                None
            } else {
                size.col_rem.map(|v| v as f32)
            },
            size.text_px.map(|v| v as f32),
        )
    }

    /// Settings → Chat size as the chat reads it (`--chat-col` /
    /// `--chat-text`): the transcript's rows, the plan previews, the
    /// composer, and the goal and cap-breach banners' column (U21c2).
    ///
    /// The store is read as `readSnapshot` reads `localStorage`
    /// (`lib/client/chat-size.ts`, [`claudius_theme::chat::read_chat_size`]):
    /// `"full"` fills the pane (`col_full`, laid out at
    /// [`claudius_theme::chat::CHAT_COL_FULL_REM`]), `""` and a missing key
    /// are automatic, anything else goes through `Number()` (so `" "` is 0
    /// and `"0x14"` is 20), a non-finite result is automatic, and the rest
    /// is clamped to `CHAT_SIZE_BOUNDS`.
    pub(crate) fn chat_size(&self) -> claudius_theme::chat::ChatSize {
        claudius_theme::chat::read_chat_size(&mut StoreHost(&self.store))
    }

    /// The Settings page follows the shell's theme.
    pub(crate) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(screen) = self.settings.clone() else {
            return;
        };
        let theme = self.theme;
        let previews = self.store.get("claudius.showPreviews") != Some("false");
        let goal_banner_shown = self.store.get("claudius.goalBannerHidden") != Some("1");
        let tab_placement = self.store.tab_placement();
        let activity_panel_shown = !self.store.activity_panel_collapsed();
        let (chat_col, chat_text) = self.stored_chat_size();
        let chat_col_full = self.chat_col_full();
        let rate_limit_pct = self
            .store
            .get(RATE_LIMIT_KEY)
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .map_or(50, crate::settings::clamp_context_pct);
        let context_pct = self
            .store
            .get("claudius.contextWarningPct")
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .map_or(90, crate::settings::clamp_context_pct);
        let resume_summary_shown = crate::chat_banners::resume_summary_enabled(
            self.store.get(crate::chat_banners::RESUME_SUMMARY_KEY),
        );
        let link_target = crate::link_target::LinkTarget::from_stored(
            self.store.get(crate::link_target::STORAGE_KEY),
        )
        .as_str()
        .to_owned();
        let editor = self
            .store
            .get("claudius.editor")
            .filter(|id| crate::settings::EDITOR_IDS.contains(id))
            .unwrap_or("vscode")
            .to_owned();
        let current = match self.appearance {
            Appearance::Fixed(t) => Some(t),
            Appearance::System => None,
        };
        let overrides = shortcuts::active(cx).clone();
        // U29: the page reads the active workspace (`useActiveCwd()`):
        // nothing new until the workspaces arrive, then its root (`""`
        // without one, which the routes read as the first trusted root).
        let cwd = self.state.is_listed().then(|| {
            self.state
                .active_workspace()
                .map(|w| w.root_path.clone())
                .unwrap_or_default()
        });
        // U29c: the page re-probes `/api/models` each time it's shown.
        let shown = matches!(self.state.route(), Route::Settings);
        // U30: `#self-update` (where `/updater` goes) scrolls to the card.
        let hash = self.state.hash().filter(|_| shown).map(str::to_owned);
        let (folders, acked) = (self.workspaces_data(), self.acked_folders());
        screen.update(cx, |s, cx| {
            s.set_folders(folders, acked);
            if let Some(cwd) = cwd {
                s.set_cwd(cwd, cx);
            }
            s.set_shown(shown, cx);
            s.sync_hash(hash.as_deref(), cx);
            s.set_shortcut_overrides(overrides, cx);
            s.set_theme(theme, cx);
            s.set_current_theme(current, cx);
            s.set_show_previews(previews, cx);
            s.set_editor(editor.clone(), cx);
            s.set_link_target(link_target.clone(), cx);
            s.set_goal_banner_shown(goal_banner_shown, cx);
            s.set_tab_placement(tab_placement, cx);
            s.set_activity_panel_shown(activity_panel_shown, cx);
            s.set_resume_summary_shown(resume_summary_shown, cx);
            s.set_context_pct(context_pct, cx);
            s.set_rate_limit_pct(rate_limit_pct, cx);
            s.set_chat_size(chat_col, chat_text, cx);
            s.set_chat_col_full(chat_col_full, cx);
        });
    }

    pub fn set_git_data(
        &mut self,
        data: Arc<dyn claudius_git::data::GitData>,
        cx: &mut Context<Self>,
    ) {
        let screen = cx.new(|cx| claudius_git::view::GitScreen::new(data, cx));
        // The page's toggles from localStorage (U12f): read here, written
        // back through `GitEvent::Store`.
        let store = &self.store;
        screen.update(cx, |s, _| s.load_prefs(|k| store.get(k).map(str::to_owned)));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &claudius_git::view::GitEvent, cx| match ev {
                claudius_git::view::GitEvent::Navigate(url) => this.open_git_url(url, cx),
                claudius_git::view::GitEvent::Store { key, value } => this.store.set(key, value),
                _ => {}
            },
        );
        self._subscriptions.push(sub);
        self.git = Some(screen);
        self.sync_git(cx);
        self.sync_settings(cx);
    }

    /// The Settings page, when the shell has one.
    pub fn settings_screen(&self) -> Option<&Entity<crate::settings::SettingsScreen>> {
        self.settings.as_ref()
    }

    /// The Git page, when the shell has one.
    pub fn git_screen(&self) -> Option<&Entity<claudius_git::view::GitScreen>> {
        self.git.as_ref()
    }

    /// After every state change: the Git page follows the route (mounted on
    /// `/<ws>/git`, unmounted elsewhere), as the sessions browser does. It
    /// scopes to the route's workspace, never `activeId` (`routeWorkspace`,
    /// git/page.tsx:116-123, U21p6b11): on a workspace the list dropped
    /// that the guard keeps, none, so "No active workspace." shows and no
    /// git request goes to the store's other workspace.
    fn sync_git(&mut self, cx: &mut Context<Self>) {
        let Some(screen) = self.git.clone() else {
            return;
        };
        let state = &self.state;
        let scope =
            match state.route() {
                Route::Workspace {
                    page: WorkspacePage::Git,
                    ..
                } => state.page_workspace().and_then(|p| p.listed()).map(|w| {
                    claudius_git::page::Scope {
                        id: w.id.clone(),
                        name: w.display_name(),
                        root_path: w.root_path.clone(),
                        commit_prefix: w
                            .extra
                            .get("commitPrefix")
                            .and_then(claudius_git::types::CommitPrefixConfig::from_value),
                    }
                }),
                _ => None,
            };
        let theme = self.theme;
        screen.update(cx, |s, cx| s.sync(scope, theme, cx));
    }

    /// Off, focus, zen (`useFocusMode`'s `cycle`).
    pub(crate) fn cycle_focus(&mut self, cx: &mut Context<Self>) {
        self.state.cycle_focus();
        self.persist_ui();
        cx.notify();
    }

    /// Focus mode and the route memory into the store (`useFocusMode`'s
    /// write, `WorkspaceSwitcher`'s `setLastPath(activeId, pathname)`,
    /// WorkspaceSwitcher.tsx:160-163). No `WorkspaceSwitcher` is mounted
    /// while the guard asks about the route's workspace (U21p6i3). The
    /// path goes under `activeId`: the route's workspace while the list
    /// holds it, else the active one, so a kept, deleted workspace's page
    /// is remembered as the active workspace's, whose tile then opens it
    /// (U21p6b7).
    pub(crate) fn persist_ui(&mut self) {
        self.store.set_focus(self.state.focus());
        if !self.state.route().is_git_file()
            && let Some(id) = self
                .state
                .page_workspace()
                .and_then(|p| p.active)
                .map(|w| w.id.clone())
        {
            let route = self.state.route().clone();
            self.store.set_last_path(&id, &route.pathname());
            if let Route::Workspace { id: at, page } = route
                && at != id
            {
                self.state.remember_page(&id, page);
            }
        }
    }

    /// Mounts, unmounts or switches the live chat to match the route and
    /// the strip (see the module docs).
    fn sync_chat(&mut self, cx: &mut Context<Self>) {
        if !self.state.is_live_chat() {
            return;
        }
        // Nothing mounts while the guard asks about the route's workspace
        // (U21p6i3): a deleted workspace's chat would boot a session.
        let want = match self.state.route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } if self.state.is_loaded(id) && !self.state.is_checking_workspace() => {
                Some(id.clone())
            }
            _ => None,
        };
        // Its only session has a window of its own: nothing mounts there.
        let still = |ws: &String| {
            want.as_ref() == Some(ws)
                && self.new_chat.is_none()
                && self.state.strip(ws).is_none_or(|s| s.tabs().is_empty())
        };
        self.emptied = self.emptied.take().filter(still);
        let want = want.filter(|_| self.emptied.is_none());
        // Another workspace's page is a page load (U04f).
        self.tab.visit(match self.state.route() {
            Route::Workspace { id, .. } => Some(id.as_str()),
            _ => None,
        });
        if self.chat.as_ref().map(|c| &c.workspace) != want.as_ref() {
            self.chat = None;
            if let Some(ws) = want {
                self.mount_chat(&ws, cx);
            }
        }
        // Used, or left before its chat came up: a later visit is no new chat.
        let left = |(ws, _): &(String, String)| {
            !matches!(self.state.route(), Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } if id == ws)
        };
        if self.chat.is_some() || self.new_chat.as_ref().is_some_and(left) {
            self.new_chat = None;
        }
        if let Some(l) = &self.live_transcripts {
            l.set_chat(self.chat.as_ref().map(|c| c.chat.clone()));
        }
        if let Some(l) = &self.live_status {
            l.set_chat(self.chat.as_ref().map(|c| c.chat.clone()));
        }
        let Some(ws) = self.chat.as_ref().map(|c| c.workspace.clone()) else {
            return;
        };
        // The active tab: a closed one stays bound, and nothing goes to it.
        let (active, picks) = self
            .state
            .strip(&ws)
            .map_or((None, 0), |s| (s.active().map(str::to_owned), s.picks()));
        let switched = self.chat.as_mut().and_then(|slot| {
            let again = slot
                .sync
                .on_pick(picks, active.as_deref(), &slot.chat.snapshot());
            slot.sync.on_strip(active.as_deref()).or(again)
        });
        let Some(id) = switched else {
            return;
        };
        let held = self.is_handed_over(&id, cx)
            || self.owned_elsewhere.contains(&id)
            || self.is_session_held(&ws, &id);
        let Some(slot) = self.chat.as_mut() else {
            return;
        };
        if !held {
            // A tab the server doesn't hold rests — whether the chat was
            // already resting (U23) or awake on another tab (U23c).
            if !slot.chat.is_resting() {
                let sessions = slot.chat.state().sessions.clone();
                if !sessions.is_empty() {
                    let rows = crate::chat::session_rows(&sessions);
                    self.state.sessions_loaded(&ws, rows);
                }
            }
            let seq = slot.chat.rest_on(&id);
            slot.sync.switching(seq);
            if matches!(
                self.state.route(),
                Route::Workspace {
                    id: route_ws,
                    page: WorkspacePage::Chat { session: Some(_) },
                } if route_ws == &ws
            ) {
                let _ = self.state.replace_location(&format!("/{ws}"));
            }
            return;
        }
        let seq = slot.chat.switch_to(&id);
        slot.sync.switching(seq);
    }

    /// Whether the server currently holds `id` live in `workspace`: prefers
    /// the awake chat's merged list when populated (fresher than the async
    /// `ShellChange::Sessions` copy), falling back to [`ShellState`].
    fn is_session_held(&self, workspace: &str, id: &str) -> bool {
        if let Some(slot) = self
            .chat
            .as_ref()
            .filter(|c| c.workspace == workspace && !c.chat.is_resting())
        {
            let st = slot.chat.state();
            if st.session_id.as_deref() == Some(id) {
                return true;
            }
            if !st.sessions.is_empty() {
                return crate::chat::session_rows(&st.sessions)
                    .iter()
                    .any(|s| s.id == id && s.status.is_some());
            }
        }
        self.state.is_session_held(workspace, id)
    }

    /// Whether a pop-out has just handed `id` back: it comes awake.
    fn is_handed_over(&self, id: &str, cx: &Context<Self>) -> bool {
        self.claim.as_ref().is_some_and(|c| c.holds(id, cx))
    }

    /// The chat just mounted resting on `id`: awake if a pop-out had it.
    fn wake_handed_over(&mut self, id: &str, cx: &Context<Self>) {
        if self.is_handed_over(id, cx)
            && let Some(slot) = self.chat.as_mut()
        {
            let seq = slot.chat.switch_to(id);
            slot.sync.switching(seq);
        }
    }

    fn mount_chat(&mut self, ws: &str, cx: &mut Context<Self>) {
        let route = self.state.route();
        // The Git page's new chat boots its own session over any tab.
        let mut new_chat = self.new_chat.take().filter(|(at, _)| at == ws);
        // No tab, and a pop-out has a session here: the boot could pick that
        // one (GF329).
        let bare = matches!(
            route,
            Route::Workspace {
                page: WorkspacePage::Chat { session: None },
                ..
            }
        ) && self.state.strip(ws).is_some_and(|s| s.tabs().is_empty());
        if bare && self.detached_chats.values().any(|e| e.workspace_id == ws) {
            new_chat.get_or_insert_with(|| (ws.to_owned(), "new=1".to_owned()));
        }
        // A session a pop-out just handed back is named: the boot would read
        // the saved tabs, and the save with it may still be on its way.
        // So is one another process has, unless the URL names one: the boot
        // asks for it again (GF385).
        let route_names = match route {
            Route::Workspace {
                page: WorkspacePage::Chat { session },
                ..
            } => session.as_deref(),
            _ => None,
        };
        let handed_over = self.state.strip(ws).and_then(|s| s.active()).filter(|id| {
            self.is_handed_over(id, cx)
                || (route_names.is_none() && self.owned_elsewhere.contains(*id))
        });
        let href = match (&new_chat, handed_over) {
            (Some((_, query)), _) => format!("{PAGE_ORIGIN}{}?{query}", route.pathname()),
            (None, Some(id)) => format!("{PAGE_ORIGIN}{}?session={id}", route.pathname()),
            (None, None) => format!("{PAGE_ORIGIN}{}", route.path()),
        };
        let page = self.tab.page(claudius_core::now_ms() as f64);
        // A restored tab the server doesn't hold rests (U23).
        let rest = match new_chat {
            Some(_) => None,
            None => self
                .state
                .restored_tab(ws)
                .filter(|id| !self.owned_elsewhere.contains(id)),
        };
        let opened = match &rest {
            Some(id) => self
                .data
                .open_resting_chat(ws, &href, &route.pathname(), page, id),
            None => self.data.open_chat_on(ws, &href, &route.pathname(), page),
        };
        let Some(ChatPage { chat, mut ui }) = opened else {
            return;
        };
        if self.window_hidden {
            chat.set_hidden(true);
        }
        self.away_recap.mount(self.window_hidden);
        let mut changes = chat.changes();
        let workspace = ws.to_owned();
        let task = cx.spawn(async move |this, cx| {
            loop {
                let next = {
                    let changed = Box::pin(changes.changed());
                    match futures::future::select(changed, ui.next()).await {
                        futures::future::Either::Left((Ok(()), _)) => None,
                        futures::future::Either::Right((Some(e), _)) => Some(e),
                        _ => break,
                    }
                };
                if this
                    .update(cx, |this, cx| this.on_chat(&workspace, next, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // The strip's bound tab is where the chat's boot lands anyway (the
        // route persisted it); the chat binds on its own. A resting chat's
        // tab is bound here (its boot waits for the user).
        let resting = rest.filter(|_| chat.is_resting());
        let synced = resting.clone().or_else(|| {
            self.state
                .strip(ws)
                .and_then(|s| s.active())
                .map(str::to_owned)
        });
        self.state.chat_mounted(ws);
        self.chat = Some(ChatSlot {
            workspace: ws.to_owned(),
            chat,
            sync: ChatSync::new(synced),
            _task: task,
        });
        if let Some(id) = resting {
            self.wake_handed_over(&id, cx);
            let effects = self.state.chat_bound(ws, &id);
            self.run(effects, cx);
        }
    }

    /// The live chat changed (`None`) or asked the page for something.
    fn on_chat(&mut self, ws: &str, effect: Option<ChatEffect>, cx: &mut Context<Self>) {
        let Some(slot) = self.chat.as_mut().filter(|c| c.workspace == ws) else {
            return;
        };
        match effect {
            None => {
                let snap = slot.chat.snapshot();
                // At rest the machine has none, and nothing new is known.
                if let Some(id) = snap.state.session_id.clone() {
                    if snap.state.is_owned_elsewhere() {
                        self.owned_elsewhere.insert(id);
                    } else {
                        self.owned_elsewhere.remove(&id);
                    }
                }
                if let Some(id) = slot.sync.on_snapshot(&snap) {
                    let effects = self.state.chat_bound(ws, &id);
                    self.run(effects, cx);
                }
                if let Some(l) = &self.live_transcripts {
                    l.changed();
                }
                if let Some(l) = &self.live_status {
                    l.changed();
                }
                // Now, not on the next frame: a covered window gets none.
                crate::limits::follow(self, PaneId::Main, cx);
                if let Some(slot) = &self.chat {
                    Claim::check(&mut self.claim, &slot.chat, cx);
                }
                cx.notify();
            }
            Some(ChatEffect::ReplaceUrl { url }) => {
                let on_chat = !slot.chat.is_resting()
                    && matches!(
                        self.state.route(),
                        Route::Workspace { id, page: WorkspacePage::Chat { .. } } if id == ws
                    );
                if on_chat && let Some(path) = url.strip_prefix(PAGE_ORIGIN) {
                    let effects = self.state.replace_location(path);
                    self.run(effects, cx);
                }
            }
            Some(ChatEffect::AssignUrl { url }) => {
                // A page load: the chat mounts again at the new URL, on a
                // new page of the window (U04f), and so does the composer
                // (U07o); what the Workspace page left stops (U21p6b4, U21p6b5).
                if let Some(path) = url.strip_prefix(PAGE_ORIGIN) {
                    self.document_load(cx);
                    let effects = self.state.open_url(path);
                    self.run(effects, cx);
                }
            }
            // Only of a call nobody waits on (GF178): the banners'.
            Some(e @ ChatEffect::ActionResolved { .. }) => {
                crate::chat_surface_banners::on_action_resolved(self, PaneId::Main, &e, cx);
            }
            Some(ChatEffect::SeedElsewhere { session }) => {
                let effects = self.state.add_tab_in(ws, &session);
                self.run(effects, cx);
            }
            Some(ChatEffect::SeedLost { session, text }) => {
                self.lost_seeds.push((session, text));
                cx.notify();
            }
            Some(ChatEffect::ConsoleWarn { text }) => eprintln!("[chat] {text}"),
            Some(ChatEffect::BadPayload { error }) => {
                eprintln!("[chat] bad SSE payload: {}: {}", error.name, error.message)
            }
            Some(ChatEffect::UnhandledRejection { error }) => {
                eprintln!("[chat] unhandled rejection: {error}")
            }
            Some(_) => {}
        }
    }

    /// The user is back (`onMaybeRefresh`, useWorkspaces.ts): the workspace
    /// list again, once for a window that shows and gets the focus together.
    fn returned(&mut self, by: Return, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some((last, at)) = self.last_return.take()
            && last != by
            && now.duration_since(at) < RETURN_PAIR
        {
            return;
        }
        self.last_return = Some((by, now));
        self.load_workspaces(cx);
    }

    /// The window was hidden or shown (`document.hidden`).
    fn set_window_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.window_hidden == hidden {
            return;
        }
        self.window_hidden = hidden;
        if let Some(slot) = &self.chat {
            slot.chat.set_hidden(hidden);
        }
        if let Some(slot) = &self.split.chat {
            slot.chat.set_hidden(hidden);
        }
        self.sync_prompt_visibility(cx);
        self.away_recap_visibility(hidden, cx);
        crate::notifications::sync(self, cx);
        if !hidden && !self.starting {
            self.returned(Return::Seen, cx);
            if !self.window_active {
                crate::notifications::seen_inactive(self, cx);
            }
        }
        cx.notify();
    }

    /// An `alert()` of a page that was left: after the question that is open.
    pub(crate) fn alert(&mut self, message: String, cx: &mut Context<Self>) {
        if self.confirm.is_some() {
            self.alerts.push_back(message);
        } else {
            self.confirm = Some(Confirm {
                message,
                yes: OnYes::About,
            });
        }
        cx.notify();
    }

    /// The confirm's answer.
    pub fn answer_confirm(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take()
            && yes
        {
            match c.yes {
                OnYes::Leave(leaving) => crate::unsaved::leave(leaving, self.main_window, cx),
                OnYes::CloseAll(workspace, tabs) => {
                    let effects = self.state.close_counted(&workspace, &tabs);
                    self.run(effects, cx);
                }
                // Another chat may be shown by now.
                OnYes::Clear(at, tab) => {
                    let shown = self.pane(at, cx).and_then(|p| p.tab);
                    if shown.as_ref() == Some(&tab) {
                        self.in_window_of(at, window, cx, move |s, window, cx| {
                            s.clear_confirmed_in(at, window, cx);
                        });
                    }
                }
                OnYes::Dock(from) => self.dock_confirmed(from, cx),
                OnYes::NewChat { workspace, text } => {
                    self.start_new_chat_in(&workspace, &text, cx);
                }
                OnYes::About => {}
            }
        }
        if self.confirm.is_none()
            && let Some(message) = self.alerts.pop_front()
        {
            self.alert(message, cx);
        }
        cx.notify();
    }

    /// Re-picks the palette (the appearance setting or the system's
    /// changed).
    pub(crate) fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.appearance.theme(window.appearance());
        self.show_theme(theme, cx);
    }

    /// The app is on `theme`: every open page and window follows at once
    /// (GF564). The pages the render doesn't sync are synced here, also for
    /// the same palette: Settings outlines the one picked, not the system's.
    fn show_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if theme != self.theme {
            self.theme = theme;
            claudius_gpui_theme::apply(theme, cx);
            self.sync_detached_themes(cx);
        }
        self.sync_git(cx);
        self.sync_settings(cx);
        cx.notify();
    }

    /// The user picked `appearance`: kept for the next launch (`setTheme`,
    /// `lib/client/theme.ts`; GF108). Following the system keeps nothing.
    fn keep_appearance(&mut self, appearance: Appearance) {
        self.appearance = appearance;
        match appearance {
            Appearance::Fixed(theme) => self.store.set(THEME_KEY, theme.id()),
            Appearance::System => self.store.remove(THEME_KEY),
        }
    }

    /// The chat's rate-limit threshold (`useRateLimitWarningPct().value`).
    pub(crate) fn rate_limit_warning_pct(&self) -> f64 {
        claudius_panels::usage::rate_limit_warning_pct(self.store.get(RATE_LIMIT_KEY))
    }

    pub fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_appearance(appearance);
        self.apply_theme(window, cx);
    }

    /// The strip measured its tabs: re-fit them.
    pub(crate) fn measured(
        &mut self,
        strip_width: Option<f32>,
        widths: Vec<(String, f32)>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if let Some(w) = strip_width
            && (w - self.strip_width).abs() > 0.5
        {
            self.strip_width = w;
            changed = true;
        }
        let vertical = self.tab_placement().vertical();
        for (id, w) in widths {
            let heights = &mut self.chrome.tab_scroll.heights;
            let old = if vertical {
                heights.get(&id)
            } else {
                self.tab_widths.get(&id)
            };
            if w > 0. && old.is_none_or(|old| (old - w).abs() > 0.5) {
                if vertical {
                    heights.insert(id, w);
                } else {
                    self.tab_widths.insert(id, w);
                }
                changed = true;
            }
        }
        if changed && self.refit() {
            crate::ui::redraw_after(cx);
        }
    }

    /// Recomputes the strip's scroll position along its axis, edge fades, and
    /// out-of-view tab ids (the overflow chevron's jump list); returns whether
    /// any of them changed.
    pub(crate) fn refit(&mut self) -> bool {
        let vertical = self.tab_placement().vertical();
        if self.chrome.tab_scroll.vertical != vertical {
            // Another axis: nothing measured holds, and the active tab shows.
            let s = &mut self.chrome.tab_scroll;
            s.vertical = vertical;
            s.view_width = 0.;
            s.scroll_x = 0.;
            s.manual_scroll = false;
        }
        let (tabs, active) = match self.state.chat_workspace() {
            Some(ws) => match self.state.strip(&ws.id) {
                Some(s) => (s.tabs().to_vec(), s.active().map(str::to_owned)),
                None => (Vec::new(), None),
            },
            None => (Vec::new(), None),
        };
        let view_width = if self.chrome.tab_scroll.view_width > 0. {
            self.chrome.tab_scroll.view_width
        } else if !vertical && self.strip_width > 0. {
            (self.strip_width - crate::tabs::TRAILER_PX).max(0.)
        } else {
            0.
        };
        if tabs.is_empty() || view_width <= 0. {
            let s = &mut self.chrome.tab_scroll;
            let changed =
                !self.hidden.is_empty() || s.fade_left || s.fade_right || s.scroll_x != 0.;
            self.hidden.clear();
            s.scroll_x = 0.;
            s.content_width = 0.;
            s.fade_left = false;
            s.fade_right = false;
            return changed;
        }

        // Lay out all tabs (`gap(1px)` in the top strip) to compute content width
        // and each tab's `[start, start + size)` along the scroll axis.
        let mut cursor = 0.0f32;
        let mut items: Vec<(&str, f32, f32)> = Vec::with_capacity(tabs.len());
        for (i, id) in tabs.iter().enumerate() {
            if i > 0 && !vertical {
                cursor += 1.0;
            }
            let w = if vertical {
                let heights = &self.chrome.tab_scroll.heights;
                heights.get(id).copied().unwrap_or(32.)
            } else {
                let w = self.tab_widths.get(id).copied();
                w.unwrap_or(crate::tabs::UNMEASURED_PX)
            };
            items.push((id.as_str(), cursor, w));
            cursor += w;
        }
        let content_width = cursor;
        let max_scroll = (content_width - view_width).max(0.0);

        let s = &mut self.chrome.tab_scroll;
        s.content_width = content_width;
        if s.last_active != active {
            s.last_active = active.clone();
            s.manual_scroll = false;
        }
        let mut scroll_x = s.scroll_x.clamp(0.0, max_scroll);
        if !s.manual_scroll
            && let Some(active_id) = active.as_deref()
            && let Some(&(_, start, size)) = items.iter().find(|&&(id, _, _)| id == active_id)
        {
            scroll_x = crate::tabs::scroll_pos_to_reveal(
                start,
                size,
                scroll_x,
                view_width,
                max_scroll,
                crate::tabs::EDGE_FADE_PX,
            );
        }
        let fade_left = scroll_x > 1.0;
        let fade_right = max_scroll > 1.0 && scroll_x < max_scroll - 1.0;
        let hidden = crate::tabs::out_of_view_ids(&items, scroll_x, view_width);

        let changed = (scroll_x - s.scroll_x).abs() > 0.1
            || fade_left != s.fade_left
            || fade_right != s.fade_right
            || hidden != self.hidden;
        s.scroll_x = scroll_x;
        s.fade_left = fade_left;
        s.fade_right = fade_right;
        let (x, y) = if vertical {
            (0., -scroll_x)
        } else {
            (-scroll_x, 0.)
        };
        s.handle
            .set_offset(gpui_kit::point(gpui_kit::px(x), gpui_kit::px(y)));
        self.hidden = hidden;
        changed
    }

    fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut ShellState) -> Vec<Effect>) {
        self.update_state(cx, f);
    }
}

/// A listener that does nothing while a question is up that stands in for a
/// blocking `confirm()`: the page behind it took no key or menu item either
/// (GF201). It still takes the action, which would go on to the app-wide
/// handlers.
pub(crate) fn unasked<A>(
    cx: &mut Context<Shell>,
    f: impl Fn(&mut Shell, &A, &mut Window, &mut Context<Shell>) + 'static,
) -> impl Fn(&A, &mut Window, &mut gpui_kit::App) + 'static {
    cx.listener(move |this: &mut Shell, a: &A, window, cx| {
        if !this.confirm_open(cx) {
            f(this, a, window, cx);
        }
    })
}

/// Every shortcut's action handler on the shell's root element.
pub(crate) fn on_actions(
    el: gpui_kit::Div,
    cx: &mut Context<Shell>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    macro_rules! on {
        ($el:expr, $action:ty, |$this:ident, $cx:ident| $body:expr) => {
            $el.on_action(unasked(cx, |$this: &mut Shell, _: &$action, _, $cx| $body))
        };
    }
    let el = el.key_context(shortcuts::CONTEXT);
    let el = on!(el, NextTab, |this, cx| this.act(cx, |s| s.cycle_tab(true)));
    let el = on!(el, PrevTab, |this, cx| this.act(cx, |s| s.cycle_tab(false)));
    let el = on!(el, NewTab, |this, cx| this.act(cx, ShellState::new_tab));
    let el = on!(el, CloseTab, |this, cx| this.close_focused_tab(cx));
    let el = on!(el, ReopenTab, |this, cx| this
        .act(cx, ShellState::reopen_tab));
    let el = on!(el, LastTab, |this, cx| this.act(cx, ShellState::last_tab));
    let el = on!(el, GoTab1, |this, cx| this.act(cx, |s| s.go_tab(1)));
    let el = on!(el, GoTab2, |this, cx| this.act(cx, |s| s.go_tab(2)));
    let el = on!(el, GoTab3, |this, cx| this.act(cx, |s| s.go_tab(3)));
    let el = on!(el, GoTab4, |this, cx| this.act(cx, |s| s.go_tab(4)));
    let el = on!(el, GoTab5, |this, cx| this.act(cx, |s| s.go_tab(5)));
    let el = on!(el, GoTab6, |this, cx| this.act(cx, |s| s.go_tab(6)));
    let el = on!(el, GoTab7, |this, cx| this.act(cx, |s| s.go_tab(7)));
    let el = on!(el, GoTab8, |this, cx| this.act(cx, |s| s.go_tab(8)));
    let el = on!(el, SelectTab1, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(1)));
    let el = on!(el, SelectTab2, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(2)));
    let el = on!(el, SelectTab3, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(3)));
    let el = on!(el, SelectTab4, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(4)));
    let el = on!(el, SelectTab5, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(5)));
    let el = on!(el, SelectTab6, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(6)));
    let el = on!(el, SelectTab7, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(7)));
    let el = on!(el, SelectTab8, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(8)));
    let el = on!(el, SelectTab9, |this, cx| this
        .act(cx, |s| s.select_tab_by_number(9)));
    let el = on!(el, NextWorkspace, |this, cx| this
        .act(cx, |s| s.cycle_workspace(true)));
    let el = on!(el, PrevWorkspace, |this, cx| this
        .act(cx, |s| s.cycle_workspace(false)));
    let el = on!(el, GoWorkspace1, |this, cx| this
        .act(cx, |s| s.go_workspace(1)));
    let el = on!(el, GoWorkspace2, |this, cx| this
        .act(cx, |s| s.go_workspace(2)));
    let el = on!(el, GoWorkspace3, |this, cx| this
        .act(cx, |s| s.go_workspace(3)));
    let el = on!(el, GoWorkspace4, |this, cx| this
        .act(cx, |s| s.go_workspace(4)));
    let el = on!(el, GoWorkspace5, |this, cx| this
        .act(cx, |s| s.go_workspace(5)));
    let el = on!(el, GoWorkspace6, |this, cx| this
        .act(cx, |s| s.go_workspace(6)));
    let el = on!(el, GoWorkspace7, |this, cx| this
        .act(cx, |s| s.go_workspace(7)));
    let el = on!(el, GoWorkspace8, |this, cx| this
        .act(cx, |s| s.go_workspace(8)));
    let el = on!(el, GoWorkspace9, |this, cx| this
        .act(cx, |s| s.go_workspace(9)));
    let el = on!(el, NavChat, |this, cx| this.act(cx, |s| s.nav("nav.chat")));
    let el = on!(el, NavGit, |this, cx| this.act(cx, |s| s.nav("nav.git")));
    let el = on!(el, NavSessions, |this, cx| this
        .act(cx, |s| s.nav("nav.sessions")));
    let el = on!(el, NavFiles, |this, cx| this
        .act(cx, |s| s.nav("nav.files")));
    let el = on!(el, NavMemory, |this, cx| this
        .act(cx, |s| s.nav("nav.memory")));
    let el = on!(el, NavAssets, |this, cx| this
        .act(cx, |s| s.nav("nav.assets")));
    let el = on!(el, NavCost, |this, cx| this.act(cx, |s| s.nav("nav.cost")));
    let el = on!(el, NavAgents, |this, cx| this
        .act(cx, |s| s.nav("nav.agents")));
    let el = on!(el, NavSkills, |this, cx| this
        .act(cx, |s| s.nav("nav.skills")));
    let el = on!(el, NavMcp, |this, cx| this.act(cx, |s| s.nav("nav.mcp")));
    let el = on!(el, NavHooks, |this, cx| this
        .act(cx, |s| s.nav("nav.hooks")));
    let el = on!(el, NavSchedule, |this, cx| this
        .act(cx, |s| s.nav("nav.schedule")));
    let el = on!(el, NavPermissions, |this, cx| this
        .act(cx, |s| s.nav("nav.permissions")));
    let el = on!(el, NavDocker, |this, cx| this
        .act(cx, |s| s.nav("nav.docker")));
    let el = on!(el, NavTracker, |this, cx| this
        .act(cx, |s| s.nav("nav.tracker")));
    let el = on!(el, NavDatabase, |this, cx| this
        .act(cx, |s| s.nav("nav.database")));
    let el = on!(el, NavNotebooks, |this, cx| this
        .act(cx, |s| s.nav("nav.notebooks")));
    let el = on!(el, NavWorkspace, |this, cx| this
        .act(cx, |s| s.nav("nav.workspace")));
    let el = on!(el, OpenSettings, |this, cx| this
        .act(cx, |s| s.navigate(Route::Settings)));
    let el = on!(el, GoBack, |this, cx| this.go_back(cx));
    let el = on!(el, GoForward, |this, cx| this.act(cx, ShellState::forward));
    let el = on!(el, ToggleSplitChat, |this, cx| this.toggle_split(cx));
    let el = on!(el, CycleFocus, |this, cx| {
        this.cycle_focus(cx);
    });
    // The overlays (U10a).
    let el = el.on_action(unasked(cx, |this, _: &ToggleCommandPalette, w, cx| {
        this.toggle_command_palette(w, cx)
    }));
    let el = el.on_action(unasked(cx, |this, _: &ToggleCheatsheet, w, cx| {
        this.toggle_cheatsheet(w, cx)
    }));
    // `claudius:open-pane-labels` (U32).
    let el = el.on_action(unasked(cx, crate::pane_labels::on_open));
    // The right-click menu's chat moves (U18c2).
    let el = el.on_action(unasked(
        cx,
        |this: &mut Shell, a: &claudius_context_menu::native::StartNewChatWithText, _, cx| {
            this.start_new_chat_with_text(&a.text, cx);
        },
    ));
    let el = el.on_action(unasked(
        cx,
        |this: &mut Shell, a: &claudius_context_menu::native::AppendToComposer, window, cx| {
            this.append_to_composer(&a.text, window, cx);
        },
    ));
    el.on_action(unasked(cx, |this, _: &CycleAppearance, window, cx| {
        let next = this.appearance.next();
        this.set_appearance(next, window, cx);
    }))
    .id("claudius-shell")
}

/// How long after a failed save of a strip the next one goes out; twice as
/// long after each one that fails again, up to 16 times.
const TAB_RETRY: std::time::Duration = std::time::Duration::from_secs(4);

/// Done when the save it was made for is.
type TabSaves = futures::future::Shared<futures::channel::oneshot::Receiver<()>>;

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refit();
        self.sync_chat_view(cx);
        self.sync_status_view(window, cx);
        self.sync_rail_view(window, cx);
        self.hand_over_drafts(window, cx);
        self.sync_composer(window, cx);
        crate::chat_banners::sync_notices(self, window, cx);
        crate::chat_surface_banners::sync_surface_banners(self, window, cx);
        crate::limits::sync_limits(self, window, cx);
        crate::pill_host::sync(self, cx);
        crate::status::sync_transcripts(self, cx);
        crate::files::sync(self, window, cx);
        crate::mcp::sync(self, cx);
        crate::skills::sync(self, cx);
        crate::cost::sync(self, cx);
        crate::updater::sync(self, cx);
        crate::plugins::sync(self, cx);
        crate::git_file::sync(self, cx);
        crate::community::sync(self, cx);
        crate::community_notifications::sync(self, cx);
        crate::file_permissions::sync(self, window, cx);
        self.window_active = window.is_window_active();
        crate::notifications::sync(self, cx);
        crate::os_notifications::sync(self, window, cx);
        crate::assets::sync(self, cx);
        crate::release_notes::sync(self, window, cx);
        crate::workspace_page::sync(self, cx);
        crate::doctor::sync(self, cx);
        crate::schedule::sync(self, cx);
        crate::workspaces::sync(self, cx);
        crate::permissions::sync(self, cx);
        crate::keybindings::sync(self, cx);
        crate::usage::sync(self, cx);
        crate::hooks::sync(self, cx);
        crate::memory::sync(self, cx);
        crate::agents::sync(self, cx);
        crate::overlays::sync(self, window, cx);
        crate::composer_host::land_after_cards(self, window, cx, true);
        crate::rail_links::sync(self, cx);
        self.sync_chat_prompts(cx);
        self.sync_chat_tail(cx);
        self.sync_split_views(window, cx);
        self.sync_prompt_visibility(cx);
        self.sync_kept_views(cx);
        crate::chrome::sync(self, window, cx);
        crate::close_all::sync(self, window, cx);
        crate::a11y_dump::sync(self, window, cx);
        let root = div()
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(cx.listener(Self::prompt_key))
            .on_key_down(cx.listener(crate::chrome::on_key));
        let root = claudius_dialog::follow_keys(root, window, cx);
        let root = crate::menu_bar::on_actions(root, cx);
        on_actions(root, cx)
            .on_show_menu(|at, window, cx| {
                claudius_context_menu::show_input_menu(at, window, cx);
            })
            .child(crate::ui::shell(self, window, cx))
            .children(crate::file_permissions::element(self))
            .children(crate::menu_bar::quit_hud(self.theme, cx))
    }
}

/// The level the chat's rails are at (for the screens).
pub fn focus_label(level: FocusLevel) -> &'static str {
    match level {
        FocusLevel::Off => "Off",
        FocusLevel::Focus => "Focus",
        FocusLevel::Zen => "Zen",
    }
}

/// Window options for the main window, matching `electron/main.ts`'s
/// `minWidth: 800, minHeight: 600` and macOS titlebar chrome.
pub(crate) fn main_window_options(
    window_bounds: Option<gpui_kit::WindowBounds>,
) -> gpui_kit::WindowOptions {
    use gpui_kit::{TitlebarOptions, WindowOptions, point, px, size};
    WindowOptions {
        window_bounds,
        window_min_size: Some(size(px(800.), px(600.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Claudius".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(10.))),
        }),
        // macOS's own drag area doesn't zoom (GF606).
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// Opens the main window over a data source, the transcripts' source,
/// the sessions browser's and the store.
pub fn open_main_window(
    data: Arc<dyn ShellData>,
    transcripts: Arc<dyn TranscriptSource>,
    sessions: Arc<dyn crate::sessions::data::SessionsData>,
    appearance: Appearance,
    store: LocalStore,
    cx: &mut App,
) -> anyhow::Result<gpui_kit::Entity<Shell>> {
    use gpui_kit::{Bounds, WindowBounds, px, size};
    let options = main_window_options(Some(WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(1280.), px(820.)),
        cx,
    ))));
    let (_, shell) = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            Shell::with_parts(data, transcripts, appearance, store, window, cx)
                .with_sessions(sessions, window, cx)
        })
    })?;
    Ok(shell)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_options_sets_minimum_size() {
        use gpui_kit::{point, px, size};

        let options = main_window_options(None);
        assert_eq!(options.window_min_size, Some(size(px(800.), px(600.))));
        let titlebar = options.titlebar.expect("main window has titlebar options");
        assert_eq!(titlebar.title.as_deref(), Some("Claudius"));
        assert!(titlebar.appears_transparent);
        assert_eq!(
            titlebar.traffic_light_position,
            Some(point(px(12.), px(10.)))
        );
        assert!(options.app_owns_titlebar_drag);
    }
}
