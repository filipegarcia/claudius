//! The MCP page's accessibility (U22i) through claudius-a11y's probe and the
//! keyboard, over the fixture: the roles and names
//! app/[workspaceId]/mcp/page.tsx gives its controls (Chat is a `<Link>`;
//! Refresh, Reconnect all, Add, a row's toggle, Reconnect, Enable / Disable
//! and the trash, "Raw config", Cancel and Save are `<button>`s or a
//! `<summary>`; the form's two checkboxes and two `<select>`s), the Tab
//! order against the DOM's, and Enter / Space pressing the focused control.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_mcp::McpData;
use claudius_mcp::fixture::{Call, DEMO_CWD, DEMO_SESSION, FixtureMcpData, Gate, demo_route};
use claudius_mcp::form::Texts;
use claudius_mcp::page::McpPage;
use claudius_mcp::view::{Field, McpEvent, McpScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<McpScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.screen.clone())
    }
}

struct Ui {
    screen: Entity<McpScreen>,
    data: FixtureMcpData,
    events: Arc<Mutex<Vec<McpEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureMcpData) -> Ui {
    probe::enable();
    let mcp: Arc<dyn McpData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| McpScreen::new(mcp, cx)),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1600.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &McpEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
        screen
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui.data.clear_calls();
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

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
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

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn page<T>(&mut self, f: impl FnOnce(&McpPage) -> T) -> T {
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

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_keystrokes(text);
        self.settle();
    }

    fn texts(&mut self) -> Texts {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).texts(cx))
    }

    fn events(&self) -> Vec<McpEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

#[test]
fn the_header_is_a_link_a_heading_and_three_buttons() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    let chat = ui.find("mcp-chat-link");
    control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    let title = ui.find("mcp-title");
    assert_eq!(
        (title.role(), title.name()),
        (Some(Role::Heading), Some("MCP"))
    );
    assert_eq!(title.node().level(), Some(1));
    assert!(title.in_tree() && !title.focusable() && !title.clickable());
    let refresh = ui.find("mcp-refresh");
    control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), None);
    let all = ui.find("mcp-reconnect-all");
    control(&all, Role::Button, "Reconnect all (2)");
    assert_eq!(
        all.description(),
        Some("Retry every server that failed to connect or needs authentication (2)")
    );
    let add = ui.find("mcp-add");
    control(&add, Role::Button, "Add");
    assert_eq!(add.expanded(), None, "the TS button has no aria-expanded");
}

#[test]
fn a_row_s_toggle_is_named_by_its_text_and_says_whether_it_is_open() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    for (name, said) in [
        (
            "github",
            "github [stdio] connected User (~/.claude) user \u{b7} 3 tools",
        ),
        (
            "linear",
            "linear [http] needs-auth Project (.mcp.json) project",
        ),
        (
            "sentry",
            "sentry [sse] disabled Local (.claude/settings.local.json) local",
        ),
        // A live-only row: no config (`?`), dynamic scope label ("Dynamic", CC 2.1.330).
        (
            "claudius_goal",
            "claudius_goal [?] connected Dynamic sdk \u{b7} 1 tools",
        ),
    ] {
        let row = ui.find(&format!("mcp-row-{name}"));
        control(&row, Role::Button, said);
        assert_eq!(row.expanded(), Some(false), "{name}");
        assert_eq!(row.description(), None);
    }
    ui.click("mcp-row-github");
    assert_eq!(ui.find("mcp-row-github").expanded(), Some(true));
    assert_eq!(ui.find("mcp-row-linear").expanded(), Some(false));
    // "Raw config": the `<summary>` of a `<details>`.
    let raw = ui.find("mcp-raw-github");
    control(&raw, Role::Button, "Raw config");
    assert_eq!(raw.expanded(), Some(false));
    ui.click("mcp-raw-github");
    assert_eq!(ui.find("mcp-raw-github").expanded(), Some(true));
}

#[test]
fn a_row_s_buttons_are_named_by_their_text_or_title() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    let reconnect = ui.find("mcp-reconnect-github");
    control(&reconnect, Role::Button, "Reconnect");
    assert_eq!(reconnect.description(), None);
    let disable = ui.find("mcp-toggle-github");
    control(&disable, Role::Button, "Disable");
    assert_eq!(disable.toggled(), None, "the TS button has no aria-pressed");
    control(&ui.find("mcp-toggle-sentry"), Role::Button, "Enable");
    // The trash is an icon button: its `title` names it.
    let remove = ui.find("mcp-remove-github");
    control(&remove, Role::Button, "Remove from config");
    assert_eq!(remove.description(), None);
}

#[test]
fn the_form_s_selects_checkboxes_and_buttons_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    let scope = ui.find("mcp-form-scope");
    assert_eq!(
        (scope.role(), scope.name(), scope.value()),
        (
            Some(Role::ComboBox),
            Some("Scope"),
            Some("project (.mcp.json)")
        )
    );
    let transport = ui.find("mcp-form-transport");
    assert_eq!(
        (transport.role(), transport.name(), transport.value()),
        (Some(Role::ComboBox), Some("Transport"), Some("stdio"))
    );
    let always = ui.find("mcp-form-always-load");
    control(
        &always,
        Role::CheckBox,
        "alwaysLoad \u{2014} load tools immediately at startup (don't defer behind tool search; blocks startup until connected)",
    );
    assert_eq!(always.toggled(), Some(Toggled::False));
    let bare = ui.find("mcp-bare-elicitation");
    control(
        &bare,
        Role::CheckBox,
        "bareElicitationCapability \u{2014} only if this server won't connect: skips advertising URL sign-in prompts (MCP 2025-11-25), which some older servers reject",
    );
    assert_eq!(bare.toggled(), Some(Toggled::False));
    ui.click("mcp-form-always-load");
    assert_eq!(
        ui.find("mcp-form-always-load").toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        ui.find("mcp-bare-elicitation").toggled(),
        Some(Toggled::False)
    );
    ui.click("mcp-bare-elicitation");
    assert_eq!(
        ui.find("mcp-bare-elicitation").toggled(),
        Some(Toggled::True)
    );
    control(&ui.find("mcp-form-cancel"), Role::Button, "Cancel");
    control(&ui.find("mcp-form-save"), Role::Button, "Save");
}

#[test]
fn a_save_in_flight_is_a_disabled_button_out_of_the_tab_order() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::Upsert);
    let mut ui = open(&mut app, data);
    ui.click("mcp-add");
    ui.fill(Field::Name, "filesystem");
    ui.fill(Field::Command, "npx");
    ui.click("mcp-form-save");
    assert!(ui.page(|p| p.form.submitting));
    let save = ui.find("mcp-form-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(save.disabled() && !save.focusable());
    // Cancel stays a control.
    control(&ui.find("mcp-form-cancel"), Role::Button, "Cancel");
}

/// The page after `n` Tabs and `key` on the stop they reach.
fn nth_stop(n: usize, key: &'static str) -> Ui {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.tab(n);
    ui.press(key);
    ui
}

fn reconnects(ui: &Ui) -> Vec<String> {
    let mut names: Vec<String> = ui
        .data
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Reconnect { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    names.sort();
    names
}

#[test]
fn tab_visits_the_header_then_each_row_in_the_dom_s_order() {
    for key in ["enter", "space"] {
        // No stop yet: the key presses nothing.
        let mut ui = nth_stop(0, key);
        assert!(
            ui.events().is_empty() && ui.data.calls().is_empty(),
            "{key}"
        );
        assert!(!ui.page(|p| p.show_add));
        // page.tsx:120 Chat.
        let ui = nth_stop(1, key);
        assert_eq!(ui.events(), [McpEvent::Navigate("/".into())], "{key}");
        assert!(ui.data.calls().is_empty());
        // :130 Refresh.
        let ui = nth_stop(2, key);
        assert_eq!(
            ui.data.calls(),
            [Call::List {
                cwd: DEMO_CWD.into(),
                session: Some(DEMO_SESSION.into())
            }],
            "{key}"
        );
        // :137 Reconnect all.
        let ui = nth_stop(3, key);
        assert_eq!(reconnects(&ui), ["docs", "linear"], "{key}");
        // :154 Add.
        let mut ui = nth_stop(4, key);
        assert!(ui.page(|p| p.show_add), "{key}");
        assert!(ui.data.calls().is_empty());
        // The first row (claudius_goal, live-only): its toggle, Reconnect,
        // Disable — no Remove button (CC 2.1.330).
        let mut ui = nth_stop(5, key);
        assert!(ui.page(|p| p.is_open("claudius_goal")), "{key}");
        assert!(ui.data.calls().is_empty());
        let ui = nth_stop(6, key);
        assert_eq!(reconnects(&ui), ["claudius_goal"], "{key}");
        let mut ui = nth_stop(7, key);
        assert_eq!(
            ui.data.calls(),
            [Call::Toggle {
                name: "claudius_goal".into(),
                session: DEMO_SESSION.into(),
                enabled: false
            }],
            "{key}"
        );
        assert!(ui.page(|p| p.confirm.is_none()));
        // The second row (docs): its toggle is stop 8, its Remove is stop 11.
        let mut ui = nth_stop(8, key);
        assert!(ui.page(|p| p.is_open("docs")), "{key}");
        assert!(!ui.page(|p| p.is_open("claudius_goal")));
        let mut ui = nth_stop(11, key);
        assert_eq!(
            ui.page(|p| p.confirm.as_ref().map(|q| q.name.clone())),
            Some("docs".into()),
            "{key}"
        );
        assert!(ui.data.calls().is_empty());
    }
}

#[test]
fn tab_walks_the_form_in_the_dom_s_order() {
    // Add (the 4th stop) opens the form above the rows; from Add the DOM's
    // next stops are the form's: Scope, Transport, Name, Command, Args,
    // Env, the two checkboxes, Cancel, Save (page.tsx:459-585).
    let open_form = || {
        let mut ui = nth_stop(4, "enter");
        assert!(ui.page(|p| p.show_add));
        ui
    };
    // The selects first: Enter on a closed `<select>` submits the form.
    for select in [1, 2] {
        let mut ui = open_form();
        ui.tab(select);
        ui.press("enter");
        assert_eq!(
            ui.page(|p| p.form.error.clone()).as_deref(),
            Some("Name required"),
            "stop {select}"
        );
    }
    // Then the four fields, each taking what is typed.
    for (stop, field) in [(3, "name"), (4, "command"), (5, "args"), (6, "env")] {
        let mut ui = open_form();
        ui.tab(stop);
        ui.type_text("x");
        let t = ui.texts();
        let got = [
            ("name", t.name),
            ("command", t.command),
            ("args", t.args),
            ("env", t.env),
        ];
        for (name, text) in got {
            assert_eq!(
                text,
                if name == field { "x" } else { "" },
                "stop {stop}: {name}"
            );
        }
    }
    // Tab and Shift-Tab leave the `<textarea>` (no indent, no trap).
    let mut ui = open_form();
    ui.tab(6);
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    ui.type_text("y");
    let t = ui.texts();
    assert_eq!((t.args.as_str(), t.env.as_str()), ("y", ""));
    // The 7th stop after Add is alwaysLoad, the 8th bareElicitation.
    let mut ui = open_form();
    ui.tab(7);
    ui.press("space");
    assert!(ui.page(|p| p.form.always_load && !p.form.bare_elicitation));
    ui.tab(1);
    ui.press("space");
    assert!(ui.page(|p| p.form.always_load && p.form.bare_elicitation));
    // Then Cancel.
    ui.tab(1);
    ui.press("enter");
    assert!(!ui.page(|p| p.show_add));
    // And Save after Cancel: nothing typed, so the form says what it lacks.
    let mut ui = open_form();
    ui.tab(10);
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.form.error.clone()).as_deref(),
        Some("Name required")
    );
    assert!(ui.page(|p| p.show_add));
    // Past Save, the first row's toggle.
    let mut ui = open_form();
    ui.tab(11);
    ui.press("enter");
    assert!(ui.page(|p| p.is_open("claudius_goal")));
}

#[test]
fn reconnect_all_in_flight_is_a_disabled_button_out_of_the_tab_order() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    // The fixture answers a reconnect at once: hold the page in the state
    // `setReconnectingAll(true)` leaves it in (page.tsx:141).
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.reconnecting_all = true;
                    Vec::new()
                },
                cx,
            )
        });
    });
    ui.settle();
    let all = ui.find("mcp-reconnect-all");
    assert_eq!(
        (all.role(), all.name()),
        (Some(Role::Button), Some("Reconnect all (2)"))
    );
    assert!(all.disabled() && !all.focusable());
    assert_eq!(
        all.description(),
        Some("Retry every server that failed to connect or needs authentication (2)")
    );
    // The third stop is now Add.
    ui.tab(3);
    ui.press("enter");
    assert!(ui.page(|p| p.show_add));
}

/// The text fields drawn, top to bottom, as the editors gpui-component
/// draws name them (U22k4, through U22h5's probe).
fn field_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    })
}

/// Each field is named by its `Field`'s `<label>` (page.tsx:591-598): the
/// line fields and the two JSON textareas, for both kinds of transport.
#[test]
fn the_form_s_fields_are_named() {
    let mut ui = open(&mut app(), FixtureMcpData::demo());
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "no field until the form"
    );
    ui.click("mcp-add");
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Name",
            "Command",
            "Args (space-separated)",
            "Env (JSON object)"
        ],
        "stdio"
    );
    let env = ui
        .cx
        .update(|window, _| probe::field(window, "Env (JSON object)"))
        .expect("the Env textarea");
    assert_eq!(env.role(), Some(Role::MultilineTextInput));
    ui.click("mcp-form-transport");
    ui.click("mcp-form-transport-http");
    assert_eq!(
        field_names(&mut ui.cx),
        ["Name", "URL", "Headers (JSON object)"],
        "http"
    );
    let headers = ui
        .cx
        .update(|window, _| probe::field(window, "Headers (JSON object)"))
        .expect("the Headers textarea");
    assert_eq!(headers.role(), Some(Role::MultilineTextInput));
}

// ---- U22k2a, U22k2c: the page's scroll area follows Tab's focus -------------

/// Tab, pressed and released, until what `at` finds has its end at
/// `area`'s end: how many it took. Until then it stays below the area.
fn tab_until_shown(
    ui: &mut Ui,
    area: gpui::Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui) -> gpui::Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        if b.bottom() == area.bottom() {
            return steps;
        }
        assert!(b.bottom() > area.bottom(), "step {steps}: above the end?");
        assert!(steps < 80, "never came into view");
        ui.press("tab");
        steps += 1;
    }
}

/// page.tsx's `overflow-auto` body: the last server's row, below the
/// fold, comes into view by its end when Tab reaches it, and is the row
/// Enter then opens.
#[test]
fn tab_scrolls_the_focused_row_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(220.)));
    ui.settle();
    let area = ui.find("mcp-body").bounds.unwrap();
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| s.path.last().is_some_and(|id| id.starts_with("mcp-row-")))
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("a row");
    let row = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    assert_eq!(ui.find(&id).expanded(), Some(false));
    let steps = tab_until_shown(&mut ui, area, row);
    assert!(steps > 0);
    ui.press("enter");
    assert_eq!(ui.find(&id).expanded(), Some(true), "the row Tab focused");
}

/// The add form's "Env" (a gpui-component `Textarea` in its frame,
/// U22k2c): the same, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_field_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    ui.cx.simulate_resize(size(px(1280.), px(220.)));
    ui.settle();
    let area = ui.find("mcp-body").bounds.unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("mcp-form-env").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    let texts = ui.texts();
    assert!(texts.env.ends_with('x'), "the field Tab focused: {texts:?}");
    assert!(!texts.name.contains('x') && !texts.command.contains('x') && !texts.args.contains('x'));
}

/// The form's "Args" (a single-line `Input` in its frame): the same, in a
/// window that ends just above it.
#[test]
fn tab_scrolls_the_focused_single_line_field_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMcpData::demo());
    ui.click("mcp-add");
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("mcp-form-args").unwrap();
    let top = frame(&mut ui).top();
    ui.cx.simulate_resize(size(px(1280.), top - px(8.)));
    ui.settle();
    let area = ui.find("mcp-body").bounds.unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    let texts = ui.texts();
    assert!(
        texts.args.ends_with('x'),
        "the field Tab focused: {texts:?}"
    );
    assert!(!texts.name.contains('x') && !texts.command.contains('x') && !texts.env.contains('x'));
}

#[test]
fn remove_hint_and_approval_settings_links_are_accessible_links() {
    let mut app = app();
    let data = FixtureMcpData::empty();
    data.set_sessions(serde_json::json!([{"id": DEMO_SESSION, "cwd": DEMO_CWD}]));
    let mut pending = claudius_mcp::types::ConfiguredServer::new(
        "project",
        "pend",
        serde_json::json!({"command": "npx"}),
    );
    pending.pending_approval = true;
    data.set_servers(vec![pending]);
    data.set_status(vec![
        serde_json::json!({"name": "claude.ai Linear", "status": "connected", "scope": "claudeai"}),
        serde_json::json!({"name": "plugin:demo:srv", "status": "connected", "scope": "user"}),
    ]);
    let mut ui = open(&mut app, data);
    control(
        &ui.find("mcp-remove-hint-claude.ai Linear"),
        Role::Link,
        "Remove on claude.ai",
    );
    control(
        &ui.find("mcp-remove-hint-plugin:demo:srv"),
        Role::Link,
        "Manage in Plugins",
    );
    control(
        &ui.find("mcp-pending-settings-pend"),
        Role::Link,
        "Settings",
    );
}

// ---- T07b2d6a: a disabled control leaves the Tab order ------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }
}

/// Reconnect all is `<button disabled={reconnectingAll}>` (page.tsx:193):
/// no Tab stop while it runs, a stop again once it settles (T07b2d6a). A
/// keyboard Enter that starts it leaves the focus on it, in its place: the
/// Tab key goes on to Add, as from Chromium's starting point, where a focus
/// with no place left the key stranded.
#[test]
fn a_disabled_reconnect_all_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.hold(Gate::Reconnect);
    let mut ui = open(&mut app, data);
    // Chat, Refresh, Reconnect all, then Add.
    ui.tab(3);
    let all = ui.focused().expect("Reconnect all is a stop");
    ui.tab(1);
    let add = ui.focused().expect("Add is a stop");
    assert_ne!(all, add);
    assert_eq!(ui.back_tab_from(&add), Some(all.clone()));

    // Enter on it: the reconnects go out and it is `disabled` meanwhile.
    ui.cx.update(|window, cx| window.focus(&all, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(reconnects(&ui), ["docs", "linear"]);
    assert!(ui.page(|p| p.reconnecting_all));
    let n = ui.find("mcp-reconnect-all");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Reconnect all (2)"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(all.clone()), "its place kept");
    ui.cx.simulate_keystrokes("tab");
    ui.settle();
    assert_eq!(ui.focused(), Some(add.clone()), "Tab goes on to Add");
    let before = ui.back_tab_from(&add);
    assert!(
        before.is_some() && before != Some(all.clone()),
        "Shift-Tab skips the disabled Reconnect all"
    );

    // Settled: a stop again.
    ui.data.release(Gate::Reconnect);
    ui.settle();
    assert!(!ui.page(|p| p.reconnecting_all));
    assert!(!ui.find("mcp-reconnect-all").disabled());
    assert_eq!(ui.back_tab_from(&add), Some(all));
}

/// GF128: a configuration file that can't be read is an alert.
#[test]
fn a_config_file_error_is_an_alert() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_config_file_errors(vec![claudius_mcp::types::McpConfigFileError {
        display_path: ".mcp.json".into(),
        reason: "bad JSON".into(),
    }]);
    let mut ui = open(&mut app, data);
    let alert = ui
        .cx
        .update(|window, _| probe::find(window, "mcp-config-file-error"));
    let alert = alert.expect("the banner");
    assert_eq!(alert.role(), Some(Role::Alert));
    assert!(
        alert
            .value()
            .unwrap()
            .starts_with(".mcp.json couldn't be read (bad JSON).")
    );
}
