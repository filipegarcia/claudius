//! "Where were we?" by itself (GF07, `lib/client/useAwayRecap.ts`), in the
//! shell with its chat on a canned page (`support/canned.rs`): the window
//! is hidden and shown the way the platform does it (gpui's
//! `simulate_visibility_change`, which `observe_window_visibility` hears),
//! the time away is a clock the test moves, and `POST .../recap` is counted.
//!
//! Each cycle ends on a fence, a call the chat ran after everything the
//! return asked of it: `requestRecap` sets the banner loading as it runs,
//! so a chat still idle at the fence asked for nothing.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[allow(dead_code)] // `own_process` only
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use canned::{CannedTransport, Reply, assistant_text, init_event, mock_chat_backend, user_text};
use claudius_app::away_recap::THRESHOLD_MS;
use claudius_app::chat::LiveChat;
use claudius_app::route::Route;
use claudius_app::shell::Shell;
use claudius_client::state::{RecapStatus, SessionRecap};
use claudius_ui_driver::{Drive as _, app};
use flow::{LIMIT, canned_page, close, fill, goto, open_composer, ready_session};
use gpui::{Entity, VisualTestContext, WindowVisibility};
use serde_json::json;
use world::World;
use world_extra::own_process;

const SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000000000f07";
const FIVE_MIN: u64 = THRESHOLD_MS as u64;

/// The canned page of a session with a finished turn, its recap route
/// answering 200 as the server does before it generates.
fn page_transport(w: &World) -> CannedTransport {
    let t = CannedTransport::new(Some(w.data.page(&w.workspaces[0].id)));
    let events = vec![
        init_event("sys-gf07"),
        user_text("user-gf07", "Fix the build."),
        assistant_text("asst-gf07", "Fixed."),
    ];
    mock_chat_backend(&t, SID, events, None);
    t.route("**/api/sessions/*/recap", |_| {
        Some(Reply::json(r#"{"ok":true}"#))
    });
    t
}

/// Gives the shell a clock the test moves.
fn test_clock(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Arc<AtomicU64> {
    let now = Arc::new(AtomicU64::new(1_774_000_000_000));
    let clock = now.clone();
    shell.update(cx, |s, _| {
        s.set_away_recap_clock(Arc::new(move || clock.load(Ordering::SeqCst) as f64))
    });
    now
}

fn live(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> LiveChat {
    cx.read(|cx| shell.read(cx).live_chat().cloned().expect("the chat"))
}

/// The chat's recap once it ran every call made so far.
fn recap(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> SessionRecap {
    let chat = live(shell, cx);
    let fence = chat.observe(|_, _| Vec::new());
    cx.wait_until_real("the fence", LIMIT, |_| {
        let snap = chat.snapshot();
        (snap.applied >= fence).then(|| snap.state.session_recap.clone())
    })
}

fn hide(cx: &mut VisualTestContext) {
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.settle();
}

fn show(cx: &mut VisualTestContext) {
    cx.simulate_visibility_change(WindowVisibility::Visible);
    cx.settle();
}

/// The window hidden for `ms`, then shown.
fn away(cx: &mut VisualTestContext, now: &AtomicU64, ms: u64) {
    hide(cx);
    now.fetch_add(ms, Ordering::SeqCst);
    show(cx);
}

/// The recap posts' URLs and bodies so far.
fn posts(t: &CannedTransport) -> Vec<(String, String)> {
    t.requests()
        .into_iter()
        .filter(|r| r.method == "POST" && r.url.ends_with("/recap"))
        .map(|r| (r.url, r.body.unwrap_or_default()))
        .collect()
}

/// The chat asked for its `n`th recap, origin `away`; dismisses it.
fn asked(shell: &Entity<Shell>, cx: &mut VisualTestContext, t: &CannedTransport, n: usize) {
    let r = recap(shell, cx);
    assert_eq!(r.status, RecapStatus::Loading, "recap {n}");
    assert_eq!(r.origin, Some(json!("away")), "recap {n}");
    cx.wait_until_real("the recap's POST", LIMIT, |_| posts(t).len() >= n);
    let want = (
        format!("/api/sessions/{SID}/recap"),
        r#"{"origin":"away"}"#.to_owned(),
    );
    assert_eq!(posts(t), vec![want; n]);
    cx.wait_until_real("the banner", LIMIT, |cx| cx.drawn("session-recap-banner"));
    cx.click("session-recap-dismiss");
    assert_eq!(recap(shell, cx).status, RecapStatus::Idle);
}

#[test]
fn coming_back_after_five_minutes_asks_for_a_recap() {
    own_process("coming_back_after_five_minutes_asks_for_a_recap", || {
        let w = world::world(test_bins::fake_claude(), &["Alpha"]);
        let t = page_transport(&w);
        let mut app = app();
        let (shell, cx) = canned_page(&mut app, &w, &t, "gf07.json");
        let now = test_clock(&shell, cx);
        open_composer(&shell, cx);
        cx.wait_until_real("the session", LIMIT, |cx| {
            ready_session(&shell, cx).as_deref() == Some(SID)
        });

        // Just under five minutes: nothing. Five: a recap.
        away(cx, &now, FIVE_MIN - 1);
        assert_eq!(recap(&shell, cx).status, RecapStatus::Idle);
        away(cx, &now, FIVE_MIN);
        asked(&shell, cx, &t, 1);

        // A draft holds it back, and that span is over: clearing the box
        // and a short absence don't bring it up. Blanks are no draft.
        fill(cx, "half a thought");
        away(cx, &now, FIVE_MIN);
        assert_eq!(recap(&shell, cx).status, RecapStatus::Idle);
        fill(cx, "  ");
        away(cx, &now, 1_000);
        assert_eq!(recap(&shell, cx).status, RecapStatus::Idle);
        away(cx, &now, FIVE_MIN);
        // Asked again so soon: the server's dedupe answers, not the page.
        asked(&shell, cx, &t, 2);

        // A chat mounted while the window is hidden counts from its mount.
        hide(cx);
        now.fetch_add(FIVE_MIN - 1, Ordering::SeqCst);
        shell.update(cx, |s, cx| s.navigate(Route::Community, cx));
        cx.settle();
        assert!(cx.read(|cx| shell.read(cx).live_chat().is_none()));
        goto(
            &shell,
            cx,
            &format!("/{}?session={SID}", w.workspaces[0].id),
        );
        cx.wait_until_real("the chat again", LIMIT, |cx| {
            ready_session(&shell, cx).as_deref() == Some(SID)
        });
        now.fetch_add(FIVE_MIN - 1, Ordering::SeqCst);
        show(cx);
        assert_eq!(recap(&shell, cx).status, RecapStatus::Idle);
        assert_eq!(posts(&t).len(), 2);

        close(cx);
        w.shutdown();
    });
}

#[test]
fn a_resting_tab_is_not_woken_for_a_recap() {
    own_process("a_resting_tab_is_not_woken_for_a_recap", || {
        let w = world::world(test_bins::fake_claude(), &["Alpha"]);
        let t = page_transport(&w);
        // The strip restores the tab, which the server doesn't hold.
        t.route("**/api/sessions/open-tabs", |r| {
            Some(Reply::json(if r.method == "GET" {
                json!({ "activeId": SID, "tabs": [SID] }).to_string()
            } else {
                "{}".to_owned()
            }))
        });
        let mut app = app();
        let (shell, cx) = canned_page(&mut app, &w, &t, "gf07-resting.json");
        let now = test_clock(&shell, cx);
        cx.wait_until_real("the resting chat", LIMIT, |cx| {
            cx.read(|cx| shell.read(cx).live_chat().is_some_and(|c| c.is_resting()))
        });

        away(cx, &now, FIVE_MIN);
        // Resting on the tab it rests on: a call that wakes nothing and
        // runs after any the return made.
        let chat = live(&shell, cx);
        let fence = chat.rest_on(SID);
        cx.wait_until_real("the fence", LIMIT, |_| chat.snapshot().applied >= fence);
        assert!(chat.is_resting());
        assert_eq!(posts(&t), []);
        assert_eq!(t.count(Some("POST"), "**/api/sessions"), 0, "no resume");

        close(cx);
        w.shutdown();
    });
}
