//! The Memory page (U13f) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a fresh
//! workspace has no CLAUDE.md, auto-memory or rules; typing into the
//! project tab and Save writes `<root>/CLAUDE.md`; the create form writes
//! an auto-memory file with its frontmatter and index line under
//! `~/.claude/projects/<encoded>/memory/`, the edit form patches it and
//! Delete removes it; a project rule is created, edited and deleted under
//! `<root>/.claude/rules/`; the account side reads and writes the user's
//! `~/.claude/CLAUDE.md`; a read-only CLAUDE.md shows the notice and its
//! refused save the route's error; and the routes' refusals reach the page
//! as the TS reads them. macOS (the CoreText text system). One test: one
//! world per process.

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
use claudius_memory::data::{Kind, NewFile, Patch, Reply};
use claudius_memory::page::{MemoryPage, Section};
use claudius_memory::types::{self, MemoryType, RuleScope, Scope};
use claudius_memory::view::Slot;
use claudius_memory::{MemoryData, TransportMemoryData};
use claudius_transport::CookieJar;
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Memory page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&MemoryPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).memory_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn type_into(cx: &mut VisualTestContext, shell: &Entity<Shell>, slot: Slot, text: &str) {
    let screen = cx.read(|cx| shell.read(cx).memory_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_into(slot, text, window, cx)));
    settle(cx);
}

fn names(p: &MemoryPage, section: Section) -> Vec<String> {
    p.files(section)
        .files
        .iter()
        .map(|f| f.name.clone())
        .collect()
}

#[test]
fn the_memory_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Memory"]);
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let home = w.root.path().join("home");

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
    // As main.rs does: the live Memory data over the engine's transport.
    let memory = Arc::new(TransportMemoryData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let memory_data: Arc<dyn MemoryData> = memory.clone();
    shell.update(cx, |s, cx| s.set_memory_data(memory_data, cx));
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
        s.navigate(Route::page(&ws.id, WorkspacePage::Memory), cx)
    });

    // ── a fresh workspace: nothing on disk
    let p = wait(cx, &shell, "the first reads", |_, p| {
        let p = p?;
        (!p.claude_md.loading && !p.auto.loading && !p.rules.loading).then(|| p.clone())
    });
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.claude_md.error, None);
    assert_eq!(p.auto.error, None);
    assert_eq!(p.rules.error, None);
    assert_eq!(p.claude_md.scopes.len(), 4);
    assert!(p.claude_md.scopes.iter().all(|s| !s.exists));
    assert_eq!(
        p.claude_md.active_file().unwrap().path.as_deref(),
        Some(root.join("CLAUDE.md").to_str().unwrap())
    );
    assert_eq!(p.claude_md.total_chars(), 0.0);
    assert!(names(&p, Section::Auto).is_empty());
    assert!(names(&p, Section::Rules).is_empty());
    let auto_dir = p.auto.dir.clone().unwrap();
    assert!(auto_dir.starts_with(home.to_str().unwrap()), "{auto_dir}");
    assert!(auto_dir.ends_with("/memory"), "{auto_dir}");
    assert_eq!(
        p.rules.dir.as_deref(),
        Some(root.join(".claude").join("rules").to_str().unwrap())
    );
    for k in ["claudemd-editor", "auto-empty", "rules-empty", "auto-pick"] {
        assert!(cx.debug_bounds(sel(k)).is_some(), "{k}");
    }

    // ── CLAUDE.md: type, Save, the file follows
    type_into(cx, &shell, Slot::ClaudeMd, "# Memory test\n\nBe brief.\n");
    click(cx, "claudemd-save");
    wait(cx, &shell, "the CLAUDE.md save", |_, p| {
        let p = p?;
        let f = p.claude_md.active_file()?;
        (f.exists && !p.claude_md.loading && !p.claude_md.dirty).then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
        "# Memory test\n\nBe brief.\n"
    );
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert!(p.claude_md.total_chars() > 0.0);
    assert!(cx.debug_bounds("claudemd-dot-project-exists").is_some());

    // ── auto-memory: create, edit, delete
    click(cx, "auto-add");
    // The type select (U37): open it, pick.
    click(cx, "auto-create-type");
    click(cx, "auto-create-type-project");
    type_into(cx, &shell, Slot::AutoName, "Release plan");
    type_into(cx, &shell, Slot::AutoDescription, "2.4 ships on the 12th");
    type_into(cx, &shell, Slot::AutoBody, "Freeze on the 10th.\n");
    click(cx, "auto-create-submit");
    let p = wait(cx, &shell, "the new memory", |_, p| {
        let p = p?;
        (p.auto.create.is_none()
            && names(p, Section::Auto).contains(&"project_release_plan.md".to_owned())
            && p.auto.edit.is_some())
        .then(|| p.clone())
    });
    let mem_file = Path::new(&auto_dir).join("project_release_plan.md");
    let on_disk = std::fs::read_to_string(&mem_file).unwrap();
    assert!(
        on_disk.starts_with(
            "---\nname: Release plan\ndescription: 2.4 ships on the 12th\ntype: project\nmodified: "
        ),
        "{on_disk}"
    );
    assert!(
        on_disk.ends_with("---\n\nFreeze on the 10th.\n"),
        "{on_disk}"
    );
    let index = std::fs::read_to_string(Path::new(&auto_dir).join("MEMORY.md")).unwrap();
    assert!(index.contains("project_release_plan.md"), "{index}");
    assert!(names(&p, Section::Auto).contains(&"MEMORY.md".to_owned()));
    let e = p.auto.edit.clone().unwrap();
    assert_eq!(e.type_, MemoryType::Project);
    assert_eq!(e.description, "2.4 ships on the 12th");
    assert_eq!(e.body, "Freeze on the 10th.\n");
    assert!(cx.debug_bounds("memory-modified").is_some());

    click(cx, "auto-edit-type");
    click(cx, "auto-edit-type-reference");
    type_into(cx, &shell, Slot::AutoEditBody, "Freeze on the 11th.\n");
    click(cx, "auto-edit-save");
    wait(cx, &shell, "the memory save", |_, p| {
        let e = p?.auto.edit.as_ref()?;
        (e.type_ == MemoryType::Reference && !e.dirty(Section::Auto)).then_some(())
    });
    let on_disk = std::fs::read_to_string(&mem_file).unwrap();
    assert!(on_disk.contains("\ntype: reference\n"), "{on_disk}");
    assert!(on_disk.ends_with("Freeze on the 11th.\n"), "{on_disk}");

    // The index opens as plain text.
    click(cx, "auto-row-MEMORY.md");
    wait(cx, &shell, "the index", |cx, p| {
        (p?.auto.content.is_some() && cx.debug_bounds("auto-index").is_some()).then_some(())
    });

    click(cx, "auto-row-project_release_plan.md");
    wait(cx, &shell, "the memory form", |_, p| {
        p?.auto.edit.as_ref().map(|_| ())
    });
    click(cx, "auto-edit-delete");
    assert!(cx.debug_bounds("memory-confirm").is_some());
    click(cx, "memory-confirm-ok");
    wait(cx, &shell, "the memory removal", |cx, p| {
        let p = p?;
        (p.auto.active.is_none()
            && !p.auto.loading
            && !names(p, Section::Auto).contains(&"project_release_plan.md".to_owned())
            && cx.debug_bounds("auto-pick").is_some())
        .then_some(())
    });
    assert!(!mem_file.exists());

    // ── a project rule: create (Enter submits), edit, delete
    let rules_dir = root.join(".claude").join("rules");
    click(cx, "rules-add");
    type_into(cx, &shell, Slot::RulesFilename, "style.md");
    type_into(cx, &shell, Slot::RulesBody, "Two-space indent.\n");
    click(cx, "rules-create-submit");
    wait(cx, &shell, "the new rule", |_, p| {
        let p = p?;
        (names(p, Section::Rules) == ["style.md"] && p.rules.edit.is_some()).then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(rules_dir.join("style.md")).unwrap(),
        "Two-space indent.\n"
    );
    type_into(cx, &shell, Slot::RulesEditBody, "Four-space indent.\n");
    click(cx, "rules-edit-save");
    wait(cx, &shell, "the rule save", |_, p| {
        let e = p?.rules.edit.as_ref()?;
        (e.raw == "Four-space indent.\n" && !e.dirty(Section::Rules)).then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(rules_dir.join("style.md")).unwrap(),
        "Four-space indent.\n"
    );
    // The same name again: the route's 409 in the form.
    click(cx, "rules-add");
    type_into(cx, &shell, Slot::RulesFilename, "style.md");
    click(cx, "rules-create-submit");
    wait(cx, &shell, "the refused rule", |_, p| {
        let c = p?.rules.create.as_ref()?;
        (c.error.as_deref() == Some("409: file already exists")).then_some(())
    });
    click(cx, "rules-create-cancel");
    click(cx, "rules-edit-delete");
    click(cx, "memory-confirm-ok");
    wait(cx, &shell, "the rule removal", |_, p| {
        let p = p?;
        (names(p, Section::Rules).is_empty() && p.rules.active.is_none() && !p.rules.loading)
            .then_some(())
    });
    assert!(!rules_dir.join("style.md").exists());

    // ── the account side: the user's CLAUDE.md
    click(cx, "memory-scope-account");
    wait(cx, &shell, "the account side", |cx, p| {
        let p = p?;
        (p.claude_md.active == Scope::User
            && !p.claude_md.loading
            && !p.rules.loading
            && cx.debug_bounds("auto-account-note").is_some())
        .then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.rules.kind, Kind::Rules(RuleScope::User));
    assert_eq!(
        p.rules.dir.as_deref(),
        Some(home.join(".claude").join("rules").to_str().unwrap())
    );
    type_into(cx, &shell, Slot::ClaudeMd, "Account wide.\n");
    click(cx, "claudemd-save");
    wait(cx, &shell, "the user save", |_, p| {
        let p = p?;
        (p.claude_md.active_file()?.exists && !p.claude_md.dirty && !p.claude_md.loading)
            .then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(home.join(".claude").join("CLAUDE.md")).unwrap(),
        "Account wide.\n"
    );
    click(cx, "memory-scope-workspace");

    // ── a read-only CLAUDE.md: the notice, then the route's error
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let local = root.join("CLAUDE.local.md");
        std::fs::write(&local, "local\n").unwrap();
        std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o444)).unwrap();
        // Remount over the new files (the page reads on mount).
        shell.update(cx, |s, cx| {
            s.navigate(Route::page(&ws.id, WorkspacePage::Skills), cx)
        });
        settle(cx);
        shell.update(cx, |s, cx| {
            s.navigate(Route::page(&ws.id, WorkspacePage::Memory), cx)
        });
        wait(cx, &shell, "the remount", |_, p| {
            let p = p?;
            (!p.claude_md.loading && p.claude_md.file(Scope::Local)?.exists).then_some(())
        });
        click(cx, "claudemd-tab-local");
        assert!(cx.debug_bounds("claudemd-readonly-notice").is_some());
        let p = wait(cx, &shell, "the page", |_, p| p.cloned());
        assert_eq!(
            p.claude_md.read_only_notice(),
            Some(types::MEMORY_READONLY_NOTICE)
        );
        type_into(cx, &shell, Slot::ClaudeMd, "changed\n");
        click(cx, "claudemd-save");
        let err = wait(cx, &shell, "the refused save", |_, p| {
            p?.claude_md.save_error.clone()
        });
        assert_eq!(
            err,
            format!(
                "Couldn't save {}: EACCES (permission denied)",
                local.display()
            )
        );
        assert!(cx.debug_bounds("claudemd-save-error").is_some());
        let p = wait(cx, &shell, "the page", |_, p| p.cloned());
        assert!(p.claude_md.dirty);
        assert_eq!(p.claude_md.draft, "changed\n");
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "local\n");
        std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    // ── the routes' refusals, as the page reads them
    let rt = w.backend.handle();
    let cwd = ws.root_path.as_str();
    assert_eq!(
        rt.block_on(memory.list(Kind::Auto, "/not/a/workspace")),
        Err("HTTP 400".into())
    );
    assert_eq!(
        rt.block_on(memory.claude_md("/not/a/workspace")),
        Err("HTTP 400".into())
    );
    assert_eq!(
        rt.block_on(memory.save_claude_md(Scope::Project, "/not/a/workspace", "x")),
        Reply::Failed {
            status: 400,
            error: "unknown cwd".into()
        }
    );
    assert_eq!(
        rt.block_on(memory.read(Kind::Auto, cwd, "missing.md")),
        None
    );
    assert_eq!(
        rt.block_on(memory.create(
            Kind::Auto,
            cwd,
            &NewFile::Memory {
                filename: "../x.md".into(),
                type_: MemoryType::User,
                name: "n".into(),
                description: "d".into(),
                body: String::new(),
            }
        )),
        Reply::Failed {
            status: 400,
            error: "invalid filename".into()
        }
    );
    assert_eq!(
        rt.block_on(memory.update(
            Kind::Auto,
            cwd,
            "missing.md",
            &Patch::Memory {
                type_: None,
                description: Some("d".into()),
                body: None,
                expected_modified_ms: None,
            }
        )),
        Reply::Failed {
            status: 404,
            error: "not found".into()
        }
    );
    assert_eq!(
        rt.block_on(memory.update(
            Kind::Rules(RuleScope::Project),
            cwd,
            "missing.md",
            &Patch::Rule { body: "x".into() }
        )),
        Reply::Failed {
            status: 404,
            error: "not found".into()
        }
    );
    assert_eq!(
        rt.block_on(memory.delete(Kind::Rules(RuleScope::User), cwd, "missing.md")),
        Reply::Failed {
            status: 404,
            error: "not found".into()
        }
    );
    assert_eq!(
        rt.block_on(memory.list(Kind::Rules(RuleScope::Project), "/not/a/workspace")),
        Err("HTTP 400".into())
    );

    w.shutdown();
}
