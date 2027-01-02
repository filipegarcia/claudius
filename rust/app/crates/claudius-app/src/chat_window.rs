//! Detached / pop-out chat windows (U41; `electron/ipc/chat-window.ts`,
//! `lib/client/chat-window.ts`, `lib/shared/chat-window-path.ts`,
//! `app/[workspaceId]/chat/page.tsx`).
//!
//! Double-clicking a session tab or choosing "Open in new window" from the tab
//! context menu (or a split pane header) moves that session out of the main
//! window's tab strip into a standalone native GPUI window:
//! - Frameless app chrome matching [`crate::shell::main_window_options`]
//!   (min 480×420, default 820×900).
//! - Single chat pane: no workspace rail, nav rail, or session tab strip.
//! - Independent [`LiveChat`] (or fixture source), [`TranscriptView`],
//!   [`ComposerView`], and [`ChatPrompts`], claiming the session's write lock.
//! - Inherits global outbound link routing ([`crate::link_target::open`]) and
//!   context menus ([`claudius_context_menu`]).
//! - Re-popping an already detached session focuses its existing window instead
//!   of opening a duplicate.
//! - "Move to main window" (`chat-window-dock`) hands the session back to the
//!   main window's tab strip, focuses the main window, and closes the child
//!   window. Closing the child window directly cleans up its registry entry.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, PaneExt as _, Pressable as _, Role};
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_client::effect::Effect as ChatEffect;
use claudius_composer::focus::{FocusAt, HostFocus};
use claudius_composer::resize::{STORAGE_KEY as COMPOSER_HEIGHT_KEY, Store as ComposerResizeStore};
use claudius_composer::view::focus_where;
use claudius_composer::{ComposerEvent, ComposerTarget, ComposerView, HostFacts};
use claudius_context_menu::MenuKeys as _;
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_overlays::TranscriptSearchView;
use claudius_prompts::{ChatPrompts, PromptSource};
use claudius_theme::chat::ChatSize;
use claudius_transport::Lanes;
use claudius_updater::UpdaterBanner;
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    TitlebarOptions, WeakEntity, Window, WindowBounds, WindowControlArea, WindowId, WindowOptions,
    WindowVisibility, div, point, px, size,
};

use crate::chat::{ChatPage, ChatSync, LiveChat, PickNotice};
use crate::chat_surface_banners::SurfaceBannerAct;
use crate::composer_host::{Microphone, PaneVoice};
use crate::data::ShellData;
use crate::limits::CapFacts;
use crate::menu_bar::{
    CloseWindow, DeleteSelection, Minimize, PasteAndMatchStyle, ToggleFullscreen, ZoomWindow,
};
use crate::notice_host::{NoticeFacts, NoticeHost};
use crate::pane::{Claim, Pane, PaneId};
use crate::route::{Route, WorkspacePage};
use crate::shell::{ChatSlot, Confirm, OnYes, PAGE_ORIGIN, Shell};
use crate::shortcuts::CloseTab;
use crate::split_view::SplitPaneId;
use crate::store::LocalStore;
use crate::tab_store::{TabPage, TabStore};
use crate::targets::{LiveComposer, LivePromptSource};
use crate::transcripts::LiveTranscripts;
use crate::ui::{Colors, TITLE_BAR_PX};
use crate::window_rail::WindowRail;

/// Default size of a detached chat window (`CHAT_WINDOW_SIZE` in
/// `electron/ipc/chat-window.ts`).
pub const CHAT_WINDOW_WIDTH: f32 = 820.0;
pub const CHAT_WINDOW_HEIGHT: f32 = 900.0;

/// Minimum size of a detached chat window (`chatWindowOptions` in
/// `electron/ipc/chat-window.ts`).
pub const CHAT_WINDOW_MIN_WIDTH: f32 = 480.0;
pub const CHAT_WINDOW_MIN_HEIGHT: f32 = 420.0;

/// Path (no query) of the detached chat window for a workspace
/// (`chatWindowPath("workspace", workspaceId)`).
pub fn chat_window_path(workspace_id: &str) -> String {
    format!("/{workspace_id}/chat")
}

/// Full relative URL of the detached chat window bound to `session_id`
/// (`chatWindowUrl("workspace", workspaceId, sessionId)`).
pub fn chat_window_url(workspace_id: &str, session_id: &str) -> String {
    format!("/{workspace_id}/chat?session={session_id}")
}

/// True when `pathname` is a workspace detached-chat-window path
/// (`^/wks_[a-f0-9]+/chat/?$`). Customization chat windows are skipped while
/// U17 is unported.
pub fn is_chat_window_path(pathname: &str) -> bool {
    let trimmed = pathname.strip_suffix('/').unwrap_or(pathname);
    let Some(rest) = trimmed.strip_prefix("/wks_") else {
        return false;
    };
    let Some(hex) = rest.strip_suffix("/chat") else {
        return false;
    };
    !hex.is_empty() && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Window options for a detached chat window, matching `electron/ipc/chat-window.ts`'s
/// frameless chrome (`minWidth: 480, minHeight: 420`, transparent macOS titlebar).
pub fn chat_window_options(
    title: Option<String>,
    window_bounds: Option<WindowBounds>,
) -> WindowOptions {
    WindowOptions {
        window_bounds,
        window_min_size: Some(size(px(CHAT_WINDOW_MIN_WIDTH), px(CHAT_WINDOW_MIN_HEIGHT))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.unwrap_or_else(|| "Claudius".into()).into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(10.))),
        }),
        // macOS's own drag area doesn't zoom (GF606).
        app_owns_titlebar_drag: true,
        ..Default::default()
    }
}

/// A live detached chat window tracked by [`Shell`].
#[derive(Clone)]
pub struct DetachedChatEntry {
    pub workspace_id: String,
    pub session_id: String,
    pub window: AnyWindowHandle,
    pub view: Entity<DetachedChatWindow>,
}

/// Registry of currently open detached chat windows, keyed by `session_id`.
#[derive(Default)]
pub struct DetachedChatRegistry {
    entries: HashMap<String, DetachedChatEntry>,
}

impl DetachedChatRegistry {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, session_id: &str) -> bool {
        self.entries.contains_key(session_id)
    }

    pub fn get(&self, session_id: &str) -> Option<&DetachedChatEntry> {
        self.entries.get(session_id)
    }

    pub fn session_ids(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }

    pub fn values(&self) -> impl Iterator<Item = &DetachedChatEntry> {
        self.entries.values()
    }

    pub(crate) fn insert(&mut self, entry: DetachedChatEntry) {
        self.entries.insert(entry.session_id.clone(), entry);
    }

    pub(crate) fn remove(&mut self, session_id: &str) -> Option<DetachedChatEntry> {
        self.entries.remove(session_id)
    }

    /// The chat in `window_id` went to another session (GF40).
    pub(crate) fn rekey(&mut self, window_id: WindowId, session_id: &str) {
        if let Some(mut entry) = self.remove_by_window_id(window_id) {
            // Another window's entry stays: that one is found first.
            if self.entries.contains_key(session_id) {
                self.entries
                    .insert(format!("{session_id}#{window_id:?}"), entry);
                return;
            }
            entry.session_id = session_id.to_owned();
            self.insert(entry);
        }
    }

    pub(crate) fn remove_by_window_id(&mut self, window_id: WindowId) -> Option<DetachedChatEntry> {
        let key = self
            .entries
            .iter()
            .find(|(_, e)| e.window.window_id() == window_id)
            .map(|(k, _)| k.clone())?;
        self.entries.remove(&key)
    }
}

/// Initialization parameters handed from [`Shell`] to [`DetachedChatWindow`].
pub(crate) struct DetachedChatInit {
    pub workspace_id: String,
    pub session_id: String,
    pub title: String,
    pub theme: ThemeName,
    pub chat_size: ChatSize,
    pub rate_limit_pct: f64,
    pub live_chat: bool,
    pub data: Arc<dyn ShellData>,
    pub transcripts: Arc<dyn TranscriptSource>,
    pub composer_target: Option<Arc<dyn ComposerTarget>>,
    pub prompt_source: Option<Arc<dyn PromptSource>>,
    pub store: LocalStore,
    pub main_shell: WeakEntity<Shell>,
    pub main_window: AnyWindowHandle,
    /// The main window's write lanes (GF520).
    pub lanes: Lanes,
    pub(crate) mic: Microphone,
    /// Hears of the picks here that aren't made.
    pub(crate) picks: UnboundedSender<PaneId>,
}

/// Standalone native GPUI window hosting a single detached chat session.
pub struct DetachedChatWindow {
    workspace_id: String,
    session_id: String,
    title: String,
    theme: ThemeName,
    chat_size: ChatSize,
    /// The rate-limit warning threshold (`useRateLimitWarningPct`).
    rate_limit_pct: f64,
    live_chat: bool,
    /// The session the window was opened for (`requestClaim` on mount).
    claim: Option<Claim>,
    window: AnyWindowHandle,
    /// The user is in this window: what happens in its session is seen.
    active: bool,
    hidden: bool,
    _window_subs: [Subscription; 3],
    /// The open overlay, which the shell owns ([`crate::overlays`]).
    overlay: Option<AnyView>,
    /// The find bar, the shell's while it is open here.
    search: Option<Entity<TranscriptSearchView>>,
    /// The session's cost cap, as the shell worked it out.
    cap: Option<CapFacts>,
    /// What the shell knows for this chat's notices.
    notices: NoticeFacts,
    /// `isZen`, the shell's.
    zen: bool,
    lanes: Lanes,
    focus: FocusHandle,
    main_shell: WeakEntity<Shell>,
    main_window: AnyWindowHandle,
    data: Arc<dyn ShellData>,
    transcripts: Arc<dyn TranscriptSource>,
    live_transcripts: Option<LiveTranscripts>,
    live_composer: Option<Arc<LiveComposer>>,
    composer_target: Option<Arc<dyn ComposerTarget>>,
    composer: Option<Entity<ComposerView>>,
    _composer_sub: Option<Subscription>,
    /// The window's own dictation, and the app's microphone (GF49).
    voice: PaneVoice,
    mic: Microphone,
    /// The update banner over the app's one updater (GF572), with the
    /// shell's subscription to it.
    updater_banner: Option<(Entity<UpdaterBanner>, Subscription)>,
    /// Its own Activity rail (GF44).
    pub(crate) rail: WindowRail,
    prompt_source: Option<Arc<dyn PromptSource>>,
    prompts: Option<ChatPrompts>,
    transcript: Option<Entity<TranscriptView>>,
    chat: Option<ChatSlot>,
    /// The cwd `useProseMaxWidth` last asked the user settings for.
    prose_asked: Option<String>,
    prose_cols: Option<f32>,
    tab_store: TabStore,
    store: LocalStore,
}

/// `document.title` of a chat's own window.
fn os_title(title: &str) -> String {
    format!("{title} \u{b7} Claudius")
}

impl DetachedChatWindow {
    pub(crate) fn new(init: DetachedChatInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let live_transcripts = init.live_chat.then(LiveTranscripts::new);
        let live_composer = live_transcripts
            .as_ref()
            .map(|t| Arc::new(LiveComposer::new(t.clone()).with_lanes(init.lanes.clone())));
        let live_prompts: Option<Arc<dyn PromptSource>> = live_transcripts
            .clone()
            .zip(live_composer.clone())
            .map(|(t, c)| Arc::new(LivePromptSource::new(t, c)) as Arc<dyn PromptSource>);

        let rail = WindowRail::default();
        let notice = PickNotice {
            tx: init.picks,
            pane: PaneId::Window(window.window_handle().window_id()),
        };
        if let Some(c) = &live_composer {
            c.report_to(notice.clone());
        }
        rail.report_to(notice);

        let session_id = init.session_id;
        let window_subs = [
            cx.observe_window_activation(window, |this, window, cx| {
                this.active = window.is_window_active();
                this.tell_shell(cx);
            }),
            cx.observe_window_visibility(window, |this, v, _, cx| {
                this.set_hidden(v == WindowVisibility::Hidden, cx);
            }),
            // As the main window's ([`crate::overlays::sync`], GF476).
            cx.on_focus_lost(window, |this, window, cx| {
                let pane = PaneId::Window(window.window_handle().window_id());
                let overlay = this
                    .main_shell
                    .update(cx, |s, cx| s.refocus_overlay(pane, window, cx))
                    .unwrap_or(false);
                if !overlay {
                    window.focus(&this.focus, cx);
                }
            }),
        ];
        let mut view = Self {
            active: window.is_window_active(),
            hidden: false,
            _window_subs: window_subs,
            workspace_id: init.workspace_id,
            session_id: session_id.clone(),
            title: init.title,
            theme: init.theme,
            chat_size: init.chat_size,
            rate_limit_pct: init.rate_limit_pct,
            live_chat: init.live_chat,
            claim: Some(Claim::new(&session_id, cx)),
            window: window.window_handle(),
            overlay: None,
            search: None,
            cap: None,
            notices: NoticeFacts::default(),
            zen: false,
            lanes: init.lanes,
            focus: cx.focus_handle(),
            main_shell: init.main_shell,
            main_window: init.main_window,
            data: init.data,
            transcripts: init.transcripts,
            live_transcripts,
            live_composer,
            composer_target: init.composer_target,
            composer: None,
            _composer_sub: None,
            voice: PaneVoice::default(),
            mic: init.mic,
            updater_banner: None,
            rail,
            prompt_source: live_prompts.or(init.prompt_source),
            prompts: None,
            transcript: None,
            chat: None,
            prose_asked: None,
            prose_cols: None,
            tab_store: TabStore::default(),
            store: init.store,
        };
        if view.live_chat {
            view.mount_live_chat(cx);
        }
        view.ensure_views(window, cx);
        view.tell_shell(cx);
        view
    }

    /// What the window shows, for the shell's hosts (GF35).
    pub(crate) fn pane(&self, window: WindowId) -> Pane {
        Pane {
            id: PaneId::Window(window),
            workspace: Some(self.workspace_id.clone()),
            tab: Some(self.session_id.clone()),
            chat: self.live_chat().cloned(),
            composer: self.composer.clone(),
            transcripts: match &self.live_transcripts {
                Some(l) => Arc::new(l.clone()),
                None => self.transcripts.clone(),
            },
            target: match &self.live_composer {
                Some(c) => Some(c.clone()),
                None => self.composer_target.clone(),
            },
            view: self.transcript.clone(),
            prompts: self.prompts.clone(),
            picks: (self.live_composer.as_ref()).and_then(|c| c.pick_notice()),
        }
    }

    pub(crate) fn root_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The shell opened or closed this window's overlay.
    pub(crate) fn set_overlay(&mut self, overlay: Option<AnyView>, cx: &mut Context<Self>) {
        self.overlay = overlay;
        cx.notify();
    }

    pub(crate) fn set_notices(&mut self, facts: NoticeFacts, cx: &mut Context<Self>) {
        if self.notices != facts {
            self.notices = facts;
            cx.notify();
        }
    }

    /// The window's page load: its chat starts over on the same session.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.teardown_chat();
        self.transcript = None;
        self.prompts = None;
        // The new chat is another page to the server: the lock comes along.
        self.claim = Some(Claim::new(&self.session_id, cx));
        self.mount_live_chat(cx);
        cx.notify();
    }

    /// The main window lets go of the session: its lock comes here.
    fn claim_again(&mut self, cx: &mut Context<Self>) {
        self.claim = Some(Claim::new(&self.session_id, cx));
        if let Some(slot) = &self.chat {
            Claim::check(&mut self.claim, &slot.chat, cx);
        }
    }

    pub(crate) fn set_search(
        &mut self,
        search: Option<Entity<TranscriptSearchView>>,
        cx: &mut Context<Self>,
    ) {
        self.search = search;
        cx.notify();
    }

    /// Runs `f` on the shell once this window's update is over: the shell
    /// reads the window back.
    pub(crate) fn ask_shell(
        &self,
        f: impl FnOnce(&mut Shell, PaneId, &mut Window, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let (shell, handle) = (self.main_shell.clone(), self.window);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let pane = PaneId::Window(handle.window_id());
                let _ = shell.update(cx, |s, cx| f(s, pane, window, cx));
            });
        });
    }

    /// The window's key listener, as the main window's `prompt_key` and
    /// [`crate::chrome::on_key`]. An open overlay is modal: its field keeps
    /// the keys.
    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A web page's keys are its own (GF847).
        if focus_where(window, cx, None) == FocusAt::Page {
            return;
        }
        if self.overlay.is_none() && self.rail.bash().is_none() {
            let recap = &self.notices.recap;
            if e.keystroke.key == "escape" && recap.editing() {
                cx.stop_propagation();
                return self.ask_shell(|s, at, _, cx| s.cancel_recap_edit_in(at, cx), cx);
            }
            if crate::shortcuts::matches_on(
                "session.focusTitle",
                &e.keystroke,
                crate::shortcuts::active(cx),
                &crate::shortcuts::Layout::current(cx),
            ) {
                cx.stop_propagation();
                self.ask_shell(
                    |s, at, window, cx| {
                        if s.session_header_shown(at) {
                            s.start_recap_edit_in(at, window, cx);
                        }
                    },
                    cx,
                );
                return;
            }
            if self
                .prompts
                .clone()
                .is_some_and(|p| p.key_down(e, window, cx))
            {
                cx.stop_propagation();
                return;
            }
            if let Some(key) = crate::chrome::find_key(e, self.search.is_some(), window) {
                cx.stop_propagation();
                self.ask_shell(
                    move |s, pane, window, cx| {
                        s.find_in(pane, key, window, cx);
                    },
                    cx,
                );
                return;
            }
        }
        if crate::shortcuts::matches_on(
            "view.focusMode",
            &e.keystroke,
            crate::shortcuts::active(cx),
            &crate::shortcuts::Layout::current(cx),
        ) {
            cx.stop_propagation();
            self.ask_shell(
                |s, _, window, cx| {
                    s.cycle_focus(cx);
                    s.sync_detached(window, cx);
                },
                cx,
            );
        }
    }

    pub(crate) fn set_cap(&mut self, cap: CapFacts, cx: &mut Context<Self>) {
        if self.cap.as_ref() != Some(&cap) {
            self.cap = Some(cap);
            cx.notify();
        }
    }

    pub(crate) fn set_microphone(&mut self, mic: Microphone, cx: &mut Context<Self>) {
        self.mic = mic;
        cx.notify();
    }

    pub(crate) fn set_zen(&mut self, zen: bool, cx: &mut Context<Self>) {
        if self.zen != zen {
            self.zen = zen;
            cx.notify();
        }
    }

    /// The session the user is looking at, with its workspace.
    pub(crate) fn attended(&self) -> Option<(String, String)> {
        (self.active && !self.hidden).then(|| (self.workspace_id.clone(), self.session_id.clone()))
    }

    /// The window was hidden or shown (`visibilitychange`): its chat's polls
    /// pause, and a dead stream comes back at once.
    fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        if let Some(chat) = self.live_chat() {
            chat.set_hidden(hidden);
        }
        if let Some(p) = &self.prompts {
            p.set_visible(!hidden, cx);
        }
        self.tell_shell(cx);
    }

    /// The title, in the window's header and as `{title} · Claudius` in the
    /// system's window lists (`document.title`, ChatSurface.tsx:3078).
    fn set_title(&mut self, title: String, cx: &mut Context<Self>) {
        if self.title == title {
            return;
        }
        let (window, os) = (self.window, os_title(&title));
        self.title = title;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.set_window_title(&os));
        });
        cx.notify();
    }

    /// The chat changed: the shell's hosts follow it (its overlay, its cost
    /// cap, what its rows and cards read). Deferred, as they read this
    /// window back; also with no frame, as a covered window gets none.
    pub(crate) fn tell_shell(&self, cx: &mut Context<Self>) {
        self.ask_shell(|s, _, window, cx| s.sync_detached(window, cx), cx);
    }

    /// `switchSession(id)` in this window.
    pub(crate) fn show_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(slot) = self.chat.as_mut()
            && slot.sync.on_strip(Some(id)).is_some()
        {
            let seq = slot.chat.switch_to(id);
            slot.sync.switching(seq);
        }
        self.bind(id, cx);
    }

    /// The window is on `id` now: `/clear`, "Rewind here", `/resume` (GF40).
    /// The box takes it at the next frame.
    fn bind(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.session_id == id {
            return;
        }
        self.session_id = id.to_owned();
        self.rail.session_changed();
        self.set_title(crate::tabs::short_id(id), cx);
        self.transcript = None;
        self.prompts = None;
        let (shell, window, id) = (
            self.main_shell.clone(),
            self.window.window_id(),
            id.to_owned(),
        );
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| {
                s.detached_chats.rekey(window, &id);
                cx.notify();
            });
        });
        cx.notify();
    }

    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            if let Some(t) = &self.transcript {
                t.update(cx, |v, cx| v.set_theme(theme, cx));
            }
            if let Some(comp) = &self.composer {
                comp.update(cx, |v, cx| v.set_theme(theme, cx));
            }
            if let Some(p) = &self.prompts {
                p.set_theme(theme, cx);
            }
            if let Some((banner, _)) = &self.updater_banner {
                banner.update(cx, |b, cx| b.set_theme(theme, cx));
            }
            cx.notify();
        }
    }

    /// `UpdaterBanner` of this window (`app/layout.tsx` mounts one in every
    /// window).
    pub(crate) fn set_updater_banner(
        &mut self,
        banner: (Entity<UpdaterBanner>, Subscription),
        cx: &mut Context<Self>,
    ) {
        // Its modal is drawn here, over the window.
        cx.observe(&banner.0, |_, _, cx| cx.notify()).detach();
        self.updater_banner = Some(banner);
        cx.notify();
    }

    pub(crate) fn updater_banner(&self) -> Option<&Entity<UpdaterBanner>> {
        self.updater_banner.as_ref().map(|(b, _)| b)
    }

    /// Settings → Chat size (GF45).
    pub(crate) fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size == size {
            return;
        }
        self.chat_size = size;
        if let Some(c) = &self.composer {
            c.update(cx, |c, cx| c.set_chat_size(size, cx));
        }
        if let Some(p) = &self.prompts {
            p.set_chat_size(size, cx);
        }
        cx.notify();
    }

    pub(crate) fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings changed the rate-limit warning threshold (GF109).
    pub fn set_rate_limit_pct(&mut self, pct: f64, cx: &mut Context<Self>) {
        self.rate_limit_pct = pct;
        if let Some(t) = &self.transcript {
            t.update(cx, |v, cx| v.set_rate_limit_warning_pct(pct, cx));
        }
    }

    pub fn live_chat(&self) -> Option<&LiveChat> {
        self.chat.as_ref().map(|c| &c.chat)
    }

    pub(crate) fn live_composer(&self) -> Option<Arc<LiveComposer>> {
        self.live_composer.clone()
    }

    pub(crate) fn prompts(&self) -> Option<&ChatPrompts> {
        self.prompts.as_ref()
    }

    /// The Activity rail, while it is on screen.
    pub fn rail_view(&self, cx: &App) -> Option<Entity<claudius_panels::RailPanel>> {
        self.rail.view(cx)
    }

    /// The chat's status line.
    pub fn status_view(&self) -> Option<Entity<claudius_status::StatusLineView>> {
        self.rail.status()
    }

    pub(crate) fn main_shell(&self) -> WeakEntity<Shell> {
        self.main_shell.clone()
    }

    pub fn composer(&self) -> Option<Entity<ComposerView>> {
        self.composer.clone()
    }

    pub fn transcript(&self) -> Option<Entity<TranscriptView>> {
        self.transcript.clone()
    }

    /// Whether this detached window currently holds the session's write lock
    /// (true when over fixtures or when live chat is not read-only).
    pub fn holds_write_lock(&self) -> bool {
        match &self.chat {
            Some(slot) => !slot.chat.state().read_only(),
            None => true,
        }
    }

    /// Route an outbound link through the app's shared link-target policy
    /// (inheriting `External` / `InApp` / `InternalAllow`).
    pub fn open_link(&self, url: &str, cx: &mut Context<Self>) {
        crate::link_target::open(url, cx);
    }

    /// "Move to main window": release this window's live chat stream & write
    /// lock, hand the session back to the main window's tab strip, focus the
    /// main window, and close this window.
    ///
    /// Asks first when the main window's page would lose text (GF523); this
    /// window stays as it is until a yes ([`OnYes::Dock`]).
    pub fn dock_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.window;
        let asks = self.main_shell.update(cx, |shell, cx| {
            shell.asks_before_docking(&self.workspace_id, own, cx)
        });
        if !asks.unwrap_or_default() {
            self.dock(window, cx);
        }
    }

    pub(crate) fn dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed is on its way to the draft before the main window's
        // box reads it (GF520).
        if let Some(c) = &self.composer {
            c.update(cx, |c, cx| c.leave_session(window, cx));
        }
        self.teardown_chat();
        let ws = self.workspace_id.clone();
        let sid = self.session_id.clone();
        let main_window = self.main_window;
        let id = self.window.window_id();
        let _ = self.main_shell.update(cx, |shell, cx| {
            // This window's entry: another may show the session too.
            shell.detached_chats.remove_by_window_id(id);
            shell.dock_session(&ws, &sid, cx)
        });
        crate::main_window::show(main_window, cx);
        window.remove_window();
    }

    fn teardown_chat(&mut self) {
        self.chat = None;
        if let Some(l) = &self.live_transcripts {
            l.set_chat(None);
        }
        self.rail_follows_chat();
    }

    fn mount_live_chat(&mut self, cx: &mut Context<Self>) {
        let pathname = chat_window_path(&self.workspace_id);
        let href = format!("{PAGE_ORIGIN}{pathname}?session={}", self.session_id);
        let page = TabPage {
            lanes: self.lanes.clone(),
            ..TabPage::new()
        };
        let Some(ChatPage { chat, mut ui }) =
            self.data
                .open_chat_on(&self.workspace_id, &href, &pathname, page)
        else {
            return;
        };
        let mut changes = chat.changes();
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
                    .update(cx, |this, cx| this.on_live_chat(next, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        if let Some(l) = &self.live_transcripts {
            l.set_chat(Some(chat.clone()));
        }
        self.chat = Some(ChatSlot {
            workspace: self.workspace_id.clone(),
            chat,
            sync: ChatSync::new(Some(self.session_id.clone())),
            _task: task,
        });
        self.rail_follows_chat();
    }

    /// `useProseMaxWidth(session.cwd)` (CC 2.1.282), once per cwd.
    fn ask_prose_width(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.live_chat().cloned() else {
            return;
        };
        let Some(cwd) = chat.state().cwd.as_str().map(str::to_owned) else {
            return;
        };
        if self.prose_asked.as_ref() == Some(&cwd) {
            return;
        }
        let Some(url) = claudius_status::picker::settings_url(Some(&cwd)) else {
            return;
        };
        self.prose_asked = Some(cwd.clone());
        let rx = chat.fetch(claudius_status::target::get(url));
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else { return };
            let Some(cols) = crate::card_host::prose_cols_answer(&outcome) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.prose_asked.as_ref() == Some(&cwd) {
                    this.prose_cols = cols;
                    if let Some(t) = &this.transcript {
                        t.update(cx, |v, cx| v.set_prose_max_cols(cols, cx));
                    }
                }
            });
        })
        .detach();
    }

    fn on_live_chat(&mut self, effect: Option<ChatEffect>, cx: &mut Context<Self>) {
        self.ask_prose_width(cx);
        let Some(slot) = self.chat.as_mut() else {
            return;
        };
        match effect {
            None => {
                let snap = slot.chat.snapshot();
                let moved = slot.sync.on_snapshot(&snap);
                Claim::check(&mut self.claim, &slot.chat, cx);
                if let Some(id) = moved {
                    self.bind(&id, cx);
                }
                if snap.state.session_id.as_deref() == Some(self.session_id.as_str())
                    && let Some(t) = snap.state.session_title.as_str()
                {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        self.set_title(trimmed.to_owned(), cx);
                    }
                }
                if let Some(l) = &self.live_transcripts {
                    l.changed();
                }
                self.rail.changed();
                self.tell_shell(cx);
                cx.notify();
            }
            Some(ChatEffect::ConsoleWarn { text }) => eprintln!("[chat-window] {text}"),
            Some(ChatEffect::BadPayload { error }) => {
                eprintln!(
                    "[chat-window] bad SSE payload: {}: {}",
                    error.name, error.message
                )
            }
            Some(ChatEffect::UnhandledRejection { error }) => {
                eprintln!("[chat-window] unhandled rejection: {error}")
            }
            // The banners' (the survey's reply).
            Some(e @ ChatEffect::ActionResolved { .. }) => self.ask_shell(
                move |s, at, _, cx| crate::chat_surface_banners::on_action_resolved(s, at, &e, cx),
                cx,
            ),
            Some(_) => {}
        }
    }

    fn ensure_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme;
        let tab = self.session_id.clone();

        if self.transcript.is_none() {
            let source: Arc<dyn TranscriptSource> = match &self.live_transcripts {
                Some(l) => Arc::new(l.clone()),
                None => self.transcripts.clone(),
            };
            // The replies' image cards fetch over the chat's transport
            // (U21p11f2b).
            let images = self.live_chat().map(|c| {
                let (transport, rt) = c.transport();
                crate::card_host::image_loader_over(transport, rt)
            });
            let rate_limit_pct = self.rate_limit_pct;
            let prose_cols = self.prose_cols;
            let shell = self.main_shell.clone();
            let pane = PaneId::Window(self.window.window_id());
            let view = cx.new(|cx| {
                let mut v = TranscriptView::new(source, tab.clone(), theme, cx);
                v.set_rate_limit_warning_pct(rate_limit_pct, cx);
                v.set_image_loader(images, cx);
                v.set_prose_max_cols(prose_cols, cx);
                v.set_on_action(crate::card_host::on_action(
                    shell.clone(),
                    pane,
                    tab.clone(),
                ));
                v.set_on_row_action(crate::row_host::on_row_action(shell.clone(), pane));
                v.set_on_inject_draft(crate::card_host::on_inject_draft(shell.clone(), pane));
                v.set_on_pill_action(crate::pill_host::on_pill_action(shell, pane));
                v
            });
            // The HTML previews fetch the preview route over the chat's
            // transport (U06c).
            if let Some((transport, rt)) = self.live_chat().map(|c| c.transport()) {
                let local = crate::webview_host::is_local(cx);
                let server = crate::webview_host::preview_server_over(transport, rt, local);
                view.update(cx, |v, cx| v.set_preview_server(Some(server), cx));
            }
            self.transcript = Some(view);
        }

        if self.composer.is_none() {
            let target: Option<Arc<dyn ComposerTarget>> = self
                .live_composer
                .clone()
                .map(|c| c as Arc<dyn ComposerTarget>)
                .or_else(|| self.composer_target.clone());
            if let Some(target) = target {
                let view = cx.new(|cx| ComposerView::new(target, theme, window, cx));
                let storage = Arc::new(self.tab_store.clone());
                let max_height = self
                    .store
                    .get(claudius_composer::resize::STORAGE_KEY)
                    .map(str::to_owned);
                let page = format!("/{}", self.workspace_id);
                let chat_size = self.chat_size;
                let this = cx.entity().downgrade();
                view.update(cx, |v, cx| {
                    v.set_session_storage(storage);
                    v.set_focus_probe(Rc::new(move |_, cx| {
                        this.upgrade().map_or_else(HostFocus::default, |w| {
                            let w = w.read(cx);
                            let permission = w
                                .prompts
                                .as_ref()
                                .is_some_and(|p| p.overlays.read(cx).permission().is_some());
                            HostFocus {
                                permission_up: permission,
                                overlay_open: w.overlay.is_some()
                                    || w.rail.bash().is_some()
                                    || w.transcript
                                        .as_ref()
                                        .is_some_and(|t| t.read(cx).restore_dialog_open()),
                            }
                        })
                    }));
                    v.set_stored_max_height(max_height.as_deref(), cx);
                    v.set_chat_size(chat_size, cx);
                    v.set_page(Some(&page), window, cx);
                });
                self._composer_sub = Some(cx.subscribe_in(
                    &view,
                    window,
                    |this: &mut DetachedChatWindow, _, ev: &ComposerEvent, window, cx| match ev {
                        // As the main window's, on this pane (GF39).
                        ComposerEvent::Host(_) => {
                            let (shell, ev) = (this.main_shell.clone(), ev.clone());
                            window.defer(cx, move |window, cx| {
                                let pane = PaneId::Window(window.window_handle().window_id());
                                let _ = shell.update(cx, |s, cx| {
                                    s.on_composer_event(pane, &ev, window, cx);
                                    s.sync_detached(window, cx);
                                });
                            });
                        }
                        ComposerEvent::Store(write) => match write {
                            ComposerResizeStore::Set(value) => {
                                this.store.set(COMPOSER_HEIGHT_KEY, value);
                            }
                            ComposerResizeStore::Remove => {
                                this.store.remove(COMPOSER_HEIGHT_KEY);
                            }
                        },
                        ComposerEvent::Submit { .. } | ComposerEvent::Interrupt => {}
                    },
                ));
                if let Some(live) = &self.live_composer {
                    crate::composer_host::answers_from_the_box(live, &view, window, cx);
                }
                self.composer = Some(view);
            }
        }
        if let Some(composer) = self.composer.clone() {
            let chat = self.live_chat().cloned();
            self.voice.sync(&composer, chat, &self.mic, cx);
            let host = HostFacts {
                picker: crate::composer_host::picker_claim(self.rail.card_status(cx).as_ref(), cx),
                workspace_id: Some(self.workspace_id.clone()),
                is_zen: self.zen,
            };
            let paused = self.cap.as_ref().is_some_and(|c| c.breached);
            composer.update(cx, |v, cx| {
                v.set_host_facts(host);
                v.set_session(Some(&tab), window, cx);
                v.set_send_paused(paused, window, cx);
            });
        }

        if self.prompts.is_none()
            && let Some(source) = &self.prompt_source
            && let Some(target) = source.target(&tab)
        {
            let prompts = ChatPrompts::new(target, theme, cx);
            prompts.set_chat_size(self.chat_size, cx);
            let probe = self
                .composer
                .as_ref()
                .map(crate::composer_host::composer_probe);
            prompts.overlays.update(cx, |v, _| {
                // `ask_overlay` draws the reopened question.
                v.set_split_ask(true);
                if let Some(probe) = probe {
                    v.set_field_probe(probe);
                }
            });
            prompts.set_visible(!self.hidden, cx);
            self.prompts = Some(prompts);
        }
        // The live ask after the transcript's rows (T07b2b).
        if let Some(view) = &self.transcript {
            let inline = self.prompts.as_ref().map(|p| p.inline.clone());
            view.update(cx, |v, cx| v.set_tail(inline, cx));
        }
    }

    fn has_transcript(&self) -> bool {
        if let Some(live) = &self.live_transcripts {
            live.read(&self.session_id, &mut |_| {})
        } else {
            self.transcripts.read(&self.session_id, &mut |_| {})
        }
    }

    fn append_to_composer(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.composer.clone() {
            composer.update(cx, |c, cx| c.append(text, window, cx));
        }
    }

    /// The cap banner's "Continue (override)".
    fn override_cap(&mut self, cx: &mut Context<Self>) {
        let (shell, pane) = (
            self.main_shell.clone(),
            PaneId::Window(self.window.window_id()),
        );
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.override_cap_in(pane, cx));
        });
    }
}

impl Render for DetachedChatWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_views(window, cx);
        self.rail.frame(window, cx);
        if let Some(find) = &self.search {
            let theme = self.theme;
            find.update(cx, |v, cx| v.set_theme(theme, cx));
        }
        let c = Colors::of(self.theme);
        let draws = !self.live_chat || self.has_transcript();
        let read_only = self
            .chat
            .as_ref()
            .is_some_and(|slot| slot.chat.state().read_only());
        // U23a: the process copy when another Claudius process owns it.
        let owner = self
            .chat
            .as_ref()
            .and_then(|slot| slot.chat.state().owned_elsewhere.clone());
        let (col, _) =
            claudius_gpui_theme::density::chat_column(window.viewport_size().width, self.chat_size);

        // The window's own `TitleBar` (app/layout.tsx:115), with
        // `TrafficLights` off macOS (U21c2w2): `pl-3`, the buttons at the
        // right edge.
        let style = crate::traffic_lights::TitleBarStyle::of(cx);
        let scale = crate::traffic_lights::button_scale(window.zoom_factor(), cfg!(windows));
        let lights = crate::traffic_lights::element(style, &c, scale, |b| b);
        let titlebar = div()
            .id("chat-window-titlebar")
            .debug_selector(|| "chat-window-titlebar".into())
            .window_control_area(WindowControlArea::Drag)
            .occlude()
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                if !cfg!(target_os = "linux") && ev.click_count == 2 {
                    window.titlebar_double_click();
                }
            })
            .flex()
            .flex_none()
            .items_center()
            .h(px(TITLE_BAR_PX))
            .pl(px(style.padding_left(window.zoom_factor())))
            .pr(px(if lights.is_some() { 0. } else { 12. }))
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel_2)
            .text_size(px(11.))
            .text_color(c.muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.title.clone()),
            )
            .children(lights);
        let titlebar = crate::traffic_lights::move_gestures(titlebar, window, cx);

        let dock_btn = div()
            .id("chat-window-dock")
            .debug_selector(|| "chat-window-dock".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .py(px(2.))
            .rounded(px(4.))
            .text_color(c.muted)
            .hover(|d| d.bg(c.panel_2).text_color(c.foreground))
            .child(icon(IconName::PanelLeftClose, 13., c.muted))
            .child("Move to main window")
            .pressable(Role::Button, "Move to main window", c.accent)
            .on_click(cx.listener(|this, _, window, cx| this.dock_back(window, cx)))
            .tooltip(crate::chat_surface_banners::tip(
                "Move this chat back into the main window".into(),
            ))
            .a11y();

        let pane_header = div()
            .id("chat-pane-header-window")
            .debug_selector(|| "chat-pane-header-window".into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .px(px(12.))
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel)
            .text_size(px(11.))
            .child(
                div()
                    .debug_selector(|| "chat-pane-title-window".into())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_color(c.foreground)
                    .child(self.title.clone()),
            )
            .child(dock_btn);

        let pane = self.pane(self.window.window_id());
        let host = NoticeHost {
            at: pane.id,
            shell: self.main_shell.clone(),
            theme: self.theme,
            chat_size: self.chat_size,
            width: window.viewport_size().width,
            facts: self.notices.clone(),
        };
        let tab_claim_banner = read_only.then(|| {
            crate::chat_surface_banners::tab_claim_banner(
                owner.as_ref(),
                self.theme,
                col,
                host.on(|s, at, _, cx| {
                    s.surface_banner_act_in(at, SurfaceBannerAct::TakeOver, cx);
                }),
                host.on(|s, at, _, cx| {
                    s.surface_banner_act_in(at, SurfaceBannerAct::CreateNewSession, cx);
                }),
            )
        });
        let cap_banner = self.cap.as_ref().filter(|c| c.breached).map(|cap| {
            crate::limits::cap_banner(
                cap,
                self.theme,
                col,
                cx.listener(|this, _, _, cx| this.override_cap(cx)),
            )
        });

        let body: AnyElement = if draws {
            let prompts = self.prompts.as_ref();
            let transcript = self.transcript.as_ref();
            let transcript = transcript.map(|v| TranscriptView::kept(v, cx));
            let composer = self.composer.clone().map(|comp| {
                div()
                    .debug_selector(|| "chat-window-composer".into())
                    .child(comp)
            });
            let chat = div()
                .debug_selector(|| "chat-window-body".into())
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(crate::chat_surface_banners::loading_bar_el(&pane, &host))
                .children(prompts.map(|p| p.banner.clone()))
                .children(crate::chat_surface_banners::session_header_el(
                    &pane,
                    &host,
                    self.rail.goal().as_ref(),
                    window,
                    cx,
                ))
                .children(crate::notice_host::above(&pane, &host, window, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .children(self.search.clone())
                        .children(transcript),
                )
                .children(crate::chat_surface_banners::error_list_el(&pane, &host))
                .children(tab_claim_banner)
                .children(cap_banner)
                .children(crate::chat_banners::resume_offer_el(&host))
                .children(crate::chat_banners::context_banner_el(&host))
                .children(crate::notice_host::recap(&pane, &host))
                .children(prompts.map(|p| p.docked_permission.clone()))
                .children(composer)
                .children(prompts.map(|p| p.ask_overlay.clone()))
                .children(self.overlay.clone())
                .children(prompts.map(|p| p.overlays.clone()));
            crate::composer_host::drop_zone(self.composer.clone(), chat, cx).into_any_element()
        } else {
            div()
                .debug_selector(|| "chat-window-loading".into())
                .flex()
                .flex_col()
                .gap(px(12.))
                .flex_1()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(c.muted)
                .children(crate::chat_notices::slow_open_el(&pane, &host))
                // A session that can't start says why.
                .child(
                    self.live_chat()
                        .and_then(|c| c.state().create_error.clone())
                        .unwrap_or_else(|| "Loading session\u{2026}".into()),
                )
                .into_any_element()
        };

        claudius_dialog::follow_keys(div(), window, cx)
            .id("claudius-chat-window")
            .debug_selector(|| "claudius-chat-window".into())
            .key_context(crate::shortcuts::WINDOW_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(c.background)
            .text_color(c.foreground)
            .on_show_menu(|at, window, cx| {
                claudius_context_menu::show_input_menu(at, window, cx);
            })
            // The cards' `window` key listeners, as the main window's.
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|_: &mut Self, _: &CloseTab, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|_: &mut Self, _: &CloseWindow, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|_: &mut Self, _: &Minimize, window, _| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_: &mut Self, _: &ZoomWindow, window, _| {
                window.zoom_window();
            }))
            .on_action(
                cx.listener(|_: &mut Self, _: &ToggleFullscreen, window, _| {
                    window.toggle_fullscreen();
                }),
            )
            .on_action(
                cx.listener(|_: &mut Self, _: &PasteAndMatchStyle, window, cx| {
                    crate::menu_bar::paste_plain(window, cx);
                }),
            )
            .on_action(
                cx.listener(|_: &mut Self, _: &DeleteSelection, window, cx| {
                    crate::menu_bar::delete(window, cx);
                }),
            )
            .on_action(cx.listener(
                |this: &mut Self,
                 a: &claudius_context_menu::native::AppendToComposer,
                 window,
                 cx| {
                    this.append_to_composer(&a.text, window, cx);
                },
            ))
            .on_action(cx.listener(
                |this: &mut Self,
                 a: &claudius_context_menu::native::StartNewChatWithText,
                 _,
                 cx| {
                    let main_window = this.main_window;
                    let (ws, text) = (this.workspace_id.clone(), a.text.clone());
                    let _ = this
                        .main_shell
                        .update(cx, |shell, cx| shell.start_new_chat_from(&ws, text, cx));
                    crate::main_window::show(main_window, cx);
                },
            ))
            .child(match scale > 1. {
                // Its buttons hang over the page below.
                true => gpui_kit::deferred(titlebar).into_any_element(),
                false => titlebar.into_any_element(),
            })
            .children(self.updater_banner().cloned())
            .child(pane_header)
            .child({
                // ChatSurface.tsx:2441: the status line over the chat, both
                // beside the rail.
                let status = self.rail.status().map(|s| s.pane("chat-header"));
                let column = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(status.filter(|_| draws))
                    .child(body);
                self.rail.beside(column.into_any_element(), cx)
            })
            .children(self.updater_banner().and_then(|b| b.read(cx).modal(cx)))
            .children(self.rail.bash())
            .children(crate::menu_bar::quit_hud(self.theme, cx))
    }
}

fn icon(name: IconName, sz: f32, color: gpui_kit::Hsla) -> gpui_kit::Svg {
    gpui_kit::svg()
        .path(name.path())
        .size(px(sz))
        .flex_none()
        .text_color(color)
}

/// `popOutSession`'s toast (ChatSurface.tsx:1529), without its advice about
/// the browser's pop-up blocker.
pub const NO_WINDOW: &str = "Couldn't open a new window. Try again.";

/// Tests: the system opens no pop-out.
pub struct NoWindows;

impl gpui_kit::Global for NoWindows {}

impl Shell {
    /// Open detached chat windows tracked by this shell.
    pub fn detached_windows(&self) -> &DetachedChatRegistry {
        &self.detached_chats
    }

    /// Look up an open detached chat window by `session_id`.
    pub fn detached_window(&self, session_id: &str) -> Option<&DetachedChatEntry> {
        self.detached_chats.get(session_id)
    }

    /// The unsaved text on the main window's page that leaving it drops. The
    /// Files and the Git page keep theirs (`unsaved.rs`).
    fn text_lost_by_leaving(&self, cx: &App) -> Option<&'static str> {
        use claudius_settings::Scope;
        let Route::Workspace { page, .. } = self.state.route() else {
            let settings = matches!(self.state.route(), Route::Settings);
            let dirty = self.settings.as_ref().is_some_and(|s| {
                let s = s.read(cx);
                Scope::ALL.into_iter().any(|scope| s.is_dirty(scope))
            });
            return (settings && dirty).then_some("Settings");
        };
        match page {
            WorkspacePage::Schedule { .. } => self
                .schedule_screen()
                .is_some_and(|s| {
                    let s = s.read(cx);
                    let form = s.page().and_then(|p| p.form.as_ref());
                    form.is_some_and(|f| f.dirty())
                })
                .then_some("the new scheduled job"),
            WorkspacePage::Workspace => self
                .workspace_screen()
                .is_some_and(|s| s.read(cx).page().dirty())
                .then_some("Workspace settings"),
            _ => None,
        }
    }

    /// Docking the chat of `from` takes the main window to `workspace`'s chat:
    /// whether that has to wait for an answer, as its page has text that would
    /// go. The question is up then.
    fn asks_before_docking(
        &mut self,
        workspace: &str,
        from: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        self.asks_before_chat(workspace, OnYes::Dock(from), cx)
    }

    /// [`Self::asks_before_docking`] for anything that takes the main window
    /// to `workspace`'s chat: `yes` is done after a yes.
    fn asks_before_chat(&mut self, workspace: &str, yes: OnYes, cx: &mut Context<Self>) -> bool {
        if self.chat_page().as_deref() == Some(workspace) {
            return false;
        }
        let Some(what) = self.text_lost_by_leaving(cx) else {
            return false;
        };
        self.confirm = Some(Confirm {
            message: format!("Discard unsaved changes to {what}?"),
            yes,
        });
        crate::main_window::show(self.main_window, cx);
        cx.notify();
        true
    }

    /// "Start New Chat With\u{2026}", "Explain This" and "Summarize This" in a
    /// pop-out: a new chat in that one's workspace, in the main window (the
    /// web page has nobody listening there).
    fn start_new_chat_from(&mut self, workspace: &str, text: String, cx: &mut Context<Self>) {
        let yes = OnYes::NewChat {
            workspace: workspace.to_owned(),
            text: text.clone(),
        };
        if !self.asks_before_chat(workspace, yes, cx) {
            self.start_new_chat_in(workspace, &text, cx);
        }
    }

    /// The question's yes.
    pub(crate) fn dock_confirmed(&self, from: AnyWindowHandle, cx: &mut Context<Self>) {
        // Gone meanwhile: nothing to dock.
        let Some(view) = self.detached_view(from.window_id()) else {
            return;
        };
        cx.defer(move |cx| {
            let _ = from.update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.dock(window, cx));
            });
        });
    }

    /// What is typed in `id`'s box is on its way to the draft before the
    /// pop-out's box reads it (GF520).
    fn hand_over_text(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        for composer in [self.composer(), self.split_composer()]
            .into_iter()
            .flatten()
        {
            if composer.read(cx).model().session_id() == Some(id) {
                composer.update(cx, |c, cx| c.leave_session(window, cx));
            }
        }
    }

    /// Takes `id` out of the main window, for the window it has: its tab, its
    /// place in the split pane and the chat.
    fn hand_out(&mut self, ws: &str, id: &str, cx: &mut Context<Self>) {
        // Move, not copy: remove from the main strip (and close split if it
        // was the split pane's session) so the main window releases its write
        // lock on this session.
        self.close_tab_routed(id, cx);
        let Some(strip) = self.state.strip(ws) else {
            return;
        };
        match strip.tabs().first().cloned() {
            // Its tab was closed before, the chat still on it (GF328).
            Some(first) if strip.bound() == Some(id) => {
                self.update_state(cx, |s| s.select_tab(&first));
            }
            None if self.state.is_live_chat()
                && self
                    .chat
                    .as_ref()
                    .is_some_and(|c| c.chat.session_id().as_deref() == Some(id)) =>
            {
                self.chat = None;
                self.emptied = Some(ws.to_owned());
                if let Some(l) = &self.live_transcripts {
                    l.set_chat(None);
                }
            }
            _ => {}
        }
    }

    /// Move `id` out of the main window's tab strip (or split pane) into a
    /// standalone native GPUI window. If `id` is already open in a detached
    /// window, activates/focuses that window instead of opening a duplicate.
    ///
    /// Returns `true` when the detached window is open/focused.
    pub fn pop_out_session(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ws = self.state.chat_workspace().map(|w| w.id.clone());
        // Deduplicate: focus the existing detached window if still alive.
        if let Some(existing) = self.detached_chats.get(id).cloned() {
            if existing
                .window
                .update(cx, |_, w, _| w.activate_window())
                .is_ok()
            {
                // The main window had it too: now that window alone (GF526).
                if let Some(ws) = ws {
                    self.hand_over_text(id, window, cx);
                    self.hand_out(&ws, id, cx);
                }
                existing.view.update(cx, |v, cx| v.claim_again(cx));
                return true;
            }
            self.detached_chats.remove(id);
        }

        let Some(ws) = ws else {
            return false;
        };
        let title = crate::screens::pane_title(self, Some(id));
        self.hand_over_text(id, window, cx);

        let init = DetachedChatInit {
            workspace_id: ws.clone(),
            session_id: id.to_owned(),
            title: title.clone(),
            theme: self.theme,
            chat_size: self.chat_size(),
            rate_limit_pct: self.rate_limit_warning_pct(),
            live_chat: self.state.is_live_chat(),
            data: self.data.clone(),
            transcripts: self.transcripts.clone(),
            composer_target: self.composer_target.clone(),
            prompt_source: self.prompt_source.clone(),
            store: self.store.clone(),
            main_shell: cx.entity().downgrade(),
            main_window: self.main_window,
            lanes: self.tab.lanes(),
            mic: self.microphone(),
            picks: self.unsent_picks.clone(),
        };

        let bounds = Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(CHAT_WINDOW_WIDTH), px(CHAT_WINDOW_HEIGHT)),
            cx,
        )));
        let options = chat_window_options(Some(os_title(&title)), bounds);
        let opened = if cx.has_global::<NoWindows>() {
            Err(anyhow::anyhow!("no window"))
        } else {
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| DetachedChatWindow::new(init, window, cx))
            })
        };

        match opened {
            Ok((handle, view)) => {
                let _ = handle.update(cx, |_, w, _| w.activate_window());
                self.hand_out(&ws, id, cx);
                view.update(cx, |v, cx| v.claim_again(cx));
                crate::updater::give_banner(self, &view, cx);
                self.detached_chats.insert(DetachedChatEntry {
                    workspace_id: ws,
                    session_id: id.to_owned(),
                    window: handle,
                    view,
                });
                cx.notify();
                true
            }
            Err(e) => {
                eprintln!("[chat-window] failed to open detached window: {e:#}");
                // The tab stays, its box bound again at the next draw.
                self.chat_toast_for(NO_WINDOW.into(), Some(4000.), cx);
                cx.notify();
                false
            }
        }
    }

    /// Adopt `session_id` back into the main window's tab strip ("Move to main
    /// window" from a detached chat window).
    pub fn dock_session(&mut self, workspace_id: &str, session_id: &str, cx: &mut Context<Self>) {
        // The write lock comes along once the chat is on it: the window that
        // had it is still closing (GF41). First, as the chat's switch to it
        // asks.
        if self.split_session_id().as_deref() != Some(session_id) {
            self.claim = Some(Claim::handed_over(session_id, cx));
        }
        let on_target_chat = matches!(
            self.state.route(),
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } if id == workspace_id
        );
        if !on_target_chat {
            let target = Route::Workspace {
                id: workspace_id.to_owned(),
                page: WorkspacePage::Chat {
                    session: Some(session_id.to_owned()),
                },
            };
            self.update_state(cx, |s| s.navigate(target));
        } else if self.split_session_id().as_deref() == Some(session_id) {
            self.focus_pane(SplitPaneId::Split, cx);
        } else {
            self.update_state(cx, |s| s.select_tab(session_id));
            self.focus_pane(SplitPaneId::Primary, cx);
        }
        if let Some(slot) = &self.chat {
            Claim::check(&mut self.claim, &slot.chat, cx);
        }
        crate::main_window::show(self.main_window, cx);
        cx.notify();
    }

    /// Clean up registry state when a detached chat window is closed directly.
    pub(crate) fn on_detached_window_closed(
        &mut self,
        window_id: WindowId,
        cx: &mut Context<Self>,
    ) {
        let pane = PaneId::Window(window_id);
        self.limits.drop_pane(pane);
        self.notices.drop_pane(pane);
        self.surface_banners.drop_pane(pane);
        self.close_overlay_of(pane, cx);
        self.close_search_of(pane, cx);
        if self.detached_chats.remove_by_window_id(window_id).is_some() {
            cx.notify();
        }
    }

    /// The hosts of the popped-out chat in `window` follow it: its overlay,
    /// its cost cap, and what its rows and cards read.
    pub(crate) fn sync_detached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        let at = PaneId::Window(id);
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        crate::limits::follow(self, at, cx);
        crate::overlays::sync_window(self, at, window, cx);
        crate::card_host::sync_window(self, &pane, cx);
        crate::status::sync_transcript(self, at, cx);
        if let Some(view) = &pane.view {
            crate::row_host::sync(self, at, view, cx);
        }
        crate::notifications::sync(self, cx);
        crate::chat_banners::sync_pane_notices(self, at, cx);
        crate::chat_surface_banners::sync_recap(self, at, window, cx);
        crate::chat_surface_banners::sync_feedback(self, at, window, cx);
        let facts = NoticeFacts::of(self, &pane, cx);
        let zen = self.state.focus() == crate::nav::FocusLevel::Zen;
        let size = self.chat_size();
        if let Some(view) = self.detached_view(id) {
            view.update(cx, |v, cx| {
                v.set_notices(facts, cx);
                v.set_zen(zen, cx);
                v.set_chat_size(size, cx);
            });
        }
        crate::window_rail::sync(self, &pane, window, cx);
    }

    /// Propagate theme updates from the main shell to any open detached windows.
    pub(crate) fn sync_detached_themes(&self, cx: &mut Context<Self>) {
        let theme = self.theme;
        for entry in self.detached_chats.values() {
            entry.view.update(cx, |v, cx| v.set_theme(theme, cx));
        }
    }

    /// The rate-limit warning threshold into the open detached windows.
    pub(crate) fn sync_detached_rate_limits(&self, cx: &mut Context<Self>) {
        let pct = self.rate_limit_warning_pct();
        for entry in self.detached_chats.values() {
            entry.view.update(cx, |v, cx| v.set_rate_limit_pct(pct, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_window_paths_and_urls() {
        assert_eq!(
            chat_window_path("wks_3f2a9c81d0e4"),
            "/wks_3f2a9c81d0e4/chat"
        );
        assert_eq!(
            chat_window_url("wks_3f2a9c81d0e4", "sess-1"),
            "/wks_3f2a9c81d0e4/chat?session=sess-1"
        );
        assert!(is_chat_window_path("/wks_3f2a9c81d0e4/chat"));
        assert!(is_chat_window_path("/wks_3f2a9c81d0e4/chat/"));
        assert!(!is_chat_window_path("/wks_3f2a9c81d0e4"));
        assert!(!is_chat_window_path("/wks_3f2a9c81d0e4/git"));
        assert!(!is_chat_window_path("/wks_/chat"));
        assert!(!is_chat_window_path("/wks_ZZZZ/chat"));
        assert!(!is_chat_window_path("/customize/cust_abc123/chat/window"));
    }

    #[test]
    fn chat_window_options_uses_frameless_chrome_and_min_size() {
        let opts = chat_window_options(Some("My Session".into()), None);
        assert_eq!(
            opts.window_min_size,
            Some(size(px(CHAT_WINDOW_MIN_WIDTH), px(CHAT_WINDOW_MIN_HEIGHT)))
        );
        assert!(opts.app_owns_titlebar_drag);
        let tb = opts.titlebar.expect("detached window has titlebar options");
        assert_eq!(tb.title.as_deref(), Some("My Session"));
        assert!(tb.appears_transparent);
        assert_eq!(tb.traffic_light_position, Some(point(px(12.), px(10.))));
    }
}
