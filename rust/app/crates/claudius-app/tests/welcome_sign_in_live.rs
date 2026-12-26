//! The welcome page's sign-in (U24a, U24a2) over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off): the
//! route's start (local: the PKCE pair and the authorize URL), the URL
//! handed to the platform's `open_url` (the test platform records it: no
//! browser), the code box, Cancel, and Confirm, whose empty `label`
//! (WelcomeSplash.tsx:84) the route takes: it exchanges the code and stores
//! the account as `Claude (<email>)`.
//!
//! The token exchange is stubbed: with the dev routes on (as the world runs
//! the engine), `CLAUDIUS_DEV_FETCH_BASE` sends every outbound request of
//! the engine's HTTPS client to a local fake instead, which answers
//! Anthropic's token endpoint with a fake token and everything else with a
//! 404. Nothing leaves the machine; all tokens and codes are fake.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_core::account_oauth::{OAUTH_AUTHORIZE_URL, OAUTH_CLIENT_ID};
use claudius_core::accounts::{AccountKind, AccountsStore};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use claudius_workspaces_ui::welcome::{COMPLETE_LABEL, Panel, Phase};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// `https://platform.claude.com/v1/oauth/token`, as the fake sees it behind
/// `CLAUDIUS_DEV_FETCH_BASE` (`<base>/<host>/<path>`).
const TOKEN_PATH: &str = "/platform.claude.com/v1/oauth/token";
const FAKE_TOKEN: &str = "sk-ant-oat01-FAKE-welcome-0001";
const FAKE_EMAIL: &str = "fake.user@example.com";

/// One request the fake got: method, path, body.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// A local stand-in for Anthropic's endpoints: the token endpoint answers a
/// fake token for `FAKE_EMAIL`; any other path is a 404.
fn fake_anthropic() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || serve(conn, &log));
        }
    });
    (base, seen)
}

fn serve(mut conn: TcpStream, log: &Mutex<Vec<(String, String, String)>>) {
    conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_end, len) = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..at]).into_owned();
            let len = head
                .split("\r\n")
                .skip(1)
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            if buf.len() >= at + 4 + len {
                break (at, len);
            }
        }
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut first = head.split("\r\n").next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let path = first.next().unwrap_or_default().to_owned();
    let body = String::from_utf8_lossy(&buf[head_end + 4..head_end + 4 + len]).into_owned();
    log.lock()
        .unwrap()
        .push((method.clone(), path.clone(), body));
    let (status, text) = if method == "POST" && path == TOKEN_PATH {
        let data = json!({
            "token_type": "Bearer",
            "access_token": FAKE_TOKEN,
            "expires_in": 31536000,
            "scope": "user:inference",
            "account": {"uuid": "11111111-2222-4333-8444-555555555555", "email_address": FAKE_EMAIL},
            "organization": {"uuid": "99999999-8888-4777-8666-555555555555", "organization_type": "claude_max"},
        });
        ("200 OK", data.to_string())
    } else {
        ("404 Not Found", r#"{"error":"not found"}"#.to_owned())
    };
    let res = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = conn.write_all(res.as_bytes());
    let _ = conn.flush();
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

/// The `state` query parameter of an authorize URL.
fn url_state(url: &str) -> String {
    let at = url.find("&state=").expect("a state") + "&state=".len();
    url[at..].split('&').next().unwrap().to_owned()
}

#[test]
fn the_welcome_sign_in_completes_with_the_empty_label_against_the_in_process_engine() {
    // The accounts the route writes live under the temporary HOME.
    assert!(
        std::env::var_os("CLAUDIUS_ACCOUNTS_DIR").is_none(),
        "CLAUDIUS_ACCOUNTS_DIR is set: the route would write that store"
    );
    assert_eq!(COMPLETE_LABEL, "", "the welcome page sends an empty label");
    let (base, seen) = fake_anthropic();
    // SAFETY: one test in this process, before the engine and the app start
    // any thread that reads the environment.
    unsafe {
        std::env::set_var("CLAUDIUS_DEV_FETCH_BASE", &base);
    }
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

    // ── Cancel drops the flow; a second start hands out a new one
    click(cx, "welcome-oauth-cancel");
    assert_eq!(state(cx, &shell), (Panel::SignIn, Phase::Idle, None));
    click(cx, "welcome-login-btn");
    let again = wait(cx, "the second authorize page", |cx| {
        cx.opened_url().filter(|u| *u != url)
    });
    assert!(again.starts_with(OAUTH_AUTHORIZE_URL));
    wait(cx, "the code box again", |cx| {
        (state(cx, &shell).1 == Phase::WaitingForCode && drawn(cx, "welcome-oauth-code"))
            .then_some(())
    });
    assert!(seen.lock().unwrap().is_empty(), "nothing exchanged yet");

    // ── Confirm with the empty label: exchanged, stored, signed in
    let flow_state = url_state(&again);
    cx.simulate_input(&format!("fake-code-0001#{flow_state}"));
    settle(cx);
    click(cx, "welcome-oauth-confirm");
    let (panel, phase, error) = wait(cx, "the sign-in to land", |cx| {
        let s = state(cx, &shell);
        (s.1 == Phase::Idle || s.1 == Phase::Failed).then_some(s)
    });
    assert_eq!((panel, phase, error), (Panel::None, Phase::Idle, None));
    assert!(!drawn(cx, "welcome-sign-in"));
    assert!(!drawn(cx, "welcome-login-error"));
    assert!(!drawn(cx, "welcome-step-3"));

    // The fake saw the one token request, for this flow's code and state.
    let tokens: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, p, _)| m == "POST" && p == TOKEN_PATH)
        .map(|(_, _, b)| serde_json::from_str(b).unwrap())
        .collect();
    assert_eq!(tokens.len(), 1, "{tokens:?}");
    assert_eq!(tokens[0]["grant_type"], "authorization_code");
    assert_eq!(tokens[0]["code"], "fake-code-0001");
    assert_eq!(tokens[0]["state"], flow_state.as_str());
    assert_eq!(tokens[0]["client_id"], OAUTH_CLIENT_ID);

    // The account, named after the email the exchange returned.
    let accounts = store.read_raw().unwrap();
    assert_eq!(accounts.profiles.len(), 1);
    let p = &accounts.profiles[0];
    assert_eq!(p.label(), format!("Claude ({FAKE_EMAIL})"));
    assert_eq!(p.kind(), AccountKind::OauthToken);
    assert_eq!(p.secret(), FAKE_TOKEN);
    assert_eq!(p.get("emailAddress"), Some(&json!(FAKE_EMAIL)));

    w.shutdown();
}
