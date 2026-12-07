//! The welcome page's sign-in (U24a) over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off), as far as
//! it stays on this machine: the route's start (local: the PKCE pair and
//! the authorize URL), the URL handed to the platform's `open_url` (the
//! test platform records it: no browser), the code box, and Confirm, whose
//! empty `label` (WelcomeSplash.tsx:84) the route refuses before any token
//! exchange: no request leaves the process, no account is written.
//! macOS (the CoreText text system). One test: one world per process.
//!
//! Not tested live: a code the route accepts (it would go to Anthropic's
//! token endpoint); the view tests cover that path over the fixture.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_core::account_oauth::{OAUTH_AUTHORIZE_URL, OAUTH_CLIENT_ID};
use claudius_core::accounts::AccountsStore;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use claudius_workspaces_ui::welcome::{COMPLETE_LABEL, Panel, Phase};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers (the engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn state(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> (Panel, Phase, Option<String>) {
    let w = cx
        .read(|cx| shell.read(cx).welcome_screen())
        .expect("the welcome page");
    cx.read(|cx| {
        let m = w.read(cx).model();
        (m.panel(), m.phase(), m.error.clone())
    })
}

#[test]
fn the_welcome_sign_in_runs_against_the_in_process_engine() {
    // The accounts the route would write live under the temporary HOME.
    assert!(
        std::env::var_os("CLAUDIUS_ACCOUNTS_DIR").is_none(),
        "CLAUDIUS_ACCOUNTS_DIR is set: the route would read that store"
    );
    // A label would send the pasted code to Anthropic's token endpoint:
    // stub the exchange before testing Confirm live.
    assert_eq!(
        COMPLETE_LABEL, "",
        "the route must refuse before exchanging"
    );
    let w = world(test_bins::fake_claude(), &[]);
    let store = AccountsStore::from_env();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Light), window, cx)
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    let live: Arc<dyn WorkspacesData> = Arc::new(TransportWorkspacesData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_workspaces_data(live, cx));

    // No workspace and no account: /welcome asks to sign in first.
    wait(cx, "the sign-in panel", |cx| {
        (cx.read(|cx| shell.read(cx).state().route().clone()) == Route::Welcome
            && drawn(cx, "welcome-sign-in"))
        .then_some(())
    });
    assert!(drawn(cx, "welcome-step-3"));
    assert!(cx.opened_url().is_none());

    // ── the start: the route's authorize URL, opened in the "browser"
    click(cx, "welcome-login-btn");
    let url = wait(cx, "the authorize page", |cx| cx.opened_url());
    assert!(url.starts_with(&format!(
        "{OAUTH_AUTHORIZE_URL}?code=true&client_id={OAUTH_CLIENT_ID}&"
    )));
    for part in [
        "&response_type=code&",
        "&code_challenge=",
        "&code_challenge_method=S256&",
        "&state=",
    ] {
        assert!(url.contains(part), "{part} in {url}");
    }
    wait(cx, "the code box", |cx| {
        (state(cx, &shell).0 == Panel::Code && drawn(cx, "welcome-oauth-code")).then_some(())
    });

    // ── Confirm: refused for the empty label, before any exchange
    cx.simulate_input("not-a-real-code#state");
    settle(cx);
    click(cx, "welcome-oauth-confirm");
    let (panel, _, error) = wait(cx, "the refusal", |cx| {
        let s = state(cx, &shell);
        (s.1 == Phase::Failed).then_some(s)
    });
    assert_eq!(panel, Panel::SignIn);
    assert_eq!(error.as_deref(), Some("flowId, code, label required"));
    assert!(drawn(cx, "welcome-login-error"));
    // Nothing was stored.
    let accounts = store.read_raw().unwrap();
    assert!(accounts.profiles.is_empty());

    // ── a second start hands out a new flow; Cancel drops it
    click(cx, "welcome-login-btn");
    let again = wait(cx, "the second authorize page", |cx| {
        cx.opened_url().filter(|u| *u != url)
    });
    assert!(again.starts_with(OAUTH_AUTHORIZE_URL));
    wait(cx, "the code box again", |cx| {
        (state(cx, &shell).1 == Phase::WaitingForCode).then_some(())
    });
    click(cx, "welcome-oauth-cancel");
    assert_eq!(state(cx, &shell), (Panel::SignIn, Phase::Idle, None));

    w.shutdown();
}
