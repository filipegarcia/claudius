//! The usage-limit panel's auto-continue (U33) over the live chat, in a
//! headless GPUI window over the engine in this process (a temporary HOME,
//! the fake CLI): with the user-scope `autoContinueAtUsageLimit` on in
//! `~/.claude/settings.json`, a hit says "Continuing automatically at …";
//! its Cancel merges `{autoContinueAtUsageLimit: false}` into the file
//! (`PUT /api/settings/full`, the other keys kept) and the notice stays
//! until the chat page mounts again and reads it, as MessageList's hook. macOS (the
//! CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_settings::{SettingsData, TransportSettingsData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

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

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

fn user_settings() -> PathBuf {
    claudius_core::paths::home_dir().join(".claude/settings.json")
}

fn read_user_settings() -> Value {
    serde_json::from_str(&std::fs::read_to_string(user_settings()).unwrap()).unwrap()
}

#[test]
fn cancel_turns_auto_continue_off_in_the_user_settings() {
    let w = world::world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].clone();
    std::fs::create_dir_all(user_settings().parent().unwrap()).unwrap();
    std::fs::write(
        user_settings(),
        r#"{"model": "opus", "autoContinueAtUsageLimit": true, "env": {"A": "1"}}"#,
    )
    .unwrap();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let settings: Arc<dyn SettingsData> = Arc::new(TransportSettingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_pill_settings(settings, cx));

    // ── boot: the chat reads the setting for the workspace's root
    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    wait(cx, "the setting, read", |cx| {
        cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit())
            .then_some(())
    });

    // ── a usage-limit hit, with its reset two hours out
    let reset = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 7_200;
    let script = json!({"steps": [
        {"type": "rate_limit_event",
         "rate_limit_info": {"status": "rejected", "rateLimitType": "five_hour", "resetsAt": reset}},
        claudius_chat::script::rate_limit_error(
            "a-hit", "msg_hit",
            "You've hit your session limit \u{b7} resets 11:14am (Europe/Lisbon)",
        ),
    ]});
    w.input(&ws.id, &s1, &format!("script:{script}"));
    wait(cx, "the auto-continue notice", |cx| {
        cx.debug_bounds("auto-continue-notice").map(|_| ())
    });

    // ── Cancel: the patch lands in the file, the other keys kept
    let b = cx.debug_bounds("auto-continue-cancel").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    let after = wait(cx, "the setting, off on disk", |_| {
        let v = read_user_settings();
        (v["autoContinueAtUsageLimit"] == json!(false)).then_some(v)
    });
    assert_eq!(after["model"], "opus");
    assert_eq!(after["env"], json!({"A": "1"}));
    // The notice stays: the hook reads only on a new root or a remount.
    settle(cx);
    assert!(cx.debug_bounds("auto-continue-notice").is_some());
    assert!(cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit()));

    // ── off the chat: MessageList unmounts and its state goes
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit()));
    // A hand edit turns it on again; the chat page's next mount reads it.
    let mut edited = read_user_settings();
    edited["autoContinueAtUsageLimit"] = json!(true);
    std::fs::write(user_settings(), edited.to_string()).unwrap();
    shell.update(cx, |s, cx| {
        s.navigate(
            Route::page(&ws.id, WorkspacePage::Chat { session: None }),
            cx,
        )
    });
    wait(cx, "the notice, from the new read", |cx| {
        cx.debug_bounds("auto-continue-notice").map(|_| ())
    });
    assert!(cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit()));
    w.shutdown();
}
