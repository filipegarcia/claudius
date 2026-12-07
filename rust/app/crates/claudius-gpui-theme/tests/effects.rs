//! What GPUI's styles lack, shared by the pages (U14c2, U13g3):
//! `animate-pulse`'s curve ([`motion`]), `letter-spacing` ([`tracking`],
//! measured with gpui's CoreText text system on macOS) and `resize-y`'s
//! heights and corner drawing ([`resize`]).

use claudius_gpui_theme::motion::{PULSE, cubic_bezier, pulse_opacity};
use claudius_gpui_theme::resize::{Heights, RESIZE_MIN_PX, grip_strokes, resized_height};
use claudius_gpui_theme::tracking::{
    TRACKING_WIDE, TRACKING_WIDER, glyph_shift, letter_spacing, tracked_width,
};
use gpui::px;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

// ---- motion -------------------------------------------------------------------

#[test]
fn the_pulse_is_tailwind_s_two_second_cycle() {
    assert_eq!(PULSE.as_millis(), 2_000);
}

#[test]
fn cubic_bezier_matches_a_double_precision_solve() {
    // cubic-bezier(0.4, 0, 0.6, 1), solved to 200 halvings in f64
    // (scratch bezier_ref.py).
    for (x, y) in [
        (0.1, 0.021337),
        (0.2, 0.086497),
        (0.3, 0.194157),
        (0.4, 0.336932),
    ] {
        let got = cubic_bezier(0.4, 0., 0.6, 1., x);
        assert!(close(got, y), "ease({x}) = {got}, want {y}");
        // The curve is symmetric about its middle.
        let mirrored = cubic_bezier(0.4, 0., 0.6, 1., 1. - x);
        assert!(close(mirrored, 1. - y), "ease({}) = {mirrored}", 1. - x);
    }
    assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 0.5), 0.5));
    // Clamped to the curve's ends.
    assert!(close(cubic_bezier(0.4, 0., 0.6, 1., -1.), 0.));
    assert!(close(cubic_bezier(0.4, 0., 0.6, 1., 2.), 1.));
    // Another curve: ease-out's y runs ahead of x.
    assert!(cubic_bezier(0., 0., 0.58, 1., 0.25) > 0.25);
}

#[test]
fn the_pulse_fades_to_half_and_back_easing_each_half() {
    assert!(close(pulse_opacity(0.), 1.));
    assert!(close(pulse_opacity(0.25), 0.75));
    assert!(close(pulse_opacity(0.5), 0.5));
    assert!(close(pulse_opacity(0.75), 0.75));
    for (t, want) in [
        (0.05, 0.989331),
        (0.1, 0.956751),
        (0.2, 0.831534),
        (0.4, 0.543249),
        (0.6, 0.543249),
        (0.9, 0.956751),
    ] {
        let got = pulse_opacity(t);
        assert!(close(got, want), "pulse({t}) = {got}, want {want}");
    }
    // Phases past a cycle wrap.
    assert!(close(pulse_opacity(1.25), 0.75));
    assert!(close(pulse_opacity(1.), 1.));
    assert!(close(pulse_opacity(-0.25), 0.75));
    // Never below half.
    assert!((0..=100).all(|i| pulse_opacity(i as f32 / 100.) >= 0.5 - 1e-6));
}

// ---- tracking -----------------------------------------------------------------

#[test]
fn tailwind_s_tracking_steps() {
    assert_eq!(TRACKING_WIDE, 0.025);
    assert_eq!(TRACKING_WIDER, 0.05);
    assert_eq!(letter_spacing(px(10.), TRACKING_WIDE), px(0.25));
    assert_eq!(letter_spacing(px(12.), TRACKING_WIDER), px(0.6));
}

#[test]
fn the_spacing_follows_every_character_including_the_last() {
    assert_eq!(tracked_width(px(50.), 12, px(0.25)), px(53.));
    assert_eq!(tracked_width(px(50.), 0, px(0.25)), px(50.));
    assert_eq!(glyph_shift("DURABLE", 0, px(0.5)), px(0.));
    assert_eq!(glyph_shift("DURABLE", 1, px(0.5)), px(0.5));
    assert_eq!(glyph_shift("DURABLE", 6, px(0.5)), px(3.));
    // By character, not byte: "É" is two bytes.
    assert_eq!(glyph_shift("\u{c9}TE", 2, px(1.)), px(1.));
    assert_eq!(glyph_shift("\u{c9}TE", 3, px(1.)), px(2.));
}

#[cfg(target_os = "macos")]
mod measured {
    use std::sync::Arc;

    use claudius_gpui_theme::ThemeName;
    use claudius_gpui_theme::tracking::{TRACKING_WIDE, glyph_xs, tracked};
    use gpui::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div,
        px, size,
    };
    use gpui_apple::AppleTextSystem;

    struct Labels;

    impl Render for Labels {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            // Each label in a row of its own, as wide as its content.
            let row = |sel: &'static str, label: gpui::AnyElement| {
                div()
                    .flex()
                    .text_size(px(10.))
                    .child(div().debug_selector(move || sel.into()).child(label))
            };
            div()
                .flex()
                .flex_col()
                .font_family(claudius_gpui_theme::fonts::SANS)
                .child(row("plain", "DURABLE JOBS".into_any_element()))
                .child(row(
                    "tracked",
                    tracked("DURABLE JOBS", TRACKING_WIDE).into_any_element(),
                ))
                .child(
                    row(
                        "tracked-tall",
                        tracked("A", TRACKING_WIDE).into_any_element(),
                    )
                    .line_height(px(16.)),
                )
                // Non-ASCII: the spacing is per character, not per byte.
                .child(row("plain-accented", "\u{c9}T\u{c9}".into_any_element()))
                .child(row(
                    "tracked-accented",
                    tracked("\u{c9}T\u{c9}", 1.).into_any_element(),
                ))
        }
    }

    #[test]
    fn a_tracked_label_is_its_text_s_width_plus_the_spacing_per_character() {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        let (handle, _) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Labels))
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(400.), px(200.)));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let plain = cx.debug_bounds("plain").unwrap();
        let tracked = cx.debug_bounds("tracked").unwrap();
        // 12 characters at 0.25 px each; the text's line box height.
        assert!(f32::from(plain.size.width) > 40.);
        assert_eq!(tracked.size.width, plain.size.width + px(3.));
        assert_eq!(tracked.size.height, plain.size.height);
        // The inherited line height sizes the box.
        let tall = cx.debug_bounds("tracked-tall").unwrap();
        assert_eq!(tall.size.height, px(16.));
        // 1em at 10 px after each of 3 characters (5 bytes).
        let plain = cx.debug_bounds("plain-accented").unwrap();
        let wide = cx.debug_bounds("tracked-accented").unwrap();
        assert_eq!(wide.size.width, plain.size.width + px(30.));

        // Each glyph paints at its shaped x plus the spacing per character
        // before it.
        let (shaped, moved) = cx.update(|window, _| {
            let style = window.text_style();
            let run = style.to_run("DURABLE".len());
            let line = window
                .text_system()
                .shape_line("DURABLE".into(), px(10.), &[run], None);
            let shaped: Vec<_> = line
                .runs
                .iter()
                .flat_map(|r| r.glyphs.iter().map(|g| g.position.x))
                .collect();
            (shaped, glyph_xs(&line, "DURABLE", px(2.)))
        });
        assert_eq!(shaped.len(), 7);
        let want: Vec<_> = shaped
            .iter()
            .enumerate()
            .map(|(i, x)| *x + px(2. * i as f32))
            .collect();
        assert_eq!(moved, want);
    }
}

// ---- resize -------------------------------------------------------------------

#[test]
fn a_drag_moves_the_height_down_to_chromium_s_floor() {
    assert_eq!(RESIZE_MIN_PX, 15.);
    assert_eq!(resized_height(80., 40.), 120.);
    assert_eq!(resized_height(80., -40.), 40.);
    assert_eq!(resized_height(80., -65.), 15.);
    assert_eq!(resized_height(80., -500.), 15.);
    // No ceiling.
    assert_eq!(resized_height(80., 5_000.), 5_080.);
}

#[test]
fn heights_follow_the_press_and_start_from_the_last_drag() {
    let mut h = Heights::default();
    assert_eq!(h.height(2, 80.), 80.);
    // No press: a move changes nothing.
    assert!(!h.drag(500.));
    assert_eq!(h.height(0, 80.), 80.);
    h.press(2, 100., 80.);
    assert!(h.drag(130.));
    assert_eq!(h.height(2, 80.), 110.);
    // The same spot again: no change.
    assert!(!h.drag(130.));
    // Back up past the start.
    assert!(h.drag(60.));
    assert_eq!(h.height(2, 80.), 40.);
    // Only the pressed box moved.
    assert_eq!(h.height(0, 80.), 80.);
    assert_eq!(h.height(1, 80.), 80.);
    h.release();
    assert!(!h.drag(300.));
    assert_eq!(h.height(2, 80.), 40.);
    // The next press starts from the dragged height, not the default.
    h.press(2, 0., 80.);
    assert!(h.drag(10.));
    assert_eq!(h.height(2, 80.), 50.);
    assert!(h.drag(-100.));
    assert_eq!(h.height(2, 80.), 15.);
    // A lower box after a higher one.
    h.press(0, 10., 80.);
    assert!(h.drag(15.));
    assert_eq!(h.height(0, 80.), 85.);
    assert_eq!(h.height(2, 80.), 15.);
}

#[test]
fn the_grip_is_chromium_s_two_strokes_and_their_light_twins() {
    let s = grip_strokes(15.);
    // Dark: (14, 7) -> (7, 14) and (14, 11) -> (11, 14).
    assert_eq!(s[0], ((14., 7.), (7., 14.)));
    assert_eq!(s[1], ((14., 11.), (11., 14.)));
    // Light: a pixel under, ending a pixel right.
    assert_eq!(s[2], ((14., 8.), (8., 14.)));
    assert_eq!(s[3], ((14., 12.), (12., 14.)));
}
