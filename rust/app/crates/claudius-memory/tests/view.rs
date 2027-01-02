//! The Memory page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount and the three sections, the loading and
//! error states, the CLAUDE.md tabs, typing, Save (the PUT, "Saving…", a
//! refusal) and the read-only notices, the resolved view, the scope
//! toggle, the auto-memory and rule files (open, edit, save, create with
//! its derived filename, the rule name hint, delete and its confirm), the
//! type selects with the browser's keys, the search, and the Chat link;
//! a long raw file scrolling in its view (U22k2d1a), every kind of field
//! at the TS's size (U13f4), the forms, tabs and rows on the TS's lines
//! (U13f5), the bars, notices, heads, empty lines and the account note on
//! them too (U13f6), and the header and its scope toggle (U13f7); the
//! `<pre>`s' words wrapping and a long path scrolling sideways (U36c2n),
//! the resolved segments' too, and their tabs at Chromium's stops (U36c2s).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-composer/tests/support/big_copies.rs"]
mod big_copies;

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_memory::MemoryData;
use claudius_memory::RouteInfo;
use claudius_memory::data::{Kind, NewFile, Patch, Reply};
use claudius_memory::fixture::{Call, DEMO_CWD, DEMO_WORKSPACE, FixtureMemoryData, Gate, present};
use claudius_memory::page::{MemoryPage, Section};
use claudius_memory::types::{IaScope, MemoryType, RuleScope, Scope};
use claudius_memory::view::{MemoryEvent, MemoryScreen, Slot, TypeSelect};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, point, px, size,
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

/// The page over the demo workspace at `cwd` (`None`: no route).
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
    let route = cwd.map(|cwd| RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: cwd.into(),
    });
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &MemoryEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(route, ThemeName::Dark, cx));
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
    // The missing file's tab, once the unsaved text may go: the folder
    // notice (and the save error gone).
    ui.click("claudemd-tab-project-claude");
    assert!(ui.drawn("claudemd-save-error"));
    ui.click("memory-confirm-ok");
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
    let expected_ms = ui.page(|p| p.auto.modified_ms);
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
                expected_modified_ms: expected_ms,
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
    // MEMORY.md is plain text. The unsaved description goes with a yes.
    ui.click("auto-row-MEMORY.md");
    ui.click("memory-confirm-ok");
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
    // On the Name field's row, 2 px taller: Chromium's select adds 1 px
    // above and below its line (U13f5).
    let trigger = ui.cx.debug_bounds("auto-create-type").unwrap();
    let name = ui.cx.debug_bounds("auto-create-name").unwrap();
    assert_eq!(
        (trigger.top(), trigger.size.height),
        (name.top(), name.size.height + px(2.))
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
            s.act(
                |p| {
                    p.select_file(Section::Auto, "MEMORY.md");
                    p.answer_confirm(true)
                },
                cx,
            )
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

// ---- U21p6i4: the mount rule ------------------------------------------------

/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";
/// The demo workspace's root, moved by another client.
const MOVED_CWD: &str = "/Users/demo/projects/claudius";

impl Ui {
    fn sync(&mut self, route: Option<RouteInfo>) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(route, ThemeName::Dark, cx));
        });
        self.settle();
    }
}

/// The demo workspace over `cwd`.
fn route_at(workspace: &str, cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: workspace.into(),
        cwd: cwd.into(),
    }
}

/// Another workspace over the same root is a new page, as its document is
/// in the TS (`select`, useWorkspaces.ts:157-181; `createWorkspace` lets
/// two workspaces share a root, workspaces-store.ts:385-413): the search,
/// the CLAUDE.md draft and the open file start over, and it reads again. A
/// page left with unsaved text is kept for its own workspace.
/// The same workspace's frames keep it (U21p6i4).
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    let shown = |ui: &mut Ui| {
        ui.page(|p| {
            (
                p.query.clone(),
                p.claude_md.draft.clone(),
                p.auto.active.clone(),
            )
        })
    };
    let fresh = shown(&mut ui);
    ui.type_into(Slot::Search, "role");
    ui.type_into(Slot::ClaudeMd, "mine");
    ui.click("auto-row-user_role.md");
    let mine = shown(&mut ui);
    assert_eq!(mine.2.as_deref(), Some("user_role.md"));
    ui.data.clear_calls();
    ui.sync(Some(route_at(DEMO_WORKSPACE, DEMO_CWD)));
    assert_eq!(shown(&mut ui), mine);
    assert_eq!(ui.data.calls(), []);

    // The twin's page: a new one, over the same root, read again.
    ui.sync(Some(route_at(TWIN_WORKSPACE, DEMO_CWD)));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    assert_eq!(shown(&mut ui), fresh);
    assert_eq!(ui.field(Slot::Search).as_deref(), Some(""));
    assert_eq!(ui.data.calls().len(), 3);
    assert!(!ui.drawn("auto-edit"));

    // Back on claudius's: its page as it was left, as it has unsaved text
    // (GF375), and it all read again, the open file too.
    ui.type_into(Slot::Search, "x");
    ui.sync(Some(route_at(DEMO_WORKSPACE, DEMO_CWD)));
    assert_eq!(shown(&mut ui), mine);
    assert_eq!(ui.field(Slot::Search).as_deref(), Some("role"));
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some("mine"));
    assert_eq!(ui.data.calls().len(), 7);

    // The twin's had none: a new page again.
    ui.sync(Some(route_at(TWIN_WORKSPACE, DEMO_CWD)));
    assert_eq!(shown(&mut ui), fresh);
}

/// The same workspace over a new root keeps the page, as the TS's stays
/// mounted once `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136),
/// and runs its `[cwd]` reads again with no "loading…" (U21p6i4): both
/// CLAUDE.md reads, each list and each open file. The search, the
/// CLAUDE.md draft (its file's text unchanged), the open files with what
/// was typed into their forms, and a create form stay.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.type_into(Slot::Search, "e");
    ui.type_into(Slot::ClaudeMd, "mine");
    ui.click("auto-row-user_role.md");
    ui.type_into(Slot::AutoEditBody, "typed");
    ui.click("rules-row-testing.md");
    ui.click("rules-add");
    ui.type_into(Slot::RulesFilename, "deploy.md");
    data.clear_calls();

    ui.sync(Some(route_at(DEMO_WORKSPACE, MOVED_CWD)));
    let rules = Kind::Rules(RuleScope::Project);
    assert_eq!(
        data.calls(),
        [
            Call::ClaudeMd {
                cwd: MOVED_CWD.into()
            },
            Call::List {
                kind: Kind::Auto,
                cwd: MOVED_CWD.into()
            },
            Call::Read {
                kind: Kind::Auto,
                cwd: MOVED_CWD.into(),
                name: "user_role.md".into()
            },
            Call::List {
                kind: rules,
                cwd: MOVED_CWD.into()
            },
            Call::Read {
                kind: rules,
                cwd: MOVED_CWD.into(),
                name: "testing.md".into()
            },
        ]
    );
    ui.page(|p| {
        assert_eq!(p.cwd(), MOVED_CWD);
        assert_eq!(p.query, "e");
        assert_eq!(
            (p.claude_md.draft.as_str(), p.claude_md.dirty),
            ("mine", true)
        );
        assert_eq!(p.auto.edit.as_ref().unwrap().body, "typed");
        assert_eq!(p.rules.active.as_deref(), Some("testing.md"));
        assert_eq!(p.rules.create.as_ref().unwrap().filename, "deploy.md");
    });
    assert_eq!(ui.field(Slot::Search).as_deref(), Some("e"));
    assert_eq!(ui.field(Slot::AutoEditBody).as_deref(), Some("typed"));
    assert_eq!(ui.field(Slot::RulesFilename).as_deref(), Some("deploy.md"));
    assert!(ui.drawn("rules-edit"));
    for k in ["claudemd-loading", "auto-loading", "rules-loading"] {
        assert!(!ui.drawn(k), "{k}");
    }

    // Its frames keep it.
    data.clear_calls();
    ui.sync(Some(route_at(DEMO_WORKSPACE, MOVED_CWD)));
    assert_eq!(data.calls(), []);
}

/// Reads sent over the root the page has left are dropped when they land
/// late (U21p6i4): CLAUDE.md's (its effect's abort, useClaudeMd.ts:44) and
/// an open file's (`readFile` has no abort, page.tsx:277, so its reply
/// would show the old root's text).
#[test]
fn a_read_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut ui = open(&mut app, data.clone());
    data.hold(Gate::ClaudeMd);
    data.hold(Gate::Read);
    // In flight over the old root: a file's read and both CLAUDE.md reads
    // (a save's refresh).
    ui.click("auto-row-user_role.md");
    ui.type_into(Slot::ClaudeMd, "mine");
    ui.click("claudemd-save");
    ui.sync(Some(route_at(DEMO_WORKSPACE, MOVED_CWD)));

    // The new root's land first, then the old's, read off changed files.
    data.release_newest(Gate::ClaudeMd);
    data.release_newest(Gate::Read);
    ui.settle();
    let (draft, content) = ui.page(|p| (p.claude_md.draft.clone(), p.auto.content.clone()));
    assert!(content.is_some());
    let mut scopes = data.scopes();
    for f in scopes.iter_mut().filter(|f| f.scope == Scope::Project) {
        f.content = "old root".into();
    }
    data.set_scopes(scopes);
    data.put_file(Kind::Auto, "user_role.md", "old root", 0.);
    data.release(Gate::ClaudeMd);
    data.release(Gate::Read);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.claude_md.draft, draft);
        assert_eq!(p.auto.content, content);
    });
}

// ---- U22k2d1a: a long raw file scrolls in its view ---------------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A wheel turn of `dy` px over what `selector` draws.
    fn wheel(&mut self, selector: &str, dy: f32) {
        let at = self.bounds(selector).center();
        self.cx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        self.settle();
    }
}

/// page.tsx:616-625: a memory file without frontmatter shows its raw text
/// in a `<pre className="overflow-x-auto p-3 …">` under the amber notice,
/// in a `flex h-full flex-col` box. `overflow-x: auto` makes the `<pre>`'s
/// overflow-y `auto` too, so it is a scroll container: as a flex item its
/// least height is 0, it shrinks to what the notice leaves of the pane, and
/// a long file scrolls inside it while the notice and the pane stay put
/// (Chromium: the pane's `scrollHeight` is its height, the `<pre>`'s
/// `scrollTop` runs to its end). It holds no control, so it is a Tab stop
/// (U22k2d1b: `tests/a11y.rs`).
#[test]
fn a_long_raw_file_scrolls_to_its_end_under_the_notice() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let raw: String = (1..=80)
        .map(|i| format!("Raw line {i} of a long note.\n"))
        .collect();
    data.put_file(Kind::Auto, "notes.md", &raw, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-notes.md");
    let pane = ui.bounds("auto-detail");
    let view = ui.bounds("auto-edit-unparsed");
    let pre = ui.bounds("auto-edit-raw");
    // `h-full`: the view is the pane; the `<pre>` takes what the notice
    // leaves, down to the pane's end.
    assert_eq!(view, pane);
    assert!(pre.top() > view.top() + px(20.), "the notice above it");
    assert_eq!(pre.bottom(), pane.bottom());
    // `p-3`: the text starts 12 px in, and runs past the end.
    let text = ui.bounds("auto-edit-raw-text");
    assert_eq!(text.top(), pre.top() + px(12.));
    assert!(text.bottom() > pre.bottom() + px(400.), "a long file");
    let height = text.size.height;

    // A wheel over it turns it to its end: the last line 12 px above the
    // `<pre>`'s end. The notice, the view and the pane don't move.
    ui.wheel("auto-edit-raw", -100_000.);
    let end = ui.bounds("auto-edit-raw-text");
    assert_eq!(end.bottom(), pre.bottom() - px(12.));
    assert_eq!(end.size.height, height);
    assert_eq!(ui.bounds("auto-edit-raw"), pre);
    assert_eq!(ui.bounds("auto-edit-unparsed"), view);
    assert_eq!(ui.bounds("auto-detail"), pane);

    // And back to its start.
    ui.wheel("auto-edit-raw", 100_000.);
    assert_eq!(ui.bounds("auto-edit-raw-text").top(), pre.top() + px(12.));
}

// ---- U36c2n: the `<pre>`s wrap as Chromium and scroll a long run sideways -----

impl Ui {
    /// A sideways wheel turn of `dx` px over what `selector` draws.
    fn wheel_x(&mut self, selector: &str, dx: f32) {
        let at = self.bounds(selector).center();
        self.cx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(0.))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        self.settle();
    }
}

/// 80 words, then a path with no break opportunity in it (no `-` or `?`;
/// a `/` is none either), then the text's last `\n` (no line after it).
fn words_and_a_path() -> (String, String) {
    let path = format!(
        "/Users/me/projects/claudius/{}index.js",
        "node_modules/some_package/dist/".repeat(6)
    );
    (format!("{}\n{path}\n", "word ".repeat(80)), path)
}

/// A `<pre className="overflow-x-auto p-3 … whitespace-pre-wrap">`
/// (page.tsx:366, :621) around `text_sel`: its words wrap at the box's
/// width (`pre-wrap`), the path overflows it whole, as one line
/// (`overflow-wrap: normal`), so the text is wider than the box and a
/// sideways wheel scrolls it (`overflow-x: auto`); the text's last `\n`
/// makes no line. a5fb151c's `TabText` clamped its width to the box: the
/// path ran out of the box, out of the scroll's reach.
fn wraps_and_scrolls_sideways(ui: &mut Ui, box_sel: &str, text_sel: &str) {
    let pre = ui.bounds(box_sel);
    let text = ui.bounds(text_sel);
    // Lines of 20 px: the words over several, the path on one.
    let lines = f32::from(text.size.height) / 20.;
    assert_eq!(lines.fract(), 0., "{text_sel}: {:?}", text.size);
    // "word " is 33 px of Geist Mono 11px, its space hanging at a wrap.
    let inner = f32::from(pre.size.width) - 24.;
    let per_line = ((inner + 6.6) / 33.).floor();
    let words = (80. / per_line).ceil();
    assert_eq!(
        lines,
        words + 1.,
        "{text_sel}: in {inner} px, {per_line} words a line"
    );
    assert!(
        text.size.width > pre.size.width,
        "{text_sel}: the path overflows: {:?} in {:?}",
        text.size,
        pre.size
    );
    assert_eq!(text.left(), pre.left() + px(12.));
    ui.wheel_x(box_sel, -400.);
    let moved = ui.bounds(text_sel);
    assert!(
        moved.left() < text.left() - px(100.),
        "{text_sel} scrolls sideways: {:?} from {:?}",
        moved.left(),
        text.left()
    );
    assert_eq!(ui.bounds(box_sel), pre, "{box_sel} stays put");
}

/// MEMORY.md, shown read-only (page.tsx:366).
#[test]
fn memory_md_wraps_its_words_and_scrolls_a_long_path_sideways() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let (text, _) = words_and_a_path();
    data.put_file(Kind::Auto, "MEMORY.md", &text, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-MEMORY.md");
    wraps_and_scrolls_sideways(&mut ui, "auto-index", "auto-index-text");
}

/// A vertical wheel over MEMORY.md (`pre_text`, page.tsx:366) scrolls the
/// detail pane vertically rather than turning sideways, while a horizontal
/// wheel still scrolls the wide line sideways (U36c2z).
#[test]
fn a_vertical_wheel_over_memory_md_scrolls_the_pane_not_sideways() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let (_, path) = words_and_a_path();
    let mut text = format!("{path}\n");
    for i in 1..=80 {
        text.push_str(&format!("Line {i} of MEMORY.md.\n"));
    }
    data.put_file(Kind::Auto, "MEMORY.md", &text, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-MEMORY.md");

    let pane = ui.bounds("auto-detail");
    let before = ui.bounds("auto-index-text");
    let inset = |ui: &mut Ui| ui.bounds("auto-index-text").left() - ui.bounds("auto-index").left();
    assert_eq!(inset(&mut ui), px(12.));

    // Wheel vertically over the visible part of `auto-index` inside the pane.
    let at = gpui::point(pane.center().x, pane.top() + px(40.));
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-200.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    ui.settle();
    assert_eq!(
        inset(&mut ui),
        px(12.),
        "vertical wheel must not scroll MEMORY.md sideways"
    );
    let after_y = ui.bounds("auto-index-text");
    assert!(
        after_y.top() < before.top() - px(100.),
        "vertical wheel scrolls the detail pane: {:?} -> {:?}",
        before.top(),
        after_y.top()
    );

    // A horizontal wheel over the same point still scrolls sideways.
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-200.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    ui.settle();
    assert!(
        inset(&mut ui) < px(12.) - px(100.),
        "horizontal wheel still scrolls MEMORY.md sideways: {:?}",
        inset(&mut ui)
    );
}

/// A memory file without frontmatter, shown raw (page.tsx:621).
#[test]
fn a_raw_file_wraps_its_words_and_scrolls_a_long_path_sideways() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let (text, _) = words_and_a_path();
    data.put_file(Kind::Auto, "notes.md", &text, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-notes.md");
    wraps_and_scrolls_sideways(&mut ui, "auto-edit-raw", "auto-edit-raw-text");
}

/// The page over the demo, its user CLAUDE.md `user` and its local one
/// `local`, the resolved view open (each scope's text its one segment).
fn resolved(app: &mut TestAppContext, user: &str, local: &str) -> Ui {
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0] = present(Scope::User, user);
    scopes[3] = present(Scope::Local, local);
    data.set_scopes(scopes);
    let mut ui = open(app, data);
    ui.click("claudemd-resolved-toggle");
    ui
}

/// A resolved segment (page.tsx:245, `<pre className="overflow-x-auto
/// px-3 py-2 font-mono text-[11px] leading-5 whitespace-pre-wrap">`) is
/// the same box as MEMORY.md's (U36c2s): its words wrap at its width, the
/// path overflows whole and scrolls sideways, its last `\n` makes no line.
/// It was a plain string: GPUI's breaks, a line after the last `\n`, the
/// path clamped to the box and out of the scroll's reach.
#[test]
fn a_resolved_segment_wraps_its_words_and_scrolls_a_long_path_sideways() {
    let mut app = app();
    let (text, _) = words_and_a_path();
    let mut ui = resolved(&mut app, &text, "x\n");
    wraps_and_scrolls_sideways(
        &mut ui,
        "claudemd-segment-user-0",
        "claudemd-segment-user-0-text",
    );
}

/// A vertical wheel over a segment that scrolls sideways leaves it where
/// it is, as the browser does with an `overflow-x: auto` box (GPUI's
/// sideways-only scroll turns a vertical wheel sideways unless restricted
/// to its axis).
#[test]
fn a_vertical_wheel_over_a_resolved_segment_doesnt_scroll_it_sideways() {
    let mut app = app();
    let (text, _) = words_and_a_path();
    let mut ui = resolved(&mut app, &text, "x\n");
    let inset = |ui: &mut Ui| {
        ui.bounds("claudemd-segment-user-0-text").left()
            - ui.bounds("claudemd-segment-user-0").left()
    };
    assert_eq!(inset(&mut ui), px(12.));
    ui.wheel("claudemd-segment-user-0", -300.);
    assert_eq!(inset(&mut ui), px(12.));
}

/// A tab in a resolved segment goes to Chromium's stop (`tab-size: 8`,
/// eight of Geist Mono 11px's 6.6 px spaces from the line's start, not
/// CoreText's 28 px): "ab\tcdef\tgh" is as wide as Chromium sets it
/// (`pre_wrap_text_golden.json`'s `card_pre_wrap` case
/// `pre_wrap_tabs_set_at_8_columns`, the same font: x of its line's 10th
/// byte). The text's last `\n` makes no line, a blank line before it is
/// one; the `<pre>` is the text and its `py-2`.
#[test]
fn a_resolved_segment_sets_its_tabs_at_chromium_s_stops_and_draws_no_line_after_its_last_newline() {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../claudius-gpui-theme/tests/fixtures/pre_wrap_text_golden.json"
    ))
    .unwrap();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["site"] == "card_pre_wrap" && c["name"] == "pre_wrap_tabs_set_at_8_columns")
        .expect("the golden case");
    assert_eq!(case["family"], "Geist Mono");
    assert_eq!(case["font_px"], 11);
    let line = &case["lines"][2];
    let start = line["start"].as_u64().unwrap() as usize;
    let text = case["text"].as_str().unwrap();
    assert_eq!(&text[start..start + 10], "ab\tcdef\tgh");
    let chromium = line["x"][10].as_f64().unwrap() as f32;

    let mut app = app();
    let mut ui = resolved(&mut app, "ab\tcdef\tgh\n", "ab\n\n");
    let tabs = ui.bounds("claudemd-segment-user-0-text");
    assert!(
        (f32::from(tabs.size.width) - chromium).abs() < 1.,
        "{:?} wide, Chromium {chromium}",
        tabs.size
    );
    assert_eq!(tabs.size.height, px(20.), "one line");
    assert_eq!(ui.bounds("claudemd-segment-user-0").size.height, px(36.));
    let blank = ui.bounds("claudemd-segment-local-0-text");
    assert_eq!(blank.size.height, px(40.), "a line and a blank one");
}

// ---- U13f4: the fields at the TS's size ---------------------------------------

/// How wide `text` shapes at `size` in `family` (CoreText, the bundled
/// faces).
fn shaped_width(ui: &mut Ui, family: &'static str, size: f32, text: &str) -> f32 {
    let text: gpui::SharedString = text.to_owned().into();
    ui.cx.update(|window, _| {
        let run = gpui::TextRun {
            len: text.len(),
            font: gpui::font(family),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f32::from(
            window
                .text_system()
                .shape_line(text.clone(), px(size), &[run], None)
                .width(),
        )
    })
}

/// A field as the TS draws it: its box, and its text's size, line and
/// place in the box.
struct Want {
    slot: Slot,
    selector: &'static str,
    /// The box's height (`None`: it grows with the page).
    height: Option<f32>,
    /// The text's size and line.
    text: f32,
    line: f32,
    /// Where the text starts in the box: the border, the padding.
    inset: (f32, f32),
    mono: bool,
}

impl Ui {
    /// `want.slot` typed into, and drawn as `want` says.
    #[track_caller]
    fn assert_field(&mut self, want: &Want, text: &str) {
        let slot = want.slot;
        self.type_into(slot, text);
        assert_eq!(self.field(slot).as_deref(), Some(text), "{slot:?}");
        let frame = self.bounds(want.selector);
        let screen = self.screen.clone();
        let (line, drawn) = self
            .cx
            .read(|cx| screen.read(cx).field_text_layout(slot, cx))
            .unwrap_or_else(|| panic!("{slot:?} isn't laid out"));
        match want.height {
            Some(hh) => assert_eq!(frame.size.height, px(hh), "{slot:?}"),
            // `min-h-[200px] flex-1`.
            None => assert!(frame.size.height >= px(200.), "{slot:?}"),
        }
        // The editor fills its box between the padding above and below (a
        // textarea scrolls its text in all of it).
        let editors: Vec<_> = self
            .cx
            .update(|window, _| claudius_a11y::probe::fields(window))
            .into_iter()
            .filter(|f| frame.contains(&f.bounds.center()))
            .collect();
        assert_eq!(editors.len(), 1, "{slot:?}");
        let editor = editors[0].bounds;
        assert_eq!(editor.top() - frame.top(), px(want.inset.1), "{slot:?}");
        assert_eq!(
            frame.bottom() - editor.bottom(),
            px(want.inset.1),
            "{slot:?}"
        );
        // As far from the box's left as from its right, but the search's
        // `pl-8` is 4 px more than its `pr-7`.
        let skew = if slot == Slot::Search { 4. } else { 0. };
        assert_eq!(
            (editor.left() - frame.left()) - (frame.right() - editor.right()),
            px(skew),
            "{slot:?}"
        );
        assert_eq!(line, px(want.line), "{slot:?}");
        assert_eq!(drawn.size.height, px(want.line), "{slot:?}");
        assert_eq!(
            drawn.origin.x - frame.origin.x,
            px(want.inset.0),
            "{slot:?}"
        );
        assert_eq!(
            drawn.origin.y - frame.origin.y,
            px(want.inset.1),
            "{slot:?}"
        );
        // `want.text` px in its family: as wide as the text shapes at that
        // size, and not 1 px smaller or larger.
        let family = if want.mono {
            claudius_gpui_theme::fonts::MONO
        } else {
            claudius_gpui_theme::fonts::SANS
        };
        let width = f32::from(drawn.size.width);
        let want_w = shaped_width(self, family, want.text, text);
        assert!(
            (width - want_w).abs() < 0.01,
            "{slot:?}: {width} != {want_w}"
        );
        for other in [want.text - 1., want.text + 1.] {
            let w = shaped_width(self, family, other, text);
            assert!(
                (width - w).abs() > 1.,
                "{slot:?}: {width} ~ {w} at {other} px"
            );
        }
    }
}

/// U13f4: page.tsx's fields at their Tailwind size, as Chromium draws
/// them (measured in headless Chromium over the TS classes):
/// - the search (:53) is `py-1 pl-8 pr-7 text-xs`: 26 px, its 12 px text
///   on a 16 px line, 1 + 32 px in and 1 + 4 px down;
/// - the form fields (:495, :505, :518, :699, :918) are `px-2 py-1.5
///   text-xs`: 30 px, 12 px text on a 16 px line, 1 + 8 px in and 1 + 6 px
///   down; the read-only ones (:661, :670, :1007) are the same 30 px
///   boxes, the type selects (:481, :686) 32 px (U13f5: Chromium's select
///   adds 1 px above and below its line);
/// - the textareas (:530, :708, :935, :1016) are `px-2 py-1.5 font-mono
///   text-[11px] leading-5`: 11 px text on 20 px lines, `rows={5}` 114 px
///   and `rows={6}` 134 px (:528, :933), the edit bodies at least 200 px
///   (`min-h-[200px] flex-1`);
/// - the CLAUDE.md editor (:216) is `p-4 font-mono text-xs leading-5`: 12
///   px text on 20 px lines, 16 px in and down.
#[test]
fn the_fields_are_the_ts_s_text_xs_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    let line = |slot, selector, mono| Want {
        slot,
        selector,
        height: Some(30.),
        text: 12.,
        line: 16.,
        inset: (9., 7.),
        mono,
    };
    let area = |slot, selector, height| Want {
        slot,
        selector,
        height,
        text: 11.,
        line: 20.,
        inset: (9., 7.),
        mono: true,
    };
    ui.assert_field(
        &Want {
            slot: Slot::Search,
            selector: "memory-search",
            height: Some(26.),
            text: 12.,
            line: 16.,
            inset: (33., 5.),
            mono: false,
        },
        "Hello Mx",
    );
    ui.type_into(Slot::Search, "");
    ui.assert_field(
        &Want {
            slot: Slot::ClaudeMd,
            selector: "claudemd-editor",
            height: None,
            text: 12.,
            line: 20.,
            inset: (16., 16.),
            mono: true,
        },
        "Hello Mx",
    );

    // The create forms.
    ui.click("auto-add");
    ui.click("rules-add");
    for (want, text) in [
        (line(Slot::AutoName, "auto-create-name", false), "Hello Mx"),
        (
            line(Slot::AutoDescription, "auto-create-description", false),
            "Hello Mx",
        ),
        (
            line(Slot::AutoFilename, "auto-create-filename", true),
            "user_role.md",
        ),
        (
            area(Slot::AutoBody, "auto-create-body", Some(114.)),
            "Hello Mx",
        ),
        (
            line(Slot::RulesFilename, "rules-create-filename", true),
            "style.md",
        ),
        (
            area(Slot::RulesBody, "rules-create-body", Some(134.)),
            "Hello Mx",
        ),
    ] {
        ui.assert_field(&want, text);
    }
    // `rows` stay with more lines in them (they scroll).
    ui.type_into(Slot::AutoBody, "1\n2\n3\n4\n5\n6\n7\n8");
    assert_eq!(ui.bounds("auto-create-body").size.height, px(114.));
    ui.type_into(Slot::RulesBody, "1\n2\n3\n4\n5\n6\n7\n8");
    assert_eq!(ui.bounds("rules-create-body").size.height, px(134.));
    // The type select: on the Name field's row, 2 px taller (U13f5), its
    // trigger padding 1 + 8 px (`px-2`) and its text 4 px further in (13 px,
    // U37c4).
    let select = ui.bounds("auto-create-type");
    let select_text = ui.bounds("auto-create-type-text");
    let name = ui.bounds("auto-create-name");
    assert_eq!((select.top(), select.size.height), (name.top(), px(32.)));
    assert_eq!(1. + MemoryScreen::type_look().pad_x, 9.);
    assert_eq!(f32::from(select_text.left() - select.left()), 13.);
    ui.click("auto-create-cancel");
    ui.click("rules-create-cancel");

    // The edit forms.
    ui.click("auto-row-user_role.md");
    ui.click("rules-row-testing.md");
    for (want, text) in [
        (
            line(Slot::AutoEditDescription, "auto-edit-description", false),
            "Hello Mx",
        ),
        (area(Slot::AutoEditBody, "auto-edit-body", None), "Hello Mx"),
        (
            area(Slot::RulesEditBody, "rules-edit-body", None),
            "Hello Mx",
        ),
    ] {
        ui.assert_field(&want, text);
    }
    let edit_select = ui.bounds("auto-edit-type");
    let edit_select_text = ui.bounds("auto-edit-type-text");
    assert_eq!(edit_select.size.height, px(32.));
    assert_eq!(f32::from(edit_select_text.left() - edit_select.left()), 13.);
    for read_only in [
        "auto-edit-filename",
        "auto-edit-name",
        "rules-edit-filename",
    ] {
        assert_eq!(ui.bounds(read_only).size.height, px(30.), "{read_only}");
    }
    // An edit body fills its box and scrolls a long text: the box doesn't
    // grow with it.
    let body = ui.bounds("auto-edit-body");
    let long: String = (1..=60).map(|i| format!("line {i}\n")).collect();
    ui.type_into(Slot::AutoEditBody, &long);
    assert_eq!(ui.bounds("auto-edit-body"), body);
}

// ---- U13f5: the page's other text on the TS's lines ---------------------------

/// Boxes against Chromium's, every mismatch kept for one failure.
struct Boxes<'a> {
    ui: &'a mut Ui,
    wrong: Vec<String>,
}

impl Boxes<'_> {
    /// `selector`'s top below `parent`'s top, and its height.
    fn at(&mut self, selector: &str, parent: &str, top: f32, height: f32) {
        let b = self.ui.bounds(selector);
        let p = self.ui.bounds(parent);
        let got = (f32::from(b.top() - p.top()), f32::from(b.size.height));
        if got != (top, height) {
            self.wrong.push(format!(
                "{selector} in {parent}: top {}, h {}; want top {top}, h {height}",
                got.0, got.1
            ));
        }
    }

    /// `selector`'s bottom above `parent`'s bottom, and its height.
    fn above_end(&mut self, selector: &str, parent: &str, gap: f32, height: f32) {
        let b = self.ui.bounds(selector);
        let p = self.ui.bounds(parent);
        let got = (f32::from(p.bottom() - b.bottom()), f32::from(b.size.height));
        if got != (gap, height) {
            self.wrong.push(format!(
                "{selector} in {parent}: {} from its end, h {}; want {gap}, h {height}",
                got.0, got.1
            ));
        }
    }

    fn height(&mut self, selector: &str, height: f32) {
        let got = f32::from(self.ui.bounds(selector).size.height);
        if got != height {
            self.wrong
                .push(format!("{selector}: h {got}; want {height}"));
        }
    }
}

/// U13f5: the forms, the CLAUDE.md tab row and the file rows on the TS's
/// lines, every number Chromium's (headless Chromium over page.tsx's
/// classes, Tailwind v4's preflight and Geist), where GPUI's own line is
/// 1.618 times the text:
/// - the tab row (:122, `py-2`) 43 px; its tabs and the Resolved toggle
///   (:130, :151, `border px-2 py-1 text-xs`) 26 px, 8 px down; its Save
///   (:161, no border) 24 px, 9 px down; a tab's dot (:140, an
///   `inline-block` on the baseline) 11 px down its tab;
/// - a file row (:343, :824, `items-baseline py-1.5 text-[11px]`) 28.5 px,
///   the name's 16.5 px line 6 px down, the meta's 15 px line 7 px down;
/// - in the forms, every field's place: the labels (`text-[10px]`), "Last
///   modified" (:674) and the rule name hint (:923) on 15 px lines, the
///   type selects (:481, :686) 32 px with their text's 16 px line 8 px
///   down, the create bodies' 7 px label strut, the form error (:534) 26.5
///   px; the buttons (`px-3 py-1.5 text-xs`) 30 px bordered (Cancel,
///   Delete) and stretched (a create form's Create), 28 px and centered
///   (an edit form's Save), 12 px above the form's end.
#[test]
fn the_tabs_rows_labels_and_buttons_are_on_the_ts_s_lines() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.set_create_reply(Some(Reply::Failed {
        status: 409,
        error: "file already exists".into(),
    }));
    let mut ui = open(&mut app, data);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };

    // The CLAUDE.md tab row.
    b.height("claudemd-tabs", 43.);
    for tab in [
        "claudemd-tab-project",
        "claudemd-tab-project-claude",
        "claudemd-tab-local",
        "claudemd-resolved-toggle",
    ] {
        b.at(tab, "claudemd-tabs", 8., 26.);
    }
    b.at("claudemd-save", "claudemd-tabs", 9., 24.);
    b.at(
        "claudemd-dot-project-exists",
        "claudemd-tab-project",
        11.,
        6.,
    );
    b.at(
        "claudemd-dot-project-claude-missing",
        "claudemd-tab-project-claude",
        11.,
        6.,
    );

    // The file rows (MEMORY.md's is semibold: the same boxes).
    for (section, name) in [
        ("auto", "user_role.md"),
        ("auto", "MEMORY.md"),
        ("rules", "testing.md"),
    ] {
        let row = format!("{section}-row-{name}");
        b.height(&row, 28.5);
        b.at(&format!("{section}-row-name-{name}"), &row, 6., 16.5);
        b.at(&format!("{section}-row-meta-{name}"), &row, 7., 15.);
    }

    // The create forms, empty: no error, no hint.
    b.ui.click("auto-add");
    b.ui.click("rules-add");
    let form = "auto-create";
    b.height(form, 380.);
    b.at("auto-create-type", form, 31., 32.);
    b.at("auto-create-type-text", "auto-create-type", 8., 16.);
    b.at("auto-create-name", form, 31., 30.);
    b.at("auto-create-description", form, 90., 30.);
    b.at("auto-create-filename", form, 147., 30.);
    b.at("auto-create-body", form, 204., 114.);
    b.at("auto-create-cancel", form, 337., 30.);
    b.at("auto-create-submit", form, 337., 30.);
    let form = "rules-create";
    b.height(form, 284.);
    b.at("rules-create-filename", form, 31., 30.);
    b.at("rules-create-body", form, 88., 134.);
    b.at("rules-create-cancel", form, 241., 30.);
    b.at("rules-create-submit", form, 241., 30.);

    // A bad rule name's hint, and a refused create's error.
    b.ui.type_into(Slot::RulesFilename, "bad name");
    b.height(form, 303.);
    b.at("rules-create-filename-hint", form, 65., 15.);
    b.at("rules-create-body", form, 107., 134.);
    b.at("rules-create-submit", form, 260., 30.);
    b.ui.type_into(Slot::AutoName, "role");
    b.ui.type_into(Slot::AutoDescription, "senior engineer");
    b.ui.click("auto-create-submit");
    let form = "auto-create";
    b.height(form, 414.5);
    b.at("auto-create-error", form, 333., 26.5);
    b.at("auto-create-cancel", form, 371.5, 30.);
    b.at("auto-create-submit", form, 371.5, 30.);
    b.ui.click("auto-create-cancel");
    b.ui.click("rules-create-cancel");

    // The edit forms: from their top, and the buttons from their end.
    b.ui.click("auto-row-user_role.md");
    b.ui.click("rules-row-testing.md");
    let form = "auto-edit";
    b.at("auto-edit-filename", form, 31., 30.);
    b.at("auto-edit-name", form, 31., 30.);
    b.at("memory-modified", form, 69., 15.);
    b.at("auto-edit-type", form, 111., 32.);
    b.at("auto-edit-type-text", "auto-edit-type", 8., 16.);
    b.at("auto-edit-description", form, 170., 30.);
    let body = f32::from(b.ui.bounds("auto-edit-body").size.height);
    b.at("auto-edit-body", form, 227., body);
    b.above_end("auto-edit-delete", form, 12., 30.);
    b.above_end("auto-edit-save", form, 13., 28.);
    let form = "rules-edit";
    b.at("rules-edit-filename", form, 31., 30.);
    let body = f32::from(b.ui.bounds("rules-edit-body").size.height);
    b.at("rules-edit-body", form, 88., body);
    b.above_end("rules-edit-delete", form, 12., 30.);
    b.above_end("rules-edit-save", form, 13., 28.);

    assert!(b.wrong.is_empty(), "{}", b.wrong.join("\n"));
}

// ---- U13f6: the page's remaining text on the TS's lines ------------------------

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

impl Boxes<'_> {
    /// [`Boxes::at`] for Chromium's fractional tops (a line centered in a
    /// box): its top and height where the 2x snap puts them.
    fn at_snapped(&mut self, selector: &str, parent: &str, top: f32, height: f32) {
        let p = f32::from(self.ui.bounds(parent).top());
        let (y0, y1) = (snap(p + top), snap(p + top + height));
        self.at(selector, parent, y0 - p, y1 - y0);
    }

    /// `selector`'s left edge right of `parent`'s.
    fn left(&mut self, selector: &str, parent: &str, left: f32) {
        let got = f32::from(self.ui.bounds(selector).left() - self.ui.bounds(parent).left());
        if got != left {
            self.wrong
                .push(format!("{selector} in {parent}: left {got}; want {left}"));
        }
    }

    /// `selector`'s width, at most 1 px over Chromium's (a text's box:
    /// CoreText's shaping, rounded up to the device pixel and snapped).
    fn width(&mut self, selector: &str, width: f32) {
        let got = f32::from(self.ui.bounds(selector).size.width);
        if !(width..width + 1.).contains(&got) {
            self.wrong
                .push(format!("{selector}: w {got}; want {width} (+1)"));
        }
    }

    /// `selector`'s middle right of `parent`'s left edge, within half a
    /// pixel (a centered line: its width is CoreText's, Chromium's Skia's).
    fn middle(&mut self, selector: &str, parent: &str, middle: f32) {
        let b = self.ui.bounds(selector);
        let got = f32::from(b.left() + b.size.width / 2. - self.ui.bounds(parent).left());
        if (got - middle).abs() > 0.5 {
            self.wrong.push(format!(
                "{selector} in {parent}: middle {got}; want {middle}"
            ));
        }
    }
}

/// U13f6: the page's other text on the TS's lines, every number
/// Chromium's (headless Chromium over page.tsx's classes, Tailwind v4's
/// preflight and Geist, at this window's 1440 x 900 and 900 x 900), where
/// GPUI's own line is 1.618 times the text:
/// - the path bar (:168, `py-1 font-mono text-[11px]`) 28 px with the
///   AGENTS.md badge (:174, `border py-px text-[10px]`, 19 px, 4 px down),
///   the path's 16.5 px line centered in it; 25.5 px without the badge;
/// - the CLAUDE.md error bars (:182, :197, `py-2 text-xs`) 33 px; the
///   read-only notice (:187, `py-1.5 text-[11px]`) 29.5 px;
/// - the resolved view (:223-250): a scope's head (`py-1.5 text-[11px]`)
///   28.5 px, its "(file does not exist)" / "(empty)" line (`py-2`) 32.5,
///   an import's source line (`py-1 font-mono text-[10px]`) 23, its
///   "depth" after the source and a space (6 px in Geist Mono at 10 px);
/// - a file section's head (:294, :776, `py-2 text-xs`) 37 px, its `+`
///   (`h-5 w-5`) 8 px down and its text's 16 px lines 10 px down; the dir
///   line (:309, :790, `py-1 font-mono text-[10px]`) 24;
/// - the empty list line (:331, :812, `py-3 text-[11px]`) 40.5, the file
///   loading line (:364, :842) 40.5; "Pick a file" (:360, :838, `flex
///   h-full items-center … py-6`) the pane's height, its 16.5 px line in
///   the middle; the unparsed notice (:618, `py-2 text-[11px]`) 50 px
///   (two lines in the 287 px pane);
/// - the account note (:286, a `flex-col items-center justify-center
///   text-center text-[11px]` section): its two text runs and the
///   `<span>` between them are three flex items, so three centered 16.5
///   px lines, each as wide as its text (the edge spaces collapse), the
///   lead on two in a 300 px section, as wide as the section's content.
#[test]
fn the_bars_notices_heads_and_empty_lines_are_on_the_ts_s_lines() {
    // The project CLAUDE.md read-only and read through AGENTS.md, the local
    // one empty, a memory file without frontmatter, saves refused.
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[1].read_only = true;
    scopes[1].using_agents_fallback = true;
    scopes[1].path = Some(format!("{DEMO_CWD}/AGENTS.md"));
    scopes[3] = present(Scope::Local, "");
    data.set_scopes(scopes);
    data.put_file(Kind::Auto, "notes.md", "plain notes\n", 1.0);
    data.set_save_reply(Some(Reply::Failed {
        status: 500,
        error: "Couldn't save /x: EACCES (permission denied)".into(),
    }));
    let mut ui = open(&mut app, data);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };

    // The path bar with the badge, the read-only notice, a refused save.
    let md = "claudemd-section";
    b.at("claudemd-path-bar", md, 43., 28.);
    b.at_snapped("claudemd-path", "claudemd-path-bar", 5.25, 16.5);
    b.at("claudemd-agents-badge", "claudemd-path-bar", 4., 19.);
    b.at("claudemd-readonly-notice", md, 71., 29.5);
    b.ui.type_into(Slot::ClaudeMd, "x");
    b.ui.click("claudemd-save");
    b.at("claudemd-save-error", md, 100.5, 33.);

    // The file sections' heads and dir lines, and nothing picked.
    for sp in ["auto", "rules"] {
        let (section, head) = (format!("{sp}-section"), format!("{sp}-head"));
        let pane = format!("{sp}-detail");
        b.at(&head, &section, 0., 37.);
        b.at(&format!("{sp}-add"), &head, 8., 20.);
        b.at(&format!("{sp}-count"), &head, 10., 16.);
        b.at(&format!("{sp}-dir"), &section, 37., 24.);
        b.at(&format!("{sp}-pick"), &pane, 0., 803.);
        b.at_snapped(&format!("{sp}-pick-text"), &pane, 393.25, 16.5);
    }

    // The resolved view.
    b.ui.click("claudemd-resolved-toggle");
    b.at("claudemd-resolved-head-user", "claudemd-resolved", 0., 28.5);
    b.at(
        "claudemd-resolved-missing-project-claude",
        "claudemd-resolved-head-project-claude",
        28.5,
        32.5,
    );
    b.at(
        "claudemd-resolved-empty-local",
        "claudemd-resolved-head-local",
        28.5,
        32.5,
    );
    let source = "claudemd-segment-source-project-1";
    b.height(source, 23.);
    b.at("claudemd-segment-depth-project-1", source, 4., 15.);
    b.left("claudemd-segment-depth-project-1", source, 102.);

    // The unparsed file's notice, and a file loading.
    b.ui.click("auto-row-notes.md");
    b.at("auto-edit-unparsed-notice", "auto-edit-unparsed", 0., 50.);
    b.ui.data.fail_reads(true);
    b.ui.click("rules-row-style.md");
    b.at("rules-file-loading", "rules-detail", 0., 40.5);

    // No CLAUDE.md read and no lists: the bar without the badge, the
    // error bar, the heads' errors, the empty lines.
    let mut app = self::app();
    let data = FixtureMemoryData::demo();
    data.fail_claude_md(Some("HTTP 400"));
    data.fail_list(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    let mut wrong = std::mem::take(&mut b.wrong);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at("claudemd-path-bar", md, 43., 25.5);
    b.at("claudemd-path", "claudemd-path-bar", 4., 16.5);
    b.at("claudemd-error", md, 68.5, 33.);
    for sp in ["auto", "rules"] {
        let head = format!("{sp}-head");
        b.at(&head, &format!("{sp}-section"), 0., 37.);
        b.at(&format!("{sp}-error"), &head, 10., 16.);
        b.at(&format!("{sp}-empty"), &format!("{sp}-list"), 0., 40.5);
    }

    // The lists loading: the heads' "loading…".
    let mut app = self::app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data);
    wrong.append(&mut b.wrong);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    for sp in ["auto", "rules"] {
        b.at(&format!("{sp}-loading"), &format!("{sp}-head"), 10., 16.);
    }

    // The account side's note: three lines in the middle of the section,
    // and the lead on two in a 900 px window (the section at its 300 px).
    b.ui.data.release(Gate::List);
    b.ui.settle();
    b.ui.click("memory-scope-account");
    let section = "auto-section";
    b.at_snapped("auto-account-note-lead", section, 407.25, 16.5);
    b.at_snapped("auto-account-note-scope", section, 423.75, 16.5);
    b.at_snapped("auto-account-note-tail", section, 440.25, 16.5);
    for (line, width) in [("lead", 263.72), ("scope", 57.69), ("tail", 48.25)] {
        let line = format!("auto-account-note-{line}");
        b.middle(&line, section, 215.5);
        b.width(&line, width);
    }
    b.ui.cx.simulate_resize(size(px(900.), px(900.)));
    b.ui.settle();
    b.at("auto-account-note-lead", section, 399., 33.);
    b.at("auto-account-note-scope", section, 432., 16.5);
    b.at("auto-account-note-tail", section, 448.5, 16.5);
    for (line, width) in [("lead", 251.), ("scope", 57.69), ("tail", 48.25)] {
        let line = format!("auto-account-note-{line}");
        b.middle(&line, section, 149.5);
        b.width(&line, width);
    }

    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- U13f7: the header and its ScopeToggle on the TS's lines ----------------

impl Boxes<'_> {
    /// `selector`'s left edge `gap` px right of `prev`'s right edge.
    fn after(&mut self, selector: &str, prev: &str, gap: f32) {
        let got = f32::from(self.ui.bounds(selector).left() - self.ui.bounds(prev).right());
        if got != gap {
            self.wrong
                .push(format!("{selector} after {prev}: {got}; want {gap}"));
        }
    }
}

/// U13f7: the header (page.tsx:34-67, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist, in this 1440 px window with no SideNav),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:35, `flex items-center gap-1`: its icon and
///   text), the `·` (:38), "Memory" (:40) and the cwd (:43, `font-mono`)
///   are `text-xs`'s 16 px lines, 9.5 px down. The search (:53) is 26 px,
///   4.5 px down; its clear button (:56, `h-5 w-5`, `top-1/2
///   -translate-y-1/2`) 3 px down the search.
/// - the ScopeToggle (:36, `ml-2 inline-flex items-center rounded-md
///   border p-0.5 text-[10px]`): `text-[10px]` sets no line, so it keeps
///   `text-xs`'s unitless `calc(1 / 0.75)`, 13.33 px at 10 px. Its radios
///   (:49, :63, `px-2 py-0.5 font-medium`) are 17.33 px, 8.83 px down; the
///   toggle 23.33 px, 5.83 px down. Both where GPUI's 2x snap puts
///   Chromium's edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`), its icon and text `gap-1` apart;
///   `gap-3` between the pieces, 8 px more before the toggle and the cwd
///   (`ml-2`); the radios 3 px inside the toggle (its border and `p-0.5`)
///   and side by side, each its text and `px-2`; a text's box +1 px at
///   most (GPUI rounds a text's width up); the search at most 448 px
///   (`max-w-md`); the cwd at most 240 px (`max-w-[240px] truncate`).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    let head = "memory-header";
    let (toggle, ws, acct) = (
        "memory-scope-toggle",
        "memory-scope-workspace",
        "memory-scope-account",
    );
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("memory-chat-link", 9.5, 16.),
        ("memory-dot", 9.5, 16.),
        ("memory-title", 9.5, 16.),
        (toggle, 5.828_125, 23.328_125),
        (ws, 8.828_125, 17.328_125),
        (acct, 8.828_125, 17.328_125),
        ("memory-cwd", 9.5, 16.),
        ("memory-search", 4.5, 26.),
    ];
    // Workspace picked, the demo cwd (172.81 px), no query.
    b.at("memory-header", "memory-screen", 0., 36.);
    for (sel, top, height) in lines {
        b.at_snapped(sel, head, top, height);
    }
    b.left("memory-chat-link", head, 16.);
    // Chat: its 14 px icon, `gap-1` and the text.
    b.width("memory-chat-link", 44.031_25);
    b.width("memory-dot", 2.421_875);
    b.width("memory-title", 45.843_75);
    b.after("memory-dot", "memory-chat-link", 12.);
    // The `BookText` icon (14 px) between them.
    b.after("memory-title", "memory-dot", 12. + 14. + 12.);
    b.after(toggle, "memory-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.width(ws, 68.4375);
    b.width(acct, 55.031_25);
    let (t, a) = (b.ui.bounds(toggle), b.ui.bounds(acct));
    let inset = f32::from(t.right() - a.right());
    if inset != 3. {
        b.wrong
            .push(format!("{acct}: {inset} from the toggle's end; want 3"));
    }
    b.after("memory-cwd", toggle, 12. + 8.);
    b.width("memory-cwd", 172.8125);
    b.width("memory-search", 448.);

    // Account picked, a query (the clear button), a cwd past 240 px.
    let mut app = self::app();
    let long = "/Users/demo/src/a-rather-long-workspace-folder/claudius";
    let mut ui = open_at(&mut app, FixtureMemoryData::demo(), Some(long));
    let mut wrong = std::mem::take(&mut b.wrong);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.ui.click(acct);
    b.ui.type_into(Slot::Search, "user");
    for (sel, top, height) in lines {
        b.at_snapped(sel, head, top, height);
    }
    b.at("memory-search-clear", "memory-search", 3., 20.);
    b.width("memory-cwd", 240.);

    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- U50a: stale save conflict, CLAUDE_CONFIG_DIR naming, stranded & tilde --

#[test]
fn stale_memory_save_shows_conflict_banner_and_confirms_reload() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-row-user_role.md");
    assert!(ui.drawn("auto-edit"));

    // Simulate Claude rewriting the file on disk after the editor opened it.
    let updated_on_disk = claudius_memory::fixture::memory_md(
        "user_role",
        "senior engineer, prefers terse answers",
        MemoryType::User,
        "2026-12-14T22:00:00.000Z",
        "Rewritten on disk by Claude.\n",
    );
    ui.data.put_file(
        Kind::Auto,
        "user_role.md",
        &updated_on_disk,
        claudius_memory::types::now_ms() + 10_000.0,
    );

    // Editing and saving fails with 409 stale -> conflict banner with Reload.
    ui.type_into(Slot::AutoEditBody, "Local unsaved edit.\n");
    ui.click("auto-edit-save");
    assert!(ui.drawn("memory-save-conflict"));
    assert!(ui.drawn("memory-save-conflict-reload"));
    assert!(!ui.drawn("auto-edit-error"));

    // Clicking Reload while dirty opens the confirm dialog.
    ui.click("memory-save-conflict-reload");
    assert!(ui.drawn("memory-confirm"));
    // Cancelling keeps the draft and conflict banner.
    ui.click("memory-confirm-cancel");
    assert!(!ui.drawn("memory-confirm"));
    assert!(ui.drawn("memory-save-conflict"));
    assert_eq!(
        ui.field(Slot::AutoEditBody).as_deref(),
        Some("Local unsaved edit.\n")
    );

    // Confirming reloads the version on disk and clears the conflict.
    ui.click("memory-save-conflict-reload");
    assert!(ui.drawn("memory-confirm"));
    ui.click("memory-confirm-ok");
    assert!(!ui.drawn("memory-confirm"));
    assert!(!ui.drawn("memory-save-conflict"));
    assert_eq!(
        ui.field(Slot::AutoEditBody).as_deref(),
        Some("Rewritten on disk by Claude.\n")
    );
}

#[test]
fn user_tab_shows_config_dir_path_and_dismissible_stranded_notice() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0].path = Some("/Users/demo/.claude-work/CLAUDE.md".into());
    scopes[0].display_path = Some("~/.claude-work/CLAUDE.md".into());
    scopes[0].config_dir_display = Some("~/.claude-work".into());
    scopes[0].stranded_defaults = vec!["~/.claude/CLAUDE.md".into(), "~/.claude/rules".into()];
    data.set_scopes(scopes);

    let mut ui = open(&mut app, data);
    // Not shown on Workspace tab.
    assert!(!ui.drawn("claudemd-config-dir-notice"));

    // Switch to Account -> User tab shows the notice and custom display path.
    ui.click("memory-scope-account");
    assert!(ui.drawn("claudemd-config-dir-notice"));
    assert!(ui.drawn("claudemd-config-dir-notice-dismiss"));
    assert!(!ui.drawn("claudemd-config-dir-tilde-notice"));
    ui.page(|p| {
        assert_eq!(
            p.claude_md.active_path_display(),
            "~/.claude-work/CLAUDE.md"
        );
        assert_eq!(
            p.claude_md.scope_hint(Scope::User),
            "~/.claude-work/CLAUDE.md"
        );
    });

    // Dismissing hides the notice and emits the persistence event.
    ui.click("claudemd-config-dir-notice-dismiss");
    assert!(!ui.drawn("claudemd-config-dir-notice"));
    assert!(
        ui.events
            .lock()
            .unwrap()
            .contains(&MemoryEvent::DismissConfigDirNotice(
                "~/.claude-work".into()
            ))
    );

    // Toggling Workspace -> Account keeps it dismissed for the same folder.
    ui.click("memory-scope-workspace");
    ui.click("memory-scope-account");
    assert!(!ui.drawn("claudemd-config-dir-notice"));
}

#[test]
fn config_dir_tilde_shows_warning_and_locks_user_editor() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0].config_dir_tilde = Some(claudius_memory::types::ConfigDirTilde {
        value: "~/claude-work".into(),
        suggested: Some("/Users/demo/claude-work".into()),
    });
    scopes[0].editable = Some(false);
    scopes[0].read_only_reason = Some(claudius_memory::types::TILDE_READ_ONLY_REASON.into());
    scopes[0].stranded_defaults = vec!["~/.claude/CLAUDE.md".into()];
    data.set_scopes(scopes);

    let mut ui = open(&mut app, data);
    assert!(!ui.drawn("claudemd-config-dir-tilde-notice"));

    ui.click("memory-scope-account");
    assert!(ui.drawn("claudemd-config-dir-tilde-notice"));
    assert!(ui.drawn("claudemd-encoding-notice"));
    assert!(!ui.drawn("claudemd-config-dir-notice"));

    let before = ui.page(|p| p.claude_md.draft.clone());
    ui.type_into(Slot::ClaudeMd, "should not stick");
    ui.page(|p| {
        assert_eq!(p.claude_md.draft, before);
        assert!(!p.claude_md.dirty);
        assert!(!p.claude_md.can_save());
    });
}

/// cc-parity-2.1.335-claudemd-encoding.spec.ts (:111-147) over the spec's
/// own `GET /api/claudemd` answer (:61-84), read as the transport reads it
/// (`read_claude_md`): the project CLAUDE.md in Windows-1252 is the
/// Workspace scope's first tab, its reason shows over the editor, typed
/// keys don't reach the editor or the draft, and Save stays off; the
/// Local tab is editable with no notice, and the notice is back on
/// Project. The notice's text is the model's (the view draws it).
#[test]
fn the_spec_s_windows_1252_project_file_opens_read_only_and_local_stays_editable() {
    use claudius_memory::data::read_claude_md;
    use claudius_transport::Response;
    use serde_json::json;

    // :26-31
    const CWD: &str = DEMO_CWD;
    const CONTENT: &str = "# Caf\u{e9} conventions\n\n- Keep r\u{e9}sum\u{e9} exports in docs/\n- Use the na\u{ef}ve parser only for tests\n";
    const REASON: &str = "This CLAUDE.md isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK). Claudius opens it read-only so saving can't corrupt it.";
    let res = |body: serde_json::Value| Response {
        status: 200,
        headers: Default::default(),
        body: body.to_string().into_bytes().into(),
    };
    // :61-84
    let fresh = |scope: &str, path: String| {
        json!({
            "scope": scope, "path": path, "exists": false, "content": "", "writable": true,
            "encoding": "utf-8", "encodingLabel": "UTF-8", "editable": true,
        })
    };
    let mut user = fresh("user", "~/.claude/CLAUDE.md".into());
    user["displayPath"] = json!("~/.claude/CLAUDE.md");
    let scopes = json!({
        "cwd": CWD,
        "scopes": [
            user,
            {
                "scope": "project",
                "path": format!("{CWD}/CLAUDE.md"),
                "exists": true,
                "content": CONTENT,
                "writable": true,
                "encoding": "unsupported",
                "encodingLabel": "non-UTF-8",
                "editable": false,
                "readOnlyReason": REASON,
            },
            fresh("project-claude", format!("{CWD}/.claude/CLAUDE.md")),
            fresh("local", format!("{CWD}/CLAUDE.local.md")),
        ],
    });
    // :40-59, the `resolved=1` answer.
    let resolved = json!({
        "cwd": CWD,
        "scopes": [
            {"scope": "user", "path": "~/.claude/CLAUDE.md", "exists": false, "segments": []},
            {
                "scope": "project",
                "path": format!("{CWD}/CLAUDE.md"),
                "exists": true,
                "segments": [{"scope": "import", "source": "(inline)", "content": CONTENT, "depth": 0}],
            },
            {"scope": "project-claude", "path": format!("{CWD}/.claude/CLAUDE.md"), "exists": false, "segments": []},
            {"scope": "local", "path": format!("{CWD}/CLAUDE.local.md"), "exists": false, "segments": []},
        ],
        "totalChars": CONTENT.chars().count(),
    });
    let read = read_claude_md(&res(scopes), &res(resolved)).expect("the spec's answer reads");
    assert_eq!(read.scopes.len(), 4);
    let data = FixtureMemoryData::demo();
    data.set_scopes(read.scopes);

    let mut app = app();
    let mut ui = open(&mut app, data);
    // :126-127: Project CLAUDE.md is the Workspace scope's first tab.
    assert!(ui.drawn("claudemd-tab-project"));
    assert_eq!(ui.page(|p| p.claude_md.active), Scope::Project);
    // :129-131
    assert!(ui.drawn("claudemd-encoding-notice"));
    assert_eq!(
        ui.page(|p| p.claude_md.encoding_notice()).as_deref(),
        Some(REASON)
    );
    // :133-135
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some(CONTENT));
    assert!(ui.page(|p| p.claude_md.encoding_locked()));
    // :136-140: a key typed into the focused editor changes neither it nor
    // the draft, so Save never enables.
    ui.click("claudemd-editor");
    ui.keys("x");
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some(CONTENT));
    ui.page(|p| {
        assert_eq!(p.claude_md.draft, CONTENT);
        assert!(!p.claude_md.dirty);
        assert!(!p.claude_md.can_save());
    });
    assert!(ui.drawn("claudemd-save"));
    // :142-145: other scopes stay editable and show no notice.
    ui.click("claudemd-tab-local");
    assert_eq!(ui.page(|p| p.claude_md.active), Scope::Local);
    assert!(!ui.drawn("claudemd-encoding-notice"));
    assert!(!ui.page(|p| p.claude_md.encoding_locked()));
    ui.click("claudemd-editor");
    ui.keys("x");
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some("x"));
    ui.page(|p| {
        assert_eq!(p.claude_md.draft, "x");
        assert!(p.claude_md.can_save());
    });
    // :146-147. The typed "x" goes with a yes.
    ui.click("claudemd-tab-project");
    ui.click("memory-confirm-ok");
    assert!(ui.drawn("claudemd-encoding-notice"));
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some(CONTENT));
    assert!(
        ui.data
            .calls()
            .iter()
            .all(|c| !matches!(c, Call::SaveClaudeMd { .. }))
    );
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
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.search("TEST", window, cx));
    });
    ui.settle();
    let at = |v: gpui::Pixels| f32::from(v);
    let field = ui.cx.debug_bounds("memory-search").unwrap();
    let icon = ui.cx.debug_bounds("memory-search-icon").unwrap();
    let clear = ui.cx.debug_bounds("memory-search-clear").unwrap();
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

/// GP37: drawing the page again copies none of its texts. What is left is the
/// field's own accessible value, which it gives out only in a test build or
/// with VoiceOver on: 5 copies a draw.
#[test]
fn ten_draws_copy_no_field_text() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    let text = format!("{}\n", "A line of notes. ".repeat(30)).repeat(1_000);
    ui.type_into(Slot::ClaudeMd, &text);
    assert_eq!(ui.field(Slot::ClaudeMd).as_deref(), Some(text.as_str()));
    let copies = big_copies::of_at_least(text.len(), || {
        for _ in 0..10 {
            ui.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    });
    assert!(copies <= 10 * 5, "{copies} copies of the text");
}

/// Drags over `selector` from its first character past its last:
/// what Cmd+C copies.
fn drag_copy(cx: &mut VisualTestContext, selector: &'static str) -> String {
    let b = cx.debug_bounds(selector).expect("on screen");
    let end = b.bottom_right() - point(px(1.), px(2.));
    cx.simulate_mouse_down(
        b.origin + point(px(0.), px(2.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(gpui_kit::base::TextSelection::selected_text)
}

/// GF269: an error cut at the header's edge is copied whole.
#[test]
fn the_lists_errors_are_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.fail_list(Some(&long));
    let mut ui = open(&mut app, data);
    for section in ["auto-error", "rules-error"] {
        assert_eq!(drag_copy(&mut ui.cx, section), long, "{section}");
    }
}
