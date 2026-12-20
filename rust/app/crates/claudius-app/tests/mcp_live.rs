//! The MCP page (U13a) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI): the page lists nothing
//! for a fresh workspace, the add form writes a stdio server into the
//! workspace's `.mcp.json` and an http one into the local settings (both
//! back in the list with their scopes), the trash button and its confirm
//! take the project one out of the file, and the routes' refusals reach
//! the page as the TS reads them. macOS (the CoreText text system). One
//! test: one world per process.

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
use claudius_mcp::McpData;
use claudius_mcp::TransportMcpData;
use claudius_mcp::page::McpPage;
use claudius_mcp::types::Scope;
use claudius_mcp::view::Field;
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

/// Settles until `f` answers over the shell's MCP page (the engine works
/// on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&McpPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).mcp_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn fill(cx: &mut VisualTestContext, shell: &Entity<Shell>, field: Field, text: &str) {
    let screen = cx.read(|cx| shell.read(cx).mcp_screen()).unwrap();
    let text = text.to_owned();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill(field, &text, window, cx)));
    settle(cx);
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|_| "null".into())).unwrap()
}

/// `(scope, name)` of each listed server, sorted.
fn listed(p: &McpPage) -> Vec<(String, String)> {
    let mut v: Vec<_> = p
        .configured
        .iter()
        .map(|s| (s.scope.clone(), s.name.clone()))
        .collect();
    v.sort();
    v
}

#[test]
fn the_mcp_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Servers"]);
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();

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
    cx.simulate_resize(size(px(1440.), px(1200.)));
    // As main.rs does: the live MCP data over the engine's transport.
    let mcp = Arc::new(TransportMcpData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let mcp_data: Arc<dyn McpData> = mcp.clone();
    shell.update(cx, |s, cx| s.set_mcp_data(mcp_data, cx));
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
        s.navigate(Route::page(&ws.id, WorkspacePage::Mcp), cx)
    });

    // ── a fresh workspace: nothing configured
    wait(cx, &shell, "the first list", |cx, p| {
        let p = p?;
        (!p.loading && cx.debug_bounds("mcp-empty").is_some()).then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.error, None);
    assert!(p.configured.is_empty());

    // ── add a stdio server to the project (.mcp.json)
    click(cx, "mcp-add");
    fill(cx, &shell, Field::Name, "files");
    fill(cx, &shell, Field::Command, "npx");
    fill(cx, &shell, Field::Args, "-y  server-files /tmp");
    fill(cx, &shell, Field::Env, "{\"DEBUG\": 1}");
    click(cx, "mcp-form-always-load");
    click(cx, "mcp-form-save");
    wait(cx, &shell, "the project server", |_, p| {
        let p = p?;
        (!p.show_add && listed(p) == [("project".into(), "files".into())]).then_some(())
    });
    assert_eq!(
        read_json(&root.join(".mcp.json")),
        json!({"mcpServers": {"files": {
            "type": "stdio", "command": "npx", "args": ["-y", "server-files", "/tmp"],
            "env": {"DEBUG": "1"}, "alwaysLoad": true
        }}})
    );
    assert!(cx.debug_bounds("mcp-row-files").is_some());

    // ── an http server in the local settings, with headers
    click(cx, "mcp-add");
    click(cx, "mcp-form-scope");
    click(cx, "mcp-form-scope-local");
    click(cx, "mcp-form-transport");
    click(cx, "mcp-form-transport-http");
    fill(cx, &shell, Field::Name, "remote");
    fill(cx, &shell, Field::Url, " https://example.invalid/mcp ");
    fill(cx, &shell, Field::Headers, "{\"X-Key\": \"k\"}");
    click(cx, "mcp-form-save");
    wait(cx, &shell, "the local server", |_, p| {
        let p = p?;
        (listed(p)
            == [
                ("local".into(), "remote".into()),
                ("project".into(), "files".into()),
            ])
        .then_some(())
    });
    let local = read_json(&root.join(".claude").join("settings.local.json"));
    assert_eq!(
        local["mcpServers"]["remote"],
        json!({"type": "http", "url": "https://example.invalid/mcp", "headers": {"X-Key": "k"}})
    );
    // Its row: the http tag; expanded, its target.
    click(cx, "mcp-row-remote");
    assert!(cx.debug_bounds("mcp-target-remote").is_some());

    // ── remove the project server: confirm, then it leaves the file
    click(cx, "mcp-remove-files");
    assert!(cx.debug_bounds("mcp-confirm").is_some());
    click(cx, "mcp-confirm-ok");
    wait(cx, &shell, "the removal", |_, p| {
        let p = p?;
        (listed(p) == [("local".into(), "remote".into())]).then_some(())
    });
    assert_eq!(
        read_json(&root.join(".mcp.json")),
        json!({"mcpServers": {}})
    );

    // ── the routes' refusals, as the page reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(mcp.list("/not/a/workspace", None)),
        Err("unknown cwd".into())
    );
    assert!(
        rt.block_on(mcp.upsert(
            Scope::Project,
            "/not/a/workspace",
            "x",
            &json!({"command": "c"})
        ))
        .is_err()
    );
    assert!(
        rt.block_on(mcp.remove("project", &ws.root_path, "missing"))
            .is_err()
    );
    assert!(
        rt.block_on(mcp.remove("dynamic", &ws.root_path, "remote"))
            .is_err()
    );
    assert!(
        rt.block_on(mcp.reconnect("remote", "no-such-session"))
            .is_err()
    );
    assert!(!rt.block_on(mcp.toggle("remote", "no-such-session", false)));
    let sessions = rt.block_on(mcp.sessions()).unwrap();
    assert!(sessions.is_array(), "{sessions}");

    w.shutdown();
}
