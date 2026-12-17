//! The shell's chrome polish (U04c) in a headless GPUI window over the
//! bundled fixture: a tab dragged to another slot (the slide, the clone,
//! the reorder saved as `PUT {tabs}`), the labels' resize handle (clamped,
//! saved as `PUT {labelMaxWidth}`), the pulsing dots and the nav glyph
//! while the chat works, and the workspaces drawer below `lg`.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::{ActiveSessionState, LiveStatus, ShellChange, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::motion::C_INDEX;
use claudius_app::nav::FocusLevel;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::NotificationsData;
use claudius_notifications::fixture::{FixtureNotificationsData, row};
use claudius_ui_driver::Drive as _;
use gpui::{Bounds, Entity, Pixels, Point, TestAppContext, VisualTestContext, point, px, size};

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const PINNED: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const UNTITLED: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open(
    app: &mut TestAppContext,
    width: f32,
) -> (Arc<FixtureShellData>, Entity<Shell>, &mut VisualTestContext) {
    let data = Arc::new(FixtureShellData::builtin());
    let dyn_data: Arc<dyn ShellData> = data.clone();
    let (shell, cx) = claudius_ui_driver::open(app, size(px(width), px(900.)), |window, cx| {
        Shell::new(dyn_data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    (data, shell, cx)
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    })
}

fn active_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace()?.id.clone();
        s.strip(&ws)?.active().map(str::to_owned)
    })
}

fn saved_tabs(data: &FixtureShellData) -> Vec<String> {
    data.snapshot().open_tabs[W1].tabs.clone()
}

/// The right half of a tab: past its middle.
fn right_half(b: Bounds<Pixels>) -> Point<Pixels> {
    point(b.origin.x + b.size.width * 0.75, b.center().y)
}

#[test]
fn a_dragged_tab_moves_to_its_drop_slot_and_the_order_is_saved() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app, 1440.);
    let before = tabs(&shell, cx);
    assert_eq!(before[0], PINNED);
    assert_eq!(before[1], RUNNING);
    let t2 = cx.bounds("tab-2");
    let t4 = cx.bounds("tab-4");
    // A press, then 3 px: still a click, nothing drags.
    let start = t2.center();
    cx.pointer_down(start);
    cx.pointer_move(start + point(px(3.), px(0.)));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    assert!(!cx.drawn("tab-drag-clone"));
    // Past 4 px: the drag, over its own slot.
    cx.pointer_move(start + point(px(6.), px(0.)));
    let d = cx.read(|cx| shell.read(cx).tab_drag().cloned()).unwrap();
    assert_eq!((d.id.as_str(), d.from, d.over), (NEEDS, 2, 2));
    assert_eq!(d.width, f32::from(t2.size.width));
    // Over tab 4's right half: it would land at 4. The clone follows the
    // pointer; tabs 3 and 4 slide left by the dragged width; the dragged
    // tab keeps its slot (drawn invisible).
    let over = right_half(t4);
    cx.pointer_move(over);
    let d = cx.read(|cx| shell.read(cx).tab_drag().cloned()).unwrap();
    assert_eq!(d.over, 4);
    let w = d.width;
    assert_eq!(
        (0..6).map(|i| d.shift(i)).collect::<Vec<_>>(),
        [0., 0., 0., -w, -w, 0.]
    );
    let clone = cx.bounds("tab-drag-clone");
    // At the pointer less the press's offset (snapped to device pixels).
    let (x, y) = d.clone_origin();
    assert!(
        (f32::from(clone.origin.x) - x).abs() <= 0.5,
        "{clone:?} {x}"
    );
    assert!(
        (f32::from(clone.origin.y) - y).abs() <= 0.5,
        "{clone:?} {y}"
    );
    assert_eq!(clone.size.width, t2.size.width);
    assert_eq!(cx.bounds("tab-2").origin.x, t2.origin.x, "its slot stays");
    // The slide eases in (a spring on the test clock): tab 3 ends a
    // dragged width to the left, where tab 2 was.
    let t3 = cx.bounds("tab-3");
    cx.advance(Duration::from_millis(400));
    let slid = cx.bounds("tab-3").origin.x;
    assert!(
        (f32::from(slid) - (f32::from(t3.origin.x) - w)).abs() <= 0.5,
        "{slid:?} {t3:?} {w}"
    );
    // Nothing moved in the strip until the release.
    assert_eq!(tabs(&shell, cx), before);
    assert_eq!(saved_tabs(&data), before);
    // The release reorders and saves; its click doesn't select the tab.
    cx.pointer_up(over);
    let mut want = before.clone();
    let moved = want.remove(2);
    want.insert(4, moved);
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(saved_tabs(&data), want);
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    assert!(!cx.drawn("tab-drag-clone"));
    // A plain click selects again.
    cx.click("tab-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(UNTITLED));
}

#[test]
fn a_drag_stays_in_its_group_and_a_release_anywhere_ends_it() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app, 1440.);
    let before = tabs(&shell, cx);
    // An unpinned tab dropped over the pinned one lands first in its own
    // group (`clampReorderTarget`).
    let t3 = cx.bounds("tab-3");
    let t0 = cx.bounds("tab-0");
    cx.pointer_down(t3.center());
    cx.pointer_move(t3.center() - point(px(10.), px(0.)));
    let left = point(t0.origin.x + px(1.), t0.center().y);
    cx.pointer_move(left);
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_drag().map(|d| d.over)),
        Some(0)
    );
    // Released off the strip, below it: still a drop (the React strip
    // listens on the window).
    let below = point(left.x, px(600.));
    cx.pointer_move(below);
    cx.pointer_up(below);
    let mut want = before.clone();
    let moved = want.remove(3);
    want.insert(1, moved);
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(saved_tabs(&data), want);
    assert_eq!(want[0], PINNED, "the pin stays first");
    // A press and release with no move is a click: it selects.
    let t3 = cx.bounds("tab-3");
    cx.pointer_down(t3.center());
    cx.pointer_up(t3.center());
    assert_eq!(active_tab(&shell, cx), Some(want[3].clone()));
    // A press on the close button never drags its tab.
    let close = cx.bounds("tab-close-3");
    cx.pointer_down(close.center());
    cx.pointer_move(close.center() + point(px(80.), px(0.)));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    cx.pointer_up(close.center() + point(px(80.), px(0.)));
    assert_eq!(tabs(&shell, cx), want);
    // Nor on the pin button.
    let pin = cx.bounds("tab-pin-3");
    cx.pointer_down(pin.center());
    cx.pointer_move(pin.center() + point(px(80.), px(0.)));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    cx.pointer_up(pin.center() + point(px(80.), px(0.)));
    assert_eq!(tabs(&shell, cx), want);
    // Released outside the window: a drop too, where it last was.
    let t4 = cx.bounds("tab-4");
    let t5 = cx.bounds("tab-5");
    cx.pointer_down(t4.center());
    cx.pointer_move(right_half(t5));
    cx.pointer_up(point(right_half(t5).x, px(-5.)));
    let moved = want.remove(4);
    want.insert(5, moved);
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(saved_tabs(&data), want);
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    // Dragged away and back home: no reorder, and the release's click on
    // the tab doesn't select it either.
    let active = active_tab(&shell, cx);
    let t2 = cx.bounds("tab-2");
    assert_ne!(active.as_deref(), Some(want[2].as_str()));
    cx.pointer_down(t2.center());
    let t4 = right_half(cx.bounds("tab-4"));
    cx.pointer_move(t4);
    cx.pointer_move(t2.center());
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_drag().map(|d| d.over)),
        Some(2)
    );
    cx.pointer_up(t2.center());
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(active_tab(&shell, cx), active);
    // The next press clears that: a click selects again.
    cx.click("tab-2");
    assert_eq!(active_tab(&shell, cx), Some(want[2].clone()));
    // A move with the button up (its release unseen) ends the drag there,
    // as a `pointercancel` does.
    let t1 = cx.bounds("tab-1");
    let t2 = cx.bounds("tab-2");
    cx.pointer_down(t1.center());
    cx.pointer_move(right_half(t2));
    cx.hover(right_half(t2));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    want.swap(1, 2);
    assert_eq!(tabs(&shell, cx), want);
    assert_eq!(saved_tabs(&data), want);
}

#[test]
fn the_label_handle_resizes_every_label_clamped_and_saves_on_release() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app, 1440.);
    let width = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).label_width());
    assert_eq!(width(cx), 180.);
    let active = active_tab(&shell, cx);
    let order = tabs(&shell, cx);
    let h = cx.bounds("tab-resize-1");
    let x0 = h.center().x;
    let at = |dx: f32| point(x0 + px(dx), h.center().y);
    cx.pointer_down(at(0.));
    cx.pointer_move(at(60.));
    assert_eq!(width(cx), 240.);
    // Live: nothing saved yet, and no tab drag.
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 180.);
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
    // Clamped to 60–600.
    cx.pointer_move(at(900.));
    assert_eq!(width(cx), 600.);
    cx.pointer_move(at(-400.));
    assert_eq!(width(cx), 60.);
    cx.pointer_move(at(-30.5));
    assert_eq!(width(cx), 149.5);
    // The labels draw at it.
    let label = cx.bounds("tab-label-3");
    assert!(label.size.width <= px(149.5), "{label:?}");
    cx.pointer_up(at(-30.5));
    assert_eq!(width(cx), 149.5);
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 149.5);
    // The handle's press neither selected nor moved its tab.
    assert_eq!(active_tab(&shell, cx), active);
    assert_eq!(tabs(&shell, cx), order);
    // A press and release with no move saves nothing.
    let h = cx.bounds("tab-resize-1");
    cx.pointer_down(h.center());
    cx.pointer_up(h.center());
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 149.5);
    // The next drag starts from the width it left.
    cx.pointer_down(h.center());
    cx.pointer_move(h.center() + point(px(10.), px(0.)));
    assert_eq!(width(cx), 159.5);
    cx.pointer_up(h.center() + point(px(10.), px(0.)));
    assert_eq!(data.snapshot().open_tabs[W1].label_max_width, 159.5);
    // Another workspace keeps its own width (160 in the fixture).
    cx.click("ws-1");
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()),
        W2
    );
    assert_eq!(width(cx), 160.);
    assert_eq!(data.snapshot().open_tabs[W2].label_max_width, 160.);
}

#[test]
fn pulsing_dots_follow_the_status() {
    let mut app = app();
    let (data, _shell, cx) = open(&mut app, 1440.);
    // Running (1) and needs-input (2) pulse; the others are still.
    assert!(cx.drawn("tab-dot-1-pulse"));
    assert!(cx.drawn("tab-dot-2-pulse"));
    assert!(!cx.drawn("tab-dot-1"));
    assert!(cx.drawn("tab-dot-3"));
    assert!(!cx.drawn("tab-dot-3-pulse"));
    // The turn ends and the prompt is answered: both stop.
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| {
            for s in &mut f.sessions {
                if s.id == RUNNING || s.id == NEEDS {
                    s.status = Some(LiveStatus::Idle);
                }
            }
        },
    );
    cx.settle();
    assert!(!cx.drawn("tab-dot-1-pulse"));
    assert!(!cx.drawn("tab-dot-2-pulse"));
    assert!(cx.drawn("tab-dot-1") && cx.drawn("tab-dot-2"));
    // A tab starting a turn pulses again.
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| {
            let s = f.sessions.iter_mut().find(|s| s.id == UNTITLED).unwrap();
            s.status = Some(LiveStatus::Running);
        },
    );
    cx.settle();
    assert!(cx.drawn("tab-dot-3-pulse"));
}

#[test]
fn the_glyph_steps_while_the_chat_works_and_rests_after() {
    let mut app = app();
    let (data, shell, cx) = open(&mut app, 1440.);
    let glyph = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).glyph());
    // At rest: 𐌂, still, and no step comes.
    assert_eq!(glyph(cx), (C_INDEX, false));
    assert!(cx.drawn("nav-glyph"));
    cx.advance(Duration::from_millis(1000));
    assert_eq!(glyph(cx), (C_INDEX, false));
    // The bound session works: a step every 350 ms, each fading in.
    let working = |pending| {
        move |f: &mut claudius_app::fixture::Fixture| {
            f.active_session.insert(
                W1.into(),
                ActiveSessionState {
                    ready: true,
                    pending,
                    has_error: false,
                    needs_input: false,
                },
            );
        }
    };
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        working(true),
    );
    cx.settle();
    assert_eq!(glyph(cx), (C_INDEX, true));
    assert!(cx.drawn("nav-glyph-running-2"));
    assert!(!cx.drawn("nav-glyph"));
    cx.advance(Duration::from_millis(349));
    assert_eq!(glyph(cx).0, C_INDEX);
    cx.advance(Duration::from_millis(1));
    assert_eq!(glyph(cx), (3, true));
    assert!(cx.drawn("nav-glyph-running-3"));
    for _ in 0..25 {
        cx.advance(Duration::from_millis(350));
    }
    // 2 + 26 steps wraps through 𐌚 to 𐌀.
    assert_eq!(glyph(cx), (1, true));
    // Another page isn't the chat: `running={false}`.
    cx.click("nav-nav.git");
    assert_eq!(glyph(cx), (C_INDEX, false));
    cx.click("nav-nav.chat");
    assert!(glyph(cx).1);
    // The turn ends: back to 𐌂, and the ticker stops.
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        working(false),
    );
    cx.settle();
    assert_eq!(glyph(cx), (C_INDEX, false));
    assert!(cx.drawn("nav-glyph"));
    cx.advance(Duration::from_millis(2000));
    assert_eq!(glyph(cx), (C_INDEX, false));
}

#[test]
fn reduced_motion_keeps_the_glyph_stepping() {
    // `globals.css` stills the CSS motion only; the step is JS.
    let mut app = app();
    app.update(|cx| cx.set_reduce_motion(true));
    let (data, shell, cx) = open(&mut app, 1440.);
    assert!(cx.drawn("tab-dot-1-pulse"));
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| {
            f.active_session.insert(
                W1.into(),
                ActiveSessionState {
                    ready: true,
                    pending: true,
                    has_error: false,
                    needs_input: false,
                },
            );
        },
    );
    cx.settle();
    cx.advance(Duration::from_millis(350));
    assert_eq!(cx.read(|cx| shell.read(cx).glyph()), (3, true));
}

#[test]
fn below_lg_the_workspaces_are_a_drawer() {
    let mut app = app();
    let (_data, shell, cx) = open(&mut app, 1440.);
    let open_now = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).drawer_open());
    // Wide: the rail, no hamburger.
    assert!(cx.drawn("workspace-rail"));
    assert!(!cx.drawn("sidenav-workspaces-toggle"));
    // 1023 px: the rail hides behind the hamburger.
    cx.simulate_resize(size(px(1023.), px(800.)));
    cx.settle();
    assert!(!cx.drawn("workspace-rail"));
    assert!(cx.drawn("sidenav-workspaces-toggle"));
    assert!(!cx.drawn("workspace-drawer"));
    // 1024 px is `lg` already.
    cx.simulate_resize(size(px(1024.), px(800.)));
    cx.settle();
    assert!(cx.drawn("workspace-rail"));
    assert!(!cx.drawn("sidenav-workspaces-toggle"));
    cx.simulate_resize(size(px(800.), px(800.)));
    cx.settle();
    // The hamburger opens it over the left edge, under the title bar.
    cx.click("sidenav-workspaces-toggle");
    assert!(open_now(cx));
    let drawer = cx.bounds("workspace-drawer");
    assert_eq!(drawer.origin, point(px(0.), px(32.)));
    assert_eq!(drawer.size.width, px(56.));
    assert!(cx.drawn("workspace-drawer-backdrop"));
    assert!(cx.drawn("ws-0") && cx.drawn("ws-2"));
    // The drawer covers the hamburger (both at the left edge), so its
    // first tile is what a click there hits.
    assert!(
        cx.bounds("workspace-drawer")
            .contains(&cx.bounds("sidenav-workspaces-toggle").center())
    );
    // Still, the hamburger is a toggle (the TS button takes Enter while
    // focused): again closes it, and once more opens it.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.toggle_drawer(cx)));
    cx.settle();
    assert!(!open_now(cx));
    assert!(!cx.drawn("workspace-drawer"));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.toggle_drawer(cx)));
    cx.settle();
    assert!(open_now(cx));
    // Escape closes it.
    cx.press("escape");
    assert!(!open_now(cx));
    // A click on the backdrop (outside the rail) closes it.
    cx.click("sidenav-workspaces-toggle");
    let backdrop = cx.bounds("workspace-drawer-backdrop");
    cx.click(point(px(600.), backdrop.center().y));
    assert!(!open_now(cx));
    // The active workspace's tile closes it and stays on the page.
    cx.click("sidenav-workspaces-toggle");
    let here = cx.read(|cx| shell.read(cx).state().route().clone());
    cx.click("ws-0");
    assert!(!open_now(cx));
    assert_eq!(cx.read(|cx| shell.read(cx).state().route().clone()), here);
    // Picking another workspace closes it and switches.
    cx.click("sidenav-workspaces-toggle");
    cx.click("ws-1");
    assert!(!open_now(cx));
    assert!(!cx.drawn("workspace-drawer"));
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()),
        W2
    );
    // A page change (the nav rail's Git) closes it; a `?session=`-style
    // replace on the same page doesn't.
    cx.click("sidenav-workspaces-toggle");
    assert!(open_now(cx));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.open_url(
                &format!("/{W2}?session=c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f"),
                cx,
            )
        })
    });
    cx.settle();
    assert!(open_now(cx), "same pathname");
    // (The drawer covers the nav rail: this is its shortcut.)
    cx.update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, |st| st.nav("nav.git"))));
    cx.settle();
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::page(W2, WorkspacePage::Git)
    );
    assert!(!open_now(cx));
    // Coming back to the page doesn't reopen it.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, |st| st.back())));
    cx.settle();
    assert!(!open_now(cx));
    // Focus mode hides the nav rail and its hamburger; the drawer opened
    // before still shows (the switcher stays mounted), zen hides both.
    cx.click("sidenav-workspaces-toggle");
    cx.press("cmd-.");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().effective_focus()),
        FocusLevel::Focus
    );
    assert!(!cx.drawn("sidenav-workspaces-toggle"));
    assert!(cx.drawn("workspace-drawer"));
    cx.press("cmd-.");
    assert!(!cx.drawn("workspace-drawer"));
    cx.press("cmd-.");
    assert!(cx.drawn("workspace-drawer"));
    // On Settings, its own (active) system tile closes it too.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    cx.settle();
    cx.click("sidenav-workspaces-toggle");
    assert!(open_now(cx));
    cx.click("sys-Settings");
    assert!(!open_now(cx));
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Settings
    );
    cx.click("sidenav-workspaces-toggle");
    // Wide again: the inline rail, whatever the flag.
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.settle();
    assert!(cx.drawn("workspace-rail"));
    assert!(!cx.drawn("workspace-drawer"));
    assert!(!cx.drawn("workspace-drawer-backdrop"));
}

/// U15a3b: the drag clone of a tab carries its unread badge when unread > 0
/// (both normal and compact pinned tabs, SessionTabs.tsx:1085-1094) and
/// omits it when unread == 0.
#[test]
fn a_drag_clone_carries_the_tabs_unread_badge() {
    let mut app = app();
    let (_data, shell, cx) = open(&mut app, 1440.);
    let rows = vec![
        row(
            "n1",
            W1,
            Some(NEEDS),
            "session_idle",
            "Claude finished a turn",
            None,
            1.,
        ),
        row(
            "n2",
            W1,
            Some(NEEDS),
            "session_idle",
            "Claude finished a turn",
            None,
            2.,
        ),
        row(
            "n3",
            W1,
            Some(PINNED),
            "session_idle",
            "Claude finished a turn",
            None,
            3.,
        ),
    ];
    let notif: Arc<dyn NotificationsData> = Arc::new(FixtureNotificationsData::new(rows));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(notif, cx)));
    cx.settle();

    // Unpinned tab with 2 unread notifications: clone draws the unread badge
    // inside its bounds.
    let t2 = cx.bounds("tab-2");
    let start = t2.center();
    cx.pointer_down(start);
    cx.pointer_move(start + point(px(10.), px(0.)));
    assert!(cx.drawn("tab-drag-clone"));
    assert!(
        cx.drawn("tab-drag-clone-unread"),
        "drag clone of a tab with unread > 0 draws its unread badge"
    );
    let clone = cx.bounds("tab-drag-clone");
    let badge = cx.bounds("tab-drag-clone-unread");
    assert!(
        badge.origin.x >= clone.origin.x
            && badge.origin.x + badge.size.width <= clone.origin.x + clone.size.width + px(1.),
        "badge {badge:?} lies horizontally inside clone {clone:?}"
    );
    cx.pointer_up(start + point(px(10.), px(0.)));
    assert!(!cx.drawn("tab-drag-clone"));
    assert!(!cx.drawn("tab-drag-clone-unread"));

    // Compact (pinned, inactive) tab with 1 unread notification: clone also
    // draws the unread badge.
    let t0 = cx.bounds("tab-0");
    let start = t0.center();
    cx.pointer_down(start);
    cx.pointer_move(start + point(px(10.), px(0.)));
    assert!(cx.drawn("tab-drag-clone"));
    assert!(
        cx.drawn("tab-drag-clone-unread"),
        "compact pinned tab drag clone with unread > 0 draws its unread badge"
    );
    cx.pointer_up(start + point(px(10.), px(0.)));
    assert!(!cx.drawn("tab-drag-clone"));
    assert!(!cx.drawn("tab-drag-clone-unread"));

    // Tab with 0 unread notifications: clone omits the unread badge.
    let t3 = cx.bounds("tab-3");
    let start = t3.center();
    cx.pointer_down(start);
    cx.pointer_move(start + point(px(10.), px(0.)));
    assert!(cx.drawn("tab-drag-clone"));
    assert!(
        !cx.drawn("tab-drag-clone-unread"),
        "drag clone of a tab with unread == 0 omits the unread badge"
    );
    cx.pointer_up(start + point(px(10.), px(0.)));
    assert!(!cx.drawn("tab-drag-clone"));
}
