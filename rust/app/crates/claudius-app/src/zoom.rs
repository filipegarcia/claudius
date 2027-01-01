//! Native zoom (U18a1): View → Actual Size, Zoom In and Zoom Out, as the
//! desktop app's Electron roles do them, on the vendored GPUI's
//! `Window::set_zoom_factor`.
//!
//! - **Steps.** Electron 42's roles (`lib/browser/api/menu-item-roles.ts`)
//!   act on the zoom *level*: `resetZoom` sets `webContents.zoomLevel = 0`,
//!   `zoomIn` adds 0.5 and `zoomOut` takes 0.5 off ([`STEP`]).
//! - **Factor.** Chromium draws a level at `1.2 ^ level`
//!   (`blink::kTextSizeMultiplierRatio`, [`factor`]), clamped to its browser
//!   zoom limits, 25 % to 500 % (`kMinimumBrowserZoomFactor`,
//!   `kMaximumBrowserZoomFactor`).
//! - **Limits.** The level stops at the first step past each limit,
//!   [`MIN_LEVEL`] (−8, which draws at 25 %) and [`MAX_LEVEL`] (9, at
//!   500 %), so a Zoom Out right after the top (or a Zoom In right after the
//!   bottom) changes the size at once, as it does in Electron after one
//!   press past the limit. Electron's level keeps counting past it (each
//!   further press must be undone before the size changes again); the
//!   native level doesn't.
//! - **Scope.** Electron zooms per host (`HostZoomMap::SetZoomLevelForHost`),
//!   and every window of the app is on the same host, so a step in any window
//!   zooms them all, and a window opened later opens at the level. Here the
//!   level is the app's ([`ZoomLevel`]): a step zooms every window, and
//!   [`init`] zooms each new one.
//! - **Kept.** Electron keeps a host's level in the profile's Preferences
//!   (`partition.per_host_zoom_levels`), so the app opens at the level it
//!   closed at; the shell keeps it in its store under [`STORAGE_KEY`]
//!   (removed at 0, as Chromium drops a host's entry at the default level)
//!   and restores it at startup ([`restore`]).
//!
//! The menu items are always enabled, as Electron's roles are.

use gpui_kit::{App, Global, Window};

/// Where the shell keeps the level (native: Electron keeps it in the
/// profile's Preferences, not in `localStorage`).
pub const STORAGE_KEY: &str = "claudius.zoomLevel";

/// A Zoom In or Zoom Out's change of level (Electron's roles).
pub const STEP: f64 = 0.5;

/// The factor one level zooms by (`blink::kTextSizeMultiplierRatio`).
pub const TEXT_SIZE_MULTIPLIER_RATIO: f64 = 1.2;

/// Chromium's browser zoom limits (`kMinimumBrowserZoomFactor`,
/// `kMaximumBrowserZoomFactor`).
pub const MIN_FACTOR: f64 = 0.25;
pub const MAX_FACTOR: f64 = 5.0;

/// The levels a step stops at: the first step past each factor limit.
pub const MIN_LEVEL: f64 = -8.0;
pub const MAX_LEVEL: f64 = 9.0;

/// The factor a level draws at: `1.2 ^ level`, within the browser limits.
pub fn factor(level: f64) -> f32 {
    TEXT_SIZE_MULTIPLIER_RATIO
        .powf(level)
        .clamp(MIN_FACTOR, MAX_FACTOR) as f32
}

/// One of the View menu's zoom items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Actual Size (`resetZoom`).
    Reset,
    /// Zoom In (`zoomIn`).
    In,
    /// Zoom Out (`zoomOut`).
    Out,
}

/// The level after `step` from `level`.
pub fn stepped(level: f64, step: Step) -> f64 {
    let next = match step {
        Step::Reset => 0.0,
        Step::In => level + STEP,
        Step::Out => level - STEP,
    };
    next.clamp(MIN_LEVEL, MAX_LEVEL)
}

/// A stored level: a finite number, within the limits; anything else (or
/// nothing) is the default, 0.
pub fn parse_stored(raw: Option<&str>) -> f64 {
    raw.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|level| level.is_finite())
        .map_or(0.0, |level| level.clamp(MIN_LEVEL, MAX_LEVEL))
}

/// What the store keeps for `level`: `None` (the key removed) at 0.
pub fn stored(level: f64) -> Option<String> {
    (level != 0.0).then(|| level.to_string())
}

/// The app's zoom level (every window draws at its [`factor`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoomLevel(pub f64);

impl Global for ZoomLevel {}

/// The app's zoom level; 0 until a step or [`restore`].
pub fn level(cx: &App) -> f64 {
    cx.try_global::<ZoomLevel>().map_or(0.0, |z| z.0)
}

/// The View menu's item (or its chord): the app's level moves by `step`
/// and every window zooms to it.
pub fn step(step: Step, cx: &mut App) {
    set_level(stepped(level(cx), step), cx);
}

/// Sets the app's level and zooms every window to it once the current
/// update is over (an item's action reaches this from inside a window's
/// dispatch, and that window can't be updated from there).
pub fn set_level(level: f64, cx: &mut App) {
    cx.set_global(ZoomLevel(level.clamp(MIN_LEVEL, MAX_LEVEL)));
    cx.defer(zoom_every_window);
}

fn zoom_every_window(cx: &mut App) {
    let zoom = factor(level(cx));
    for handle in cx.windows() {
        // The in-app browser's window shows the web at its own size, as a
        // `BrowserWindow` of another site does.
        if handle
            .downcast::<claudius_webview::browser::BrowserView>()
            .is_some()
        {
            continue;
        }
        let _ = handle.update(cx, |_, window, cx| window.set_zoom_factor(zoom, cx));
    }
}

/// The shell's startup: the level the store kept (`raw`, its
/// [`STORAGE_KEY`] value) becomes the app's, and `window` draws at it at
/// once.
pub fn restore(raw: Option<&str>, window: &mut Window, cx: &mut App) {
    let level = parse_stored(raw);
    cx.set_global(ZoomLevel(level));
    window.set_zoom_factor(factor(level), cx);
}

/// Each window opened from here on opens at the app's level: gpui-kit's
/// `open_window` roots every window in a `Root`, created inside the new
/// window.
pub fn init(cx: &mut App) {
    cx.observe_new(|_: &mut gpui_kit::base::Root, window, cx| {
        if let Some(window) = window {
            window.set_zoom_factor(factor(level(cx)), cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f64) -> bool {
        (f64::from(a) - b).abs() < 1e-6
    }

    #[test]
    fn a_level_draws_at_one_point_two_to_its_power() {
        assert_eq!(factor(0.0), 1.0);
        assert!(close(factor(0.5), 1.2f64.sqrt()));
        assert!(close(factor(1.0), 1.2));
        assert!(close(factor(-1.0), 1.0 / 1.2));
        assert!(close(factor(3.0), 1.728));
        // Electron's percentages for the first steps (Chrome's zoom bubble
        // rounds them): 110 %, 120 %, 91 %, 83 %.
        assert_eq!((factor(0.5) * 100.).round(), 110.);
        assert_eq!((factor(1.0) * 100.).round(), 120.);
        assert_eq!((factor(-0.5) * 100.).round(), 91.);
        assert_eq!((factor(-1.0) * 100.).round(), 83.);
    }

    #[test]
    fn the_factor_stays_within_chromiums_limits() {
        assert!(close(factor(MAX_LEVEL), MAX_FACTOR));
        assert!(close(factor(MIN_LEVEL), MIN_FACTOR));
        assert!(close(factor(20.0), MAX_FACTOR));
        assert!(close(factor(-20.0), MIN_FACTOR));
        // The step before each limit is inside it.
        assert!(f64::from(factor(MAX_LEVEL - STEP)) < MAX_FACTOR);
        assert!(f64::from(factor(MIN_LEVEL + STEP)) > MIN_FACTOR);
        // And each limit level is the first step past its factor limit.
        let top = MAX_FACTOR.ln() / TEXT_SIZE_MULTIPLIER_RATIO.ln();
        let bottom = MIN_FACTOR.ln() / TEXT_SIZE_MULTIPLIER_RATIO.ln();
        assert!(MAX_LEVEL - STEP < top && top <= MAX_LEVEL);
        assert!((MIN_LEVEL..MIN_LEVEL + STEP).contains(&bottom));
    }

    #[test]
    fn the_items_step_as_electrons_roles() {
        assert_eq!(stepped(0.0, Step::In), 0.5);
        assert_eq!(stepped(0.5, Step::In), 1.0);
        assert_eq!(stepped(0.0, Step::Out), -0.5);
        assert_eq!(stepped(-0.5, Step::Out), -1.0);
        assert_eq!(stepped(2.5, Step::Reset), 0.0);
        assert_eq!(stepped(-3.0, Step::Reset), 0.0);
        // Relative to the level, as `zoomLevel += 0.5` is.
        assert_eq!(stepped(0.25, Step::In), 0.75);
        // At a limit a further step stays; the other way moves at once.
        assert_eq!(stepped(MAX_LEVEL, Step::In), MAX_LEVEL);
        assert_eq!(stepped(MAX_LEVEL, Step::Out), MAX_LEVEL - STEP);
        assert_eq!(stepped(MIN_LEVEL, Step::Out), MIN_LEVEL);
        assert_eq!(stepped(MIN_LEVEL, Step::In), MIN_LEVEL + STEP);
        // From 0, 18 presses reach the top and 16 the bottom.
        let mut l = 0.0;
        for _ in 0..18 {
            l = stepped(l, Step::In);
        }
        assert_eq!(l, MAX_LEVEL);
        let mut l = 0.0;
        for _ in 0..16 {
            l = stepped(l, Step::Out);
        }
        assert_eq!(l, MIN_LEVEL);
    }

    #[test]
    fn the_store_keeps_the_level_but_not_the_default() {
        assert_eq!(stored(0.0), None);
        assert_eq!(stored(1.5).as_deref(), Some("1.5"));
        assert_eq!(stored(-0.5).as_deref(), Some("-0.5"));
        assert_eq!(stored(9.0).as_deref(), Some("9"));
        for level in [0.5, -0.5, 1.0, 4.5, MAX_LEVEL, MIN_LEVEL] {
            assert_eq!(parse_stored(stored(level).as_deref()), level);
        }
        assert_eq!(parse_stored(None), 0.0);
        assert_eq!(parse_stored(Some("")), 0.0);
        assert_eq!(parse_stored(Some("big")), 0.0);
        assert_eq!(parse_stored(Some("NaN")), 0.0);
        assert_eq!(parse_stored(Some("inf")), 0.0);
        assert_eq!(parse_stored(Some(" 2 ")), 2.0);
        assert_eq!(parse_stored(Some("40")), MAX_LEVEL);
        assert_eq!(parse_stored(Some("-40")), MIN_LEVEL);
    }
}
