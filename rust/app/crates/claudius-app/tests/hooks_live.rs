//! The Hooks page (U13e) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a fresh
//! workspace lists the three scopes with no hooks, the add form writes a
//! matcher group into `<root>/.claude/settings.json`, the local scope's
//! `disableAllHooks` box sets and clears the key in `settings.local.json`,
//! the Account side writes the user scope's `~/.claude/settings.json` (of
//! the temporary HOME), remove (after its confirm) takes the group out
//! again, and the routes' refusals reach the page as `useHooks` reads
//! them. macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_hooks::data::Reply;
use claudius_hooks::page::HooksPage;
use claudius_hooks::types::SettingsScope;
use claudius_hooks::view::Field;
use claudius_hooks::{HooksData, TransportHooksData};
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

/// Settles until `f` answers over the shell's Hooks page (the engine works
/// on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&HooksPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).hooks_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_hooks_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Hooks"]);
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let project = root.join(".claude").join("settings.json");
    let local = root.join(".claude").join("settings.local.json");
    // `pathFor("user")`: `~/.claude/settings.json` of the temporary HOME.
    let user = w
        .root
        .path()
        .join("home")
        .join(".claude")
        .join("settings.json");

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
    cx.simulate_resize(size(px(1440.), px(1400.)));
    // As main.rs does: the live Hooks data over the engine's transport.
    let hooks = Arc::new(TransportHooksData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let hooks_data: Arc<dyn HooksData> = hooks.clone();
    shell.update(cx, |s, cx| s.set_hooks_data(hooks_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Hooks), cx)
    });

    // ── a fresh workspace: three scopes, no hooks
    let p = wait(cx, &shell, "the first list", |_, p| {
        let p = p?;
        (!p.loading && p.scopes.len() == 3).then(|| p.clone())
    });
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.error, None);
    assert_eq!(p.total_configured(), 0);
    assert_eq!(
        p.scopes.iter().map(|s| s.scope).collect::<Vec<_>>(),
        SettingsScope::ALL
    );
    assert_eq!(
        p.active().unwrap().path.as_deref(),
        Some(project.to_str().unwrap())
    );
    assert_eq!(
        p.scoped(SettingsScope::User).unwrap().path.as_deref(),
        Some(user.to_str().unwrap())
    );
    assert_eq!(
        p.scoped(SettingsScope::Local).unwrap().path.as_deref(),
        Some(local.to_str().unwrap())
    );
    assert!(cx.debug_bounds("hook-row-PreToolUse").is_some());
    assert!(!project.exists());

    // ── add a fail-closed command hook on PreToolUse to the project scope
    let screen = cx.read(|cx| shell.read(cx).hooks_screen()).unwrap();
    click(cx, "hooks-add");
    click(cx, "hook-form-event");
    click(cx, "hook-form-event-option-PreToolUse");
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.fill(Field::Matcher, "Bash", window, cx);
            s.fill(Field::Command, " ./guard.sh ", window, cx);
            s.fill(Field::Timeout, "10", window, cx);
        })
    });
    settle(cx);
    click(cx, "hook-form-toggle-onfailure-block");
    click(cx, "hook-form-save");
    wait(cx, &shell, "the add", |_, p| {
        let p = p?;
        (p.form.is_none() && !p.loading && p.count("PreToolUse") == 1).then_some(())
    });
    assert_eq!(
        read_json(&project),
        json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
            {"type": "command", "command": "./guard.sh", "timeout": 10, "onFailure": "block"}
        ]}]}})
    );
    // The row mounted closed with the page; opened, it shows the group.
    click(cx, "hook-event-PreToolUse");
    assert!(cx.debug_bounds("hook-matcher-PreToolUse-0").is_some());
    assert!(
        cx.debug_bounds("hook-onfailure-badge-PreToolUse-0-0")
            .is_some()
    );

    // ── the local scope's disableAllHooks: set, then cleared
    click(cx, "hooks-tab-local");
    click(cx, "hooks-disable-all");
    wait(cx, &shell, "disableAllHooks", |_, p| {
        let p = p?;
        (!p.loading && p.active()?.disable_all_hooks).then_some(())
    });
    assert_eq!(read_json(&local), json!({"disableAllHooks": true}));
    click(cx, "hooks-disable-all");
    wait(cx, &shell, "disableAllHooks cleared", |_, p| {
        let p = p?;
        (!p.loading && !p.active()?.disable_all_hooks).then_some(())
    });
    assert_eq!(read_json(&local), json!({}));

    // ── the Account side writes the user scope (the config dir's file)
    click(cx, "hooks-scope-account");
    click(cx, "hooks-add");
    click(cx, "hook-form-type");
    click(cx, "hook-form-type-option-prompt");
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.fill(Field::Prompt, "Summarize the change.", window, cx);
            s.fill(Field::Model, "haiku", window, cx);
        })
    });
    settle(cx);
    click(cx, "hook-form-save");
    wait(cx, &shell, "the user add", |_, p| {
        let p = p?;
        (p.form.is_none() && !p.loading && p.scope_total(SettingsScope::User) == 1).then_some(())
    });
    assert_eq!(
        read_json(&user),
        json!({"hooks": {"PostToolUse": [{"hooks": [
            {"type": "prompt", "prompt": "Summarize the change.", "model": "haiku"}
        ]}]}})
    );
    assert_eq!(
        wait(cx, &shell, "the page", |_, p| p.cloned()).total_configured(),
        2
    );

    // ── remove the project group after the confirm
    click(cx, "hooks-scope-workspace");
    assert!(cx.debug_bounds("hook-remove-PreToolUse-0").is_some());
    click(cx, "hook-remove-PreToolUse-0");
    assert!(cx.debug_bounds("hooks-confirm").is_some());
    click(cx, "hooks-confirm-ok");
    wait(cx, &shell, "the removal", |_, p| {
        let p = p?;
        (!p.loading && p.count("PreToolUse") == 0).then_some(())
    });
    assert_eq!(read_json(&project), json!({"hooks": {}}));

    // ── the routes' refusals, as useHooks reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(hooks.list("/not/a/workspace")),
        Err("HTTP 400".into())
    );
    assert_eq!(
        rt.block_on(hooks.remove(SettingsScope::Project, &ws.root_path, "PreToolUse", 3, None)),
        Reply::Failed(404)
    );
    assert_eq!(
        rt.block_on(hooks.add(
            SettingsScope::Project,
            &ws.root_path,
            "NotAnEvent",
            &json!({"hooks": [{"type": "command", "command": "x"}]})
        )),
        Reply::Failed(400)
    );
    assert_eq!(
        rt.block_on(hooks.add(
            SettingsScope::Project,
            &ws.root_path,
            "Stop",
            &json!({"hooks": []})
        )),
        Reply::Failed(400)
    );
    assert_eq!(
        rt.block_on(hooks.set_disabled(SettingsScope::Local, "/not/a/workspace", true)),
        Reply::Failed(400)
    );
    assert_eq!(read_json(&project), json!({"hooks": {}}));

    w.shutdown();
}
