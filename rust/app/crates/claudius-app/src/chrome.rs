//! The shell's chrome polish (U04c) on the [`Shell`]: the session tabs'
//! pointer drags ([`crate::tab_drag`]), the nav rail's glyph while the
//! chat works ([`crate::motion`]), and the narrow window's workspaces
//! drawer.
//!
//! **The drawer** (`SideNav.tsx` :178–194 and :430–458,
//! `WorkspaceSwitcher.tsx` :51–64, :165–177, :316–356). Below Tailwind's
//! `lg` (1024 px) the workspace rail is hidden and the nav rail's top tile
//! (the hamburger) toggles it as a drawer over the left edge, under the
//! title bar, with a dimming backdrop. Escape, a click on the backdrop,
//! any workspace or system tile, and any change of the page's pathname
//! close it (`switcherOpen`, cleared when `usePathname()` moves; a
//! `?session=` write keeps the pathname).
//!
//! **Keys** (U22d): Escape also closes the hidden tabs' menu
//! (SessionTabs.tsx:685-692: an outside click or Escape), giving the focus
//! back to its chevron when it was in the menu. `session.focusTitle` (⌘⌥T,
//! rebindable) bumps [`Shell::title_edit_nonce`] on the chat page while a
//! session is bound (ChatSurface.tsx:995-1009's `titleEditNonce`), which
//! opens the session header's rename editor (`RecapBanner`, U26: not drawn
//! yet).
//!
//! **Reduced motion** (U04l): [`App::set_reduce_motion`] follows the OS's
//! "Reduce motion" or the user-scope `prefersReducedMotion` setting
//! ([`crate::motion::reduce_motion`]). The setting is read as
//! `useReducedMotionSetting` reads it (`GET /api/settings?scope=user&cwd=`
//! for the chat's cwd, again when that cwd changes; a failed read keeps
//! the last answer), and follows the Settings page's saves. Window activation
//! refreshes the user setting. OS changes arrive independently via
//! display-option notifications (U04n).
//!
//! [`App::set_reduce_motion`]: gpui_kit::App::set_reduce_motion

use std::collections::BTreeMap;
use std::sync::Arc;

use claudius_composer::focus::WEB_PAGE;
use claudius_composer::rules::is_find_chord;
use claudius_settings::{Scope, SettingsData};
use gpui_kit::{
    Context, FocusHandle, KeyDownEvent, Pixels, ScrollDelta, ScrollEvent, ScrollHandle,
    Subscription, Task, Window, px,
};

use crate::motion::{C_INDEX, GLYPH_STEP, OsMotion, next_glyph, should_force_reduced_motion};
use crate::pane::PaneId;
use crate::shell::Shell;
use crate::tab_drag::{Pt, Rect, Release, StripPointer, TabDrag};

/// Tailwind's `lg` breakpoint (`--breakpoint-lg: 64rem`, 16 px a rem):
/// narrower windows hide the workspace rail behind the drawer.
pub const LG_BREAKPOINT_PX: f32 = 1024.;

/// Whether a viewport this wide is below `lg`.
pub fn is_narrow(width: Pixels) -> bool {
    width < px(LG_BREAKPOINT_PX)
}

/// The glyph's step and its ticker (`AnimatedGlyph`'s `i` and interval).
#[derive(Default)]
struct Glyph {
    index: Option<usize>,
    running: bool,
    ticker: Option<Task<()>>,
}

/// Reduced motion's two inputs and where they're read from (U04l).
#[derive(Default)]
struct Motion {
    /// The OS asks for reduced motion.
    os: bool,
    /// `prefersReducedMotion` forces it.
    forced: bool,
    settings: Option<Arc<dyn SettingsData>>,
    /// The cwd to read the setting for while no chat names one.
    fallback_cwd: String,
    /// The cwd the setting was last read for (the hook's `[cwd]`).
    read_for: Option<String>,
    /// The Settings page's saved `prefersReducedMotion`, as last seen.
    page_seen: Option<bool>,
    os_task: Option<Task<()>>,
    read_task: Option<Task<()>>,
    _page: Option<Subscription>,
}

/// The hidden tabs' menu's focus (U22d): its chevron, which Escape gives
/// the focus back to, and its first row, which a keyboard open focuses
/// (drawn deferred, the menu comes last in Tab order).
pub(crate) struct OverflowFocus {
    pub(crate) chevron: FocusHandle,
    pub(crate) first: FocusHandle,
}

/// Scroll state, along its axis, of the session tab strip (`SessionTabs.tsx`):
/// `view_left` and `view_width` are a column's top and height.
#[derive(Default)]
pub(crate) struct TabStripScroll {
    pub(crate) handle: ScrollHandle,
    pub(crate) scroll_x: f32,
    pub(crate) view_width: f32,
    pub(crate) view_left: f32,
    pub(crate) content_width: f32,
    pub(crate) manual_scroll: bool,
    pub(crate) last_active: Option<String>,
    pub(crate) fade_left: bool,
    pub(crate) fade_right: bool,
    /// The state is the column's.
    pub(crate) vertical: bool,
    /// Each tab's measured height in the column.
    pub(crate) heights: BTreeMap<String, f32>,
}

/// A frame at 60 Hz (`requestAnimationFrame`).
const FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// The chrome's state on the shell.
#[derive(Default)]
pub(crate) struct Chrome {
    pub(crate) pointer: StripPointer,
    /// The pathname the drawer was opened on (`switcherOpen`); it is open
    /// only while the page is still there.
    drawer_at: Option<String>,
    glyph: Glyph,
    motion: Motion,
    /// Made on the first render.
    pub(crate) overflow_focus: Option<OverflowFocus>,
    /// Focus handles for session tabs, keyed by tab id (U22d4).
    pub(crate) tab_focus: BTreeMap<String, FocusHandle>,
    /// `titleEditNonce`.
    title_edit: u64,
    /// `ctxMenu`: the strip's right-click menu, while it is open.
    pub(crate) tab_menu: Option<TabMenu>,
    /// The window's size as it opened: a resize closes it.
    tab_menu_in: Pt,
    /// Horizontal tab-strip scroll state (IntelliJ "scroll tabs" mode).
    pub(crate) tab_scroll: TabStripScroll,
    /// Keeps the strip scrolling while a tab is held at its end.
    edge_scroll: Option<gpui_kit::Task<()>>,
}

/// The session tabs' right-click menu (`ctxMenu`, SessionTabs.tsx): where
/// it opened (window px) and the tab under the pointer (`None`: the empty
/// strip).
#[derive(Clone, Debug, PartialEq)]
pub struct TabMenu {
    pub pos: Pt,
    pub tab: Option<String>,
}

/// The menu's box (`w-48`, and about the tallest menu: pin, close, the
/// separator, the placement header and its three options), which
/// `onStripContextMenu` keeps inside the window.
pub const TAB_MENU_W: f32 = 192.;
pub const TAB_MENU_H: f32 = 240.;

impl Shell {
    // ---- the drawer -------------------------------------------------------

    /// Whether the workspaces drawer is open (the hamburger's
    /// `aria-expanded`). It draws only in a narrow window.
    pub fn drawer_open(&self) -> bool {
        self.chrome.drawer_at.as_deref() == Some(self.state.route().pathname().as_str())
    }

    /// The hamburger: open or close the drawer.
    pub fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.chrome.drawer_at = if self.drawer_open() {
            None
        } else {
            Some(self.state.route().pathname())
        };
        cx.notify();
    }

    /// `closeMobileIfOpen` / `onCloseMobile`.
    pub fn close_drawer(&mut self, cx: &mut Context<Self>) {
        if self.chrome.drawer_at.take().is_some() {
            cx.notify();
        }
    }

    // ---- the keys (U22d) ----------------------------------------------------

    /// `titleEditNonce` (ChatSurface.tsx:964-967): how many times
    /// `session.focusTitle` asked the session header to open its rename
    /// editor. `RecapBanner` (U26) opens it on each new value.
    pub fn title_edit_nonce(&self) -> u64 {
        self.chrome.title_edit
    }

    /// The `session.focusTitle` listener (ChatSurface.tsx:999-1009): on the
    /// chat page, while a session is bound (`session.sessionId`), bumps the
    /// active pane's nonce; whether it did (the TS's `preventDefault`).
    fn focus_title(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.state.on_chat() {
            return false;
        }
        if self.focused_pane() == crate::split_view::SplitPaneId::Split {
            if self.split_chat_tab().is_some() {
                self.split.title_edit += 1;
                cx.notify();
                return true;
            }
            return false;
        }
        let bound = self
            .state
            .chat_workspace()
            .and_then(|ws| self.state.strip(&ws.id))
            .is_some_and(|s| s.bound().is_some());
        if bound {
            self.chrome.title_edit += 1;
            cx.notify();
        }
        bound
    }

    /// Escape on the hidden tabs' menu (SessionTabs.tsx:691): closes it,
    /// and gives the focus back to the chevron when it was in the menu.
    fn escape_overflow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inside = window
            .context_stack()
            .iter()
            .any(|c| c.contains(crate::nav::HIDDEN_TABS_CONTEXT));
        self.overflow_open = false;
        if inside && let Some(f) = &self.chrome.overflow_focus {
            window.focus(&f.chevron, cx);
        }
        cx.notify();
    }

    /// The focus handle for a session tab, keyed by tab id (U22d4).
    pub(crate) fn tab_focus_handle(&self, id: &str) -> Option<FocusHandle> {
        self.chrome.tab_focus.get(id).cloned()
    }

    /// The visible session tab ids in strip order (excluding hidden overflow tabs).
    fn visible_tab_ids(&self) -> Vec<String> {
        let hidden = self.hidden_tabs();
        self.tab_views()
            .into_iter()
            .filter(|t| !hidden.contains(&t.id))
            .map(|t| t.id)
            .collect()
    }

    /// The id of the visible session tab that currently holds keyboard focus,
    /// if any (U22d4).
    pub fn focused_tab(&self, window: &Window) -> Option<String> {
        self.visible_tab_ids().into_iter().find(|id| {
            self.chrome
                .tab_focus
                .get(id)
                .is_some_and(|h| h.is_focused(window))
        })
    }

    /// ARIA Tabs keyboard navigation on the session tab list (U22d4):
    /// `ArrowRight` / `ArrowLeft` move focus between visible tabs (wrapping at
    /// the ends), and `Home` / `End` move focus to the first / last visible tab.
    pub(crate) fn on_tab_list_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = e.keystroke.modifiers;
        if m.platform || m.control || m.alt || m.shift {
            return;
        }
        // The column's tabs run top to bottom: Down / Up there.
        let key = match (self.tab_placement().vertical(), e.keystroke.key.as_str()) {
            (true, "down") => "right",
            (true, "up") => "left",
            (_, key) => key,
        };
        if !matches!(key, "right" | "left" | "home" | "end") {
            return;
        }
        let visible = self.visible_tab_ids();
        let Some(cur) = visible.iter().position(|id| {
            self.chrome
                .tab_focus
                .get(id)
                .is_some_and(|h| h.is_focused(window))
        }) else {
            return;
        };
        let len = visible.len();
        let next = match key {
            "right" => (cur + 1) % len,
            "left" => (cur + len - 1) % len,
            "home" => 0,
            "end" => len - 1,
            _ => unreachable!(),
        };
        if let Some(handle) = self.chrome.tab_focus.get(&visible[next]) {
            window.focus(handle, cx);
            cx.stop_propagation();
        }
    }

    // ---- the glyph --------------------------------------------------------

    /// The nav glyph's index into [`crate::motion::OLD_ITALIC`], and
    /// whether it animates (`AnimatedGlyph`'s `i` and `running`).
    pub fn glyph(&self) -> (usize, bool) {
        (
            self.chrome.glyph.index.unwrap_or(C_INDEX),
            self.chrome.glyph.running,
        )
    }

    /// `SideNav`'s `running`: the chat page passes `session.pending`
    /// (ChatSurface.tsx:3847); every other page, `false`. Over a live chat
    /// that is the chat's own; without one on that workspace, the bound
    /// session as the tab's dot reads it ([`Self::bound_state`]): over the
    /// fixture the bound tab's transcript, so the glyph steps while its
    /// turn runs (T07b2f1), else the data source's.
    fn chat_pending(&self) -> bool {
        if !self.state.on_chat() {
            return false;
        }
        let Some(ws) = self.state.chat_workspace() else {
            return false;
        };
        match &self.chat {
            Some(slot) if slot.workspace == ws.id => slot.chat.state().pending,
            _ => self.bound_state(&ws.id).is_some_and(|s| s.pending),
        }
    }

    // ---- reduced motion (U04l) ---------------------------------------------

    /// Where reduced motion is read from: `os` reads the OS's "Reduce
    /// motion" (`None`: never on), `settings` answers the user scope for a
    /// cwd (`None`: never forced; `cwd` is asked while no chat names one).
    /// Reads both now, and follows the Settings page's saves (once
    /// [`Shell::set_settings_data`] made it).
    pub fn set_reduced_motion_sources(
        &mut self,
        os: Option<OsMotion>,
        settings: Option<Arc<dyn SettingsData>>,
        cwd: String,
        cx: &mut Context<Self>,
    ) {
        let m = &mut self.chrome.motion;
        m.os = os.as_ref().is_some_and(OsMotion::current);
        m.os_task = os.map(|mut source| {
            cx.spawn(async move |this, cx| {
                while let Some(on) = source.changed().await {
                    if this
                        .update(cx, |this, cx| {
                            this.chrome.motion.os = on;
                            apply_motion(this, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        m.settings = settings;
        m.fallback_cwd = cwd;
        m.page_seen = None;
        m._page = self.settings.clone().map(|screen| {
            cx.observe(&screen, |this: &mut Shell, screen, cx| {
                // A save shows in the page's copy of the file once its
                // read-back lands.
                let Some(forced) = screen
                    .read(cx)
                    .saved(Scope::User)
                    .map(|s| should_force_reduced_motion(s.get("prefersReducedMotion")))
                else {
                    return;
                };
                let m = &mut this.chrome.motion;
                if m.page_seen != Some(forced) {
                    m.page_seen = Some(forced);
                    m.forced = forced;
                    apply_motion(this, cx);
                }
            })
        });
        apply_motion(self, cx);
        self.refresh_motion_setting(cx);
    }

    pub(crate) fn refresh_motion_setting(&mut self, cx: &mut Context<Self>) {
        self.chrome.motion.read_for = None;
        sync_motion_setting(self, cx);
    }

    /// Reduced motion's inputs now: (the OS asks, the setting forces).
    pub fn reduced_motion_inputs(&self) -> (bool, bool) {
        (self.chrome.motion.os, self.chrome.motion.forced)
    }

    /// `session.cwd`: the mounted live chat's.
    fn chat_cwd(&self) -> Option<String> {
        let slot = self.chat.as_ref()?;
        slot.chat.state().cwd.as_str().map(str::to_owned)
    }

    // ---- the strip's pointer ----------------------------------------------

    /// The labels' width now: the handle's while it drags, else the
    /// workspace's (`liveWidth ?? labelMaxWidth ?? 180`).
    pub fn label_width(&self) -> f32 {
        if let Some(w) = self.chrome.pointer.live_width() {
            return w;
        }
        self.state
            .chat_workspace()
            .and_then(|ws| self.state.strip(&ws.id))
            .map(|s| s.label_max_width())
            .unwrap_or(crate::data::TAB_LABEL_DEFAULT) as f32
    }

    /// The tab drag in flight, once past its 4 px.
    pub fn tab_drag(&self) -> Option<&TabDrag> {
        self.chrome.pointer.drag()
    }

    /// A drawn tab's box on the last frame (window px).
    pub fn tab_rect(&self, id: &str) -> Option<Rect> {
        self.chrome.pointer.rect_of(id)
    }

    /// The active strip's ids (`tabsRef.current`).
    fn strip_ids(&self) -> Vec<String> {
        self.state
            .chat_workspace()
            .and_then(|ws| self.state.strip(&ws.id))
            .map(|s| s.tabs().to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn set_tab_rects(&mut self, rects: Vec<(String, Rect)>) {
        self.chrome.pointer.set_rects(rects);
    }

    pub(crate) fn press_tab(&mut self, id: &str, idx: usize, pos: Pt) {
        let vertical = self.tab_placement().vertical();
        self.chrome.pointer.set_vertical(vertical);
        self.chrome.pointer.press_tab(id, idx, pos);
    }

    /// `onResizeStart`: a tab's right-edge handle in the top strip, the
    /// column's inner-edge handle otherwise (`sign` -1 docked right).
    pub(crate) fn press_label_handle(&mut self, x: f32) {
        let w = self.label_width();
        let sign = if self.tab_placement() == crate::tabs::TabPlacement::Right {
            -1.
        } else {
            1.
        };
        self.chrome.pointer.press_resize_signed(x, w, sign);
    }

    // ---- the strip's right-click menu ---------------------------------------

    /// The strip's right-click menu, while it is open.
    pub fn tab_menu(&self) -> Option<&TabMenu> {
        self.chrome.tab_menu.as_ref()
    }

    /// `onStripContextMenu`: opens the menu at `pos` for `tab` (`None`:
    /// the empty strip), kept inside a `viewport`-sized window, and closes
    /// the hidden tabs' menu.
    pub fn open_tab_menu(
        &mut self,
        pos: Pt,
        tab: Option<String>,
        viewport: Pt,
        cx: &mut Context<Self>,
    ) {
        let clamp = |v: f32, max: f32| v.min(max).max(4.);
        self.overflow_open = false;
        self.chrome.tab_menu_in = viewport;
        self.chrome.tab_menu = Some(TabMenu {
            pos: (
                clamp(pos.0, viewport.0 - TAB_MENU_W - 4.),
                clamp(pos.1, viewport.1 - TAB_MENU_H - 4.),
            ),
            tab,
        });
        cx.notify();
    }

    /// A press outside the menu, Escape, one of its rows, or the window
    /// losing the focus or its size (`blur`, `resize`).
    pub fn close_tab_menu(&mut self, cx: &mut Context<Self>) {
        if self.chrome.tab_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn pointer_moved(&mut self, pos: Pt, cx: &mut Context<Self>) {
        if self.drag_split_divider(pos.0, cx) {
            return;
        }
        let tabs = self.strip_ids();
        let mut changed = self.chrome.pointer.moved(pos, &tabs);
        // Drag-to-edge auto-scroll: when dragging a tab near either end of
        // the viewport, nudge scroll_x so off-screen slots
        // become reachable, and go on each frame while the pointer stays there
        // (`scroll_at_edge`).
        self.chrome.edge_scroll = None;
        if self.scroll_at_edge(pos, cx) {
            changed = true;
            self.chrome.edge_scroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(FRAME).await;
                    let more = this.update(cx, |this, cx| {
                        let more = this.scroll_at_edge(pos, cx);
                        if more {
                            // The tabs moved under the pointer: the drop slot
                            // is another one.
                            let tabs = this.strip_ids();
                            this.chrome.pointer.moved(pos, &tabs);
                            cx.notify();
                        }
                        more
                    });
                    if !more.unwrap_or(false) {
                        break;
                    }
                }
            }));
        }
        if changed {
            cx.notify();
        }
    }

    /// One frame of it: whether a tab is held at `pos` near an end of the
    /// strip and the strip could scroll that way.
    fn scroll_at_edge(&mut self, pos: Pt, cx: &mut Context<Self>) -> bool {
        let s = &self.chrome.tab_scroll;
        if self.chrome.pointer.drag().is_none() || s.view_width <= 0. {
            return false;
        }
        let step = crate::tabs::edge_auto_scroll_step(
            if self.tab_placement().vertical() {
                pos.1
            } else {
                pos.0
            },
            s.view_left,
            s.view_left + s.view_width,
            crate::tabs::EDGE_SCROLL_ZONE_PX,
            crate::tabs::EDGE_SCROLL_MAX_PX,
        );
        let before = s.scroll_x;
        self.scroll_tab_strip_by(step, cx);
        self.chrome.tab_scroll.scroll_x != before
    }

    // ---- horizontal tab-strip scroll ----------------------------------------

    /// Current horizontal scroll offset (px, `>= 0`) of the top tab strip.
    pub fn tab_strip_scroll_x(&self) -> f32 {
        self.chrome.tab_scroll.scroll_x
    }

    /// `(fade_left, fade_right)` edge-fade visibility on the top tab strip.
    pub fn tab_strip_fades(&self) -> (bool, bool) {
        (
            self.chrome.tab_scroll.fade_left,
            self.chrome.tab_scroll.fade_right,
        )
    }

    /// Whether the user has manually scrolled the top tab strip (pauses
    /// active-tab auto-scroll until the active tab changes).
    pub fn tab_strip_manual_scroll(&self) -> bool {
        self.chrome.tab_scroll.manual_scroll
    }

    /// Record the measured viewport of the horizontal tab scroller.
    pub(crate) fn set_tab_strip_viewport(&mut self, left: f32, width: f32, cx: &mut Context<Self>) {
        let s = &mut self.chrome.tab_scroll;
        let changed = (s.view_width - width).abs() > 0.5 || (s.view_left - left).abs() > 0.5;
        if changed {
            s.view_left = left;
            s.view_width = width;
            if self.refit() {
                crate::ui::redraw_after(cx);
            }
        }
    }

    /// Scroll the horizontal tab strip by `delta` px (positive = right).
    /// Marks `manual_scroll = true` so active-tab auto-scroll pauses until
    /// another tab is selected.
    pub fn scroll_tab_strip_by(&mut self, delta: f32, cx: &mut Context<Self>) {
        if delta == 0. {
            return;
        }
        let max_scroll =
            (self.chrome.tab_scroll.content_width - self.chrome.tab_scroll.view_width).max(0.);
        // A strip that fits keeps following its active tab (GF478).
        if max_scroll <= 0. {
            return;
        }
        let next = (self.chrome.tab_scroll.scroll_x + delta).clamp(0., max_scroll);
        self.chrome.tab_scroll.manual_scroll = true;
        if (next - self.chrome.tab_scroll.scroll_x).abs() > 0.01 {
            self.chrome.tab_scroll.scroll_x = next;
            self.refit();
            cx.notify();
        }
    }

    /// Wheel / trackpad handler over the horizontal tab strip: converts a
    /// vertical wheel into horizontal scroll (`wheel_to_horizontal_delta`),
    /// and tracks horizontal swipes directly so fades and off-screen jump-list
    /// stay in sync.
    pub(crate) fn on_tab_strip_wheel(
        &mut self,
        e: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI ScrollDelta uses negative y/x for scrolling towards the end
        // (down / right); negate to match DOM WheelEvent sign conventions.
        let (dom_dx, dom_dy, delta_mode) = match e.delta {
            ScrollDelta::Pixels(p) => (-f32::from(p.x), -f32::from(p.y), 0u8),
            ScrollDelta::Lines(p) => (-p.x, -p.y, 1u8),
        };
        let unit = if delta_mode == 1 { 16. } else { 1. };
        if self.tab_placement().vertical() {
            if !e.modifiers.control && dom_dy != 0. {
                self.scroll_tab_strip_by(dom_dy * unit, cx);
                cx.stop_propagation();
            }
            return;
        }
        let page = self.chrome.tab_scroll.view_width.max(1.);
        if let Some(dx) = crate::tabs::wheel_to_horizontal_delta(
            dom_dx,
            dom_dy,
            delta_mode,
            e.modifiers.control,
            page,
        ) {
            self.scroll_tab_strip_by(dx, cx);
            cx.stop_propagation();
        } else if !e.modifiers.control && dom_dx != 0. {
            self.scroll_tab_strip_by(dom_dx * unit, cx);
            cx.stop_propagation();
        }
    }

    /// The button came up (anywhere): a drag ends in `onReorder`, a resize
    /// in `onLabelWidthChange`.
    pub(crate) fn pointer_released(&mut self, cx: &mut Context<Self>) {
        if self.end_split_divider_drag(cx) {
            return;
        }
        if !self.chrome.pointer.pressed() {
            return;
        }
        match self.chrome.pointer.release() {
            Release::Reorder { from, to } => self.update_state(cx, |s| s.reorder_tab(from, to)),
            Release::LabelWidth(w) => self.update_state(cx, |s| s.set_label_width(f64::from(w))),
            Release::Nothing => {}
        }
        cx.notify();
    }

    /// Whether a tab's click now is a drag's release.
    pub(crate) fn tab_click_suppressed(&self) -> bool {
        self.chrome.pointer.click_suppressed()
    }
}

/// U27c: an Escape the chat's Restore files dialog takes (its focus
/// trap's `Cancel`, which ends the key there) closes the find bar too. In
/// the TS both the dialog's and ChatSurface's `keydown` listeners are on
/// `window` and neither stops the key, so one Escape closes both
/// (RewindFilesButton.tsx:100-107, ChatSurface.tsx:980-992). An
/// interceptor, as GPUI runs a key binding's action before any key
/// listener; it lets the key go on to the dialog. And one closes the
/// "What's new" window, which opens without the focus (GF639).
pub(crate) fn intercept_dialog_escape(window: &Window, cx: &mut Context<Shell>) -> Subscription {
    let mine = window.window_handle().window_id();
    let shell = cx.entity().downgrade();
    cx.intercept_keystrokes(move |ev, window, cx| {
        let k = &ev.keystroke;
        if window.window_handle().window_id() != mine || k.key != "escape" || k.modifiers.modified()
        {
            return;
        }
        if ev.context_stack.iter().any(|c| c.contains(WEB_PAGE)) {
            return;
        }
        let Some(shell) = shell.upgrade() else { return };
        shell.update(cx, |s, cx| s.escape_whats_new(window, cx));
        let s = shell.read(cx);
        let over_find = s.transcript_search_open()
            && s.chat_tab()
                .and_then(|t| s.chat_view(&t))
                .is_some_and(|v| v.read(cx).restore_dialog_has_focus(window, cx));
        if over_find {
            shell.update(cx, |s, cx| s.close_transcript_search(window, cx));
        }
    })
}

/// What a key asks of the find bar (`ChatSurface`'s `keydown`,
/// ChatSurface.tsx:980-992).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FindKey {
    Open,
    Close,
    Next,
    Prev,
}

/// ⌘/Ctrl+F (`isFindChord`: on macOS Ctrl+F in a text field is the
/// field's); over an `open` find bar also Escape and ⌘/Ctrl+(Shift+)G.
pub(crate) fn find_key(e: &KeyDownEvent, open: bool, window: &Window) -> Option<FindKey> {
    let m = e.keystroke.modifiers;
    let typing = crate::pane_labels::is_typing(&window.context_stack());
    let (key, mac) = (&e.keystroke.key, cfg!(target_os = "macos"));
    let find = is_find_chord(key, "", m.platform, m.control, m.alt, mac, typing);
    let mod_key = m.platform || m.control;
    let is = |key: &str| e.keystroke.key.eq_ignore_ascii_case(key);
    if find && !m.alt {
        Some(FindKey::Open)
    } else if !open || m.alt {
        None
    } else if !mod_key && is("escape") {
        Some(FindKey::Close)
    } else if mod_key && is("g") {
        Some(if m.shift {
            FindKey::Prev
        } else {
            FindKey::Next
        })
    } else {
        None
    }
}

/// The window's key listener: Escape closes the drawer
/// (`WorkspaceSwitcher`'s `keydown` effect) and the hidden tabs' menu
/// (`SessionTabs`'), neither stopping the key; `session.focusTitle` asks
/// for the rename editor, and stops the key when it did.
pub(crate) fn on_key(
    shell: &mut Shell,
    e: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    if shell.state.on_chat() && shell.main_overlay_kind().is_none() && !shell.confirm_open(cx) {
        let at = PaneId::from(shell.focused_pane());
        let open = shell.transcript_search_open() && shell.transcript_search_pane() == at;
        if let Some(key) = find_key(e, open, window)
            && shell.find_in(at, key, window, cx)
        {
            cx.stop_propagation();
            return;
        }
    }
    if e.keystroke.key == "escape" {
        if shell.drawer_open() {
            shell.close_drawer(cx);
        }
        if shell.overflow_open {
            shell.escape_overflow(window, cx);
        }
        shell.close_tab_menu(cx);
    }
    if crate::shortcuts::matches_on(
        "session.focusTitle",
        &e.keystroke,
        crate::shortcuts::active(cx),
        &crate::shortcuts::Layout::current(cx),
    ) && shell.focus_title(cx)
    {
        cx.stop_propagation();
    }
}

/// `cx.set_reduce_motion` from the two inputs (a no-op when unchanged).
fn apply_motion(shell: &mut Shell, cx: &mut Context<Shell>) {
    let m = &shell.chrome.motion;
    cx.set_reduce_motion(crate::motion::reduce_motion(m.os, m.forced));
}

/// `useReducedMotionSetting(cwd)`: reads the user scope for the chat's cwd
/// once per cwd. A failed read changes nothing (`if (!res.ok) return`),
/// and neither does a `null` file (reading its key throws into the
/// `.catch`).
fn sync_motion_setting(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.chrome.motion.settings.clone() else {
        return;
    };
    let cwd = shell
        .chat_cwd()
        .unwrap_or_else(|| shell.chrome.motion.fallback_cwd.clone());
    if shell.chrome.motion.read_for.as_deref() == Some(cwd.as_str()) {
        return;
    }
    let read = data.settings(Scope::User, &cwd);
    shell.chrome.motion.read_for = Some(cwd);
    shell.chrome.motion.read_task = Some(cx.spawn(async move |this, cx| {
        let Ok(settings) = read.await else { return };
        if settings.is_null() {
            return;
        }
        this.update(cx, |this, cx| {
            this.chrome.motion.forced =
                should_force_reduced_motion(settings.get("prefersReducedMotion"));
            apply_motion(this, cx);
        })
        .ok();
    }));
}

/// A focus handle per tab, made and dropped only when the tabs change.
fn sync_tab_focus(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = &shell.state;
    let strip = state.chat_workspace().and_then(|ws| state.strip(&ws.id));
    let tabs = strip.map(|s| s.tabs()).unwrap_or_default();
    let focus = &mut shell.chrome.tab_focus;
    if focus.len() == tabs.len() && tabs.iter().all(|id| focus.contains_key(id)) {
        return;
    }
    let ids: std::collections::HashSet<&String> = tabs.iter().collect();
    focus.retain(|id, _| ids.contains(id));
    for id in tabs {
        if !focus.contains_key(id) {
            focus.insert(id.clone(), cx.focus_handle().tab_stop(true));
        }
    }
}

/// On each render (React's render-time "previous value" checks): a moved
/// pathname closes the drawer, the glyph's ticker follows `running`, and
/// a new chat cwd reads the reduced-motion setting again.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let size = window.viewport_size();
    if shell.chrome.tab_menu.is_some()
        && shell.chrome.tab_menu_in != (f32::from(size.width), f32::from(size.height))
    {
        shell.chrome.tab_menu = None;
    }
    if shell.chrome.drawer_at.is_some() && !shell.drawer_open() {
        shell.chrome.drawer_at = None;
    }
    if shell.chrome.overflow_focus.is_none() {
        shell.chrome.overflow_focus = Some(OverflowFocus {
            chevron: cx.focus_handle().tab_stop(true),
            first: cx.focus_handle().tab_stop(true),
        });
    }
    sync_tab_focus(shell, cx);
    sync_motion_setting(shell, cx);
    let running = shell.chat_pending();
    let glyph = &mut shell.chrome.glyph;
    if running == glyph.running {
        return;
    }
    glyph.running = running;
    if !running {
        // Snap back to 𐌂.
        glyph.index = None;
        glyph.ticker = None;
        return;
    }
    glyph.ticker = Some(cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(GLYPH_STEP).await;
            let on = this.update(cx, |this, cx| {
                // Here too: a covered window draws nothing that would stop
                // it (GP07).
                let on = this.chat_pending();
                let g = &mut this.chrome.glyph;
                g.running = on;
                g.index = on.then(|| next_glyph(g.index.unwrap_or(C_INDEX)));
                cx.notify();
                on
            });
            if !on.unwrap_or(false) {
                break;
            }
        }
    }));
}
