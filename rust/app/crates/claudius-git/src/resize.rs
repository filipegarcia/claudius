//! The Git page's three drag handles (U12g): the seam between the changes
//! list and the diff (page.tsx:174-216), the commit box's top edge
//! (CommitBox.tsx:121-160) and the console's top edge (GitConsole.tsx:109-126).
//! Each reads its size from `localStorage` on mount, follows the pointer
//! from where it went down (`setPointerCapture`, so anywhere in the window)
//! clamped to its limits, and is stored at its own moment: the panel and
//! the commit box when the pointer comes up, the console on every change
//! (the page's `useEffect` on `consoleHeight`). The pointer comes up when
//! its last button does ([`Buttons`], U12g2).

use crate::console::{CONSOLE_MAX, CONSOLE_MIN};
use crate::types::js_number_of;

/// `PANEL_WIDTH_KEY` (page.tsx:177).
pub const PANEL_WIDTH_KEY: &str = "claudius.git.changesPanelWidth";
/// `MIN_PANEL_WIDTH` / `MAX_PANEL_WIDTH` / `DEFAULT_PANEL_WIDTH`
/// (page.tsx:178-180; the default is the old `w-80`).
pub const PANEL_MIN: f64 = 200.;
pub const PANEL_MAX: f64 = 720.;
pub const PANEL_DEFAULT: f64 = 320.;

/// `HEIGHT_STORAGE_KEY` (CommitBox.tsx:125).
pub const COMMIT_BOX_HEIGHT_KEY: &str = "claudius.git.commitBoxHeight";
/// `MIN_HEIGHT` / `MAX_HEIGHT` (CommitBox.tsx:126-127).
pub const COMMIT_BOX_MIN: f64 = 60.;
pub const COMMIT_BOX_MAX: f64 = 600.;

/// A stored size as `Number(raw)` reads it: `None` when missing, empty
/// (`!raw`) or not finite.
fn stored(raw: Option<&str>) -> Option<f64> {
    let n = js_number_of(raw.filter(|r| !r.is_empty())?);
    n.is_finite().then_some(n)
}

/// The changes panel's width on mount (page.tsx:181-188): the default when
/// missing or not a finite number, else clamped to 200..720.
pub fn panel_width(raw: Option<&str>) -> f64 {
    stored(raw).map_or(PANEL_DEFAULT, |n| n.clamp(PANEL_MIN, PANEL_MAX))
}

/// The commit box's height on mount (CommitBox.tsx:128-135): `null` (the
/// text area's own three rows) when missing or not a finite number, else
/// clamped to 60..600.
pub fn commit_box_height(raw: Option<&str>) -> Option<f64> {
    stored(raw).map(|n| n.clamp(COMMIT_BOX_MIN, COMMIT_BOX_MAX))
}

/// `onPanelDragMove` (page.tsx:196-201): the start width plus how far the
/// pointer went right, clamped.
pub fn panel_drag(start_w: f64, start_x: f64, x: f64) -> f64 {
    (start_w + (x - start_x)).clamp(PANEL_MIN, PANEL_MAX)
}

/// `onDragMove` (CommitBox.tsx:150-151): up grows the box, clamped.
pub fn commit_box_drag(start_h: f64, start_y: f64, y: f64) -> f64 {
    (start_h + (start_y - y)).clamp(COMMIT_BOX_MIN, COMMIT_BOX_MAX)
}

/// `onDragMove` (GitConsole.tsx:118-119): up grows the panel, clamped to
/// 80..600 (GitConsole.tsx:56-57).
pub fn console_drag(start_h: f64, start_y: f64, y: f64) -> f64 {
    (start_h + (start_y - y)).clamp(CONSOLE_MIN, CONSOLE_MAX)
}

/// Which handle a drag holds. Each is a `role="separator"` with an
/// `aria-label` and no tab stop (page.tsx:1859-1862, CommitBox.tsx:351-354,
/// GitConsole.tsx:267-270).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    /// `git-panel-resizer`: `aria-orientation="vertical"`,
    /// `cursor-col-resize`, follows x.
    Panel,
    /// The commit box's top edge: `aria-orientation="horizontal"`,
    /// `cursor-ns-resize`, follows y.
    CommitBox,
    /// `git-console-resizer`: `aria-orientation="horizontal"`,
    /// `cursor-ns-resize`, follows y.
    Console,
}

impl Strip {
    /// Whether the handle follows the pointer's x (else its y): the
    /// vertical separator between the two panes.
    pub fn horizontal(self) -> bool {
        self == Strip::Panel
    }

    /// Its `aria-label`.
    pub fn label(self) -> &'static str {
        match self {
            Strip::Panel => "Resize changes panel",
            Strip::CommitBox => "Resize commit box",
            Strip::Console => "Resize console",
        }
    }
}

/// A drag in progress (the TS's `dragRef`): where the pointer went down
/// and the size then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub strip: Strip,
    /// The pointer's x (the panel) or y (the boxes) at the press.
    pub start: f64,
    pub start_size: f64,
}

impl Drag {
    /// The size with the pointer at `at` (its x or y, as `start`).
    pub fn size_at(&self, at: f64) -> f64 {
        match self.strip {
            Strip::Panel => panel_drag(self.start_size, self.start, at),
            Strip::CommitBox => commit_box_drag(self.start_size, self.start, at),
            Strip::Console => console_drag(self.start_size, self.start, at),
        }
    }
}

/// A mouse button, as a held handle counts it (U12g2). The back and
/// forward buttons aren't counted: GPUI also reports a trackpad's swipe as
/// their press, with no release (gpui-macos `events.rs`, `Swipe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    /// Its bit in a `PointerEvent`'s `buttons`.
    fn bit(self) -> u8 {
        match self {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => 4,
        }
    }

    /// Whether its press on a handle starts a drag. The TS's `onPointerDown`
    /// takes any button (no `e.button` test, page.tsx:190-194,
    /// CommitBox.tsx:137-146, GitConsole.tsx:110-114), so a middle press
    /// drags too. The right press is the exception in effect: the same
    /// press opens the window's context menu (Electron's `context-menu`,
    /// context-menu.ts:281-339; over a handle, Reload / Inspect Element,
    /// :242-258), whose native menu takes the gesture, so no resize follows
    /// it. The native app dropped that menu (U18c), and a right press on a
    /// handle starts nothing.
    pub fn starts_drag(self) -> bool {
        self != Button::Right
    }
}

/// The buttons down while a handle is held (U12g2): its pointer's
/// `buttons`. Under `setPointerCapture` a second button's press and
/// release are chorded-button `pointermove`s to the handle, not
/// `pointerdown` / `pointerup` (Pointer Events, "chorded button
/// interactions"), and `pointerup`, which ends the drag (`onPointerUp`),
/// fires when the last button comes up, whichever it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons(u8);

impl Buttons {
    /// The press that started the drag.
    pub fn of(b: Button) -> Self {
        Buttons(b.bit())
    }

    /// Another button went down while the handle is held.
    pub fn down(&mut self, b: Button) {
        self.0 |= b.bit();
    }

    /// `b` came up: whether that was the last one down (the `pointerup`).
    /// A button that was already down before the press (so not counted)
    /// coming up ends nothing.
    pub fn up(&mut self, b: Button) -> bool {
        self.0 &= !b.bit();
        self.0 == 0
    }

    /// Whether `b` is down.
    pub fn has(self, b: Button) -> bool {
        self.0 & b.bit() != 0
    }
}

/// What the pointer coming up stores (`onPanelDragEnd` page.tsx:205-211,
/// CommitBox's `onDragEnd` :154-160): the panel's width, the commit box's
/// height when it has one (`boxHeight != null`); the console stores on
/// every change instead (page.tsx:247-250), so nothing here.
pub fn stored_on_release(strip: Strip, size: Option<f64>) -> Option<(&'static str, f64)> {
    match strip {
        Strip::Panel => size.map(|w| (PANEL_WIDTH_KEY, w)),
        Strip::CommitBox => size.map(|h| (COMMIT_BOX_HEIGHT_KEY, h)),
        Strip::Console => None,
    }
}
