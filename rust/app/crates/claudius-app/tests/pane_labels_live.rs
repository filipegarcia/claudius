//! The pane-name overlay (U32) over the live chat's right rail, in a
//! headless GPUI window over the engine in this process (a temporary HOME,
//! the fake CLI): the rail (`right-rail`) and its cards are boxed, also in
//! a frame where nothing in the rail changed (the rail is the shell's one
//! cached view; while the overlay is open it's drawn uncached, so its cards
//! still report their bounds), a card is the innermost region under the
//! pointer, and once the overlay closes the rail is cached again. macOS
//! (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::pane::PaneRect;
use claudius_app::data::ShellData;
use claudius_app::pane_labels::{PINNED, box_selector};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, point, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// A frame for the shell alone: it re-renders, every view it doesn't
/// dirty keeps its last frame (no `refresh`).
fn shell_frame(cx: &mut VisualTestContext, shell: &Entity<Shell>) {
    cx.update(|window, cx| {
        shell.update(cx, |_, cx| cx.notify());
        window.draw(cx).clear(cx);
    });
}

fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drawn(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<PaneRect> {
    cx.read(|cx| shell.read(cx).pane_labels_drawn())
}

fn names(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    drawn(shell, cx)
        .iter()
        .map(|r| r.name.to_string())
        .collect()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// The rail's cards a fresh session draws (the others wait for content).
const CARDS: [&str; 5] = ["session-card", "context", "token-meter", "todos", "tools"];

#[test]
fn the_rail_and_its_cards_are_boxed() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending).then_some(())
    });
    wait(cx, &shell, "the rail", |s, cx| {
        s.rail_view()?.read(cx).model().cloned()
    });
    assert!(cx.debug_bounds("right-rail").is_some());

    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    settle(cx);
    let got = names(&shell, cx);
    let rail_at = got
        .iter()
        .position(|n| n == "right-rail")
        .unwrap_or_else(|| panic!("no right-rail in {got:?}"));
    // The rail, then its cards, in paint order.
    let cards: Vec<&str> = got[rail_at + 1..].iter().map(String::as_str).collect();
    assert_eq!(cards, CARDS, "{got:?}");
    let rail = cx.debug_bounds("right-rail").unwrap();
    let rects = drawn(&shell, cx);
    let rail_rect = rects.iter().find(|r| r.name == "right-rail").unwrap();
    assert_eq!(rail_rect.bounds, rail);
    assert_eq!(
        cx.debug_bounds(leak(box_selector("right-rail"))),
        Some(rail)
    );
    for name in CARDS {
        let r = rects.iter().find(|r| r.name == name).unwrap();
        assert!(
            r.bounds.left() >= rail.left() && r.bounds.right() <= rail.right(),
            "{name} in the rail"
        );
        assert!(
            cx.debug_bounds(leak(box_selector(name))).is_some(),
            "{name}"
        );
    }

    // A frame where only the shell re-renders: the rail's cards are still
    // there (drawn uncached while the overlay is open).
    shell_frame(cx, &shell);
    let again = names(&shell, cx);
    assert_eq!(again, got, "the cards in a frame the rail didn't change");

    // The session card is the innermost region under the pointer.
    let card = cx.debug_bounds("session-card").unwrap();
    cx.simulate_mouse_move(card.center(), None, Modifiers::none());
    settle(cx);
    let h = cx
        .read(|cx| shell.read(cx).pane_labels_hover().cloned())
        .expect("a hover");
    assert_eq!(h.name, "session-card");
    assert_eq!(
        cx.debug_bounds(PINNED).unwrap().origin,
        card.origin + point(px(4.), px(4.))
    );

    // Closed: the rail is the cached view again (its last frame reused when
    // only the shell re-renders) and still draws where it did.
    shell.update(cx, |s, cx| s.close_pane_labels(cx));
    settle(cx);
    let renders = cx.read(|cx| shell.read(cx).rail_view().unwrap().read(cx).renders());
    shell_frame(cx, &shell);
    let after = cx.read(|cx| shell.read(cx).rail_view().unwrap().read(cx).renders());
    assert_eq!(renders, after, "the rail's last frame reused once closed");
    assert_eq!(cx.debug_bounds("right-rail"), Some(rail));
}
