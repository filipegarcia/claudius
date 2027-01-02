//! The Hooks page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the read on mount, the header count, the rows (closed at
//! mount, opened by a click) and their groups and badges, the matcher
//! hint, the scope buttons and the Workspace / Account toggle, the search
//! and its empty result, `disableAllHooks`, remove with its confirm, the add
//! form (its checks, the Event and Handler type selects with the browser's
//! keys, the hints, the POST, "Saving…"), loading, the error, the Chat
//! link, the unmount, a new root under the page (U21p6i2), and the header
//! and its scope toggle on the TS's lines (U13e3). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_hooks::HooksData;
use claudius_hooks::data::Reply;
use claudius_hooks::fixture::{
    Call, DEMO_CWD, DEMO_WORKSPACE, FixtureHooksData, Gate, demo_route, scoped,
};
use claudius_hooks::form::Select;
use claudius_hooks::page::HooksPage;
use claudius_hooks::types::{HOOK_EVENTS, HandlerType, HookOnFailure, ScopedHooks, SettingsScope};
use claudius_hooks::view::{Field, HooksEvent, HooksScreen, RouteInfo};
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<HooksScreen>,
    data: FixtureHooksData,
    events: Arc<Mutex<Vec<HooksEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureHooksData) -> Ui {
    let hooks: Arc<dyn HooksData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| HooksScreen::new(hooks, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(2400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &HooksEvent, _| {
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
                gpui_kit::base::test_support::begin_frame(window);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// Past the type-ahead session (a second).
    fn pause(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(1100));
        self.settle();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn drawn_texts(&mut self, selector: &str) -> Vec<String> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let within = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.update(|window, _| {
            gpui_kit::base::test_support::texts(window)
                .into_iter()
                .filter(|t| t.visible() && !t.is_alternative())
                .filter(|t| within.contains(&t.bounds().center()))
                .map(|t| t.text().to_owned())
                .collect()
        })
    }

    fn drawn_text(&mut self, selector: &str) -> String {
        self.drawn_texts(selector).join("\n")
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

    fn page<T>(&mut self, f: impl FnOnce(&HooksPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut HooksScreen, &mut gpui::Window, &mut gpui::Context<HooksScreen>),
    ) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn fill(&mut self, field: Field, text: &str) {
        let text = text.to_owned();
        self.screen(move |s, w, cx| s.fill(field, &text, w, cx));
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
fn mounting_reads_the_workspace_and_counts_every_scope() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    assert_eq!(
        ui.data.calls(),
        [Call::List {
            cwd: DEMO_CWD.into()
        }]
    );
    ui.page(|p| {
        assert!(!p.loading);
        assert_eq!(p.error, None);
        assert_eq!(p.total_configured(), 10);
        assert_eq!(p.scope, SettingsScope::Project);
    });
    for k in [
        "hooks-header",
        "hooks-count",
        "hooks-scope-toggle",
        "hooks-tab-project",
        "hooks-tab-local",
        "hooks-tab-count-project",
        "hooks-path",
        "hooks-disable-all",
        "hooks-category-tool",
        "hooks-category-other",
        "hook-row-PreToolUse",
        "hook-row-Notification",
        "hook-can-block-PreToolUse",
        "hook-count-PreToolUse",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    assert!(!ui.drawn("hooks-tab-user"));
    assert!(!ui.drawn("hook-can-block-PostToolUse"));
    assert!(!ui.drawn("hooks-loading"));
    assert!(!ui.drawn("hooks-error"));
    assert!(!ui.drawn("hook-form"));
    // The rows mounted before the data: all closed.
    assert!(!ui.drawn("hook-matcher-PreToolUse-0"));
}

#[test]
fn a_row_opens_on_a_click_with_its_groups_and_badges() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hook-event-PreToolUse");
    assert!(ui.page(|p| p.is_open("PreToolUse")));
    for k in [
        "hook-matcher-PreToolUse-0",
        "hook-matcher-PreToolUse-1",
        "hook-handler-PreToolUse-0-0",
        "hook-onfailure-badge-PreToolUse-0-0",
        "hook-handler-PreToolUse-1-0",
        "hook-remove-PreToolUse-0",
        "hook-remove-PreToolUse-1",
        "hook-groups-PreToolUse",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    ui.click("hook-event-PreToolUse");
    assert!(!ui.drawn("hook-matcher-PreToolUse-0"));
    assert!(!ui.drawn("hook-groups-PreToolUse"));
    for e in ["PostToolUse", "PermissionRequest", "Stop", "SubagentStop"] {
        ui.click(&format!("hook-event-{e}"));
    }
    for k in [
        "hook-model-badge-PostToolUse-0-0",
        "hook-model-badge-PermissionRequest-0-0",
        "hook-onfailure-ignored-Stop-0-0",
        "hook-agent-legacy-SubagentStop-0-0",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    // An open row without groups shows its matcher hint, if it has one.
    ui.click("hook-event-SessionStart");
    assert!(ui.drawn("hook-hint-SessionStart"));
    ui.click("hook-event-SessionEnd");
    assert!(ui.page(|p| p.is_open("SessionEnd")));
    assert!(!ui.drawn("hook-hint-SessionEnd"));
    // ...and no (empty) group list (page.tsx:269).
    assert!(!ui.drawn("hook-groups-SessionStart"));
    assert!(!ui.drawn("hook-groups-SessionEnd"));
}

#[test]
fn the_scope_buttons_and_the_toggle_switch_the_shown_scope() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hook-event-UserPromptSubmit");
    assert!(!ui.drawn("hook-matcher-UserPromptSubmit-0"));
    ui.click("hooks-tab-local");
    assert_eq!(ui.page(|p| p.scope), SettingsScope::Local);
    // The row stayed open across the switch: the local group shows.
    assert!(ui.drawn("hook-matcher-UserPromptSubmit-0"));
    ui.click("hooks-scope-account");
    assert_eq!(ui.page(|p| p.scope), SettingsScope::User);
    assert!(ui.drawn("hooks-tab-user"));
    assert!(!ui.drawn("hooks-tab-project"));
    ui.click("hooks-scope-workspace");
    assert_eq!(ui.page(|p| p.scope), SettingsScope::Project);
    // No re-read: the scopes all came in one.
    assert_eq!(ui.lists(), 1);
}

#[test]
fn the_search_filters_events_and_says_when_nothing_matches() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.screen(|s, w, cx| s.search("compact", w, cx));
    assert!(ui.drawn("hooks-category-compaction"));
    assert!(ui.drawn("hook-row-PreCompact"));
    assert!(!ui.drawn("hooks-category-tool"));
    assert!(ui.drawn("hooks-search-clear"));
    ui.screen(|s, w, cx| s.search("kubernetes", w, cx));
    assert!(ui.drawn("hooks-no-match"));
    ui.click("hooks-search-clear");
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert!(!ui.drawn("hooks-no-match"));
    // The rows the search hid mount again, open when they have groups.
    assert!(ui.drawn("hook-matcher-PreToolUse-0"));
    assert!(!ui.drawn("hooks-search-clear"));
}

#[test]
fn the_disable_box_posts_and_re_reads() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-disable-all");
    assert_eq!(
        ui.data.calls()[1],
        Call::SetDisabled {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            disabled: true
        }
    );
    assert_eq!(ui.lists(), 2);
    assert!(ui.page(|p| p.active().unwrap().disable_all_hooks));
    // A refused post re-reads nothing.
    ui.data.set_disabled_reply(Some(Reply::Failed(400)));
    ui.click("hooks-disable-all");
    assert_eq!(ui.lists(), 2);
}

#[test]
fn remove_asks_then_deletes_the_group() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hook-event-PreToolUse");
    ui.click("hook-remove-PreToolUse-1");
    assert!(ui.drawn("hooks-confirm"));
    ui.click("hooks-confirm-cancel");
    assert!(!ui.drawn("hooks-confirm"));
    assert_eq!(ui.data.calls().len(), 1);
    ui.click("hook-remove-PreToolUse-1");
    ui.click("hooks-confirm-ok");
    assert_eq!(
        ui.data.calls()[1],
        Call::Remove {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PreToolUse".into(),
            index: 1
        }
    );
    assert_eq!(ui.lists(), 2);
    assert_eq!(ui.page(|p| p.count("PreToolUse")), 1);
    assert!(!ui.drawn("hook-matcher-PreToolUse-1"));
    assert_eq!(ui.page(|p| p.total_configured()), 9);
}

#[test]
fn the_add_form_checks_then_posts_the_group() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    assert!(ui.drawn("hook-form"));
    assert!(ui.drawn("hook-form-title"));
    ui.click("hook-form-save");
    assert!(ui.drawn("hook-form-error"));
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().error.clone()),
        Some("command required".into())
    );
    // The Event select: its list, a pick.
    ui.click("hook-form-event");
    assert!(ui.drawn("hook-form-event-list"));
    ui.keys("s t enter");
    assert!(!ui.drawn("hook-form-event-list"));
    assert_eq!(ui.page(|p| p.form.as_ref().unwrap().event), "Stop");
    ui.click("hook-form-toggle-onfailure-block");
    assert!(ui.drawn("hook-onfailure-event-hint"));
    ui.click("hook-form-toggle-async");
    assert!(ui.drawn("hook-onfailure-async-hint"));
    assert!(!ui.drawn("hook-onfailure-event-hint"));
    ui.fill(Field::Command, " ./notify.sh ");
    ui.fill(Field::Timeout, "15");
    // `Stop` reads neither.
    assert!(!ui.drawn("hook-form-if") && !ui.drawn("hook-form-matcher"));
    ui.click("hook-form-save");
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "Stop".into(),
            group: json!({"hooks": [{"type": "command", "command": "./notify.sh", "timeout": 15,
                "async": true, "onFailure": "block"}]}),
        }
    );
    // Ok: the form closes and the list is read again.
    assert!(!ui.drawn("hook-form"));
    assert_eq!(ui.lists(), 2);
    assert_eq!(ui.page(|p| p.count("Stop")), 2);
}

#[test]
fn the_handler_type_select_follows_the_event() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    ui.click("hook-form-type");
    assert!(ui.drawn("hook-form-type-option-agent"));
    ui.click("hook-form-type-option-agent");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().handler),
        HandlerType::Agent
    );
    assert!(ui.drawn("hook-form-prompt"));
    assert!(ui.drawn("hook-form-model"));
    assert!(!ui.drawn("hook-form-command"));
    assert!(!ui.drawn("hook-form-toggle-async"));
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-PermissionRequest");
    // The agent handler falls back to command, the hint shows, and the
    // type list doesn't offer agent.
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().handler),
        HandlerType::Command
    );
    assert!(ui.drawn("hook-handler-types-hint"));
    ui.click("hook-form-type");
    assert!(!ui.drawn("hook-form-type-option-agent"));
    ui.click("hook-form-type-option-http");
    assert!(ui.drawn("hook-form-url"));
    assert!(ui.drawn("hook-form-method"));
    assert!(ui.drawn("hook-form-headers"));
    ui.click("hook-form-method");
    ui.click("hook-form-method-option-GET");
    ui.fill(Field::Url, "https://h");
    ui.fill(Field::Headers, "{\"X-A\": 1}");
    ui.fill(Field::Matcher, "Bash");
    ui.click("hook-form-save");
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PermissionRequest".into(),
            group: json!({"matcher": "Bash", "hooks": [{"type": "http", "url": "https://h", "method": "GET", "headers": {"X-A": "1"}}]}),
        }
    );
}

#[test]
fn a_select_closes_on_a_press_outside_or_on_its_button() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    ui.click("hook-form-event");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().open_select),
        Some(Select::Event)
    );
    // Its button again: closed, not reopened by the same press.
    ui.click("hook-form-event");
    assert_eq!(ui.page(|p| p.form.as_ref().unwrap().open_select), None);
    ui.click("hook-form-event");
    assert!(ui.drawn("hook-form-event-list"));
    ui.click("hook-form-title");
    assert!(!ui.drawn("hook-form-event-list"));
    // And the next press on the button opens it.
    ui.click("hook-form-event");
    assert!(ui.drawn("hook-form-event-list"));
}

#[test]
fn the_selects_take_the_browsers_keys() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    let form = |ui: &mut Ui| {
        ui.page(|p| {
            let f = p.form.as_ref().unwrap();
            (f.event, f.handler, f.open_select)
        })
    };
    // A press opens the Event list (and focuses it); Escape closes it
    // without picking, and the form stays.
    ui.click("hook-form-event");
    assert!(ui.drawn("hook-form-event-list"));
    ui.keys("escape");
    assert!(!ui.drawn("hook-form-event-list"));
    assert_eq!(form(&mut ui), ("PostToolUse", HandlerType::Command, None));
    assert!(ui.drawn("hook-form"));
    // Down opens it (macOS); Down moves; Enter picks.
    ui.keys("down");
    assert_eq!(form(&mut ui).2, Some(Select::Event));
    ui.keys("down down enter");
    assert_eq!(form(&mut ui), ("PostToolBatch", HandlerType::Command, None));
    assert!(!ui.drawn("hook-form-event-list"));
    // Typing on the closed select picks by type-ahead.
    ui.keys("s");
    assert_eq!(form(&mut ui).0, "SessionStart");
    ui.pause();
    // Space opens; End goes to the last; Enter picks it.
    ui.keys("space end enter");
    assert_eq!(form(&mut ui).0, HOOK_EVENTS[HOOK_EVENTS.len() - 1].name);
    ui.keys("space home enter");
    assert_eq!(form(&mut ui).0, "PreToolUse");
    // The Handler type: type-ahead in the open list, Enter.
    ui.click("hook-form-type");
    ui.keys("h");
    assert_eq!(form(&mut ui).1, HandlerType::Command, "typing only moves");
    ui.keys("enter");
    assert_eq!(form(&mut ui), ("PreToolUse", HandlerType::Http, None));
    assert!(ui.drawn("hook-form-method"));
    // Enter on the closed select submits the form.
    ui.keys("enter");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().error.clone()),
        Some("url required".into())
    );
    // The Method select: a click, Down, Enter.
    ui.click("hook-form-method");
    ui.keys("down enter");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().method),
        claudius_hooks::form::Method::Get
    );
}

#[test]
fn mcp_tool_and_prompt_fields() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-mcp_tool");
    assert!(ui.drawn("hook-form-server"));
    assert!(ui.drawn("hook-form-tool"));
    assert!(ui.drawn("hook-form-input"));
    assert!(ui.drawn("hook-form-timeout"));
    assert!(ui.drawn("hook-form-toggle-once"));
    // CC 2.1.353: "On failure" (a select) in place of the toggle, and its
    // note while unset.
    assert!(ui.drawn("hook-mcp-onfailure-select"));
    assert!(ui.drawn("hook-mcp-onfailure-default-note"));
    assert!(!ui.drawn("hook-form-toggle-onfailure-block"));
    assert!(!ui.drawn("hook-form-toggle-async"));
    ui.click("hook-form-save");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().error.clone()),
        Some("server required".into())
    );
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-prompt");
    assert!(ui.drawn("hook-form-timeout"));
    assert!(ui.drawn("hook-form-toggle-continue-on-block"));
    ui.fill(Field::Prompt, "Be brief");
    ui.fill(Field::Timeout, "-3");
    ui.click("hook-form-save");
    assert!(ui.drawn("hook-form-validity"));
    assert_eq!(ui.data.calls().len(), 1);
    ui.fill(Field::Timeout, "");
    ui.fill(Field::Model, "sonnet");
    ui.click("hook-form-toggle-continue-on-block");
    ui.click("hook-form-save");
    assert!(!ui.drawn("hook-form-validity"));
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PostToolUse".into(),
            group: json!({"hooks": [{"type": "prompt", "prompt": "Be brief", "model": "sonnet", "continueOnBlock": true}]}),
        }
    );
}

#[test]
fn pre_skill_shell_command_and_interrupt_rows_and_form() {
    let mut app = app();
    let data = FixtureHooksData::empty();
    data.set_scopes(vec![scoped(
        SettingsScope::Project,
        false,
        json!({
            "PreSkillShellCommand": [
                {"matcher": "Bash", "hooks": [{"type": "prompt", "prompt": "Allow?"}]}
            ],
            "Interrupt": [
                {"hooks": [{"type": "command", "command": "./on-interrupt.sh"}]}
            ]
        }),
    )]);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("hook-row-PreSkillShellCommand"));
    assert!(ui.drawn("hook-can-block-PreSkillShellCommand"));
    assert!(ui.drawn("hook-row-Interrupt"));
    assert!(!ui.drawn("hook-can-block-Interrupt"));
    // Disallowed prompt badge on PreSkillShellCommand.
    ui.click("hook-event-PreSkillShellCommand");
    assert!(ui.drawn("hook-handler-disallowed-PreSkillShellCommand-0-0"));
    // Interrupt opens with its command hook.
    ui.click("hook-event-Interrupt");
    assert!(ui.drawn("hook-handler-Interrupt-0-0"));
    // Add form: prompt coerces to command on PreSkillShellCommand, and neither
    // prompt nor agent is offered.
    ui.click("hooks-add");
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-prompt");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().handler),
        HandlerType::Prompt
    );
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-PreSkillShellCommand");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().handler),
        HandlerType::Command
    );
    assert!(ui.drawn("hook-handler-types-hint"));
    ui.click("hook-form-type");
    assert!(!ui.drawn("hook-form-type-option-prompt"));
    assert!(!ui.drawn("hook-form-type-option-agent"));
    assert!(ui.drawn("hook-form-type-option-command"));
    assert!(ui.drawn("hook-form-type-option-http"));
    assert!(ui.drawn("hook-form-type-option-mcp_tool"));
    // Interrupt allows all 5 handler types and clears the hint.
    ui.click("hook-form-event");
    ui.keys("i enter");
    assert_eq!(ui.page(|p| p.form.as_ref().unwrap().event), "Interrupt");
    assert!(!ui.drawn("hook-handler-types-hint"));
    ui.click("hook-form-type");
    assert!(ui.drawn("hook-form-type-option-prompt"));
    assert!(ui.drawn("hook-form-type-option-agent"));
}

#[test]
fn mcp_tool_form_saves_sdk_shape_and_on_failure_hints() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // Legacy mcp_tool in demo() is flagged on Notification.
    ui.click("hook-event-Notification");
    assert!(ui.drawn("hook-mcp-tool-legacy-Notification-0-0"));
    // Add form: mcp_tool on PostToolUse with onFailure: block shows the note
    // (cc-parity-2.1.328-mcp-tool-hook: `selectOption("block")`).
    ui.click("hooks-add");
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-mcp_tool");
    assert!(!ui.drawn("hook-mcp-onfailure-note"));
    assert!(!ui.drawn("hook-onfailure-event-hint"));
    ui.click("hook-mcp-onfailure-select");
    ui.click("hook-mcp-onfailure-select-option-block");
    assert!(ui.drawn("hook-mcp-onfailure-note"));
    assert!(!ui.drawn("hook-onfailure-event-hint"));
    assert!(!ui.drawn("hook-mcp-onfailure-default-note"));
    // On SessionStart, mcp_tool onFailure: block switches to the ignored-event hint.
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-SessionStart");
    assert!(ui.drawn("hook-onfailure-event-hint"));
    assert!(!ui.drawn("hook-mcp-onfailure-note"));
    // Back to PreToolUse: note returns.
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-PreToolUse");
    assert!(ui.drawn("hook-mcp-onfailure-note"));
    // Refuses mcp__server__tool pasted into Tool.
    ui.fill(Field::Server, "slack");
    ui.fill(Field::Tool, "mcp__slack__notify");
    ui.click("hook-form-save");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().error.clone()),
        Some(
            "tool is the tool's own name on the server (e.g. notify), not mcp__server__tool".into()
        )
    );
    // Valid SDK shape posts with server, tool, input, timeout, onFailure: block.
    ui.fill(Field::Tool, "notify");
    ui.fill(Field::Input, r#"{"channel":"alerts"}"#);
    ui.fill(Field::Timeout, "20");
    ui.click("hook-form-save");
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PreToolUse".into(),
            group: json!({"hooks": [{"type": "mcp_tool", "server": "slack", "tool": "notify", "input": {"channel": "alerts"}, "timeout": 20, "onFailure": "block"}]}),
        }
    );
}

/// The project scope of the 2.1.353 / 2.1.355 specs: one unset `mcp_tool`
/// hook on PreToolUse.
fn unset_mcp_tool_hook() -> FixtureHooksData {
    let data = FixtureHooksData::empty();
    data.set_scopes(vec![
        scoped(SettingsScope::User, false, json!({})),
        scoped(
            SettingsScope::Project,
            false,
            json!({"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "mcp_tool", "server": "audit", "tool": "log_command"}]}]}),
        ),
        scoped(SettingsScope::Local, false, json!({})),
    ]);
    data
}

/// The spec's fill: PreToolUse, `mcp_tool`, `Edit|Write`, `audit` / `log_edit`.
fn fill_mcp_tool_form(ui: &mut Ui) {
    ui.click("hooks-add");
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-PreToolUse");
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-mcp_tool");
    ui.fill(Field::Matcher, "Edit|Write");
    ui.fill(Field::Server, "audit");
    ui.fill(Field::Tool, "log_edit");
}

/// cc-parity-2.1.353-mcp-hook-onfailure-continue: unset by default, with its
/// note and no toggle; `continue` drops the note and saves `onFailure:
/// "continue"`; the new hook's line has the `onFailure=continue` chip, the
/// unset one's none.
#[test]
fn cc_parity_2_1_353_mcp_tool_hooks_save_with_on_failure_continue() {
    let mut app = app();
    let mut ui = open(&mut app, unset_mcp_tool_hook());
    assert_eq!(ui.page(|p| p.total_configured()), 1);
    fill_mcp_tool_form(&mut ui);
    assert_eq!(ui.page(|p| p.form.as_ref().unwrap().mcp_on_failure), None);
    assert!(
        ui.drawn_text("hook-mcp-onfailure-default-note")
            .contains("retries the call when this server restarts or its connection drops")
    );
    assert!(!ui.drawn("hook-form-toggle-onfailure-block"));
    ui.click("hook-mcp-onfailure-select");
    assert!(ui.drawn("hook-mcp-onfailure-select-list"));
    for key in ["default", "continue", "block"] {
        assert!(
            ui.drawn(&format!("hook-mcp-onfailure-select-option-{key}")),
            "{key}"
        );
    }
    ui.click("hook-mcp-onfailure-select-option-continue");
    assert!(!ui.drawn("hook-mcp-onfailure-select-list"));
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().mcp_on_failure),
        Some(HookOnFailure::Continue)
    );
    assert!(!ui.drawn("hook-mcp-onfailure-default-note"));
    assert!(!ui.drawn("hook-mcp-onfailure-note"));
    ui.click("hook-form-save");
    assert!(!ui.drawn("hook-form"));
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PreToolUse".into(),
            group: json!({"matcher": "Edit|Write", "hooks": [{"type": "mcp_tool", "server": "audit", "tool": "log_edit", "onFailure": "continue"}]}),
        }
    );
    assert_eq!(ui.page(|p| p.total_configured()), 2);
    if !ui.page(|p| p.is_open("PreToolUse")) {
        ui.click("hook-event-PreToolUse");
    }
    // Only the new hook carries the chip.
    assert!(!ui.drawn("hook-onfailure-continue-badge-PreToolUse-0-0"));
    assert!(ui.drawn("hook-onfailure-continue-badge-PreToolUse-1-0"));
    assert!(!ui.drawn("hook-onfailure-badge-PreToolUse-1-0"));
}

/// cc-parity-2.1.355-mcp-hook-retry-note: unset retries (may run twice) and
/// then goes ahead; `block` replaces the note and saves `onFailure:
/// "block"`. Keys work the select as the browser's (Space opens, End, Enter).
#[test]
fn cc_parity_2_1_355_the_mcp_tool_on_failure_note_says_unset_retries() {
    let mut app = app();
    let mut ui = open(&mut app, unset_mcp_tool_hook());
    fill_mcp_tool_form(&mut ui);
    let note = ui
        .drawn_text("hook-mcp-onfailure-default-note")
        .replace('\n', " ");
    assert_eq!(
        note.split_whitespace().collect::<Vec<_>>().join(" "),
        "Left unset, Claude Code retries the call when this server restarts or its connection drops, so the hook may run twice, then lets the action go ahead. Choose block to stop the action if the retry fails."
    );
    assert!(!note.contains("blocks the action in some cases"));
    ui.screen(|s, w, cx| s.focus_select(Select::McpOnFailure, w, cx));
    ui.keys("space");
    assert!(ui.drawn("hook-mcp-onfailure-select-list"));
    ui.keys("end enter");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().mcp_on_failure),
        Some(HookOnFailure::Block)
    );
    assert!(!ui.drawn("hook-mcp-onfailure-default-note"));
    assert!(ui.drawn("hook-mcp-onfailure-note"));
    ui.click("hook-form-save");
    assert_eq!(
        ui.data.calls()[1],
        Call::Add {
            scope: SettingsScope::Project,
            cwd: DEMO_CWD.into(),
            event: "PreToolUse".into(),
            group: json!({"matcher": "Edit|Write", "hooks": [{"type": "mcp_tool", "server": "audit", "tool": "log_edit", "onFailure": "block"}]}),
        }
    );
}

#[test]
fn saving_shows_until_the_post_answers_and_a_refusal_keeps_the_form() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.hold(Gate::Add);
    data.set_add_reply(Some(Reply::Failed(400)));
    let mut ui = open(&mut app, data.clone());
    ui.click("hooks-add");
    ui.fill(Field::Command, "x");
    ui.click("hook-form-save");
    assert!(ui.page(|p| p.form.as_ref().unwrap().submitting));
    // Disabled while saving.
    ui.click("hook-form-save");
    assert_eq!(ui.data.calls().len(), 2);
    data.release(Gate::Add);
    ui.settle();
    assert!(ui.drawn("hook-form"));
    assert!(!ui.page(|p| p.form.as_ref().unwrap().submitting));
    assert!(!ui.drawn("hook-form-error"));
    assert_eq!(ui.lists(), 1);
    ui.click("hook-form-cancel");
    assert!(!ui.drawn("hook-form"));
    // The header's Add toggles it.
    ui.click("hooks-add");
    assert!(ui.drawn("hook-form"));
    ui.click("hooks-add");
    assert!(!ui.drawn("hook-form"));
}

#[test]
fn loading_shows_until_the_read_answers() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("hooks-loading"));
    assert_eq!(ui.page(|p| p.total_configured()), 0);
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("hooks-loading"));
    assert_eq!(ui.page(|p| p.total_configured()), 10);
}

#[test]
fn a_failed_read_shows_its_error_until_one_lands() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.fail_list(Some("HTTP 400"));
    let mut ui = open(&mut app, data.clone());
    assert!(ui.drawn("hooks-error"));
    // The rows still list, with no groups.
    assert!(ui.drawn("hook-row-PreToolUse"));
    data.hold(Gate::List);
    data.fail_list(None);
    ui.click("hooks-refresh");
    assert!(ui.drawn("hooks-error"));
    assert!(ui.drawn("hooks-loading"));
    data.release(Gate::List);
    ui.settle();
    assert!(!ui.drawn("hooks-error"));
    assert_eq!(ui.page(|p| p.total_configured()), 10);
}

#[test]
fn an_empty_workspace_lists_every_event_with_no_groups() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::empty());
    assert_eq!(ui.page(|p| p.total_configured()), 0);
    assert!(ui.drawn("hook-row-PreToolUse"));
    assert_eq!(ui.page(|p| p.categories().len()), 11);
    assert!(ui.page(|p| p.dim("PreToolUse")));
}

#[test]
fn the_chat_link_navigates_and_leaving_unmounts() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-chat-link");
    assert_eq!(
        *ui.events.lock().unwrap(),
        [HooksEvent::Navigate("/".into())]
    );
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    assert!(ui.cx.read(|cx| ui.screen.read(cx).page().is_none()));
    assert!(!ui.drawn("hooks-header"));
    ui.screen(|s, _, cx| s.sync(Some(demo_route()), ThemeName::Light, cx));
    assert_eq!(ui.lists(), 2);
    // The same cwd again doesn't re-read.
    ui.screen(|s, _, cx| s.sync(Some(demo_route()), ThemeName::Light, cx));
    assert_eq!(ui.lists(), 2);
}

impl Ui {
    /// A pointer wheel of `dy` over the page's body.
    fn wheel(&mut self, dy: f32) {
        let at = self.cx.debug_bounds("hooks-body").unwrap().center();
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        self.settle();
    }

    /// The host's frame: the route's workspace and its root (`None` off
    /// the page).
    fn sync(&mut self, route: Option<RouteInfo>) {
        self.screen(move |s, _, cx| s.sync(route, ThemeName::Dark, cx));
    }
}

/// Another workspace (the app's second workspace, `scratch`) and its root.
const OTHER_WORKSPACE: &str = "wks_7b41e05c92aa";
const OTHER_CWD: &str = "/Users/demo/src/scratch";

fn other_route() -> RouteInfo {
    RouteInfo {
        workspace: OTHER_WORKSPACE.into(),
        cwd: OTHER_CWD.into(),
    }
}

/// Another workspace's page opens its body at the top, as the TS's switch
/// loads a new document (`select`, useWorkspaces.ts:157-181; the body is
/// page.tsx:179's `overflow-y-auto` div), and so does a return made in one
/// update; the frames of one page, and the same root again, keep the
/// reader's offset (U21p6j). The new page's search, rows and form start
/// over too, as the new document's.
#[test]
fn another_workspace_s_page_opens_its_body_at_the_top() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("hooks-category-tool").unwrap().origin.y;
    let fresh = top(&mut ui);

    // The shown page, scrolled: its frames and the same root keep it.
    ui.wheel(-120.);
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh - px(100.), "{scrolled:?} from {fresh:?}");
    ui.settle();
    ui.sync(Some(demo_route()));
    assert_eq!(top(&mut ui), scrolled);

    // Onto another workspace's page: a new page, at the top.
    ui.sync(Some(other_route()));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), OTHER_CWD);
    assert_eq!(top(&mut ui), fresh);

    // It scrolls, and its frames and its root again keep the offset.
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh, "{scrolled:?} from {fresh:?}");
    ui.sync(Some(other_route()));
    assert_eq!(top(&mut ui), scrolled);

    // Leaving and coming back in one update (no frame off the route
    // between): a new page, at the top.
    ui.screen(|s, _, cx| {
        s.sync(None, ThemeName::Dark, cx);
        s.sync(Some(other_route()), ThemeName::Dark, cx);
    });
    assert_eq!(top(&mut ui), fresh);

    // A search, an open row and the add form don't carry over either.
    ui.screen(|s, w, cx| {
        s.act(
            |p| {
                p.toggle_row("SessionStart");
                p.toggle_add();
                Vec::new()
            },
            cx,
        );
        s.search("session", w, cx);
    });
    assert!(ui.drawn("hook-form") && ui.drawn("hooks-search-clear"));
    assert!(ui.page(|p| p.is_open("SessionStart")));
    ui.sync(Some(demo_route()));
    assert!(ui.page(|p| p.query.is_empty() && p.form.is_none() && !p.is_open("SessionStart")));
    assert!(!ui.drawn("hook-form") && !ui.drawn("hooks-search-clear"));
    assert_eq!(top(&mut ui), fresh);
}

/// Another workspace over the same root is a new page too (U21p6i1):
/// `createWorkspace` doesn't stop two workspaces sharing a root
/// (workspaces-store.ts:385-413), and the TS's switch between them loads a
/// new document (`select`, useWorkspaces.ts:157-181). Its body opens at the
/// top, its search, rows and form start over and the hooks are read again;
/// the same workspace's frames keep all of it.
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("hooks-category-tool").unwrap().origin.y;
    let twin = || RouteInfo {
        workspace: TWIN_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    };
    let fresh = top(&mut ui);

    // claudius's page, scrolled: its frames keep it.
    ui.wheel(-120.);
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh - px(100.), "{scrolled:?} from {fresh:?}");
    assert_eq!(ui.lists(), 1);
    ui.sync(Some(demo_route()));
    assert_eq!(top(&mut ui), scrolled);
    assert_eq!(ui.lists(), 1);

    // The twin's page: a new one, over the same root.
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    assert_eq!(top(&mut ui), fresh);
    assert_eq!(ui.lists(), 2);

    // Its own search, open row and form, kept by its frames.
    ui.screen(|s, w, cx| {
        s.act(
            |p| {
                p.toggle_row("SessionStart");
                p.toggle_add();
                Vec::new()
            },
            cx,
        );
        s.search("session", w, cx);
    });
    ui.sync(Some(twin()));
    assert!(ui.page(|p| p.query == "session" && p.form.is_some() && p.is_open("SessionStart")));
    assert!(ui.drawn("hook-form") && ui.drawn("hooks-search-clear"));
    assert_eq!(ui.lists(), 2);

    // Back on claudius's: a new page again.
    ui.sync(Some(demo_route()));
    assert!(ui.page(|p| p.query.is_empty() && p.form.is_none() && !p.is_open("SessionStart")));
    assert!(!ui.drawn("hook-form") && !ui.drawn("hooks-search-clear"));
    assert_eq!(top(&mut ui), fresh);
    assert_eq!(ui.lists(), 3);
}

/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";

/// The demo workspace's root, moved by another client (U21p6i2).
const MOVED_CWD: &str = "/Users/demo/projects/claudius";

/// The demo workspace over `cwd`.
fn moved_route(cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: cwd.into(),
    }
}

/// The moved root's own settings: one Stop hook in its project file.
fn moved_scopes() -> Vec<ScopedHooks> {
    vec![scoped(
        SettingsScope::Project,
        false,
        json!({"Stop": [{"hooks": [{"type": "command", "command": "./done.sh"}]}]}),
    )]
}

/// The same workspace over a new root keeps its page (U21p6i2): another
/// client's save or another window's move changes the `rootPath`, and the
/// TS's page stays mounted once `useWorkspaces`' re-read lands
/// (useWorkspaces.ts:119-136; `WorkspaceIdGuard` keeps a known id's
/// children, WorkspaceRedirects.tsx:150-152). Only `useHooks(cwd)` runs
/// again (page.tsx:61, useHooks.ts:19-42): a read for the new root, with no
/// "loading…". The search, the open row, the form and its typed command,
/// and the scroll stay; a save made now goes to the new root.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.set_root_scopes(MOVED_CWD, moved_scopes());
    let mut ui = open(&mut app, data);
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    ui.screen(|s, w, cx| {
        s.act(
            |p| {
                p.toggle_row("SessionStart");
                p.toggle_add();
                Vec::new()
            },
            cx,
        );
        s.search("session", w, cx);
    });
    ui.fill(Field::Command, "./notify.sh");
    let top = |ui: &mut Ui| {
        ui.cx
            .debug_bounds("hook-row-SessionStart")
            .unwrap()
            .origin
            .y
    };
    let fresh = top(&mut ui);
    ui.wheel(-120.);
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh, "{scrolled:?} from {fresh:?}");
    let command = |ui: &mut Ui| {
        let screen = ui.screen.clone();
        ui.cx.read(|cx| screen.read(cx).texts(cx).command)
    };

    // The root moves: one read, for it; the page stays.
    ui.data.clear_calls();
    ui.sync(Some(moved_route(MOVED_CWD)));
    assert_eq!(
        ui.data.calls(),
        [Call::List {
            cwd: MOVED_CWD.into()
        }]
    );
    assert_eq!(ui.page(|p| p.cwd().to_owned()), MOVED_CWD);
    assert!(ui.page(|p| p.query == "session" && p.form.is_some() && p.is_open("SessionStart")));
    assert_eq!(command(&mut ui), "./notify.sh");
    assert!(ui.drawn("hook-form") && ui.drawn("hooks-search-clear"));
    assert_eq!(top(&mut ui), scrolled);
    assert!(!ui.drawn("hooks-loading"));
    // The moved root's hooks.
    assert_eq!(ui.page(|p| p.total_configured()), 1);
    assert_eq!(ui.page(|p| p.count("Stop")), 1);

    // Its frames keep it and read nothing.
    ui.sync(Some(moved_route(MOVED_CWD)));
    assert_eq!(ui.lists(), 1);
    assert_eq!(top(&mut ui), scrolled);

    // A save now posts to the new root, and its ok re-reads it.
    ui.screen(|s, _, cx| s.submit(cx));
    assert_eq!(
        ui.data.calls()[1..],
        [
            Call::Add {
                scope: SettingsScope::Project,
                cwd: MOVED_CWD.into(),
                event: "PostToolUse".into(),
                group: json!({"hooks": [{"type": "command", "command": "./notify.sh"}]}),
            },
            Call::List {
                cwd: MOVED_CWD.into()
            }
        ]
    );
    assert!(ui.page(|p| p.form.is_none()));
}

/// A read for a root the page has left is dropped (U21p6i2): the TS's
/// `[cwd]` effect aborts the read in flight (useHooks.ts:21, :41). Here the
/// demo root's first read is still out when the root moves, and lands after
/// the moved root's; the page keeps the moved root's hooks. "loading…"
/// stays from the mount until a read lands (the aborted one doesn't clear
/// it, useHooks.ts:38).
#[test]
fn a_read_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.set_root_scopes(MOVED_CWD, moved_scopes());
    data.hold(Gate::List);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("hooks-loading"));
    ui.sync(Some(moved_route(MOVED_CWD)));
    assert_eq!(
        ui.data.calls(),
        [
            Call::List {
                cwd: DEMO_CWD.into()
            },
            Call::List {
                cwd: MOVED_CWD.into()
            }
        ]
    );
    assert!(ui.drawn("hooks-loading"));

    // The moved root's read lands first.
    ui.data.release_newest(Gate::List);
    ui.settle();
    assert!(!ui.drawn("hooks-loading"));
    assert_eq!(ui.page(|p| p.total_configured()), 1);
    // The demo root's, late, is dropped.
    ui.data.release(Gate::List);
    ui.settle();
    assert_eq!(ui.page(|p| p.total_configured()), 1);
    assert_eq!(ui.page(|p| p.count("PreToolUse")), 0);
}

/// `sdk-update-0.3.251-model-switch-hooks`: a "ModelSwitch" search leaves
/// the "Model switching" section on screen with both events, and only
/// `PreModelSwitch` carries the "can block" badge.
#[test]
fn a_model_switch_search_shows_the_model_switching_section() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // Before the search the section is one of eleven.
    assert!(ui.drawn("hooks-category-model"));
    assert!(ui.drawn("hooks-category-tool"));
    ui.screen(|s, w, cx| s.search("ModelSwitch", w, cx));
    assert_eq!(ui.page(|p| p.query.clone()), "ModelSwitch");
    assert!(ui.drawn("hooks-category-model"));
    assert!(ui.drawn("hook-row-PreModelSwitch"));
    assert!(ui.drawn("hook-row-PostModelSwitch"));
    assert!(ui.drawn("hook-event-PreModelSwitch"));
    assert!(ui.drawn("hook-event-PostModelSwitch"));
    assert!(!ui.drawn("hooks-no-match"));
    // Pre can block; Post can't.
    assert!(ui.drawn("hook-can-block-PreModelSwitch"));
    assert!(!ui.drawn("hook-can-block-PostModelSwitch"));
    // Both rows sit inside the section, Pre above Post.
    let section = ui.cx.debug_bounds("hooks-category-model").unwrap();
    let pre = ui.cx.debug_bounds("hook-row-PreModelSwitch").unwrap();
    let post = ui.cx.debug_bounds("hook-row-PostModelSwitch").unwrap();
    assert!(pre.top() >= section.top() && post.bottom() <= section.bottom());
    assert!(pre.bottom() <= post.top());
    // The badge is in Pre's row.
    let badge = ui.cx.debug_bounds("hook-can-block-PreModelSwitch").unwrap();
    assert!(badge.top() >= pre.top() && badge.bottom() <= pre.bottom());
    // Every other section, and its rows, are gone.
    for id in [
        "tool",
        "permission",
        "session",
        "user",
        "agent",
        "compaction",
        "context",
        "elicitation",
        "fs",
        "other",
    ] {
        assert!(!ui.drawn(&format!("hooks-category-{id}")), "{id}");
    }
    assert!(!ui.drawn("hook-row-PreCompact"));
    assert!(!ui.drawn("hook-row-PreToolUse"));
    // The "Model switching" section header and both hook rows' descriptions
    // as drawn (U21k3).
    assert_eq!(
        ui.drawn_texts("hooks-category-model")
            .first()
            .map(String::as_str),
        Some("MODEL SWITCHING")
    );
    assert_eq!(
        ui.drawn_texts("hook-row-PreModelSwitch"),
        [
            "PreModelSwitch",
            "\u{2014} Before the model changes mid-session (command, picker, or sdk). Can allow, deny, or ask for confirmation \u{2014} a headless session refuses when asked.",
            "can block",
        ]
    );
    assert_eq!(
        ui.drawn_texts("hook-row-PostModelSwitch"),
        [
            "PostModelSwitch",
            "\u{2014} After the model changes mid-session (command, picker, sdk, automatic fallback, or resume). Can inject additionalContext for the new model's next request.",
        ]
    );
    assert_eq!(ui.drawn_text("hook-can-block-PreModelSwitch"), "can block");
}

impl Ui {
    fn height(&mut self, selector: &str) -> f32 {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        f32::from(b.size.height)
    }

    /// A left-button drag from the centre of `selector` by `dy`, in steps.
    fn drag_by(&mut self, selector: &str, dy: f32) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let from = self.cx.debug_bounds(s).unwrap().center();
        self.cx
            .simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        for step in 1..=4 {
            let at = from + gpui::point(px(0.), px(dy * step as f32 / 4.));
            self.cx
                .simulate_mouse_move(at, Some(gpui::MouseButton::Left), Modifiers::none());
            self.settle();
        }
        let to = from + gpui::point(px(0.), px(dy));
        self.cx
            .simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
        self.settle();
    }

    fn handler(&mut self, value: &str) {
        self.click("hook-form-type");
        self.click(&format!("hook-form-type-option-{value}"));
    }

    fn area_line(&mut self) -> Option<f32> {
        let screen = self.screen.clone();
        self.cx.read(|cx| {
            let i = screen.read(cx).area_editor()?;
            i.read(cx).line_height().map(f32::from)
        })
    }
}

/// The form's `<textarea>`s are `resize: vertical` (Tailwind's
/// preflight): the corner drags the shown one's height. Headers (http),
/// the prompt (prompt and agent share it) and Arguments (mcp_tool) are
/// three `<textarea>`s, one at a time.
#[test]
fn the_textareas_corners_drag_their_heights() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    // page.tsx:640 `rows={3}`, `text-xs` (16 px lines), `py-1.5` and a
    // 1 px border: 62 px.
    ui.handler("prompt");
    assert_eq!(ui.height("hook-form-prompt"), 62.);
    assert_eq!(ui.area_line(), Some(16.));
    // The browser's 15 px resizer, in the box's bottom right (inside its
    // 1 px border).
    let area = ui.cx.debug_bounds("hook-form-prompt").unwrap();
    let corner = ui.cx.debug_bounds("hook-form-prompt-resize").unwrap();
    assert_eq!(f32::from(corner.size.width), 15.);
    assert_eq!(f32::from(corner.size.height), 15.);
    assert_eq!(
        corner.bottom_right(),
        area.bottom_right() - gpui::point(px(1.), px(1.))
    );
    // Down, far up (Chromium's 15 px floor), down again.
    ui.drag_by("hook-form-prompt-resize", 30.);
    assert_eq!(ui.height("hook-form-prompt"), 92.);
    ui.drag_by("hook-form-prompt-resize", -500.);
    assert_eq!(ui.height("hook-form-prompt"), 15.);
    ui.drag_by("hook-form-prompt-resize", 25.);
    assert_eq!(ui.height("hook-form-prompt"), 40.);
    // A drag types nothing.
    let texts = ui.cx.read(|cx| ui.screen.read(cx).texts(cx));
    assert_eq!(texts, Default::default());
    // agent keeps the prompt's `<textarea>`.
    ui.handler("agent");
    assert_eq!(ui.height("hook-form-prompt"), 40.);
    // http: Headers (:626, `rows={2}`), a new one at 46 px.
    ui.handler("http");
    assert_eq!(ui.height("hook-form-headers"), 46.);
    assert_eq!(ui.area_line(), Some(16.));
    ui.drag_by("hook-form-headers-resize", 20.);
    assert_eq!(ui.height("hook-form-headers"), 66.);
    // mcp_tool: Input (:748, `rows={2}`), new.
    ui.handler("mcp_tool");
    assert_eq!(ui.height("hook-form-input"), 46.);
    ui.drag_by("hook-form-input-resize", 4.);
    assert_eq!(ui.height("hook-form-input"), 50.);
    // command draws none; back to prompt: new.
    ui.handler("command");
    assert!(!ui.drawn("hook-form-prompt"));
    ui.handler("prompt");
    assert_eq!(ui.height("hook-form-prompt"), 62.);
    // A new form starts over.
    ui.drag_by("hook-form-prompt-resize", 10.);
    assert_eq!(ui.height("hook-form-prompt"), 72.);
    ui.click("hook-form-cancel");
    ui.click("hooks-add");
    ui.handler("prompt");
    assert_eq!(ui.height("hook-form-prompt"), 62.);
}

// ---- U13e3: the header and its ScopeToggle on the TS's lines ----------------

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

/// U13e3: the header (page.tsx:100-145, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist; `par/cl-TOGGLE/scratch/measure/headers.out`),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:101, its icon and text `gap-1`), the `·`
///   (:104), "Hooks" (:106), the count (:108), "loading…" (:109) and the
///   error (:110) are `text-xs`'s 16 px lines, 9.5 px down; the search
///   (:119, `py-1`) 26 px, 4.5 down, its clear button (:126, `h-5 w-5`) 3
///   px down it; Refresh (:135, `border px-2 py-0.5`) 22 px, 6.5 down; Add
///   (:141, `px-2 py-0.5`, no border) 20 px, 7.5 down.
/// - the ScopeToggle (:107, ScopeToggle.tsx:36, `ml-2 inline-flex
///   items-center rounded-md border p-0.5 text-[10px]`): `text-[10px]`
///   sets no line, so it keeps `text-xs`'s unitless `calc(1 / 0.75)`,
///   13.33 px at 10 px. Its radios (:49, :63, `px-2 py-0.5 font-medium`)
///   are 17.33 px, 8.83 down; the toggle 23.33 px, 5.83 down. Both where
///   GPUI's 2x snap puts Chromium's edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`); `gap-3` between the pieces, 8 px more
///   before the toggle (`ml-2`); the radios 3 px inside the toggle (its
///   border and `p-0.5`) and side by side, each its text and `px-2`; Add
///   16 px from the end (`px-4`), `gap-3` after Refresh; a text's box +1
///   px at most (GPUI rounds a text's width up).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let (toggle, ws, acct) = (
        "hooks-scope-toggle",
        "hooks-scope-workspace",
        "hooks-scope-account",
    );
    // Workspace picked, no query.
    let mut wrong = header_boxes(FixtureHooksData::demo(), |_| {}, &[]);
    // Account picked, a query (the clear button).
    wrong.extend(header_boxes(
        FixtureHooksData::demo(),
        |ui| {
            ui.click(acct);
            ui.screen(|s, w, cx| s.search("compact", w, cx));
        },
        &[("hooks-search-clear", 7.5, 20.)],
    ));
    // A failed read, then Refresh: "loading…" and the error.
    let data = FixtureHooksData::demo();
    data.fail_list(Some("HTTP 400"));
    let held = data.clone();
    wrong.extend(header_boxes(
        data,
        move |ui| {
            held.hold(Gate::List);
            held.fail_list(None);
            ui.click("hooks-refresh");
        },
        &[("hooks-loading", 9.5, 16.), ("hooks-error", 9.5, 16.)],
    ));

    // Across, in the demo.
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.left("hooks-chat-link", "hooks-header", 16.);
    b.width("hooks-chat-link", 44.031_25);
    b.width("hooks-dot", 2.421_875);
    b.width("hooks-title", 35.421_875);
    b.after("hooks-dot", "hooks-chat-link", 12.);
    // The `Webhook` icon (14 px) between them.
    b.after("hooks-title", "hooks-dot", 12. + 14. + 12.);
    b.after(toggle, "hooks-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.right(acct, toggle, 3.);
    b.width(ws, 68.437_5);
    b.width(acct, 55.031_25);
    b.after("hooks-count", toggle, 12.);
    b.width("hooks-count", 80.703_125);
    b.width("hooks-refresh", 76.453_125);
    b.after("hooks-add", "hooks-refresh", 12.);
    b.right("hooks-add", "hooks-header", 16.);
    b.width("hooks-add", 53.968_75);
    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The header's boxes on the page over `data` after `act`: every piece's
/// top and height against Chromium's, and `more`'s.
fn header_boxes(
    data: FixtureHooksData,
    act: impl FnOnce(&mut Ui),
    more: &[(&str, f32, f32)],
) -> Vec<String> {
    let head = "hooks-header";
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("hooks-chat-link", 9.5, 16.),
        ("hooks-dot", 9.5, 16.),
        ("hooks-title", 9.5, 16.),
        ("hooks-scope-toggle", 5.828_125, 23.328_125),
        ("hooks-scope-workspace", 8.828_125, 17.328_125),
        ("hooks-scope-account", 8.828_125, 17.328_125),
        ("hooks-count", 9.5, 16.),
        ("hooks-search", 4.5, 26.),
        ("hooks-refresh", 6.5, 22.),
        ("hooks-add", 7.5, 20.),
    ];
    let mut app = app();
    let mut ui = open(&mut app, data);
    act(&mut ui);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at(head, "hooks-screen", 0., 36.);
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
/// (page.tsx:116-121): 26 px, its text 33 px in (the border and `pl-8`) on
/// a 16 px line 5 px down, not gpui-component's 32 px input with 10 px of
/// padding of its own on a 20 px line.
#[test]
fn the_search_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.assert_text_box("hooks-search", 26., 33., 5., 16.);
}

/// U21p13n: the form's fields are the TS's `px-2 py-1.5 [font-mono]
/// text-xs` boxes (page.tsx:608-612, :770-776): 30 px, the text 9 px in on
/// a 16 px line 7 px down; not a 34 px frame around gpui-component's own
/// bordered 32 px input.
#[test]
fn the_form_s_fields_are_the_ts_s_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    for sel in [
        "hook-form-matcher",
        "hook-form-command",
        "hook-form-timeout",
    ] {
        ui.assert_text_box(sel, 30., 9., 7., 16.);
    }
}

// ---- U21p13n1: the form's selects ----------------------------------------------

impl Ui {
    /// U21p13n1: the select `trigger` is the TS's `<select>` as headless
    /// Chromium draws it (`rust/scripts/text-inputs-chromium.test.mjs`):
    /// `height` tall and on `beside`'s line, its text `left` px in, on a
    /// `line` px line `top` px down.
    #[track_caller]
    fn assert_select(
        &mut self,
        trigger: &str,
        beside: &str,
        (height, left, top, line): (f32, f32, f32, f32),
    ) {
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let t = self.cx.debug_bounds(leak(trigger.to_owned())).unwrap();
        let b = self.cx.debug_bounds(leak(beside.to_owned())).unwrap();
        let text = self
            .cx
            .debug_bounds(leak(format!("{trigger}-text")))
            .unwrap();
        let at = |v: gpui::Pixels| f32::from(v);
        let drawn = (
            at(t.size.height),
            at(t.top() - b.top()),
            at(text.left() - t.left()),
            at(text.top() - t.top()),
            at(text.size.height),
        );
        assert_eq!(drawn, (height, 0., left, top, line), "{trigger}");
    }
}

/// U21p13n1: the form's selects are the TS's `px-2 py-1.5 text-xs`
/// `<select>`s (page.tsx:598, :619, :673) as Chromium draws them: 32 px
/// beside the 30 px Matcher and URL, on their line, the text 13 px in on
/// Geist's 16 px `normal` line 8 px down (not gpui-kit's default line,
/// about 33 px tall with the text 8 px in). The Method's column is `auto`:
/// as wide as Chromium draws it, 69 px ("POST", the arrow's 20 px and the
/// padding), not 96.
#[test]
fn the_form_s_selects_are_the_ts_s() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    for sel in ["hook-form-event", "hook-form-type"] {
        ui.assert_select(sel, "hook-form-matcher", (32., 13., 8., 16.));
    }
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-http");
    ui.assert_select("hook-form-method", "hook-form-url", (32., 13., 8., 16.));
    let method = ui.cx.debug_bounds("hook-form-method").unwrap();
    let width = f32::from(method.size.width);
    assert!((width - 69.).abs() <= 1., "the Method is {width} px wide");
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
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.screen(|s, w, cx| s.search("compact", w, cx));
    ui.settle();
    let at = |v: gpui::Pixels| f32::from(v);
    let field = ui.cx.debug_bounds("hooks-search").unwrap();
    let icon = ui.cx.debug_bounds("hooks-search-icon").unwrap();
    let clear = ui.cx.debug_bounds("hooks-search-clear").unwrap();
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

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.fail_list(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(&mut ui.cx, "hooks-error", &["hooks-refresh"]);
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
fn the_header_s_error_is_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.fail_list(Some(&long));
    let mut ui = open(&mut app, data);
    assert_eq!(drag_copy(&mut ui.cx, "hooks-error"), long);
}
