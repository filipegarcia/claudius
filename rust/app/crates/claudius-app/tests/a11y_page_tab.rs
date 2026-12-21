//! Tab into a page from the shell and back out (U22i3), through the real
//! shell under gpui-kit's `Root` (its Tab, as the app's window), for a list
//! page (Cost) and a form page (Schedule with its form open). The pages' own
//! tests (`claudius-cost/tests/a11y.rs`, `claudius-schedule/tests/a11y.rs`)
//! walk their stops under a stand-in focused root; here the page sits in the
//! shell's Tab lap: workspace rail → side nav → the page → the title bar's
//! buttons (no session tabs off the chat). The first Tab out of the side
//! nav reaches the page's first control (the header's Chat link, as the
//! browser's DOM order has it), Shift-Tab goes back to the side nav, Tab
//! from the page's last control goes on to the title bar and Shift-Tab
//! comes back to it. A stop is told by what Enter on it does. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_cost::CostData;
use claudius_cost::fixture::FixtureCostData;
use claudius_gpui_theme::ThemeName;
use claudius_schedule::ScheduleData;
use claudius_schedule::fixture::FixtureScheduleData;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    cx
}

/// The fixture shell with the Cost and Schedule pages' fixtures, 1440 wide.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let cost: Arc<dyn CostData> = Arc::new(FixtureCostData::demo());
    let schedule: Arc<dyn ScheduleData> = Arc::new(FixtureScheduleData::demo());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_cost_data(cost, cx);
            s.set_schedule_data(schedule, cx);
        })
    });
    settle(&mut cx);
    (shell, cx)
}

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

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    settle(cx);
}

/// A key's press and release (GPUI clicks a focused control on the
/// release).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn open_url(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
    settle(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn on_chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    matches!(
        route(shell, cx),
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        }
    )
}

/// The landmark around the keyboard focus, by its key context.
fn region(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|window, cx| {
        let stack = window.context_stack();
        let has = |n: &str| stack.iter().any(|c| c.contains(n));
        if has(nav::SESSION_TABS_CONTEXT) {
            "tabs"
        } else if has(nav::WORKSPACE_RAIL_CONTEXT) {
            "workspace-rail"
        } else if has(nav::SIDE_NAV_CONTEXT) {
            "side-nav"
        } else if has(nav::MAIN_CONTEXT) {
            "page"
        } else if window.focused(cx).is_some() {
            "other"
        } else {
            "none"
        }
    })
}

/// Tab until the focus is in `want`, at most `max` times.
fn tab_to(cx: &mut VisualTestContext, want: &str, max: usize) {
    for _ in 0..max {
        if region(cx) == want {
            return;
        }
        keys(cx, "tab");
    }
    assert_eq!(region(cx), want, "Tab never reached {want}");
}

/// Tab until the focus leaves `from`, at most `max` times; the Tabs taken.
fn tab_from(cx: &mut VisualTestContext, from: &str, max: usize) -> usize {
    for n in 0..max {
        if region(cx) != from {
            return n;
        }
        keys(cx, "tab");
    }
    panic!("Tab never left {from}");
}

/// From wherever the focus is to the page's first stop: around to the side
/// nav, then the first Tab out of it.
fn first_page_stop(cx: &mut VisualTestContext) {
    tab_to(cx, "side-nav", 120);
    tab_from(cx, "side-nav", 40);
    assert_eq!(region(cx), "page", "the side nav's next stop is the page");
}

/// The page's keyboard controls the probe sees (gpui-component's text
/// fields aren't in its tree, U22h5).
fn page_stops(cx: &mut VisualTestContext) -> usize {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.focusable() && s.path.iter().any(|p| p == "main"))
            .count()
    })
}

#[test]
fn tab_enters_the_cost_page_at_its_chat_link_and_leaves_it_for_the_title_bar() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    let cx = &mut cx;
    open_url(&shell, cx, &format!("/{W1}/cost"));
    assert!(cx.debug_bounds("cost-screen").is_some());

    // In from the side nav, and Shift-Tab straight back to it.
    first_page_stop(cx);
    keys(cx, "shift-tab");
    assert_eq!(region(cx), "side-nav");
    keys(cx, "tab");
    assert_eq!(region(cx), "page");
    // Through the page: one stop per control, then the title bar.
    let stops = tab_from(cx, "page", 80);
    assert_eq!(stops, page_stops(cx), "every page control is one stop");
    assert!(stops > 10, "the header, the tiles' controls and the tables");
    assert_eq!(region(cx), "other", "the title bar's buttons come next");
    keys(cx, "shift-tab");
    assert_eq!(region(cx), "page", "Shift-Tab comes back to the page");
    assert!(!on_chat(&shell, cx));

    // The first stop is page.tsx's header link: Enter goes to the chat.
    first_page_stop(cx);
    press(cx, "enter");
    assert!(on_chat(&shell, cx), "{:?}", route(&shell, cx));
}

#[test]
fn tab_enters_the_schedule_form_page_at_its_chat_link_and_leaves_it_after_cancel() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    let cx = &mut cx;
    open_url(&shell, cx, &format!("/{W1}/schedule"));
    click(cx, "schedule-new");
    assert!(cx.debug_bounds("schedule-form").is_some());

    first_page_stop(cx);
    keys(cx, "shift-tab");
    assert_eq!(region(cx), "side-nav");
    keys(cx, "tab");
    // page.tsx gives each active loop a Cancel button and an owner link.
    // Check the pairs by loop key so a duplicate can't hide a missing stop.
    let (mut links, mut cancels) = cx.update(|window, _| {
        let mut links = Vec::new();
        let mut cancels = Vec::new();
        for stop in probe::all(window).into_iter().filter(|s| s.focusable()) {
            let Some(id) = stop.path.last() else {
                continue;
            };
            if let Some(key) = id.strip_prefix("schedule-loop-cancel-") {
                assert_eq!(stop.role(), Some(gpui_kit::Role::Button));
                cancels.push(key.to_owned());
            } else if let Some(key) = id.strip_prefix("schedule-loop-") {
                assert_eq!(stop.role(), Some(gpui_kit::Role::Link));
                links.push(key.to_owned());
            }
        }
        (links, cancels)
    });
    links.sort();
    cancels.sort();
    assert_eq!(links, cancels);
    assert_eq!(links.len(), 3);
    links.dedup();
    assert_eq!(links.len(), 3, "three distinct session loops");
    // Header (3), loops (3 × 2), jobs (3), form (13 including text
    // fields and Cancel, with Save disabled).
    assert_eq!(tab_from(cx, "page", 80), 25);
    assert_eq!(region(cx), "other");
    // Shift-Tab from the title bar is back on the page's last stop,
    // page.tsx:533's Cancel: Enter closes the form, and nothing else.
    keys(cx, "shift-tab");
    assert_eq!(region(cx), "page");
    press(cx, "enter");
    assert!(
        cx.debug_bounds("schedule-form").is_none(),
        "Cancel closed it"
    );
    assert!(!on_chat(&shell, cx));

    // The first stop is the header's Chat link (page.tsx:300).
    click(cx, "schedule-new");
    first_page_stop(cx);
    press(cx, "enter");
    assert!(on_chat(&shell, cx), "{:?}", route(&shell, cx));
}
