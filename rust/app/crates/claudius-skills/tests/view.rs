//! The Skills page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the read on mount, the list and its badges, the empty and
//! error states, "loading…", the search, the scope toggle, create with a
//! refused name (the TS alert) and with a good one, save (the PUT it sends,
//! "Saving…"), delete (its confirm and the DELETE), and the Chat link.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_skills::SkillsData;
use claudius_skills::data::Reply;
use claudius_skills::fixture::{Call, DEMO_CWD, FixtureSkillsData, Gate};
use claudius_skills::page::{Dialog, SkillsPage};
use claudius_skills::types::{SkillScope, template_for};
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
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx)
        });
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
    ui.screen(|s, _, cx| s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx));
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
    ui.screen(|s, _, cx| s.sync(Some("/Users/demo/src/other".into()), ThemeName::Dark, cx));
    data.fail_list_in(DEMO_CWD, "HTTP 400");
    data.release(Gate::List);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), "/Users/demo/src/other");
        assert_eq!(p.error, None);
        assert!(!p.loading);
    });
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("skills-header"));
    ui.screen(|s, _, cx| s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx));
    assert_eq!(ui.data.calls().len(), 2);
    assert!(ui.drawn("skills-header"));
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
