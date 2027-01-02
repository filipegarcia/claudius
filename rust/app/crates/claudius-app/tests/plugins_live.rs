//! The Plugins page (U13p) in the shell, over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off): the
//! page finds the workspace's live session and reads `/api/plugins` with
//! it (the CLI's `reload_plugins`), lists the scopes' entries from the
//! settings files on disk (a version list, a configured-but-not-installed
//! plugin, a local file that doesn't load), reads the catalog from a
//! cloned marketplace under `~/.claude/plugins/marketplaces`; "enabled
//! here" writes the active scope's `enabledPlugins` on disk, the broken
//! file's 422 reaches the page and leaves the file alone, Reload asks the
//! CLI again, and Install sends `/plugin install <ref>` into the session.
//! An option edit (U13p1, U13p1a): the fake CLI's `reload_plugins` lists
//! an installed plugin whose `plugin.json` declares `userConfig`, so the
//! page expands its row, draws the options form, edits options through the
//! form (writing the scope's `pluginConfigs` on disk and reading them back),
//! clears and prunes them, and surfaces the broken local file's 422 in the
//! options panel.
//! The Marketplaces section (U13p2): Add and Remove write the scope's
//! `extraKnownMarketplaces` / `blockedMarketplaces` on disk, the route's
//! refusals reach the form, and the broken file is left alone.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::{Role, Toggled, probe};
use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_plugins::page::PluginsPage;
use claudius_plugins::types::Scope;
use claudius_plugins::view::{Field, option_selector};
use claudius_plugins::{PluginsData, TransportPluginsData};
use claudius_transport::CookieJar;
use futures::executor::block_on;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::{wait_for, world_env};

const LIMIT: Duration = Duration::from_secs(30);

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Plugins page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&PluginsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).plugins_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_plugins_page_runs_over_the_in_process_engine() {
    probe::enable();
    // An installed plugin on disk with `userConfig` so the fake CLI's
    // `reload_plugins` returns it and `/api/plugins` enriches it (U13p1a).
    const OPTBOT: &str = "optbot@test-mkt";
    let plugin_dir = tempfile::Builder::new()
        .prefix("claudius-live-plugin-")
        .tempdir()
        .unwrap();
    write(
        &plugin_dir.path().join(".claude-plugin/plugin.json"),
        &json!({
            "name": "optbot",
            "description": "Plugin with user options.",
            "userConfig": {
                "constructor": {
                    "type": "boolean",
                    "title": "constructor",
                    "description": "Boolean option, defaults to true.",
                    "default": true
                },
                "prototype": {
                    "type": "string",
                    "title": "prototype",
                    "description": "String option, defaults to \"abc\".",
                    "default": "abc"
                },
                "count": {
                    "type": "number",
                    "title": "Count",
                    "default": 5
                },
                "mode": {
                    "type": "enum",
                    "title": "Mode",
                    "default": "fast",
                    "options": ["fast", "safe"]
                }
            }
        })
        .to_string(),
    );
    let script = json!({
        "control": {
            "reload_plugins": {
                "commands": [{"name": "clear", "description": "Clear"}],
                "agents": [],
                "plugins": [{
                    "name": "optbot",
                    "source": OPTBOT,
                    "version": "1.0.0",
                    "path": plugin_dir.path().display().to_string(),
                }],
                "mcpServers": [],
                "error_count": 0,
            }
        }
    })
    .to_string();
    let w = world_env(
        test_bins::fake_claude(),
        &["Plugins"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &script)],
    );
    let ws = w.workspaces[0].clone();
    let root = Path::new(&ws.root_path).to_path_buf();
    let home = w.root.path().join("home");
    let project_settings = root.join(".claude").join("settings.json");
    let local_settings = root.join(".claude").join("settings.local.json");
    let user_settings = home.join(".claude").join("settings.json");
    write(
        &project_settings,
        &json!({"model": "opus", "enabledPlugins": {"linter@acme": ["1.0.0"], "x@m": true}})
            .to_string(),
    );
    write(&local_settings, "{");
    write(
        &home.join(".claude/plugins/marketplaces/acme/.claude-plugin/marketplace.json"),
        &json!({"name": "acme", "plugins": [
            {"name": "linter", "description": "Lints before each commit.", "category": "development"},
            {"name": "fmt", "category": "development", "author": {"name": "Acme"}}
        ]})
        .to_string(),
    );

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(3200.)));
    // As main.rs does: the live Plugins data over the engine's transport.
    let plugins = Arc::new(TransportPluginsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let plugins_data: Arc<dyn PluginsData> = plugins.clone();
    shell.update(cx, |s, cx| s.set_plugins_data(plugins_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }

    // A live session in the workspace, its CLI up.
    let sid = block_on(w.data.create_session(&ws.id)).expect("POST /api/sessions");
    shell.update(cx, |s, cx| s.navigate(Route::Plugins, cx));

    // ── the page: the session found, the scopes, the catalog
    let p = wait(cx, &shell, "the live list", |_, p| {
        let p = p?;
        (!p.loading
            && !p.available_loading
            && p.session_id.is_some()
            && w.control_log().contains("reload_plugins"))
        .then(|| p.clone())
    });
    assert_eq!(p.cwd(), ws.root_path);
    // The first live session of the workspace: the shell's own chat may
    // have started one before ours.
    let sessions = w
        .backend
        .handle()
        .block_on(plugins.sessions())
        .unwrap()
        .unwrap();
    let first = sessions
        .iter()
        .find(|s| s.cwd.as_deref() == Some(ws.root_path.as_str()))
        .and_then(|s| s.id.clone());
    assert_eq!(p.session_id, first);
    assert!(
        sessions
            .iter()
            .any(|s| s.id.as_deref() == Some(sid.as_str()))
    );
    assert_eq!(p.error, None);
    assert_eq!(p.installed_error, None);
    let paths: Vec<(Scope, String, Option<String>)> = p
        .scopes
        .iter()
        .map(|s| (s.scope, s.path.clone(), s.parse_error.clone()))
        .collect();
    assert_eq!(paths[0].0, Scope::User);
    assert_eq!(Path::new(&paths[0].1), user_settings);
    assert_eq!(Path::new(&paths[1].1), project_settings);
    assert_eq!(Path::new(&paths[2].1), local_settings);
    assert!(paths[2].2.is_some(), "the local file doesn't load");
    let ids: Vec<String> = p.rows().iter().map(|r| r.id.clone()).collect();
    assert_eq!(ids, ["linter@acme", OPTBOT, "x@m"]);
    assert!(
        cx.debug_bounds(sel(&format!("plugin-row-{OPTBOT}")))
            .is_some()
    );
    assert!(
        cx.debug_bounds(sel(&format!("plugin-version-{OPTBOT}")))
            .is_some()
    );
    assert!(
        cx.debug_bounds(sel(&format!("plugin-not-installed-{OPTBOT}")))
            .is_none()
    );
    let names: Vec<String> = p.available.iter().map(|a| a.install_ref()).collect();
    assert_eq!(names, ["fmt@acme", "linter@acme"]);
    assert!(
        cx.debug_bounds("plugin-catalog-installed-linter@acme")
            .is_some()
    );
    assert!(cx.debug_bounds("plugin-catalog-install-fmt@acme").is_some());
    assert!(
        cx.debug_bounds("plugin-version-list-note-linter@acme")
            .is_some()
    );
    assert!(cx.debug_bounds("plugin-not-installed-x@m").is_some());
    assert!(cx.debug_bounds("plugin-install-no-session").is_none());

    // ── "enabled here" in the user scope: a new file
    click(cx, "plugin-scope-tab-user");
    click(cx, "plugin-toggle-x@m");
    wait_for("x@m on in the user file", LIMIT, || {
        (user_settings.exists()
            && read_json(&user_settings)["enabledPlugins"]["x@m"] == json!(true))
        .then_some(())
    });

    // ── and in the project scope: its file, the rest kept
    click(cx, "plugin-scope-tab-project");
    click(cx, "plugin-toggle-x@m");
    wait_for("x@m off on disk", LIMIT, || {
        (read_json(&project_settings)["enabledPlugins"]
            .get("x@m")
            .is_none())
        .then_some(())
    });
    click(cx, "plugin-toggle-linter@acme");
    wait_for("linter on on disk", LIMIT, || {
        (read_json(&project_settings)["enabledPlugins"]["linter@acme"] == json!(true)).then_some(())
    });
    assert_eq!(
        read_json(&project_settings)["model"],
        "opus",
        "the rest kept"
    );
    wait(cx, &shell, "the re-read", |_, p| {
        let p = p?;
        (p.enabled_here("linter@acme") && p.version_note(&p.rows()[0]).is_none()).then_some(())
    });

    // ── the local file doesn't load: the banner, a refused toggle
    click(cx, "plugin-scope-tab-local");
    assert!(cx.debug_bounds("plugin-settings-invalid").is_some());
    click(cx, "plugin-toggle-x@m");
    let e = wait(cx, &shell, "the 422", |_, p| p?.toggle_error.clone());
    assert!(e.contains("settings.local.json"), "{e}");
    assert!(cx.debug_bounds("plugin-toggle-error").is_some());
    assert_eq!(std::fs::read_to_string(&local_settings).unwrap(), "{");

    // ── Reload asks the CLI again
    let before = w.control_log().matches("reload_plugins").count();
    click(cx, "plugins-reload");
    wait_for("another reload_plugins", LIMIT, || {
        (w.control_log().matches("reload_plugins").count() > before).then_some(())
    });

    // ── Install
    let screen = cx.read(|cx| shell.read(cx).plugins_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.fill(Field::Ref, "fmt@acme", window, cx)));
    settle(cx);
    click(cx, "plugin-install-submit");
    wait(cx, &shell, "the sent line", |_, p| {
        p?.status.as_ref().filter(|s| s.ok).map(|_| ())
    });
    // The server runs the install: it isn't a message to the model (GF1061).
    assert!(!w.stdin_log().contains("/plugin install"));
    assert!(cx.debug_bounds("plugin-install-status-ok").is_some());

    // ── the routes' answers as the page reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(plugins.list("/not/a/workspace", None)),
        Err("HTTP 400".into())
    );
    assert_eq!(rt.block_on(plugins.reload("no-such-session")), Ok(false));
    match rt.block_on(plugins.install("no-such-session", "/plugin install x")) {
        claudius_plugins::data::Reply::Failed(_) => {}
        other => panic!("{other:?}"),
    }

    // ── the options form over the live session (U13p1, U13p1a): expand
    // `optbot@test-mkt`, verify the form rendered from `plugin.json`, edit
    // options through the form, verify persisted `pluginConfigs` and the
    // re-read form, clear/prune them, and verify the broken local file's
    // 422 reaches the options panel.
    use claudius_plugins::data::Reply;
    let cwd = ws.root_path.as_str();
    let ctor = option_selector(OPTBOT, "constructor");
    let proto = option_selector(OPTBOT, "prototype");
    let count = option_selector(OPTBOT, "count");
    let mode = option_selector(OPTBOT, "mode");
    click(cx, "plugin-scope-tab-user");
    cx.update(|window, _| window.activate_window());
    settle(cx);
    // Collapsed: no options form.
    assert!(
        cx.debug_bounds(sel(&format!("plugin-options-{OPTBOT}")))
            .is_none()
    );
    click(cx, &format!("plugin-row-head-{OPTBOT}"));
    for k in [
        format!("plugin-options-{OPTBOT}"),
        format!("plugin-options-scope-{OPTBOT}"),
        ctor.clone(),
        proto.clone(),
        count.clone(),
        mode.clone(),
        format!("plugin-option-label-constructor-{OPTBOT}"),
        format!("plugin-option-description-constructor-{OPTBOT}"),
        format!("plugin-option-label-prototype-{OPTBOT}"),
    ] {
        assert!(cx.debug_bounds(sel(&k)).is_some(), "{k}");
    }
    assert!(
        cx.debug_bounds(sel(&format!("plugin-option-error-{OPTBOT}")))
            .is_none()
    );
    // Unset: the manifest defaults reach the rendered form.
    let node = cx
        .update(|window, _| probe::find(window, &ctor))
        .expect("constructor checkbox node");
    assert_eq!(node.role(), Some(Role::CheckBox));
    assert_eq!(node.toggled(), Some(Toggled::True));
    assert_eq!(
        cx.read(|cx| screen.read(cx).option_text(OPTBOT, "prototype", cx))
            .as_deref(),
        Some("abc")
    );
    assert_eq!(
        cx.read(|cx| screen.read(cx).option_text(OPTBOT, "count", cx))
            .as_deref(),
        Some("5")
    );
    assert_eq!(
        cx.read(|cx| {
            screen
                .read(cx)
                .option_select(OPTBOT, "mode")
                .unwrap()
                .spec()
                .text()
                .to_string()
        }),
        "fast"
    );
    let form = cx.read(|cx| {
        screen
            .read(cx)
            .page()
            .unwrap()
            .options_form(OPTBOT)
            .unwrap()
    });
    assert_eq!(form.scope_tag, "(user)");
    assert_eq!(form.rows.len(), 4);
    assert_eq!(
        form.rows[0].description.as_deref(),
        Some("Boolean option, defaults to true.")
    );
    assert_eq!(form.error, None);

    // Toggle boolean option through the form: writes `pluginConfigs`, keeps
    // the rest of the file, and updates the re-read form.
    click(cx, &ctor);
    wait_for("constructor=false in user settings", LIMIT, || {
        (read_json(&user_settings)["pluginConfigs"]
            == json!({OPTBOT: {"options": {"constructor": false}}}))
        .then_some(())
    });
    assert_eq!(
        read_json(&user_settings)["enabledPlugins"]["x@m"],
        json!(true),
        "the rest kept"
    );
    wait(
        cx,
        &shell,
        "constructor unchecked after re-read",
        |cx, _| {
            let n = cx.update(|window, _| probe::find(window, &ctor))?;
            (n.toggled() == Some(Toggled::False)).then_some(())
        },
    );

    // Edit number option through the form (type + blur).
    click(cx, &count);
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("42");
    settle(cx);
    click(cx, "plugins-installed-heading");
    wait_for("count=42 in user settings", LIMIT, || {
        (read_json(&user_settings)["pluginConfigs"]
            == json!({OPTBOT: {"options": {"constructor": false, "count": 42}}}))
        .then_some(())
    });
    // With the session: the values come with the options they belong to.
    let listing = rt.block_on(plugins.list(cwd, first.as_deref())).unwrap();
    assert_eq!(
        claudius_plugins::options::read_plugin_options(&listing.scopes[0].plugin_configs, OPTBOT),
        json!({"constructor": false, "count": 42})
            .as_object()
            .cloned()
            .unwrap()
    );
    wait(cx, &shell, "count=42 read back in form", |cx, _| {
        (cx.read(|cx| screen.read(cx).option_text(OPTBOT, "count", cx))
            .as_deref()
            == Some("42"))
        .then_some(())
    });

    // Edit enum option through the form, then clear it back to default.
    click(cx, &mode);
    click(cx, &format!("{mode}-option-safe"));
    wait_for("mode=safe in user settings", LIMIT, || {
        (read_json(&user_settings)["pluginConfigs"][OPTBOT]["options"]["mode"] == json!("safe"))
            .then_some(())
    });
    wait(cx, &shell, "mode=safe read back in select", |cx, _| {
        let text = cx.read(|cx| {
            screen
                .read(cx)
                .option_select(OPTBOT, "mode")
                .map(|s| s.spec().text().to_string())
        })?;
        (text == "safe").then_some(())
    });
    click(cx, &mode);
    click(cx, &format!("{mode}-option-"));
    wait_for("mode cleared in user settings", LIMIT, || {
        read_json(&user_settings)["pluginConfigs"][OPTBOT]["options"]
            .get("mode")
            .is_none()
            .then_some(())
    });
    wait(cx, &shell, "mode back to default fast", |cx, _| {
        let text = cx.read(|cx| {
            screen
                .read(cx)
                .option_select(OPTBOT, "mode")
                .map(|s| s.spec().text().to_string())
        })?;
        (text == "fast").then_some(())
    });

    // Clear `count` through the form (empty input + blur) and prune the
    // last option (`constructor`) via the route: `pluginConfigs` leaves the
    // file.
    click(cx, &count);
    cx.simulate_keystrokes("cmd-a backspace");
    settle(cx);
    click(cx, "plugins-installed-heading");
    wait_for("count cleared in user settings", LIMIT, || {
        (read_json(&user_settings)["pluginConfigs"]
            == json!({OPTBOT: {"options": {"constructor": false}}}))
        .then_some(())
    });
    assert_eq!(
        rt.block_on(plugins.set_option(Scope::User, cwd, OPTBOT, "constructor", None)),
        Reply::Ok
    );
    assert!(read_json(&user_settings).get("pluginConfigs").is_none());

    // The local file doesn't load: toggling an option in the form surfaces
    // the 422 in the options panel and leaves the file alone.
    click(cx, "plugin-scope-tab-local");
    assert!(
        cx.debug_bounds(sel(&format!("plugin-option-error-{OPTBOT}")))
            .is_none()
    );
    click(cx, &ctor);
    let e = wait(cx, &shell, "the 422 in the options panel", |_, p| {
        p?.options_form(OPTBOT)?.error
    });
    assert!(e.contains("settings.local.json"), "{e}");
    assert!(e.ends_with("The file was not changed."), "{e}");
    assert!(
        cx.debug_bounds(sel(&format!("plugin-option-error-{OPTBOT}")))
            .is_some()
    );
    assert_eq!(std::fs::read_to_string(&local_settings).unwrap(), "{");
    // Collapse the row so the form closes cleanly before Marketplaces.
    click(cx, &format!("plugin-row-head-{OPTBOT}"));
    assert!(
        cx.debug_bounds(sel(&format!("plugin-options-{OPTBOT}")))
            .is_none()
    );

    // ── the Marketplaces section (U13p2): the add form writes the user
    // scope's `extraKnownMarketplaces` on disk and keeps the rest
    use claudius_plugins::marketplaces::{Op, Policy};
    let fill = |cx: &mut VisualTestContext, field: Field, text: &str| {
        cx.update(|window, cx| screen.update(cx, |s, cx| s.fill(field, text, window, cx)));
        settle(cx);
    };
    click(cx, "plugin-scope-tab-user");
    assert!(cx.debug_bounds("plugin-marketplaces").is_some());
    fill(cx, Field::MarketName, "acme-two");
    fill(cx, Field::MarketRef, " acme/claude-plugins ");
    click(cx, "marketplace-add-button");
    wait_for("the marketplace in the user file", LIMIT, || {
        (read_json(&user_settings)["extraKnownMarketplaces"]
            == json!({"acme-two": {"source": {"source": "github", "repo": "acme/claude-plugins"}}}))
        .then_some(())
    });
    assert_eq!(
        read_json(&user_settings)["enabledPlugins"]["x@m"],
        json!(true),
        "the rest kept"
    );
    // The re-read lists it, and then the fields clear.
    wait(cx, &shell, "the added row", |_, p| {
        let p = p?;
        let extra = p.extra_marketplaces();
        (extra.len() == 1
            && extra[0].name == "acme-two"
            && extra[0].source.kind == "github"
            && extra[0].source.label == "acme/claude-plugins"
            && p.markets()?.name.is_empty()
            && p.markets()?.reference.is_empty())
        .then_some(())
    });
    assert!(cx.debug_bounds("marketplace-extra-0").is_some());
    // The same name again: the route's 400 shows under the form.
    fill(cx, Field::MarketName, "acme-two");
    fill(cx, Field::MarketRef, "acme/other");
    click(cx, "marketplace-add-button");
    let e = wait(cx, &shell, "the duplicate's refusal", |_, p| {
        p?.markets()?.error.clone()
    });
    assert_eq!(
        e,
        "A marketplace named \"acme-two\" already exists \u{2014} remove it first."
    );
    assert!(cx.debug_bounds("marketplace-ref-warning").is_some());
    // The server refuses what the page's lint refuses, in the same words.
    let reserved = Op::AddExtra {
        name: "constructor".into(),
        source: json!({"source": "github", "repo": "someone/repo"}),
    };
    assert_eq!(
        rt.block_on(plugins.marketplace(Scope::User, cwd, &reserved)),
        Reply::Failed(
            claudius_plugins::marketplaces::name_lint(
                "constructor",
                claudius_plugins::marketplaces::Kind::Github,
                "someone/repo"
            )
            .unwrap()
        )
    );
    let wild = Op::AddExtra {
        name: "wild".into(),
        source: json!({"source": "github", "repo": "someone/*"}),
    };
    assert_eq!(
        rt.block_on(plugins.marketplace(Scope::User, cwd, &wild)),
        Reply::Failed("GitHub source needs an owner/repo (no wildcard).".into())
    );
    // Remove: asks confirm(), then the emptied key leaves the file.
    click(cx, "marketplace-remove-0");
    assert!(cx.debug_bounds("plugins-confirm").is_some());
    click(cx, "plugins-confirm-ok");
    wait_for("the marketplace gone from the user file", LIMIT, || {
        read_json(&user_settings)
            .get("extraKnownMarketplaces")
            .is_none()
            .then_some(())
    });
    wait(cx, &shell, "the row gone", |_, p| {
        p?.extra_marketplaces().is_empty().then_some(())
    });

    // ── a policy list: the row at an index, the others kept
    let mut project = read_json(&project_settings);
    project["blockedMarketplaces"] = json!([
        {"source": "github", "repo": "shady/*"},
        {"source": "url", "url": "https://x.example/m.json", "headers": {"Authorization": "Bearer t0p"}}
    ]);
    write(&project_settings, &project.to_string());
    click(cx, "plugin-scope-tab-project");
    click(cx, "plugins-refresh");
    wait(cx, &shell, "the blocked list", |_, p| {
        let blocked = p?.policy_marketplaces(Policy::Blocked);
        (blocked.len() == 2
            && blocked[0].label == "shady/*"
            // The header's name reaches the page; its value doesn't.
            && blocked[1].header_keys == ["Authorization"])
        .then_some(())
    });
    click(cx, "marketplace-policy-remove-blocked-0");
    assert!(cx.debug_bounds("plugins-confirm").is_some());
    click(cx, "plugins-confirm-ok");
    wait_for("the first blocked source gone", LIMIT, || {
        (read_json(&project_settings)["blockedMarketplaces"]
            == json!([{"source": "url", "url": "https://x.example/m.json",
                       "headers": {"Authorization": "Bearer t0p"}}]))
        .then_some(())
    });
    assert_eq!(
        read_json(&project_settings)["model"],
        "opus",
        "the rest kept"
    );

    // ── the local file doesn't load: the add is refused, the file left alone
    click(cx, "plugin-scope-tab-local");
    fill(cx, Field::MarketName, "mine");
    fill(cx, Field::MarketRef, "acme/mine");
    click(cx, "marketplace-add-button");
    let e = wait(cx, &shell, "the 422 under the form", |_, p| {
        p?.markets()?
            .error
            .clone()
            .filter(|e| e.contains("settings.local.json"))
    });
    assert!(e.ends_with("The file was not changed."), "{e}");
    assert_eq!(std::fs::read_to_string(&local_settings).unwrap(), "{");
    w.shutdown();
    drop(plugin_dir);
}
