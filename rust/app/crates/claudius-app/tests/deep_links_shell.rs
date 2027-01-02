//! Deep links (U18b) in a headless GPUI shell over the bundled fixture:
//! the URLs the OS hands over (main.rs's channel) wait for the workspace
//! list, then open as `router.push` would; a session link lands on the
//! active workspace's chat, an unknown workspace on `/`, an unhandled URL
//! changes nothing; every batch raises the window. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W1_TAB: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
const W2_TAB: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";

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

/// The shell, with `cold` handed over before its workspaces are listed,
/// as a URL that launches the app is.
fn open<'a>(
    app: &'a mut TestAppContext,
    cold: &[&str],
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let cold: Vec<String> = cold.iter().map(|s| (*s).to_owned()).collect();
    let (shell, cx) = app.add_window_view(move |window, cx| {
        let mut s = Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx);
        assert!(!s.state().is_listed());
        s.open_deep_links(cold.clone(), cx);
        assert_eq!(s.pending_deep_links(), cold.as_slice(), "they wait");
        s
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, cx)
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn chat(ws: &str, session: Option<&str>) -> Route {
    Route::page(
        ws,
        WorkspacePage::Chat {
            session: session.map(str::to_owned),
        },
    )
}

fn deep_link(shell: &Entity<Shell>, cx: &mut VisualTestContext, urls: &[&str]) {
    let urls = urls.iter().map(|s| (*s).to_owned()).collect();
    shell.update(cx, |s, cx| s.open_deep_links(urls, cx));
    settle(cx);
}

fn back(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    shell.update(cx, |s, cx| {
        s.update_state(cx, claudius_app::state::ShellState::back)
    });
    settle(cx);
    route(shell, cx)
}

#[test]
fn a_link_that_launches_the_app_opens_once_the_workspaces_are_listed() {
    let mut app = app();
    let url = format!("claudius://workspace/{W2}?session={W2_TAB}");
    let (shell, cx) = open(&mut app, &[url.as_str()]);
    assert!(cx.read(|cx| shell.read(cx).pending_deep_links().is_empty()));
    assert_eq!(route(&shell, cx), chat(W2, Some(W2_TAB)));
    // Its workspace is selected and its chat binds the session.
    let active = cx.read(|cx| {
        let s = shell.read(cx);
        (
            s.state().active_workspace().map(|w| w.id.clone()),
            s.state()
                .strip(W2)
                .and_then(|t| t.active().map(str::to_owned)),
        )
    });
    assert_eq!(active, (Some(W2.into()), Some(W2_TAB.into())));
    // A push after the first page: back is the active workspace's chat.
    assert_eq!(back(&shell, cx), chat(W1, None));
}

#[test]
fn the_launch_waits_for_every_url_and_drops_what_it_cant_route() {
    let mut app = app();
    let (shell, cx) = open(
        &mut app,
        &[
            "https://example.com",
            "claudius://session/../x",
            "claudius://workspace/wks_0123",
        ],
    );
    assert!(cx.read(|cx| shell.read(cx).pending_deep_links().is_empty()));
    assert_eq!(route(&shell, cx), chat(W1, None));
    assert!(!cx.read(|cx| shell.read(cx).state().can_go_back()));
}

#[test]
fn a_session_link_opens_it_in_the_active_workspace() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    assert_eq!(route(&shell, cx), chat(W1, None));
    deep_link(&shell, cx, &[&format!("claudius://session/{W1_TAB}")]);
    assert_eq!(route(&shell, cx), chat(W1, Some(W1_TAB)));
    let bound = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .strip(W1)
            .and_then(|t| t.active().map(str::to_owned))
    });
    assert_eq!(bound.as_deref(), Some(W1_TAB));
}

#[test]
fn a_workspace_link_leaves_any_page_for_that_workspaces_chat() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(cx);
    deep_link(&shell, cx, &[&format!("CLAUDIUS://Workspace/{W2}")]);
    assert_eq!(route(&shell, cx), chat(W2, None));
    assert_eq!(back(&shell, cx), Route::Settings);
}

#[test]
fn an_unknown_workspace_goes_to_the_active_one() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W2, WorkspacePage::Git), cx)
    });
    settle(cx);
    // `/wks_…` the store doesn't have: the layout's guard sends it to `/`.
    deep_link(
        &shell,
        cx,
        &["claudius://workspace/wks_0123456789ab?session=s1"],
    );
    assert_eq!(route(&shell, cx), chat(W2, None));
}

#[test]
fn an_unhandled_url_changes_nothing() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    let before = route(&shell, cx);
    deep_link(
        &shell,
        cx,
        &[
            "claudius://settings",
            "claudius://session/a%2F..%2Fb",
            &format!("claudius://workspace/{W2}?session=..%2Fx"),
            "",
        ],
    );
    assert_eq!(route(&shell, cx), before);
    assert!(!cx.read(|cx| shell.read(cx).state().can_go_back()));
    assert!(cx.read(|cx| shell.read(cx).pending_deep_links().is_empty()));
}

#[test]
fn a_batch_opens_each_url_in_turn() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    deep_link(
        &shell,
        cx,
        &[
            &format!("claudius://workspace/{W2}"),
            "not a link",
            &format!("claudius://session/{W2_TAB}"),
        ],
    );
    assert_eq!(route(&shell, cx), chat(W2, Some(W2_TAB)));
    assert_eq!(back(&shell, cx), chat(W2, None));
    assert_eq!(back(&shell, cx), chat(W1, None));
}

#[test]
fn a_link_raises_the_window() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    cx.update(|window, _| window.activate_window());
    settle(cx);
    cx.deactivate_window();
    assert!(!cx.update(|window, _| window.is_window_active()));
    // Even one it can't route: the OS raised the app already.
    deep_link(&shell, cx, &["claudius://nothing"]);
    assert!(cx.update(|window, _| window.is_window_active()));
    cx.deactivate_window();
    deep_link(&shell, cx, &[&format!("claudius://workspace/{W2}")]);
    assert!(cx.update(|window, _| window.is_window_active()));
    assert_eq!(route(&shell, cx), chat(W2, None));
    // An empty batch is nothing.
    cx.deactivate_window();
    deep_link(&shell, cx, &[]);
    assert!(!cx.update(|window, _| window.is_window_active()));
}

#[test]
fn the_channel_feeds_the_shell() {
    let mut app = app();
    let (tx, rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    // Sent before the shell reads it, as the launch argv is.
    tx.unbounded_send(vec![format!("claudius://workspace/{W2}")])
        .unwrap();
    let (shell, cx) = open(&mut app, &[]);
    shell.update(cx, |s, cx| s.set_deep_links(rx, cx));
    settle(cx);
    assert_eq!(route(&shell, cx), chat(W2, None));
    // Then as the OS hands them over.
    tx.unbounded_send(vec![format!("claudius://session/{W2_TAB}")])
        .unwrap();
    settle(cx);
    assert_eq!(route(&shell, cx), chat(W2, Some(W2_TAB)));
}

/// GF60: a link to the app's own server opens its page here; what is no page
/// goes to the system browser.
#[test]
fn a_link_to_the_own_address_opens_in_the_app() {
    use claudius_app::link_target;
    let mut app = app();
    let (shell, cx) = open(&mut app, &[]);
    cx.update(|_, cx| {
        link_target::set_app_origin("http://studio.local:3000", cx);
        claudius_app::internal_links::install(&shell, cx);
    });
    // From inside the shell's update, as a click in the chat comes.
    let click = |cx: &mut VisualTestContext, path: &str| {
        let url = format!("http://studio.local:3000{path}");
        shell.update(cx, |_, cx| link_target::open(&url, cx));
        settle(cx);
    };
    click(cx, &format!("/{W2}?session={W2_TAB}"));
    assert_eq!(route(&shell, cx), chat(W2, Some(W2_TAB)));
    click(cx, "/settings");
    assert_eq!(route(&shell, cx), Route::Settings);
    assert_eq!(cx.opened_url(), None);
    click(cx, "/api/sessions");
    assert_eq!(route(&shell, cx), Route::Settings);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("http://studio.local:3000/api/sessions")
    );
}
