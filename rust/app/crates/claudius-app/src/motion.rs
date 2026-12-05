//! The shell's two decorative motions (U04c): the tab `StatusDot`'s pulse
//! (`SessionTabs.tsx` :1102–1124, Tailwind's `animate-pulse`) and the nav
//! rail's `AnimatedGlyph` (`SideNav.tsx` :122–160, `globals.css`'s
//! `glyph-fade`).
//!
//! Both are GPUI `with_animation`s, so [`App::reduce_motion`] stills them as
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
//! reads it ([`os_reduce_motion`]) at launch and each time the window
//! becomes active (`chrome.rs`).
//!
//! [`App::reduce_motion`]: gpui_kit::App::reduce_motion

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

/// Tailwind's `--animate-pulse`: `pulse 2s cubic-bezier(0.4, 0, 0.6, 1)
/// infinite`, `50% { opacity: .5 }`.
pub const PULSE: Duration = Duration::from_secs(2);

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

/// CSS `cubic-bezier(x1, y1, x2, y2)` at progress `t` (0..=1): the curve's
/// y where its x is `t` (x is monotonic for `x1, x2` in 0..=1, so a
/// bisection finds it; 30 halvings are below a millionth).
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let bez = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.;
        if bez(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.)
}

/// The pulsing dot's opacity at `t` (0..=1) of a [`PULSE`] cycle: 1 → 0.5 at
/// the half → 1, each half eased by `cubic-bezier(0.4, 0, 0.6, 1)` (CSS
/// applies the timing function between keyframes).
pub fn pulse_opacity(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let ease = |p: f32| cubic_bezier(0.4, 0., 0.6, 1., p);
    if t < 0.5 {
        1. - 0.5 * ease(t / 0.5)
    } else {
        0.5 + 0.5 * ease((t - 0.5) / 0.5)
    }
}

/// `glyph-fade` at `t` (0..=1): `(opacity, translateY px, scale)`. From
/// `0% { opacity: 0; translateY(2px) scale(.92) }` to `40% { opacity: 1;
/// none }`, eased `ease-out`, then held.
pub fn glyph_fade(t: f32) -> (f32, f32, f32) {
    let p = cubic_bezier(0., 0., 0.58, 1., (t / 0.4).clamp(0., 1.));
    (p, 2. * (1. - p), 0.92 + 0.08 * p)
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

/// What reads the OS's "Reduce motion" (off the main thread).
pub type OsMotion = Arc<dyn Fn() -> bool + Send + Sync>;

/// `defaults read com.apple.universalaccess reduceMotion`'s answer: `1`
/// is on; `0`, or the key never set (a failed read), is off.
pub fn parse_reduce_motion_default(success: bool, stdout: &str) -> bool {
    success && stdout.trim() == "1"
}

/// macOS "Reduce motion" (System Settings → Accessibility → Display), the
/// preference `NSWorkspace`'s `accessibilityDisplayShouldReduceMotion` and
/// the browser's media query read. Read only; off elsewhere.
pub fn os_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .stderr(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| {
                parse_reduce_motion_default(o.status.success(), &String::from_utf8_lossy(&o.stdout))
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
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

    #[test]
    fn the_defaults_answer_reads_one_as_on() {
        assert!(parse_reduce_motion_default(true, "1\n"));
        assert!(!parse_reduce_motion_default(true, "0\n"));
        // The key was never set: `defaults` exits 1.
        assert!(!parse_reduce_motion_default(false, ""));
        assert!(!parse_reduce_motion_default(false, "1"));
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
