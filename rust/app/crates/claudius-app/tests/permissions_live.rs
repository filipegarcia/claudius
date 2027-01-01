//! The Permissions page (U13g) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off): the route draws the page and its reads go out (the workspace's
//! live session, and its empty denials); on the Account side a typed rule is added to the user
//! settings file as a `ruleDelta` (a rule hand-added meanwhile survives and
//! shows), removed again, and "Deny instead of prompting" lands in the
//! file; a file that doesn't parse refuses the save with the route's
//! `{error}` in the banner, through the rollback read, until a save lands;
//! the Auto mode tab writes `autoMode` (classify-all-shell, a list
//! committed on blur) and Reset drops it. The Workspace side reads the
//! workspace root's project file (`?cwd=`, U13g2), not the server's own
//! directory's. Only the user file is written. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_permissions::page::PermissionsPage;
use claudius_permissions::types::{RuleKind, Scope, Section};
use claudius_permissions::{PermissionsData, TransportPermissionsData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn type_into(cx: &mut VisualTestContext, selector: &str, text: &str) {
    click(cx, selector);
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input(text);
    settle(cx);
}

/// Settles until `f` answers over the shell's Permissions page (the
/// engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&PermissionsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).permissions_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn user_file(path: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_permissions_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Permissions"]);
    let ws = w.workspaces[0].clone();
    let user_settings = claudius_core::settings::path_for(claudius_core::settings::Scope::User, "");
    assert!(
        user_settings.starts_with(w.root.path()),
        "{}",
        user_settings.display()
    );

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1600.), px(1400.)));
    cx.update(|window, _| window.activate_window());
    // As main.rs does: the live data over the engine's transport.
    let perms = Arc::new(TransportPermissionsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let perms_data: Arc<dyn PermissionsData> = perms.clone();
    shell.update(cx, |s, cx| s.set_permissions_data(perms_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        // The first permissions read needs the session created by the startup chat.
        if cx.read(|cx| {
            shell.read(cx).live_chat().is_some_and(|chat| {
                let state = chat.state();
                state.ready && !state.replaying && state.session_id.is_some()
            })
        }) {
            break;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for the startup chat"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The workspace's own project file (U13g2: the page sends its root).
    let project = std::path::Path::new(&ws.root_path).join(".claude");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("settings.json"),
        r#"{"permissions":{"deny":["Read(./from-the-workspace/**)"]}}"#,
    )
    .unwrap();
    // Off the route there's no page.
    assert!(cx.debug_bounds("permissions-screen").is_none());
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Permissions), cx)
    });

    // ── the first read: no rules; the workspace's live session (the
    // shell's chat tab) has no denials
    let p = wait(cx, &shell, "the first read", |_, p| {
        p.filter(|p| !p.loading && p.session_id.is_some()).cloned()
    });
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.error, None);
    assert_eq!(p.rules.project.deny, ["Read(./from-the-workspace/**)"]);
    let sid = p.session_id.clone().unwrap();
    let rt = w.backend.handle();
    assert_eq!(rt.block_on(perms.denials(&sid)), Ok(Vec::new()));
    // A session that isn't in memory is a 404: no denials, no error.
    assert_eq!(rt.block_on(perms.denials("not-a-session")), Ok(Vec::new()));
    assert_eq!(rt.block_on(perms.session_id(&ws.root_path)), Some(sid));
    assert_eq!(rt.block_on(perms.session_id("/elsewhere")), None);
    assert!(p.rules.user.allow.is_empty());
    assert!(cx.debug_bounds("permissions-screen").is_some());
    assert!(cx.debug_bounds("recent-denials-empty").is_some());
    assert!(cx.debug_bounds("permissions-empty-allow").is_some());

    // ── Account: a typed rule reaches the user file as a delta
    click(cx, "permissions-scope-account");
    wait(cx, &shell, "the account side", |_, p| {
        (p?.scope == Scope::User).then_some(())
    });
    std::fs::write(
        &user_settings,
        "{\n  \"model\": \"sonnet\",\n  \"permissions\": {\n    \"allow\": [\"Hand(added)\"]\n  }\n}\n",
    )
    .unwrap();
    type_into(cx, "permission-rule-input-allow", "  Bash(npm test)  ");
    assert!(cx.debug_bounds("permission-rule-warning-allow").is_none());
    cx.simulate_keystrokes("enter");
    wait(cx, &shell, "the merged list", |_, p| {
        (p?.list(RuleKind::Allow) == &["Hand(added)", "Bash(npm test)"]).then_some(())
    });
    let file = user_file(&user_settings);
    assert_eq!(
        file["permissions"]["allow"],
        json!(["Hand(added)", "Bash(npm test)"])
    );
    assert_eq!(file["model"], json!("sonnet"));
    assert!(cx.debug_bounds("permission-rule-allow-1").is_some());

    // ── remove
    click(cx, "permission-rule-remove-allow-0");
    wait(cx, &shell, "the removal", |_, p| {
        (p?.list(RuleKind::Allow) == &["Bash(npm test)"]).then_some(())
    });
    assert_eq!(
        user_file(&user_settings)["permissions"]["allow"],
        json!(["Bash(npm test)"])
    );

    // ── the user-only flag
    click(cx, "deny-instead-of-prompting");
    wait(cx, &shell, "the flag", |_, _| {
        (user_file(&user_settings)["permissions"]["denyInsteadOfPrompting"] == json!(true))
            .then_some(())
    });

    // ── a file that doesn't parse: the banner, through the rollback read
    std::fs::write(&user_settings, "{ not json").unwrap();
    type_into(cx, "permission-rule-input-deny", "Bash(rm -rf *)");
    click(cx, "permission-rule-add-deny");
    let p = wait(cx, &shell, "the refused save", |_, p| {
        p.filter(|p| p.save_error.is_some() && !p.loading).cloned()
    });
    let banner = p.save_error.clone().unwrap();
    assert!(banner.contains("settings.json"), "{banner}");
    assert!(cx.debug_bounds("permissions-save-error").is_some());
    // The rollback read fails on the same file: its error shows too, and the
    // optimistic rule stays (the read didn't land).
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    // Fixed: the next save lands and the banner goes.
    std::fs::write(&user_settings, "{}").unwrap();
    type_into(cx, "permission-rule-input-ask", "WebFetch");
    click(cx, "permission-rule-add-ask");
    wait(cx, &shell, "the banner to clear", |cx, p| {
        (p?.save_error.is_none() && cx.debug_bounds("permissions-save-error").is_none())
            .then_some(())
    });
    assert_eq!(
        user_file(&user_settings)["permissions"]["ask"],
        json!(["WebFetch"])
    );

    // ── Auto mode: classify-all-shell, a list on blur, then Reset
    click(cx, "permissions-tab-auto-mode");
    wait(cx, &shell, "the auto-mode read", |_, p| {
        p?.auto.as_ref().filter(|a| !a.loading).map(|_| ())
    });
    click(cx, "auto-mode-classify-all-shell");
    wait(cx, &shell, "classifyAllShell", |_, _| {
        (user_file(&user_settings)["autoMode"]["classifyAllShell"] == json!(true)).then_some(())
    });
    type_into(cx, "auto-mode-environment", "The demo org\n  its buckets ");
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    wait(cx, &shell, "the environment list", |_, _| {
        (user_file(&user_settings)["autoMode"]["environment"]
            == json!(["$defaults", "The demo org", "its buckets"]))
        .then_some(())
    });
    click(cx, "auto-mode-environment-keep-defaults");
    wait(cx, &shell, "the list without the built-in rules", |_, _| {
        (user_file(&user_settings)["autoMode"]["environment"]
            == json!(["The demo org", "its buckets"]))
        .then_some(())
    });
    click(cx, "auto-mode-reset");
    assert!(cx.debug_bounds("auto-mode-reset-confirm").is_some());
    click(cx, "auto-mode-reset-ok");
    let p = wait(cx, &shell, "the reset", |_, p| {
        let p = p?;
        let a = p.auto.as_ref()?;
        (!a.loading && a.config.is_empty()).then(|| p.clone())
    });
    assert_eq!(
        p.auto.as_ref().unwrap().section(Section::Environment).draft,
        ""
    );
    let file = user_file(&user_settings);
    assert!(file.get("autoMode").is_none(), "{file}");
    assert_eq!(file["permissions"]["ask"], json!(["WebFetch"]));

    // ── leaving the route unmounts the page
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Git), cx)
    });
    settle(cx);
    assert!(cx.debug_bounds("permissions-screen").is_none());

    w.shutdown();
}
