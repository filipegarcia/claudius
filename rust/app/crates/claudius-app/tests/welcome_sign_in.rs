//! U24a and U24c in the headless shell over the bundled fixtures:
//!
//! - the welcome page's "Sign in with Claude" in place (WelcomeSplash.tsx):
//!   the start, the authorize page handed to the platform's `open_url` (the
//!   test platform records it: no browser), the code box, Confirm and the
//!   route's refusal (the fixture answers as its checks), Cancel;
//! - the rail's workspace menu opened near the window's edges, clamped by
//!   its measured size (WorkspaceContextMenu.tsx:86-92).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::{ShellData, WorkspaceList};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::fixture::{DEMO_FLOW_ID, FIELDS_REQUIRED, FixtureWorkspacesData};
use claudius_workspaces_ui::welcome::{Panel, Phase};
use gpui::{
    Bounds, Entity, Modifiers, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The bundled fixture's first workspace.
const W1: &str = "wks_3f2a9c81d0e4";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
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

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(s)
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = bounds(cx, selector).unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn welcome_state(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> (Panel, Phase) {
    let w = cx
        .read(|cx| shell.read(cx).welcome_screen())
        .expect("the welcome page");
    cx.read(|cx| {
        let m = w.read(cx).model();
        (m.panel(), m.phase())
    })
}

#[test]
fn the_welcome_page_signs_in_in_place() {
    let mut app = app();
    // The bundled fixture without workspaces: `/welcome`.
    let mut fixture = FixtureShellData::builtin().snapshot();
    fixture.workspaces = WorkspaceList::default();
    fixture.open_tabs.clear();
    fixture.active_session.clear();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::new(fixture));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1280.), px(820.)));
    let ws = FixtureWorkspacesData::new("/Users/demo");
    ws.set_accounts(false);
    let d = ws.clone();
    shell.update(cx, |s, cx| s.set_workspaces_data(Arc::new(d), cx));
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Welcome
    );
    assert!(drawn(cx, "welcome-sign-in"));
    assert!(cx.opened_url().is_none());

    // The start, then the authorize page in the browser.
    click(cx, "welcome-login-btn");
    assert_eq!(
        cx.opened_url(),
        Some(FixtureWorkspacesData::demo_flow().auth_url)
    );
    assert_eq!(
        welcome_state(cx, &shell),
        (Panel::Code, Phase::WaitingForCode)
    );
    assert!(drawn(cx, "welcome-oauth-code"));
    assert!(!drawn(cx, "welcome-sign-in"));
    // The rail's create tile and the page's own still work alongside.
    assert!(drawn(cx, "welcome-create-workspace"));

    // The code (autofocused), then Confirm: the route refuses the empty
    // label, back to "Sign in" with its message.
    cx.simulate_input("abc123#state");
    settle(cx);
    click(cx, "welcome-oauth-confirm");
    let sent = ws.log().last().unwrap().body.clone();
    assert_eq!(
        sent,
        json!({"action": "complete", "flowId": DEMO_FLOW_ID, "code": "abc123#state", "label": ""})
    );
    assert_eq!(welcome_state(cx, &shell), (Panel::SignIn, Phase::Failed));
    assert!(drawn(cx, "welcome-login-error"));
    let w = cx.read(|cx| shell.read(cx).welcome_screen()).unwrap();
    assert_eq!(
        cx.read(|cx| w.read(cx).model().error.clone()).as_deref(),
        Some(FIELDS_REQUIRED)
    );

    // Again, then Cancel.
    click(cx, "welcome-login-btn");
    assert_eq!(
        welcome_state(cx, &shell),
        (Panel::Code, Phase::WaitingForCode)
    );
    click(cx, "welcome-oauth-cancel");
    assert_eq!(welcome_state(cx, &shell), (Panel::SignIn, Phase::Idle));

    // A sign-in that lands: the sign-in step and panel go.
    ws.set_oauth_complete(Some(Ok(())));
    click(cx, "welcome-login-btn");
    cx.simulate_input("abc123#state");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(welcome_state(cx, &shell), (Panel::None, Phase::Idle));
    assert!(!drawn(cx, "welcome-step-3"));
    assert!(drawn(cx, "welcome-step-2"));
}

/// Opens the bundled shell (`/<W1>`) in a `w` x `h` window, then the tile
/// menu at `at`, and answers the panel's drawn bounds.
fn menu_at(w: f32, h: f32, at: (f32, f32)) -> Bounds<Pixels> {
    let mut app = app();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(w), px(h)));
    shell.update(cx, |s, cx| {
        s.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx)
    });
    settle(cx);
    shell.update(cx, |s, cx| s.open_workspace_menu(W1, at, cx));
    settle(cx);
    let menu = cx.read(|cx| shell.read(cx).workspace_menu()).unwrap();
    assert!(cx.read(|cx| menu.read(cx).model().measured));
    bounds(cx, &format!("workspace-context-menu-{W1}")).expect("the menu")
}

#[test]
fn the_tile_menu_clamps_by_its_measured_size_near_the_edges() {
    let (w, h) = (1280., 820.);
    // A right-click near the bottom-right corner: the panel ends 8 px in
    // from both edges, by its drawn height (not the 260 px estimate).
    let b = menu_at(w, h, (w - 1., h - 1.));
    let height = f32::from(b.size.height);
    assert!(height < 260., "{height}");
    assert_eq!(f32::from(b.origin.x), w - 240. - 8.);
    assert_eq!(f32::from(b.origin.y), (h - height - 8.).round());
    assert_eq!(f32::from(b.bottom()).round(), h - 8.);
    // A low tile in the rail: the menu keeps its x and lifts just enough.
    let b = menu_at(w, h, (28., h - 30.));
    assert_eq!(f32::from(b.origin.x), 28.);
    assert_eq!(f32::from(b.bottom()).round(), h - 8.);
    // The smallest window (800 x 600) and its top-left corner.
    let b = menu_at(800., 600., (0., 0.));
    assert_eq!((b.origin.x, b.origin.y), (px(8.), px(8.)));
    let b = menu_at(800., 600., (799., 599.));
    assert_eq!(f32::from(b.right()), 800. - 8.);
    assert_eq!(f32::from(b.bottom()).round(), 600. - 8.);
}
