//! The Skills page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the read on mount, the list and its badges, the empty and
//! error states, "loading…", the search, the scope toggle, create with a
//! refused name (the TS alert) and with a good one, save (the PUT it sends,
//! "Saving…"), delete (its confirm and the DELETE), the Chat link, and the
//! header and its scope toggle on the TS's lines (U13c3). macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_skills::RouteInfo;
use claudius_skills::SkillsData;
use claudius_skills::data::Reply;
use claudius_skills::fixture::{
    Call, DEMO_CWD, DEMO_WORKSPACE, FixtureSkillsData, Gate, demo_route, skill,
};
use claudius_skills::page::{Dialog, SkillsPage};
use claudius_skills::types::{IaScope, SkillScope, template_for};
use claudius_skills::view::{SkillsEvent, SkillsScreen};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    screen: Entity<SkillsScreen>,
    data: FixtureSkillsData,
    events: Arc<Mutex<Vec<SkillsEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn open(app: &mut TestAppContext, data: FixtureSkillsData) -> Ui {
    let skills: Arc<dyn SkillsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| SkillsScreen::new(skills, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &SkillsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&SkillsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn sync(&mut self, route: Option<RouteInfo>) {
        self.screen(|s, _, cx| s.sync(route, ThemeName::Dark, cx));
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut SkillsScreen, &mut gpui::Window, &mut gpui::Context<SkillsScreen>),
    ) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn rows(&mut self) -> Vec<String> {
        self.page(|p| {
            p.visible_scopes()
                .iter()
                .flat_map(|s| p.shown(s))
                .map(|f| f.name.clone())
                .collect()
        })
    }
}

#[test]
fn mounting_reads_the_list_of_the_workspace() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    assert_eq!(
        ui.data.calls(),
        vec![Call::List {
            cwd: DEMO_CWD.into()
        }]
    );
    ui.page(|p| {
        assert!(!p.loading);
        assert_eq!(p.error, None);
    });
    assert!(ui.drawn("skills-header"));
    assert!(!ui.drawn("skills-loading"));
    assert!(!ui.drawn("skills-error"));
}

#[test]
fn the_list_shows_the_project_scope_with_its_names_badges_and_tools() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    assert_eq!(
        ui.rows(),
        ["db-migration", "deploy\u{3164}", "release-notes", "triage"]
    );
    assert_eq!(ui.page(|p| p.total_files()), 4);
    for k in [
        "skill-row-project-db-migration",
        "skill-row-project-release-notes",
        "skill-row-project-triage",
        "skill-row-project-deploy\u{3164}",
        // The SKILL.md name differing from the folder.
        "skill-md-name-project-db-migration",
        // The engine refuses the folder name: the badge, no alias.
        "skill-row-not-offered-project-deploy\u{3164}",
        // The ` triage ` name is ignored.
        "skill-md-name-ignored-project-triage",
        // Seven tools: five chips and "+2".
        "skill-row-more-tools-project-db-migration",
        "skills-scope-count-project",
        "skills-new-project",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    assert!(!ui.drawn("skill-md-name-project-deploy\u{3164}"));
    assert!(!ui.drawn("skill-md-name-project-release-notes"));
    assert!(!ui.drawn("skill-row-user-pdf"));
    // The first skill is open in the editor.
    ui.page(|p| {
        let e = p.editor.as_ref().unwrap();
        assert_eq!(e.name, "db-migration");
        assert!(!e.dirty);
    });
    assert!(ui.drawn("skill-editor"));
    assert!(ui.drawn("skill-editor-md-name"));
    assert!(ui.drawn("skill-delete-button"));
    assert!(ui.drawn("skill-save-button"));
    assert!(!ui.drawn("skills-pick"));
}

#[test]
fn a_not_offered_skill_opens_with_its_badge_in_the_editor() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skill-row-project-deploy\u{3164}");
    assert!(ui.drawn("skill-editor-not-offered"));
    assert!(!ui.drawn("skill-editor-md-name"));
    ui.click("skill-row-project-triage");
    assert!(ui.drawn("skill-editor-md-name-ignored"));
    assert!(!ui.drawn("skill-editor-not-offered"));
}

#[test]
fn the_account_side_shows_the_user_scope_and_re_reads() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-scope-account");
    assert_eq!(ui.data.calls().len(), 2);
    assert_eq!(ui.rows(), ["commit-draft", "pdf"]);
    assert!(ui.drawn("skill-row-user-pdf"));
    assert!(!ui.drawn("skill-row-project-triage"));
    // The opened project skill stays open.
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().name.clone()),
        "db-migration"
    );
    ui.click("skills-scope-workspace");
    assert_eq!(ui.data.calls().len(), 3);
}

#[test]
fn an_empty_workspace_says_no_skills_here_and_pick_a_skill() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::empty());
    assert!(ui.drawn("skills-empty-project"));
    assert!(ui.drawn("skills-pick"));
    assert!(!ui.drawn("skill-editor"));
    assert_eq!(
        ui.page(|p| (p.total_files(), p.empty_line())),
        (0, "No skills here.")
    );
}

#[test]
fn a_failed_read_shows_its_error_in_the_header() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.fail_list(Some("HTTP 400"));
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("skills-error"));
    assert_eq!(ui.page(|p| p.error.clone()), Some("HTTP 400".into()));
    assert!(ui.drawn("skills-pick"));
    // Refresh clears it once the read answers.
    data.fail_list(None);
    ui.click("skills-refresh");
    assert!(!ui.drawn("skills-error"));
    assert_eq!(ui.rows().len(), 4);
}

#[test]
fn loading_shows_until_the_read_answers() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("skills-loading"));
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("skills-loading"));
}

#[test]
fn the_search_filters_rows_and_says_no_skills_match() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.screen(|s, w, cx| s.search("  SQLITE ", w, cx));
    assert_eq!(ui.rows(), ["db-migration"]);
    // The count stays the scope's.
    assert_eq!(ui.page(|p| p.total_files()), 4);
    assert!(ui.drawn("skills-search-clear"));
    // A tool name matches too.
    ui.screen(|s, w, cx| s.search("webfetch", w, cx));
    assert_eq!(ui.rows(), ["db-migration"]);
    // The SKILL.md name.
    ui.screen(|s, w, cx| s.search("schema-change", w, cx));
    assert_eq!(ui.rows(), ["db-migration"]);
    ui.screen(|s, w, cx| s.search("nothing-like-it", w, cx));
    assert!(ui.rows().is_empty());
    assert!(ui.drawn("skills-empty-project"));
    assert_eq!(ui.page(|p| p.empty_line()), "No skills match.");
    ui.click("skills-search-clear");
    assert_eq!(ui.rows().len(), 4);
    assert!(!ui.drawn("skills-search-clear"));
}

#[test]
fn create_with_an_invalid_name_shows_the_ts_alert() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-new-project");
    assert!(ui.drawn("skills-prompt"));
    assert!(ui.drawn("skills-prompt-input"));
    ui.screen(|s, w, cx| s.fill_prompt("my skill", w, cx));
    ui.click("skills-prompt-ok");
    assert!(!ui.drawn("skills-prompt"));
    assert!(ui.drawn("skills-alert"));
    assert_eq!(
        ui.page(|p| p.dialog.clone()),
        Some(Dialog::Alert {
            message: "Name must be alphanumeric, dots, dashes, underscores.".into()
        })
    );
    assert!(
        !ui.data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Put { .. })),
        "nothing was sent"
    );
    ui.click("skills-alert-ok");
    assert!(!ui.drawn("skills-alert"));
}

#[test]
fn create_cancelled_sends_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-new-project");
    ui.click("skills-prompt-cancel");
    assert!(!ui.drawn("skills-prompt"));
    assert_eq!(ui.data.calls().len(), 1);
}

#[test]
fn create_writes_the_template_then_opens_the_new_skill() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-new-project");
    // The default answer is `my-skill`.
    ui.click("skills-prompt-ok");
    assert_eq!(
        ui.data.calls()[1],
        Call::Put {
            scope: SkillScope::Project,
            cwd: DEMO_CWD.into(),
            name: "my-skill".into(),
            raw: template_for("my-skill"),
        }
    );
    assert_eq!(
        ui.data.calls()[2],
        Call::List {
            cwd: DEMO_CWD.into()
        }
    );
    assert!(ui.drawn("skill-row-project-my-skill"));
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().name.clone()),
        "my-skill"
    );
}

#[test]
fn a_refused_create_shows_create_failed() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.set_put_reply(Some(Reply::Failed("invalid skill name".into())));
    let mut ui = open(&mut app, data);
    ui.click("skills-new-project");
    ui.screen(|s, w, cx| s.fill_prompt("..", w, cx));
    ui.click("skills-prompt-ok");
    assert_eq!(
        ui.page(|p| p.error.clone()),
        Some("create failed: invalid skill name".into())
    );
    assert!(ui.drawn("skills-error"));
}

#[test]
fn save_sends_the_put_with_the_draft_and_ends_clean() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("skill-row-project-release-notes");
    // Not dirty: Save does nothing.
    ui.click("skill-save-button");
    assert_eq!(ui.data.calls().len(), 1);
    let raw = "---\nname: release-notes\ndescription: Edited.\n---\n\n# Notes\n";
    ui.screen(|s, w, cx| s.edit(raw, w, cx));
    assert!(ui.page(|p| p.can_save()));
    data.hold(Gate::Put);
    ui.click("skill-save-button");
    assert_eq!(
        ui.data.calls()[1],
        Call::Put {
            scope: SkillScope::Project,
            cwd: DEMO_CWD.into(),
            name: "release-notes".into(),
            raw: raw.into(),
        }
    );
    assert!(ui.page(|p| p.editor.as_ref().unwrap().saving));
    data.release(Gate::Put);
    ui.settle();
    assert_eq!(
        ui.data.calls()[2],
        Call::List {
            cwd: DEMO_CWD.into()
        }
    );
    ui.page(|p| {
        let e = p.editor.as_ref().unwrap();
        assert!(!e.saving && !e.dirty);
        assert_eq!(e.draft, raw);
        assert_eq!(p.active_file().unwrap().raw, raw);
    });
}

#[test]
fn a_refused_save_shows_save_failed() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.set_put_reply(Some(Reply::Failed("raw content required".into())));
    let mut ui = open(&mut app, data);
    ui.screen(|s, w, cx| s.edit("x", w, cx));
    ui.click("skill-save-button");
    assert_eq!(
        ui.page(|p| p.error.clone()),
        Some("save failed: raw content required".into())
    );
    assert!(ui.page(|p| p.can_save()));
}

#[test]
fn delete_confirms_then_sends_the_delete_and_closes_the_skill() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("skill-row-project-triage");
    ui.click("skill-delete-button");
    assert!(ui.drawn("skills-confirm"));
    ui.click("skills-confirm-cancel");
    assert!(!ui.drawn("skills-confirm"));
    assert_eq!(ui.data.calls().len(), 1);
    ui.click("skill-delete-button");
    ui.click("skills-confirm-ok");
    assert_eq!(
        ui.data.calls()[1],
        Call::Delete {
            scope: SkillScope::Project,
            cwd: DEMO_CWD.into(),
            name: "triage".into(),
        }
    );
    assert_eq!(
        ui.data.calls()[2],
        Call::List {
            cwd: DEMO_CWD.into()
        }
    );
    assert!(!ui.drawn("skill-row-project-triage"));
    // The re-read opened the first skill again.
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().name.clone()),
        "db-migration"
    );
    assert!(!data.files().iter().any(|f| f.name == "triage"));
}

#[test]
fn a_refused_delete_shows_delete_failed() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.set_delete_reply(Some(Reply::Failed("invalid skill name".into())));
    let mut ui = open(&mut app, data);
    ui.click("skill-delete-button");
    ui.click("skills-confirm-ok");
    assert_eq!(
        ui.page(|p| p.error.clone()),
        Some("delete failed: invalid skill name".into())
    );
    assert!(ui.drawn("skill-editor"));
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-chat-link");
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        vec![SkillsEvent::Navigate("/".into())]
    );
}

#[test]
fn the_same_workspace_again_keeps_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skill-row-project-triage");
    ui.sync(Some(demo_route()));
    assert_eq!(ui.data.calls().len(), 1);
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().name.clone()),
        "triage"
    );
}

#[test]
fn a_reply_to_an_earlier_workspace_is_dropped() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    ui.sync(Some(RouteInfo {
        workspace: OTHER_WORKSPACE.into(),
        cwd: OTHER_CWD.into(),
    }));
    data.fail_list_in(DEMO_CWD, "HTTP 400");
    data.release(Gate::List);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.error, None);
        assert!(!p.loading);
    });
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.sync(None);
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("skills-header"));
    ui.sync(Some(demo_route()));
    assert_eq!(ui.data.calls().len(), 2);
    assert!(ui.drawn("skills-header"));
}

/// Another workspace, over another root.
const OTHER_WORKSPACE: &str = "wks_7b41e05c92aa";
const OTHER_CWD: &str = "/Users/demo/src/other";
/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";

/// The demo workspace over `cwd` (its root moved by another client).
fn moved_route(cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: cwd.into(),
    }
}

/// The reads the page sent.
fn lists(data: &FixtureSkillsData) -> Vec<String> {
    data.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::List { cwd } => Some(cwd),
            _ => None,
        })
        .collect()
}

/// Another workspace over the same root is a new page, as its document is
/// in the TS (`select`, useWorkspaces.ts:157-181; `createWorkspace` lets
/// two workspaces share a root, workspaces-store.ts:385-413): the scope
/// toggle, the search and the open skill start over, and it reads again. A
/// draft is kept for its own workspace. The same workspace's frames keep it (U21p6i4).
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let mut ui = open(&mut app, data.clone());
    let twin = || RouteInfo {
        workspace: TWIN_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    };
    let state = |ui: &mut Ui| {
        ui.page(|p| {
            (
                p.ia_scope,
                p.query.clone(),
                p.editor.as_ref().map(|e| (e.name.clone(), e.dirty)),
            )
        })
    };
    let first = ui.page(|p| p.active.clone());
    ui.click("skill-row-project-triage");
    ui.screen(|s, w, cx| s.edit("mine", w, cx));
    ui.screen(|s, w, cx| s.search("i", w, cx));
    let mine = state(&mut ui);
    assert_eq!(mine.2, Some(("triage".into(), true)));
    ui.sync(Some(demo_route()));
    assert_eq!(state(&mut ui), mine);
    assert_eq!(lists(&data).len(), 1);

    // The twin's page: a new one, over the same root, on its first skill.
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    assert_eq!(ui.page(|p| p.active.clone()), first);
    let fresh = state(&mut ui);
    assert_eq!((fresh.0, fresh.1.as_str()), (IaScope::Workspace, ""));
    assert!(!fresh.2.as_ref().unwrap().1);
    assert!(!ui.drawn("skills-search-clear"));
    assert_eq!(lists(&data).len(), 2);

    // Back on claudius's: its unsaved text is still there (GF375), and the
    // list is read again. The twin's page had none: a new one again.
    ui.sync(Some(demo_route()));
    assert_eq!(state(&mut ui).2, mine.2);
    assert_eq!(lists(&data).len(), 3);
    ui.sync(Some(twin()));
    assert_eq!(state(&mut ui), fresh);
}

/// The same workspace over a new root keeps the page, as the TS's stays
/// mounted once `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136),
/// and runs its `[cwd]` effects again (U21p6i4): the selection and the
/// error cleared (page.tsx:91-99, the editor with them) and the read for
/// the new root (page.tsx:101-137), which selects its first skill. The
/// scope toggle and the search stay.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("skills-scope-account");
    ui.click("skill-row-user-pdf");
    ui.screen(|s, w, cx| s.edit("mine", w, cx));
    ui.screen(|s, w, cx| s.search("p", w, cx));
    data.set_delete_reply(Some(Reply::Failed("busy".into())));
    ui.click("skill-delete-button");
    ui.click("skills-confirm-ok");
    ui.page(|p| assert_eq!(p.error.as_deref(), Some("delete failed: busy")));
    data.clear_calls();

    // The same root again: nothing.
    ui.sync(Some(demo_route()));
    assert_eq!(data.calls(), []);

    ui.sync(Some(moved_route(OTHER_CWD)));
    assert_eq!(lists(&data), [OTHER_CWD]);
    assert_eq!(data.calls().len(), 1);
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        // Kept.
        assert_eq!(p.ia_scope, IaScope::Account);
        assert_eq!(p.query, "p");
        // Cleared, then the new root's first skill on the shown side.
        assert_eq!(p.error, None);
        assert!(!p.loading);
        let e = p.editor.as_ref().expect("the first skill's editor");
        assert_eq!((e.name.as_str(), e.dirty), ("commit-draft", false));
    });
    assert!(ui.drawn("skills-search-clear"));

    // Its frames keep it.
    ui.sync(Some(moved_route(OTHER_CWD)));
    assert_eq!(data.calls().len(), 1);
}

/// A read sent over the root the page has left is dropped when it lands
/// late (U21p6i4): the TS's `refresh` has no abort (page.tsx:101-128), so
/// its reply would show the old root's skills, or its error.
#[test]
fn a_read_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    ui.sync(Some(moved_route(OTHER_CWD)));
    data.fail_list_in(DEMO_CWD, "HTTP 400");
    data.release(Gate::List);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.error, None);
        assert!(!p.loading);
        assert!(p.editor.is_some());
    });
    assert!(!ui.drawn("skills-error"));
}

/// In the shell's narrowest window (800 px less the 56 px nav rail, U36)
/// the editor's header keeps Delete and Save in the row: the scope label
/// wraps instead (it has no `shrink-0`, page.tsx:432).
#[test]
fn a_narrow_editor_header_keeps_its_buttons() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.cx.simulate_resize(size(px(744.), px(544.)));
    ui.settle();
    let head = ui.cx.debug_bounds("skill-editor-header").unwrap();
    for button in ["skill-delete-button", "skill-save-button"] {
        let b = ui.cx.debug_bounds(button).unwrap();
        assert!(
            b.right() <= head.right(),
            "{button} ends at {:?}, past the header's {:?}",
            b.right(),
            head.right()
        );
    }
    let scope = ui.cx.debug_bounds("skill-editor-scope").unwrap();
    assert!(scope.size.width > px(0.));
    assert!(scope.right() <= head.right());
}

// U35: the shared dialog's keys on the page itself.

#[test]
fn the_create_prompt_takes_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skills-new-project");
    // Escape is Cancel (`prompt()` returns null): nothing is sent.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("skills-prompt"));
    assert_eq!(ui.data.calls().len(), 1);
    // `my-skill` starts selected: typing replaces it, Enter is OK.
    ui.click("skills-new-project");
    ui.cx.simulate_input("notes");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert!(!ui.drawn("skills-prompt"));
    assert_eq!(
        ui.data.calls()[1],
        Call::Put {
            scope: SkillScope::Project,
            cwd: DEMO_CWD.into(),
            name: "notes".into(),
            raw: template_for("notes"),
        }
    );
}

#[test]
fn the_delete_confirm_takes_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.click("skill-row-project-triage");
    ui.click("skill-delete-button");
    assert!(ui.drawn("skills-confirm"));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.drawn("skills-confirm"));
    assert!(ui.page(|p| p.dialog.is_none()));
    assert_eq!(ui.data.calls().len(), 1);
    ui.click("skill-delete-button");
    // Tab to Cancel, then Enter: OK all the same, as on macOS.
    ui.cx.simulate_keystrokes("tab enter");
    ui.settle();
    assert!(!ui.drawn("skills-confirm"));
    assert_eq!(
        ui.data.calls()[1],
        Call::Delete {
            scope: SkillScope::Project,
            cwd: DEMO_CWD.into(),
            name: "triage".into(),
        }
    );
}

// ---- U13c3: the header and its ScopeToggle on the TS's lines ----------------

/// Where GPUI's 2x edge snap puts an absolute `y` (gpui-pre `taffy.rs`:
/// each box's edges are rounded to device pixels, midpoints toward zero).
fn snap(y: f32) -> f32 {
    let d = y * 2.;
    let r = if d.fract() == 0.5 {
        d.trunc()
    } else {
        d.round()
    };
    r / 2.
}

/// The header's boxes against Chromium's; each miss is a line in `wrong`.
struct Boxes<'a> {
    ui: &'a mut Ui,
    wrong: Vec<String>,
}

impl Boxes<'_> {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.ui
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// `selector`'s top below `parent`'s and its height: Chromium's
    /// (fractional, a line or a box centered in the header) where GPUI's
    /// 2x snap puts its edges.
    fn at(&mut self, selector: &str, parent: &str, top: f32, height: f32) {
        let (b, p) = (self.bounds(selector), self.bounds(parent));
        let p_top = f32::from(p.top());
        let (y0, y1) = (snap(p_top + top), snap(p_top + top + height));
        let want = (y0 - p_top, y1 - y0);
        let got = (f32::from(b.top() - p.top()), f32::from(b.size.height));
        if got != want {
            self.wrong.push(format!(
                "{selector} in {parent}: top {}, h {}; want top {}, h {} (Chromium {top}, {height})",
                got.0, got.1, want.0, want.1
            ));
        }
    }

    /// `selector`'s left edge `gap` px right of `prev`'s right edge.
    fn after(&mut self, selector: &str, prev: &str, gap: f32) {
        let got = f32::from(self.bounds(selector).left() - self.bounds(prev).right());
        if got != gap {
            self.wrong
                .push(format!("{selector} after {prev}: {got}; want {gap}"));
        }
    }

    /// `selector`'s left edge `left` px right of `parent`'s.
    fn left(&mut self, selector: &str, parent: &str, left: f32) {
        let got = f32::from(self.bounds(selector).left() - self.bounds(parent).left());
        if got != left {
            self.wrong
                .push(format!("{selector} in {parent}: left {got}; want {left}"));
        }
    }

    /// `selector`'s right edge `right` px left of `parent`'s.
    fn right(&mut self, selector: &str, parent: &str, right: f32) {
        let got = f32::from(self.bounds(parent).right() - self.bounds(selector).right());
        if got != right {
            self.wrong
                .push(format!("{selector} in {parent}: right {got}; want {right}"));
        }
    }

    /// `selector`'s width, at most 1 px over Chromium's (a text's box:
    /// CoreText's shaping, rounded up to the device pixel and snapped).
    fn width(&mut self, selector: &str, width: f32) {
        let got = f32::from(self.bounds(selector).size.width);
        if !(width..width + 1.).contains(&got) {
            self.wrong
                .push(format!("{selector}: w {got}; want {width} (+1)"));
        }
    }
}

/// U13c3: the header (page.tsx:222-261, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist; `par/cl-TOGGLE/scratch/measure/headers.out`),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:223, its icon and text `gap-1`), the `·`
///   (:226), "Skills" (:228), the count (:230), "loading…" (:231) and the
///   error (:232) are `text-xs`'s 16 px lines, 9.5 px down; the search
///   (:241, `py-1`) 26 px, 4.5 down, its clear button (:248, `h-5 w-5`) 3
///   px down it; Refresh (:257, `border px-2 py-0.5`) 22 px, 6.5 down.
/// - the ScopeToggle (:229, ScopeToggle.tsx:36, `ml-2 inline-flex
///   items-center rounded-md border p-0.5 text-[10px]`): `text-[10px]`
///   sets no line, so it keeps `text-xs`'s unitless `calc(1 / 0.75)`,
///   13.33 px at 10 px. Its radios (:49, :63, `px-2 py-0.5 font-medium`)
///   are 17.33 px, 8.83 down; the toggle 23.33 px, 5.83 down. Both where
///   GPUI's 2x snap puts Chromium's edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`); `gap-3` between the pieces, 8 px more
///   before the toggle (`ml-2`); the radios 3 px inside the toggle (its
///   border and `p-0.5`) and side by side, each its text and `px-2`; a
///   text's box +1 px at most (GPUI rounds a text's width up).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let (toggle, ws, acct) = (
        "skills-scope-toggle",
        "skills-scope-workspace",
        "skills-scope-account",
    );
    // Workspace picked, no query.
    let mut wrong = header_boxes(FixtureSkillsData::demo(), |_| {}, &[]);
    // Account picked, a query (the clear button).
    wrong.extend(header_boxes(
        FixtureSkillsData::demo(),
        |ui| {
            ui.click(acct);
            ui.screen(|s, w, cx| s.search("re", w, cx));
        },
        &[("skills-search-clear", 7.5, 20.)],
    ));
    // A failed read: its error.
    let data = FixtureSkillsData::demo();
    data.fail_list(Some("HTTP 400"));
    wrong.extend(header_boxes(data, |_| {}, &[("skills-error", 9.5, 16.)]));
    // "loading…".
    let data = FixtureSkillsData::demo();
    data.hold(Gate::List);
    wrong.extend(header_boxes(data, |_| {}, &[("skills-loading", 9.5, 16.)]));

    // Across, in the demo.
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.left("skills-chat-link", "skills-header", 16.);
    b.width("skills-chat-link", 44.031_25);
    b.width("skills-dot", 2.421_875);
    b.width("skills-title", 30.671_875);
    b.after("skills-dot", "skills-chat-link", 12.);
    // The `Sparkles` icon (14 px) between them.
    b.after("skills-title", "skills-dot", 12. + 14. + 12.);
    b.after(toggle, "skills-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.right(acct, toggle, 3.);
    b.width(ws, 68.437_5);
    b.width(acct, 55.031_25);
    b.after("skills-count", toggle, 12.);
    b.width("skills-count", 13.484_375);
    b.width("skills-refresh", 76.453_125);
    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The header's boxes on the page over `data` after `act`: every piece's
/// top and height against Chromium's, and `more`'s.
fn header_boxes(
    data: FixtureSkillsData,
    act: impl FnOnce(&mut Ui),
    more: &[(&str, f32, f32)],
) -> Vec<String> {
    let head = "skills-header";
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("skills-chat-link", 9.5, 16.),
        ("skills-dot", 9.5, 16.),
        ("skills-title", 9.5, 16.),
        ("skills-scope-toggle", 5.828_125, 23.328_125),
        ("skills-scope-workspace", 8.828_125, 17.328_125),
        ("skills-scope-account", 8.828_125, 17.328_125),
        ("skills-count", 9.5, 16.),
        ("skills-search", 4.5, 26.),
        ("skills-refresh", 6.5, 22.),
    ];
    let mut app = app();
    let mut ui = open(&mut app, data);
    act(&mut ui);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at(head, "skills-screen", 0., 36.);
    for &(sel, top, height) in lines.iter().chain(more) {
        b.at(sel, head, top, height);
    }
    b.wrong
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the search is the TS's `py-1 pl-8 pr-7 text-xs` box
/// (page.tsx:236-241): 26 px, its text 33 px in (the border and `pl-8`) on
/// a 16 px line 5 px down, not gpui-component's 32 px input with 10 px of
/// padding of its own on a 20 px line.
#[test]
fn the_search_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.assert_text_box("skills-search", 26., 33., 5., 16.);
}

/// U21p13n3: the search's icon and clear button sit where Chromium draws
/// the TS's (`rust/scripts/text-inputs-chromium.test.mjs`): the 14 px
/// `Search` `absolute left-2.5 top-1/2 -translate-y-1/2`, 10 px from the
/// box's outer edge and 6 down; the 20 px clear `absolute right-1.5
/// top-1/2 -translate-y-1/2`, 6 px from its right edge and 3 down. Both sit
/// on the box's wrapper, so not a pixel further in for this box's 1 px
/// border.
#[test]
fn the_search_icon_and_clear_button_sit_where_the_ts_s_do() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.screen(|s, w, cx| s.search("webfetch", w, cx));
    ui.settle();
    let at = |v: gpui::Pixels| f32::from(v);
    let field = ui.cx.debug_bounds("skills-search").unwrap();
    let icon = ui.cx.debug_bounds("skills-search-icon").unwrap();
    let clear = ui.cx.debug_bounds("skills-search-clear").unwrap();
    assert_eq!(
        (
            at(icon.left() - field.left()),
            at(icon.top() - field.top()),
            at(icon.size.width),
        ),
        (10., 6., 14.),
        "the icon"
    );
    assert_eq!(
        (
            at(field.right() - clear.right()),
            at(clear.top() - field.top()),
            at(clear.size.width),
            at(clear.size.height),
        ),
        (6., 3., 20., 20.),
        "the clear button"
    );
}

/// GF905: a caret blink replays the list; a change builds it anew.
#[test]
fn a_caret_blink_builds_no_row() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let front = serde_json::json!({"description": "words ".repeat(170)});
    data.set_files(
        (0..300)
            .map(|i| skill(SkillScope::Project, &format!("s{i:03}"), front.clone(), ""))
            .collect(),
    );
    let mut ui = open(&mut app, data);
    let built = claudius_a11y::rows::built;
    ui.click("skills-search");
    let before = built();
    ui.screen
        .update(&mut ui.cx, |s, cx| s.act(|_| Vec::new(), cx));
    ui.cx.run_until_parked();
    let all = built() - before;
    let before = built();
    for _ in 0..10 {
        ui.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(500));
        ui.cx.run_until_parked();
        // As the field's own draw has the page drawn.
        ui.screen.update(&mut ui.cx, |_, cx| cx.notify());
        ui.cx.run_until_parked();
    }
    eprintln!(
        "300 skills: {all} rows for a change, {} in 10 redraws",
        built() - before
    );
    assert_eq!(built() - before, 0);
    assert!(all >= 300, "{all}");
    ui.cx.simulate_keystrokes("s 2 9 9");
    ui.cx.run_until_parked();
    assert!(ui.drawn("skill-row-project-s299"));
    assert!(!ui.drawn("skill-row-project-s000"));
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.fail_list(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(&mut ui.cx, "skills-error", &["skills-refresh"]);
}

/// GF907: a long skill name wraps in its column.
#[test]
fn a_long_name_stays_in_its_row() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let name = "a-skill-with-a-very-long-name-".repeat(12);
    data.set_files(vec![
        claudius_skills::types::SkillFile::from_json(&serde_json::json!({
            "scope": "project", "name": name, "path": "/x/SKILL.md", "body": "", "raw": ""
        }))
        .unwrap(),
    ]);
    let mut ui = open(&mut app, data);
    ui.cx.simulate_resize(size(px(800.), px(900.)));
    ui.settle();
    let sel: &'static str = Box::leak(format!("skill-row-name-project-{name}").into_boxed_str());
    let drawn = ui.cx.debug_bounds(sel).expect("the name");
    assert!(drawn.right() <= px(800.), "{drawn:?}");
}
