//! The shell's two decorative motions (U04c): the tab `StatusDot`'s pulse
//! (`SessionTabs.tsx` :1102–1124, Tailwind's `animate-pulse`) and the nav
//! rail's `AnimatedGlyph` (`SideNav.tsx` :122–160, `globals.css`'s
//! `glyph-fade`).
//!
//! The dot is the shared [`claudius_gpui_theme::motion::pulse`], the glyph a
//! GPUI `with_animation`: [`App::reduce_motion`] stills them as
//! `globals.css`'s reduced-motion rule does (a 0.01 ms, single-run
//! animation): the dot rests at full opacity, a glyph shows at once. As in
//! the React rail, the glyph still steps through the alphabet then: only
//! its fade is CSS, the step is a 350 ms `setInterval`.
//!
//! What sets the flag (U04l): the OS's "Reduce motion" (the media query
//! `prefers-reduced-motion: reduce`) or the user-scope
//! `prefersReducedMotion` setting (`useReducedMotionSetting`'s
//! `data-reduced-motion="1"`), either one ([`reduce_motion`]). GPUI
//! neither reads the OS setting nor reports its changes, so the shell
//! reads it at launch and follows macOS display-option notifications
//! ([`OsMotion`], U04n).
//!
//! [`App::reduce_motion`]: gpui_kit::App::reduce_motion

use std::time::Duration;

use serde_json::Value;

/// Tailwind's `--animate-pulse`: `pulse 2s cubic-bezier(0.4, 0, 0.6, 1)
/// infinite`, `50% { opacity: .5 }` (shared in `claudius_gpui_theme::motion`).
pub use claudius_gpui_theme::motion::{PULSE, cubic_bezier, pulse_opacity};

/// `AnimatedGlyph`'s step (`setInterval(…, 350)`) and `animate-glyph-fade`'s
/// length (`glyph-fade 350ms ease-out`).
pub const GLYPH_STEP: Duration = Duration::from_millis(350);

/// `OLD_ITALIC`: U+10300 … U+1031A.
pub const OLD_ITALIC: [&str; 27] = [
    "\u{10300}",
    "\u{10301}",
    "\u{10302}",
    "\u{10303}",
    "\u{10304}",
    "\u{10305}",
    "\u{10306}",
    "\u{10307}",
    "\u{10308}",
    "\u{10309}",
    "\u{1030A}",
    "\u{1030B}",
    "\u{1030C}",
    "\u{1030D}",
    "\u{1030E}",
    "\u{1030F}",
    "\u{10310}",
    "\u{10311}",
    "\u{10312}",
    "\u{10313}",
    "\u{10314}",
    "\u{10315}",
    "\u{10316}",
    "\u{10317}",
    "\u{10318}",
    "\u{10319}",
    "\u{1031A}",
];

/// `C_INDEX`: 𐌂 (U+10302), the glyph at rest.
pub const C_INDEX: usize = 2;

/// `glyph-fade` at `t` (0..=1): `(opacity, translateY px, scale)`. From
/// `0% { opacity: 0; translateY(2px) scale(.92) }` to `40% { opacity: 1;
/// none }`, eased `ease-out`, then held.
pub fn glyph_fade(t: f32) -> (f32, f32, f32) {
    let p = cubic_bezier(0., 0., 0.58, 1., (t / 0.4).clamp(0., 1.));
    (p, 2. * (1. - p), 0.92 + 0.08 * p)
}

/// The glyph's size at rest, `text-base`.
pub const GLYPH_PX: f32 = 16.;

/// The part of [`GLYPH_STEP`] in which the glyph moves (the keyframes hold
/// after their 40 %).
pub const GLYPH_FADE: Duration = Duration::from_millis(140);

/// The sizes a glyph fades in through, before [`GLYPH_PX`]. GPUI keeps a
/// picture of each glyph at each size it was ever drawn at, so the scale
/// must not be drawn as it comes.
const GLYPH_SIZES: f32 = 4.;

/// The redraws a second that show each of [`GLYPH_SIZES`] once: a quarter
/// of [`GLYPH_FADE`] apart and a hair more, so the fourth is past its end
/// and asks for no other.
pub const GLYPH_FADE_FPS: f32 = 28.5;

/// The font size at `t` (0..=1) of [`GLYPH_FADE`]: `glyph-fade`'s scale at
/// the last quarter begun.
pub fn glyph_size(t: f32) -> f32 {
    let quarter = (t * GLYPH_SIZES).floor() / GLYPH_SIZES;
    if quarter >= 1. {
        return GLYPH_PX;
    }
    let (_, _, scale) = glyph_fade(quarter * 0.4);
    GLYPH_PX * scale
}

/// The glyph after `index` (`(n + 1) % OLD_ITALIC.length`).
pub fn next_glyph(index: usize) -> usize {
    (index + 1) % OLD_ITALIC.len()
}

// ---- reduced motion (U04l) -----------------------------------------------

/// `shouldForceReducedMotion(value)` (reduced-motion.ts:17): only an
/// explicit `true` forces reduced motion; unset, `false` or any other
/// value leaves it to the OS.
pub fn should_force_reduced_motion(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true)))
}

/// Whether the motion stills (`globals.css` :321–338): the OS asks for it
/// (`@media (prefers-reduced-motion: reduce)`) or the setting forces it
/// (`:root[data-reduced-motion="1"]`).
pub fn reduce_motion(os: bool, forced: bool) -> bool {
    os || forced
}

/// A display-option notification only wakes the GPUI task. Read the latest
/// flag on that task, so bursts coalesce and callbacks never touch GPUI.
pub struct OsMotion {
    read: Box<dyn Fn() -> bool>,
    changes: tokio::sync::mpsc::Receiver<()>,
    #[cfg(target_os = "macos")]
    _observer: mac::Observer,
}

impl OsMotion {
    pub(crate) fn current(&self) -> bool {
        (self.read)()
    }

    pub(crate) async fn changed(&mut self) -> Option<bool> {
        self.changes.recv().await?;
        Some(self.current())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn os_motion() -> Option<OsMotion> {
    None
}

#[cfg(target_os = "macos")]
pub fn os_motion() -> Option<OsMotion> {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    Some(OsMotion::observe(
        workspace.notificationCenter(),
        move || workspace.accessibilityDisplayShouldReduceMotion(),
    ))
}

#[cfg(target_os = "macos")]
mod mac {
    use super::OsMotion;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_app_kit::NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification;
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    use std::ptr::NonNull;

    pub(super) struct Observer {
        center: Retained<NSNotificationCenter>,
        token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl Drop for Observer {
        fn drop(&mut self) {
            // SAFETY: this is the token registered on this exact center.
            unsafe { self.center.removeObserver(self.token.as_ref()) }
        }
    }

    impl OsMotion {
        /// Accept a private notification center for headless tests.
        pub fn observe(
            center: Retained<NSNotificationCenter>,
            read: impl Fn() -> bool + 'static,
        ) -> Self {
            let (wake, changes) = tokio::sync::mpsc::channel(1);
            let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                let _ = wake.try_send(());
            });
            // SAFETY: the center copies the block, whose only capture is
            // an owned, thread-safe sender. No notification data escapes.
            let token = unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                    None,
                    None,
                    &block,
                )
            };
            Self {
                read: Box::new(read),
                changes,
                _observer: Observer { center, token },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn bezier_matches_known_points() {
        // `linear` and the end points.
        assert!(close(cubic_bezier(0., 0., 1., 1., 0.3), 0.3));
        assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 0.), 0.));
        assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 1.), 1.));
        // A symmetric curve is 0.5 at 0.5.
        assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 0.5), 0.5));
        // ease-in-out-ish: slow start, fast middle.
        assert!(cubic_bezier(0.4, 0., 0.6, 1., 0.1) < 0.1);
        assert!(cubic_bezier(0.4, 0., 0.6, 1., 0.9) > 0.9);
        // `ease-out` (0, 0, .58, 1) runs ahead of linear.
        assert!(cubic_bezier(0., 0., 0.58, 1., 0.25) > 0.25);
        // Out-of-range input clamps.
        assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 2.), 1.));
    }

    #[test]
    fn the_pulse_dims_to_half_and_back() {
        assert!(close(pulse_opacity(0.), 1.));
        assert!(close(pulse_opacity(0.5), 0.5));
        assert!(close(pulse_opacity(1.), 1.));
        assert!(close(pulse_opacity(0.25), 0.75));
        assert!(close(pulse_opacity(0.75), 0.75));
        // Falling, then rising.
        let a: Vec<f32> = (0..=10).map(|i| pulse_opacity(i as f32 / 20.)).collect();
        assert!(a.windows(2).all(|w| w[1] <= w[0]));
        let b: Vec<f32> = (10..=20).map(|i| pulse_opacity(i as f32 / 20.)).collect();
        assert!(b.windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn the_glyph_fades_in_over_the_first_forty_percent() {
        let (o, dy, s) = glyph_fade(0.);
        assert!(close(o, 0.) && close(dy, 2.) && close(s, 0.92));
        let (o, dy, s) = glyph_fade(0.4);
        assert!(close(o, 1.) && close(dy, 0.) && close(s, 1.));
        assert_eq!(glyph_fade(1.), glyph_fade(0.4));
        let (o, ..) = glyph_fade(0.2);
        assert!(
            o > 0.5 && o < 1.,
            "ease-out: past half way at half time: {o}"
        );
    }

    #[test]
    fn the_glyph_has_five_sizes_whenever_it_is_drawn() {
        let mut sizes: Vec<f32> = (0..=1000).map(|i| glyph_size(i as f32 / 1000.)).collect();
        sizes.dedup();
        assert_eq!(sizes.len(), 5, "{sizes:?}");
        assert!(sizes.windows(2).all(|w| w[0] < w[1]), "{sizes:?}");
        assert!(close(sizes[0], 0.92 * 16.));
        assert_eq!(sizes[4], GLYPH_PX);
        // Four redraws end the fade, not five.
        assert!(4. / GLYPH_FADE_FPS > GLYPH_FADE.as_secs_f32());
        assert!(4. / GLYPH_FADE_FPS < GLYPH_FADE.as_secs_f32() + 0.001);
        assert_eq!(GLYPH_FADE * 10, GLYPH_STEP * 4);
    }

    #[test]
    fn only_an_explicit_true_forces_reduced_motion() {
        // reduced-motion.ts:17: `value === true`.
        use serde_json::json;
        assert!(should_force_reduced_motion(Some(&json!(true))));
        for v in [
            json!(false),
            json!("true"),
            json!(1),
            json!(null),
            json!({}),
        ] {
            assert!(!should_force_reduced_motion(Some(&v)), "{v}");
        }
        assert!(!should_force_reduced_motion(None));
    }

    #[test]
    fn the_os_or_the_setting_stills_the_motion() {
        // globals.css :327 (the media query) and :335 (the attribute).
        assert!(!reduce_motion(false, false));
        assert!(reduce_motion(true, false));
        assert!(reduce_motion(false, true));
        assert!(reduce_motion(true, true));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dropping_the_observer_unregisters_the_callback() {
        let center = objc2_foundation::NSNotificationCenter::new();
        let source = OsMotion::observe(center.clone(), || false);
        assert!(!source.changes.is_closed());
        drop(source._observer);
        // Keep the center alive. Removing the token must release the
        // callback and its sole sender before the center goes away.
        assert!(source.changes.is_closed());
        drop(center);
    }

    #[test]
    fn the_glyph_steps_through_the_alphabet() {
        assert_eq!(OLD_ITALIC[C_INDEX], "\u{10302}");
        assert_eq!(next_glyph(C_INDEX), 3);
        assert_eq!(next_glyph(26), 0);
        let mut i = C_INDEX;
        for _ in 0..27 {
            i = next_glyph(i);
        }
        assert_eq!(i, C_INDEX);
    }
}
