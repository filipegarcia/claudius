//! Split view — two chats side by side in one window (U40;
//! `lib/client/split-view.ts`, `lib/client/chat-pane.ts`).
//!
//! The primary (left) pane keeps everything it always owned: the tab strip,
//! `?session=` in the route, the persisted open-tab list, and the right rail.
//! The split (right) pane is a second, fully independent chat bound to another
//! session from the same strip — with its own [`LiveChat`] (SSE stream, tab id,
//! write lock), its own [`ComposerView`] (draft), its own [`TranscriptView`],
//! and its own [`ChatPrompts`] / overlays.
//!
//! Persistence matches `lib/client/split-view.ts`:
//! - `claudius.splitView.session.<workspaceId>` — the remembered split session
//!   per workspace.
//! - `claudius.splitView.ratio` — the global primary-pane width fraction,
//!   clamped to `[0.2, 0.8]` (default `0.5`).

use std::sync::Arc;

use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_client::effect::Effect as ChatEffect;
use claudius_composer::ComposerView;
use claudius_panels::{GoalBannerView, RailEvent, RailTarget};
use claudius_prompts::{ChatPrompts, PromptSource};
use futures::StreamExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, Subscription, Window,
};

use crate::chat::{ChatPage, ChatSync, LiveChat};
use crate::pane::{Claim, PaneId};
use crate::rail::LiveRail;
use crate::route::{Route, WorkspacePage};
use crate::shell::{ChatSlot, PAGE_ORIGIN, Shell};
use crate::tab_store::TabPage;
use crate::targets::LiveComposer;
use crate::transcripts::LiveTranscripts;

/// Per-workspace split session key prefix (`SESSION_KEY_PREFIX`).
pub const SPLIT_SESSION_KEY_PREFIX: &str = "claudius.splitView.session.";
/// Global primary-pane ratio key (`RATIO_KEY`).
pub const SPLIT_RATIO_KEY: &str = "claudius.splitView.ratio";

/// Neither pane may be squeezed below this share of the split area.
pub const SPLIT_RATIO_MIN: f64 = 0.2;
pub const SPLIT_RATIO_MAX: f64 = 0.8;
pub const SPLIT_RATIO_DEFAULT: f64 = 0.5;
/// Keyboard arrow step on the focused split divider (5%).
pub const SPLIT_RATIO_STEP: f64 = 0.05;

/// Which pane of the in-window split view (`SplitPaneId`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitPaneId {
    #[default]
    Primary,
    Split,
}

impl SplitPaneId {
    pub const fn as_str(self) -> &'static str {
        match self {
            SplitPaneId::Primary => "primary",
            SplitPaneId::Split => "split",
        }
    }
}

/// Which chat surface a component renders inside of (`ChatPaneVariant`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatPaneVariant {
    #[default]
    Main,
    Split,
    Window,
}

/// What a click on tab `id` does while split view may be open (`TabSelectAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabSelectAction {
    /// Tab is already visible in `pane` — move focus there without switching.
    Focus(SplitPaneId),
    /// Open the tab in `pane`.
    Switch(SplitPaneId),
}

/// `sessionKey(contextId)`: the `localStorage` key for a workspace's split tab.
pub fn split_session_key(context_id: &str) -> String {
    format!("{SPLIT_SESSION_KEY_PREFIX}{context_id}")
}

/// `clampSplitRatio(ratio)`: clamp a primary-pane width fraction into
/// `[SPLIT_RATIO_MIN, SPLIT_RATIO_MAX]`; non-finite values reset to 50/50.
pub fn clamp_split_ratio(ratio: f64) -> f64 {
    if !ratio.is_finite() {
        return SPLIT_RATIO_DEFAULT;
    }
    ratio.clamp(SPLIT_RATIO_MIN, SPLIT_RATIO_MAX)
}

/// `ratioFromPointer(clientX, left, width)`: primary-pane fraction for a
/// divider dragged to `client_x` inside `[left, left + width)`. Degenerate
/// widths keep the default.
pub fn ratio_from_pointer(client_x: f64, left: f64, width: f64) -> f64 {
    if !width.is_finite() || width <= 0.0 {
        return SPLIT_RATIO_DEFAULT;
    }
    clamp_split_ratio((client_x - left) / width)
}

/// `resolveTabSelect`: VS Code's editor-group rule adapted to one shared strip.
/// A tab already on screen moves focus to the pane showing it; any other tab
/// opens in whichever pane has focus.
pub fn resolve_tab_select(
    id: &str,
    primary_id: Option<&str>,
    split_id: Option<&str>,
    focused: SplitPaneId,
) -> TabSelectAction {
    let Some(split_id) = split_id else {
        return TabSelectAction::Switch(SplitPaneId::Primary);
    };
    if id == split_id {
        return TabSelectAction::Focus(SplitPaneId::Split);
    }
    if primary_id == Some(id) {
        return TabSelectAction::Focus(SplitPaneId::Primary);
    }
    TabSelectAction::Switch(focused)
}

/// `pickSplitCandidate(tabs, primaryId)`: the tab a freshly opened split should
/// show when the user didn't pick one (toolbar button / `⌘\`). Prefers the tab
/// right after the primary's, else the one before it, else any other tab.
/// `None` means nothing else is open — the caller starts a new session instead.
pub fn pick_split_candidate(tabs: &[String], primary_id: Option<&str>) -> Option<String> {
    let first_other = tabs.iter().find(|t| Some(t.as_str()) != primary_id)?;
    let Some(idx) = primary_id.and_then(|p| tabs.iter().position(|t| t == p)) else {
        return Some(first_other.clone());
    };
    if let Some(after) = tabs.get(idx + 1) {
        return Some(after.clone());
    }
    if let Some(before) = idx.checked_sub(1).and_then(|i| tabs.get(i)) {
        return Some(before.clone());
    }
    Some(first_other.clone())
}

/// Runtime state for the secondary (right-hand) split pane owned by [`crate::shell::Shell`].
#[derive(Default)]
pub(crate) struct SplitPaneState {
    /// Which pane currently receives keyboard shortcuts & composer focus.
    pub(crate) focused: SplitPaneId,
    /// True while a freshly opened split (with no second tab) is booting a new
    /// session on its own [`LiveChat`].
    pub(crate) new_pending: bool,
    /// The session the status line's Clear left: its tab goes once the new
    /// one is here.
    pub(crate) cleared: Option<String>,
    /// The main pane's only tab, on its way here: until the main pane has its
    /// new session, both would show it (GF521).
    pub(crate) moving: Option<String>,
    /// Last measured split-area geometry (window px) for divider drags.
    pub(crate) area_left: f32,
    pub(crate) area_width: f32,
    /// True while the user is dragging the split divider.
    pub(crate) dragging: bool,
    /// Live ratio while dragging (committed to `LocalStore` on pointer up).
    pub(crate) drag_ratio: Option<f64>,
    /// Focus handle for the keyboard-accessible `SplitDivider` separator.
    pub(crate) divider_focus: Option<FocusHandle>,
    /// Independent live chat for the split pane (own SSE stream, tab id, write lock).
    pub(crate) chat: Option<ChatSlot>,
    /// Split pane's live transcript source (when over a live backend).
    pub(crate) live_transcripts: Option<LiveTranscripts>,
    /// Split pane's live composer target (when over a live backend).
    pub(crate) live_composer: Option<Arc<LiveComposer>>,
    /// Split pane's composer view (independent draft & focus).
    pub(crate) composer: Option<Entity<ComposerView>>,
    /// The pane's status line (over a live backend), and its chat.
    pub(crate) status: crate::status::LiveStatus,
    pub(crate) status_view: Option<Entity<claudius_status::StatusLineView>>,
    pub(crate) status_subs: Vec<Subscription>,
    /// The session header's goal row, and what it reads.
    pub(crate) goal: Option<SplitGoal>,
    /// The pane's own dictation.
    pub(crate) voice: crate::composer_host::PaneVoice,
    /// Subscription to the split composer's slash/host events.
    pub(crate) composer_sub: Option<Subscription>,
    /// Split pane's live prompt source (when over a live backend).
    pub(crate) prompt_source: Option<Arc<dyn PromptSource>>,
    /// Per-session prompt views for the split pane.
    pub(crate) prompts: Vec<(String, ChatPrompts)>,
    /// Recently shown transcript views for the split pane.
    pub(crate) chat_views: Vec<(String, Entity<TranscriptView>)>,
    /// `titleEditNonce` for the split pane (`session.focusTitle` while split focused).
    pub(crate) title_edit: u64,
    /// The session the user just put here (`requestClaim`).
    pub(crate) claim: Option<Claim>,
}

pub(crate) struct SplitGoal {
    view: Entity<GoalBannerView>,
    target: Arc<dyn RailTarget>,
    _sub: Subscription,
}

impl SplitPaneState {
    pub(crate) fn goal_view(&self) -> Option<Entity<GoalBannerView>> {
        self.goal.as_ref().map(|g| g.view.clone())
    }

    /// Current effective split ratio: live drag ratio if dragging, else stored.
    pub(crate) fn effective_ratio(&self, stored: f64) -> f64 {
        self.drag_ratio.unwrap_or(stored)
    }

    /// Drop the split pane's live chat and its per-pane views when split closes
    /// or a document load tears down chats.
    pub(crate) fn teardown_chat(&mut self) {
        self.chat = None;
        if let Some(l) = &self.live_transcripts {
            l.set_chat(None);
        }
        self.status.set_chat(None);
        self.cleared = None;
        self.new_pending = false;
        self.moving = None;
        self.claim = None;
    }

    /// The chat page went, or another workspace's came.
    pub(crate) fn page_left(&mut self) {
        self.new_pending = false;
        self.moving = None;
        self.focused = SplitPaneId::Primary;
    }
}

/// Kept split transcript/prompt views (matches `KEPT_CHAT_VIEWS` in `shell.rs`).
const KEPT_SPLIT_VIEWS: usize = 8;

impl Shell {
    /// The session currently shown in the split (right-hand) pane, derived
    /// from the per-workspace persisted id once the strip is hydrated and
    /// still lists it, and never equal to the primary pane's bound session.
    pub fn split_session_id(&self) -> Option<String> {
        let ws = self.state.chat_workspace()?;
        let strip = self.state.strip(&ws.id)?;
        if !strip.is_hydrated() {
            return None;
        }
        let stored = self.store.split_session(&ws.id)?;
        if strip.bound() == Some(stored.as_str()) {
            return None;
        }
        if !strip.tabs().iter().any(|t| t == &stored) {
            return None;
        }
        Some(stored)
    }

    /// Whether the main pane's tab still waits for its place in the split
    /// pane: its new session is on its way, and hasn't failed.
    fn split_is_moving(&self) -> bool {
        self.split.moving.is_some()
            && !self.live_chat().is_some_and(|c| {
                let s = c.state();
                s.create_error.is_some() && !s.catching_up
            })
    }

    /// Whether the split view is currently open on the chat route.
    pub fn split_open(&self) -> bool {
        self.state.on_chat()
            && !self.state.is_checking_workspace()
            && (self.split_session_id().is_some() || self.split.new_pending)
    }

    /// Which pane currently has focus (always `Primary` when split is closed).
    pub fn focused_pane(&self) -> SplitPaneId {
        if self.split_open() {
            self.split.focused
        } else {
            SplitPaneId::Primary
        }
    }

    /// Whether `pane` is active for window-level shortcuts and composer
    /// auto-focus (`ChatPane.active`).
    pub fn is_pane_active(&self, pane: SplitPaneId) -> bool {
        !self.split_open() || self.split.focused == pane
    }

    /// Current primary-pane width fraction (live drag ratio if dragging, else
    /// persisted ratio).
    pub fn split_ratio(&self) -> f64 {
        self.split.effective_ratio(self.store.split_ratio())
    }

    /// The split pane's independent [`LiveChat`], if mounted.
    pub fn split_live_chat(&self) -> Option<&LiveChat> {
        self.split.chat.as_ref().map(|c| &c.chat)
    }

    /// The split pane's composer view, once created.
    pub fn split_composer(&self) -> Option<Entity<ComposerView>> {
        self.split.composer.clone()
    }

    /// The split pane's shown session id while on the chat route.
    pub fn split_chat_tab(&self) -> Option<String> {
        if !self.state.on_chat() || self.state.is_checking_workspace() {
            return None;
        }
        self.split_session_id()
    }

    /// Whether the split pane has a transcript to draw for `session_id`.
    pub fn has_split_transcript(&self, session_id: &str) -> bool {
        if let Some(live) = &self.split.live_transcripts {
            live.read(session_id, &mut |_| {})
        } else {
            self.transcripts.read(session_id, &mut |_| {})
        }
    }

    /// The split pane's transcript view for `tab_id`, if created.
    pub fn split_chat_view(&self, tab_id: &str) -> Option<Entity<TranscriptView>> {
        self.split
            .chat_views
            .iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, v)| v.clone())
    }

    /// The split pane's prompt cards for `tab_id`, if created.
    pub fn split_chat_prompts(&self, tab_id: &str) -> Option<ChatPrompts> {
        if self.split_live_chat().is_some_and(|c| c.is_resting()) {
            return None;
        }
        self.split
            .prompts
            .iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, p)| p.clone())
    }

    /// `titleEditNonce` for the split pane (`session.focusTitle` while split focused).
    pub fn split_title_edit_nonce(&self) -> u64 {
        self.split.title_edit
    }

    /// Focus handle for the keyboard-accessible split divider separator.
    pub(crate) fn split_divider_focus(&self) -> Option<FocusHandle> {
        self.split.divider_focus.clone()
    }

    /// The user is in `pane` (a press or the focus in it): the shortcuts go
    /// to its chat.
    pub fn set_active_pane(&mut self, pane: SplitPaneId, cx: &mut Context<Self>) {
        if self.split.focused != pane {
            self.split.focused = pane;
            cx.notify();
        }
    }

    /// Move to `pane`, the caret with it (`focusPane`): its box takes the
    /// focus on the next frame.
    pub fn focus_pane(&mut self, pane: SplitPaneId, cx: &mut Context<Self>) {
        self.set_active_pane(pane, cx);
        let composer = match pane {
            SplitPaneId::Primary => self.composer(),
            SplitPaneId::Split => self.split_composer(),
        };
        if let Some(c) = composer {
            c.update(cx, |c, cx| c.focus_box(cx));
        }
    }

    /// Show `id` in the split pane (opening split view if needed), mirroring
    /// `openInSplit` in `ChatSurface.tsx`.
    pub fn open_in_split(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.state.chat_workspace().map(|w| w.id.clone()) else {
            return;
        };
        let primary_id = self
            .state
            .strip(&ws)
            .and_then(|s| s.bound())
            .map(str::to_owned);
        if primary_id.as_deref() == Some(id) {
            // Moving the primary pane's own session to the split pane: primary
            // takes what the split was showing (swap), else a neighbor, else a
            // fresh session.
            let current = self.split_session_id();
            let tabs: Vec<String> = self
                .state
                .strip(&ws)
                .map(|s| s.tabs().to_vec())
                .unwrap_or_default();
            let next = current.or_else(|| pick_split_candidate(&tabs, Some(id)));
            self.split.moving = next.is_none().then(|| id.to_owned());
            if let Some(next_id) = next {
                self.claim = Some(Claim::new(&next_id, cx));
                self.update_state(cx, |s| s.select_tab(&next_id));
            } else {
                self.update_state(cx, |s| s.new_tab());
            }
        } else {
            self.split.moving = None;
        }
        self.store.set_split_session(&ws, Some(id));
        self.split.new_pending = false;
        self.split.focused = SplitPaneId::Split;
        self.sync_split_chat(cx);
        self.split.claim = Some(Claim::new(id, cx));
        cx.notify();
    }

    /// Close split view (`closeSplit` in `ChatSurface.tsx`). The tab stays
    /// open in the strip and focus returns to the primary pane.
    pub fn close_split(&mut self, cx: &mut Context<Self>) {
        if let Some(ws) = self.state.chat_workspace().map(|w| w.id.clone()) {
            self.store.set_split_session(&ws, None);
        }
        self.split.teardown_chat();
        self.split.dragging = false;
        self.split.drag_ratio = None;
        self.focus_pane(SplitPaneId::Primary, cx);
        cx.notify();
    }

    /// Toolbar split button / `⌘\` (`view.splitChat`): close split if open,
    /// else open the next candidate tab (or create a fresh session in the
    /// split pane when only one tab is open).
    pub fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if !self.state.on_chat() || self.state.is_checking_workspace() {
            return;
        }
        if self.split_open() {
            self.close_split(cx);
            return;
        }
        let Some(ws) = self.state.chat_workspace().map(|w| w.id.clone()) else {
            return;
        };
        let (tabs, primary_id) = self
            .state
            .strip(&ws)
            .map(|s| (s.tabs().to_vec(), s.bound().map(str::to_owned)))
            .unwrap_or_default();
        if let Some(candidate) = pick_split_candidate(&tabs, primary_id.as_deref()) {
            self.open_in_split(&candidate, cx);
        } else if self.state.is_live_chat() {
            self.split.new_pending = true;
            self.split.focused = SplitPaneId::Split;
            self.sync_split_chat(cx);
            cx.notify();
        } else {
            let fut = self.data.create_session(&ws);
            let ws_id = ws.clone();
            cx.spawn(async move |this, cx| {
                if let Ok(session) = fut.await {
                    this.update(cx, |this, cx| {
                        let effects = this.state.add_split_tab(&ws_id, &session);
                        this.run(effects, cx);
                        this.open_in_split(&session, cx);
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// VS Code-style tab selection (`resolveTabSelect`): clicking a tab
    /// already visible in either pane focuses that pane without duplicating or
    /// switching; clicking any other tab opens it in the currently focused pane.
    ///
    /// A click on a tab whose resume failed tries again (GF302).
    pub fn select_tab_routed(&mut self, id: &str, cx: &mut Context<Self>) {
        // Back on the tab itself: it stays where it is.
        self.split.moving = None;
        // The active tab, scrolled away or listed as hidden, comes back into
        // view (`revealActive`; GF100).
        let strip = self.state.chat_workspace().map(|ws| ws.id.clone());
        let strip = strip.and_then(|ws| self.state.strip(&ws));
        if strip.is_some_and(|s| s.active() == Some(id)) {
            self.chrome.tab_scroll.manual_scroll = false;
            self.refit();
            cx.notify();
        }
        for slot in [&mut self.chat, &mut self.split.chat].into_iter().flatten() {
            let failed = slot
                .chat
                .resting()
                .is_some_and(|r| r.session == id && r.error.is_some());
            if failed {
                let seq = slot.chat.switch_to(id);
                slot.sync.switching(seq);
            }
        }
        let primary_id = self.chat_tab();
        let split_id = self.split_session_id();
        match resolve_tab_select(
            id,
            primary_id.as_deref(),
            split_id.as_deref(),
            self.focused_pane(),
        ) {
            TabSelectAction::Focus(pane) => {
                self.overflow_open = false;
                if pane == SplitPaneId::Primary {
                    self.update_state(cx, |s| s.select_tab(id));
                }
                self.focus_pane(pane, cx);
            }
            TabSelectAction::Switch(SplitPaneId::Primary) => {
                let reclick = self.is_active_tab(id);
                self.update_state(cx, |s| s.select_tab(id));
                if reclick {
                    self.mark_tab_read(id, cx);
                }
            }
            TabSelectAction::Switch(SplitPaneId::Split) => {
                self.overflow_open = false;
                self.open_in_split(id, cx);
            }
        }
    }

    /// Close a tab while respecting split view: closing the split pane's tab
    /// closes the split view; closing the primary pane's tab skips the split
    /// pane's session when picking a neighbor (unless it is the last tab).
    pub fn close_tab_routed(&mut self, id: &str, cx: &mut Context<Self>) {
        self.split.moving = None;
        if self.split_session_id().as_deref() == Some(id) {
            self.close_split(cx);
            self.update_state(cx, |s| s.close_tab(id));
            return;
        }
        let skip = self.split_session_id();
        self.update_state(cx, |s| s.close_tab_skipping(id, skip.as_deref()));
        // If closing the primary tab caused the primary pane to take the
        // split's session (last tab left), collapse the split cleanly.
        if self.split_session_id().is_none() && !self.split.new_pending {
            self.split.teardown_chat();
            self.split.focused = SplitPaneId::Primary;
        }
    }

    /// `⌘W` (`tab.close`): closes the tab in whichever pane is focused.
    pub fn close_focused_tab(&mut self, cx: &mut Context<Self>) {
        let target = if self.focused_pane() == SplitPaneId::Split {
            self.split_session_id().or_else(|| self.chat_tab())
        } else {
            self.chat_tab()
        };
        if let Some(id) = target {
            self.close_tab_routed(&id, cx);
        }
    }

    // ---- SplitDivider interaction ------------------------------------------

    pub(crate) fn set_split_area_bounds(&mut self, left: f32, width: f32) {
        self.split.area_left = left;
        self.split.area_width = width;
    }

    pub(crate) fn start_split_divider_drag(&mut self, cx: &mut Context<Self>) {
        self.split.dragging = true;
        self.split.drag_ratio = Some(self.store.split_ratio());
        cx.notify();
    }

    pub(crate) fn drag_split_divider(&mut self, x: f32, cx: &mut Context<Self>) -> bool {
        if !self.split.dragging {
            return false;
        }
        let next = ratio_from_pointer(
            f64::from(x),
            f64::from(self.split.area_left),
            f64::from(self.split.area_width),
        );
        self.split.drag_ratio = Some(next);
        cx.notify();
        true
    }

    pub(crate) fn end_split_divider_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.split.dragging {
            return false;
        }
        self.split.dragging = false;
        if let Some(r) = self.split.drag_ratio.take() {
            self.store.set_split_ratio(r);
        }
        cx.notify();
        true
    }

    pub fn reset_split_ratio(&mut self, cx: &mut Context<Self>) {
        self.split.dragging = false;
        self.split.drag_ratio = None;
        self.store.set_split_ratio(SPLIT_RATIO_DEFAULT);
        cx.notify();
    }

    pub fn nudge_split_ratio(&mut self, delta: f64, cx: &mut Context<Self>) {
        let next = clamp_split_ratio(self.split_ratio() + delta);
        self.split.drag_ratio = None;
        self.store.set_split_ratio(next);
        cx.notify();
    }

    // ---- Independent LiveChat & per-pane views -----------------------------

    /// Mount, switch, or unmount the split pane's independent [`LiveChat`].
    pub(crate) fn sync_split_chat(&mut self, cx: &mut Context<Self>) {
        if !self.state.is_live_chat() {
            return;
        }
        let want_ws = match self.state.route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } if self.state.is_loaded(id) && !self.state.is_checking_workspace() => {
                Some(id.clone())
            }
            _ => None,
        };
        let split_id = self.split_session_id();
        if split_id.is_some()
            && let Some(id) = self.split.moving.take()
        {
            self.split.claim = Some(Claim::new(&id, cx));
        }
        let want = want_ws.filter(|_| split_id.is_some() || self.split.new_pending);
        if self.split.chat.as_ref().map(|c| &c.workspace) != want.as_ref() {
            self.split.chat = None;
            if let Some(ws) = want {
                self.mount_split_chat(&ws, split_id.as_deref(), cx);
            }
        }
        if let Some(l) = &self.split.live_transcripts {
            l.set_chat(self.split.chat.as_ref().map(|c| c.chat.clone()));
        }
        (self.split.status).set_chat(self.split.chat.as_ref().map(|c| c.chat.clone()));
        // If the split pane is already mounted and switched to another tab,
        // drive its independent LiveChat to that session.
        let Some(target_id) = split_id else {
            return;
        };
        let switched = self
            .split
            .chat
            .as_mut()
            .and_then(|slot| slot.sync.on_strip(Some(target_id.as_str())));
        if let Some(id) = switched
            && let Some(slot) = self.split.chat.as_mut()
        {
            let seq = slot.chat.switch_to(&id);
            slot.sync.switching(seq);
            self.split.cleared = None;
        }
    }

    fn mount_split_chat(&mut self, ws: &str, session_id: Option<&str>, cx: &mut Context<Self>) {
        let pathname = format!("/{ws}");
        let href = match session_id {
            Some(id) => format!("{PAGE_ORIGIN}{pathname}?session={id}"),
            None => format!("{PAGE_ORIGIN}{pathname}?new=1"),
        };
        // Isolated TabPage so the split pane never touches the primary boot
        // guard markers; the write lanes are the window's (GF520).
        let page = TabPage {
            lanes: self.tab.lanes(),
            ..TabPage::new()
        };
        let Some(ChatPage { chat, mut ui }) = self.data.open_chat_on(ws, &href, &pathname, page)
        else {
            return;
        };
        if self.window_hidden {
            chat.set_hidden(true);
        }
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
                    .update(cx, |this, cx| this.on_split_chat(&workspace, next, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.split.chat = Some(ChatSlot {
            workspace: ws.to_owned(),
            chat,
            sync: ChatSync::new(session_id.map(str::to_owned)),
            _task: task,
        });
    }

    /// Handle snapshots and effects from the split pane's independent
    /// [`LiveChat`]. Explicitly ignores `ReplaceUrl` / `AssignUrl` so the
    /// secondary pane never mutates the main route or announces `session-bound`.
    fn on_split_chat(&mut self, ws: &str, effect: Option<ChatEffect>, cx: &mut Context<Self>) {
        let Some(slot) = self.split.chat.as_mut().filter(|c| c.workspace == ws) else {
            return;
        };
        match effect {
            None => {
                if let Some(id) = slot.sync.on_snapshot(&slot.chat.snapshot()) {
                    // The split pane bound a session on its own (e.g. fresh
                    // split session or /clear): add it to the strip and persist
                    // it as the workspace's split session without moving the
                    // primary pane.
                    self.split.new_pending = false;
                    self.store.set_split_session(ws, Some(&id));
                    let effects = self.state.add_split_tab(ws, &id);
                    self.run(effects, cx);
                    let main = self.chat_tab();
                    if let Some(old) = self.split.cleared.take()
                        && old != id
                        && main.as_ref() != Some(&old)
                    {
                        let effects = self.state.drop_tab(&old);
                        self.run(effects, cx);
                    }
                }
                if let Some(l) = &self.split.live_transcripts {
                    l.changed();
                }
                self.split.status.changed();
                if let Some(slot) = &self.split.chat {
                    Claim::check(&mut self.split.claim, &slot.chat, cx);
                }
                crate::limits::follow(self, PaneId::Split, cx);
                cx.notify();
            }
            // Secondary pane NEVER updates the main route or reloads the page.
            Some(ChatEffect::ReplaceUrl { .. } | ChatEffect::AssignUrl { .. }) => {}
            Some(ChatEffect::ConsoleWarn { text }) => eprintln!("[split-chat] {text}"),
            Some(ChatEffect::BadPayload { error }) => {
                eprintln!(
                    "[split-chat] bad SSE payload: {}: {}",
                    error.name, error.message
                )
            }
            Some(ChatEffect::UnhandledRejection { error }) => {
                eprintln!("[split-chat] unhandled rejection: {error}")
            }
            // The banners' (the survey's reply).
            Some(e @ ChatEffect::ActionResolved { .. }) => {
                crate::chat_surface_banners::on_action_resolved(self, PaneId::Split, &e, cx);
            }
            Some(_) => {}
        }
    }

    /// Sync the split pane's transcript view, composer, prompt cards, and
    /// divider focus handle on each render.
    pub(crate) fn sync_split_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split.divider_focus.is_none() {
            self.split.divider_focus = Some(cx.focus_handle().tab_stop(true));
        }
        // Clean up stale persisted split session if the strip hydrated and the
        // remembered session was closed or taken over by the primary pane.
        if let Some(ws) = self.state.chat_workspace().map(|w| w.id.clone())
            && let Some(strip) = self.state.strip(&ws)
            && strip.is_hydrated()
            && self.store.split_session(&ws).is_some()
            && self.split_session_id().is_none()
            && !self.split.new_pending
            && !self.split_is_moving()
        {
            self.store.set_split_session(&ws, None);
            self.split.teardown_chat();
            self.split.focused = SplitPaneId::Primary;
        }
        if !self.split_open() {
            // Closed, or off the chat page: PromptInput unmounted (GF393).
            // What it held goes to its session's draft, and its overlay goes.
            self.close_overlay_of(PaneId::Split, cx);
            self.split.goal = None;
            if let Some(c) = &self.split.composer {
                c.update(cx, |c, cx| {
                    c.set_page(None, window, cx);
                    c.set_session(None, window, cx);
                });
            }
            return;
        }
        self.sync_split_status(window, cx);
        self.sync_split_goal(window, cx);
        self.sync_split_chat_view(cx);
        self.sync_split_composer(window, cx);
        self.sync_split_chat_prompts(cx);
        // The pane's live ask after its transcript's rows (T07b2b).
        if let Some(tab) = self.split_chat_tab()
            && let Some(view) = self.split_chat_view(&tab)
        {
            let inline = self.split_chat_prompts(&tab).map(|p| p.inline);
            view.update(cx, |v, cx| v.set_tail(inline, cx));
        }
    }

    /// The pane's status line over its own chat, as `sync_status_view` keeps
    /// the main pane's.
    fn sync_split_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.split_chat_tab();
        if tab.is_none() || self.split.live_transcripts.is_none() {
            return;
        }
        let workspace = self.state.chat_workspace().map(|w| w.id.clone());
        let host = crate::status::host_of(self, workspace.as_deref(), tab, false);
        let theme = self.theme;
        if let Some(v) = &self.split.status_view {
            return v.update(cx, |v, cx| {
                v.set_theme(theme, cx);
                v.set_host(host, cx);
            });
        }
        let target = Arc::new(self.split.status.clone());
        let shell = cx.entity().downgrade();
        let view = crate::status::view(shell, PaneId::Split, target, theme, host, cx);
        self.split.status_subs = vec![
            cx.subscribe_in(&view, window, |this, _, ev, window, cx| {
                this.on_status_event_in(PaneId::Split, ev, window, cx)
            }),
            // The context warning follows it.
            cx.observe(&view, |_, _, cx| cx.notify()),
        ];
        self.split.status_view = Some(view);
    }

    /// The pane's goal row over its own chat, as `sync_rail_view` keeps the
    /// main pane's.
    fn sync_split_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.split_chat_tab();
        let (theme, size) = (self.theme, self.chat_size());
        let hidden = self.goal_prompt_hidden();
        if let Some(g) = &self.split.goal {
            g.target.show(tab.as_deref());
            return g.view.update(cx, |g, cx| {
                g.set_theme(theme, cx);
                g.set_chat_size(size, cx);
                g.sync_hidden(hidden, cx);
            });
        }
        let target: Arc<dyn RailTarget> = match self.split.live_composer.clone() {
            Some(c) => Arc::new(LiveRail::new(self.split.status.clone(), Some(c))),
            None => match self.fixture_rail() {
                Some(t) => t,
                None => return,
            },
        };
        target.show(tab.as_deref());
        let (t, hidden) = (target.clone(), hidden.then_some("1"));
        let view = cx.new(|cx| {
            let mut g = GoalBannerView::new(t, theme, hidden, cx);
            g.set_chat_size(size, cx);
            g
        });
        let _sub = cx.subscribe_in(&view, window, |this, _, ev, _, cx| match ev {
            RailEvent::Pref { value, .. } => this.set_goal_banner_hidden(value == "1", cx),
            RailEvent::Toast(text) => this.pane_toast(PaneId::Split, text.clone(), None, cx),
            _ => {}
        });
        self.split.goal = Some(SplitGoal { view, target, _sub });
    }

    fn sync_split_chat_view(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.split_chat_tab() else {
            return;
        };
        let theme = self.theme;
        let view = if let Some(i) = self.split.chat_views.iter().position(|(id, _)| *id == tab) {
            let entry = self.split.chat_views.remove(i);
            entry.1.update(cx, |v, cx| v.set_theme(theme, cx));
            let view = entry.1.clone();
            self.split.chat_views.push(entry);
            view
        } else {
            let source: Arc<dyn TranscriptSource> = match &self.split.live_transcripts {
                Some(l) => Arc::new(l.clone()),
                None => self.transcripts.clone(),
            };
            let on_action =
                crate::card_host::on_action(cx.entity().downgrade(), PaneId::Split, tab.clone());
            let on_row_action =
                crate::row_host::on_row_action(cx.entity().downgrade(), PaneId::Split);
            let on_pill_action =
                crate::pill_host::on_pill_action(cx.entity().downgrade(), PaneId::Split);
            let on_inject_draft =
                crate::card_host::on_inject_draft(cx.entity().downgrade(), PaneId::Split);
            let id = tab.clone();
            let view = cx.new(|cx| {
                let mut v = TranscriptView::new(source, id, theme, cx);
                v.set_on_action(on_action);
                v.set_on_row_action(on_row_action);
                v.set_on_pill_action(on_pill_action);
                v.set_on_inject_draft(on_inject_draft);
                v
            });
            self.split.chat_views.push((tab, view.clone()));
            if self.split.chat_views.len() > KEPT_SPLIT_VIEWS {
                self.split.chat_views.remove(0);
            }
            view
        };
        crate::card_host::sync(self, PaneId::Split, &view, cx);
        crate::webview_host::sync(self, &view, cx);
        crate::row_host::sync(self, PaneId::Split, &view, cx);
    }

    /// Focus reaching a pane's box, by Tab too, makes the pane the active one
    /// (`onFocusCapture`).
    pub(crate) fn watch_box_focus(
        &mut self,
        composer: &Entity<ComposerView>,
        pane: SplitPaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = composer.focus_handle(cx);
        cx.on_focus_in(&focus, window, move |this, _, cx| {
            if this.split_open() {
                this.set_active_pane(pane, cx);
            }
        })
        .detach();
    }

    /// A session goes from one pane's box to the other's: the box it leaves
    /// lets go first, so that its last typing is on its way to the draft
    /// before the other reads it (GF520).
    pub(crate) fn hand_over_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(main), Some(split)) = (self.composer(), self.split_composer()) else {
            return;
        };
        let main_to = self.chat_tab();
        let split_to = self.split_open().then(|| self.split_chat_tab()).flatten();
        for (composer, own, other) in [(main, &main_to, &split_to), (split, &split_to, &main_to)] {
            let has = composer.read(cx).model().session_id().map(str::to_owned);
            if has.is_some() && has != *own && has == *other {
                composer.update(cx, |c, cx| c.leave_session(window, cx));
            }
        }
    }

    fn sync_split_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target: Option<Arc<dyn claudius_composer::ComposerTarget>> = self
            .split
            .live_composer
            .clone()
            .map(|c| c as Arc<dyn claudius_composer::ComposerTarget>)
            .or_else(|| self.composer_target.clone());
        let Some(target) = target else {
            return;
        };
        let theme = self.theme;
        if self.split.composer.is_none() {
            let view = cx.new(|cx| ComposerView::new(target, theme, window, cx));
            let storage = Arc::new(self.tab_store().clone());
            let probe = crate::composer_host::focus_probe_for_pane(SplitPaneId::Split, cx);
            let max_height = self
                .store
                .get(claudius_composer::resize::STORAGE_KEY)
                .map(str::to_owned);
            view.update(cx, |v, cx| {
                v.set_session_storage(storage);
                v.set_focus_probe(probe);
                v.set_stored_max_height(max_height.as_deref(), cx);
            });
            self.split.composer_sub =
                Some(
                    cx.subscribe_in(&view, window, |this: &mut Shell, _, e, window, cx| {
                        this.on_composer_event(PaneId::Split, e, window, cx)
                    }),
                );
            self.watch_box_focus(&view, SplitPaneId::Split, window, cx);
            if let Some(live) = &self.split.live_composer {
                crate::composer_host::answers_from_the_box(live, &view, window, cx);
            }
            self.split.composer = Some(view);
        }
        let composer = self.split.composer.clone().expect("made above");
        let mic = self.microphone();
        let chat = self.split_live_chat().cloned();
        self.split.voice.sync(&composer, chat, &mic, cx);
        let tab = self.split_chat_tab();
        let host = self.composer_host_facts(PaneId::Split, cx);
        let page = self.chat_page();
        let chat_size = self.chat_size();
        composer.update(cx, |v, cx| {
            v.set_theme(theme, cx);
            v.set_chat_size(chat_size, cx);
            v.set_host_facts(host);
            v.set_page(page.as_deref(), window, cx);
            v.set_session(tab.as_deref(), window, cx);
        });
    }

    fn sync_split_chat_prompts(&mut self, cx: &mut Context<Self>) {
        let source = self
            .split
            .prompt_source
            .clone()
            .or_else(|| self.prompt_source.clone());
        let (Some(tab), Some(source)) = (self.split_chat_tab(), source) else {
            return;
        };
        let theme = self.theme;
        let chat_size = self.chat_size();
        if let Some(i) = self.split.prompts.iter().position(|(id, _)| *id == tab) {
            let entry = self.split.prompts.remove(i);
            entry.1.set_theme(theme, cx);
            entry.1.set_chat_size(chat_size, cx);
            self.split.prompts.push(entry);
            return;
        }
        let Some(target) = source.target(&tab) else {
            return;
        };
        let prompts = ChatPrompts::new(target, theme, cx);
        // The pane's own box, not the main one's.
        let probe = self
            .split
            .composer
            .as_ref()
            .map(crate::composer_host::composer_probe);
        prompts.overlays.update(cx, |v, _| {
            if let Some(probe) = probe {
                v.set_field_probe(probe);
            }
            v.set_split_ask(true);
        });
        prompts.set_chat_size(chat_size, cx);
        crate::composer_host::watch_cards(&prompts, tab.clone(), cx);
        self.split.prompts.push((tab, prompts));
        if self.split.prompts.len() > KEPT_SPLIT_VIEWS {
            self.split.prompts.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_tab_select_without_split_switches_primary() {
        assert_eq!(
            resolve_tab_select("b", Some("a"), None, SplitPaneId::Primary),
            TabSelectAction::Switch(SplitPaneId::Primary)
        );
    }

    #[test]
    fn resolve_tab_select_already_visible_focuses_pane() {
        assert_eq!(
            resolve_tab_select("b", Some("a"), Some("b"), SplitPaneId::Primary),
            TabSelectAction::Focus(SplitPaneId::Split)
        );
        assert_eq!(
            resolve_tab_select("a", Some("a"), Some("b"), SplitPaneId::Split),
            TabSelectAction::Focus(SplitPaneId::Primary)
        );
    }

    #[test]
    fn resolve_tab_select_other_tab_opens_in_focused_pane() {
        assert_eq!(
            resolve_tab_select("c", Some("a"), Some("b"), SplitPaneId::Primary),
            TabSelectAction::Switch(SplitPaneId::Primary)
        );
        assert_eq!(
            resolve_tab_select("c", Some("a"), Some("b"), SplitPaneId::Split),
            TabSelectAction::Switch(SplitPaneId::Split)
        );
    }

    #[test]
    fn pick_split_candidate_matches_ts_rules() {
        let abc: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let ab: Vec<String> = ["a", "b"].into_iter().map(String::from).collect();
        let a: Vec<String> = vec!["a".into()];
        let empty: Vec<String> = Vec::new();

        // Prefers the tab right after the primary's.
        assert_eq!(pick_split_candidate(&abc, Some("b")).as_deref(), Some("c"));
        // Falls back to the tab before it at the end of the strip.
        assert_eq!(pick_split_candidate(&abc, Some("c")).as_deref(), Some("b"));
        // Any other tab when primary isn't in the strip.
        assert_eq!(pick_split_candidate(&ab, Some("zzz")).as_deref(), Some("a"));
        assert_eq!(pick_split_candidate(&ab, None).as_deref(), Some("a"));
        // None when nothing else is open.
        assert_eq!(pick_split_candidate(&a, Some("a")), None);
        assert_eq!(pick_split_candidate(&empty, None), None);
    }

    #[test]
    fn split_ratio_clamps_and_handles_pointer() {
        assert_eq!(clamp_split_ratio(0.05), SPLIT_RATIO_MIN);
        assert_eq!(clamp_split_ratio(0.95), SPLIT_RATIO_MAX);
        assert_eq!(clamp_split_ratio(0.42), 0.42);
        assert_eq!(clamp_split_ratio(f64::NAN), SPLIT_RATIO_DEFAULT);
        assert_eq!(clamp_split_ratio(f64::INFINITY), SPLIT_RATIO_DEFAULT);

        assert_eq!(ratio_from_pointer(300.0, 100.0, 400.0), 0.5);
        assert_eq!(ratio_from_pointer(180.0, 100.0, 400.0), 0.2);
        assert_eq!(ratio_from_pointer(0.0, 100.0, 400.0), SPLIT_RATIO_MIN);
        assert_eq!(ratio_from_pointer(900.0, 100.0, 400.0), SPLIT_RATIO_MAX);
        assert_eq!(ratio_from_pointer(50.0, 0.0, 0.0), SPLIT_RATIO_DEFAULT);
    }
}
