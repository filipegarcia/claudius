//! The select's rules without a window: Blink's type-ahead
//! (`type_ahead.cc`), what each key does open and closed (Chromium on
//! macOS; see the crate docs), and where the open list goes (Chromium's
//! popup placement, `picker_common.js`; U37c).

use std::time::{Duration, Instant};

use claudius_select::keys::{Answer, Core, Key, Outcome, page};
use claudius_select::place::{area, frame, layout_cap, place, room};
use claudius_select::type_ahead::{TIMEOUT, TypeAhead};
use claudius_select::{Ids, Spec};
use gpui::{Bounds, Decorations, Edges, Pixels, Tiling, point, px, size};

const EVENTS: [&str; 7] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "SessionStart",
    "Stop",
    "SubagentStop",
];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ---- type-ahead ------------------------------------------------------------

#[test]
fn a_first_character_finds_the_next_option_after_the_selected_one() {
    let t0 = Instant::now();
    let mut t = TypeAhead::default();
    // From PreToolUse (0), "p" starts one past it: PostToolUse.
    assert_eq!(t.handle('p', t0, Some(0), &EVENTS), Some(1));
    // From nothing selected, the search starts at 1 too (Blink: `selected
    // < 0 ? 0 : selected` plus the offset).
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('p', t0, None, &EVENTS), Some(1));
    // And wraps.
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('p', t0, Some(4), &EVENTS), Some(0));
}

#[test]
fn more_characters_match_a_prefix_from_the_selected_option() {
    let t0 = Instant::now();
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('s', t0, Some(0), &EVENTS), Some(4));
    // "su": from SessionStart itself (offset 0 past the first character).
    assert_eq!(t.handle('u', t0 + ms(100), Some(4), &EVENTS), Some(6));
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('s', t0, Some(4), &EVENTS), Some(5));
    // "se" from Stop: SessionStart again (wrapping).
    assert_eq!(t.handle('e', t0 + ms(100), Some(5), &EVENTS), Some(4));
    // The selected option itself matches once the buffer has two.
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('p', t0, Some(1), &EVENTS), Some(2));
    assert_eq!(t.handle('o', t0 + ms(10), Some(2), &EVENTS), Some(2));
    assert_eq!(t.handle('s', t0 + ms(20), Some(2), &EVENTS), Some(2));
    assert_eq!(t.handle('t', t0 + ms(30), Some(2), &EVENTS), Some(2));
    assert_eq!(t.handle('x', t0 + ms(40), Some(2), &EVENTS), None);
}

#[test]
fn the_same_first_character_cycles() {
    let t0 = Instant::now();
    let mut t = TypeAhead::default();
    let mut at = Some(0);
    let mut seen = Vec::new();
    for n in 0..5 {
        at = t.handle('p', t0 + ms(100 * n), at, &EVENTS);
        seen.push(at.unwrap());
    }
    assert_eq!(seen, vec![1, 2, 3, 0, 1]);
    // A different character after the cycle is a prefix of the buffer
    // "pppppo": nothing matches.
    assert_eq!(t.handle('o', t0 + ms(600), at, &EVENTS), None);
}

#[test]
fn the_first_character_again_after_more_is_a_prefix_not_a_cycle() {
    // "ab" then "a": the buffer "aba" (Blink resets the repeating
    // character once the buffer holds two), not a cycle on "a".
    let t0 = Instant::now();
    let labels = ["aba", "abb", "ac"];
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('a', t0, None, &labels), Some(1));
    assert_eq!(t.handle('b', t0 + ms(10), Some(1), &labels), Some(1));
    assert_eq!(t.handle('a', t0 + ms(20), Some(1), &labels), Some(0));
}

#[test]
fn a_pause_longer_than_a_second_starts_over() {
    let t0 = Instant::now();
    let mut t = TypeAhead::default();
    assert!(!t.has_active_session(t0));
    assert_eq!(t.handle('s', t0, Some(0), &EVENTS), Some(4));
    assert!(t.has_active_session(t0 + TIMEOUT));
    assert!(!t.has_active_session(t0 + TIMEOUT + ms(1)));
    // Within the second: "st" (Stop, from SessionStart itself).
    assert_eq!(t.handle('t', t0 + TIMEOUT, Some(4), &EVENTS), Some(5));
    // After it: "u" alone, not "stu".
    assert_eq!(
        t.handle('u', t0 + TIMEOUT * 2 + ms(1), Some(5), &EVENTS),
        None
    );
    assert_eq!(
        t.handle('s', t0 + TIMEOUT * 4, Some(5), &EVENTS),
        Some(6),
        "a fresh 's' from Stop"
    );
    t.reset();
    assert!(!t.has_active_session(t0 + TIMEOUT * 4));
    // A clock that went back is ignored.
    let mut t = TypeAhead::default();
    t.handle('s', t0 + ms(500), Some(0), &EVENTS);
    assert_eq!(t.handle('t', t0, Some(4), &EVENTS), None);
    assert!(!t.has_active_session(t0));
}

#[test]
fn matching_ignores_case_accents_and_leading_space() {
    let t0 = Instant::now();
    let labels = ["  \u{a0}alpha", "\u{c9}cole", "eau", "Zed"];
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('A', t0, Some(3), &labels), Some(0));
    let mut t = TypeAhead::default();
    // "e" from Zed (3) wraps to 0: "École" (1) is the first one.
    assert_eq!(t.handle('e', t0, Some(3), &labels), Some(1));
    assert_eq!(t.handle('a', t0 + ms(10), Some(1), &labels), Some(2));
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('\u{e9}', t0, Some(1), &labels), Some(2));
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('z', t0, Some(3), &labels), Some(3), "itself, last");
    let empty: [&str; 0] = [];
    let mut t = TypeAhead::default();
    assert_eq!(t.handle('a', t0, None, &empty), None);
    assert!(t.has_active_session(t0));
}

// ---- keys --------------------------------------------------------------------

const TYPES: [&str; 4] = ["user", "feedback", "project", "reference"];

fn handled() -> Outcome {
    Outcome {
        answer: None,
        propagate: false,
    }
}

fn answer(a: Answer) -> Outcome {
    Outcome {
        answer: Some(a),
        propagate: false,
    }
}

fn ignored() -> Outcome {
    Outcome {
        answer: None,
        propagate: true,
    }
}

#[test]
fn closed_keys_open_submit_or_go_to_the_page() {
    let t0 = Instant::now();
    let mut c = Core::default();
    for k in [
        Key::Up,
        Key::Down,
        Key::AltUp,
        Key::AltDown,
        Key::F4,
        Key::Space,
    ] {
        assert_eq!(
            c.key(k, t0, false, Some(1), &TYPES),
            answer(Answer::Open),
            "{k:?}"
        );
    }
    assert_eq!(
        c.key(Key::Enter, t0, false, Some(1), &TYPES),
        answer(Answer::Submit)
    );
    for k in [
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Escape,
        Key::Tab,
    ] {
        assert_eq!(c.key(k, t0, false, Some(1), &TYPES), ignored(), "{k:?}");
    }
}

// ---- PageUp / PageDown (U37c) ----------------------------------------------

/// Blink's `NextSelectableOptionPageAway`: a page away, or the farthest
/// option when a page would pass the end.
#[test]
fn open_page_keys_move_a_page_and_stop_at_the_ends() {
    let t0 = Instant::now();
    let labels: Vec<String> = (0..30).map(|i| format!("option {i}")).collect();
    let mut c = Core {
        page: 10,
        ..Core::default()
    };
    c.opened(Some(3));
    assert_eq!(c.key(Key::PageDown, t0, true, Some(3), &labels), handled());
    assert_eq!(c.active, 13);
    c.key(Key::PageDown, t0, true, Some(3), &labels);
    assert_eq!(c.active, 23);
    c.key(Key::PageDown, t0, true, Some(3), &labels);
    assert_eq!(c.active, 29, "stops at the last");
    c.key(Key::PageDown, t0, true, Some(3), &labels);
    assert_eq!(c.active, 29);
    assert_eq!(c.key(Key::PageUp, t0, true, Some(3), &labels), handled());
    assert_eq!(c.active, 19);
    c.key(Key::PageUp, t0, true, Some(3), &labels);
    c.key(Key::PageUp, t0, true, Some(3), &labels);
    assert_eq!(c.active, 0, "stops at the first");
    // Moving doesn't pick: Enter does.
    c.key(Key::PageDown, t0, true, Some(3), &labels);
    assert_eq!(
        c.key(Key::Enter, t0, true, Some(3), &labels),
        answer(Answer::Pick(10))
    );
    // No page measured yet (the list not drawn): one option.
    let mut c = Core::default();
    c.opened(Some(3));
    c.key(Key::PageDown, t0, true, Some(3), &labels);
    assert_eq!(c.active, 4);
    c.key(Key::PageUp, t0, true, Some(3), &labels);
    c.key(Key::PageUp, t0, true, Some(3), &labels);
    assert_eq!(c.active, 2);
    // A short list: a page past the end is the last.
    let mut c = Core {
        page: 10,
        ..Core::default()
    };
    c.opened(Some(1));
    c.key(Key::PageDown, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 3);
}

#[test]
fn a_page_is_the_rows_the_list_shows_less_one() {
    // 10 rows of 24 px: 9.
    assert_eq!(page(240., 24.), 9);
    // A list exactly n rows tall, give or take a rounding, shows n.
    assert_eq!(page(239.8, 24.), 9);
    // A row cut off at the bottom isn't shown.
    assert_eq!(page(250., 24.), 9);
    assert_eq!(page(263.9, 24.), 10);
    // At least one: a list of one or two rows, or none drawn.
    assert_eq!(page(48., 24.), 1);
    assert_eq!(page(24., 24.), 1);
    assert_eq!(page(10., 24.), 1);
    assert_eq!(page(240., 0.), 1);
    assert_eq!(page(0., 24.), 1);
}

// ---- placement (U37c) -------------------------------------------------------

fn trigger(x: f32, y: f32, w: f32, hh: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(hh)))
}

/// A `w` x `hh` window with no frame: its area is its viewport.
fn win(w: f32, hh: f32) -> Bounds<Pixels> {
    area(size(px(w), px(hh)), Edges::default())
}

const GAP: f32 = 4.;

/// Chromium's `_adjustWindowRectVertically`: below when it fits.
#[test]
fn a_list_that_fits_below_goes_below_at_its_own_height() {
    let t = trigger(20., 100., 240., 30.);
    let p = place(t, size(px(240.), px(150.)), win(800., 600.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.origin, point(px(20.), px(134.)));
    assert_eq!(p.height, px(150.));
    // Exactly the room below still fits.
    let p = place(t, size(px(240.), px(466.)), win(800., 600.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.height, px(466.));
    // A pixel more doesn't fit, but there is less room above: still below,
    // a pixel short.
    let p = place(t, size(px(240.), px(467.)), win(800., 600.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.height, px(466.));
}

/// The Schedule effort case: it doesn't fit below, there is more room
/// above, so it goes above, its bottom a gap over the trigger's top.
#[test]
fn a_list_that_does_not_fit_below_goes_above_when_there_is_more_room() {
    let t = trigger(1000., 720., 160., 34.);
    let p = place(t, size(px(160.), px(166.)), win(1224., 790.), px(GAP));
    assert!(p.above);
    assert_eq!(p.height, px(166.));
    assert_eq!(p.origin, point(px(1000.), px(720. - 4. - 166.)));
    // Taller than the room above too: capped to it, at the window's top.
    let p = place(t, size(px(160.), px(900.)), win(1224., 790.), px(GAP));
    assert!(p.above);
    assert_eq!(p.height, px(716.));
    assert_eq!(p.origin.y, px(0.));
}

#[test]
fn a_list_stays_below_capped_when_below_has_as_much_room_or_more() {
    // Neither side fits; below has more: below, as tall as the room.
    let t = trigger(0., 100., 200., 20.);
    let p = place(t, size(px(200.), px(400.)), win(400., 300.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.height, px(176.));
    assert_eq!(p.origin.y, px(124.));
    // The same room on both sides: below (`availableSpaceBelow <
    // availableSpaceAbove` is strict).
    let t = trigger(0., 140., 200., 20.);
    let (above, below) = room(t, win(400., 300.), px(GAP));
    assert_eq!((above, below), (px(136.), px(136.)));
    let p = place(t, size(px(200.), px(200.)), win(400., 300.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.height, px(136.));
    // One pixel more above: above.
    let t = trigger(0., 141., 200., 20.);
    assert!(place(t, size(px(200.), px(200.)), win(400., 300.), px(GAP)).above);
}

#[test]
fn the_room_is_inside_the_window() {
    // A trigger scrolled half out at the top: no room above.
    let t = trigger(0., -10., 200., 30.);
    assert_eq!(room(t, win(400., 300.), px(GAP)), (px(0.), px(276.)));
    // Below the window's bottom: no room below, all of it above.
    let t = trigger(0., 320., 200., 30.);
    assert_eq!(room(t, win(400., 300.), px(GAP)), (px(300.), px(0.)));
    let p = place(t, size(px(200.), px(100.)), win(400., 300.), px(GAP));
    assert!(p.above);
    // Its place, a gap over the trigger, would be past the window's
    // bottom: kept inside.
    assert_eq!(p.origin.y, px(200.));
    // Scrolled out at the top, the list below starts at the window's top.
    let t = trigger(0., -100., 200., 30.);
    let p = place(t, size(px(200.), px(100.)), win(400., 300.), px(GAP));
    assert!(!p.above);
    assert_eq!(p.origin.y, px(0.));
}

/// Chromium's `_adjustWindowRectHorizontally`: the trigger's left edge, or
/// its right edge when the list runs off the right and that keeps it in.
#[test]
fn a_list_running_off_the_right_lines_up_with_the_triggers_right_edge() {
    let list = size(px(160.), px(100.));
    // Fits: the left edges line up.
    let p = place(
        trigger(300., 50., 100., 24.),
        list,
        win(500., 400.),
        px(GAP),
    );
    assert_eq!(p.origin.x, px(300.));
    // Runs off the right: the right edges line up.
    let p = place(
        trigger(380., 50., 100., 24.),
        list,
        win(500., 400.),
        px(GAP),
    );
    assert_eq!(p.origin.x, px(320.));
    // Right-aligned it would run off the left: neither; kept inside the
    // window on the right (`anchored()`'s snap).
    let p = place(trigger(30., 50., 20., 24.), list, win(170., 400.), px(GAP));
    assert_eq!(p.origin.x, px(10.));
    // Wider than the window: at its left edge.
    let p = place(trigger(10., 50., 100., 24.), list, win(120., 400.), px(GAP));
    assert_eq!(p.origin.x, px(0.));
}

/// One layout is enough: laid out at [`layout_cap`], the list fits as it is
/// on whichever side `place` picks.
#[test]
fn a_list_laid_out_at_the_cap_fits_on_the_side_place_picks() {
    let w = win(400., 300.);
    for top in (-40..=340).step_by(5) {
        let t = trigger(10., top as f32, 120., 28.);
        for natural in (0..=600).step_by(7) {
            let natural = px(natural as f32);
            let cap = layout_cap(t, w, px(GAP), px(280.));
            let laid_out = natural.min(cap);
            let p = place(t, size(px(160.), laid_out), w, px(GAP));
            assert_eq!(p.height, laid_out, "top {top}, natural {natural:?}");
            assert!(p.origin.y >= px(0.), "top {top}, natural {natural:?}");
            assert!(
                p.origin.y + p.height <= w.bottom(),
                "top {top}, natural {natural:?}"
            );
        }
    }
    // The cap is the list's max, or the larger room when that is less.
    let t = trigger(0., 200., 100., 20.);
    assert_eq!(layout_cap(t, w, px(GAP), px(280.)), px(196.));
    assert_eq!(layout_cap(t, w, px(GAP), px(150.)), px(150.));
}

// ---- client-side decorations (U37c2) ---------------------------------------

/// The area of a 400 x 300 client-decorated window (Linux: Wayland, X11)
/// with a 10 px client inset (its shadow), its edges tiled as `tiling`
/// says.
fn framed(tiling: Tiling) -> Bounds<Pixels> {
    area(
        size(px(400.), px(300.)),
        frame(Decorations::Client { tiling }, Some(px(10.))),
    )
}

/// gpui-base's `Positioner` (`frame_insets`) and gpui-component's
/// `window_border`: the inset on each edge that isn't tiled, nothing for a
/// server-decorated window.
#[test]
fn the_frame_is_the_client_inset_on_each_untiled_edge() {
    let inset = Some(px(10.));
    assert_eq!(
        frame(
            Decorations::Client {
                tiling: Tiling::default()
            },
            inset
        ),
        Edges::all(px(10.))
    );
    let tiling = Tiling {
        top: true,
        left: false,
        right: true,
        bottom: false,
    };
    assert_eq!(
        frame(Decorations::Client { tiling }, inset),
        Edges {
            top: px(0.),
            right: px(0.),
            bottom: px(10.),
            left: px(10.),
        }
    );
    assert_eq!(
        frame(
            Decorations::Client {
                tiling: Tiling::tiled()
            },
            inset
        ),
        Edges::default()
    );
    // A server-decorated window has no frame, even with a stale inset
    // (decorations can change at runtime; `set_client_inset` stays).
    assert_eq!(frame(Decorations::Server, inset), Edges::default());
    // No inset set: none.
    assert_eq!(
        frame(
            Decorations::Client {
                tiling: Tiling::default()
            },
            None
        ),
        Edges::default()
    );
    // The area is the viewport less the frame, never less than nothing.
    assert_eq!(framed(Tiling::default()), trigger(10., 10., 380., 280.));
    assert_eq!(
        area(size(px(15.), px(8.)), Edges::all(px(10.))),
        trigger(10., 10., 0., 0.)
    );
}

/// The list doesn't run under the frame's shadow: the room above and below
/// stops at the frame, so a list that would have fit below the trigger in
/// the whole viewport goes above, and a capped one ends at the frame.
#[test]
fn a_client_decorated_windows_frame_is_off_the_room() {
    let a = framed(Tiling::default());
    // 100 px down: 86 px above (less the 10 px frame), 166 below.
    let t = trigger(20., 100., 200., 20.);
    assert_eq!(room(t, a, px(GAP)), (px(86.), px(166.)));
    // 170 px would fit in the viewport's 176: capped at the frame instead.
    let p = place(t, size(px(200.), px(170.)), a, px(GAP));
    assert!(!p.above);
    assert_eq!((p.origin.y, p.height), (px(124.), px(166.)));
    assert_eq!(p.origin.y + p.height, px(290.), "the frame's top edge");
    // 200 px down: 186 above, 66 below. 70 px would fit in the viewport's
    // 76 below; in the area it doesn't, and above has more: above.
    let t = trigger(20., 200., 200., 20.);
    assert_eq!(room(t, a, px(GAP)), (px(186.), px(66.)));
    let p = place(t, size(px(200.), px(70.)), a, px(GAP));
    assert!(p.above);
    assert_eq!(p.origin, point(px(20.), px(126.)));
    // Taller than the room above: capped to it, at the frame's bottom edge.
    let p = place(t, size(px(200.), px(300.)), a, px(GAP));
    assert!(p.above);
    assert_eq!((p.origin.y, p.height), (px(10.), px(186.)));
    assert_eq!(layout_cap(t, a, px(GAP), px(280.)), px(186.));
    // Left-aligned it would end under the right edge's frame (400 > 390):
    // lined up with the trigger's right edge.
    let p = place(
        trigger(240., 50., 100., 24.),
        size(px(160.), px(100.)),
        a,
        px(GAP),
    );
    assert_eq!(p.origin.x, px(180.));
    // Wider than the area: at its left edge, not under the left frame.
    let p = place(
        trigger(15., 50., 100., 24.),
        size(px(395.), px(100.)),
        a,
        px(GAP),
    );
    assert_eq!(p.origin.x, px(10.));
    // A list laid out at the cap fits inside the area wherever it goes.
    for top in (-40..=340).step_by(5) {
        let t = trigger(10., top as f32, 120., 28.);
        for natural in (0..=600).step_by(7) {
            let laid_out = px(natural as f32).min(layout_cap(t, a, px(GAP), px(280.)));
            let p = place(t, size(px(160.), laid_out), a, px(GAP));
            assert_eq!(p.height, laid_out, "top {top}, natural {natural}");
            assert!(p.origin.y >= a.top(), "top {top}, natural {natural}");
            assert!(
                p.origin.y + p.height <= a.bottom(),
                "top {top}, natural {natural}"
            );
        }
    }
}

/// Along a tiled edge the frame draws no shadow, so the room runs to the
/// viewport's edge there.
#[test]
fn a_tiled_edge_gives_its_room_back() {
    let a = framed(Tiling {
        top: false,
        left: false,
        right: true,
        bottom: true,
    });
    let t = trigger(20., 200., 200., 20.);
    assert_eq!(room(t, a, px(GAP)), (px(186.), px(76.)));
    let p = place(t, size(px(200.), px(70.)), a, px(GAP));
    assert!(!p.above, "70 px fits in the 76 below");
    assert_eq!(p.origin.y, px(224.));
    let p = place(
        trigger(240., 50., 100., 24.),
        size(px(160.), px(100.)),
        a,
        px(GAP),
    );
    assert_eq!(p.origin.x, px(240.), "it may run to the right edge");
}

#[test]
fn closed_typing_picks_and_space_in_a_session_is_typed() {
    let t0 = Instant::now();
    let mut c = Core::default();
    assert_eq!(
        c.key(Key::Char('p'), t0, false, Some(0), &TYPES),
        answer(Answer::Pick(2))
    );
    // The selected one again: no change.
    let mut c = Core::default();
    assert_eq!(c.key(Key::Char('u'), t0, false, Some(0), &TYPES), handled());
    // Nothing found.
    assert_eq!(
        c.key(Key::Char('x'), t0 + ms(2000), false, Some(0), &TYPES),
        handled()
    );
    // Space within the session is a typed space: "a b" finds "a b".
    let labels = ["a", "a b", "b"];
    let mut c = Core::default();
    assert_eq!(
        c.key(Key::Char('a'), t0, false, Some(2), &labels),
        answer(Answer::Pick(0))
    );
    assert_eq!(
        c.key(Key::Space, t0 + ms(100), false, Some(0), &labels),
        answer(Answer::Pick(1))
    );
    assert_eq!(
        c.key(Key::Char('b'), t0 + ms(200), false, Some(1), &labels),
        handled()
    );
    // After the session, Space opens again.
    assert_eq!(
        c.key(Key::Space, t0 + ms(1300), false, Some(1), &labels),
        answer(Answer::Open)
    );
}

#[test]
fn open_keys_move_the_active_option_and_stop_at_the_ends() {
    let t0 = Instant::now();
    let mut c = Core::default();
    c.opened(Some(1));
    assert_eq!(c.active, 1);
    assert_eq!(c.key(Key::Down, t0, true, Some(1), &TYPES), handled());
    assert_eq!(c.active, 2);
    c.key(Key::AltDown, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 3);
    c.key(Key::Down, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 3, "stops at the last");
    c.key(Key::Up, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 2);
    c.key(Key::AltUp, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 1);
    c.key(Key::Home, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 0);
    c.key(Key::Up, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 0, "stops at the first");
    c.key(Key::End, t0, true, Some(1), &TYPES);
    assert_eq!(c.active, 3);
    assert_eq!(c.key(Key::F4, t0, true, Some(1), &TYPES), handled());
    assert_eq!(c.active, 3);
    c.opened(None);
    assert_eq!(c.active, 0, "nothing selected: the first");
}

#[test]
fn open_enter_space_escape_and_tab() {
    let t0 = Instant::now();
    let mut c = Core::default();
    c.opened(Some(1));
    // Enter on the selected one: no change.
    assert_eq!(
        c.key(Key::Enter, t0, true, Some(1), &TYPES),
        answer(Answer::Close)
    );
    c.active = 3;
    assert_eq!(
        c.key(Key::Enter, t0, true, Some(1), &TYPES),
        answer(Answer::Pick(3))
    );
    assert_eq!(
        c.key(Key::Space, t0, true, Some(1), &TYPES),
        answer(Answer::Pick(3))
    );
    assert_eq!(
        c.key(Key::Escape, t0, true, Some(1), &TYPES),
        answer(Answer::Close)
    );
    assert_eq!(
        c.key(Key::Tab, t0, true, Some(1), &TYPES),
        Outcome {
            answer: Some(Answer::Close),
            propagate: true
        }
    );
    assert_eq!(c.active, 3, "none of them moved it");
}

#[test]
fn open_typing_moves_the_active_option_without_picking() {
    let t0 = Instant::now();
    let mut c = Core::default();
    c.opened(Some(0));
    assert_eq!(c.key(Key::Char('r'), t0, true, Some(0), &TYPES), handled());
    assert_eq!(c.active, 3);
    // Type-ahead searches from the active option, not the selected one.
    assert_eq!(
        c.key(Key::Char('p'), t0 + ms(2000), true, Some(0), &TYPES),
        handled()
    );
    assert_eq!(c.active, 2);
    // Nothing found: it stays.
    c.key(Key::Char('x'), t0 + ms(4000), true, Some(0), &TYPES);
    assert_eq!(c.active, 2);
    // Space within the session is typed ("a b" from "a").
    let labels = ["a", "a b", "b"];
    let mut c = Core::default();
    c.opened(Some(2));
    c.key(Key::Char('a'), t0, true, Some(2), &labels);
    assert_eq!(c.active, 0);
    assert_eq!(
        c.key(Key::Space, t0 + ms(100), true, Some(2), &labels),
        handled()
    );
    assert_eq!(c.active, 1);
    // Out of the session, Space picks.
    assert_eq!(
        c.key(Key::Space, t0 + ms(1500), true, Some(2), &labels),
        answer(Answer::Pick(1))
    );
}

#[test]
fn a_pick_out_of_range_or_of_the_selected_option_closes() {
    let c = Core::default();
    assert_eq!(c.pick(2, Some(1), &TYPES), Answer::Pick(2));
    assert_eq!(c.pick(1, Some(1), &TYPES), Answer::Close);
    assert_eq!(c.pick(4, Some(1), &TYPES), Answer::Close);
    assert_eq!(c.pick(0, None, &TYPES), Answer::Pick(0));
    // An empty list: the keys don't panic.
    let empty: [&str; 0] = [];
    let mut c = Core::default();
    c.opened(None);
    let t0 = Instant::now();
    for k in [Key::Down, Key::Up, Key::End, Key::Home] {
        c.key(k, t0, true, None, &empty);
        assert_eq!(c.active, 0);
    }
    assert_eq!(
        c.key(Key::Enter, t0, true, None, &empty),
        answer(Answer::Close)
    );
}

// ---- the spec --------------------------------------------------------------

#[test]
fn ids_and_the_triggers_text() {
    let i = Ids::new("hook-form-event");
    assert_eq!(i.trigger.as_ref(), "hook-form-event");
    assert_eq!(i.list.as_ref(), "hook-form-event-list");
    assert_eq!(i.option("Stop"), "hook-form-event-option-Stop");
    let i = Ids::new("auto-create-type").options("auto-create-type");
    assert_eq!(i.option("feedback"), "auto-create-type-feedback");
    assert_eq!(i.list.as_ref(), "auto-create-type-list");
    let s = Spec::new(Ids::new("x"), TYPES, Some(2));
    assert_eq!(s.text().as_ref(), "project");
    assert!(!s.open);
    assert!(s.clone().open(true).open);
    assert_eq!(Spec::new(Ids::new("x"), TYPES, None).text().as_ref(), "");
    assert_eq!(Spec::new(Ids::new("x"), TYPES, Some(9)).text().as_ref(), "");
}
