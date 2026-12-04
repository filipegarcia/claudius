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

use gpui_kit::{Context, KeyDownEvent, Pixels, Task, Window, px};

use crate::motion::{C_INDEX, GLYPH_STEP, next_glyph};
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

/// The chrome's state on the shell.
#[derive(Default)]
pub(crate) struct Chrome {
    pub(crate) pointer: StripPointer,
    /// The pathname the drawer was opened on (`switcherOpen`); it is open
    /// only while the page is still there.
    drawer_at: Option<String>,
    glyph: Glyph,
}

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

    // ---- the glyph --------------------------------------------------------

    /// The nav glyph's index into [`crate::motion::OLD_ITALIC`], and
    /// whether it animates (`AnimatedGlyph`'s `i` and `running`).
    pub fn glyph(&self) -> (usize, bool) {
        (
            self.chrome.glyph.index.unwrap_or(C_INDEX),
            self.chrome.glyph.running,
        )
    }

    /// `SideNav`'s `running`: the chat page passes `session.pending`;
    /// every other page, `false`.
    fn chat_pending(&self) -> bool {
        if !self.state.on_chat() {
            return false;
        }
        let Some(ws) = self.state.active_workspace() else {
            return false;
        };
        match &self.chat {
            Some(slot) if slot.workspace == ws.id => slot.chat.state().pending,
            _ => self
                .data
                .active_session_state(&ws.id)
                .is_some_and(|s| s.pending),
        }
    }

    // ---- the strip's pointer ----------------------------------------------

    /// The labels' width now: the handle's while it drags, else the
    /// workspace's (`liveWidth ?? labelMaxWidth ?? 180`).
    pub fn label_width(&self) -> f32 {
        if let Some(w) = self.chrome.pointer.live_width() {
            return w;
        }
        self.state
            .active_workspace()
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
            .active_workspace()
            .and_then(|ws| self.state.strip(&ws.id))
            .map(|s| s.tabs().to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn set_tab_rects(&mut self, rects: Vec<(String, Rect)>) {
        self.chrome.pointer.set_rects(rects);
    }

    pub(crate) fn press_tab(&mut self, id: &str, idx: usize, pos: Pt) {
        self.chrome.pointer.press_tab(id, idx, pos);
    }

    pub(crate) fn press_label_handle(&mut self, x: f32) {
        let w = self.label_width();
        self.chrome.pointer.press_resize(x, w);
    }

    pub(crate) fn pointer_moved(&mut self, pos: Pt, cx: &mut Context<Self>) {
        let tabs = self.strip_ids();
        if self.chrome.pointer.moved(pos, &tabs) {
            cx.notify();
        }
    }

    /// The button came up (anywhere): a drag ends in `onReorder`, a resize
    /// in `onLabelWidthChange`.
    pub(crate) fn pointer_released(&mut self, cx: &mut Context<Self>) {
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

/// The window's key listener while the drawer is open: Escape closes it
/// (`WorkspaceSwitcher`'s `keydown` effect; it doesn't stop the key).
pub(crate) fn on_key(
    shell: &mut Shell,
    e: &KeyDownEvent,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) {
    if e.keystroke.key == "escape" && shell.drawer_open() {
        shell.close_drawer(cx);
    }
}

/// On each render (React's render-time "previous value" checks): a moved
/// pathname closes the drawer, and the glyph's ticker follows `running`.
pub(crate) fn sync(shell: &mut Shell, _window: &mut Window, cx: &mut Context<Shell>) {
    if shell.chrome.drawer_at.is_some() && !shell.drawer_open() {
        shell.chrome.drawer_at = None;
    }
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
            let ticked = this.update(cx, |this, cx| {
                let g = &mut this.chrome.glyph;
                g.index = Some(next_glyph(g.index.unwrap_or(C_INDEX)));
                cx.notify();
            });
            if ticked.is_err() {
                break;
            }
        }
    }));
}
