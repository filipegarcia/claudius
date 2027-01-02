//! The Permissions page in a headless window (`TestAppContext`, CoreText)
//! over the fixture: the reads on mount, the columns, the lint icons and
//! the typed draft's warnings, add (typed, Enter and the + button) and
//! remove with the deltas they send and the merged list, the toggles and
//! "loading…", a failed save's banner through the rollback read, the
//! scope toggle and file buttons, the Auto mode tab (its read, typing and
//! blur, Keep built-in rules, classify-all-shell, the reset confirm), the
//! recent denials, the error state, the Chat link, the unmount, a new root
//! under the page (U21p6i2) and a denials read it drops (U21p6i5), and the
//! header and its scope toggle on the TS's lines (U13g5). macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

#[path = "../../claudius-app/tests/support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_permissions::PermissionsData;
use claudius_permissions::data::{Delta, Reply, Save, SaveReply};
use claudius_permissions::fixture::{
    Call, DEMO_CWD, DEMO_SESSION, DEMO_WORKSPACE, FixturePermissionsData, Gate, demo_route,
};
use claudius_permissions::page::PermissionsPage;
use claudius_permissions::types::{Flag, IaScope, RecentDenial, RuleKind, Scope, Section, Tab};
use claudius_permissions::view::{PermissionsEvent, PermissionsScreen, RouteInfo};
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<PermissionsScreen>,
    data: FixturePermissionsData,
    events: Arc<Mutex<Vec<PermissionsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixturePermissionsData) -> Ui {
    let d: Arc<dyn PermissionsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| PermissionsScreen::new(d, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &PermissionsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    // An active window, as the app's: focus and blur reach the inputs.
    cx.update(|window, _| window.activate_window());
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

    fn type_into(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_keystrokes("cmd-a backspace");
        self.cx.simulate_input(text);
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&PermissionsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn act(
        &mut self,
        f: impl FnOnce(&mut PermissionsPage) -> Vec<claudius_permissions::page::Out>,
    ) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.act(f, cx)));
        self.settle();
    }

    fn saves(&self) -> Vec<Save> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Save(s) => Some(s),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn mounting_reads_the_rules_the_session_and_its_denials() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Rules {
                cwd: DEMO_CWD.into()
            },
            Call::Sessions {
                cwd: DEMO_CWD.into()
            },
            Call::Denials {
                session_id: DEMO_SESSION.into()
            }
        ]
    );
    assert!(!ui.page(|p| p.loading));
    assert!(!ui.drawn("permissions-loading"));
    assert!(ui.drawn("permissions-header"));
    assert!(ui.drawn("permissions-file-project"));
    assert!(ui.drawn("permissions-file-local"));
    assert!(!ui.drawn("permissions-file-user"));
    assert!(!ui.drawn("permissions-tab-rules"));
    assert!(ui.drawn("permissions-syntax"));
    // The project file's columns, with their rows.
    for (k, n) in [("allow", 4), ("ask", 2), ("deny", 2)] {
        assert!(ui.drawn(&format!("permissions-column-{k}")));
        for i in 0..n {
            assert!(ui.drawn(&format!("permission-rule-{k}-{i}")), "{k} {i}");
        }
        assert!(!ui.drawn(&format!("permission-rule-{k}-{n}")));
    }
    // The flags: reads on (the project file), writes off; no deny flag on
    // the workspace side.
    assert!(ui.drawn("block-reads-outside-working-dirs"));
    assert!(ui.drawn("block-writes-outside-working-dirs"));
    assert!(!ui.drawn("deny-instead-of-prompting"));
    // Three denials, the newest first.
    assert!(ui.drawn("recent-denials-count"));
    for i in 0..3 {
        assert!(ui.drawn(&format!("recent-denial-entry-{i}")));
    }
    let newest = ui.page(|p| p.denials_newest_first()[0].tool_name.clone());
    assert_eq!(newest, "WebFetch");
    // The columns sit side by side at this width (`lg:grid-cols-3`).
    let allow = ui.cx.debug_bounds("permissions-column-allow").unwrap();
    let deny = ui.cx.debug_bounds("permissions-column-deny").unwrap();
    assert_eq!(allow.origin.y, deny.origin.y);
    assert!(deny.origin.x > allow.origin.x);
}

#[test]
fn saved_rules_carry_their_lint_icons() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // allow: npm run * (none), git * main (bash), Edit (none), Write(path).
    assert!(!ui.drawn("permission-rule-bash-wildcard-warning-icon-allow-0"));
    assert!(ui.drawn("permission-rule-bash-wildcard-warning-icon-allow-1"));
    assert!(ui.drawn("permission-rule-warning-icon-allow-3"));
    // ask: `Bash(git push *)` is a trailing wildcard, and not allow anyway.
    assert!(!ui.drawn("permission-rule-bash-wildcard-warning-icon-ask-0"));
    // The local file's env-wildcard rule.
    ui.click("permissions-file-local");
    assert_eq!(ui.page(|p| p.scope), Scope::Local);
    assert!(ui.drawn("permission-rule-bash-env-wildcard-warning-icon-allow-0"));
    assert!(!ui.drawn("permission-rule-bash-wildcard-warning-icon-allow-0"));
    assert!(ui.drawn("permissions-empty-ask"));
    assert!(ui.drawn("permissions-empty-deny"));
}

#[test]
fn typing_a_rule_shows_its_warnings_and_enter_adds_it() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.type_into("permission-rule-input-allow", "Bash(PORT=* npm start)");
    assert_eq!(
        ui.page(|p| p.draft(RuleKind::Allow).to_owned()),
        "Bash(PORT=* npm start)"
    );
    assert!(ui.drawn("permission-rule-bash-env-wildcard-warning-allow"));
    assert!(!ui.drawn("permission-rule-bash-wildcard-warning-allow"));
    // The same text in the ask column warns of nothing.
    ui.type_into("permission-rule-input-ask", "Bash(PORT=* npm start)");
    assert!(!ui.drawn("permission-rule-bash-env-wildcard-warning-ask"));
    ui.type_into("permission-rule-input-deny", "Glob(./x) y\\(");
    assert!(!ui.drawn("permission-rule-warning-deny"));
    assert!(ui.drawn("permission-rule-trailing-garbage-warning-deny"));
    assert!(ui.drawn("permission-rule-windows-paren-warning-deny"));
    ui.type_into("permission-rule-input-deny", "Glob(./src/**)");
    assert!(ui.drawn("permission-rule-warning-deny"));
    assert!(!ui.drawn("permission-rule-trailing-garbage-warning-deny"));
    ui.data.clear_calls();
    ui.click("permission-rule-input-allow");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Allow,
            delta: Delta::Add("Bash(PORT=* npm start)".into()),
        }]
    );
    assert_eq!(ui.page(|p| p.draft(RuleKind::Allow).to_owned()), "");
    assert!(!ui.drawn("permission-rule-bash-env-wildcard-warning-allow"));
    assert!(ui.drawn("permission-rule-allow-4"));
    assert!(ui.drawn("permission-rule-bash-env-wildcard-warning-icon-allow-4"));
    assert_eq!(
        ui.data.permissions(Scope::Project)["allow"][4],
        json!("Bash(PORT=* npm start)")
    );
    // The cleared input takes the same text again.
    ui.type_into("permission-rule-input-allow", "Bash(PORT=* npm start)");
    assert_eq!(
        ui.page(|p| p.draft(RuleKind::Allow).to_owned()),
        "Bash(PORT=* npm start)"
    );
    assert!(ui.drawn("permission-rule-bash-env-wildcard-warning-allow"));
}

#[test]
fn the_plus_button_adds_and_is_disabled_for_a_blank_draft() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permission-rule-add-deny");
    assert!(ui.saves().is_empty());
    ui.type_into("permission-rule-input-deny", "   ");
    ui.click("permission-rule-add-deny");
    assert!(ui.saves().is_empty());
    ui.type_into("permission-rule-input-deny", "  WebSearch ");
    ui.click("permission-rule-add-deny");
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Deny,
            delta: Delta::Add("WebSearch".into()),
        }]
    );
    assert_eq!(
        ui.page(|p| p.list(RuleKind::Deny).clone()),
        ["Read(./.env)", "Bash(rm -rf *)", "WebSearch"]
    );
}

#[test]
fn a_save_shows_the_server_s_merged_list() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // Someone hand-adds a rule to the file after the page read it.
    ui.data.hand_add(Scope::Project, "ask", "Bash(make *)");
    ui.type_into("permission-rule-input-ask", "Read(./docs/**)");
    ui.click("permission-rule-add-ask");
    assert_eq!(
        ui.page(|p| p.list(RuleKind::Ask).clone()),
        [
            "Bash(git push *)",
            "WebFetch",
            "Bash(make *)",
            "Read(./docs/**)"
        ]
    );
    assert!(ui.drawn("permission-rule-ask-3"));
}

#[test]
fn remove_sends_the_delta_and_drops_the_row() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permission-rule-remove-deny-1");
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Deny,
            delta: Delta::Remove("Bash(rm -rf *)".into()),
        }]
    );
    assert_eq!(
        ui.page(|p| p.list(RuleKind::Deny).clone()),
        ["Read(./.env)"]
    );
    assert!(!ui.drawn("permission-rule-deny-1"));
    assert_eq!(
        ui.data.permissions(Scope::Project)["deny"],
        json!(["Read(./.env)"])
    );
}

/// GF575: a rule's Remove is its own: once it is gone, the press or the key
/// that is still down does nothing to the rule that took its place.
#[test]
fn a_press_on_remove_stays_with_its_rule() {
    let deny = ["Read(./.env)", "Bash(rm -rf *)"];
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    assert_eq!(ui.page(|p| p.list(RuleKind::Deny).clone()), deny);

    // Pressed on the first row, which goes before the button is let go.
    let at = ui
        .cx
        .debug_bounds("permission-rule-remove-deny-0")
        .unwrap()
        .center();
    ui.cx
        .simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(|p| p.remove(RuleKind::Deny, deny[0]), cx);
        })
    });
    ui.settle();
    ui.cx
        .simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
    ui.settle();
    assert_eq!(ui.page(|p| p.list(RuleKind::Deny).clone()), [deny[1]]);
}

#[test]
fn a_held_save_shows_at_once() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Save);
    let mut ui = open(&mut app, data);
    ui.click("permission-rule-remove-allow-0");
    assert_eq!(ui.page(|p| p.list(RuleKind::Allow).len()), 3);
    ui.data.release(Gate::Save);
    ui.settle();
    assert_eq!(ui.page(|p| p.list(RuleKind::Allow).len()), 3);
    assert_eq!(ui.page(|p| p.save_error.clone()), None);
}

#[test]
fn a_failed_save_shows_the_banner_through_the_rollback_until_one_lands() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.data.fail_saves(Some(SaveReply::Failed {
        status: 500,
        body: Some(
            json!({"error": "Couldn't save .claude/settings.json: permission denied (EACCES)"}),
        ),
    }));
    ui.type_into("permission-rule-input-allow", "Bash(ls)");
    ui.click("permission-rule-add-allow");
    assert!(ui.drawn("permissions-save-error"));
    assert_eq!(
        ui.page(|p| p.save_error.clone()).as_deref(),
        Some("Couldn't save .claude/settings.json: permission denied (EACCES)")
    );
    // The rollback read ran and dropped the rule; the banner stayed.
    assert_eq!(
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Rules { .. }))
            .count(),
        2
    );
    assert_eq!(ui.page(|p| p.list(RuleKind::Allow).len()), 4);
    assert!(!ui.drawn("permission-rule-allow-4"));
    // The banner sits above the scroll area, not in it.
    let banner = ui.cx.debug_bounds("permissions-save-error").unwrap();
    let scroll = ui.cx.debug_bounds("permissions-scroll").unwrap();
    assert!(banner.origin.y + banner.size.height <= scroll.origin.y);
    // No `{error}`: `save failed: <status>`.
    ui.data.fail_saves(Some(SaveReply::Failed {
        status: 422,
        body: None,
    }));
    ui.click("block-writes-outside-working-dirs");
    assert_eq!(
        ui.page(|p| p.save_error.clone()).as_deref(),
        Some("save failed: 422")
    );
    // The next landed save clears it.
    ui.data.fail_saves(None);
    ui.click("block-writes-outside-working-dirs");
    assert!(!ui.drawn("permissions-save-error"));
}

#[test]
fn the_flags_are_disabled_until_the_read_lands() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Rules);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("permissions-loading"));
    ui.click("block-reads-outside-working-dirs");
    assert!(ui.saves().is_empty());
    ui.data.release(Gate::Rules);
    ui.settle();
    assert!(!ui.drawn("permissions-loading"));
    assert!(ui.page(|p| p.flag(Flag::BlockReads)));
    ui.click("block-reads-outside-working-dirs");
    assert_eq!(
        ui.saves(),
        [Save::Flag {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            flag: Flag::BlockReads,
            on: false
        }]
    );
    assert_eq!(
        ui.data.permissions(Scope::Project)["blockReadsOutsideWorkingDirectories"],
        json!(false)
    );
}

#[test]
fn the_account_side_shows_the_user_file_its_deny_flag_and_the_tabs() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    assert_eq!(
        ui.page(|p| (p.ia_scope, p.scope)),
        (IaScope::Account, Scope::User)
    );
    assert!(ui.drawn("permissions-file-user"));
    assert!(!ui.drawn("permissions-file-project"));
    assert!(ui.drawn("permissions-tab-rules"));
    assert!(ui.drawn("permissions-tab-auto-mode"));
    assert!(ui.drawn("deny-instead-of-prompting"));
    assert!(ui.drawn("permission-rule-allow-2"));
    ui.click("deny-instead-of-prompting");
    assert_eq!(
        ui.saves(),
        [Save::Flag {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            flag: Flag::DenyInsteadOfPrompting,
            on: true
        }]
    );
    ui.click("permissions-scope-workspace");
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    assert!(!ui.drawn("deny-instead-of-prompting"));
}

#[test]
fn the_auto_mode_tab_reads_edits_and_commits_on_blur() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    assert_eq!(ui.page(|p| p.tab), Tab::AutoMode);
    assert!(ui.data.calls().contains(&Call::AutoMode));
    assert!(ui.drawn("auto-mode-card"));
    assert!(!ui.drawn("permissions-column-allow"));
    assert!(!ui.drawn("recent-denials-section"));
    assert!(!ui.drawn("block-reads-outside-working-dirs"));
    let env = ui.page(|p| {
        p.auto
            .as_ref()
            .unwrap()
            .section(Section::Environment)
            .draft
            .clone()
    });
    assert_eq!(
        env,
        "The claudius GitHub org and its repos\nThe staging bucket s3://claudius-staging"
    );
    ui.data.clear_calls();
    ui.type_into(
        "auto-mode-soft-deny",
        "Force-pushing to main\n  Dropping tables ",
    );
    assert!(ui.data.calls().is_empty(), "typing doesn't save");
    let typed = ui.page(|p| {
        p.auto
            .as_ref()
            .unwrap()
            .section(Section::SoftDeny)
            .draft
            .clone()
    });
    assert_eq!(typed, "Force-pushing to main\n  Dropping tables ");
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    assert_eq!(
        ui.data.calls(),
        [Call::AutoSave {
            key: "soft_deny".into(),
            value: json!(["Force-pushing to main", "Dropping tables"]),
            base: Some(json!(["Force-pushing to main"])),
        }]
    );
    assert_eq!(
        ui.data.auto_mode_config()["soft_deny"],
        json!(["Force-pushing to main", "Dropping tables"])
    );
    // Keep built-in rules commits the draft with the sentinel.
    ui.data.clear_calls();
    ui.click("auto-mode-hard-deny-keep-defaults");
    assert_eq!(
        ui.data.calls(),
        [Call::AutoSave {
            key: "hard_deny".into(),
            value: json!(["$defaults", "Deleting production data"]),
            base: Some(json!(["Deleting production data"])),
        }]
    );
    ui.data.clear_calls();
    ui.click("auto-mode-classify-all-shell");
    assert_eq!(
        ui.data.calls(),
        [Call::AutoSave {
            key: "classifyAllShell".into(),
            value: json!(true),
            base: None,
        }]
    );
    // Back to Rules: the tab unmounts.
    ui.click("permissions-tab-rules");
    assert!(ui.page(|p| p.auto.is_none()));
    assert!(ui.drawn("permissions-column-allow"));
}

#[test]
fn a_failed_auto_mode_save_shows_its_error_and_rereads() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.fail_auto_saves(Some(Reply::Failed {
        status: 500,
        body: Some(json!({
            "error": "Not saved: couldn't write ~/.claude/settings.json — permission denied (EACCES)."
        })),
    }));
    data.hold(Gate::AutoMode);
    let mut ui = open(&mut app, data);
    ui.act(|p| {
        p.set_ia_scope(IaScope::Account);
        p.set_tab(Tab::AutoMode)
    });
    assert!(ui.page(|p| p.auto.as_ref().unwrap().loading));
    ui.data.release(Gate::AutoMode);
    ui.settle();
    ui.data.hold(Gate::AutoMode);
    ui.click("auto-mode-classify-all-shell");
    assert!(ui.drawn("auto-mode-save-error"));
    // The strip sits above the scroll area, like rule save errors.
    let banner = ui.cx.debug_bounds("auto-mode-save-error").unwrap();
    let scroll = ui.cx.debug_bounds("permissions-scroll").unwrap();
    assert!(banner.origin.y + banner.size.height <= scroll.origin.y);
    assert_eq!(
        ui.page(|p| p.auto_mode_save_error.clone()).as_deref(),
        Some("Not saved: couldn't write ~/.claude/settings.json — permission denied (EACCES).")
    );
    assert!(ui.page(|p| p.auto.as_ref().unwrap().loading));
    ui.data.release(Gate::AutoMode);
    ui.settle();
    // Rollback read restores config, while the save error strip survives.
    let a = ui.page(|p| p.auto.clone().unwrap());
    assert_eq!(a.error, None);
    assert!(a.save_error.is_some());
    assert!(ui.drawn("auto-mode-save-error"));
    assert!(!a.config.contains_key("classifyAllShell"));
    // Network rejection names Claudius and ~/.claude/settings.json.
    ui.data
        .fail_auto_saves(Some(Reply::Rejected("Failed to fetch".into())));
    ui.click("auto-mode-classify-all-shell");
    assert_eq!(
        ui.page(|p| p.auto_mode_save_error.clone()).as_deref(),
        Some(
            "Not saved: couldn't reach Claudius to update ~/.claude/settings.json (Failed to fetch)."
        )
    );
    // Reset failure uses the same strip.
    ui.data.fail_reset(Some(Reply::Failed {
        status: 503,
        body: None,
    }));
    ui.click("auto-mode-reset");
    ui.click("auto-mode-reset-ok");
    assert_eq!(
        ui.page(|p| p.auto_mode_save_error.clone()).as_deref(),
        Some("Not saved: couldn't update ~/.claude/settings.json (HTTP 503).")
    );
    // The next landed save clears the strip.
    ui.data.fail_auto_saves(None);
    ui.click("auto-mode-classify-all-shell");
    assert!(!ui.drawn("auto-mode-save-error"));
    assert_eq!(ui.page(|p| p.auto_mode_save_error.clone()), None);
}

#[test]
fn a_refused_rule_keeps_its_draft_and_a_saved_invalid_rule_gets_a_red_icon() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    // A hand-edited bad rule already in the file.
    data.hand_add(Scope::Project, "deny", "rm -rf");
    let mut ui = open(&mut app, data);
    // The saved bad rule (index 2 in Project deny) gets the red skipped icon.
    assert!(!ui.drawn("permission-rule-skipped-icon-deny-0"));
    assert!(!ui.drawn("permission-rule-skipped-icon-deny-1"));
    assert!(ui.drawn("permission-rule-skipped-icon-deny-2"));
    // Removing an already-saved invalid rule is still allowed.
    ui.click("permission-rule-remove-deny-2");
    assert!(!ui.drawn("permission-rule-skipped-icon-deny-2"));
    assert_eq!(ui.page(|p| p.list(RuleKind::Deny).len()), 2);

    // Submitting a refused rule keeps the draft and shows the reason.
    ui.data.clear_calls();
    ui.type_into("permission-rule-input-deny", "rm -rf");
    ui.click("permission-rule-add-deny");
    assert!(ui.saves().is_empty());
    assert_eq!(ui.page(|p| p.draft(RuleKind::Deny).to_owned()), "rm -rf");
    assert!(ui.drawn("permission-rule-refused-deny"));
    assert!(!ui.drawn("permission-rule-refused-allow"));
    // Typing clears the refusal.
    ui.type_into("permission-rule-input-deny", "Bash(rm -rf /tmp/*)");
    assert!(!ui.drawn("permission-rule-refused-deny"));
    // Submitting the fixed rule succeeds.
    ui.click("permission-rule-add-deny");
    assert_eq!(ui.saves().len(), 1);
    assert_eq!(ui.page(|p| p.draft(RuleKind::Deny).to_owned()), "");
}

/// cc-parity-2.1.355-mcp-drive-path (CC 2.1.354): an MCP ask / deny rule
/// with a bare `C:/` path gets the warning icon when saved and the warning
/// while typed (it still adds); in allow it's refused, not warned about; a
/// real parameter name clears it.
#[test]
fn cc_parity_2_1_355_an_mcp_rule_with_a_drive_path_is_warned_about() {
    const RULE: &str = "mcp__fs__read_file(C:/repo/**)";
    let mut app = app();
    let data = FixturePermissionsData::empty();
    data.set_permissions(
        Scope::Project,
        json!({"allow": [], "ask": ["mcp__fs__write_file(D:/data/**)"], "deny": []}),
    );
    let mut ui = open(&mut app, data);
    // The saved ask rule: the icon, and not "skipped".
    assert!(ui.drawn("permission-rule-ask-0"));
    assert!(ui.drawn("permission-rule-mcp-drive-path-warning-icon-ask-0"));
    assert!(!ui.drawn("permission-rule-skipped-icon-ask-0"));
    // Allow: no drive-path warning (Add refuses it).
    ui.type_into("permission-rule-input-allow", RULE);
    assert!(!ui.drawn("permission-rule-mcp-drive-path-warning-allow"));
    ui.click("permission-rule-add-allow");
    assert!(ui.drawn("permission-rule-refused-allow"));
    assert!(!ui.drawn("permission-rule-mcp-drive-path-warning-allow"));
    ui.type_into("permission-rule-input-allow", "");
    // Deny: the warning while typing, no refusal; Enter adds it.
    ui.type_into("permission-rule-input-deny", RULE);
    assert!(ui.drawn("permission-rule-mcp-drive-path-warning-deny"));
    assert!(!ui.drawn("permission-rule-refused-deny"));
    ui.data.clear_calls();
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Deny,
            delta: Delta::Add(RULE.into()),
        }]
    );
    assert!(!ui.drawn("permission-rule-mcp-drive-path-warning-deny"));
    assert!(ui.drawn("permission-rule-mcp-drive-path-warning-icon-deny-0"));
    // A real parameter name clears the warning.
    ui.type_into(
        "permission-rule-input-deny",
        "mcp__fs__read_file(path:C:/repo/**)",
    );
    assert!(!ui.drawn("permission-rule-mcp-drive-path-warning-deny"));
}

#[test]
fn mcp_parameter_rules_load_in_deny_and_ask_and_are_refused_in_allow() {
    const RULE: &str = "mcp__github__create_pull_request(repo:acme*)";
    let mut app = app();
    let data = FixturePermissionsData::demo();
    // Saved MCP parameter rules: valid in deny/ask (no red skipped icon),
    // invalid in allow (red skipped icon).
    data.hand_add(Scope::Project, "deny", RULE);
    data.hand_add(Scope::Project, "ask", RULE);
    data.hand_add(Scope::Project, "allow", RULE);
    let mut ui = open(&mut app, data);
    // Project demo has 2 deny, 2 ask, 4 allow before hand_add.
    assert!(!ui.drawn("permission-rule-skipped-icon-deny-2"));
    assert!(!ui.drawn("permission-rule-skipped-icon-ask-2"));
    assert!(ui.drawn("permission-rule-skipped-icon-allow-4"));

    // Submitting an MCP parameter rule in allow is refused and keeps the draft.
    ui.data.clear_calls();
    ui.type_into("permission-rule-input-allow", "mcp__srv__tool(param:val)");
    ui.click("permission-rule-add-allow");
    assert!(ui.saves().is_empty());
    assert!(ui.drawn("permission-rule-refused-allow"));
    assert_eq!(
        ui.page(|p| p.draft(RuleKind::Allow).to_owned()),
        "mcp__srv__tool(param:val)"
    );

    // Server-level parenthesised MCP rule is refused in deny too.
    ui.type_into("permission-rule-input-deny", "mcp__srv(param:val)");
    ui.click("permission-rule-add-deny");
    assert!(ui.saves().is_empty());
    assert!(ui.drawn("permission-rule-refused-deny"));

    // One named MCP tool's parameter rule succeeds in deny and ask.
    ui.type_into("permission-rule-input-deny", "mcp__srv__tool(param:val)");
    assert!(!ui.drawn("permission-rule-refused-deny"));
    ui.click("permission-rule-add-deny");
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Deny,
            delta: Delta::Add("mcp__srv__tool(param:val)".into()),
        }]
    );
    assert_eq!(ui.page(|p| p.draft(RuleKind::Deny).to_owned()), "");
    assert!(!ui.drawn("permission-rule-skipped-icon-deny-3"));

    ui.data.clear_calls();
    ui.type_into("permission-rule-input-ask", "mcp__srv__tool(param:val)");
    ui.click("permission-rule-add-ask");
    assert_eq!(
        ui.saves(),
        [Save::Rule {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            kind: RuleKind::Ask,
            delta: Delta::Add("mcp__srv__tool(param:val)".into()),
        }]
    );
    assert_eq!(ui.page(|p| p.draft(RuleKind::Ask).to_owned()), "");
    assert!(!ui.drawn("permission-rule-skipped-icon-ask-3"));
}

#[test]
fn reset_asks_then_clears_and_rereads() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    ui.click("auto-mode-reset");
    assert!(ui.drawn("auto-mode-reset-confirm"));
    ui.click("auto-mode-reset-cancel");
    assert!(!ui.drawn("auto-mode-reset-confirm"));
    assert!(!ui.data.calls().contains(&Call::AutoReset));
    ui.click("auto-mode-reset");
    ui.data.clear_calls();
    ui.click("auto-mode-reset-ok");
    assert_eq!(ui.data.calls(), [Call::AutoReset, Call::AutoMode]);
    assert!(ui.data.auto_mode_config().is_empty());
    let a = ui.page(|p| p.auto.clone().unwrap());
    assert!(!a.has_config());
    assert_eq!(a.section(Section::Environment).draft, "");
    // At the defaults, the button is disabled.
    ui.click("auto-mode-reset");
    assert!(!ui.drawn("auto-mode-reset-confirm"));
}

#[test]
fn an_empty_workspace_says_no_rules_and_no_denials() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::empty());
    for k in ["allow", "ask", "deny"] {
        assert!(ui.drawn(&format!("permissions-empty-{k}")));
    }
    assert!(ui.drawn("recent-denials-empty"));
    assert!(!ui.drawn("recent-denials-count"));
    // No live session: no denials read.
    assert!(
        !ui.data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Denials { .. }))
    );
}

#[test]
fn a_failed_read_shows_its_error_in_the_header() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.fail_rules(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("permissions-error"));
    assert_eq!(ui.page(|p| p.error.clone()).as_deref(), Some("HTTP 500"));
    assert!(ui.drawn("permissions-empty-allow"));
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-chat-link");
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        [PermissionsEvent::Navigate("/".into())]
    );
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Rules);
    let mut ui = open(&mut app, data);
    let screen = ui.screen.clone();
    // The same workspace again keeps the page.
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx)));
    assert_eq!(
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Rules { .. }))
            .count(),
        1
    );
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx)));
    ui.settle();
    assert!(ui.cx.read(|cx| screen.read(cx).page().is_none()));
    assert!(!ui.drawn("permissions-header"));
    // The held read of the unmounted page lands nowhere.
    ui.data.release(Gate::Rules);
    ui.settle();
    ui.data.clear_calls();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(
        ui.data.calls()[0],
        Call::Rules {
            cwd: DEMO_CWD.into()
        }
    );
    assert!(ui.page(|p| !p.loading && p.list(RuleKind::Allow).len() == 4));
}

impl Ui {
    /// A pointer wheel of `dy` over the page's body.
    fn wheel(&mut self, dy: f32) {
        let at = self.cx.debug_bounds("permissions-scroll").unwrap().center();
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
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.sync(route, ThemeName::Dark, cx)));
        self.settle();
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
/// page.tsx:142's `overflow-y-auto` div), and so does a return made in one
/// update; the frames of one page, and the same root again, keep the
/// reader's offset (U21p6i).
#[test]
fn another_workspace_s_page_opens_its_body_at_the_top() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("permissions-syntax").unwrap().origin.y;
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
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(None, ThemeName::Dark, cx);
            s.sync(Some(other_route()), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(top(&mut ui), fresh);
}

/// Another workspace over the same root is a new page too (U21p6i1):
/// `createWorkspace` doesn't stop two workspaces sharing a root
/// (workspaces-store.ts:385-413), and the TS's switch between them loads a
/// new document (`select`, useWorkspaces.ts:157-181). Its body opens at the
/// top, its scope and tab start over and the rules are read again; the same
/// workspace's frames keep all of it.
#[test]
fn another_workspace_over_the_same_root_is_a_new_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    let top = |ui: &mut Ui| ui.cx.debug_bounds("permissions-syntax").unwrap().origin.y;
    let reads = |ui: &Ui| {
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Rules { .. }))
            .count()
    };
    let twin = || RouteInfo {
        workspace: TWIN_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    };
    let fresh = top(&mut ui);

    // claudius's page on the Account scope, scrolled: its frames keep it.
    ui.click("permissions-scope-account");
    ui.wheel(-120.);
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh - px(100.), "{scrolled:?} from {fresh:?}");
    let before = reads(&ui);
    ui.sync(Some(demo_route()));
    assert_eq!(top(&mut ui), scrolled);
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
    assert_eq!(reads(&ui), before);

    // The twin's page: a new one, over the same root.
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.cwd().to_owned()), DEMO_CWD);
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace);
    assert_eq!(top(&mut ui), fresh);
    assert_eq!(reads(&ui), before + 1);

    // Its own Auto mode tab, kept by its frames.
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    ui.sync(Some(twin()));
    assert_eq!(ui.page(|p| p.tab), Tab::AutoMode);
    assert_eq!(reads(&ui), before + 1);

    // Back on claudius's: a new page again.
    ui.sync(Some(demo_route()));
    assert_eq!(
        ui.page(|p| (p.ia_scope, p.tab)),
        (IaScope::Workspace, Tab::Rules)
    );
    assert_eq!(top(&mut ui), fresh);
    assert_eq!(reads(&ui), before + 2);
}

/// A second workspace over the demo workspace's root.
const TWIN_WORKSPACE: &str = "wks_00000000a7e2";

/// The demo workspace's root, moved by another client (U21p6i2), and moved
/// again.
const MOVED_CWD: &str = "/Users/demo/projects/claudius";
const NEWER_CWD: &str = "/Users/demo/projects/claudius-2";
/// Live sessions over those roots.
const MOVED_SESSION: &str = "9b41d7e3-moved";
const NEWER_SESSION: &str = "c2e8a150-newer";

/// The demo workspace over `cwd`.
fn moved_route(cwd: &str) -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: cwd.into(),
    }
}

fn one_denial(tool: &str) -> Vec<RecentDenial> {
    vec![RecentDenial {
        tool_name: tool.into(),
        reason_type: "auto_deny".into(),
        at: Some(1_796_000_000_000.),
    }]
}

impl Ui {
    fn session(&mut self) -> Option<String> {
        self.page(|p| p.session_id.clone())
    }

    fn newest_denial(&mut self) -> String {
        self.page(|p| p.denials_newest_first()[0].tool_name.clone())
    }
}

/// The same workspace over a new root keeps its page (U21p6i2): another
/// client's save or another window's move changes the `rootPath`, and the
/// TS's page stays mounted once `useWorkspaces`' re-read lands
/// (useWorkspaces.ts:119-136; `WorkspaceIdGuard` keeps a known id's
/// children, WorkspaceRedirects.tsx:150-152). Its `[cwd]` effects run
/// again: the rules read for the new root (`usePermissions(cwd)`,
/// usePermissions.ts:66-125, U13g2; no "loading…") and the session lookup
/// (page.tsx:78-91). The Auto mode list (useAutoMode.ts:23-44) isn't keyed
/// on the cwd. The scope, the tab, Auto mode's typed list and dragged
/// height, a typed rule and the scroll stay; another session's denials are
/// read, the same session's (a root moved with its sessions) aren't.
#[test]
fn the_same_workspace_over_a_new_root_keeps_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // The Account side's Auto mode tab, a list typed and a corner dragged.
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    ui.drag_by("auto-mode-environment-resize", 40.);
    ui.act(|p| p.edit_section(Section::Allow, "Reading the repo"));
    let allow_draft = |ui: &mut Ui| {
        ui.page(|p| {
            p.auto
                .as_ref()
                .map(|a| a.section(Section::Allow).draft.clone())
        })
    };

    // The root moves, to a folder with another live session.
    ui.data
        .set_sessions(vec![(MOVED_SESSION.into(), MOVED_CWD.into())]);
    ui.data.set_denials(MOVED_SESSION, one_denial("Glob"));
    ui.data.clear_calls();
    ui.sync(Some(moved_route(MOVED_CWD)));
    assert_eq!(
        ui.data.calls(),
        [
            Call::Rules {
                cwd: MOVED_CWD.into()
            },
            Call::Sessions {
                cwd: MOVED_CWD.into()
            },
            Call::Denials {
                session_id: MOVED_SESSION.into()
            }
        ]
    );
    assert_eq!(ui.page(|p| p.cwd().to_owned()), MOVED_CWD);
    assert_eq!(
        ui.page(|p| (p.ia_scope, p.scope, p.tab)),
        (IaScope::Account, Scope::User, Tab::AutoMode)
    );
    assert_eq!(ui.page(|p| p.auto.as_ref().map(|a| a.generation)), Some(1));
    assert_eq!(allow_draft(&mut ui).as_deref(), Some("Reading the repo"));
    assert_eq!(ui.height("auto-mode-environment"), 120.);
    assert!(!ui.drawn("permissions-loading"));
    // The Rules tab shows the new session's denial.
    ui.click("permissions-tab-rules");
    assert_eq!(ui.session().as_deref(), Some(MOVED_SESSION));
    assert_eq!(ui.newest_denial(), "Glob");
    assert!(ui.drawn("recent-denial-entry-0") && !ui.drawn("recent-denial-entry-1"));

    // In a short window: a typed rule, the body scrolled.
    ui.cx.simulate_resize(size(px(1280.), px(300.)));
    ui.settle();
    ui.act(|p| p.set_draft(RuleKind::Deny, "Bash(rm *)"));
    let top = |ui: &mut Ui| ui.cx.debug_bounds("permissions-syntax").unwrap().origin.y;
    let fresh = top(&mut ui);
    ui.wheel(-120.);
    ui.wheel(-120.);
    let scrolled = top(&mut ui);
    assert!(scrolled < fresh - px(100.), "{scrolled:?} from {fresh:?}");

    // Moved again, with its session: the same session, no denials read.
    ui.data
        .set_sessions(vec![(MOVED_SESSION.into(), NEWER_CWD.into())]);
    ui.data.clear_calls();
    ui.sync(Some(moved_route(NEWER_CWD)));
    assert_eq!(
        ui.data.calls(),
        [
            Call::Rules {
                cwd: NEWER_CWD.into()
            },
            Call::Sessions {
                cwd: NEWER_CWD.into()
            }
        ]
    );
    assert_eq!(top(&mut ui), scrolled);
    assert_eq!(
        ui.page(|p| p.draft(RuleKind::Deny).to_owned()),
        "Bash(rm *)"
    );
    assert_eq!(ui.newest_denial(), "Glob");
    // The frames of the moved page keep it and read nothing.
    let seen = ui.data.calls().len();
    ui.sync(Some(moved_route(NEWER_CWD)));
    assert_eq!(ui.data.calls().len(), seen);
    assert_eq!(top(&mut ui), scrolled);
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
}

/// A session lookup for a root the page has left is dropped (U21p6i2): the
/// TS's `[cwd]` effect sets `cancelled` on the lookup in flight
/// (page.tsx:68, :72, :78). Here the root moves twice before either lookup
/// lands, and the first lands last. Until a lookup lands the demo session's
/// denials stay (the TS keeps `sessionId` until `setSessionId`).
#[test]
fn a_lookup_for_a_root_the_page_left_is_dropped() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.set_sessions(vec![
        (DEMO_SESSION.into(), DEMO_CWD.into()),
        (MOVED_SESSION.into(), MOVED_CWD.into()),
        (NEWER_SESSION.into(), NEWER_CWD.into()),
    ]);
    data.set_denials(MOVED_SESSION, one_denial("Glob"));
    data.set_denials(NEWER_SESSION, one_denial("Grep"));
    let mut ui = open(&mut app, data);
    ui.data.hold(Gate::Sessions);
    ui.data.clear_calls();
    ui.sync(Some(moved_route(MOVED_CWD)));
    ui.sync(Some(moved_route(NEWER_CWD)));
    // Each root's rules read (U13g2) next to its lookup.
    let lookups = [
        Call::Rules {
            cwd: MOVED_CWD.into(),
        },
        Call::Sessions {
            cwd: MOVED_CWD.into(),
        },
        Call::Rules {
            cwd: NEWER_CWD.into(),
        },
        Call::Sessions {
            cwd: NEWER_CWD.into(),
        },
    ];
    assert_eq!(ui.data.calls(), lookups);
    assert_eq!(ui.session().as_deref(), Some(DEMO_SESSION));
    assert!(ui.drawn("recent-denial-entry-2"));

    // The newer root's lookup lands first: its session's denial.
    ui.data.release_newest(Gate::Sessions);
    ui.settle();
    assert_eq!(ui.session().as_deref(), Some(NEWER_SESSION));
    assert_eq!(ui.newest_denial(), "Grep");
    // The first root's, late, is dropped: no read of its denials.
    ui.data.release(Gate::Sessions);
    ui.settle();
    assert_eq!(ui.session().as_deref(), Some(NEWER_SESSION));
    assert_eq!(ui.newest_denial(), "Grep");
    let mut all = lookups.to_vec();
    all.push(Call::Denials {
        session_id: NEWER_SESSION.into(),
    });
    assert_eq!(ui.data.calls(), all);
    assert!(ui.drawn("recent-denial-entry-0") && !ui.drawn("recent-denial-entry-1"));
}

/// A denials read from before the session changed is dropped (U21p6i5):
/// `useRecentDenials`' `[sessionId]` effect aborts its read on cleanup
/// (useRecentDenials.ts:34-66). The root moves to a folder with no live
/// session and back before the first read lands: the session goes to none
/// and returns, two reads for the same session are in flight, and the
/// first lands last.
#[test]
fn a_denials_read_from_before_the_session_changed_is_dropped() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Denials);
    let mut ui = open(&mut app, data);
    assert_eq!(ui.session().as_deref(), Some(DEMO_SESSION));
    assert!(!ui.drawn("recent-denial-entry-0"));
    ui.sync(Some(moved_route(MOVED_CWD)));
    assert_eq!(ui.session(), None);
    ui.data.set_denials(DEMO_SESSION, one_denial("Glob"));
    ui.sync(Some(demo_route()));
    assert_eq!(ui.session().as_deref(), Some(DEMO_SESSION));
    let reads = ui
        .data
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::Denials { .. }))
        .count();
    assert_eq!(reads, 2);

    // The second read lands first; the first, late, is dropped.
    ui.data.release_newest(Gate::Denials);
    ui.settle();
    assert_eq!(ui.newest_denial(), "Glob");
    ui.data.release(Gate::Denials);
    ui.settle();
    assert_eq!(ui.newest_denial(), "Glob");
    assert!(ui.drawn("recent-denial-entry-0") && !ui.drawn("recent-denial-entry-1"));
}

#[test]
fn a_narrow_window_stacks_the_columns() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.cx.simulate_resize(size(px(900.), px(1400.)));
    ui.settle();
    let allow = ui.cx.debug_bounds("permissions-column-allow").unwrap();
    let ask = ui.cx.debug_bounds("permissions-column-ask").unwrap();
    assert!(ask.origin.y > allow.origin.y);
    assert_eq!(ask.origin.x, allow.origin.x);
}

// ---- resize-y (U13g3) ---------------------------------------------------------

impl Ui {
    fn height(&mut self, selector: &'static str) -> f32 {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        f32::from(b.size.height)
    }

    /// A left-button drag from the centre of `selector` by `dy`, in steps.
    fn drag_by(&mut self, selector: &'static str, dy: f32) {
        let from = self.cx.debug_bounds(selector).unwrap().center();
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
}

#[test]
fn an_auto_mode_textarea_s_corner_drags_its_height() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    // `rows={4}`: 80 px until a drag, every section.
    for s in [
        "auto-mode-environment",
        "auto-mode-allow",
        "auto-mode-soft-deny",
        "auto-mode-hard-deny",
    ] {
        assert_eq!(ui.height(s), 80., "{s}");
    }
    // The corner is the browser's 15 px resizer, in the box's bottom right
    // (inside its 1 px border).
    let area = ui.cx.debug_bounds("auto-mode-environment").unwrap();
    let corner = ui.cx.debug_bounds("auto-mode-environment-resize").unwrap();
    assert_eq!(f32::from(corner.size.height), 15.);
    assert_eq!(f32::from(corner.size.width), 15.);
    assert_eq!(
        corner.bottom_right(),
        area.bottom_right() - gpui::point(px(1.), px(1.))
    );

    ui.drag_by("auto-mode-environment-resize", 40.);
    assert_eq!(ui.height("auto-mode-environment"), 120.);
    assert_eq!(ui.height("auto-mode-allow"), 80.);
    // The next drag starts from the dragged height; the floor is 15 px.
    ui.drag_by("auto-mode-environment-resize", -500.);
    assert_eq!(ui.height("auto-mode-environment"), 15.);
    ui.drag_by("auto-mode-environment-resize", 20.);
    assert_eq!(ui.height("auto-mode-environment"), 35.);
    ui.drag_by("auto-mode-hard-deny-resize", 25.);
    assert_eq!(ui.height("auto-mode-hard-deny"), 105.);
    assert_eq!(ui.height("auto-mode-environment"), 35.);
    // The drags typed and saved nothing.
    assert!(
        !ui.data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::AutoSave { .. } | Call::Save(_)))
    );

    // Leaving the tab unmounts the sections: back at 4 rows.
    ui.click("permissions-tab-rules");
    ui.click("permissions-tab-auto-mode");
    assert_eq!(ui.height("auto-mode-environment"), 80.);
    assert_eq!(ui.height("auto-mode-hard-deny"), 80.);
    // And a drag there starts from them.
    ui.drag_by("auto-mode-environment-resize", 10.);
    assert_eq!(ui.height("auto-mode-environment"), 90.);
}

/// A new page's Auto mode textareas open at `rows={4}`, whatever the last
/// page's were dragged to: another workspace's page is a new document in
/// the TS (`select`, useWorkspaces.ts:157-181), and a return a new React
/// page (U21p6i). The new page's tab counts its mounts from 1 again, as
/// the dragged one did.
#[test]
fn a_new_page_s_auto_mode_textareas_open_at_four_rows() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let auto_tab = |ui: &mut Ui| {
        ui.click("permissions-scope-account");
        ui.click("permissions-tab-auto-mode");
    };
    auto_tab(&mut ui);
    ui.drag_by("auto-mode-environment-resize", 40.);
    assert_eq!(ui.height("auto-mode-environment"), 120.);
    // The host's frames (the same root) keep the drag.
    ui.sync(Some(demo_route()));
    assert_eq!(ui.height("auto-mode-environment"), 120.);

    // Another workspace's page.
    ui.sync(Some(other_route()));
    auto_tab(&mut ui);
    assert_eq!(ui.page(|p| p.auto.as_ref().map(|a| a.generation)), Some(1));
    assert_eq!(ui.height("auto-mode-environment"), 80.);

    // Off the route and back.
    ui.drag_by("auto-mode-allow-resize", 30.);
    assert_eq!(ui.height("auto-mode-allow"), 110.);
    ui.sync(None);
    ui.sync(Some(other_route()));
    auto_tab(&mut ui);
    assert_eq!(ui.height("auto-mode-allow"), 80.);
}

#[test]
fn the_corner_keeps_the_press_from_the_text() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    let draft = |ui: &mut Ui| {
        ui.page(|p| {
            p.auto
                .as_ref()
                .unwrap()
                .section(Section::Allow)
                .draft
                .clone()
        })
    };
    assert_eq!(draft(&mut ui), "");
    // A drag of the corner doesn't focus the textarea under it.
    ui.drag_by("auto-mode-allow-resize", 20.);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(draft(&mut ui), "");
    // A click in the text does.
    ui.click("auto-mode-allow");
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(draft(&mut ui), "x");
}

#[test]
fn a_press_on_the_text_doesn_t_resize() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    // A drag in the textarea itself (a text selection) leaves the height.
    ui.drag_by("auto-mode-allow", 30.);
    assert_eq!(ui.height("auto-mode-allow"), 80.);
}

// ---- U13g5: the header and its ScopeToggle on the TS's lines ----------------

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

/// U13g5: the header (page.tsx:118-127, `flex h-9 items-center gap-3
/// border-b px-4 text-xs`) and its ScopeToggle (ScopeToggle.tsx:32-72),
/// every number Chromium's (headless Chromium over the classes, Tailwind
/// v4's preflight and Geist; `par/cl-TOGGLE/scratch/measure/headers.out`),
/// where GPUI's own line is 1.618 times the text:
/// - the header 36 px. Chat (:119, its icon and text `gap-1`), the `·`
///   (:122), "Permissions" (:123), the error (:125) and "loading…" (:126)
///   are `text-xs`'s 16 px lines, 9.5 px down.
/// - the ScopeToggle (:124, ScopeToggle.tsx:36, `ml-2 inline-flex
///   items-center rounded-md border p-0.5 text-[10px]`): `text-[10px]`
///   sets no line, so it keeps `text-xs`'s unitless `calc(1 / 0.75)`,
///   13.33 px at 10 px. Its radios (:49, :63, `px-2 py-0.5 font-medium`)
///   are 17.33 px, 8.83 down; the toggle 23.33 px, 5.83 down. Both where
///   GPUI's 2x snap puts Chromium's edges: 9..26 and 6..29.
/// - across: Chat 16 px in (`px-4`); `gap-3` between the pieces, 8 px more
///   before the toggle (`ml-2`) and 12 more before the error and
///   "loading…" (`ml-3`); the radios 3 px inside the toggle (its border
///   and `p-0.5`) and side by side, each its text and `px-2`; a text's box
///   +1 px at most (GPUI rounds a text's width up).
#[test]
fn the_header_and_its_scope_toggle_are_on_the_ts_s_lines() {
    let (toggle, ws, acct) = (
        "permissions-scope-toggle",
        "permissions-scope-workspace",
        "permissions-scope-account",
    );
    // Workspace picked.
    let mut wrong = header_boxes(FixturePermissionsData::demo(), |_| {}, &[]);
    // Account picked.
    wrong.extend(header_boxes(
        FixturePermissionsData::demo(),
        |ui| ui.click(acct),
        &[],
    ));
    // A failed read: its error.
    let data = FixturePermissionsData::demo();
    data.fail_rules(Some("HTTP 500"));
    wrong.extend(header_boxes(
        data,
        |_| {},
        &[("permissions-error", 9.5, 16.)],
    ));
    // "loading…".
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Rules);
    wrong.extend(header_boxes(
        data,
        |_| {},
        &[("permissions-loading", 9.5, 16.)],
    ));

    // Across, in the demo, failed and loading.
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.left("permissions-chat-link", "permissions-header", 16.);
    b.width("permissions-chat-link", 44.031_25);
    b.width("permissions-dot", 2.421_875);
    b.width("permissions-title", 68.078_125);
    b.after("permissions-dot", "permissions-chat-link", 12.);
    b.after("permissions-title", "permissions-dot", 12.);
    b.after(toggle, "permissions-title", 12. + 8.);
    b.left(ws, toggle, 3.);
    b.after(acct, ws, 0.);
    b.right(acct, toggle, 3.);
    b.width(ws, 68.437_5);
    b.width(acct, 55.031_25);
    wrong.append(&mut b.wrong);
    let mut app = self::app();
    let data = FixturePermissionsData::demo();
    data.fail_rules(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.after("permissions-error", toggle, 12. + 12.);
    wrong.append(&mut b.wrong);
    let mut app = self::app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Rules);
    let mut ui = open(&mut app, data);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.after("permissions-loading", toggle, 12. + 12.);
    wrong.append(&mut b.wrong);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The header's boxes on the page over `data` after `act`: every piece's
/// top and height against Chromium's, and `more`'s.
fn header_boxes(
    data: FixturePermissionsData,
    act: impl FnOnce(&mut Ui),
    more: &[(&str, f32, f32)],
) -> Vec<String> {
    let head = "permissions-header";
    // Chromium's (top, height) of each piece in the header.
    let lines = [
        ("permissions-chat-link", 9.5, 16.),
        ("permissions-dot", 9.5, 16.),
        ("permissions-title", 9.5, 16.),
        ("permissions-scope-toggle", 5.828_125, 23.328_125),
        ("permissions-scope-workspace", 8.828_125, 17.328_125),
        ("permissions-scope-account", 8.828_125, 17.328_125),
    ];
    let mut app = app();
    let mut ui = open(&mut app, data);
    act(&mut ui);
    let mut b = Boxes {
        ui: &mut ui,
        wrong: Vec::new(),
    };
    b.at(head, "permissions-screen", 0., 36.);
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

/// U21p13n: the add-rule field is the TS's `px-2 py-1 font-mono text-xs`
/// box (page.tsx:692-701): 26 px, the text 9 px in on a 16 px line 5 px
/// down; not gpui-component's 32 px input on a 20 px line spilling out of
/// its frame.
#[test]
fn the_add_rule_field_is_the_ts_s_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    for sel in ["permission-rule-input-allow", "permission-rule-input-deny"] {
        ui.assert_text_box(sel, 26., 9., 5., 16.);
    }
}

/// GF574: the text of a checkbox toggles it, once, as its `<label>` does.
#[test]
fn a_checkbox_text_toggles_it_once() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let text = |ui: &mut Ui, id: &str| {
        let label: &'static str = Box::leak(format!("{id}-label").into_boxed_str());
        let b = ui.cx.debug_bounds(label).expect(label);
        // Beside the box, on the last line.
        let at = gpui::point(b.left() + gpui::px(40.), b.bottom() - gpui::px(4.));
        ui.cx.simulate_click(at, Modifiers::none());
        ui.settle();
    };
    use claudius_permissions::types::Flag;
    for flag in [Flag::BlockReads, Flag::BlockWrites] {
        let was = ui.page(|p| p.flag(flag));
        text(&mut ui, flag.id());
        assert_eq!(ui.page(|p| p.flag(flag)), !was, "{flag:?}");
        // The box itself still toggles once.
        ui.click(flag.id());
        assert_eq!(ui.page(|p| p.flag(flag)), was, "{flag:?}");
    }
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    let keeps = |ui: &mut Ui| ui.page(|p| p.auto.as_ref().unwrap().keep_defaults(Section::Allow));
    let was = keeps(&mut ui);
    text(&mut ui, "auto-mode-allow-keep-defaults");
    assert_eq!(keeps(&mut ui), !was);
    ui.click("auto-mode-allow-keep-defaults");
    assert_eq!(keeps(&mut ui), was);
    let shell = |ui: &mut Ui| {
        ui.page(|p| {
            claudius_permissions::types::classify_all_shell(&p.auto.as_ref().unwrap().config)
        })
    };
    let was = shell(&mut ui);
    text(&mut ui, "auto-mode-classify-all-shell");
    assert_eq!(shell(&mut ui), !was);
}

/// GF602: a long load error gives way to the header's buttons.
#[test]
fn a_long_error_leaves_the_header_s_buttons_alone() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.fail_rules(Some(&fits::long_text()));
    let mut ui = open(&mut app, data);
    fits::check(
        &mut ui.cx,
        "permissions-error",
        &["permissions-scope-account"],
    );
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

/// GF269: a rule cut at the column's edge is copied whole.
#[test]
fn a_rule_is_selected_by_a_drag_and_copied_whole() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let rule = ui.data.permissions(Scope::Project)["allow"][1].clone();
    assert_eq!(drag_copy(&mut ui.cx, "permission-rule-text-allow-1"), rule);
    let long = format!("Bash(npm run {})", "long ".repeat(60).trim_end());
    ui.type_into("permission-rule-input-allow", &long);
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(drag_copy(&mut ui.cx, "permission-rule-text-allow-4"), long);
}

/// GF269: an error cut at the header's edge is copied whole.
#[test]
fn the_header_s_error_is_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.fail_rules(Some(&long));
    let mut ui = open(&mut app, data);
    assert_eq!(drag_copy(&mut ui.cx, "permissions-error"), long);
}
