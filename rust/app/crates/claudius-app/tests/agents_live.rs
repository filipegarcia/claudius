//! The Agents page (U13d) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a live
//! session in the workspace whose CLI reports two agents fills the SDK
//! banner; a fresh workspace lists no project agents; "New agent" writes
//! the template into `<root>/.claude/agents/<name>.md` and opens it; the
//! isolation toggle and an edit save back to the file (and reload the live
//! session's plugins); the Account side writes under `~/.claude/agents`;
//! Delete and its confirm remove the file; and the routes' refusals reach
//! the page as the TS reads them. macOS (the CoreText text system). One
//! test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_agents_page::data::{LoadedReply, Reply};
use claudius_agents_page::page::{AgentsPage, Banner};
use claudius_agents_page::types::{AgentScope, LoadedAgent, template_for};
use claudius_agents_page::{AgentsData, TransportAgentsData};
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use futures::executor::block_on;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::wait_for;
use world_extra::world_env;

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

/// Settles until `f` answers over the shell's Agents page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&AgentsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).agents_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn names(p: &AgentsPage, scope: AgentScope) -> Vec<String> {
    p.scopes
        .iter()
        .filter(|s| s.scope == scope)
        .flat_map(|s| s.files.iter().map(|f| f.name.clone()))
        .collect()
}

fn reloads(log: &str) -> usize {
    log.lines()
        .filter(|l| l.contains("\"reload_plugins\""))
        .count()
}

#[test]
fn the_agents_page_runs_over_the_in_process_engine() {
    // The CLI's initialize answer reports two agents.
    let script = json!({"initialize": {"agents": [
        {"name": "general-purpose", "description": "General-purpose agent"},
        {"name": "Explore", "model": "haiku", "description": "Fast agent for exploring codebases"},
    ]}})
    .to_string();
    let w = world_env(
        test_bins::fake_claude(),
        &["Agents"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &script)],
    );
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let project_dir = root.join(".claude").join("agents");
    let home_dir = w.root.path().join("home").join(".claude").join("agents");

    // As main.rs does: the live Agents data over the engine's transport.
    let agents = Arc::new(TransportAgentsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let rt = w.backend.handle();

    // A live session in the workspace, its CLI up.
    let sid = block_on(w.data.create_session(&ws.id)).expect("POST /api/sessions");
    let sdk = wait_for("the session's agents", LIMIT, || {
        match rt.block_on(agents.session_agents(&sid)) {
            LoadedReply::Agents(a) => Some(a),
            _ => None,
        }
    });
    assert_eq!(
        sdk,
        [
            LoadedAgent {
                name: "general-purpose".into(),
                model: None,
                description: Some("General-purpose agent".into()),
            },
            LoadedAgent {
                name: "Explore".into(),
                model: Some("haiku".into()),
                description: Some("Fast agent for exploring codebases".into()),
            },
        ]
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
    cx.simulate_resize(size(px(1440.), px(1000.)));
    let agents_data: Arc<dyn AgentsData> = agents.clone();
    shell.update(cx, |s, cx| s.set_agents_data(agents_data, cx));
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
        s.navigate(Route::page(&ws.id, WorkspacePage::Agents), cx)
    });

    // ── a fresh workspace: no project agents; the SDK banner from the
    // live session
    wait(cx, &shell, "the first list and the SDK's", |cx, p| {
        let p = p?;
        (!p.loading
            && matches!(p.banner(), Banner::Loaded { .. })
            && cx.debug_bounds("agents-empty-project").is_some())
        .then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.error, None);
    // The window opened a chat of its own, and the page acts on the one last in
    // front (GF682).
    let picked = p.session_id.as_ref().and_then(|id| id.as_str()).unwrap();
    assert!(
        picked == sid || claudius_core::last_chat::rank(Some(picked)) == 0,
        "{picked}"
    );
    assert_eq!(p.loaded_agents.as_deref(), Some(&sdk[..]));
    assert!(names(&p, AgentScope::Project).is_empty());
    assert!(cx.debug_bounds("agents-pick").is_some());
    click(cx, "agents-loaded-toggle");
    assert!(cx.debug_bounds("agents-loaded-Explore").is_some());

    // ── New agent on the project scope: the template on disk, opened
    click(cx, "agents-new-project");
    assert!(cx.debug_bounds("agents-prompt").is_some());
    let screen = cx.read(|cx| shell.read(cx).agents_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill_prompt("deploy-notes", window, cx)));
    settle(cx);
    click(cx, "agents-prompt-ok");
    wait(cx, &shell, "the new agent", |_, p| {
        let p = p?;
        (names(p, AgentScope::Project) == ["deploy-notes"]
            && p.active.as_ref().is_some_and(|a| a.name == "deploy-notes"))
        .then_some(())
    });
    let file = project_dir.join("deploy-notes.md");
    let on_disk = std::fs::read_to_string(&file).unwrap();
    assert_eq!(on_disk, template_for("deploy-notes"));
    assert!(cx.debug_bounds("agent-row-project-deploy-notes").is_some());
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    let f = p.active_file().unwrap();
    assert_eq!(f.raw, on_disk);
    assert_eq!(p.draft, on_disk);
    assert_eq!(f.frontmatter["name"], "deploy-notes");
    assert_eq!(f.frontmatter["model"], "claude-opus-4-7");
    assert_eq!(
        f.tools(),
        ["Read", "Grep", "Glob", "Bash"],
        "the template's flow list"
    );
    assert!(
        f.path.ends_with(".claude/agents/deploy-notes.md"),
        "{}",
        f.path
    );
    // The write reloaded the live session's plugins.
    let after_create = reloads(&w.control_log());
    assert!(after_create >= 1, "{}", w.control_log());

    // ── the isolation toggle, then Save: the file follows, the row badges
    click(cx, "agent-isolation-toggle");
    let p = wait(cx, &shell, "the toggle", |_, p| p.cloned());
    assert!(p.isolated() && p.dirty);
    click(cx, "agent-save-button");
    wait(cx, &shell, "the save", |_, p| {
        let p = p?;
        (!p.dirty && !p.loading).then_some(())
    });
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        saved.contains("#     args: [./server.js]\nisolation: worktree\n---\n"),
        "{saved}"
    );
    let p = wait(cx, &shell, "the re-read", |_, p| {
        let p = p?;
        p.active_file()
            .filter(|f| f.raw == saved)
            .map(|_| p.clone())
    });
    assert_eq!(
        p.active_file().unwrap().frontmatter["isolation"],
        "worktree"
    );
    assert!(
        p.active_file()
            .unwrap()
            .meta_badges()
            .contains(&"worktree".to_owned())
    );
    assert!(reloads(&w.control_log()) > after_create);

    // ── an edit saves back too
    let edited = saved.replace("You are a focused subagent.", "You write deploy notes.");
    cx.update(|window, cx| screen.update(cx, |s, cx| s.edit(&edited, window, cx)));
    settle(cx);
    click(cx, "agent-save-button");
    wait(cx, &shell, "the second save", |_, p| {
        let p = p?;
        (!p.dirty && !p.loading).then_some(())
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);

    // ── a refused save: the route's message in the header, still dirty
    let colon = edited.replace("name: deploy-notes", "name: ops:deploy-notes");
    cx.update(|window, cx| screen.update(cx, |s, cx| s.edit(&colon, window, cx)));
    settle(cx);
    click(cx, "agent-save-button");
    let p = wait(cx, &shell, "the refusal", |_, p| {
        p.filter(|p| p.error.is_some()).cloned()
    });
    assert_eq!(
        p.error.as_deref(),
        Some("agent name cannot contain ':' \u{2014} reserved for plugin namespacing")
    );
    assert!(p.dirty);
    assert!(cx.debug_bounds("agent-editor-error").is_some());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);

    // ── saved under its name again: a new agent opens only over saved text
    cx.update(|window, cx| screen.update(cx, |s, cx| s.edit(&edited, window, cx)));
    settle(cx);
    click(cx, "agent-save-button");
    wait(cx, &shell, "the last save", |_, p| {
        let p = p?;
        (!p.dirty && !p.loading && p.error.is_none()).then_some(())
    });

    // ── the Account side: a user agent under ~/.claude/agents
    click(cx, "agents-scope-account");
    assert!(cx.debug_bounds("agents-empty-user").is_some());
    click(cx, "agents-new-user");
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill_prompt("helper", window, cx)));
    settle(cx);
    click(cx, "agents-prompt-ok");
    wait(cx, &shell, "the user agent", |_, p| {
        let p = p?;
        (names(p, AgentScope::User) == ["helper"]
            && p.active.as_ref().is_some_and(|a| a.name == "helper"))
        .then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(home_dir.join("helper.md")).unwrap(),
        template_for("helper")
    );
    assert!(cx.debug_bounds("agent-row-user-helper").is_some());
    assert!(cx.debug_bounds("agent-row-project-deploy-notes").is_none());

    // ── delete: confirm, then the file is gone
    click(cx, "agent-delete-button");
    assert!(cx.debug_bounds("agents-confirm").is_some());
    click(cx, "agents-confirm-ok");
    wait(cx, &shell, "the removal", |cx, p| {
        let p = p?;
        (!p.loading
            && names(p, AgentScope::User).is_empty()
            && p.active.is_none()
            && cx.debug_bounds("agents-empty-user").is_some())
        .then_some(())
    });
    assert!(!home_dir.join("helper.md").exists());
    assert!(file.exists(), "the project agent stays");

    // ── the routes' refusals, as the page reads them
    assert_eq!(
        rt.block_on(agents.list("/not/a/workspace")),
        Err("HTTP 400".into())
    );
    assert_eq!(
        rt.block_on(agents.put(AgentScope::Project, &ws.root_path, "a/b", "x")),
        Reply::Failed {
            status: 400,
            error: Some(json!("invalid agent name")),
        }
    );
    assert_eq!(
        rt.block_on(agents.put(AgentScope::Project, "/not/a/workspace", "x", "x")),
        Reply::Failed {
            status: 400,
            error: Some(json!("unknown cwd")),
        }
    );
    assert_eq!(
        rt.block_on(agents.delete(AgentScope::Project, &ws.root_path, "missing")),
        Reply::Failed {
            status: 404,
            error: Some(json!("not found")),
        }
    );
    assert_eq!(
        rt.block_on(agents.session_agents("no-such-session")),
        LoadedReply::Error("session not found".into())
    );
    let sessions = rt.block_on(agents.sessions()).unwrap();
    assert!(
        sessions
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == json!(sid) && s["cwd"] == json!(ws.root_path)),
        "{sessions}"
    );

    w.shutdown();
}
