//! The Plugins page's keyboard and VoiceOver access (U22j, U13p1b, U13p1c,
//! U13p2a) through claudius-a11y's probe and the keyboard: every control of
//! `app/plugins/page.tsx` is a named control with the TS's role and state,
//! Tab walks them in the DOM's order, Enter and Space press the focused
//! one, a `disabled` one leaves the Tab order, the three `role="alert"`
//! boxes are Alerts, and the marketplace name field's box says it is
//! invalid while the name lint speaks. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Invalid, Live, Role, Toggled};
use claudius_gpui_theme::ThemeName;
use claudius_plugins::PluginsData;
use claudius_plugins::data::Reply;
use claudius_plugins::fixture::{
    Call, DEMO_CWD, DEMO_HOME, DEMO_SESSION, FixturePluginsData, Gate, entry, extra_view,
    installed, source_view,
};
use claudius_plugins::marketplaces::{Op, Policy};
use claudius_plugins::page::PluginsPage;
use claudius_plugins::types::{InstalledPlugin, Scope, SessionRow};
use claudius_plugins::view::{Field, PluginsEvent, PluginsScreen, option_selector};
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const FRONTEND: &str = "frontend-design@claude-plugins-official";
const COMMIT: &str = "commit-commands@claude-plugins-official";
const LINTER: &str = "linter@acme-tools";
const SECURITY: &str = "security-review@acme-tools";
const DATAVIZ: &str = "dataviz@claude-plugins-official";
const HOMEPAGE: &str = "https://github.com/anthropics/claude-plugins-official";
const BLOCKED: &str = "/Users/demo/.claude/settings.json doesn't load. The file was not changed.";

struct Ui {
    screen: Entity<PluginsScreen>,
    data: FixturePluginsData,
    events: Arc<Mutex<Vec<PluginsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixturePluginsData) -> Ui {
    probe::enable();
    let plugins: Arc<dyn PluginsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| PluginsScreen::new(plugins, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    // Tall enough for the whole demo page.
    cx.simulate_resize(size(px(1280.), px(3200.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|window, cx| {
        cx.subscribe(&screen, move |_, ev: &PluginsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_CWD.into()), ThemeName::Dark, cx)
        });
        // An active window, as the app's: the keyboard reaches it.
        window.activate_window();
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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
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
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    /// Tab, `n` times. With nothing focused the key has no element to
    /// start from in this window (gpui-kit's Root binds Tab in its own key
    /// context, which a key only reaches from a focused element inside it;
    /// the app's shell always holds a focus), so that first step is Root's
    /// own `Window::focus_next`.
    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            if self.cx.update(|window, cx| window.focused(cx).is_none()) {
                self.cx.update(|window, cx| window.focus_next(cx));
            } else {
                self.cx.simulate_keystrokes("tab");
            }
            self.settle();
        }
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

    fn node(&mut self, id: &str) -> Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} has no node"))
    }

    fn page<T>(&mut self, f: impl FnOnce(&PluginsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn fill(&mut self, field: Field, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.fill(field, &text, window, cx));
        });
        self.settle();
    }

    fn events(&self) -> Vec<PluginsEvent> {
        self.events.lock().unwrap().clone()
    }

    /// A control the keyboard and VoiceOver reach: its role and name, a tab
    /// stop with a click.
    fn control(&mut self, id: &str, role: Role, name: &str) -> Snapshot {
        let n = self.node(id);
        assert_eq!(n.role(), Some(role), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.focusable() && n.clickable(), "{id}");
        assert!(!n.disabled(), "{id}");
        n
    }

    /// A `disabled` control: its role and name, marked, and neither
    /// focusable nor clickable.
    fn disabled(&mut self, id: &str, name: &str) -> Snapshot {
        let n = self.node(id);
        assert_eq!(n.role(), Some(Role::Button), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.disabled(), "{id}");
        assert!(!n.focusable() && !n.clickable(), "{id}");
        n
    }
}

// page.tsx:132-190.
#[test]
fn the_header_and_the_scope_tabs_are_named_controls() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.control("plugins-chat-link", Role::Link, "Chat");
    let refresh = ui.control("plugins-refresh", Role::Button, "Refresh");
    assert_eq!(refresh.description(), None, "no title");
    let reload = ui.control("plugins-reload", Role::Button, "Reload");
    assert_eq!(reload.description(), Some("Reload plugins from disk"));
    // A tab is a plain button: its text (the label and the count) and its
    // `title` (the scope's file).
    let tabs = [
        (
            "user",
            "User 1",
            format!("{DEMO_HOME}/.claude/settings.json"),
        ),
        (
            "project",
            "Project 2",
            format!("{DEMO_CWD}/.claude/settings.json"),
        ),
        (
            "local",
            "Local 0",
            format!("{DEMO_CWD}/.claude/settings.local.json"),
        ),
    ];
    for (scope, name, path) in tabs {
        let tab = ui.control(&format!("plugin-scope-tab-{scope}"), Role::Button, name);
        assert_eq!(tab.description(), Some(path.as_str()), "{scope}");
        assert_eq!(tab.toggled(), None, "the TS has no aria-pressed");
        assert_eq!(tab.selected(), None, "nor a tab role");
    }
}

// page.tsx:337-391, :434-437.
#[test]
fn the_install_form_s_buttons_and_the_hints_disclosure() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    // No ref typed: Install is `disabled`.
    let install = ui.disabled("plugin-install-submit", "Install");
    assert_eq!(install.description(), Some("Send install command to chat"));
    let refresh = ui.control("plugin-install-refresh", Role::Button, "Refresh");
    assert_eq!(refresh.description(), Some("Refresh the installed list"));
    let help = ui.control("plugin-install-help", Role::Button, "What can I install?");
    assert_eq!(help.expanded(), Some(false));
    ui.click("plugin-install-help");
    assert_eq!(ui.node("plugin-install-help").expanded(), Some(true));
    assert!(ui.drawn("plugin-install-help-body"));

    ui.fill(Field::Ref, "dataviz");
    let install = ui.control("plugin-install-submit", Role::Button, "Install");
    assert_eq!(install.description(), Some("Send install command to chat"));
}

// page.tsx:507-513, :526-545, :594-602, :619-631.
#[test]
fn the_catalog_s_controls_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    let refresh = ui.control("plugin-catalog-refresh", Role::Button, "Refresh");
    assert_eq!(
        refresh.description(),
        Some("Re-read marketplace manifests from disk")
    );
    for c in ["all", "design", "development", "productivity", "security"] {
        let chip = ui.control(&format!("plugin-category-{c}"), Role::Button, c);
        assert_eq!(chip.toggled(), None, "the TS has no aria-pressed");
    }
    // The icon link is named by its `title`, the URL.
    ui.control(
        &format!("plugin-catalog-homepage-{FRONTEND}"),
        Role::Link,
        HOMEPAGE,
    );
    let install = ui.control(
        &format!("plugin-catalog-install-{DATAVIZ}"),
        Role::Button,
        "Install",
    );
    assert_eq!(
        install.description(),
        Some("Send /plugin install dataviz@claude-plugins-official")
    );
}

// page.tsx:151-158, :375-382, :619-631: `disabled={!sessionId …}`.
#[test]
fn without_a_session_the_session_s_buttons_are_disabled_and_tab_skips_them() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_sessions(Some(vec![]));
    let mut ui = open(&mut app, data);
    ui.fill(Field::Ref, "dataviz");
    let reload = ui.disabled("plugins-reload", "Reload");
    assert_eq!(
        reload.description(),
        Some("Start a session to enable reload")
    );
    let install = ui.disabled("plugin-install-submit", "Install");
    assert_eq!(install.description(), Some("Open a session first"));
    let row = ui.disabled(&format!("plugin-catalog-install-{DATAVIZ}"), "Install");
    assert_eq!(row.description(), Some("Open a session first"));

    // Chat, Refresh, (Reload is skipped,) User, Project.
    ui.tab(4);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
}

// The DOM order of page.tsx:133-437.
#[test]
fn tab_walks_the_controls_in_the_dom_s_order_and_enter_or_space_presses() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.data.clear_calls();

    // 1: the Chat link.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.events(), vec![PluginsEvent::Navigate("/".into())]);
    assert!(ui.data.calls().is_empty());

    // 2: Refresh.
    ui.tab(1);
    ui.press("space");
    assert_eq!(
        ui.data.calls(),
        vec![Call::List {
            cwd: DEMO_CWD.into(),
            session_id: Some(DEMO_SESSION.into())
        }]
    );

    // 3: Reload.
    ui.data.clear_calls();
    ui.tab(1);
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Reload {
            session_id: DEMO_SESSION.into()
        })
    );

    // 4, 5, 6: the User, Project and Local tabs.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.scope), Scope::Local);

    // 7, 8: the install form's two fields; Install is `disabled` with no
    // ref, so 9 is the form's Refresh.
    ui.data.clear_calls();
    ui.tab(3);
    ui.press("enter");
    assert_eq!(
        ui.data.calls(),
        vec![Call::List {
            cwd: DEMO_CWD.into(),
            session_id: Some(DEMO_SESSION.into())
        }]
    );
    assert!(ui.page(|p| p.status.is_none()), "nothing was installed");

    // 10: "What can I install?".
    assert!(!ui.page(|p| p.help_open));
    ui.tab(1);
    ui.press("space");
    assert!(ui.page(|p| p.help_open));
    assert_eq!(ui.node("plugin-install-help").expanded(), Some(true));
    ui.press("enter");
    assert!(!ui.page(|p| p.help_open));
    assert_eq!(ui.node("plugin-install-help").expanded(), Some(false));

    // 11: the catalog's Refresh.
    ui.data.clear_calls();
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.data.calls(), vec![Call::Available]);

    // 12: the search; 13: "all"; 14: the first category.
    ui.tab(3);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.category.clone()).as_deref(), Some("design"));
}

// page.tsx:808-855.
#[test]
fn a_row_s_head_is_a_button_named_by_its_text_and_its_box_a_checkbox() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    let heads = [
        (
            FRONTEND,
            "Frontend design v1.4.2 frontend-design@claude-plugins-official User",
        ),
        (
            COMMIT,
            "commit-commands v0.9.0 commit-commands@claude-plugins-official Project",
        ),
        (LINTER, "linter linter@acme-tools"),
        ("scratch-tools", "scratch-tools"),
        (
            SECURITY,
            "security-review@acme-tools Project configured but not installed",
        ),
    ];
    for (id, name) in heads {
        let head = ui.control(&format!("plugin-row-head-{id}"), Role::Button, name);
        assert_eq!(head.expanded(), None, "the TS has no aria-expanded");
    }
    for (id, on) in [(FRONTEND, true), (COMMIT, false), (LINTER, false)] {
        let boxed = ui.control(
            &format!("plugin-toggle-{id}"),
            Role::CheckBox,
            "enabled here",
        );
        let want = if on { Toggled::True } else { Toggled::False };
        assert_eq!(boxed.toggled(), Some(want), "{id}");
    }

    // A click unticks it (and focuses it); Space on it ticks it again.
    let toggle = format!("plugin-toggle-{FRONTEND}");
    ui.click(&toggle);
    assert_eq!(ui.node(&toggle).toggled(), Some(Toggled::False));
    ui.data.clear_calls();
    ui.press("space");
    assert_eq!(ui.node(&toggle).toggled(), Some(Toggled::True));
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Toggle {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            plugin_id: FRONTEND.into(),
            enabled: true
        })
    );

    // Enter on the focused head opens the row, and again closes it.
    let head = format!("plugin-row-head-{COMMIT}");
    ui.click(&head);
    assert!(ui.drawn(&format!("plugin-details-{COMMIT}")));
    ui.press("enter");
    assert!(!ui.drawn(&format!("plugin-details-{COMMIT}")));
    ui.press("space");
    assert!(ui.drawn(&format!("plugin-details-{COMMIT}")));
}

// page.tsx:228-237, :706-708, :938-947: the three `role="alert"` boxes.
#[test]
fn the_three_error_boxes_are_alerts_named_by_their_text() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_toggle_reply(Some(Reply::Failed(BLOCKED.into())));
    data.set_option_reply(Some(Reply::Failed(BLOCKED.into())));
    let mut ui = open(&mut app, data);
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    let alert = ui.node("plugin-toggle-error");
    assert_eq!(alert.role(), Some(Role::Alert));
    assert_eq!(alert.live(), Some(Live::Assertive));
    assert_eq!(alert.value(), Some(BLOCKED));
    assert!(!alert.focusable(), "an alert is no tab stop");

    // The options form's (U13p1b): the demo linter's checkbox, refused.
    ui.click(&format!("plugin-row-head-{LINTER}"));
    ui.click(&option_selector(LINTER, "fix"));
    let alert = ui.node(&format!("plugin-option-error-{LINTER}"));
    assert_eq!(alert.role(), Some(Role::Alert));
    assert_eq!(alert.live(), Some(Live::Assertive));
    assert_eq!(alert.value(), Some(BLOCKED));

    // The banner of a settings file that doesn't load.
    let data = FixturePluginsData::demo();
    data.edit_scope(Scope::User, |s| {
        s.enabled_plugins.clear();
        s.parse_error = Some("Unexpected end of JSON input".into());
    });
    let mut app = self::app();
    let mut ui = open(&mut app, data);
    let alert = ui.node("plugin-settings-invalid");
    assert_eq!(alert.role(), Some(Role::Alert));
    assert_eq!(alert.live(), Some(Live::Assertive));
    let name = alert.value().expect("what macOS speaks");
    assert!(
        name.starts_with(&format!(
            "User settings file doesn't load {DEMO_HOME}/.claude/settings.json Unexpected end of JSON input. "
        )),
        "{name}"
    );
    assert!(name.ends_with("Claudius won't overwrite it."), "{name}");
}

fn market_backend() -> FixturePluginsData {
    let f = FixturePluginsData::empty();
    f.edit_scope(Scope::User, |s| {
        s.extra_known_marketplaces =
            vec![extra_view("acme-tools", "github", "acme/claude-plugins")];
    });
    f
}

// page.tsx:1204 `aria-invalid={!!nameLint}`; the two specs'
// `expect(nameInput).toHaveAttribute("aria-invalid", "true")`
// (cc-parity-2.1.295-marketplace-name.spec.ts:118,
// cc-parity-2.1.296-marketplace-reserved-name.spec.ts:104), on the field's
// box: the text input's own node is gpui-base's and takes no such property.
#[test]
fn the_marketplace_name_field_is_invalid_while_the_name_lint_speaks() {
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    let field = "marketplace-name-input";
    let valid = |ui: &mut Ui, why: &str| {
        let n = ui.node(field);
        assert_eq!(n.invalid(), None, "{why}");
        assert_eq!(n.role(), None, "{why}: no node of its own");
        assert!(!n.in_tree(), "{why}");
        assert!(!ui.drawn("marketplace-name-warning"), "{why}");
    };
    let invalid = |ui: &mut Ui, why: &str| {
        let n = ui.node(field);
        assert_eq!(n.invalid(), Some(Invalid::True), "{why}");
        assert_eq!(n.role(), Some(Role::Group), "{why}");
        assert!(n.in_tree(), "{why}");
        assert!(!n.focusable(), "{why}: the box is no tab stop");
        assert!(ui.drawn("marketplace-name-warning"), "{why}");
    };
    valid(&mut ui, "empty");
    ui.fill(Field::MarketRef, "someone/repo");
    valid(&mut ui, "a source and no name");
    // 2.1.295: a name no plugin can be installed under.
    ui.fill(Field::MarketName, "my market");
    invalid(&mut ui, "a name with a space");
    ui.fill(Field::MarketName, "my-market");
    valid(&mut ui, "a fixed name");
    // 2.1.296: a name Claude Code reserves.
    ui.fill(Field::MarketName, "constructor");
    invalid(&mut ui, "a reserved name");
    ui.fill(Field::MarketName, "");
    valid(&mut ui, "emptied");
}

// page.tsx:1222-1230, :1168-1181: Add (an icon button named by its `title`)
// is `disabled` until the form is complete; Remove is always a button.
#[test]
fn add_leaves_the_tab_order_while_disabled_and_the_keyboard_adds() {
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.disabled("marketplace-add-button", "Add");
    ui.control("marketplace-remove-0", Role::Button, "Remove");
    ui.fill(Field::MarketName, "tools");
    ui.fill(Field::MarketRef, "someone/repo");
    ui.control("marketplace-add-button", Role::Button, "Add");

    // From Remove: the name, the kind, the source, then Add.
    ui.click("marketplace-name-input");
    ui.tab(3);
    ui.data.clear_calls();
    ui.press("enter");
    let adds = ui
        .data
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::Marketplace { .. }))
        .count();
    assert_eq!(adds, 1, "Enter on Add sends the add");
}

// U13p2b: Tab walks the Marketplaces section in DOM order inside a real
// gpui-kit `Root` window: extra rows' Remove buttons, the add form (name,
// kind select, source, and Add only while enabled), then Allowed and Blocked
// policy rows' Remove buttons. Enter and Space activate Remove and Add.
#[test]
fn tab_walks_the_marketplaces_section_in_dom_order_and_presses_remove_and_add() {
    let mut app = app();
    let data = FixturePluginsData::empty();
    data.edit_scope(Scope::User, |s| {
        s.extra_known_marketplaces = vec![
            extra_view("acme-tools", "github", "acme/claude-plugins"),
            extra_view(
                "corp-internal",
                "url",
                "https://corp.example/marketplace.json",
            ),
        ];
        s.strict_known_marketplaces =
            vec![source_view("github", "anthropics/claude-plugins-official")];
        s.blocked_marketplaces = vec![source_view("url", "https://evil.example/m.json")];
    });
    let mut ui = open(&mut app, data);
    ui.control("marketplace-remove-0", Role::Button, "Remove");
    ui.control("marketplace-remove-1", Role::Button, "Remove");
    ui.disabled("marketplace-add-button", "Add");
    ui.control("marketplace-policy-remove-strict-0", Role::Button, "Remove");
    ui.control(
        "marketplace-policy-remove-blocked-0",
        Role::Button,
        "Remove",
    );

    // Walk from the top of the empty page (no session, no catalog entries):
    // 1 Chat, 2 Refresh, 3-5 scope tabs, 6-7 install fields, 8 install Refresh,
    // 9 What can I install?, 10 catalog Refresh, 11 catalog search, 12 "all"
    // chip -> 13 marketplace-remove-0, 14 marketplace-remove-1, 15 name input.
    ui.tab(15);
    ui.cx.simulate_input("tools");
    ui.settle();
    assert_eq!(ui.page(|p| p.markets().unwrap().name.clone()), "tools");

    // 14 kind select, 15 source input (left empty so Add stays disabled),
    // 16 skips disabled Add and lands on Allowed's Remove.
    let strict_0 = ui.page(|p| p.policy_marketplaces(Policy::Strict)[0].clone());
    ui.tab(3);
    ui.data.clear_calls();
    ui.press("space");
    assert!(ui.drawn("plugins-confirm"));
    assert!(ui.data.calls().is_empty());
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Marketplace {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            op: Op::RemovePolicy {
                list: Policy::Strict,
                index: 0,
                expected: strict_0,
            },
        })
    );
    assert!(ui.drawn("marketplace-policy-strict-none"));

    // Fill the source so Add enters the Tab order right after the source input.
    ui.click("marketplace-source-input");
    ui.cx.simulate_input("someone/repo");
    ui.settle();
    ui.control("marketplace-add-button", Role::Button, "Add");
    ui.tab(1);
    ui.data.clear_calls();
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Marketplace {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            op: Op::AddExtra {
                name: "tools".into(),
                source: json!({"source": "github", "repo": "someone/repo"}),
            },
        })
    );

    // From the catalog's "all" chip (the last stop before Marketplaces), one
    // Tab reaches extra row 0's Remove.
    ui.click("plugin-category-all");
    ui.tab(1);
    ui.data.clear_calls();
    ui.press("space");
    assert!(ui.drawn("plugins-confirm"));
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Marketplace {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            op: Op::RemoveExtra {
                name: "acme-tools".into(),
            },
        })
    );

    // With Add disabled again and Allowed empty, one Tab from the source input
    // reaches Blocked's Remove.
    let blocked_0 = ui.page(|p| p.policy_marketplaces(Policy::Blocked)[0].clone());
    ui.click("marketplace-source-input");
    ui.tab(1);
    ui.data.clear_calls();
    ui.press("enter");
    assert!(ui.drawn("plugins-confirm"));
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Marketplace {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            op: Op::RemovePolicy {
                list: Policy::Blocked,
                index: 0,
                expected: blocked_0,
            },
        })
    );
    assert!(ui.drawn("marketplace-policy-blocked-none"));
}

fn optbot(user_config: Value) -> FixturePluginsData {
    let f = FixturePluginsData::empty();
    f.set_sessions(Some(vec![SessionRow {
        id: Some(DEMO_SESSION.into()),
        cwd: Some(DEMO_CWD.into()),
    }]));
    f.set_installed(vec![InstalledPlugin {
        version: Some("1.0.0".into()),
        user_config: user_config.as_array().cloned().unwrap(),
        ..installed("optbot", "test-mkt")
    }]);
    f
}

// page.tsx:970-979: the options form's checkbox, from the keyboard.
#[test]
fn space_on_an_option_s_checkbox_ticks_it() {
    let mut app = app();
    let data = optbot(json!([
        {"name": "verbose", "type": "boolean", "title": "Verbose output", "default": false}
    ]));
    let mut ui = open(&mut app, data);
    ui.click("plugin-row-head-optbot@test-mkt");
    let opt = option_selector("optbot@test-mkt", "verbose");
    let node = ui.control(&opt, Role::CheckBox, "Verbose output");
    assert_eq!(node.toggled(), Some(Toggled::False));
    // From the row's head: its "enabled here" box, then the option.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.node(&opt).toggled(), Some(Toggled::True));
}

// ---- text fields (U22k4a) ---------------------------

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
}

const LINE: Role = Role::TextInput;

/// The install field and the catalog search have no label: their
/// placeholders name them (page.tsx:362, :720). The marketplace source
/// field is named by its `title` (page.tsx:372), and the marketplace add
/// form's two by their `aria-label`s. The page has no multi-line field.
#[test]
fn the_text_fields_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    let expected = [
        "frontend-design@claude-plugins-official",
        claudius_plugins::view::SOURCE_TITLE,
        "Search by name, description, marketplace\u{2026}",
        "name",
        "owner/repo",
    ];
    assert_eq!(
        ui.fields(),
        expected.map(|name| (LINE, name.to_owned())),
        "top to bottom"
    );
}

/// An option's text or number field is named by its `<label>`
/// (page.tsx:981-1010, U13p1b).
#[test]
fn an_option_s_field_is_named_by_its_label() {
    let mut app = app();
    let data = optbot(json!([
        {"name": "token", "type": "string", "title": "API token"},
        {"name": "retries", "type": "number", "title": "Retries"}
    ]));
    let mut ui = open(&mut app, data);
    let before = ui.fields().len();
    ui.click("plugin-row-head-optbot@test-mkt");
    let names: Vec<String> = ui.fields().into_iter().map(|(_, name)| name).collect();
    assert_eq!(names.len(), before + 2);
    assert!(names.contains(&"API token".to_owned()), "{names:?}");
    assert!(names.contains(&"Retries".to_owned()), "{names:?}");
}

// ---- U22k2d1: the body and the catalog's list follow Tab's focus --------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        self.cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A window that ends just above what `selector` draws (measured in
    /// the tall one): it starts below the body's fold.
    fn cut_above(&mut self, selector: &str) {
        let top = self.bounds(selector).top();
        self.cx.simulate_resize(size(px(1280.), top - px(8.)));
        self.settle();
        assert!(self.below("plugins-body", selector), "below the fold");
    }

    /// Whether what `selector` draws starts below `area`'s end.
    fn below(&mut self, area: &str, selector: &str) -> bool {
        let a = self.bounds(area);
        self.bounds(selector).top() > a.bottom()
    }

    /// Whether what `selector` draws ends at `area`'s end: shown by the
    /// least scroll from below.
    fn shown_at_end(&mut self, area: &str, selector: &str) -> bool {
        let a = self.bounds(area);
        self.bounds(selector).bottom() == a.bottom()
    }

    /// Tab `n` times without a release (Root's Tab moves the focus on the
    /// press; nothing is scrolled), then once more, pressed and released.
    fn tab_then_press(&mut self, n: usize) {
        self.tab(n);
        self.press("tab");
    }

    /// The wheel over the body's left margin (beside the column, so no
    /// field takes it): `dy > 0` scrolls towards its start.
    fn wheel(&mut self, dy: f32) {
        let a = self.bounds("plugins-body");
        self.cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(a.left() + px(4.), a.center().y),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        self.settle();
    }

    fn text(&mut self, field: Field) -> String {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| screen.read(cx).text(field, cx))
            .expect("the inputs")
    }
}

/// One extra marketplace: from the top of the page (no session, no
/// catalog entries) 1 Chat, 2 Refresh, 3-5 the scope tabs, 6-7 the install
/// fields, 8 its Refresh, 9 "What can I install?", 10 the catalog's
/// Refresh, 11 its search, 12 "all", 13 the marketplace's Remove, 14 the
/// add form's name, 15 its select, 16 its source (Add is `disabled`).
fn one_market() -> FixturePluginsData {
    let f = FixturePluginsData::empty();
    f.edit_scope(Scope::User, |s| {
        s.extra_known_marketplaces =
            vec![extra_view("acme-tools", "github", "acme/claude-plugins")];
    });
    f
}

/// page.tsx:192's `overflow-y-auto` body: the marketplace's Remove (the
/// 13th stop), below the fold, comes into view by its end when Tab
/// reaches it, and is the control Enter then presses.
#[test]
fn tab_scrolls_the_focused_control_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, one_market());
    ui.cut_above("marketplace-remove-0");
    ui.tab(12);
    assert!(ui.below("plugins-body", "marketplace-remove-0"));
    ui.press("tab");
    assert!(ui.shown_at_end("plugins-body", "marketplace-remove-0"));
    ui.data.clear_calls();
    ui.press("enter");
    assert!(ui.drawn("plugins-confirm"));
    ui.press("enter");
    assert_eq!(
        ui.data.calls().first(),
        Some(&Call::Marketplace {
            scope: Scope::User,
            cwd: DEMO_CWD.into(),
            op: Op::RemoveExtra {
                name: "acme-tools".into(),
            },
        }),
        "the Remove Tab focused"
    );
}

/// The install form's two fields (page.tsx:359, :366, in their frames;
/// the 6th and 7th stops, on one line): each, below the fold, comes into
/// view by its end when Tab reaches it, and takes what is typed.
#[test]
fn tab_scrolls_the_install_form_s_fields_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::empty());
    ui.cut_above("plugin-install-input");
    ui.tab_then_press(5);
    assert!(ui.shown_at_end("plugins-body", "plugin-install-input"));
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.text(Field::Ref), "x", "the field Tab focused");
    // The line back below the fold: the next field shows itself.
    ui.wheel(60.);
    assert!(ui.below("plugins-body", "plugin-install-marketplace-source"));
    ui.press("tab");
    assert!(ui.shown_at_end("plugins-body", "plugin-install-marketplace-source"));
    ui.cx.simulate_input("y");
    ui.settle();
    assert_eq!(ui.text(Field::Source), "y", "the field Tab focused");
    assert_eq!(ui.text(Field::Ref), "x");
}

/// The catalog's search (page.tsx:518, the 11th stop): the same.
#[test]
fn tab_scrolls_the_catalog_search_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::empty());
    ui.cut_above("plugin-catalog-search");
    ui.tab_then_press(10);
    assert!(ui.shown_at_end("plugins-body", "plugin-catalog-search"));
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.text(Field::Search), "x", "the field Tab focused");
    assert_eq!(ui.text(Field::Ref), "");
}

/// The marketplace add form's name and source (page.tsx:1199, :1215, the
/// 14th and 16th stops, on one line): the same, each.
#[test]
fn tab_scrolls_the_marketplace_form_s_fields_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, one_market());
    ui.cut_above("marketplace-name-input");
    ui.tab_then_press(13);
    assert!(ui.shown_at_end("plugins-body", "marketplace-name-input"));
    ui.cx.simulate_input("tools");
    ui.settle();
    assert_eq!(ui.text(Field::MarketName), "tools", "the field Tab focused");
    // The line back below the fold; the select between them is passed
    // without a release.
    ui.wheel(60.);
    assert!(ui.below("plugins-body", "marketplace-source-input"));
    ui.tab_then_press(1);
    assert!(ui.shown_at_end("plugins-body", "marketplace-source-input"));
    ui.cx.simulate_input("someone/repo");
    ui.settle();
    assert_eq!(
        ui.text(Field::MarketRef),
        "someone/repo",
        "the field Tab focused"
    );
    assert_eq!(ui.text(Field::MarketName), "tools");
}

/// An installed plugin's text option (page.tsx:1010, in its frame): from
/// the row's head, its "enabled here" box and then the field, below the
/// fold until Tab reaches it, then in view by its end; it takes what is
/// typed.
#[test]
fn tab_scrolls_the_focused_option_field_into_the_body() {
    let mut app = app();
    let data = optbot(json!([
        {"name": "token", "type": "string", "title": "API token"}
    ]));
    let mut ui = open(&mut app, data);
    ui.click("plugin-row-head-optbot@test-mkt");
    let opt = option_selector("optbot@test-mkt", "token");
    ui.cut_above(&opt);
    ui.tab_then_press(1);
    assert!(ui.shown_at_end("plugins-body", &opt));
    ui.cx.simulate_input("x");
    ui.settle();
    let screen = ui.screen.clone();
    let text = ui
        .cx
        .read(|cx| screen.read(cx).option_text("optbot@test-mkt", "token", cx));
    assert_eq!(text.as_deref(), Some("x"), "the field Tab focused");
}

/// page.tsx:563's `max-h-[480px] overflow-y-auto` catalog list, in a
/// window that shows all of it: the last entry's Install, below the
/// list's fold, comes into view in the list by its end when Tab reaches
/// it, and is the button Enter then presses.
#[test]
fn tab_scrolls_the_focused_install_into_the_catalog_list() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_available(
        (0..30)
            .map(|i| entry("acme-tools", &format!("p{i:02}"), Some("development")))
            .collect(),
    );
    let mut ui = open(&mut app, data);
    let list = "plugin-catalog-list";
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| {
            s.path
                .last()
                .is_some_and(|id| id.starts_with("plugin-catalog-install-"))
        })
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("an Install");
    let body = ui.bounds("plugins-body");
    assert!(ui.bounds(list).bottom() < body.bottom(), "the list shows");
    assert!(ui.below(list, &id), "below the list's fold");
    // From the first stop (nothing is focused yet), Tab, pressed and
    // released, until it ends at the list's end; until then it stays
    // below.
    ui.tab(1);
    let mut steps = 0;
    while !ui.shown_at_end(list, &id) {
        assert!(ui.below(list, &id), "step {steps}: above?");
        assert!(steps < 120, "never came into view");
        ui.press("tab");
        steps += 1;
    }
    assert!(steps > 0);
    let r = id.trim_start_matches("plugin-catalog-install-").to_owned();
    ui.data.clear_calls();
    ui.press("enter");
    assert_eq!(
        ui.data.calls(),
        [Call::Install {
            session_id: DEMO_SESSION.into(),
            text: format!("/plugin install {r}"),
        }],
        "the Install Tab focused"
    );
}

// ---- U50c parity a11y tests --------------------------------------------------------

#[test]
fn org_decided_toggle_is_disabled_checkbox_described_by_badge_and_discover_error_is_alert() {
    use std::collections::BTreeMap;

    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_managed_plugins(BTreeMap::from([(FRONTEND.to_owned(), true)]));
    data.fail_available(Some("EACCES: permission denied"));
    let mut ui = open(&mut app, data);

    // Org-decided toggle: Role::CheckBox, named "on (organization)", described by
    // "Required by organization", checked, and disabled (not in Tab order).
    let toggle = ui.node(&format!("plugin-toggle-{FRONTEND}"));
    assert_eq!(toggle.role(), Some(Role::CheckBox));
    assert_eq!(toggle.name(), Some("on (organization)"));
    assert_eq!(toggle.description(), Some("Required by organization"));
    assert_eq!(toggle.toggled(), Some(Toggled::True));
    assert!(toggle.disabled());

    // Discover load error: Role::Alert with Live::Assertive, its value the error text.
    let err = ui.node("plugins-available-error");
    assert_eq!(err.role(), Some(Role::Alert));
    assert_eq!(err.live(), Some(Live::Assertive));
    assert_eq!(
        err.value(),
        Some(
            "Couldn't load the available plugins: EACCES: permission denied. Refresh to try again."
        )
    );
}

#[test]
fn marketplace_remove_confirm_escape_cancels() {
    let mut app = app();
    let mut ui = open(&mut app, one_market());
    ui.data.clear_calls();
    ui.click("marketplace-remove-0");
    let dialog = ui.node("plugins-confirm");
    assert_eq!(dialog.role(), Some(Role::AlertDialog));
    ui.press("escape");
    assert!(!ui.drawn("plugins-confirm"));
    assert!(ui.data.calls().is_empty());
}

// CC 2.1.336 (R14z12a): single-choice default-matching enum options are not
// offered unless the plugin has command hooks; a plugin with no offerable
// options renders no Options section.
#[test]
fn single_choice_default_enum_is_omitted_from_a11y_tree_unless_command_hooks() {
    let region = json!({
        "name": "region",
        "type": "enum",
        "title": "Region",
        "default": "us-east-1",
        "options": ["us-east-1"],
    });
    let tier = json!({
        "name": "tier",
        "type": "enum",
        "title": "Tier",
        "default": "free",
        "options": ["free", "pro"],
    });
    let data = FixturePluginsData::empty();
    data.set_sessions(Some(vec![SessionRow {
        id: Some(DEMO_SESSION.into()),
        cwd: Some(DEMO_CWD.into()),
    }]));
    data.set_installed(vec![
        InstalledPlugin {
            version: Some("2.0.0".into()),
            user_config: vec![region.clone(), tier],
            ..installed("deploybot", "acme")
        },
        InstalledPlugin {
            version: Some("1.1.0".into()),
            user_config: vec![region.clone()],
            has_command_hooks: true,
            ..installed("hookbot", "acme")
        },
        InstalledPlugin {
            version: Some("0.3.0".into()),
            user_config: vec![region],
            ..installed("regionbot", "acme")
        },
    ]);
    let mut app = app();
    let mut ui = open(&mut app, data);

    ui.click("plugin-row-head-deploybot@acme");
    assert!(ui.drawn("plugin-options-deploybot@acme"));
    assert!(ui.drawn(&option_selector("deploybot@acme", "tier")));
    assert!(!ui.drawn(&option_selector("deploybot@acme", "region")));
    assert!(
        ui.cx
            .update(|window, _| probe::find(window, &option_selector("deploybot@acme", "region")))
            .is_none()
    );

    ui.click("plugin-row-head-hookbot@acme");
    assert!(ui.drawn("plugin-options-hookbot@acme"));
    assert!(ui.drawn(&option_selector("hookbot@acme", "region")));

    ui.click("plugin-row-head-regionbot@acme");
    assert!(ui.drawn("plugin-details-regionbot@acme"));
    assert!(!ui.drawn("plugin-options-regionbot@acme"));
    assert!(!ui.drawn(&option_selector("regionbot@acme", "region")));
    assert!(
        ui.cx
            .update(|window, _| probe::find(window, &option_selector("regionbot@acme", "region")))
            .is_none()
    );
}

// ---- T07b2d6a: a disabled control leaves the Tab order ------------------------

impl Ui {
    fn focused(&mut self) -> Option<gpui::FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &gpui::FocusHandle) -> Option<gpui::FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }
}

/// The install form's Install is `<button disabled={!sessionId ||
/// !draft.trim() || submitting}>` (page.tsx:409): no Tab stop while it
/// sends, a stop again once a ref is typed (T07b2d6a). A keyboard Enter
/// that sends leaves the focus on it, in its place: the Tab key goes on to
/// the form's Refresh, as from Chromium's starting point, where a focus
/// with no place left the key stranded.
#[test]
fn a_disabled_install_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.hold(Gate::Install);
    let mut ui = open(&mut app, data);
    ui.fill(Field::Ref, "dataviz");
    // Chat, Refresh, Reload, the three tabs, the two fields, then Install
    // and the form's Refresh.
    ui.tab(9);
    let install = ui.focused().expect("Install is a stop");
    ui.tab(1);
    let refresh = ui.focused().expect("the form's Refresh");
    assert_ne!(install, refresh);
    assert_eq!(ui.back_tab_from(&refresh), Some(install.clone()));

    // Enter on Install: it sends, `disabled`, and keeps the focus's place.
    ui.cx.update(|window, cx| window.focus(&install, cx));
    ui.settle();
    ui.press("enter");
    assert!(ui.page(|p| p.submitting));
    ui.disabled("plugin-install-submit", "Sending\u{2026}");
    assert_eq!(ui.focused(), Some(install.clone()), "its place kept");
    ui.cx.simulate_keystrokes("tab");
    ui.settle();
    assert_eq!(ui.focused(), Some(refresh.clone()), "Tab goes on after it");
    let before = ui.back_tab_from(&refresh);
    assert!(
        before.is_some() && before != Some(install.clone()),
        "Shift-Tab skips the disabled Install"
    );

    // Sent (the draft cleared, still disabled), then a ref typed: a stop
    // again.
    ui.data.release(Gate::Install);
    ui.settle();
    assert!(!ui.page(|p| p.submitting));
    ui.disabled("plugin-install-submit", "Install");
    ui.fill(Field::Ref, "dataviz");
    ui.control("plugin-install-submit", Role::Button, "Install");
    assert_eq!(ui.back_tab_from(&refresh), Some(install));
}
