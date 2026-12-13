//! The composer's drag-to-resize handle (U21c2l): PromptInput's
//! `userMaxPx` (PromptInput.tsx:422-474), its handle's mouse and key
//! handlers (:857-908, :2029-2046) and `autosize`'s pinned branch
//! (:836-848), pure.
//!
//! The handle sits over the composer's frame. Dragging it up makes the
//! text area taller, down shorter; the height it is released at is pinned
//! (the box no longer follows its content) and kept in `localStorage`
//! under [`STORAGE_KEY`]. A release at [`RESET_THRESHOLD_PX`] or less, or a
//! double click, drops the pin and the stored value: the box follows its
//! content again, up to [`DEFAULT_MAX_PX`]. Arrow Up / Down on the focused
//! handle move the pin by [`KEY_STEP_PX`].
//!
//! The numbers are JS numbers (`f64`), and the stored text is
//! `String(n)`.

use claudius_agent::js;

/// `DEFAULT_MAX_PX` (:426): the height the box grows to on its own.
pub const DEFAULT_MAX_PX: f64 = 320.;
/// `MIN_MAX_PX` (:431): the least pinned height.
pub const MIN_MAX_PX: f64 = 28.;
/// `RESET_THRESHOLD_PX` (:435): a drag released at this height or less
/// drops the pin.
pub const RESET_THRESHOLD_PX: f64 = 36.;
/// `HARD_CAP_VH` (:437): the most the pin may be, of the window's height.
pub const HARD_CAP_VH: f64 = 0.7;
/// `STORAGE_KEY` (:438), in `localStorage`.
pub const STORAGE_KEY: &str = "claudius.prompt.maxHeight";
/// An arrow key's step on the focused handle (:2038).
pub const KEY_STEP_PX: f64 = 24.;
/// The handle's `aria-label` (:2024).
pub const HANDLE_LABEL: &str = "Resize composer";
/// The handle's `title` (:2050).
pub const HANDLE_TITLE: &str = "Drag to resize \u{b7} double-click to reset";
/// The handle's element id: the TS's `data-testid`
/// (`${testIdPrefix}-resize-handle`, :2049) with the composer's prefix, as
/// `composer-input` stands for `prompt-input`.
pub const HANDLE_ID: &str = "composer-resize-handle";
/// The handle's own height (`h-2`, :2051) and its bar (`h-[2px] w-12`,
/// :2053).
pub const HANDLE_PX: f32 = 8.;
pub const HANDLE_BAR_H: f32 = 2.;
pub const HANDLE_BAR_W: f32 = 48.;

/// `useState`'s lazy read (:444-456): the stored text as `Number(raw)`,
/// kept when it is finite and at least [`MIN_MAX_PX`]; anything else (no
/// item, "", "abc", "12", "Infinity") is no pin. There is no upper bound
/// on the read: a value over the window's cap stays until the next drag.
pub fn read(raw: Option<&str>) -> Option<f64> {
    let n = js::to_number(raw?);
    (n.is_finite() && n >= MIN_MAX_PX).then_some(n)
}

/// `String(n)`: what `localStorage.setItem(STORAGE_KEY, String(next))`
/// stores (:889, :2042).
pub fn stored(px: f64) -> String {
    js::number_to_string(px)
}

/// `Math.max(MIN_MAX_PX + 1, Math.floor(window.innerHeight * HARD_CAP_VH))`
/// (:862, :2037): the most a drag or a key may pin.
pub fn hard_cap(inner_height: f64) -> f64 {
    (MIN_MAX_PX + 1.).max((inner_height * HARD_CAP_VH).floor())
}

/// `Math.max(MIN_MAX_PX, Math.min(cap, px))`.
pub fn clamp(px: f64, cap: f64) -> f64 {
    MIN_MAX_PX.max(cap.min(px))
}

/// A drag that began at `start_y` with the box `start_height` tall, now at
/// `y` (:865, :873): up (a smaller `y`) is taller.
pub fn dragged(start_height: f64, start_y: f64, y: f64, cap: f64) -> f64 {
    clamp(start_height + (start_y - y), cap)
}

/// The release (:876-891): the pin to keep, or `None` at
/// [`RESET_THRESHOLD_PX`] or less (the pin and its stored value go).
pub fn released(final_px: f64) -> Option<f64> {
    (final_px > RESET_THRESHOLD_PX).then_some(final_px)
}

/// Arrow Up (`up`) or Down on the focused handle (:2033-2040): the pin, or
/// the box's own height without one, moved by [`KEY_STEP_PX`] and clamped.
/// The keys never drop the pin.
pub fn nudged(current: f64, up: bool, cap: f64) -> f64 {
    clamp(current + if up { KEY_STEP_PX } else { -KEY_STEP_PX }, cap)
}

/// `aria-valuemax` (:2026): `Math.floor(window.innerHeight * HARD_CAP_VH)`,
/// without [`hard_cap`]'s floor of 29.
pub fn aria_max(inner_height: f64) -> f64 {
    (inner_height * HARD_CAP_VH).floor()
}

/// `aria-valuenow` (:2027): the pin, else [`DEFAULT_MAX_PX`].
pub fn aria_now(user_max: Option<f64>) -> f64 {
    user_max.unwrap_or(DEFAULT_MAX_PX)
}

/// What the handle asks of the window's `localStorage`.
#[derive(Clone, Debug, PartialEq)]
pub enum Store {
    /// `setItem(STORAGE_KEY, value)`.
    Set(String),
    /// `removeItem(STORAGE_KEY)`.
    Remove,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_are_the_ts_s() {
        assert_eq!(DEFAULT_MAX_PX, 320.);
        assert_eq!(MIN_MAX_PX, 28.);
        assert_eq!(RESET_THRESHOLD_PX, 36.);
        assert_eq!(HARD_CAP_VH, 0.7);
        assert_eq!(STORAGE_KEY, "claudius.prompt.maxHeight");
        assert_eq!(KEY_STEP_PX, 24.);
        assert_eq!(HANDLE_LABEL, "Resize composer");
        assert_eq!(HANDLE_TITLE, "Drag to resize \u{b7} double-click to reset");
        assert_eq!(HANDLE_ID, "composer-resize-handle");
        assert_eq!((HANDLE_PX, HANDLE_BAR_H, HANDLE_BAR_W), (8., 2., 48.));
    }

    #[test]
    fn the_stored_height_is_read_as_number_does() {
        assert_eq!(read(None), None);
        assert_eq!(read(Some("200")), Some(200.));
        assert_eq!(read(Some("28")), Some(28.), "the floor itself is kept");
        assert_eq!(read(Some("27.99")), None);
        assert_eq!(read(Some("12")), None);
        // `Number("")` is 0, `Number("abc")` NaN.
        assert_eq!(read(Some("")), None);
        assert_eq!(read(Some("abc")), None);
        assert_eq!(read(Some("200px")), None);
        assert_eq!(read(Some("Infinity")), None);
        assert_eq!(read(Some("-200")), None);
        // `Number` trims, and reads hex and exponents.
        assert_eq!(read(Some(" 150.5 ")), Some(150.5));
        assert_eq!(read(Some("0x40")), Some(64.));
        assert_eq!(read(Some("1e2")), Some(100.));
        // No upper bound on the read.
        assert_eq!(read(Some("5000")), Some(5000.));
    }

    #[test]
    fn the_stored_text_is_string_of_the_number() {
        assert_eq!(stored(200.), "200");
        assert_eq!(stored(150.5), "150.5");
        assert_eq!(stored(28.), "28");
        assert_eq!(read(Some(&stored(344.))), Some(344.));
    }

    #[test]
    fn the_cap_is_70_percent_of_the_window_floored_and_at_least_29() {
        assert_eq!(hard_cap(800.), 560.);
        assert_eq!(hard_cap(701.), 490.);
        assert_eq!(hard_cap(1000.5), 700.);
        assert_eq!(hard_cap(40.), 29.);
        assert_eq!(hard_cap(0.), 29.);
        assert_eq!(aria_max(800.), 560.);
        assert_eq!(aria_max(40.), 28., "the attribute has no floor of 29");
    }

    #[test]
    fn a_drag_up_is_taller_and_stays_within_the_bounds() {
        let cap = hard_cap(800.);
        assert_eq!(dragged(24., 500., 400., cap), 124.);
        assert_eq!(dragged(124., 400., 450., cap), 74.);
        assert_eq!(
            dragged(24., 500., 500., cap),
            28.,
            "a still press: the floor"
        );
        assert_eq!(dragged(24., 500., 900., cap), 28.);
        assert_eq!(dragged(24., 500., -900., cap), 560.);
        assert_eq!(dragged(320., 500., 499.5, cap), 320.5);
        assert_eq!(clamp(28., cap), 28.);
        assert_eq!(clamp(560., cap), 560.);
        assert_eq!(clamp(561., cap), 560.);
    }

    #[test]
    fn a_release_at_36_or_less_drops_the_pin() {
        assert_eq!(released(28.), None);
        assert_eq!(released(36.), None);
        assert_eq!(released(36.5), Some(36.5));
        assert_eq!(released(37.), Some(37.));
        assert_eq!(released(560.), Some(560.));
    }

    #[test]
    fn the_arrows_move_the_pin_by_24_and_never_drop_it() {
        let cap = hard_cap(800.);
        assert_eq!(nudged(320., true, cap), 344.);
        assert_eq!(nudged(320., false, cap), 296.);
        assert_eq!(nudged(550., true, cap), 560.);
        assert_eq!(nudged(40., false, cap), 28.);
        assert_eq!(nudged(28., false, cap), 28., "kept at the floor, not reset");
        assert_eq!(nudged(24., true, cap), 48.);
    }

    #[test]
    fn the_separator_s_value_is_the_pin_or_320() {
        assert_eq!(aria_now(None), 320.);
        assert_eq!(aria_now(Some(96.)), 96.);
    }
}
