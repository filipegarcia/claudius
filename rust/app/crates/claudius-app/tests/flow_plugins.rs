//! Flow tests for the Plugins page and its Marketplaces section (U13p2b):
//! Playwright specs as native flow tests on the headless driver
//! (`claudius-ui-driver`) over the engine in this process (a temporary HOME
//! and config dir, the fake CLI, the updater off). Each test is one spec,
//! named after it, with the spec's steps and assertions in its order and its
//! lines cited; each runs in a process of its own (`world_extra::own_process`).
//!
//! The shell is on the engine; the Plugins page's requests go through a canned
//! page (`CannedTransport`, the specs' `page.route`), as `main.rs` wires
//! `TransportPluginsData`.
//!
//! What the native port reads from the model or AccessKit nodes, where GPUI
//! has no text query (the drawn element is checked by its selector):
//! - Warning / note / fix text is read from the model (`PluginsPage`) or the
//!   constant the view draws; the element itself is checked as drawn.
//! - Button enabled/disabled state, checkbox state, tab label and
//!   `aria-invalid` (carried on `marketplace-name-input`'s Group box, U13p2a)
//!   are read from AccessKit nodes (`claudius_a11y::probe`).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[allow(dead_code)]
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::{Arc, Mutex};

use canned::{CannedTransport, Reply};
use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Invalid, Role, Toggled};
use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_plugins::page::PluginsPage;
use claudius_plugins::types::{
    MARKETPLACE_TRUST_NOTE, PLUGIN_INSTALL_TRUST_WARNING, PLUGIN_RUNS_CODE_NOTE,
    VERSION_LIST_NOT_ENABLED_MESSAGE,
};
use claudius_plugins::{PluginsData, TransportPluginsData};
use claudius_transport::{CookieJar, Transport};
use claudius_ui_driver::{Drive as _, app};
use flow::{LIMIT, VIEWPORT, close};
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use serde_json::{Value, json};
use world::{World, world};
use world_extra::own_process;

// ---- what the specs share -----------------------------------------------------

fn plugins_routes(w: &World) -> CannedTransport {
    CannedTransport::new(Some(w.backend.transport(Arc::new(CookieJar::new()))))
}

fn empty_scope(scope: &str, path: &str) -> Value {
    json!({
        "scope": scope,
        "path": path,
        "enabledPlugins": {},
        "extraKnownMarketplaces": [],
        "strictKnownMarketplaces": [],
        "blockedMarketplaces": [],
        "legacyExtra": false,
        "pluginConfigs": {},
    })
}

fn plugins_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    transport: Arc<dyn Transport>,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    let store = LocalStore::open(w.root.path().join(store));
    let data: Arc<dyn ShellData> = w.data.clone();
    let plugins: Arc<dyn PluginsData> =
        Arc::new(TransportPluginsData::new(transport, w.backend.handle()));
    let (shell, cx) =
        claudius_ui_driver::window(app, size(px(VIEWPORT.0), px(VIEWPORT.1)), |window, cx| {
            let mut shell =
                Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx);
            shell.set_plugins_data(plugins, cx);
            shell
        });
    cx.settle();
    cx.wait_until_real("the workspace", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
    });
    (shell, cx)
}

fn goto(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    shell.update(cx, |s, cx| s.open_url(url, cx));
    cx.settle();
}

fn page_model<T>(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&PluginsPage) -> T,
) -> T {
    cx.read(|cx| {
        let screen = shell.read(cx).plugins_screen().expect("the plugins screen");
        f(screen.read(cx).page().expect("a mounted plugins page"))
    })
}

fn node(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("{id} has no accessibility node"))
}

/// Playwright scrolls an element into view before acting on it: wheels the
/// page until `selector`'s middle is inside the viewport; where the wheel
/// doesn't move the page, the window grows to hold the element instead.
fn reveal(cx: &mut VisualTestContext, selector: &str) {
    let height = |cx: &mut VisualTestContext| {
        f32::from(cx.update(|window, _| window.viewport_size().height))
    };
    let mut last = f32::NAN;
    for _ in 0..20 {
        let y = f32::from(cx.bounds(selector).center().y);
        let (lo, hi) = (90., height(cx) - 50.);
        if y >= lo && y <= hi {
            return;
        }
        if y == last {
            let tall = height(cx).max(y + 400.);
            cx.simulate_resize(size(px(VIEWPORT.0), px(tall)));
            cx.settle();
            return;
        }
        last = y;
        cx.simulate_event(ScrollEvent {
            position: point(px(VIEWPORT.0 / 2.), px(VIEWPORT.1 / 2.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(VIEWPORT.1 / 2. - y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.settle();
    }
}

fn fill_field(cx: &mut VisualTestContext, selector: &str, text: &str) {
    reveal(cx, selector);
    cx.click(selector);
    cx.press("cmd-a backspace");
    if !text.is_empty() {
        cx.simulate_input(text);
    }
    cx.settle();
}

fn assert_add_disabled(cx: &mut VisualTestContext) {
    let n = node(cx, "marketplace-add-button");
    assert_eq!(n.role(), Some(Role::Button));
    assert!(n.disabled(), "Add should be disabled");
    assert!(!n.focusable() && !n.clickable());
}

fn assert_add_enabled(cx: &mut VisualTestContext) {
    let n = node(cx, "marketplace-add-button");
    assert_eq!(n.role(), Some(Role::Button));
    assert!(!n.disabled(), "Add should be enabled");
    assert!(n.focusable() && n.clickable());
}

fn mock_marketplace_backend(t: &CannedTransport, posts: Arc<Mutex<Vec<Value>>>) {
    t.route("**/api/plugins*", move |r| {
        if r.method == "POST" {
            let body: Value = r
                .body
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            posts.lock().unwrap().push(body);
            return Some(Reply::json(r#"{"ok":true}"#));
        }
        let mut user = empty_scope("user", "/home/user/.claude/settings.json");
        user["extraKnownMarketplaces"] = json!([{
            "name": "acme-tools",
            "kind": "github",
            "label": "acme/claude-plugins",
            "headerKeys": [],
            "hasHeadersHelper": false,
        }]);
        Some(Reply::json(
            json!({
                "cwd": "/home/user/acme",
                "scopes": [
                    user,
                    empty_scope("project", "/home/user/acme/.claude/settings.json"),
                    empty_scope("local", "/home/user/acme/.claude/settings.local.json"),
                ],
                "installed": [],
                "installedError": null,
                "pluginErrors": [],
            })
            .to_string(),
        ))
    });
    t.route("**/api/plugins/available", |_| {
        Some(Reply::json(r#"{"plugins":[]}"#))
    });
    t.route("**/api/sessions", |r| {
        (r.method == "GET").then(|| Reply::json("[]"))
    });
}

// ---- cc-parity-2.1.295-marketplace-name ---------------------------------------

#[test]
fn cc_parity_2_1_295_marketplace_name() {
    own_process("cc_parity_2_1_295_marketplace_name", || {
        let w = world(test_bins::fake_claude(), &["Claudius"]);
        let t = plugins_routes(&w);
        let posts: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        mock_marketplace_backend(&t, posts.clone());

        let mut a = app();
        let (shell, cx) = plugins_page(&mut a, &w, Arc::new(t), "store.json");
        goto(&shell, cx, "/plugins");

        // :94-98: the form is visible.
        cx.wait_until_real("marketplace-name-input", LIMIT, |cx| {
            cx.drawn("marketplace-name-input")
        });

        // :100-105: reserved Anthropic name from a non-`anthropics/` repo -> refused.
        fill_field(cx, "marketplace-source-input", "someone/repo");
        fill_field(cx, "marketplace-name-input", "claude-plugins-official");
        assert!(cx.drawn("marketplace-name-warning"));
        let warn = page_model(&shell, cx, |p| p.market_name_lint()).expect("a name warning");
        assert!(
            warn.contains("reserved for Anthropic's official marketplace"),
            "{warn}"
        );
        assert_add_disabled(cx);

        // :107-110: allowed from the anthropics org.
        fill_field(
            cx,
            "marketplace-source-input",
            "anthropics/claude-plugins-official",
        );
        assert!(!cx.drawn("marketplace-name-warning"));
        assert_add_enabled(cx);

        // :112-122: a name with a space can never be the `@<marketplace>` half.
        fill_field(cx, "marketplace-source-input", "someone/repo");
        fill_field(cx, "marketplace-name-input", "my market");
        assert!(cx.drawn("marketplace-name-warning"));
        let warn = page_model(&shell, cx, |p| p.market_name_lint()).expect("a name warning");
        assert!(
            warn.contains("“my market” can't be used as a marketplace name"),
            "{warn}"
        );
        assert!(warn.contains("<plugin>@<marketplace>"), "{warn}");
        // :118: `aria-invalid="true"` is carried on the field's box (U13p2a).
        assert_eq!(
            node(cx, "marketplace-name-input").invalid(),
            Some(Invalid::True)
        );
        assert_add_disabled(cx);
        // :121-122: Enter doesn't sneak past the disabled button.
        cx.press("enter");
        assert!(posts.lock().unwrap().is_empty());

        // :129-133: a valid name clears the warning and re-enables Add.
        fill_field(cx, "marketplace-name-input", "my-market");
        assert!(!cx.drawn("marketplace-name-warning"));
        assert_eq!(node(cx, "marketplace-name-input").invalid(), None);
        assert_add_enabled(cx);
        assert!(posts.lock().unwrap().is_empty());

        close(cx);
    });
}

// ---- cc-parity-2.1.296-marketplace-reserved-name ------------------------------

#[test]
fn cc_parity_2_1_296_marketplace_reserved_name() {
    own_process("cc_parity_2_1_296_marketplace_reserved_name", || {
        let w = world(test_bins::fake_claude(), &["Claudius"]);
        let t = plugins_routes(&w);
        let posts: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        mock_marketplace_backend(&t, posts.clone());

        let mut a = app();
        let (shell, cx) = plugins_page(&mut a, &w, Arc::new(t), "store.json");
        goto(&shell, cx, "/plugins");

        // :94-98: the form is visible.
        cx.wait_until_real("marketplace-name-input", LIMIT, |cx| {
            cx.drawn("marketplace-name-input")
        });

        // :100-107: `constructor` is refused, invalid, Add disabled, Enter sends nothing.
        fill_field(cx, "marketplace-source-input", "someone/repo");
        fill_field(cx, "marketplace-name-input", "constructor");
        assert!(cx.drawn("marketplace-name-warning"));
        let warn = page_model(&shell, cx, |p| p.market_name_lint()).expect("a name warning");
        assert!(
            warn.contains("“constructor” is reserved by Claude Code"),
            "{warn}"
        );
        assert_eq!(
            node(cx, "marketplace-name-input").invalid(),
            Some(Invalid::True)
        );
        assert_add_disabled(cx);
        cx.press("enter");
        assert!(posts.lock().unwrap().is_empty());

        // :113-116: other Object.prototype keys are refused too.
        fill_field(cx, "marketplace-name-input", "toString");
        let warn = page_model(&shell, cx, |p| p.market_name_lint()).expect("a name warning");
        assert!(
            warn.contains("“toString” is reserved by Claude Code"),
            "{warn}"
        );
        assert_add_disabled(cx);

        // :118-122: exact and case-sensitive, like the CLI's.
        fill_field(cx, "marketplace-name-input", "Constructor");
        assert!(!cx.drawn("marketplace-name-warning"));
        assert_eq!(node(cx, "marketplace-name-input").invalid(), None);
        assert_add_enabled(cx);
        assert!(posts.lock().unwrap().is_empty());

        close(cx);
    });
}

// ---- cc-parity-2.1.323-plugins ------------------------------------------------

#[test]
fn cc_parity_2_1_323_plugins() {
    own_process("cc_parity_2_1_323_plugins", || {
        let w = world(test_bins::fake_claude(), &["Claudius"]);
        let t = plugins_routes(&w);
        let posts: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = posts.clone();
        t.route("**/api/plugins*", move |r| {
            if r.method == "POST" {
                let body: Value = r
                    .body
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(Value::Null);
                sink.lock().unwrap().push(body);
                return Some(Reply::json(r#"{"ok":true}"#));
            }
            let mut user = empty_scope("user", "/home/user/.claude/settings.json");
            user["enabledPlugins"] = json!({
                "formatter@acme-tools": true,
                "linter@acme-tools": ["1.4.0", "1.5.0"],
            });
            Some(Reply::json(
                json!({
                    "cwd": "/home/user/acme",
                    "scopes": [
                        user,
                        empty_scope("project", "/home/user/acme/.claude/settings.json"),
                        empty_scope("local", "/home/user/acme/.claude/settings.local.json"),
                    ],
                    "installed": [{
                        "name": "formatter",
                        "source": "formatter@acme-tools",
                        "path": "/home/user/.claude/plugins/formatter",
                        "version": "2.0.1",
                    }],
                    "installedError": null,
                    "pluginErrors": [],
                })
                .to_string(),
            ))
        });
        t.route("**/api/plugins/available", |_| {
            Some(Reply::json(r#"{"plugins":[]}"#))
        });
        t.route("**/api/sessions", |r| {
            (r.method == "GET").then(|| Reply::json("[]"))
        });

        let mut a = app();
        let (shell, cx) = plugins_page(&mut a, &w, Arc::new(t), "store.json");
        goto(&shell, cx, "/plugins");

        // Test 1 (:87-119): version-list enabledPlugins entry reads as off.
        let note_sel = "plugin-version-list-note-linter@acme-tools";
        let fix_sel = "plugin-version-list-fix-linter@acme-tools";
        cx.wait_until_real("version list note", LIMIT, |cx| cx.drawn(note_sel));
        assert!(!cx.drawn("plugin-version-list-note-formatter@acme-tools"));
        assert!(cx.drawn(fix_sel));
        assert_eq!(
            VERSION_LIST_NOT_ENABLED_MESSAGE,
            "Not enabled because its enabledPlugins entry is a version list. Only the value true turns on a marketplace plugin."
        );
        let fix = page_model(&shell, cx, |p| {
            let row = p
                .rows()
                .into_iter()
                .find(|r| r.id == "linter@acme-tools")
                .expect("linter row");
            assert!(!row.configured_not_installed());
            p.version_note(&row).expect("note").fix_text()
        });
        assert_eq!(fix, "Tick “enabled here” to set it to true.");

        // :102-109: linter unchecked, formatter checked, User tab counts 1.
        assert_eq!(
            node(cx, "plugin-toggle-linter@acme-tools").toggled(),
            Some(Toggled::False)
        );
        assert_eq!(
            node(cx, "plugin-toggle-formatter@acme-tools").toggled(),
            Some(Toggled::True)
        );
        assert_eq!(node(cx, "plugin-scope-tab-user").name(), Some("User 1"));

        // :114-118: from the Project tab, the note names the User tab.
        reveal(cx, "plugin-scope-tab-project");
        cx.click("plugin-scope-tab-project");
        let fix = page_model(&shell, cx, |p| {
            let row = p
                .rows()
                .into_iter()
                .find(|r| r.id == "linter@acme-tools")
                .expect("linter row");
            p.version_note(&row).expect("note").fix_text()
        });
        assert_eq!(
            fix,
            "Open the User tab and tick “enabled here” to set it to true."
        );

        // Test 2 (:121-151): marketplace add accepts npm / gh names again.
        reveal(cx, "plugin-scope-tab-user");
        cx.click("plugin-scope-tab-user");
        fill_field(cx, "marketplace-source-input", "acme/npm-plugins");
        for name in ["gh", "pip", "npm"] {
            fill_field(cx, "marketplace-name-input", name);
            assert!(!cx.drawn("marketplace-name-warning"), "{name}");
            assert_add_enabled(cx);
        }
        // :138-140: built-in source names are still reserved.
        fill_field(cx, "marketplace-name-input", "builtin");
        assert!(cx.drawn("marketplace-name-warning"));
        let warn = page_model(&shell, cx, |p| p.market_name_lint()).expect("a name warning");
        assert!(warn.contains("reserved for built-in plugins"), "{warn}");
        fill_field(cx, "marketplace-name-input", "npm");
        assert!(!cx.drawn("marketplace-name-warning"));

        // :148-150: clicking Add sends the POST containing `"npm"`.
        reveal(cx, "marketplace-add-button");
        cx.click("marketplace-add-button");
        cx.wait_until_real("the marketplace POST", LIMIT, |_| {
            !posts.lock().unwrap().is_empty()
        });
        let sent = posts.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].to_string().contains("\"npm\""), "{}", sent[0]);

        close(cx);
    });
}

// ---- cc-parity-2.1.325-plugin-trust-warnings ----------------------------------

#[test]
fn cc_parity_2_1_325_plugin_trust_warnings() {
    own_process("cc_parity_2_1_325_plugin_trust_warnings", || {
        let w = world(test_bins::fake_claude(), &["Claudius"]);
        let t = plugins_routes(&w);
        t.route("**/api/plugins*", |r| {
            if r.method != "GET" {
                return None;
            }
            Some(Reply::json(
                json!({
                    "cwd": "/home/user/acme",
                    "scopes": [
                        empty_scope("user", "~/.claude/settings.json"),
                        empty_scope("project", ".claude/settings.json"),
                        empty_scope("local", ".claude/settings.local.json"),
                    ],
                    "installed": [],
                    "installedError": null,
                    "pluginErrors": [],
                })
                .to_string(),
            ))
        });
        t.route("**/api/plugins/available", |_| {
            Some(Reply::json(
                json!({
                    "plugins": [
                        {
                            "marketplace": "claude-plugins-official",
                            "name": "frontend-design",
                            "displayName": "Frontend Design",
                            "description": "Design and build distinctive, production-grade frontend interfaces.",
                            "category": "development",
                            "installs": 51200,
                        },
                        {
                            "marketplace": "claude-plugins-official",
                            "name": "code-review",
                            "description": "Review the current branch for correctness bugs.",
                            "category": "productivity",
                            "installs": 1830,
                        },
                    ],
                })
                .to_string(),
            ))
        });
        t.route("**/api/sessions", |r| {
            (r.method == "GET").then(|| Reply::json("[]"))
        });

        let mut a = app();
        let (shell, cx) = plugins_page(&mut a, &w, Arc::new(t), "store.json");
        goto(&shell, cx, "/plugins");

        // Test 1 (:106-128): install form and catalog say plugins can run code.
        cx.wait_until_real("install trust warning", LIMIT, |cx| {
            cx.drawn("plugin-install-trust-warning") && cx.drawn("plugin-catalog-trust-note")
        });
        assert!(PLUGIN_INSTALL_TRUST_WARNING.starts_with(
            "Plugins can run code on your computer, with access to your files and shell."
        ));
        assert_eq!(
            PLUGIN_RUNS_CODE_NOTE,
            "Plugins can run code on your computer, with access to your files and shell."
        );
        // :119-123: filling the install form's marketplace source does not stack
        // the add-marketplace note.
        fill_field(cx, "plugin-install-input", "dataviz");
        fill_field(
            cx,
            "plugin-install-marketplace-source",
            "acme/claude-plugins",
        );
        assert!(!cx.drawn("marketplace-trust-note"));

        // Test 2 (:130-154): marketplace add form shows the add-marketplace note
        // once a source is typed.
        cx.wait_until_real("marketplace-source-input", LIMIT, |cx| {
            cx.drawn("marketplace-source-input")
        });
        assert!(!cx.drawn("marketplace-trust-note"));
        fill_field(cx, "marketplace-name-input", "acme-tools");
        fill_field(cx, "marketplace-source-input", "acme/claude-plugins");
        assert!(cx.drawn("marketplace-trust-note"));
        assert_eq!(
            MARKETPLACE_TRUST_NOTE,
            "Plugins from this marketplace can run code on your computer, with access to your files and shell. Only add marketplaces you trust."
        );
        // :143-144: advice, not a lint error — Add stays enabled.
        assert_add_enabled(cx);

        // :146-148: clearing the source hides it, retyping shows it again.
        fill_field(cx, "marketplace-source-input", "");
        assert!(!cx.drawn("marketplace-trust-note"));
        fill_field(cx, "marketplace-source-input", "acme/claude-plugins");
        assert!(cx.drawn("marketplace-trust-note"));

        close(cx);
    });
}

// ---- cc-parity-2.1.336-plugin-option-default ----------------------------------

/// The spec's options (:26-41): one region that is already the default, and
/// a real choice.
fn region_and_tier() -> (Value, Value) {
    (
        json!({
            "name": "region",
            "type": "enum",
            "title": "Region",
            "description": "Where the deploy bot runs. Only one region is available today.",
            "default": "us-east-1",
            "options": ["us-east-1"],
        }),
        json!({
            "name": "tier",
            "type": "enum",
            "title": "Tier",
            "description": "Which plan the bot bills against.",
            "default": "free",
            "options": ["free", "pro"],
        }),
    )
}

#[test]
fn cc_parity_2_1_336_plugin_option_default() {
    own_process("cc_parity_2_1_336_plugin_option_default", || {
        use claudius_plugins::view::option_selector;

        let w = world(test_bins::fake_claude(), &["Claudius"]);
        let t = plugins_routes(&w);
        // `mockPlugins` (:56-114): the listing GET, `{}` for anything else.
        t.route("**/api/plugins*", |r| {
            if r.method != "GET" {
                return Some(Reply::json("{}"));
            }
            let (region, tier) = region_and_tier();
            let mut user = empty_scope("user", "/home/user/.claude/settings.json");
            user["enabledPlugins"] = json!({
                "deploybot@acme": true,
                "hookbot@acme": true,
                "regionbot@acme": true,
            });
            Some(Reply::json(
                json!({
                    "cwd": "/home/user/acme",
                    "scopes": [
                        user,
                        empty_scope("project", "/home/user/acme/.claude/settings.json"),
                        empty_scope("local", "/home/user/acme/.claude/settings.local.json"),
                    ],
                    "installed": [
                        {
                            "name": "deploybot",
                            "source": "deploybot@acme",
                            "path": "/home/user/.claude/plugins/cache/acme/deploybot",
                            "version": "2.0.0",
                            "description": "Deploys the current branch. One region today, more later.",
                            "userConfig": [region.clone(), tier],
                        },
                        {
                            "name": "hookbot",
                            "source": "hookbot@acme",
                            "path": "/home/user/.claude/plugins/cache/acme/hookbot",
                            "version": "1.1.0",
                            "description": "Same options, but its command hooks read them from settings.",
                            "userConfig": [region.clone()],
                            "hasCommandHooks": true,
                        },
                        {
                            "name": "regionbot",
                            "source": "regionbot@acme",
                            "path": "/home/user/.claude/plugins/cache/acme/regionbot",
                            "version": "0.3.0",
                            "description": "Only option is the single region, already the default.",
                            "userConfig": [region],
                        },
                    ],
                    "installedError": null,
                    "pluginErrors": [],
                })
                .to_string(),
            ))
        });
        t.route("**/api/plugins/available", |_| {
            Some(Reply::json(r#"{"plugins":[]}"#))
        });
        t.route("**/api/sessions", |r| {
            (r.method == "GET").then(|| Reply::json("[]"))
        });

        let mut a = app();
        let (shell, cx) = plugins_page(&mut a, &w, Arc::new(t), "store.json");
        goto(&shell, cx, "/plugins");

        // :120-125: the three rows.
        cx.wait_until_real("the deploybot row", LIMIT, |cx| {
            cx.drawn("plugin-row-deploybot@acme")
        });
        assert!(cx.drawn("plugin-row-hookbot@acme"));
        assert!(cx.drawn("plugin-row-regionbot@acme"));

        // :127-129: deploybot offers `tier`, not `region`.
        reveal(cx, "plugin-row-head-deploybot@acme");
        cx.click("plugin-row-head-deploybot@acme");
        assert!(cx.drawn("plugin-options-deploybot@acme"));
        assert!(cx.drawn(&option_selector("deploybot@acme", "tier")));
        assert!(!cx.drawn(&option_selector("deploybot@acme", "region")));
        let rows = page_model(&shell, cx, |p| {
            p.options_form("deploybot@acme")
                .map(|f| f.rows.into_iter().map(|r| r.name).collect::<Vec<_>>())
        });
        assert_eq!(rows.as_deref(), Some(&["tier".to_owned()][..]));

        // :131-133: command hooks can read the saved value, so it stays.
        reveal(cx, "plugin-row-head-hookbot@acme");
        cx.click("plugin-row-head-hookbot@acme");
        assert!(cx.drawn("plugin-options-hookbot@acme"));
        assert!(cx.drawn(&option_selector("hookbot@acme", "region")));

        // :135-138: nothing left to configure, so no Options section at
        // all; the description is still drawn (its text read from the
        // row the view draws it from).
        reveal(cx, "plugin-row-head-regionbot@acme");
        cx.click("plugin-row-head-regionbot@acme");
        assert!(cx.drawn("plugin-details-regionbot@acme"));
        assert!(cx.drawn("plugin-description-regionbot@acme"));
        let description = page_model(&shell, cx, |p| {
            p.rows()
                .into_iter()
                .find(|r| r.id == "regionbot@acme")
                .and_then(|r| r.installed)
                .and_then(|i| i.description)
        });
        assert!(
            description
                .as_deref()
                .is_some_and(|d| d.contains("Only option is the single region")),
            "{description:?}"
        );
        assert!(!cx.drawn("plugin-options-regionbot@acme"));
        assert!(!cx.drawn("plugin-options-scope-regionbot@acme"));
        assert!(!cx.drawn(&option_selector("regionbot@acme", "region")));
        assert!(page_model(&shell, cx, |p| p
            .options_form("regionbot@acme")
            .is_none()));

        close(cx);
    });
}
