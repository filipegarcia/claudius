//! The Permissions page's accessibility (U22j) through claudius-a11y's
//! probe and the keyboard: the roles, names and states the React page
//! gives its controls (app/[workspaceId]/permissions/page.tsx,
//! components/nav/ScopeToggle.tsx), the Tab order against the DOM order,
//! and Enter / Space on a tabbed-to control doing what a click does.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Invalid, Live, Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_permissions::PermissionsData;
use claudius_permissions::data::{Reply, Save, SaveReply};
use claudius_permissions::fixture::{Call, DEMO_CWD, FixturePermissionsData, Gate, demo_route};
use claudius_permissions::page::PermissionsPage;
use claudius_permissions::types::{Flag, IaScope, RuleKind, Scope, Section, Tab};
use claudius_permissions::view::{PermissionsEvent, PermissionsScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The page under a focused host, as the shell focuses a page on arrival:
/// gpui-kit's `Root` binds Tab / Shift-Tab, and its binding needs a
/// focused element under it (the host is not a tab stop itself).
struct Host {
    focus: FocusHandle,
    screen: Entity<PermissionsScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .child(self.screen.clone())
    }
}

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
    probe::enable();
    let d: Arc<dyn PermissionsData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                let screen = cx.new(|cx| PermissionsScreen::new(d, cx));
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1400.)));
    let (screen, focus) = cx.read(|cx| {
        let host = host.read(cx);
        (host.screen.clone(), host.focus.clone())
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &PermissionsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&focus, cx);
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

    /// Tab, `n` times.
    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn drawn(&mut self, id: &str) -> bool {
        self.cx
            .update(|window, _| probe::find(window, id))
            .is_some()
    }

    fn page<T>(&mut self, f: impl FnOnce(&PermissionsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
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

    fn events(&self) -> Vec<PermissionsEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// A flag's `<label>` text: its title, then its note (page.tsx:206-230).
fn flag_name(flag: Flag) -> String {
    format!("{} {}", flag.title(), flag.note())
}

#[test]
fn the_header_has_a_chat_link_and_the_scope_radio_group() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // page.tsx:119.
    let chat = ui.find("permissions-chat-link");
    assert_eq!((chat.role(), chat.name()), (Some(Role::Link), Some("Chat")));
    assert!(chat.focusable() && chat.clickable());
    // ScopeToggle.tsx:32-34 (`role="radiogroup"`, labelled "Scope").
    let group = ui.find("permissions-scope-toggle");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(!group.focusable(), "the group is not a tab stop");
    // ScopeToggle.tsx:43-57, :58-72 (`role="radio"`, `aria-checked`).
    let ws = ui.find("permissions-scope-workspace");
    assert_eq!(
        (ws.role(), ws.name(), ws.toggled()),
        (
            Some(Role::RadioButton),
            Some("Workspace"),
            Some(Toggled::True)
        )
    );
    let acc = ui.find("permissions-scope-account");
    assert_eq!(
        (acc.role(), acc.name(), acc.toggled()),
        (
            Some(Role::RadioButton),
            Some("Account"),
            Some(Toggled::False)
        )
    );
    assert!(acc.focusable() && acc.clickable());
    ui.click("permissions-scope-account");
    assert_eq!(
        ui.find("permissions-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        ui.find("permissions-scope-account").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn the_file_buttons_and_the_tabs_are_named_buttons() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // page.tsx:146-158: the text names it, the `title` describes it.
    for scope in [Scope::Project, Scope::Local] {
        let b = ui.find(&format!("permissions-file-{}", scope.as_str()));
        assert_eq!(
            (b.role(), b.name(), b.description()),
            (Some(Role::Button), Some(scope.label()), Some(scope.path()))
        );
        assert!(b.focusable() && b.clickable());
    }
    ui.click("permissions-scope-account");
    let user = ui.find("permissions-file-user");
    assert_eq!(
        (user.role(), user.name(), user.description()),
        (
            Some(Role::Button),
            Some("User"),
            Some("~/.claude/settings.json")
        )
    );
    // page.tsx:176-188: plain buttons (no tab role in the TS).
    for (tab, name) in [(Tab::Rules, "Rules"), (Tab::AutoMode, "Auto mode")] {
        let b = ui.find(&format!("permissions-tab-{}", tab.id()));
        assert_eq!((b.role(), b.name()), (Some(Role::Button), Some(name)));
        assert_eq!(b.description(), None);
        assert_eq!(b.selected(), None);
        assert!(b.focusable() && b.clickable());
    }
}

#[test]
fn the_flags_are_checkboxes_named_by_their_labels() {
    let mut app = app();
    let data = FixturePermissionsData::demo();
    data.hold(Gate::Rules);
    let mut ui = open(&mut app, data);
    // page.tsx:214 (`disabled={loading}`): marked, and out of the Tab order.
    let reads = ui.find(Flag::BlockReads.id());
    assert_eq!(reads.role(), Some(Role::CheckBox));
    assert_eq!(reads.name(), Some(flag_name(Flag::BlockReads).as_str()));
    assert!(reads.disabled());
    assert!(!reads.focusable() && !reads.clickable());
    ui.data.release(Gate::Rules);
    ui.settle();
    let reads = ui.find(Flag::BlockReads.id());
    assert_eq!(reads.role(), Some(Role::CheckBox));
    assert_eq!(
        reads.name(),
        Some(
            "Block reads outside working directories Refuse Read/Grep/Glob/LSP file access outside this session's working directories, in every permission mode. Enabled in any scope applies everywhere."
        )
    );
    assert_eq!(reads.toggled(), Some(Toggled::True));
    assert!(!reads.disabled());
    assert!(reads.focusable() && reads.clickable());
    let writes = ui.find(Flag::BlockWrites.id());
    assert_eq!(writes.role(), Some(Role::CheckBox));
    assert_eq!(writes.name(), Some(flag_name(Flag::BlockWrites).as_str()));
    assert_eq!(writes.toggled(), Some(Toggled::False));
    assert!(!ui.drawn(Flag::DenyInsteadOfPrompting.id()));
    // A press flips the state on the node.
    ui.click(Flag::BlockWrites.id());
    assert_eq!(
        ui.find(Flag::BlockWrites.id()).toggled(),
        Some(Toggled::True)
    );
    ui.click(Flag::BlockReads.id());
    assert_eq!(
        ui.find(Flag::BlockReads.id()).toggled(),
        Some(Toggled::False)
    );
    // page.tsx:260-283: the account side's third box.
    ui.click("permissions-scope-account");
    let deny = ui.find(Flag::DenyInsteadOfPrompting.id());
    assert_eq!(deny.role(), Some(Role::CheckBox));
    assert_eq!(
        deny.name(),
        Some(flag_name(Flag::DenyInsteadOfPrompting).as_str())
    );
    assert_eq!(deny.toggled(), Some(Toggled::False));
}

#[test]
fn a_rule_s_remove_is_named_by_its_title_and_the_add_button_has_no_name() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // page.tsx:628-634: an icon button, named by its `title`.
    for (k, kind, n) in [
        ("allow", RuleKind::Allow, 4),
        ("ask", RuleKind::Ask, 2),
        ("deny", RuleKind::Deny, 2),
    ] {
        let rules = ui.page(|p| p.list(kind).clone());
        assert_eq!(rules.len(), n);
        for (i, rule) in rules.iter().enumerate() {
            let b = ui.find(&format!("permission-rule-remove-{k}-0-{rule}"));
            assert_eq!(
                (b.role(), b.name()),
                (Some(Role::Button), Some("Remove")),
                "{k} {i}"
            );
            assert!(b.focusable() && b.clickable());
        }
    }
    // page.tsx:652-658: the submit button has an icon and nothing else
    // (no `aria-label`, text or `title`): mirrored, it has no name. It is
    // `disabled` while the draft is blank.
    let add = ui.find("permission-rule-add-deny");
    assert_eq!(add.role(), Some(Role::Button));
    assert!(add.name().is_none_or(str::is_empty), "{:?}", add.name());
    assert!(add.disabled());
    assert!(!add.focusable() && !add.clickable());
    ui.type_into("permission-rule-input-deny", "WebSearch");
    let add = ui.find("permission-rule-add-deny");
    assert_eq!(add.role(), Some(Role::Button));
    assert!(add.name().is_none_or(str::is_empty), "{:?}", add.name());
    assert!(!add.disabled());
    assert!(add.focusable() && add.clickable());
    // The other columns' stay disabled.
    assert!(ui.find("permission-rule-add-allow").disabled());
}

#[test]
fn a_failed_save_s_banner_is_an_alert() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    assert!(!ui.drawn("permissions-save-error"));
    ui.data.fail_saves(Some(SaveReply::Failed {
        status: 500,
        body: Some(
            json!({"error": "Couldn't save .claude/settings.json: permission denied (EACCES)"}),
        ),
    }));
    ui.type_into("permission-rule-input-allow", "Bash(ls)");
    ui.click("permission-rule-add-allow");
    // page.tsx:133-135 (`role="alert"`).
    let banner = ui.find("permissions-save-error");
    assert_eq!(banner.role(), Some(Role::Alert));
    assert_eq!(banner.live(), Some(Live::Assertive));
    assert_eq!(
        banner.value(),
        Some("Couldn't save .claude/settings.json: permission denied (EACCES)")
    );
    assert!(!banner.focusable() && !banner.clickable());
}

#[test]
fn auto_mode_save_error_and_rule_refusal_are_alerts() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // Refused rule: alert + aria-invalid on the field, cleared on typing.
    assert!(!ui.drawn("permission-rule-refused-deny"));
    ui.type_into("permission-rule-input-deny", "rm -rf");
    ui.click("permission-rule-add-deny");
    let refused = ui.find("permission-rule-refused-deny");
    assert_eq!(refused.role(), Some(Role::Alert));
    assert_eq!(refused.live(), Some(Live::Assertive));
    assert_eq!(
        refused.value(),
        Some(
            "Not added \u{2014} Claude Code would skip this rule at the next start: Tool names must start with uppercase. Use \"Rm -rf\"."
        )
    );
    assert_eq!(
        ui.find("permission-rule-input-deny").invalid(),
        Some(Invalid::True)
    );
    ui.type_into("permission-rule-input-deny", "Bash(rm -rf *)");
    assert!(!ui.drawn("permission-rule-refused-deny"));
    assert_eq!(ui.find("permission-rule-input-deny").invalid(), None);

    // Auto mode save error strip: alert above the scroll area.
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    ui.data
        .fail_auto_saves(Some(Reply::Rejected("Failed to fetch".into())));
    ui.click("auto-mode-classify-all-shell");
    let banner = ui.find("auto-mode-save-error");
    assert_eq!(banner.role(), Some(Role::Alert));
    assert_eq!(banner.live(), Some(Live::Assertive));
    assert_eq!(
        banner.value(),
        Some(
            "Not saved: couldn't reach Claudius to update ~/.claude/settings.json (Failed to fetch)."
        )
    );
    assert!(!banner.focusable() && !banner.clickable());
}

#[test]
fn mcp_parameter_rule_refusal_alert_uses_the_2_1_352_reason() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());

    // Allow column refuses parenthesised MCP rule with the 2.1.352 single reason.
    ui.type_into(
        "permission-rule-input-allow",
        "mcp__github__create_pull_request(repo:acme*)",
    );
    ui.click("permission-rule-add-allow");
    let refused = ui.find("permission-rule-refused-allow");
    assert_eq!(refused.role(), Some(Role::Alert));
    assert_eq!(refused.live(), Some(Live::Assertive));
    assert!(
        refused.value().is_some_and(|v| v.contains(
            "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)"
        )),
        "{:?}",
        refused.value()
    );
    assert_eq!(
        ui.find("permission-rule-input-allow").invalid(),
        Some(Invalid::True)
    );

    // Deny column accepts the same rule without raising an alert or aria-invalid.
    ui.type_into(
        "permission-rule-input-deny",
        "mcp__github__create_pull_request(repo:acme*)",
    );
    ui.click("permission-rule-add-deny");
    assert!(!ui.drawn("permission-rule-refused-deny"));
    assert_eq!(ui.find("permission-rule-input-deny").invalid(), None);
}

#[test]
fn the_auto_mode_tab_s_reset_and_checkboxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    // page.tsx:382-397: the text names it, the `title` describes it.
    let reset = ui.find("auto-mode-reset");
    assert_eq!(
        (reset.role(), reset.name(), reset.description()),
        (
            Some(Role::Button),
            Some("Reset to defaults"),
            Some("Restore the default auto-mode configuration")
        )
    );
    assert!(!reset.disabled());
    assert!(reset.focusable() && reset.clickable());
    // page.tsx:407-424: the `<label>`'s whole text.
    let classify = ui.find("auto-mode-classify-all-shell");
    assert_eq!(classify.role(), Some(Role::CheckBox));
    assert_eq!(
        classify.name(),
        Some(
            "Classify all shell commands Suspend every Bash/PowerShell allow rule while Auto mode is active so all shell commands go through the classifier \u{2014} safer, but more classifier calls. Off by default."
        )
    );
    assert_eq!(classify.toggled(), Some(Toggled::False));
    ui.click("auto-mode-classify-all-shell");
    assert_eq!(
        ui.find("auto-mode-classify-all-shell").toggled(),
        Some(Toggled::True)
    );
    // page.tsx:505-513.
    for id in ["environment", "allow", "soft-deny", "hard-deny"] {
        let keep = ui.find(&format!("auto-mode-{id}-keep-defaults"));
        assert_eq!(
            (keep.role(), keep.name()),
            (Some(Role::CheckBox), Some("Keep built-in rules")),
            "{id}"
        );
        assert!(keep.focusable() && keep.clickable());
    }
    let before = ui.find("auto-mode-hard-deny-keep-defaults").toggled();
    assert_eq!(before, Some(Toggled::False));
    ui.click("auto-mode-hard-deny-keep-defaults");
    assert_eq!(
        ui.find("auto-mode-hard-deny-keep-defaults").toggled(),
        Some(Toggled::True)
    );
    // At the defaults the reset is `disabled`, and its `title` changes.
    ui.click("auto-mode-reset");
    ui.click("auto-mode-reset-ok");
    let reset = ui.find("auto-mode-reset");
    assert_eq!(
        (reset.role(), reset.name(), reset.description()),
        (
            Some(Role::Button),
            Some("Reset to defaults"),
            Some("Already at defaults")
        )
    );
    assert!(reset.disabled());
    assert!(!reset.focusable() && !reset.clickable());
}

#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_presses() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    // 1: the Chat link (page.tsx:119).
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.events(), [PermissionsEvent::Navigate("/".into())]);
    // 3: the Account radio (ScopeToggle.tsx:58), after Workspace.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
    // 2: back one, the Workspace radio (ScopeToggle.tsx:43).
    ui.keys("shift-tab");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace);
    assert_eq!(ui.events().len(), 1, "no second navigation");
}

#[test]
fn tab_goes_on_to_the_file_buttons_the_flags_and_the_rules() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    // Chat, Workspace, Account, Project, then 5: Local (page.tsx:146).
    ui.tab(5);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.scope), Scope::Local);
    // 4: Project.
    ui.keys("shift-tab");
    ui.press("space");
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    assert!(ui.saves().is_empty());
    // 6: "Block reads…" (page.tsx:207), on in the project file.
    ui.tab(2);
    ui.press("space");
    assert_eq!(
        ui.saves(),
        [Save::Flag {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            flag: Flag::BlockReads,
            on: false
        }]
    );
    // 7: "Block writes…" (page.tsx:236).
    ui.tab(1);
    ui.press("enter");
    assert_eq!(
        ui.saves().last(),
        Some(&Save::Flag {
            scope: Scope::Project,
            cwd: DEMO_CWD.into(),
            flag: Flag::BlockWrites,
            on: true
        })
    );
    // 8: the first Allow rule's Remove (page.tsx:628).
    let first = ui.page(|p| p.list(RuleKind::Allow)[0].clone());
    ui.tab(1);
    ui.press("enter");
    assert!(!ui.page(|p| p.list(RuleKind::Allow).contains(&first)));
}

// ---- T07b2d6a: a disabled control's place ------------------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `selector` leaves: GPUI focuses a
    /// focusable element on any button's press, and only a left press
    /// clicks.
    fn press_focus(&mut self, selector: &'static str) -> Option<FocusHandle> {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, Modifiers::none());
        self.settle();
        self.focused()
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }
}

/// A rule column's submit, `<button disabled={!draft.trim()}>`
/// (page.tsx:704), is no Tab stop while the draft is blank (T07b2d6a): Tab
/// from the draft's field passes it by. Pressed from the keyboard it adds
/// the rule, the draft empties and it goes disabled under the focus, but
/// keeps its place: Shift-Tab goes back to the field, as from Chromium's
/// starting point (a focus no frame paints never reaches `Root`'s
/// binding). A new draft makes it a stop again.
#[test]
fn a_disabled_rule_submit_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permission-rule-input-deny");
    let field = ui.focused().expect("the draft's field is focused");
    let after = ui.tab_from(&field);
    assert!(
        after.is_some() && after != Some(field.clone()),
        "blank: a stop after the field"
    );
    let n = ui.find("permission-rule-add-deny");
    assert_eq!(n.role(), Some(Role::Button));
    assert!(n.disabled() && !n.focusable() && !n.clickable());

    ui.type_into("permission-rule-input-deny", "WebSearch");
    let add = ui
        .press_focus("permission-rule-add-deny")
        .expect("the submit is focusable");
    assert_ne!(Some(add.clone()), after, "blank, Tab passed it by");
    assert_eq!(ui.tab_from(&field), Some(add.clone()));

    // Tab put the focus on it: Enter adds the rule and empties the draft.
    ui.press("enter");
    assert!(
        ui.page(|p| p.list(RuleKind::Deny).contains(&"WebSearch".to_owned())),
        "added"
    );
    let n = ui.find("permission-rule-add-deny");
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(add.clone()), "its place kept");
    ui.keys("shift-tab");
    assert_eq!(
        ui.focused(),
        Some(field.clone()),
        "Shift-Tab goes on from it"
    );
    assert_ne!(ui.tab_from(&field), Some(add.clone()), "and Tab skips it");

    // A new draft: a stop again.
    ui.type_into("permission-rule-input-deny", "WebFetch");
    assert!(!ui.find("permission-rule-add-deny").disabled());
    assert_eq!(ui.tab_from(&field), Some(add));
}

// ---- text fields (U22k4a) and the Tab ring (U22i1) ---------------------------

/// A stop of the Tab ring: its focus, and its text field's role and name
/// when it is one.
type Stop = (FocusHandle, Option<(Role, String)>);

impl Ui {
    /// The text fields drawn, top to bottom then left to right: the role
    /// and the accessible name of the editor gpui-component draws for each
    /// (U22k4a, through U22h5's probe). A field without a label is named
    /// by its placeholder, and "" is a field with neither.
    fn fields(&mut self) -> Vec<(Role, String)> {
        self.cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .map(|f| {
                    (
                        f.role().expect("a field's role"),
                        f.name().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
    }

    /// The text field that holds the focus: its role and name.
    fn focused_field(&mut self) -> Option<(Role, String)> {
        use gpui_kit::test::TestQueryExt as _;
        self.cx.update(|window, _| {
            window
                .elements()
                .into_iter()
                .filter(|e| {
                    e.path()
                        .last()
                        .is_some_and(|id| id.to_string() == "input-state")
                })
                .find(|e| e.focused() == Some(true))
                .map(|e| {
                    (
                        e.role().expect("a field's role"),
                        e.label().unwrap_or_default().to_owned(),
                    )
                })
        })
    }

    /// The multi-line fields that keep Tab or Shift-Tab for themselves: a
    /// click in each drawn one, then the key. Each is checked on its own,
    /// wherever it sits in the ring.
    fn fields_that_keep_tab(&mut self) -> Vec<(String, &'static str)> {
        let areas: Vec<_> = self.cx.update(|window, _| {
            probe::fields(window)
                .into_iter()
                .filter(|f| f.role() == Some(Role::MultilineTextInput))
                .collect()
        });
        let mut kept = Vec::new();
        for area in areas {
            for key in ["tab", "shift-tab"] {
                self.cx
                    .simulate_click(area.bounds.center(), gpui::Modifiers::none());
                self.settle();
                let before = self.cx.update(|window, cx| window.focused(cx));
                assert!(before.is_some(), "a click focuses {:?}", area.name());
                self.cx.simulate_keystrokes(key);
                self.settle();
                if self.cx.update(|window, cx| window.focused(cx)) == before {
                    kept.push((area.name().unwrap_or_default().to_owned(), key));
                }
            }
        }
        kept
    }

    /// One lap of the Tab ring with `key` ("tab" or "shift-tab"), from the
    /// focused stop back to it: the stop each press lands on. A press that
    /// leaves the focus where it was is a field that keeps the key: the
    /// trap this looks for (a walk that only counts forward to a stop
    /// before the field never sees it, U22kx).
    #[track_caller]
    fn lap(&mut self, key: &str) -> Vec<Stop> {
        let focused = |ui: &mut Self| {
            ui.cx
                .update(|window, cx| window.focused(cx))
                .expect("a focused stop")
        };
        let start = focused(self);
        let mut stops: Vec<Stop> = Vec::new();
        loop {
            let before = focused(self);
            self.cx.simulate_keystrokes(key);
            self.settle();
            let now = focused(self);
            assert!(
                now != before,
                "{key} stays in {:?}, after {} stops",
                self.focused_field(),
                stops.len()
            );
            let field = self.focused_field();
            let done = now == start;
            stops.push((now, field));
            if done {
                return stops;
            }
            assert!(stops.len() < 400, "{key}: the ring does not close");
        }
    }
}

/// The text fields among a lap's stops, in the lap's order.
fn fields_of(lap: &[Stop]) -> Vec<(Role, &str)> {
    lap.iter()
        .filter_map(|(_, f)| f.as_ref().map(|(role, name)| (*role, name.as_str())))
        .collect()
}

/// A Shift-Tab lap visits the Tab lap's stops in the opposite order (both
/// end on the stop they began on).
#[track_caller]
fn assert_mirrored(forth: &[Stop], back: &[Stop]) {
    let handles = |lap: &[Stop]| lap.iter().map(|(h, _)| h.clone()).collect::<Vec<_>>();
    let (mut f, b) = (handles(forth), handles(back));
    assert_eq!(f.len(), b.len(), "the two laps have as many stops");
    assert!(f.len() > 1, "more than one stop");
    let last = f.len() - 1;
    f[..last].reverse();
    assert!(f == b, "Shift-Tab is Tab backwards");
    for (i, stop) in f.iter().enumerate() {
        assert!(!f[..i].contains(stop), "stop {i} comes twice in one lap");
    }
}

const LINE: Role = Role::TextInput;
const AREA: Role = Role::MultilineTextInput;

fn named(fields: &[(Role, &str)]) -> Vec<(Role, String)> {
    fields.iter().map(|(r, n)| (*r, (*n).to_owned())).collect()
}

/// The auto-mode textareas have no label (page.tsx:516-523): the
/// placeholder names them.
const RULES_HINT: &str = "One rule per line, in plain prose\u{2026}";

/// The rule columns' add fields are named by their placeholder
/// (page.tsx:649: no label), and the auto-mode sections' textareas by
/// theirs; those are multi-line fields.
#[test]
fn the_text_fields_are_named_by_their_placeholders() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    assert_eq!(
        ui.fields(),
        named(&[(LINE, "add rule"); 3]),
        "allow, ask, deny"
    );
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    assert_eq!(ui.fields(), named(&[(AREA, RULES_HINT); 4]));
}

/// Tab and Shift-Tab leave the auto-mode textareas, as a browser's
/// `<textarea>` (page.tsx:516): the whole ring is lapped both ways through
/// all four.
#[test]
fn tab_laps_the_ring_both_ways_through_the_auto_mode_textareas() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(fields_of(&forth), [(AREA, RULES_HINT); 4]);
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    assert!(ui.saves().is_empty(), "neither key wrote a rule");
}

// ---- U22k2d1: the page's body follows Tab's focus -----------------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A window `width` wide (under `lg`, so the rule columns stack, as
    /// in a narrow browser) that ends just above what `selector` draws,
    /// measured in a tall one: it starts below the body's fold.
    fn cut_above(&mut self, width: f32, selector: &str) {
        self.cx.simulate_resize(size(px(width), px(1400.)));
        self.settle();
        let top = self.bounds(selector).top();
        self.cx.simulate_resize(size(px(width), top - px(8.)));
        self.settle();
        let area = self.bounds("permissions-scroll");
        assert!(
            self.bounds(selector).top() > area.bottom(),
            "below the fold"
        );
    }

    /// Tab, pressed and released, until what `selector` draws has its end
    /// at the body's end: how many it took. Until then it stays below.
    fn tab_until_shown(&mut self, selector: &str) -> usize {
        let mut steps = 0;
        loop {
            let area = self.bounds("permissions-scroll");
            let b = self.bounds(selector);
            if b.bottom() == area.bottom() {
                return steps;
            }
            assert!(b.bottom() > area.bottom(), "step {steps}: above the end?");
            assert!(steps < 80, "never came into view");
            self.press("tab");
            steps += 1;
        }
    }
}

/// page.tsx:142's `overflow-y-auto` body: the last deny rule's Remove,
/// below the fold, comes into view by its end when Tab reaches it, and is
/// the control Enter then presses.
#[test]
fn tab_scrolls_the_focused_control_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let last = ui.page(|p| p.list(RuleKind::Deny).last().cloned().expect("a deny rule"));
    let id = format!(
        "permission-rule-remove-deny-{}",
        ui.page(|p| p.list(RuleKind::Deny).len()) - 1
    );
    ui.cut_above(800., &id);
    assert!(ui.tab_until_shown(&id) > 0);
    ui.press("enter");
    assert!(
        !ui.page(|p| p.list(RuleKind::Deny).contains(&last)),
        "the Remove Tab focused"
    );
}

/// GF575: a second Enter on a Remove doesn't reach the next rule.
#[test]
fn enter_twice_on_remove_takes_one_rule() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    let before = ui.page(|p| p.list(RuleKind::Deny).clone());
    assert!(before.len() > 1);
    ui.cut_above(800., "permission-rule-remove-deny-0");
    assert!(ui.tab_until_shown("permission-rule-remove-deny-0") > 0);
    ui.press("enter");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.list(RuleKind::Deny).clone())[..], before[1..]);
}

/// The deny column's "add rule" field (page.tsx:646, in its frame): the
/// same, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_rule_field_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.cut_above(800., "permission-rule-input-deny");
    assert!(ui.tab_until_shown("permission-rule-input-deny") > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.page(|p| p.draft(RuleKind::Deny).to_owned()), "x");
    assert_eq!(ui.page(|p| p.draft(RuleKind::Allow).to_owned()), "");
    assert_eq!(ui.page(|p| p.draft(RuleKind::Ask).to_owned()), "");
}

/// The auto-mode tab's last textarea (page.tsx:516, "Hard deny"): the
/// same, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_auto_mode_textarea_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePermissionsData::demo());
    ui.click("permissions-scope-account");
    ui.click("permissions-tab-auto-mode");
    ui.cut_above(1280., "auto-mode-hard-deny");
    assert!(ui.tab_until_shown("auto-mode-hard-deny") > 0);
    let before = ui.page(|p| {
        let a = p.auto.as_ref().expect("the auto-mode tab");
        Section::ALL.map(|s| a.section(s).draft.clone())
    });
    ui.cx.simulate_input("x");
    ui.settle();
    let after = ui.page(|p| {
        let a = p.auto.as_ref().expect("the auto-mode tab");
        Section::ALL.map(|s| a.section(s).draft.clone())
    });
    assert_eq!(after[3].len(), before[3].len() + 1, "the field Tab focused");
    assert!(after[3].contains('x'));
    assert_eq!(after[..3], before[..3]);
}
