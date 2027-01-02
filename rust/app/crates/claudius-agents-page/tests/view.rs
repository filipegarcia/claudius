//! The Agents page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount, the list with its model, tools and
//! meta badges, the descriptions' two-line clamp, the empty and error states, "loading…", the search, the
//! scope toggle (no re-read), opening an agent, the isolation toggle (the
//! textarea follows), save (the PUT it sends, a refusal's error), delete
//! (its confirm and the DELETE), create with a refused name (the TS alert)
//! and with a good one, the SDK banner's states, the Chat link, the
//! header and its scope toggle on the TS's lines (U13d4), and the mount
//! rule: another workspace is a new page even over the same root, the same
//! workspace over a moved root keeps it (U21p6i4). macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};

use claudius_agents_page::AgentsData;
use claudius_agents_page::RouteInfo;
use claudius_agents_page::data::{LoadedReply, Reply};
use claudius_agents_page::fixture::{
    Call, DEMO_CWD, DEMO_SESSION, DEMO_WORKSPACE, FixtureAgentsData, Gate, agent, demo_route,
    loaded,
};
use claudius_agents_page::page::{AgentsPage, Dialog};
use claudius_agents_page::types::{AgentScope, IaScope, template_for};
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

    fn page<T>(&mut self, f: impl FnOnce(&AgentsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn sync(&mut self, route: Option<RouteInfo>) {
        self.screen(|s, _, cx| s.sync(route, ThemeName::Dark, cx));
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
/// text; one that fits is drawn whole, with no "…". The second line keeps
/// its own words before the "…", as Chromium draws the TS markup at the
/// list's 264 px (U36c2; GPUI's own clamp drew "…and API-co…").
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
    assert_eq!(
        cut,
        "Independent code review on the current branch: reads \n\
         the diff, surfaces correctness, performance and API-\u{2026}"
    );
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
            cwd: DEMO_CWD.into(),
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

/// GF904: a description's line breaks are spaces, as in a browser.
#[test]
fn a_loaded_agent_s_description_is_one_line() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_session_agents(LoadedReply::Agents(vec![
        loaded("one", None, Some("first second")),
        loaded(
            "ten",
            None,
            Some("first\nsecond\n\nthird\n- a\n- b\n- c\n- d\n- e\nend"),
        ),
    ]));
    let mut ui = open(&mut app, data);
    ui.click("agents-loaded-toggle");
    let mut height = |id| ui.cx.debug_bounds(id).expect("drawn").size.height;
    assert_eq!(height("agents-loaded-ten"), height("agents-loaded-one"));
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
    ui.sync(Some(demo_route()));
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
        // The other workspace's own live session.
        assert!(p.loaded_agents.is_some());
    });
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.sync(None);
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("agents-header"));
    ui.sync(Some(demo_route()));
    assert_eq!(ui.lists(), 2);
    assert!(ui.drawn("agents-header"));
}

/// Another workspace (the fixture's other one, with its own live session).
const OTHER_WORKSPACE: &str = "wks_7b41e05c92aa";
/// Its root, and the fixture's other live session's.
const OTHER_CWD: &str = "/Users/demo/src/other";
const OTHER_SESSION: &str = "a1b2c3d4-0000-4000-8000-000000000001";
/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";

/// The demo workspace over `cwd` (its root moved by another client).
fn moved_route(cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: cwd.into(),
    }
}

/// Another workspace over the same root is a new page, as its document is
/// in the TS (`select`, useWorkspaces.ts:157-181; `createWorkspace` lets
/// two workspaces share a root, workspaces-store.ts:385-413): the scope
/// toggle, the search and the open agent start over, and it reads again.
/// The same workspace's frames keep it (U21p6i4).
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    let twin = || RouteInfo {
        workspace: TWIN_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    };
    let state = |ui: &mut Ui| {
        ui.page(|p| {
            (
                p.ia_scope,
                p.query.clone(),
                p.active.as_ref().map(|a| a.name.clone()),
            )
        })
    };
    ui.click("agent-row-project-test-runner");
    ui.screen(|s, w, cx| s.search("test", w, cx));
    let mine = state(&mut ui);
    assert_eq!(mine.2.as_deref(), Some("test-runner"));
    ui.sync(Some(demo_route()));
    assert_eq!(state(&mut ui), mine);
    assert_eq!(ui.lists(), 1);

    // The twin's page: a new one, over the same root.
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    assert_eq!(state(&mut ui), (IaScope::Workspace, String::new(), None));
    assert!(!ui.drawn("agents-search-clear"));
    assert_eq!(ui.lists(), 2);
    ui.click("agents-scope-account");
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
    assert_eq!(ui.lists(), 2);

    // Back on claudius's: a new page again.
    ui.sync(Some(demo_route()));
    assert_eq!(state(&mut ui), (IaScope::Workspace, String::new(), None));
    assert_eq!(ui.lists(), 3);
}

/// The same workspace over a new root keeps the page, as the TS's stays
/// mounted once `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136),
/// and runs its `[cwd]` code again (U21p6i4): the render-phase reset
/// (page.tsx:146-158: no agent open, no SDK banner state), the read
/// (page.tsx:80) and the session lookup for the new root (page.tsx:111).
/// The scope toggle and the search stay.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    let mut ui = open(&mut app, data.clone());
    ui.click("agents-scope-account");
    ui.click("agents-scope-workspace");
    ui.click("agents-scope-account");
    ui.screen(|s, w, cx| s.search("e", w, cx));
    let shown = ui.rows();
    assert!(!shown.is_empty());
    ui.click(&format!("agent-row-user-{}", shown[0]));
    ui.screen(|s, w, cx| s.edit("mine", w, cx));
    ui.click("agents-loaded-toggle");
    ui.page(|p| {
        assert!(p.dirty && p.show_loaded && p.active.is_some());
        assert_eq!(p.session_id, Some(json!(DEMO_SESSION)));
    });
    data.clear_calls();

    // The same root again: nothing.
    ui.sync(Some(demo_route()));
    assert_eq!(data.calls(), []);

    ui.sync(Some(moved_route(OTHER_CWD)));
    assert_eq!(
        data.calls(),
        [
            Call::List {
                cwd: OTHER_CWD.into()
            },
            Call::Sessions,
            Call::SessionAgents {
                id: OTHER_SESSION.into()
            },
        ]
    );
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        // Kept.
        assert_eq!(p.ia_scope, IaScope::Account);
        assert_eq!(p.query, "e");
        // Reset.
        assert_eq!(p.active, None);
        assert_eq!(p.draft, "");
        assert!(!p.dirty && !p.show_loaded && !p.loading);
        assert_eq!(p.error, None);
        assert_eq!(p.session_id, Some(json!(OTHER_SESSION)));
    });
    assert_eq!(ui.rows(), shown);
    assert!(ui.drawn("agents-search-clear"));
    assert!(ui.drawn("agents-pick"));
    assert!(!ui.drawn("agent-editor"));
    assert_eq!(ui.editor_text(), None);

    // Its frames keep it.
    data.clear_calls();
    ui.sync(Some(moved_route(OTHER_CWD)));
    assert_eq!(data.calls(), []);
}

/// A read and an SDK list sent over the root the page has left are
/// dropped when they land late (U21p6i4): the lookup's `cancelled`
/// (page.tsx:111-138), and a list reply that would show the old root's
/// agents (`refresh` has no abort, page.tsx:80-95).
#[test]
fn a_reply_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.set_sessions(Ok(json!([{"id": DEMO_SESSION, "cwd": DEMO_CWD}])));
    data.hold(Gate::List);
    data.hold(Gate::SessionAgents);
    let mut ui = open(&mut app, data.clone());
    ui.page(|p| assert!(p.loading && p.loaded_agents.is_none()));

    // The root moves to one with no live session.
    ui.sync(Some(moved_route(OTHER_CWD)));
    data.fail_list_in(DEMO_CWD, "HTTP 400");
    data.release(Gate::List);
    data.release(Gate::SessionAgents);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.error, None);
        assert!(!p.loading);
        assert_eq!(p.session_id, None);
        assert_eq!(p.loaded_agents, None);
    });
    assert!(!ui.drawn("agent-editor-error"));
    assert!(ui.drawn("agents-banner-no-session"));
}

/// A sessions read sent before the root moved is dropped when it lands
/// late (U21p6i11; the lookup's `cancelled`, page.tsx:111-138): it neither
/// overwrites the new root's session/banner nor starts a stale SDK read.
#[test]
fn a_sessions_reply_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.hold(Gate::Sessions);
    let mut ui = open(&mut app, data.clone());
    ui.page(|p| assert_eq!(p.session_id, None));

    // The root moves while the first sessions read is still in flight.
    ui.sync(Some(moved_route(OTHER_CWD)));
    // The new root's lookup lands first and loads its SDK agents.
    data.release_newest(Gate::Sessions);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.cwd(), OTHER_CWD);
        assert_eq!(p.session_id, Some(json!(OTHER_SESSION)));
        assert!(p.loaded_agents.is_some());
        assert_eq!(p.loaded_error, None);
    });
    assert!(ui.drawn("agents-loaded-toggle"));

    // The old root's lookup now lands with a different session for OTHER_CWD:
    // its stale ticket drops it without overwriting the banner or calling the SDK.
    data.clear_calls();
    data.set_sessions(Ok(json!([{"id": "stale-session", "cwd": OTHER_CWD}])));
    data.release(Gate::Sessions);
    ui.settle();
    assert_eq!(data.calls(), []);
    ui.page(|p| {
        assert_eq!(p.session_id, Some(json!(OTHER_SESSION)));
        assert!(p.loaded_agents.is_some());
        assert_eq!(p.loaded_error, None);
    });
    assert!(ui.drawn("agents-loaded-toggle"));
}

// ---- U13d4: the header and its ScopeToggle on the TS's lines ----------------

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

/// U13d4: the header (page.tsx:247-290, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist; `par/cl-TOGGLE/scratch/measure/headers.out`),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:248, its icon and text `gap-1`), the `·`
///   (:251), "Agents" (:253), the count (:255), "loading…" (:256) and the
///   error (:258) are `text-xs`'s 16 px lines, 9.5 px down; the search
///   (:270, `py-1`) 26 px, 4.5 down, its clear button (:277, `h-5 w-5`) 3
///   px down it; Refresh (:286, `border px-2 py-0.5`) 22 px, 6.5 down.
/// - the ScopeToggle (:36, `ml-2 inline-flex items-center rounded-md
///   border p-0.5 text-[10px]`): `text-[10px]` sets no line, so it keeps
///   `text-xs`'s unitless `calc(1 / 0.75)`, 13.33 px at 10 px. Its radios
///   (:49, :63, `px-2 py-0.5 font-medium`) are 17.33 px, 8.83 down; the
///   toggle 23.33 px, 5.83 down. Both where GPUI's 2x snap puts Chromium's
///   edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`); `gap-3` between the pieces, 8 px more
///   before the toggle (`ml-2`); the radios 3 px inside the toggle (its
///   border and `p-0.5`) and side by side, each its text and `px-2`; a
///   text's box +1 px at most (GPUI rounds a text's width up).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let (toggle, ws, acct) = (
        "agents-scope-toggle",
        "agents-scope-workspace",
        "agents-scope-account",
    );
    // Workspace picked, no query.
    let mut wrong = header_boxes(FixtureAgentsData::demo(), |_| {}, &[]);
    // Account picked, a query (the clear button).
    wrong.extend(header_boxes(
        FixtureAgentsData::demo(),
        |ui| {
            ui.click(acct);
            ui.screen(|s, w, cx| s.search("re", w, cx));
        },
        &[("agents-search-clear", 7.5, 20.)],
    ));
    // A failed read: its error.
    let data = FixtureAgentsData::demo();
    data.fail_list(Some("HTTP 400"));
    wrong.extend(header_boxes(
        data,
        |_| {},
        &[("agent-editor-error", 9.5, 16.)],
    ));
    // "loading…".
    let data = FixtureAgentsData::demo();
    data.hold(Gate::List);
    wrong.extend(header_boxes(data, |_| {}, &[("agents-loading", 9.5, 16.)]));

    // Across, in the demo.
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.left("agents-chat-link", "agents-header", 16.);
    b.width("agents-chat-link", 44.031_25);
    b.width("agents-dot", 2.421_875);
    b.width("agents-title", 39.812_5);
    b.after("agents-dot", "agents-chat-link", 12.);
    // The `Bot` icon (14 px) between them.
    b.after("agents-title", "agents-dot", 12. + 14. + 12.);
    b.after(toggle, "agents-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.right(acct, toggle, 3.);
    b.width(ws, 68.437_5);
    b.width(acct, 55.031_25);
    b.after("agents-count", toggle, 12.);
    b.width("agents-count", 13.812_5);
    b.width("agents-refresh", 76.453_125);
    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The header's boxes on the page over `data` after `act`: every piece's
/// top and height against Chromium's, and `more`'s.
fn header_boxes(
    data: FixtureAgentsData,
    act: impl FnOnce(&mut Ui),
    more: &[(&str, f32, f32)],
) -> Vec<String> {
    let head = "agents-header";
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("agents-chat-link", 9.5, 16.),
        ("agents-dot", 9.5, 16.),
        ("agents-title", 9.5, 16.),
        ("agents-scope-toggle", 5.828_125, 23.328_125),
        ("agents-scope-workspace", 8.828_125, 17.328_125),
        ("agents-scope-account", 8.828_125, 17.328_125),
        ("agents-count", 9.5, 16.),
        ("agents-search", 4.5, 26.),
        ("agents-refresh", 6.5, 22.),
    ];
    let mut app = app();
    let mut ui = open(&mut app, data);
    act(&mut ui);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at(head, "agents-screen", 0., 36.);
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
/// (page.tsx:265-270): 26 px, its text 33 px in (the border and `pl-8`) on
/// a 16 px line 5 px down, not gpui-component's 32 px input with 10 px of
/// padding of its own on a 20 px line.
#[test]
fn the_search_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.assert_text_box("agents-search", 26., 33., 5., 16.);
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
    let mut ui = open(&mut app, FixtureAgentsData::demo());
    ui.screen(|s, w, cx| s.search("migrations", w, cx));
    ui.settle();
    let at = |v: gpui::Pixels| f32::from(v);
    let field = ui.cx.debug_bounds("agents-search").unwrap();
    let icon = ui.cx.debug_bounds("agents-search-icon").unwrap();
    let clear = ui.cx.debug_bounds("agents-search-clear").unwrap();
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
    let data = FixtureAgentsData::demo();
    let front = json!({"description": "words ".repeat(170)});
    data.set_files(
        (0..300)
            .map(|i| agent(AgentScope::Project, &format!("a{i:03}"), front.clone(), ""))
            .collect(),
    );
    let mut ui = open(&mut app, data);
    let built = claudius_a11y::rows::built;
    ui.click("agents-search");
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
        "300 agents: {all} rows for a change, {} in 10 redraws",
        built() - before
    );
    assert_eq!(built() - before, 0);
    assert!(all >= 300, "{all}");
    ui.cx.simulate_keystrokes("a 2 9 9");
    ui.cx.run_until_parked();
    assert!(ui.drawn("agent-row-project-a299"));
    assert!(!ui.drawn("agent-row-project-a000"));
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureAgentsData::demo();
    data.fail_list(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(&mut ui.cx, "agent-editor-error", &["agents-refresh"]);
}
