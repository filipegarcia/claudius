//! The Skills page (U13c) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a fresh
//! workspace lists no skills, "New skill" on the project scope writes the
//! template into `<root>/.claude/skills/<name>/SKILL.md` and opens it, an
//! edit saves back to the file, Delete and its confirm remove the folder,
//! and the routes' refusals reach the page as the TS reads them. macOS
//! (the CoreText text system). One test: one world per process.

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
use claudius_skills::data::Reply;
use claudius_skills::page::SkillsPage;
use claudius_skills::types::{SkillScope, template_for};
use claudius_skills::{SkillsData, TransportSkillsData};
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

/// Settles until `f` answers over the shell's Skills page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&SkillsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).skills_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn names(p: &SkillsPage, scope: SkillScope) -> Vec<String> {
    p.scopes
        .iter()
        .filter(|s| s.scope == scope)
        .flat_map(|s| s.files.iter().map(|f| f.name.clone()))
        .collect()
}

#[test]
fn the_skills_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Skills"]);
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let skill_dir = root.join(".claude").join("skills").join("deploy-notes");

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
    // As main.rs does: the live Skills data over the engine's transport.
    let skills = Arc::new(TransportSkillsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let skills_data: Arc<dyn SkillsData> = skills.clone();
    shell.update(cx, |s, cx| s.set_skills_data(skills_data, cx));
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
        s.navigate(Route::page(&ws.id, WorkspacePage::Skills), cx)
    });

    // ── a fresh workspace: no project skills
    wait(cx, &shell, "the first list", |cx, p| {
        let p = p?;
        (!p.loading && cx.debug_bounds("skills-empty-project").is_some()).then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.cwd(), ws.root_path);
    assert_eq!(p.error, None);
    assert!(names(&p, SkillScope::Project).is_empty());
    assert!(cx.debug_bounds("skills-pick").is_some());

    // ── New skill on the project scope: the template on disk, opened
    click(cx, "skills-new-project");
    assert!(cx.debug_bounds("skills-prompt").is_some());
    let screen = cx.read(|cx| shell.read(cx).skills_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill_prompt("deploy-notes", window, cx)));
    settle(cx);
    click(cx, "skills-prompt-ok");
    wait(cx, &shell, "the new skill", |_, p| {
        let p = p?;
        (names(p, SkillScope::Project) == ["deploy-notes"]
            && p.editor.as_ref().is_some_and(|e| e.name == "deploy-notes"))
        .then_some(())
    });
    let on_disk = std::fs::read_to_string(skill_dir.join("SKILL.md")).unwrap();
    assert_eq!(on_disk, template_for("deploy-notes"));
    assert!(cx.debug_bounds("skill-row-project-deploy-notes").is_some());
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    let f = p.active_file().unwrap();
    assert_eq!(f.raw, on_disk);
    assert_eq!(f.frontmatter["name"], "deploy-notes");
    assert!(!f.not_offered);
    assert!(
        f.path.ends_with(".claude/skills/deploy-notes/SKILL.md"),
        "{}",
        f.path
    );

    // ── edit and save: the file follows
    let edited = template_for("deploy-notes").replace("# My skill", "# Deploy notes");
    cx.update(|window, cx| screen.update(cx, |s, cx| s.edit(&edited, window, cx)));
    settle(cx);
    click(cx, "skill-save-button");
    wait(cx, &shell, "the save", |_, p| {
        let p = p?;
        let e = p.editor.as_ref()?;
        (!e.saving && !e.dirty).then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(skill_dir.join("SKILL.md")).unwrap(),
        edited
    );

    // ── delete: confirm, then the folder is gone
    click(cx, "skill-delete-button");
    assert!(cx.debug_bounds("skills-confirm").is_some());
    click(cx, "skills-confirm-ok");
    wait(cx, &shell, "the removal", |cx, p| {
        let p = p?;
        (!p.loading
            && names(p, SkillScope::Project).is_empty()
            && p.editor.is_none()
            && cx.debug_bounds("skills-empty-project").is_some())
        .then_some(())
    });
    assert!(!skill_dir.exists());
    assert!(root.join(".claude").join("skills").exists());

    // ── the routes' refusals, as the page reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(skills.list("/not/a/workspace")),
        Err("HTTP 400".into())
    );
    assert_eq!(
        rt.block_on(skills.put(SkillScope::Project, &ws.root_path, "..", "x")),
        Reply::Failed("invalid skill name".into())
    );
    assert_eq!(
        rt.block_on(skills.put(SkillScope::Project, "/not/a/workspace", "x", "x")),
        Reply::Failed("unknown cwd".into())
    );
    assert_eq!(
        rt.block_on(skills.delete(SkillScope::Project, &ws.root_path, "missing")),
        Reply::Failed("not found".into())
    );
    // A new name the engine won't offer is refused with the visualized name.
    assert_eq!(
        rt.block_on(skills.put(SkillScope::Project, &ws.root_path, "deploy\u{3164}", "x")),
        Reply::Failed(
            "deploy\u{2039}U+3164\u{203A} is not offered: a name may not hold hidden, direction-changing or blank-like characters, < or >, or be over 256 characters".into()
        )
    );
    assert!(
        !root
            .join(".claude")
            .join("skills")
            .join("deploy\u{3164}")
            .exists()
    );

    w.shutdown();
}
