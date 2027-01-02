//! Whether a view asked for the redraw it needs (GF670). Most tests draw
//! their window by force before they look, so they can't notice a change that
//! nothing on screen would show. [`missed`] compares what the window shows by
//! itself with what a forced draw shows.
//!
//! For a window at rest: a spinner or a caret moves between two draws.

use std::collections::HashMap;

use gpui_kit::VisualTestContext;

/// What a forced draw of `cx`'s window adds (`+`) to or takes (`-`) from what
/// is on screen once everything has settled. Empty: no redraw is missing.
///
/// The window has been drawn by force after this, so it finds a missing
/// redraw once.
pub fn missed(cx: &mut VisualTestContext) -> Vec<String> {
    cx.run_until_parked();
    let shown = cx.update(|window, _| window.painted_scene());
    let drawn = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.painted_scene()
    });
    let mut count: HashMap<&String, isize> = HashMap::new();
    shown.iter().for_each(|p| *count.entry(p).or_default() -= 1);
    drawn.iter().for_each(|p| *count.entry(p).or_default() += 1);
    let mut changed: Vec<String> = count
        .into_iter()
        .filter(|(_, n)| *n != 0)
        .map(|(p, n)| format!("{}{p}", if n > 0 { '+' } else { '-' }))
        .collect();
    changed.sort();
    changed
}

/// No redraw is missing ([`missed`]).
///
/// # Panics
///
/// If a forced draw shows something else.
#[track_caller]
pub fn assert_shown(cx: &mut VisualTestContext, when: &str) {
    let missed = missed(cx);
    assert!(
        missed.is_empty(),
        "{when}: {} things on screen are old until the next draw, such as\n{}",
        missed.len(),
        missed[0]
    );
}
