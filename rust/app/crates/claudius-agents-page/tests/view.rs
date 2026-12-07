//! The Agents page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount, the list with its model, tools and
//! meta badges, the descriptions' two-line clamp, the empty and error states, "loading…", the search, the
//! scope toggle (no re-read), opening an agent, the isolation toggle (the
//! textarea follows), save (the PUT it sends, a refusal's error), delete
//! (its confirm and the DELETE), create with a refused name (the TS alert)
//! and with a good one, the SDK banner's states, and the Chat link.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_agents_page::AgentsData;
use claudius_agents_page::data::{LoadedReply, Reply};
use claudius_agents_page::fixture::{Call, DEMO_CWD, DEMO_SESSION, FixtureAgentsData, Gate};
use claudius_agents_page::page::{AgentsPage, Dialog};
use claudius_agents_page::types::{AgentScope, template_for};
use claudius_agents_page::view::{AgentsEvent, AgentsScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<AgentsScreen>,
    data: FixtureAgentsData,
    events: Arc<Mutex<Vec<AgentsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureAgentsData) -> Ui {
    let agents: Arc<dyn AgentsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| AgentsScreen::new(agents, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &AgentsEvent, _| {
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

    fn page<T>(&mut self, f: impl FnOnce(&AgentsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut AgentsScreen, &mut gpui::Window, &mut gpui::Context<AgentsScreen>),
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

    fn editor_text(&mut self) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).editor_text(cx))
    }

    fn lists(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::List { .. }))
            .count()
    }
}

#[test]
fn mounting_reads_the_list_the_sessions_and_the_sdks_agents() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::List {
                cwd: DEMO_CWD.into()
            },
            Call::Sessions,
            Call::SessionAgents {
                id: DEMO_SESSION.into()
            },
        ]
    );
    ui.page(|p| {
        assert!(!p.loading);
        assert_eq!(p.error, None);
        assert_eq!(p.active, None);
    });
    assert!(ui.drawn("agents-header"));
    assert!(ui.drawn("agents-count"));
    assert!(!ui.drawn("agents-loading"));
    assert!(!ui.drawn("agent-editor-error"));
    // Nothing is opened on its own.
    assert!(ui.drawn("agents-pick"));
    assert!(!ui.drawn("agent-editor"));
}

#[test]
fn the_list_shows_the_project_scope_with_models_tools_and_badges() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    assert_eq!(
        ui.rows(),
        ["code-reviewer", "migration-engineer", "test-runner"]
    );
    assert_eq!(ui.page(|p| p.total_files()), 3);
    for k in [
        "agent-row-project-code-reviewer",
        "agent-row-model-project-code-reviewer",
        "agent-meta-badges-project-code-reviewer",
        // Seven tools: five chips and "+2".
        "agent-row-more-tools-project-migration-engineer",
        "agent-meta-badge-project-test-runner-0",
        "agents-scope-count-project",
        "agents-new-project",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    // No model on test-runner, four tools on code-reviewer.
    assert!(!ui.drawn("agent-row-model-project-test-runner"));
    assert!(!ui.drawn("agent-row-more-tools-project-code-reviewer"));
    assert!(!ui.drawn("agent-row-user-docs-writer"));
    let badges = ui.page(|p| {
        p.visible_scopes()[0]
            .files
            .iter()
            .map(|f| f.meta_badges())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        badges,
        [
            vec!["effort high", "\u{2264}20 turns"],
            vec!["worktree", "compact@120k", "acceptEdits", "1 skill"],
            vec![
                "background",
                "no CLAUDE.md",
                "mem:project",
                "cache 1h",
                "1 mcp"
            ],
        ]
    );
}

/// `line-clamp-2` (page.tsx:440, U36c): a description longer than two
/// lines in the 288 px list ends its second in "…", after the start of the
/// text; one that fits is drawn whole, with no "…".
#[test]
fn a_long_description_ends_its_second_line_in_an_ellipsis() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    let mut full = |name: &str| {
        ui.page(|p| {
            p.visible_scopes()[0]
                .files
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.description())
                .unwrap()
        })
    };
    let (long, short, other) = (
        full("code-reviewer"),
        full("migration-engineer"),
        full("test-runner"),
    );
    let drawn = |ui: &mut Ui, name: &str| {
        let screen = ui.screen.clone();
        ui.cx
            .read(|cx| screen.read(cx).drawn_description(AgentScope::Project, name))
            .unwrap_or_else(|| panic!("{name}'s description isn't drawn"))
    };

    let cut = drawn(&mut ui, "code-reviewer");
    assert_eq!(cut.lines().count(), 2, "{cut:?}");
    let kept = cut
        .strip_suffix('\u{2026}')
        .unwrap_or_else(|| panic!("no ellipsis: {cut:?}"))
        .replace('\n', "");
    assert!(
        long.starts_with(&kept) && kept.len() + 10 < long.len(),
        "{kept:?} of {long:?}"
    );
    // The second line has words of its own, not just the "…".
    assert!(cut.lines().nth(1).unwrap().len() > 10, "{cut:?}");

    for (name, text) in [("migration-engineer", short), ("test-runner", other)] {
        let whole = drawn(&mut ui, name);
        assert_eq!(whole, text, "{name}");
        assert!(!whole.contains('\u{2026}'), "{name}: {whole:?}");
    }
    // A row without a description draws none, and a row the search hides
    // is no longer drawn.
    assert_eq!(
        ui.cx.read(|cx| ui
            .screen
            .read(cx)
            .drawn_description(AgentScope::Project, "nope")),
        None
    );
    ui.screen(|s, w, cx| s.search("migrations", w, cx));
    assert_eq!(ui.rows(), ["migration-engineer"]);
    assert_eq!(
        ui.cx.read(|cx| ui
            .screen
            .read(cx)
            .drawn_description(AgentScope::Project, "code-reviewer")),
        None
    );
}

#[test]
fn the_account_side_shows_the_user_scope_without_re_reading() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agent-row-project-code-reviewer");
    ui.click("agents-scope-account");
    assert_eq!(ui.lists(), 1);
    assert_eq!(ui.rows(), ["docs-writer", "explainer"]);
    assert_eq!(ui.page(|p| p.total_files()), 2);
    assert!(ui.drawn("agent-row-user-docs-writer"));
    assert!(!ui.drawn("agent-row-project-code-reviewer"));
    // The opened project agent stays open.
    assert!(ui.drawn("agent-editor"));
    assert_eq!(
        ui.page(|p| p.active.as_ref().unwrap().name.clone()),
        "code-reviewer"
    );
    ui.click("agents-scope-workspace");
    assert_eq!(ui.lists(), 1);
    assert_eq!(ui.rows().len(), 3);
}

#[test]
fn an_empty_workspace_says_no_agents_yet() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::empty());
    assert!(ui.drawn("agents-empty-project"));
    assert!(ui.drawn("agents-pick"));
    assert_eq!(
        ui.page(|p| (p.total_files(), p.empty_line())),
        (0, "No agents yet.")
    );
    // No live session: the banner's hint, no SDK read.
    assert!(ui.drawn("agents-banner-no-session"));
    assert!(
        !ui.data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::SessionAgents { .. }))
    );
}

#[test]
fn a_failed_read_shows_its_error_in_the_header() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.fail_list(Some("HTTP 400"));
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("agent-editor-error"));
    assert_eq!(ui.page(|p| p.error.clone()), Some("HTTP 400".into()));
    // Refresh clears it once the read answers.
    data.fail_list(None);
    ui.click("agents-refresh");
    assert!(!ui.drawn("agent-editor-error"));
    assert_eq!(ui.rows().len(), 3);
}

#[test]
fn loading_shows_until_the_read_answers() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("agents-loading"));
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("agents-loading"));
}

#[test]
fn the_search_filters_rows_and_says_no_agents_match() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.screen(|s, w, cx| s.search("  MIGRATIONS ", w, cx));
    assert_eq!(ui.rows(), ["migration-engineer"]);
    assert_eq!(ui.page(|p| p.total_files()), 3);
    assert!(ui.drawn("agents-search-clear"));
    // A tool, a model.
    ui.screen(|s, w, cx| s.search("webfetch", w, cx));
    assert_eq!(ui.rows(), ["migration-engineer"]);
    ui.screen(|s, w, cx| s.search("opus", w, cx));
    assert_eq!(ui.rows(), ["code-reviewer"]);
    ui.screen(|s, w, cx| s.search("kubernetes", w, cx));
    assert!(ui.rows().is_empty());
    assert!(ui.drawn("agents-empty-project"));
    assert_eq!(ui.page(|p| p.empty_line()), "No agents match.");
    ui.click("agents-search-clear");
    assert_eq!(ui.rows().len(), 3);
    assert!(!ui.drawn("agents-search-clear"));
}

#[test]
fn opening_an_agent_puts_its_file_in_the_editor() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    let mut ui = open(&mut app, data.clone());
    // No agent open, no editor field.
    assert!(ui.drawn("agents-pick"));
    assert_eq!(ui.editor_text(), None);
    ui.click("agent-row-project-code-reviewer");
    assert!(ui.drawn("agent-editor"));
    assert!(ui.drawn("agent-editor-textarea"));
    assert!(ui.drawn("agent-isolation-toggle"));
    let raw = data
        .files()
        .into_iter()
        .find(|f| f.name == "code-reviewer")
        .unwrap()
        .raw;
    assert_eq!(ui.editor_text().as_deref(), Some(raw.as_str()));
    ui.page(|p| {
        assert_eq!(p.draft, raw);
        assert!(!p.dirty);
        assert!(!p.isolated());
    });
    // Another agent replaces the text.
    ui.click("agent-row-project-migration-engineer");
    assert!(ui.page(|p| p.isolated()));
    assert!(
        ui.editor_text()
            .unwrap()
            .starts_with("---\nname: migration-engineer\n")
    );
}

#[test]
fn the_isolation_toggle_edits_the_text_and_enables_save() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agent-row-project-code-reviewer");
    assert!(!ui.page(|p| p.can_save()));
    ui.click("agent-isolation-toggle");
    ui.page(|p| {
        assert!(p.isolated());
        assert!(p.dirty);
        assert!(p.draft.contains("maxTurns: 20\nisolation: worktree\n---\n"));
    });
    let text = ui.editor_text().unwrap();
    assert_eq!(text, ui.page(|p| p.draft.clone()));
    // Typing after the toggle keeps going from its text.
    ui.screen(|s, w, cx| s.edit(&format!("{text}More.\n"), w, cx));
    assert!(ui.page(|p| p.draft.ends_with("More.\n")));
    ui.click("agent-isolation-toggle");
    assert!(!ui.page(|p| p.isolated()));
    assert!(!ui.editor_text().unwrap().contains("isolation: worktree"));
    assert!(ui.editor_text().unwrap().ends_with("More.\n"));
}

#[test]
fn save_sends_the_put_with_the_draft_then_re_reads() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("agent-row-project-test-runner");
    // Not dirty: Save does nothing.
    ui.click("agent-save-button");
    assert_eq!(ui.data.calls().len(), 3);
    let raw = "---\nname: test-runner\ndescription: Edited.\n---\n\nRun it.\n";
    ui.screen(|s, w, cx| s.edit(raw, w, cx));
    assert!(ui.page(|p| p.can_save()));
    data.clear_calls();
    ui.click("agent-save-button");
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Put {
                scope: AgentScope::Project,
                cwd: DEMO_CWD.into(),
                name: "test-runner".into(),
                raw: raw.into(),
            },
            Call::List {
                cwd: DEMO_CWD.into()
            },
        ]
    );
    ui.page(|p| {
        assert!(!p.dirty);
        assert_eq!(p.draft, raw);
        assert_eq!(p.active_file().unwrap().raw, raw);
    });
    assert!(!ui.page(|p| p.can_save()));
}

#[test]
fn a_refused_save_shows_the_routes_error() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_put_reply(Some(Reply::Failed {
        status: 400,
        error: Some(json!(
            "agent name cannot contain ':' \u{2014} reserved for plugin namespacing"
        )),
    }));
    let mut ui = open(&mut app, data);
    ui.click("agent-row-project-test-runner");
    ui.screen(|s, w, cx| s.edit("---\nname: a:b\n---\n", w, cx));
    ui.click("agent-save-button");
    assert_eq!(
        ui.page(|p| p.error.clone()),
        Some("agent name cannot contain ':' \u{2014} reserved for plugin namespacing".into())
    );
    assert!(ui.drawn("agent-editor-error"));
    assert!(ui.page(|p| p.can_save()));
}

#[test]
fn delete_confirms_then_sends_the_delete_and_closes_the_agent() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("agent-row-project-test-runner");
    ui.click("agent-delete-button");
    assert!(ui.drawn("agents-confirm"));
    assert_eq!(
        ui.page(|p| p.dialog.clone()),
        Some(Dialog::Delete {
            message: "Delete agent \"test-runner\" from Project (.claude/agents)?".into(),
            scope: AgentScope::Project,
            name: "test-runner".into(),
        })
    );
    ui.click("agents-confirm-cancel");
    assert!(!ui.drawn("agents-confirm"));
    assert_eq!(ui.data.calls().len(), 3);
    ui.click("agent-delete-button");
    data.clear_calls();
    ui.click("agents-confirm-ok");
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Delete {
                scope: AgentScope::Project,
                cwd: DEMO_CWD.into(),
                name: "test-runner".into(),
            },
            Call::List {
                cwd: DEMO_CWD.into()
            },
        ]
    );
    assert!(!ui.drawn("agent-row-project-test-runner"));
    assert!(ui.drawn("agents-pick"));
    // The closed agent's field goes with it.
    assert_eq!(ui.editor_text(), None);
    assert_eq!(ui.page(|p| p.active.clone()), None);
    assert!(!data.files().iter().any(|f| f.name == "test-runner"));
}

#[test]
fn a_refused_delete_shows_nothing_and_keeps_the_agent() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_delete_reply(Some(Reply::Failed {
        status: 404,
        error: Some(json!("not found")),
    }));
    let mut ui = open(&mut app, data);
    ui.click("agent-row-project-test-runner");
    ui.click("agent-delete-button");
    ui.click("agents-confirm-ok");
    assert_eq!(ui.page(|p| p.error.clone()), None);
    assert!(ui.drawn("agent-editor"));
    assert_eq!(ui.lists(), 1);
}

#[test]
fn create_with_an_invalid_name_shows_the_ts_alert() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agents-new-project");
    assert!(ui.drawn("agents-prompt"));
    assert!(ui.drawn("agents-prompt-input"));
    ui.screen(|s, w, cx| s.fill_prompt("my agent", w, cx));
    ui.click("agents-prompt-ok");
    assert!(!ui.drawn("agents-prompt"));
    assert!(ui.drawn("agents-alert"));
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
    ui.click("agents-alert-ok");
    assert!(!ui.drawn("agents-alert"));
}

#[test]
fn create_cancelled_sends_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agents-new-project");
    ui.click("agents-prompt-cancel");
    assert!(!ui.drawn("agents-prompt"));
    assert_eq!(ui.data.calls().len(), 3);
}

#[test]
fn create_writes_the_template_then_opens_the_new_agent() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("agents-new-project");
    data.clear_calls();
    // The default answer is `my-agent`.
    ui.click("agents-prompt-ok");
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Put {
                scope: AgentScope::Project,
                cwd: DEMO_CWD.into(),
                name: "my-agent".into(),
                raw: template_for("my-agent"),
            },
            Call::List {
                cwd: DEMO_CWD.into()
            },
        ]
    );
    assert!(ui.drawn("agent-row-project-my-agent"));
    assert_eq!(
        ui.page(|p| p.active.as_ref().unwrap().name.clone()),
        "my-agent"
    );
    assert_eq!(ui.editor_text(), Some(template_for("my-agent")));
}

#[test]
fn a_refused_create_does_nothing_visible() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_put_reply(Some(Reply::Failed {
        status: 400,
        error: Some(json!("invalid agent name")),
    }));
    let mut ui = open(&mut app, data);
    ui.click("agents-new-project");
    ui.click("agents-prompt-ok");
    assert_eq!(ui.page(|p| p.error.clone()), None);
    assert_eq!(ui.page(|p| p.active.clone()), None);
    assert_eq!(ui.lists(), 1);
}

#[test]
fn the_banner_toggles_the_sdks_list() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    assert!(ui.drawn("agents-loaded-toggle"));
    assert!(!ui.drawn("agents-loaded-list"));
    ui.click("agents-loaded-toggle");
    assert!(ui.drawn("agents-loaded-list"));
    assert!(ui.drawn("agents-loaded-Explore"));
    assert!(ui.drawn("agents-loaded-general-purpose"));
    ui.click("agents-loaded-toggle");
    assert!(!ui.drawn("agents-loaded-list"));
}

#[test]
fn the_banner_says_none_for_an_empty_sdk_list() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_session_agents(LoadedReply::Agents(vec![]));
    let mut ui = open(&mut app, data);
    ui.click("agents-loaded-toggle");
    assert!(ui.drawn("agents-loaded-none"));
}

#[test]
fn the_banner_shows_loading_then_an_error() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.hold(Gate::SessionAgents);
    data.set_session_agents(LoadedReply::Error("session not active".into()));
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("agents-banner-loading"));
    data.release(Gate::SessionAgents);
    ui.settle();
    assert!(ui.drawn("agents-banner-error"));
    assert!(!ui.drawn("agents-banner-loading"));
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agents-chat-link");
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        vec![AgentsEvent::Navigate("/".into())]
    );
}

#[test]
fn the_same_workspace_again_keeps_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.click("agent-row-project-test-runner");
    ui.screen(|s, _, cx| s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx));
    assert_eq!(ui.data.calls().len(), 3);
    assert_eq!(
        ui.page(|p| p.active.as_ref().unwrap().name.clone()),
        "test-runner"
    );
}

#[test]
fn a_reply_to_an_earlier_workspace_is_dropped() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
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
        // The other workspace's own live session.
        assert!(p.loaded_agents.is_some());
    });
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("agents-header"));
    ui.screen(|s, _, cx| s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx));
    assert_eq!(ui.lists(), 2);
    assert!(ui.drawn("agents-header"));
}
