//! The context, skills and diff overlays (U10b1) in the shell, over the
//! engine in this process (a temporary HOME and config dir, the fake CLI,
//! the updater off): `/context` draws the CLI's `get_context_usage` answer
//! (and the week's used skills) for the live session, `/skills` lists the
//! session's skills with their costs and a toggle writes `skillOverrides`
//! into the workspace's `.claude/settings.json`, and `/diff` lists a temp
//! git repo's changes and shows a file's diff; once another client deletes
//! the workspace under its chat, `/diff` asks the route's workspace and
//! shows the server's 404 (U21p6i13). macOS (the CoreText text system).
//! One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_git::data::{GitData, TransportGitData};
use claudius_gpui_theme::ThemeName;
use claudius_overlays::diff::Body;
use claudius_overlays::view::help::HelpContent;
use claudius_overlays::{OverlayData, OverlaySources, TransportOverlayData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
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

fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            settle(cx);
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let b = cx
        .debug_bounds(s)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn open(cx: &mut VisualTestContext, shell: &Entity<Shell>, name: &str) {
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(s.open_named_overlay(name, window, cx)))
    });
    settle(cx);
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn context_reply() -> Value {
    json!({
        "categories": [
            { "id": "system_prompt", "name": "System prompt", "tokens": 3000, "color": "promptBorder", "kind": "used" },
            { "id": "messages", "name": "Messages", "tokens": 9000, "color": "#a78bfa", "kind": "used" },
            { "id": "free_space", "name": "Free space", "tokens": 188_000, "color": "promptBorder", "kind": "free" }
        ],
        "totalTokens": 12_000,
        "maxTokens": 200_000,
        "rawMaxTokens": 200_000,
        "percentage": 6,
        "gridRows": [],
        "model": "claude-live-model",
        "memoryFiles": [{ "path": "CLAUDE.md", "type": "Project", "tokens": 120 }],
        "mcpTools": [],
        "skills": {
            "totalSkills": 2, "includedSkills": 2, "tokens": 1500,
            "skillFrontmatter": [
                { "name": "pdf", "source": "userSettings", "tokens": 1250 },
                { "name": "notes", "source": "projectSettings", "tokens": 250 }
            ]
        }
    })
}

#[test]
fn the_overlays_run_over_the_in_process_engine() {
    // A session answers `initialize` once this file is there (GF290).
    let gate_dir = tempfile::tempdir().unwrap();
    let gate = gate_dir.path().join("ready");
    let script_file = gate_dir.path().join("script.json");
    let w = world_env(
        test_bins::fake_claude(),
        &["Overlays"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", script_file.to_str().unwrap())],
    );
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let script = json!({
        "init": false,
        "control": {
            "initialize": { "$before": [
                { "$wait_file": gate.to_str().unwrap() },
                { "type": "system", "subtype": "init", "session_id": "$SESSION_ID",
                  "model": "$MODEL", "permissionMode": "default", "apiKeySource": "none",
                  "cwd": &ws.root_path, "tools": ["Bash", "Read"], "mcp_servers": [],
                  "slash_commands": ["pdf"], "skills": ["pdf", "notes"],
                  "agents": ["general-purpose"] }
            ] },
            "get_context_usage": { "$response": context_reply() },
            "get_usage": { "$response": { "behaviors": {
                "week": { "request_count": 3, "behaviors": [], "skills": [{ "name": "PDF", "pct": 10 }] }
            } } }
        }
    })
    .to_string();
    std::fs::write(&script_file, script).unwrap();
    // A git repo with one commit, then a change and a new file.
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-q", "-m", "first"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("new.txt"), "fresh\n").unwrap();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    // As main.rs does: the overlays' routes and the Git page's over the
    // engine's transport.
    let overlay_data = Arc::new(TransportOverlayData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let git_data: Arc<dyn GitData> = Arc::new(TransportGitData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let od: Arc<dyn OverlayData> = overlay_data.clone();
    shell.update(cx, |s, cx| {
        s.set_overlay_data(
            OverlaySources {
                data: od,
                git: git_data,
            },
            cx,
        )
    });
    // ── GF290: each opened before its session is ready shows the session's
    // answer once it is. `/help` keeps what was typed.
    for (i, name) in ["help", "context", "skills", "worktrees"]
        .iter()
        .enumerate()
    {
        if i > 0 {
            std::fs::remove_file(&gate).unwrap();
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| {
                    s.close_overlay(window, cx);
                    s.update_state(cx, |s| s.new_tab());
                })
            });
        }
        wait(
            cx,
            &shell,
            &format!("{name}: a chat before its init"),
            |s, _| s.live_chat()?.state().skills.is_empty().then_some(()),
        );
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| match *name {
                "help" => s.open_help(None, window, cx),
                _ => assert!(s.open_named_overlay(name, window, cx)),
            })
        });
        if *name == "help" {
            cx.update(|window, cx| {
                let help = shell.read(cx).help_overlay().expect("the help");
                help.update(cx, |v, cx| v.type_filter("pdf", window, cx));
            });
        }
        std::fs::write(&gate, "").unwrap();
        wait(cx, &shell, name, |s, cx| match *name {
            "help" => {
                let v = s.help_overlay()?;
                let HelpContent::Commands(m) = v.read(cx).content() else {
                    return None;
                };
                (m.filter() == "pdf" && m.all().iter().any(|c| c.name == "pdf")).then_some(())
            }
            "context" => {
                let m = s.context_overlay()?.read(cx).model().clone();
                (!m.loading && m.data.is_some()).then_some(())
            }
            "skills" => {
                let m = s.skills_overlay()?.read(cx).model().clone();
                (m.skills.len() == 2).then_some(())
            }
            _ => {
                let v = s.worktrees_overlay()?;
                (v.read(cx).model().worktrees().len() == 1).then_some(())
            }
        });
    }
    cx.update(|window, cx| shell.update(cx, |s, cx| s.close_overlay(window, cx)));

    let sid = wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending && st.skills.len() == 2).then_some(st.session_id.clone()?)
    });

    // ── /context: the CLI's answer, and the week's skills
    open(cx, &shell, "context");
    let d = wait(cx, &shell, "the context", |s, cx| {
        let v = s.context_overlay()?;
        let m = v.read(cx).model();
        (!m.loading).then(|| m.clone())
    });
    assert_eq!(d.error, None, "{d:?}");
    let data = d.data.clone().expect("the context");
    assert_eq!(data.model, "claude-live-model");
    assert_eq!(d.subtitle(), "/context \u{b7} claude-live-model");
    assert_eq!(data.total_tokens, 12_000.);
    assert_eq!(
        data.weekly_used_skills.as_deref(),
        Some(&["PDF".to_owned()][..])
    );
    let (heading, rows) = data.skills_section().unwrap();
    assert_eq!(heading, "Skills (2/2 loaded \u{b7} 1.5K)");
    // "PDF" was used this week (case-insensitive); "notes" wasn't.
    assert_eq!(
        rows.iter()
            .map(|r| (r.skill.name.as_str(), r.unused))
            .collect::<Vec<_>>(),
        [("pdf", false), ("notes", true)]
    );
    for sel in [
        "context-overlay",
        "context-bar-segment-messages",
        "context-memory",
        "skill-cost-list",
        "skill-unused-badge",
    ] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel}");
    }
    assert!(cx.debug_bounds("context-mcp-tools").is_none());
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);

    // ── /skills: the session's skills with their cost; a toggle writes
    // the project's settings file
    open(cx, &shell, "skills");
    let m = wait(cx, &shell, "the skills' costs", |s, cx| {
        let m = s.skills_overlay()?.read(cx).model().clone();
        m.frontmatter.is_some().then_some(m)
    });
    assert_eq!(m.cwd.as_deref(), Some(ws.root_path.as_str()));
    assert_eq!(m.skills, ["pdf", "notes"]);
    assert_eq!(m.agents, ["general-purpose"]);
    let rows = m.rows();
    assert_eq!(rows[0].meta.as_deref(), Some("userSettings \u{b7} 1.3k"));
    assert!(!rows[0].off);
    click(cx, "skills-overlay-toggle-pdf");
    wait(cx, &shell, "the toggle", |s, cx| {
        let m = s.skills_overlay()?.read(cx).model().clone();
        (!m.toggle_pending && m.rows()[0].off).then_some(())
    });
    let file = root.join(".claude").join("settings.json");
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(on_disk["skillOverrides"], json!({ "pdf": "off" }));
    click(cx, "skills-overlay-toggle-pdf");
    wait(cx, &shell, "the toggle back", |s, cx| {
        let m = s.skills_overlay()?.read(cx).model().clone();
        (!m.toggle_pending && !m.rows()[0].off).then_some(())
    });
    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    // "on" is the default: the entry, and with it the key, is dropped.
    assert_eq!(on_disk.get("skillOverrides"), None, "{on_disk}");
    // The route's refusals, as the overlay reads them.
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(overlay_data.skill_overrides("/not/a/workspace")),
        Ok(None)
    );
    let refused = rt.block_on(overlay_data.set_skill_override(&ws.root_path, "pdf", "maybe"));
    let why = refused.unwrap_err();
    assert!(
        !why.starts_with("Not saved: couldn't"),
        "the route's: {why}"
    );
    assert_eq!(
        rt.block_on(overlay_data.context("no-such-session")),
        Err("HTTP 404".into())
    );
    assert!(rt.block_on(overlay_data.context(&sid)).is_ok());
    cx.simulate_keystrokes("escape");
    settle(cx);

    // ── /diff: the repo's changes, the first file's diff
    open(cx, &shell, "diff");
    let m = wait(cx, &shell, "the changes", |s, cx| {
        let m = s.diff_overlay()?.read(cx).model().clone();
        (m.body() == Body::Files && m.diff.is_some()).then_some(m)
    });
    let rows = m.rows();
    assert_eq!(
        rows.iter()
            .map(|r| (r.label.as_str(), r.badge.as_str()))
            .collect::<Vec<_>>(),
        // The skills toggle's settings file is new too.
        [
            ("a.txt", "M"),
            (".claude/settings.json", "?"),
            ("new.txt", "?")
        ]
    );
    assert!(rows[0].selected);
    let diff = m.diff.unwrap();
    assert!(diff.diff.contains("-two\n+TWO"), "{}", diff.diff);
    assert!(cx.debug_bounds("diff-rows").is_some());
    click(cx, "diff-overlay-file-new.txt");
    let m = wait(cx, &shell, "the new file's diff", |s, cx| {
        let m = s.diff_overlay()?.read(cx).model().clone();
        (m.selected.as_ref()?.path == "new.txt" && m.diff.is_some()).then_some(m)
    });
    assert!(m.diff.unwrap().diff.contains("+fresh"));
    // The backdrop closes it.
    cx.simulate_click(gpui::point(px(4.), px(890.)), Modifiers::none());
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        None::<OverlayKind>
    );

    // ── another client makes a second workspace, selects it and deletes
    // this one while its chat is up: the chat stays (U21p6i8), and `/diff`
    // asks the route's workspace (`workspaceId={activeWorkspaceId}`,
    // ChatSurface.tsx:3039, U21p6i13), whose routes answer 404: the
    // server's error in red (DiffOverlay.tsx:104-105, :209-210), not the
    // store's workspace's changes
    let other_dir = w.root.path().join("projects").join("other");
    std::fs::create_dir_all(&other_dir).unwrap();
    let other = claudius_core::workspaces::create(claudius_core::workspaces::NewWorkspace {
        name: "Other".into(),
        root_path: other_dir.canonicalize().unwrap().display().to_string(),
        icon: None,
        defaults: None,
    })
    .unwrap();
    assert!(claudius_core::workspaces::delete(&ws.id).unwrap());
    futures::executor::block_on(w.data.select_workspace(&other.id)).unwrap();
    wait(cx, &shell, "the list without the deleted one", |s, _| {
        let l = s.state().workspaces();
        (l.len() == 1 && l[0].id == other.id).then_some(())
    });
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.state().active_workspace().unwrap().id, other.id);
        assert_eq!(s.state().route().workspace(), Some(ws.id.as_str()));
        assert!(s.state().on_chat());
        assert_eq!(s.live_chat().unwrap().workspace_id(), ws.id);
    });
    open(cx, &shell, "diff");
    let m = wait(cx, &shell, "the diff's answer", |s, cx| {
        let m = s.diff_overlay()?.read(cx).model().clone();
        (!m.loading_status).then_some(m)
    });
    assert_eq!(m.workspace_id.as_deref(), Some(ws.id.as_str()));
    assert_eq!(m.body(), Body::Error("workspace not found".into()));
    assert!(m.rows().is_empty());
    w.shutdown();
}
