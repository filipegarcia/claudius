//! Tab placement (`useTabPlacement.ts`, `SessionTabs.tsx`'s `placement`):
//! the session tabs docked above the chat or as a column on its left or
//! right, in a headless GPUI window over the bundled fixture. The choice
//! lives in the store under `claudius.tabPlacement`, and switches from the
//! strip's right-click menu. In the column every tab is drawn (it scrolls,
//! nothing hides behind the chevron), a drag reorders along y, and one
//! handle on the edge facing the chat resizes the labels.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::{LocalStore, TAB_PLACEMENT_KEY};
use claudius_app::tabs::{TabPlacement, VERTICAL_CHROME_PX};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use gpui::{Entity, TestAppContext, VisualTestContext, point, px, size};

const W1: &str = "wks_3f2a9c81d0e4";
const WIDTH: f32 = 1440.;

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open_with(
    app: &mut TestAppContext,
    store: LocalStore,
) -> (Arc<FixtureShellData>, Entity<Shell>, &mut VisualTestContext) {
    let data = Arc::new(FixtureShellData::builtin());
    let dyn_data: Arc<dyn ShellData> = data.clone();
    let (shell, cx) = claudius_ui_driver::open(app, size(px(WIDTH), px(900.)), |window, cx| {
        Shell::with_store(
            dyn_data,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        )
    });
    (data, shell, cx)
}

fn open(
    app: &mut TestAppContext,
) -> (Arc<FixtureShellData>, Entity<Shell>, &mut VisualTestContext) {
    open_with(app, LocalStore::in_memory())
}

fn placement(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> TabPlacement {
    cx.read(|cx| shell.read(cx).tab_placement())
}

fn stored(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get(TAB_PLACEMENT_KEY)
            .map(str::to_owned)
    })
}

fn set(shell: &Entity<Shell>, cx: &mut VisualTestContext, p: TabPlacement) {
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_tab_placement(p, cx)));
    cx.settle();
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    })
}

#[test]
fn the_tabs_dock_above_left_or_right_of_the_chat_and_the_choice_is_stored() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    // The default: the strip above the chat, nothing stored.
    assert_eq!(placement(&shell, cx), TabPlacement::Top);
    assert_eq!(stored(&shell, cx), None);
    let strip = cx.bounds("session-tabs");
    assert_eq!(strip.size.height, px(36.));
    let n = tabs(&shell, cx).len();
    assert!(n >= 4, "{n}");
    assert_eq!(cx.bounds("tab-0").origin.y, cx.bounds("tab-1").origin.y);

    // Left: a column as wide as the labels plus their chrome, where the
    // strip started; the tabs stack, each 32 px high and as wide as it.
    set(&shell, cx, TabPlacement::Left);
    assert_eq!(stored(&shell, cx).as_deref(), Some("left"));
    assert!(!cx.drawn("session-tabs"));
    let col = cx.bounds("session-tabs-left");
    assert_eq!(col.size.width, px(180. + VERTICAL_CHROME_PX));
    assert_eq!(col.origin.x, strip.origin.x);
    assert_eq!(col.origin.y, strip.origin.y);
    assert!(col.size.height > px(800.), "{col:?}");
    for i in 0..n {
        let t = cx.bounds(&format!("tab-{i}"));
        assert_eq!(t.size.height, px(32.), "tab {i}");
        assert_eq!(t.origin.x, col.origin.x, "tab {i}");
        assert_eq!(t.origin.y, col.origin.y + px(32. * i as f32), "tab {i}");
        // No per-tab resize handle: the column has one.
        assert!(!cx.drawn(&format!("tab-resize-{i}")));
    }
    // Nothing hides behind a chevron, and `+` follows the last tab.
    assert!(cx.read(|cx| shell.read(cx).hidden_tabs().is_empty()));
    assert!(!cx.drawn("tabs-overflow"));
    let plus = cx.bounds("tabs-new");
    assert_eq!(plus.origin.y, col.origin.y + px(32. * n as f32));
    assert_eq!(plus.size.width + px(1.), col.size.width, "less the border");
    // "Close all" sits in the footer, at the column's bottom.
    let close_all = cx.bounds("tabs-close-all");
    assert_eq!(close_all.bottom(), col.bottom());

    // Right: the same column against the window's right edge (no Activity
    // panel here, which would be behind it: `fixture_rail.rs`).
    set(&shell, cx, TabPlacement::Right);
    assert_eq!(stored(&shell, cx).as_deref(), Some("right"));
    assert!(!cx.drawn("session-tabs-left"));
    let col = cx.bounds("session-tabs-right");
    assert_eq!(col.right(), px(WIDTH));
    assert_eq!(col.size.width, px(180. + VERTICAL_CHROME_PX));
    assert!(cx.bounds("tab-0").origin.x > strip.origin.x);

    // Back on top: the key is removed (the default isn't stored).
    set(&shell, cx, TabPlacement::Top);
    assert_eq!(stored(&shell, cx), None);
    assert_eq!(cx.bounds("session-tabs"), strip);
}

#[test]
fn a_stored_placement_is_read_at_launch() {
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set(TAB_PLACEMENT_KEY, "left");
    let (_, shell, cx) = open_with(&mut app, store);
    assert_eq!(placement(&shell, cx), TabPlacement::Left);
    assert!(cx.drawn("session-tabs-left"));
    // An unknown value is the top.
    let mut app = self::app();
    let mut store = LocalStore::in_memory();
    store.set(TAB_PLACEMENT_KEY, "bottom");
    let (_, shell, cx) = open_with(&mut app, store);
    assert_eq!(placement(&shell, cx), TabPlacement::Top);
    assert!(cx.drawn("session-tabs"));
}

#[test]
fn the_strip_s_right_click_menu_switches_the_placement() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    assert!(!cx.drawn("tab-menu"));
    // Over a tab: its actions, then the placement switch.
    cx.right_click("tab-1");
    assert!(cx.drawn("tab-menu"));
    assert!(cx.drawn("tab-menu-pin"));
    assert!(cx.drawn("tab-menu-close"));
    let id = tabs(&shell, cx)[1].clone();
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_menu().and_then(|m| m.tab.clone())),
        Some(id)
    );
    cx.click("tab-menu-placement-left");
    assert!(!cx.drawn("tab-menu"));
    assert_eq!(placement(&shell, cx), TabPlacement::Left);
    assert!(cx.drawn("session-tabs-left"));
    // Over the empty column (below `+`): the switch alone.
    let col = cx.bounds("session-tabs-left");
    cx.right_click(point(col.center().x, col.origin.y + px(500.)));
    assert!(cx.drawn("tab-menu"));
    assert!(!cx.drawn("tab-menu-pin"));
    assert!(!cx.drawn("tab-menu-close"));
    // The current one closes the menu and changes nothing.
    cx.click("tab-menu-placement-left");
    assert!(!cx.drawn("tab-menu"));
    assert_eq!(placement(&shell, cx), TabPlacement::Left);
    // Escape closes it; so does a press outside it.
    cx.right_click("tab-0");
    assert!(cx.drawn("tab-menu"));
    cx.press("escape");
    assert!(!cx.drawn("tab-menu"));
    cx.right_click("tab-0");
    assert!(cx.drawn("tab-menu"));
    cx.pointer_down(point(px(900.), px(600.)));
    cx.pointer_up(point(px(900.), px(600.)));
    assert!(!cx.drawn("tab-menu"));
    // Near the window's corner the menu stays inside it.
    cx.right_click("tab-0");
    cx.click("tab-menu-placement-right");
    let col = cx.bounds("session-tabs-right");
    cx.right_click(point(col.right() - px(3.), px(895.)));
    let menu = cx.bounds("tab-menu");
    assert!(menu.right() <= px(WIDTH), "{menu:?}");
    assert!(menu.bottom() <= px(900.), "{menu:?}");
    // The tab's rows act on the tab the menu opened over.
    cx.press("escape");
    let before = tabs(&shell, cx);
    cx.right_click("tab-2");
    cx.click("tab-menu-close");
    let mut want = before.clone();
    want.remove(2);
    assert_eq!(tabs(&shell, cx), want);
}

#[test]
fn a_tab_dragged_down_the_column_reorders_it() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app);
    set(&shell, cx, TabPlacement::Left);
    let before = tabs(&shell, cx);
    let t2 = cx.bounds("tab-2");
    let t4 = cx.bounds("tab-4");
    cx.pointer_down(t2.center());
    cx.pointer_move(t2.center() + point(px(0.), px(6.)));
    let d = cx.read(|cx| shell.read(cx).tab_drag().cloned()).unwrap();
    assert!(d.vertical);
    assert_eq!((d.from, d.over), (2, 2));
    // Past tab 4's middle: it would land at 4, and tabs 3 and 4 slide up
    // by the dragged tab's height.
    let over = point(t4.center().x, t4.origin.y + t4.size.height * 0.75);
    cx.pointer_move(over);
    let d = cx.read(|cx| shell.read(cx).tab_drag().cloned()).unwrap();
    assert_eq!(d.over, 4);
    assert_eq!(
        (0..6).map(|i| d.shift(i)).collect::<Vec<_>>(),
        [0., 0., 0., -32., -32., 0.]
    );
    // A sideways move along the column changes nothing: y decides.
    cx.pointer_move(over + point(px(400.), px(0.)));
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_drag().map(|d| d.over)),
        Some(4)
    );
    cx.pointer_up(over);
    let mut want = before.clone();
    let moved = want.remove(2);
    want.insert(4, moved);
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(data.snapshot().open_tabs[W1].tabs, want);
}

#[test]
fn the_column_s_handle_resizes_it_from_the_edge_facing_the_chat() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app);
    let width = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).label_width());
    // Docked left the handle is on the right edge: a drag right widens.
    set(&shell, cx, TabPlacement::Left);
    let col = cx.bounds("session-tabs-left");
    let h = cx.bounds("tabs-column-resize");
    // (`-right-0.5`, 4 px wide: centered on the border's inner edge.)
    assert_eq!(h.center().x, col.right() - px(1.));
    cx.pointer_down(h.center());
    cx.pointer_move(h.center() + point(px(60.), px(0.)));
    assert_eq!(width(cx), 240.);
    assert_eq!(
        cx.bounds("session-tabs-left").size.width,
        px(240. + VERTICAL_CHROME_PX)
    );
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 180.);
    cx.pointer_up(h.center() + point(px(60.), px(0.)));
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 240.);
    // Docked right it is on the left edge: a drag left widens.
    set(&shell, cx, TabPlacement::Right);
    let col = cx.bounds("session-tabs-right");
    let h = cx.bounds("tabs-column-resize");
    assert_eq!(h.center().x, col.origin.x + px(1.));
    cx.pointer_down(h.center());
    cx.pointer_move(h.center() - point(px(40.), px(0.)));
    assert_eq!(width(cx), 280.);
    cx.pointer_move(h.center() + point(px(200.), px(0.)));
    assert_eq!(width(cx), 60., "clamped");
    cx.pointer_up(h.center() + point(px(200.), px(0.)));
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 60.);
    // The top strip's labels follow the same width.
    set(&shell, cx, TabPlacement::Top);
    assert_eq!(width(cx), 60.);
}

/// `session-tabs-placement.spec.ts` step 4 + `activity-panel-collapse.spec.ts`
/// step 4: Settings → Layout switches Tab placement to Right (docked on the
/// right of the chat, then back to Top via the empty strip's context menu) and
/// toggles "Show the Activity panel" (`claudius.activityPanel.collapsed`),
/// persisting across reload.
#[test]
fn settings_layout_switches_placement_to_right_and_toggles_activity_panel() {
    use claudius_app::route::Route;
    use claudius_app::store::ACTIVITY_PANEL_COLLAPSED_KEY;
    use claudius_settings::fixture::FixtureSettingsData;

    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(
                Arc::new(FixtureSettingsData::demo()),
                "/Users/demo/src/claudius".into(),
                cx,
            );
            s.navigate(Route::Settings, cx);
        });
    });
    cx.settle();
    // Scroll the Settings page to bring the Layout section into view.
    let target_y = cx.bounds("tab-placement-right").origin.y;
    if target_y > px(700.) {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(700.), px(450.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), -(target_y - px(200.)))),
            ..Default::default()
        });
        cx.settle();
    }

    // Settings → Layout → Tab placement → Right.
    cx.click("tab-placement-right");
    assert_eq!(placement(&shell, cx), TabPlacement::Right);
    assert_eq!(stored(&shell, cx).as_deref(), Some("right"));

    // Settings → Layout → "Show the Activity panel" → off (collapsed).
    assert!(!cx.read(|cx| shell.read(cx).activity_panel_collapsed()));
    cx.click("activity-panel-show-toggle");
    assert!(cx.read(|cx| shell.read(cx).activity_panel_collapsed()));
    assert_eq!(
        cx.read(|cx| {
            shell
                .read(cx)
                .store()
                .get(ACTIVITY_PANEL_COLLAPSED_KEY)
                .map(str::to_owned)
        })
        .as_deref(),
        Some("1")
    );

    // Back to chat: tabs docked on the right, then back to top via empty strip.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url("/", cx)));
    cx.settle();
    assert!(cx.drawn("session-tabs-right"));
    let col = cx.bounds("session-tabs-right");
    cx.right_click(point(col.center().x, col.origin.y + px(500.)));
    cx.click("tab-menu-placement-top");
    assert_eq!(placement(&shell, cx), TabPlacement::Top);
    assert!(cx.drawn("session-tabs"));

    // Activity panel collapsed state survives a reload (new Shell with same store).
    let saved_store = cx.read(|cx| shell.read(cx).store().clone());
    let mut app2 = self::app();
    let (_, shell2, cx2) = open_with(&mut app2, saved_store);
    assert!(cx2.read(|cx| shell2.read(cx).activity_panel_collapsed()));
}

/// Scrollable horizontal tab strip (IntelliJ "scroll tabs" mode):
///   - In a narrow window, all tabs remain laid out, right edge fade shows,
///     and the chevron lists only out-of-view tabs.
///   - Vertical wheel over the strip scrolls sideways, marks manual scroll,
///     reveals the left edge fade, and updates the out-of-view list.
///   - Selecting an off-screen tab via the chevron resumes auto-scroll and
///     reveals it.
///   - Dragging a tab into the edge zone auto-scrolls the strip.
#[test]
fn scrollable_horizontal_strip_wheel_fades_chevron_and_auto_scroll() {
    let mut app = app();
    let data = Arc::new(FixtureShellData::builtin());
    let dyn_data: Arc<dyn ShellData> = data.clone();
    // Narrow enough that the fixture's 6 tabs overflow horizontally.
    let (shell, cx) = claudius_ui_driver::open(&mut app, size(px(620.), px(900.)), |window, cx| {
        Shell::with_store(
            dyn_data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    let all_tabs = tabs(&shell, cx);
    assert!(all_tabs.len() >= 5, "{all_tabs:?}");

    // Every tab stays laid out, even those scrolled past the right edge.
    for i in 0..all_tabs.len() {
        assert!(
            cx.drawn(&format!("tab-{i}")),
            "tab-{i} must remain laid out"
        );
    }
    // Right edge fade shows; left edge fade does not; chevron lists off-screen tabs.
    assert_eq!(cx.read(|cx| shell.read(cx).tab_strip_scroll_x()), 0.);
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_strip_fades()),
        (false, true)
    );
    assert!(!cx.drawn("tab-strip-fade-left"));
    assert!(cx.drawn("tab-strip-fade-right"));
    assert!(cx.drawn("tabs-overflow"));
    let initial_hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!initial_hidden.is_empty());

    // Vertical wheel over the strip scrolls sideways and pauses auto-scroll.
    let strip = cx.bounds("session-tabs");
    cx.simulate_event(gpui::ScrollEvent {
        position: point(strip.origin.x + px(40.), strip.center().y),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-160.))),
        ..Default::default()
    });
    cx.settle();
    let after_wheel = cx.read(|cx| shell.read(cx).tab_strip_scroll_x());
    assert!(
        after_wheel > 0.,
        "wheel must scroll sideways: {after_wheel}"
    );
    assert!(cx.read(|cx| shell.read(cx).tab_strip_manual_scroll()));
    assert!(cx.read(|cx| shell.read(cx).tab_strip_fades()).0);
    assert!(cx.drawn("tab-strip-fade-left"));

    // Selecting an off-screen tab (tab-0, now scrolled off the left edge) via
    // the overflow chevron resumes auto-scroll and brings it back into view.
    let first_id = all_tabs[0].clone();
    assert!(
        cx.read(|cx| shell.read(cx).hidden_tabs().contains(&first_id)),
        "tab-0 must be out of view after scrolling right"
    );
    cx.click("tabs-overflow");
    cx.click("overflow-0");
    assert!(!cx.read(|cx| shell.read(cx).tab_strip_manual_scroll()));
    assert!(
        !cx.read(|cx| shell.read(cx).hidden_tabs().contains(&first_id)),
        "selected tab must be scrolled back into view"
    );
    assert_eq!(cx.read(|cx| shell.read(cx).tab_strip_scroll_x()), 0.);

    // Dragging a visible tab into the right edge zone auto-scrolls forwards.
    let t = cx.bounds("tab-1");
    cx.pointer_down(t.center());
    cx.pointer_move(t.center() + point(px(10.), px(0.)));
    let right_edge = strip.origin.x + strip.size.width - px(80.);
    cx.pointer_move(point(right_edge, strip.center().y));
    let after_edge = cx.read(|cx| shell.read(cx).tab_strip_scroll_x());
    assert!(
        after_edge > 0.,
        "dragging near right edge must auto-scroll right: {after_edge}"
    );
    // Held there, it goes on without the pointer moving (GF104), up to the
    // strip's end, and the tab let go stops it.
    let scrolled = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).tab_strip_scroll_x());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(64));
    cx.settle();
    let held = scrolled(cx);
    assert!(held > after_edge, "{held} after {after_edge}");
    cx.pointer_up(point(right_edge, strip.center().y));
    let let_go = scrolled(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(64));
    cx.settle();
    assert_eq!(scrolled(cx), let_go);
}

/// GF99, GF585: the column with more tabs than fit.
#[test]
fn a_column_of_40_tabs_follows_lists_and_scrolls() {
    let mut app = app();
    let (_data, shell, cx) = open(&mut app);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            for i in 0..34 {
                let id = format!("extra-{i}");
                s.update_state(cx, |st| st.add_split_tab(W1, &id));
            }
        })
    });
    set(&shell, cx, TabPlacement::Left);
    let all = tabs(&shell, cx);
    assert!(all.len() >= 40);
    let hidden = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    let end = all.len() - 1;
    assert!(hidden(cx).contains(&all[end]));
    assert!(cx.drawn("tabs-overflow") && cx.drawn("tab-strip-fade-bottom"));

    // Its menu opens upward, and its last row is reached.
    cx.click("tabs-overflow");
    let menu = cx.bounds("tabs-overflow-menu");
    assert!(menu.top() >= px(0.) && menu.bottom() <= cx.bounds("tabs-overflow").top());
    let wheel = |cx: &mut VisualTestContext, at, y: f32| {
        cx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        });
        cx.settle();
    };
    wheel(cx, menu.center(), -5000.);
    let last = cx.bounds(&format!("overflow-{end}"));
    assert!(last.bottom() <= menu.bottom(), "{last:?} in {menu:?}");
    cx.click(&format!("overflow-{end}"));

    // The tab picked there is scrolled to, and the first ones are listed.
    assert!(!hidden(cx).contains(&all[end]));
    assert!(hidden(cx).contains(&all[0]));
    let column = cx.bounds("session-tabs-left");
    let tab = cx.bounds(&format!("tab-{end}"));
    assert!(column.top() <= tab.top() && tab.bottom() <= cx.bounds("tabs-new").top());

    // The wheel: once per turn, and back to the start.
    let at = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).tab_strip_scroll_x());
    let from = at(cx);
    wheel(cx, tab.center(), 64.);
    assert_eq!(at(cx), from - 64.);
    let moved = cx.bounds(&format!("tab-{end}")).top() - tab.top();
    assert_eq!(moved, px(64.));
    wheel(cx, tab.center(), 5000.);
    assert!(!hidden(cx).contains(&all[0]));
    assert!(hidden(cx).contains(&all[end]));

    // A tab held at the column's end.
    let first = cx.bounds("tab-1").center();
    cx.pointer_down(first);
    cx.pointer_move(first + point(px(0.), px(10.)));
    let end_zone = cx.bounds("tabs-new").top() - px(4.);
    cx.pointer_move(point(first.x, end_zone));
    assert!(cx.read(|cx| shell.read(cx).tab_strip_scroll_x()) > 0.);
    cx.pointer_up(first);

    // Above the chat again, the strip has its own position.
    set(&shell, cx, TabPlacement::Top);
    assert!(!hidden(cx).contains(&all[end]));
}

/// GF585: the top strip's menu of 30 and more.
#[test]
fn the_hidden_tabs_menu_scrolls() {
    let mut app = app();
    let (_data, shell, cx) = open(&mut app);
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            for i in 0..34 {
                let id = format!("extra-{i}");
                s.update_state(cx, |st| st.add_split_tab(W1, &id));
            }
        })
    });
    cx.simulate_resize(size(px(1100.), px(395.)));
    cx.settle();
    cx.click("tabs-overflow");
    let menu = cx.bounds("tabs-overflow-menu");
    assert!(menu.bottom() <= px(395.), "{menu:?}");
    cx.simulate_event(gpui::ScrollEvent {
        position: menu.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        ..Default::default()
    });
    cx.settle();
    let end = tabs(&shell, cx).len() - 1;
    let last = cx.bounds(&format!("overflow-{end}"));
    assert!(last.bottom() <= menu.bottom(), "{last:?} in {menu:?}");
}

/// GF584: both rails reach their last tile in a short window.
#[test]
fn the_rails_scroll_in_a_short_window() {
    let mut app = app();
    let (_data, _shell, cx) = open(&mut app);
    for (rail, last, w) in [
        ("nav-rail", "nav-nav.workspace", 800.),
        ("workspace-rail", "claudius-version", 1100.),
    ] {
        cx.simulate_resize(size(px(w), px(395.)));
        cx.settle();
        let at = cx.bounds(rail);
        cx.simulate_event(gpui::ScrollEvent {
            position: at.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            ..Default::default()
        });
        cx.settle();
        let tile = cx.bounds(last);
        assert!(tile.bottom() <= at.bottom(), "{last}: {tile:?} in {at:?}");
    }
}

/// The strip's state, scrolled `by` px with the wheel over its first tab.
fn wheel_over_strip(cx: &mut VisualTestContext, by: f32) {
    let strip = cx.bounds("session-tabs");
    cx.simulate_event(gpui::ScrollEvent {
        position: point(strip.origin.x + px(40.), strip.center().y),
        delta: gpui::ScrollDelta::Pixels(point(px(-by), px(0.))),
        ..Default::default()
    });
    cx.settle();
}

/// GF197: the strip's menu goes with the page, and when the window loses the
/// focus or changes size.
#[test]
fn the_tab_menu_closes_with_the_page_a_blur_and_a_resize() {
    use claudius_app::route::{Route, WorkspacePage};

    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    cx.update(|window, _| window.activate_window());
    cx.settle();
    let menu = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).tab_menu().is_some());
    cx.right_click("tab-1");
    assert!(menu(cx));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(Route::page(W1, WorkspacePage::Memory), cx)
        })
    });
    cx.settle();
    cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::chat(W1), cx)));
    cx.settle();
    assert!(!menu(cx), "after another page");

    cx.right_click("tab-1");
    assert!(menu(cx));
    cx.simulate_resize(size(px(1200.), px(900.)));
    cx.settle();
    assert!(!menu(cx), "after a resize");

    cx.right_click("tab-1");
    assert!(menu(cx));
    cx.deactivate_window();
    cx.settle();
    assert!(!menu(cx), "after a blur");
}

/// GF417: the workspace menu closes as the window goes to another workspace,
/// and says "Active" of the one that is.
#[test]
fn the_workspace_menu_closes_on_a_switch() {
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_workspaces_ui::fixture::FixtureWorkspacesData;

    const W2: &str = "wks_7b41e05c92aa";
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let menu = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).workspace_menu());
    let go = |cx: &mut VisualTestContext, to: Route| {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(to, cx)));
        cx.settle();
    };
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx);
            s.open_workspace_menu(W1, (28., 60.), cx);
        })
    });
    cx.settle();
    // A page of the same workspace keeps it, as the rail stays mounted.
    go(cx, Route::page(W1, WorkspacePage::Memory));
    let open = menu(cx).expect("the menu");
    assert!(cx.read(|cx| open.read(cx).model().is_active));
    go(cx, Route::chat(W2));
    assert!(menu(cx).is_none());
}

/// GF478, GF100: what turns "follow the active tab" off and on again.
#[test]
fn the_strip_follows_its_active_tab() {
    use claudius_app::route::{Route, WorkspacePage};

    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let manual =
        |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).tab_strip_manual_scroll());
    // Every tab fits: a swipe changes nothing.
    assert!(cx.read(|cx| shell.read(cx).hidden_tabs().is_empty()));
    wheel_over_strip(cx, 40.);
    assert!(!manual(cx));

    // The active tab is scrolled out of view.
    cx.simulate_resize(size(px(620.), px(900.)));
    cx.settle();
    let first = tabs(&shell, cx)[0].clone();
    let select = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.select_tab_routed(&first, cx)));
        cx.settle();
    };
    let hidden =
        |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).hidden_tabs().contains(&first));
    select(cx);
    assert!(!hidden(cx));
    wheel_over_strip(cx, 2000.);
    assert!(manual(cx) && hidden(cx));
    // Picked in the list, where it is the active one already.
    cx.click("tabs-overflow");
    cx.click("overflow-0");
    assert!(!hidden(cx), "picked in the list");

    // Away from the chat and back.
    wheel_over_strip(cx, 2000.);
    assert!(hidden(cx));
    for to in [Route::page(W1, WorkspacePage::Memory), Route::chat(W1)] {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(to, cx)));
        cx.settle();
    }
    assert!(!hidden(cx), "back on the chat");
}
