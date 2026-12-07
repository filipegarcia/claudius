//! The Memory page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount and the three sections, the loading and
//! error states, the CLAUDE.md tabs, typing, Save (the PUT, "Saving…", a
//! refusal) and the read-only notices, the resolved view, the scope
//! toggle, the auto-memory and rule files (open, edit, save, create with
//! its derived filename, the rule name hint, delete and its confirm), the
//! type selects with the browser's keys, the search, and the Chat link.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_memory::MemoryData;
use claudius_memory::data::{Kind, NewFile, Patch, Reply};
use claudius_memory::fixture::{Call, DEMO_CWD, FixtureMemoryData, Gate};
use claudius_memory::page::{MemoryPage, Section};
use claudius_memory::types::{IaScope, MemoryType, RuleScope, Scope};
use claudius_memory::view::{MemoryEvent, MemoryScreen, Slot, TypeSelect};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    screen: Entity<MemoryScreen>,
    data: FixtureMemoryData,
    events: Arc<Mutex<Vec<MemoryEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureMemoryData) -> Ui {
    open_at(app, data, Some(DEMO_CWD))
}

fn open_at(app: &mut TestAppContext, data: FixtureMemoryData, cwd: Option<&str>) -> Ui {
    let memory: Arc<dyn MemoryData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| MemoryScreen::new(memory, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let cwd = cwd.map(str::to_owned);
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &MemoryEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(cwd, ThemeName::Dark, cx));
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

    fn page<T>(&mut self, f: impl FnOnce(&MemoryPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn type_into(&mut self, slot: Slot, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.type_into(slot, &text, window, cx));
        });
        self.settle();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn type_open(&mut self) -> Option<TypeSelect> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).type_open())
    }

    fn field(&mut self, slot: Slot) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).field_text(slot, cx))
    }

    fn rows(&mut self, section: Section) -> Vec<String> {
        self.page(|p| p.shown(section).iter().map(|f| f.name.clone()).collect())
    }
}

#[test]
fn mounting_reads_claude_md_and_both_lists_and_draws_the_sections() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::ClaudeMd {
                cwd: DEMO_CWD.into()
            },
            Call::List {
                kind: Kind::Auto,
                cwd: DEMO_CWD.into()
            },
            Call::List {
                kind: Kind::Rules(RuleScope::Project),
                cwd: DEMO_CWD.into()
            },
        ]
    );
    for k in [
        "memory-header",
        "memory-cwd",
        "memory-search",
        "claudemd-section",
        "claudemd-tab-project",
        "claudemd-tab-project-claude",
        "claudemd-tab-local",
        "claudemd-dot-project-exists",
        "claudemd-dot-project-claude-missing",
        "claudemd-editor",
        "claudemd-save",
        "claudemd-resolved-toggle",
        "auto-section",
        "auto-dir",
        "auto-row-MEMORY.md",
        "auto-row-user_role.md",
        "auto-pick",
        "rules-section",
        "rules-row-style.md",
        "rules-row-testing.md",
        "rules-pick",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    for k in [
        "claudemd-tab-user",
        "claudemd-loading",
        "claudemd-error",
        "claudemd-readonly-notice",
        "claudemd-save-error",
        "claudemd-agents-badge",
        "auto-loading",
        "rules-loading",
        "auto-error",
        "memory-search-clear",
        "memory-confirm",
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
    ui.page(|p| {
        assert!(p.claude_md.draft.starts_with("# Claudius"));
        assert_eq!(p.auto.files.len(), 4);
        // Newest first.
        assert_eq!(p.auto.files[0].name, "MEMORY.md");
    });
}

#[test]
fn the_loading_and_error_states() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::ClaudeMd);
    data.hold(Gate::List);
    let mut ui = open(&mut app, data);
    for k in [
        "claudemd-loading",
        "auto-loading",
        "rules-loading",
        "auto-empty",
        "rules-empty",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    assert!(!ui.drawn("claudemd-editor"));
    // The auto-memory `+` waits for the list; the rules' doesn't.
    ui.click("auto-add");
    assert!(!ui.drawn("auto-create"));
    ui.click("rules-add");
    assert!(ui.drawn("rules-create"));
    ui.data.release(Gate::ClaudeMd);
    ui.data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("claudemd-loading"));
    assert!(!ui.drawn("auto-loading"));

    let mut app = self::app();
    let data = FixtureMemoryData::demo();
    data.fail_claude_md(Some("HTTP 400"));
    data.fail_list(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("claudemd-error"));
    assert!(ui.drawn("auto-error"));
    assert!(ui.drawn("rules-error"));
    assert_eq!(
        ui.page(|p| p.claude_md.error.clone()).as_deref(),
        Some("HTTP 400")
    );
    assert_eq!(
        ui.page(|p| p.rules.error.clone()).as_deref(),
        Some("HTTP 500")
    );
    assert!(ui.drawn("claudemd-path"));
}

#[test]
fn no_workspace_never_reads() {
    let mut app = app();
    let mut ui = open_at(&mut app, FixtureMemoryData::demo(), Some(""));
    assert!(ui.data.calls().is_empty());
    assert!(ui.drawn("claudemd-loading"));
    assert!(!ui.drawn("memory-cwd"));
    // Off the route: unmounted.
    let mut ui2 = open_at(&mut app, FixtureMemoryData::demo(), None);
    assert!(!ui2.drawn("memory-header"));
    assert!(ui2.drawn("memory-screen"));
}

#[test]
fn typing_saving_and_the_tabs() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::Save);
    let mut ui = open(&mut app, data);
    // Typing into the editor marks it dirty.
    ui.click("claudemd-editor");
    ui.cx.simulate_input("X");
    ui.settle();
    ui.page(|p| {
        assert!(p.claude_md.dirty);
        assert!(p.claude_md.draft.contains('X'));
    });
    ui.type_into(Slot::ClaudeMd, "new text\n");
    ui.data.clear_calls();
    ui.click("claudemd-save");
    assert_eq!(
        ui.data.calls(),
        vec![Call::SaveClaudeMd {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            content: "new text\n".into()
        }]
    );
    assert!(ui.page(|p| p.claude_md.saving));
    ui.data.release(Gate::Save);
    ui.settle();
    ui.page(|p| {
        assert!(!p.claude_md.saving && !p.claude_md.dirty && !p.claude_md.loading);
        assert_eq!(p.claude_md.draft, "new text\n");
    });
    assert_eq!(ui.data.scopes()[1].content, "new text\n");
    // Another tab: its file.
    ui.click("claudemd-tab-local");
    assert_eq!(ui.page(|p| p.claude_md.active), Scope::Local);
    assert_eq!(
        ui.page(|p| p.claude_md.draft.clone()),
        "Use the staging API in local runs.\n"
    );
    // The re-seeded draft shows in the editor.
    assert_eq!(
        ui.field(Slot::ClaudeMd).as_deref(),
        Some("Use the staging API in local runs.\n")
    );
    // Save is off while clean.
    ui.data.clear_calls();
    ui.click("claudemd-save");
    assert!(ui.data.calls().is_empty());
}

#[test]
fn the_read_only_notices_and_a_refused_save() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[1].read_only = true;
    scopes[2].read_only = true;
    scopes[3].using_agents_fallback = true;
    data.set_scopes(scopes);
    data.set_save_reply(Some(Reply::Failed {
        status: 500,
        error: "Couldn't save /x: EACCES (permission denied)".into(),
    }));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("claudemd-readonly-notice"));
    ui.type_into(Slot::ClaudeMd, "x");
    ui.click("claudemd-save");
    assert!(ui.drawn("claudemd-save-error"));
    ui.page(|p| {
        assert!(p.claude_md.dirty);
        assert_eq!(p.claude_md.draft, "x");
    });
    // The missing file's tab: the folder notice (and the save error gone).
    ui.click("claudemd-tab-project-claude");
    assert!(ui.drawn("claudemd-readonly-notice"));
    assert!(!ui.drawn("claudemd-save-error"));
    assert_eq!(
        ui.page(|p| p.claude_md.read_only_notice()),
        Some(claudius_memory::types::MEMORY_READONLY_FOLDER_NOTICE)
    );
    ui.click("claudemd-tab-local");
    assert!(!ui.drawn("claudemd-readonly-notice"));
    assert!(ui.drawn("claudemd-agents-badge"));
}

#[test]
fn the_resolved_view_lists_every_scope_and_its_imports() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("claudemd-resolved-toggle");
    assert!(ui.page(|p| p.claude_md.show_resolved));
    assert!(ui.drawn("claudemd-resolved"));
    assert!(!ui.drawn("claudemd-editor"));
    assert!(ui.drawn("claudemd-resolved-missing-project-claude"));
    assert!(ui.drawn("claudemd-segment-source-project-1"));
    assert!(!ui.drawn("claudemd-segment-source-project-0"));
    ui.click("claudemd-resolved-toggle");
    assert!(ui.drawn("claudemd-editor"));
}

#[test]
fn the_account_side_shows_the_user_files() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-row-user_role.md");
    ui.data.clear_calls();
    ui.click("memory-scope-account");
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::ClaudeMd {
                cwd: DEMO_CWD.into()
            },
            Call::List {
                kind: Kind::Rules(RuleScope::User),
                cwd: DEMO_CWD.into()
            },
        ]
    );
    assert!(ui.drawn("claudemd-tab-user"));
    assert!(!ui.drawn("claudemd-tab-project"));
    assert!(ui.drawn("auto-account-note"));
    assert!(!ui.drawn("auto-row-MEMORY.md"));
    assert!(ui.drawn("rules-row-tone.md"));
    assert_eq!(
        ui.page(|p| p.claude_md.draft.clone()).lines().next(),
        Some("# Me")
    );
    // Back: auto-memory kept its file open.
    ui.click("memory-scope-workspace");
    assert!(ui.drawn("auto-edit"));
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace);
}

#[test]
fn a_memory_file_opens_edits_and_saves() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.data.clear_calls();
    ui.click("auto-row-user_role.md");
    assert_eq!(
        ui.data.calls(),
        vec![Call::Read {
            kind: Kind::Auto,
            cwd: DEMO_CWD.into(),
            name: "user_role.md".into()
        }]
    );
    for k in [
        "auto-edit",
        "auto-edit-filename",
        "auto-edit-name",
        "memory-modified",
        "auto-edit-type",
        "auto-edit-description",
        "auto-edit-body",
        "auto-edit-delete",
        "auto-edit-save",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    ui.click("auto-edit-type");
    ui.click("auto-edit-type-reference");
    ui.type_into(Slot::AutoEditBody, "Rust and GPUI.\n");
    ui.data.clear_calls();
    ui.click("auto-edit-save");
    assert_eq!(
        ui.data.calls()[0],
        Call::Update {
            kind: Kind::Auto,
            cwd: DEMO_CWD.into(),
            filename: "user_role.md".into(),
            patch: Patch::Memory {
                type_: Some(MemoryType::Reference),
                description: None,
                body: Some("Rust and GPUI.\n".into()),
            }
        }
    );
    // Saved: the list and the file read again, the form from the new text.
    let calls = ui.data.calls();
    assert!(calls.contains(&Call::List {
        kind: Kind::Auto,
        cwd: DEMO_CWD.into()
    }));
    ui.page(|p| {
        let e = p.auto.edit.as_ref().unwrap();
        assert_eq!(e.type_, MemoryType::Reference);
        assert_eq!(e.body, "Rust and GPUI.\n");
        assert!(!e.dirty(Section::Auto));
    });
    assert!(
        ui.data
            .content(Kind::Auto, "user_role.md")
            .unwrap()
            .contains("type: reference")
    );
    // A refused save shows `<status>: <error>`.
    ui.data.set_update_reply(Some(Reply::Failed {
        status: 400,
        error: "invalid type".into(),
    }));
    ui.type_into(Slot::AutoEditDescription, "other");
    ui.click("auto-edit-save");
    assert!(ui.drawn("auto-edit-error"));
    // MEMORY.md is plain text.
    ui.click("auto-row-MEMORY.md");
    assert!(ui.drawn("auto-index"));
    assert!(!ui.drawn("auto-edit"));
}

#[test]
fn an_unreadable_file_stays_loading_and_one_without_frontmatter_shows_raw() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.put_file(Kind::Auto, "notes.md", "plain notes\n", 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-notes.md");
    assert!(ui.drawn("auto-edit-unparsed"));
    assert!(!ui.drawn("auto-edit-save"));
    ui.data.fail_reads(true);
    ui.click("rules-row-style.md");
    assert!(ui.drawn("rules-file-loading"));
}

#[test]
fn creating_a_memory_derives_its_filename_and_opens_it() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-add");
    assert!(ui.drawn("auto-create"));
    ui.click("auto-create-type");
    ui.click("auto-create-type-feedback");
    ui.type_into(Slot::AutoName, "Code review");
    ui.type_into(Slot::AutoDescription, "inline suggestions");
    ui.type_into(Slot::AutoBody, "Prefer suggestions.\n");
    assert_eq!(
        ui.page(|p| p.auto.create.as_ref().unwrap().filename.clone()),
        "feedback_code_review.md"
    );
    // The derived name shows in its field.
    assert_eq!(
        ui.field(Slot::AutoFilename).as_deref(),
        Some("feedback_code_review.md")
    );
    ui.data.clear_calls();
    ui.click("auto-create-submit");
    assert_eq!(
        ui.data.calls()[0],
        Call::Create {
            kind: Kind::Auto,
            cwd: DEMO_CWD.into(),
            file: NewFile::Memory {
                filename: "feedback_code_review.md".into(),
                type_: MemoryType::Feedback,
                name: "Code review".into(),
                description: "inline suggestions".into(),
                body: "Prefer suggestions.\n".into(),
            }
        }
    );
    assert!(!ui.drawn("auto-create"));
    assert!(ui.drawn("auto-row-feedback_code_review.md"));
    assert!(ui.drawn("auto-edit"));
    assert_eq!(
        ui.page(|p| p.auto.active.clone()).as_deref(),
        Some("feedback_code_review.md")
    );
    // The same name again: 409 in the form.
    ui.click("auto-add");
    ui.type_into(Slot::AutoName, "Code review");
    ui.click("auto-create-type");
    ui.click("auto-create-type-feedback");
    ui.type_into(Slot::AutoDescription, "again");
    ui.click("auto-create-submit");
    assert!(ui.drawn("auto-create-error"));
    assert_eq!(
        ui.page(|p| p.auto.create.as_ref().unwrap().error.clone())
            .as_deref(),
        Some("409: file already exists")
    );
    ui.click("auto-create-cancel");
    assert!(!ui.drawn("auto-create"));
}

#[test]
fn the_type_selects_take_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-add");
    let create_type = |ui: &mut Ui| ui.page(|p| p.auto.create.as_ref().unwrap().type_);
    // A press opens the list on the selected type; Escape closes it.
    ui.click("auto-create-type");
    assert_eq!(ui.type_open(), Some(TypeSelect::Create));
    assert!(ui.drawn("auto-create-type-list"));
    for t in ["user", "feedback", "project", "reference"] {
        assert!(ui.drawn(&format!("auto-create-type-{t}")), "{t}");
    }
    // As tall as the Name field next to it, and on its line.
    let trigger = ui.cx.debug_bounds("auto-create-type").unwrap();
    let name = ui.cx.debug_bounds("auto-create-name").unwrap();
    assert_eq!(
        (trigger.top(), trigger.size.height),
        (name.top(), name.size.height)
    );
    ui.keys("escape");
    assert_eq!(ui.type_open(), None);
    assert!(!ui.drawn("auto-create-type-list"));
    assert!(ui.drawn("auto-create"), "the form stays");
    // Down opens it; Down Down Enter picks `project`; the filename follows.
    ui.keys("down down down enter");
    assert_eq!(create_type(&mut ui), MemoryType::Project);
    assert_eq!(ui.type_open(), None);
    ui.type_into(Slot::AutoName, "Roadmap");
    assert_eq!(
        ui.page(|p| p.auto.create.as_ref().unwrap().filename.clone()),
        "project_roadmap.md"
    );
    // Typing on the closed select picks.
    ui.click("auto-create-type");
    ui.keys("escape r");
    assert_eq!(create_type(&mut ui), MemoryType::Reference);
    // Enter on it submits the form.
    ui.type_into(Slot::AutoDescription, "where things live");
    ui.data.clear_calls();
    ui.keys("enter");
    assert!(matches!(
        ui.data.calls().first(),
        Some(Call::Create {
            file: NewFile::Memory {
                type_: MemoryType::Reference,
                ..
            },
            ..
        })
    ));
    // The edit form's: End, Enter.
    ui.click("auto-row-user_role.md");
    ui.click("auto-edit-type");
    assert_eq!(ui.type_open(), Some(TypeSelect::Edit));
    ui.keys("end enter");
    assert_eq!(
        ui.page(|p| p.auto.edit.as_ref().unwrap().type_),
        MemoryType::Reference
    );
    // An open list whose form goes away (no press outside: the model)
    // is closed with it.
    ui.click("auto-edit-type");
    assert_eq!(ui.type_open(), Some(TypeSelect::Edit));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(|p| p.select_file(Section::Auto, "MEMORY.md"), cx)
        })
    });
    ui.settle();
    assert_eq!(ui.type_open(), None);
    ui.click("auto-row-user_role.md");
    assert!(!ui.drawn("auto-edit-type-list"));
}

#[test]
fn enter_in_a_field_submits_its_form() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("rules-add");
    ui.type_into(Slot::RulesFilename, "deploy.md");
    ui.data.clear_calls();
    ui.click("rules-create-filename");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Create {
            kind: Kind::Rules(RuleScope::Project),
            cwd: DEMO_CWD.into(),
            file: NewFile::Rule {
                filename: "deploy.md".into(),
                body: String::new()
            }
        })
    );
    assert!(ui.drawn("rules-row-deploy.md"));
    assert!(ui.drawn("rules-edit"));
}

#[test]
fn a_bad_rule_name_shows_the_hint_and_a_rule_saves_its_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("rules-add");
    assert!(!ui.drawn("rules-create-filename-hint"));
    ui.type_into(Slot::RulesFilename, "bad name");
    assert!(ui.drawn("rules-create-filename-hint"));
    ui.data.clear_calls();
    ui.click("rules-create-submit");
    assert!(ui.data.calls().is_empty());
    ui.click("rules-add");
    assert!(!ui.drawn("rules-create"));
    ui.click("rules-row-testing.md");
    ui.type_into(Slot::RulesEditBody, "# Testing\n\nMore.\n");
    ui.click("rules-edit-save");
    assert_eq!(
        ui.data
            .content(Kind::Rules(RuleScope::Project), "testing.md")
            .as_deref(),
        Some("# Testing\n\nMore.\n")
    );
    assert!(!ui.page(|p| p.rules.edit.as_ref().unwrap().dirty(Section::Rules)));
}

#[test]
fn delete_asks_then_removes_the_file() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("rules-row-style.md");
    ui.click("rules-edit-delete");
    assert!(ui.drawn("memory-confirm"));
    ui.click("memory-confirm-cancel");
    assert!(!ui.drawn("memory-confirm"));
    assert_eq!(ui.data.names(Kind::Rules(RuleScope::Project)).len(), 2);
    ui.click("rules-edit-delete");
    ui.click("memory-confirm-ok");
    assert_eq!(
        ui.data.names(Kind::Rules(RuleScope::Project)),
        ["testing.md"]
    );
    assert!(ui.drawn("rules-pick"));
    assert!(!ui.drawn("rules-row-style.md"));
}

#[test]
fn the_search_filters_both_lists() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.page(|p| assert_eq!(p.shown(Section::Auto).len(), 4));
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.search("TEST", window, cx));
    });
    ui.settle();
    assert_eq!(ui.rows(Section::Auto), ["feedback_testing.md"]);
    assert_eq!(ui.rows(Section::Rules), ["testing.md"]);
    assert!(ui.drawn("memory-search-clear"));
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.search("kubernetes", window, cx));
    });
    ui.settle();
    assert!(ui.drawn("auto-empty"));
    assert!(ui.drawn("rules-empty"));
    assert_eq!(ui.page(|p| p.empty_line(Section::Auto)), "No matches.");
    ui.click("memory-search-clear");
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert_eq!(ui.rows(Section::Rules).len(), 2);
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("memory-chat-link");
    assert_eq!(
        *ui.events.lock().unwrap(),
        vec![MemoryEvent::Navigate("/".into())]
    );
}
