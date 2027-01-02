//! The Plugins page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount (the session lookup, then the list with
//! the session), the header, the scope tabs, the load errors, the
//! installed rows and their badges and version-list note, a toggle and a
//! refused one, Reload, the install form (the ref lint, the sent line, the
//! cleared fields, the timed re-reads), the catalog (search, chips,
//! "Sending…", installed), the details, the settings-invalid banner, the
//! empty / loading / error states, the links, and an unmount. The options
//! form (U13p1): the two specs (`plugin-option-constructor`, test 3 of
//! `plugin-settings-invalid`), the enum select, the fields' blur, a
//! sensitive option, and the demo's form. The Marketplaces section
//! (U13p2): the four specs' marketplace tests, the lists and their Remove,
//! the three error lines, the kind select and Enter, the legacy line, and
//! the fields clearing after the re-read.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Role, Toggled};
use claudius_gpui_theme::ThemeName;
use claudius_plugins::PluginsData;
use claudius_plugins::data::Reply;
use claudius_plugins::fixture::{
    Call, DEMO_CWD, DEMO_SESSION, FixturePluginsData, Gate, extra_view, installed,
    legacy_extra_view,
};
use claudius_plugins::marketplaces::{Kind, Op, Policy};
use claudius_plugins::options::Control;
use claudius_plugins::page::{Out, PluginsPage};
use claudius_plugins::types::{self, InstalledPlugin, Scope, SessionRow};
use claudius_plugins::view::{
    Field, MARKET_KIND_SELECT, PluginsEvent, PluginsScreen, option_selector,
};
use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const FRONTEND: &str = "frontend-design@claude-plugins-official";
const COMMIT: &str = "commit-commands@claude-plugins-official";
const LINTER: &str = "linter@acme-tools";
const SECURITY: &str = "security-review@acme-tools";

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
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &PluginsEvent, _| {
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

    fn text(&mut self, field: Field) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).text(field, cx))
    }

    fn sync(&mut self, cwd: Option<&str>) {
        let screen = self.screen.clone();
        let cwd = cwd.map(str::to_owned);
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(cwd, ThemeName::Dark, cx));
        });
        self.settle();
    }

    fn lists(&self) -> Vec<Option<String>> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::List { session_id, .. } => Some(session_id),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn mounting_finds_the_session_and_reads_the_list_with_it() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Sessions,
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: None
            },
            Call::Available,
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
        ]
    );
    ui.page(|p| {
        assert_eq!(p.session_id.as_deref(), Some(DEMO_SESSION));
        assert!(!p.loading && !p.available_loading);
        assert_eq!(p.rows().len(), 5);
        assert_eq!(p.catalog_count(), "8 of 8");
    });
    for k in [
        "plugins-header",
        "plugins-count",
        "plugins-refresh",
        "plugins-reload",
        "plugin-scope-tab-user",
        "plugin-scope-tab-project",
        "plugin-scope-tab-local",
        "plugin-scope-path",
        "plugin-install",
        "plugin-install-trust-warning",
        "plugin-catalog",
        "plugin-catalog-trust-note",
        "plugin-load-errors",
        "plugin-load-error-0",
        "plugin-load-error-1",
        "plugins-installed-heading",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    for k in [
        "plugins-loading",
        "plugins-error",
        "plugins-installed-error",
        "plugin-settings-invalid",
        "plugin-install-no-session",
        "plugin-ref-warning",
        "plugin-install-settings-invalid",
        "plugin-toggle-error",
        "plugins-installed-empty",
        "plugin-catalog-empty",
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
}

#[test]
fn the_tabs_count_true_entries_and_the_rows_show_their_badges() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.page(|p| {
        let counts: Vec<usize> = Scope::ALL
            .iter()
            .map(|s| p.scope_view(*s).unwrap().on_count())
            .collect();
        // The user's version list and `false` don't count.
        assert_eq!(counts, [1, 2, 0]);
    });
    for k in [
        format!("plugin-row-{FRONTEND}"),
        format!("plugin-version-{FRONTEND}"),
        format!("plugin-row-source-{FRONTEND}"),
        format!("plugin-scope-badge-{FRONTEND}-user"),
        format!("plugin-scope-badge-{COMMIT}-project"),
        format!("plugin-version-{COMMIT}"),
        format!("plugin-version-list-note-{LINTER}"),
        format!("plugin-version-list-fix-{LINTER}"),
        format!("plugin-not-installed-{SECURITY}"),
        format!("plugin-scope-badge-{SECURITY}-project"),
        "plugin-row-scratch-tools".into(),
    ] {
        assert!(ui.drawn(&k), "{k}");
    }
    // No version on linter, no source line on the source-less plugin, no
    // "not installed" on the version-list row.
    assert!(!ui.drawn(&format!("plugin-version-{LINTER}")));
    assert!(!ui.drawn("plugin-row-source-scratch-tools"));
    assert!(!ui.drawn(&format!("plugin-not-installed-{LINTER}")));
    ui.page(|p| {
        let rows = p.rows();
        let linter = rows.iter().find(|r| r.id == LINTER).unwrap();
        assert_eq!(
            p.version_note(linter).unwrap().fix_text(),
            "Tick \u{201c}enabled here\u{201d} to set it to true."
        );
        assert!(p.enabled_here(FRONTEND));
        assert!(!p.enabled_here(LINTER));
    });

    // The Project tab: the fix moves to the User tab.
    ui.click("plugin-scope-tab-project");
    ui.page(|p| {
        assert_eq!(p.scope, Scope::Project);
        assert_eq!(
            p.active().unwrap().path,
            format!("{DEMO_CWD}/.claude/settings.json")
        );
        let rows = p.rows();
        let linter = rows.iter().find(|r| r.id == LINTER).unwrap();
        assert_eq!(
            p.version_note(linter).unwrap().fix_text(),
            "Open the User tab and tick \u{201c}enabled here\u{201d} to set it to true."
        );
        assert!(p.enabled_here(COMMIT));
        assert!(!p.enabled_here(FRONTEND));
    });
}

#[test]
fn enabled_here_toggles_the_active_scope_and_rereads() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.data.clear_calls();
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Toggle {
                scope: Scope::User,
                cwd: DEMO_CWD.into(),
                plugin_id: FRONTEND.into(),
                enabled: false
            },
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
        ]
    );
    ui.page(|p| assert!(!p.enabled_here(FRONTEND)));
    assert!(!ui.drawn(&format!("plugin-scope-badge-{FRONTEND}-user")));
    // The version list: ticking sets it to true, and the note goes.
    ui.click(&format!("plugin-toggle-{LINTER}"));
    ui.page(|p| assert!(p.enabled_here(LINTER)));
    assert!(!ui.drawn(&format!("plugin-version-list-note-{LINTER}")));
    assert!(ui.drawn(&format!("plugin-scope-badge-{LINTER}-user")));
}

#[test]
fn a_refused_toggle_shows_the_error_until_the_scope_changes() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_toggle_reply(Some(Reply::Failed(
        "/Users/demo/.claude/settings.json doesn't load. The file was not changed.".into(),
    )));
    let mut ui = open(&mut app, data);
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    assert!(ui.drawn("plugin-toggle-error"));
    ui.page(|p| {
        assert_eq!(
            p.toggle_error.as_deref(),
            Some("/Users/demo/.claude/settings.json doesn't load. The file was not changed.")
        );
        assert!(p.enabled_here(FRONTEND), "the box snaps back");
    });
    ui.click("plugin-scope-tab-local");
    assert!(!ui.drawn("plugin-toggle-error"));
}

#[test]
fn a_settings_file_that_doesnt_load_shows_the_banner_and_the_install_line() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.edit_scope(Scope::User, |s| {
        s.enabled_plugins.clear();
        s.parse_error = Some("Unexpected end of JSON input".into());
    });
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugin-settings-invalid"));
    assert!(ui.drawn("plugin-scope-broken-user"));
    assert!(ui.drawn("plugin-install-settings-invalid"));
    assert!(!ui.drawn("plugin-scope-broken-project"));
    // Another tab: no banner, but installs still go to the user file.
    ui.click("plugin-scope-tab-project");
    assert!(!ui.drawn("plugin-settings-invalid"));
    assert!(ui.drawn("plugin-install-settings-invalid"));
}

#[test]
fn reload_sends_the_session_and_rereads() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.data.clear_calls();
    ui.click("plugins-reload");
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Reload {
                session_id: DEMO_SESSION.into()
            },
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
        ]
    );
    // A failed reload doesn't re-read.
    ui.data.set_reload_ok(false);
    ui.data.clear_calls();
    ui.click("plugins-reload");
    assert_eq!(
        ui.data.calls(),
        vec![Call::Reload {
            session_id: DEMO_SESSION.into()
        }]
    );
    // Refresh re-reads.
    ui.data.clear_calls();
    ui.click("plugins-refresh");
    assert_eq!(ui.lists(), [Some(DEMO_SESSION.to_owned())]);
    ui.data.clear_calls();
    ui.click("plugin-install-refresh");
    assert_eq!(ui.lists(), [Some(DEMO_SESSION.to_owned())]);
    ui.data.clear_calls();
    ui.click("plugin-catalog-refresh");
    assert_eq!(ui.data.calls(), [Call::Available]);
}

#[test]
fn without_a_session_reload_and_install_are_off() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_sessions(Some(vec![]));
    let mut ui = open(&mut app, data);
    // One read, no session: no installed plugins, no load errors.
    assert_eq!(ui.lists(), [None]);
    assert!(ui.drawn("plugin-install-no-session"));
    assert!(!ui.drawn("plugin-load-errors"));
    ui.page(|p| {
        assert_eq!(
            p.installed_heading(),
            "Installed plugins (open a session for live data)"
        );
        // The configured ones still list.
        assert_eq!(p.rows().len(), 4);
    });
    // Nothing is installed: "configured but not installed" on the ones a
    // scope enables, not on the version-list-only one.
    assert!(ui.drawn(&format!("plugin-not-installed-{FRONTEND}")));
    assert!(ui.drawn(&format!("plugin-not-installed-{SECURITY}")));
    assert!(!ui.drawn(&format!("plugin-not-installed-{LINTER}")));
    ui.data.clear_calls();
    ui.click("plugins-reload");
    ui.fill(Field::Ref, "dataviz");
    ui.click("plugin-install-submit");
    ui.click("plugin-catalog-install-dataviz@claude-plugins-official");
    assert!(ui.data.calls().is_empty());
}

#[test]
fn the_install_form_sends_shows_the_line_clears_and_rereads_later() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.fill(Field::Ref, "dataviz");
    ui.fill(Field::Source, "acme/claude-plugins");
    assert!(!ui.drawn("plugin-ref-warning"));
    assert_eq!(
        ui.text(Field::Source).as_deref(),
        Some("acme/claude-plugins")
    );
    ui.data.clear_calls();
    ui.click("plugin-install-submit");
    assert_eq!(
        ui.data.calls(),
        vec![Call::Install {
            session_id: DEMO_SESSION.into(),
            text: "/plugin install dataviz --marketplace acme/claude-plugins".into()
        }]
    );
    assert!(ui.drawn("plugin-install-status-ok"));
    ui.page(|p| {
        assert_eq!(
            p.status.as_ref().unwrap().msg,
            types::sent_message("dataviz --marketplace acme/claude-plugins")
        );
        assert_eq!(p.draft, "");
        assert_eq!(p.marketplace_source, "");
    });
    // The fields on screen are emptied too.
    assert_eq!(ui.text(Field::Ref).as_deref(), Some(""));
    assert_eq!(ui.text(Field::Source).as_deref(), Some(""));
    // The re-reads at 2, 5 and 10 s.
    ui.cx.executor().advance_clock(Duration::from_millis(1999));
    ui.settle();
    assert!(ui.lists().is_empty());
    ui.cx.executor().advance_clock(Duration::from_millis(1));
    ui.settle();
    assert_eq!(ui.lists().len(), 1);
    ui.cx.executor().advance_clock(Duration::from_millis(3000));
    ui.settle();
    assert_eq!(ui.lists().len(), 2);
    ui.cx.executor().advance_clock(Duration::from_millis(5000));
    ui.settle();
    assert_eq!(ui.lists().len(), 3);
    ui.cx
        .executor()
        .advance_clock(Duration::from_millis(60_000));
    ui.settle();
    assert_eq!(ui.lists().len(), 3);
}

#[test]
fn a_bad_ref_warns_and_still_sends_and_a_refusal_shows_its_error() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_install_reply(Some(Reply::Failed("session not found".into())));
    let mut ui = open(&mut app, data);
    ui.fill(Field::Ref, "my plugin");
    assert!(ui.drawn("plugin-ref-warning"));
    ui.data.clear_calls();
    ui.click("plugin-install-submit");
    assert_eq!(
        ui.data.calls(),
        vec![Call::Install {
            session_id: DEMO_SESSION.into(),
            text: "/plugin install my plugin".into()
        }]
    );
    assert!(ui.drawn("plugin-install-status-error"));
    ui.page(|p| assert_eq!(p.draft, "my plugin"));
    // No timed re-reads after a refusal.
    ui.cx.executor().advance_clock(Duration::from_secs(30));
    ui.settle();
    assert!(ui.lists().is_empty());
}

#[test]
fn the_install_button_says_sending_until_the_answer() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.hold(Gate::Install);
    let mut ui = open(&mut app, data);
    ui.fill(Field::Ref, "dataviz@claude-plugins-official");
    ui.click("plugin-install-submit");
    ui.page(|p| {
        assert!(p.submitting);
        assert!(!p.can_install());
    });
    ui.data.release(Gate::Install);
    ui.settle();
    ui.page(|p| assert!(!p.submitting));
}

#[test]
fn the_catalog_searches_filters_by_chip_and_installs_a_row() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.hold(Gate::Install);
    let mut ui = open(&mut app, data);
    // Installed refs show the badge, the rest an Install.
    assert!(ui.drawn(&format!("plugin-catalog-installed-{FRONTEND}")));
    assert!(ui.drawn(&format!("plugin-catalog-installed-{LINTER}")));
    assert!(ui.drawn("plugin-catalog-install-dataviz@claude-plugins-official"));
    assert!(ui.drawn(&format!("plugin-catalog-installs-{FRONTEND}")));
    assert!(!ui.drawn("plugin-catalog-installs-dataviz@claude-plugins-official"));
    for c in ["all", "design", "development", "productivity", "security"] {
        assert!(ui.drawn(&format!("plugin-category-{c}")), "{c}");
    }

    ui.click("plugin-category-development");
    ui.page(|p| assert_eq!(p.catalog_count(), "3 of 8"));
    assert!(!ui.drawn("plugin-catalog-row-dataviz@claude-plugins-official"));
    ui.fill(Field::Search, "REVIEW");
    ui.page(|p| {
        let names: Vec<String> = p.filtered().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["pr-review-toolkit"]);
    });
    ui.click("plugin-category-development");
    ui.page(|p| {
        assert_eq!(p.category, None);
        assert_eq!(p.catalog_count(), "3 of 8");
    });
    ui.fill(Field::Search, "");
    ui.click("plugin-category-all");

    ui.data.clear_calls();
    ui.click("plugin-catalog-install-dataviz@claude-plugins-official");
    assert_eq!(
        ui.data.calls(),
        vec![Call::Install {
            session_id: DEMO_SESSION.into(),
            text: "/plugin install dataviz@claude-plugins-official".into()
        }]
    );
    ui.page(|p| {
        assert_eq!(
            p.installing.as_deref(),
            Some("dataviz@claude-plugins-official")
        )
    });
    ui.data.release(Gate::Install);
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.installing, None);
        assert_eq!(p.status, None, "the catalog doesn't write the form's line");
    });
}

#[test]
fn a_rows_header_opens_its_details() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    assert!(!ui.drawn(&format!("plugin-details-{FRONTEND}")));
    ui.click(&format!("plugin-row-head-{FRONTEND}"));
    assert!(ui.drawn(&format!("plugin-details-{FRONTEND}")));
    assert!(ui.drawn(&format!("plugin-description-{FRONTEND}")));
    assert!(ui.drawn(&format!("plugin-path-{FRONTEND}")));
    // A configured-only row has no path.
    ui.click(&format!("plugin-row-head-{SECURITY}"));
    assert!(ui.drawn(&format!("plugin-details-{SECURITY}")));
    assert!(!ui.drawn(&format!("plugin-path-{SECURITY}")));
    ui.click(&format!("plugin-row-head-{FRONTEND}"));
    assert!(!ui.drawn(&format!("plugin-details-{FRONTEND}")));
    // The toggle doesn't open the row.
    ui.click(&format!("plugin-toggle-{COMMIT}"));
    assert!(!ui.drawn(&format!("plugin-details-{COMMIT}")));
}

#[test]
fn the_load_errors_show_the_managed_lock() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    assert!(ui.drawn("plugin-load-errors-heading"));
    assert!(ui.drawn("plugin-load-error-type-0"));
    assert!(!ui.drawn("plugin-load-error-path-0"));
    assert!(!ui.drawn("plugin-load-error-managed-lock-0"));
    assert!(ui.drawn("plugin-load-error-path-1"));
    assert!(ui.drawn("plugin-load-error-managed-lock-1"));
    ui.page(|p| {
        assert_eq!(
            types::load_errors_heading(p.plugin_errors.len()),
            "Plugin load errors (2)"
        )
    });
}

#[test]
fn the_empty_page_says_so() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::empty());
    assert!(ui.drawn("plugins-installed-empty"));
    assert!(ui.drawn("plugin-catalog-empty"));
    assert!(!ui.drawn("plugin-catalog-trust-note"));
    assert!(!ui.drawn("plugin-load-errors"));
    ui.page(|p| assert_eq!(p.catalog_count(), "0 of 0"));
}

#[test]
fn loading_and_error_states() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.hold(Gate::List);
    data.hold(Gate::Available);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugins-loading"));
    assert!(!ui.drawn("plugin-catalog-empty"), "not while loading");
    ui.page(|p| assert_eq!(p.catalog_count(), "loading\u{2026}"));
    ui.data.release(Gate::List);
    ui.data.release(Gate::Available);
    ui.settle();
    assert!(!ui.drawn("plugins-loading"));

    ui.data.fail_list(Some("HTTP 400"));
    ui.data
        .set_installed_error(Some("reload_plugins timed out"));
    ui.click("plugins-refresh");
    assert!(ui.drawn("plugins-error"));
    ui.page(|p| assert_eq!(p.error.as_deref(), Some("HTTP 400")));
    ui.data.fail_list(None);
    ui.click("plugins-refresh");
    assert!(!ui.drawn("plugins-error"));
    assert!(ui.drawn("plugins-installed-error"));
}

#[test]
fn the_catalog_error_shows_the_error_alert() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.fail_available(Some("EACCES: permission denied"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugins-available-error"));
    assert!(!ui.drawn("plugin-catalog-empty"));
    ui.page(|p| assert_eq!(p.catalog_count(), "couldn't load"));
}

#[test]
fn the_links_go_to_the_host() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.click("plugins-chat-link");
    ui.click(&format!("plugin-catalog-homepage-{FRONTEND}"));
    assert_eq!(
        *ui.events.lock().unwrap(),
        vec![
            PluginsEvent::Navigate("/".into()),
            PluginsEvent::External("https://github.com/anthropics/claude-plugins-official".into()),
        ]
    );
}

#[test]
fn what_can_i_install_opens_its_hints() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    assert!(!ui.drawn("plugin-install-help-body"));
    ui.click("plugin-install-help");
    assert!(ui.drawn("plugin-install-help-body"));
    ui.click("plugin-install-help");
    assert!(!ui.drawn("plugin-install-help-body"));
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_reads_again() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.click("plugin-scope-tab-local");
    ui.sync(None);
    assert!(!ui.drawn("plugins-header"));
    ui.data.clear_calls();
    ui.sync(Some(DEMO_CWD));
    assert_eq!(ui.data.calls().first(), Some(&Call::Sessions));
    ui.page(|p| assert_eq!(p.scope, Scope::User, "a fresh mount"));
    // The same cwd again changes nothing.
    ui.data.clear_calls();
    ui.sync(Some(DEMO_CWD));
    assert!(ui.data.calls().is_empty());
    // Another root keeps the page (U21p6i4), and finds its own session.
    ui.click("plugin-scope-tab-local");
    ui.sync(Some("/Users/demo/src/docs-site"));
    ui.page(|p| assert_eq!(p.scope, Scope::Local));
    ui.page(|p| {
        assert_eq!(p.cwd(), "/Users/demo/src/docs-site");
        assert_eq!(p.session_id.as_deref(), Some("0f9e8d7c-other"));
    });
}

// U21p6i4: `/plugins` is keyed by the route alone (the TS never loads it
// anew for another workspace); a new root keeps it and runs its `[cwd]`
// effects again.

/// The demo workspace's root after another client moved it.
const MOVED_CWD: &str = "/Users/demo/projects/claudius";
/// A live session on the moved root.
const MOVED_SESSION: &str = "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f";

/// A new root under the page (the active workspace's `rootPath` moved, or
/// another workspace became the active one) keeps it, as the TS's stays
/// mounted: every `select` leaves `/plugins` (WorkspaceSwitcher.tsx:250,
/// :269, :443, :688; StatusLine.tsx:792; PeerMessageHeader.tsx:81).
#[test]
fn a_new_root_keeps_the_page() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_toggle_reply(Some(Reply::Failed("refused".into())));
    let mut ui = open(&mut app, data.clone());
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    assert!(ui.drawn("plugin-toggle-error"));
    ui.click("plugin-scope-tab-project");
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    assert!(ui.drawn("plugin-toggle-error"));
    ui.fill(Field::Search, "dataviz");
    let mut sessions = vec![SessionRow {
        id: Some(MOVED_SESSION.into()),
        cwd: Some(MOVED_CWD.into()),
    }];
    sessions.push(SessionRow {
        id: Some(DEMO_SESSION.into()),
        cwd: Some(DEMO_CWD.into()),
    });
    data.set_sessions(Some(sessions));
    data.clear_calls();

    ui.sync(Some(MOVED_CWD));
    // The `[cwd]` effects: the lookup, the list with the session it has,
    // then with the one the lookup found. No catalog read.
    assert_eq!(
        data.calls(),
        vec![
            Call::Sessions,
            Call::List {
                cwd: MOVED_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
            Call::List {
                cwd: MOVED_CWD.into(),
                session_id: Some(MOVED_SESSION.into())
            },
        ]
    );
    ui.page(|p| {
        assert_eq!(p.cwd(), MOVED_CWD);
        assert_eq!(p.session_id.as_deref(), Some(MOVED_SESSION));
        assert_eq!(p.scope, Scope::Project);
        assert_eq!(p.query, "dataviz");
        assert_eq!(p.toggle_error, None, "toggleErrorCtx sees another cwd");
    });
    assert!(!ui.drawn("plugin-toggle-error"));
    assert_eq!(ui.text(Field::Search).as_deref(), Some("dataviz"));
    // The same root again does nothing.
    data.clear_calls();
    ui.sync(Some(MOVED_CWD));
    assert!(data.calls().is_empty());
}

#[test]
fn a_lookup_and_a_list_for_a_root_the_page_left_are_dropped() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    // A lookup in flight when the root moves: it would find this session
    // for the new root.
    data.set_sessions(Some(vec![SessionRow {
        id: Some("stale-session".into()),
        cwd: Some(MOVED_CWD.into()),
    }]));
    data.hold(Gate::Sessions);
    let mut ui = open(&mut app, data.clone());
    data.set_sessions(Some(vec![SessionRow {
        id: Some(MOVED_SESSION.into()),
        cwd: Some(MOVED_CWD.into()),
    }]));
    ui.sync(Some(MOVED_CWD));
    data.release(Gate::Sessions);
    ui.settle();
    ui.page(|p| assert_eq!(p.session_id.as_deref(), Some(MOVED_SESSION)));
    assert!(!ui.lists().contains(&Some("stale-session".into())));

    // A list read over the old root landing last.
    data.hold(Gate::List);
    ui.click("plugins-refresh");
    ui.sync(Some(DEMO_CWD));
    let held = ui.lists().len();
    data.release_newest(Gate::List);
    ui.settle();
    data.release_newest(Gate::List);
    ui.settle();
    let rows = ui.page(|p| p.rows().len());
    data.fail_list(Some("HTTP 500"));
    data.release(Gate::List);
    ui.settle();
    assert_eq!(ui.lists().len(), held, "nothing read again");
    ui.page(|p| {
        assert_eq!(p.cwd(), DEMO_CWD);
        assert_eq!(p.error, None, "the old root's answer");
        assert!(!p.loading);
        assert_eq!(p.rows().len(), rows);
    });
}

#[test]
fn enter_in_the_install_fields_submits_and_in_the_search_doesnt() {
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.fill(Field::Search, "dataviz");
    ui.fill(Field::Ref, "dataviz@claude-plugins-official");
    ui.data.clear_calls();
    ui.click("plugin-catalog-search");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert!(ui.data.calls().is_empty(), "the search isn't the form");
    ui.click("plugin-install-marketplace-source");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.data.calls(),
        vec![Call::Install {
            session_id: DEMO_SESSION.into(),
            text: "/plugin install dataviz@claude-plugins-official".into()
        }]
    );
    // An empty ref: Enter does nothing (the button is disabled).
    ui.data.clear_calls();
    ui.click("plugin-install-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert!(ui.data.calls().is_empty());
}

// ---- the options form (U13p1) ---------------------------------------------------------

const OPTBOT: &str = "optbot@test-mkt";
const BLOCKED: &str = "/Users/demo/src/claudius/.claude/settings.json doesn't load (Expected double-quoted property name in JSON at position 87 (line 5 column 1)) \u{2014} fix it before Claudius can change plugins there. The file was not changed.";

/// A live session whose `optbot` declares these options, on in the user
/// scope (the specs' mocked backend).
fn optbot(user_config: Value) -> FixturePluginsData {
    let f = FixturePluginsData::empty();
    f.set_sessions(Some(vec![SessionRow {
        id: Some(DEMO_SESSION.into()),
        cwd: Some(DEMO_CWD.into()),
    }]));
    f.set_installed(vec![InstalledPlugin {
        version: Some("1.0.0".into()),
        description: Some(
            "Declares options whose names collide with Object.prototype keys.".into(),
        ),
        user_config: user_config.as_array().cloned().unwrap(),
        ..installed("optbot", "test-mkt")
    }]);
    f.edit_scope(Scope::User, |s| {
        s.enabled_plugins.insert(OPTBOT.into(), Value::Bool(true));
    });
    f
}

fn set_option(scope: Scope, name: &str, value: Option<Value>) -> Call {
    Call::SetOption {
        scope,
        cwd: DEMO_CWD.into(),
        plugin_id: OPTBOT.into(),
        name: name.into(),
        value,
    }
}

impl Ui {
    /// An active window, as the app's: focus and blur reach the fields.
    fn activate(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.settle();
    }

    /// The option edits sent so far.
    fn edits(&self) -> Vec<Call> {
        self.data
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::SetOption { .. }))
            .collect()
    }

    /// The accessibility node of a drawn control.
    fn node(&mut self, id: &str) -> Option<Snapshot> {
        self.cx.update(|window, _| probe::find(window, id))
    }

    fn option_text(&mut self, name: &str) -> Option<String> {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| screen.read(cx).option_text(OPTBOT, name, cx))
    }

    /// Clicks into a field and types over what it holds.
    fn type_into(&mut self, selector: &str, text: &str) {
        self.click(selector);
        self.cx.simulate_keystrokes("cmd-a backspace");
        if !text.is_empty() {
            self.cx.simulate_input(text);
        }
        self.settle();
    }

    /// Runs `f` on the page, as a click's handler would.
    fn act(&mut self, f: impl FnOnce(&mut PluginsPage) -> Vec<Out>) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.act(f, cx)));
        self.settle();
    }

    /// The centre of a drawn element.
    fn at(&mut self, selector: &str) -> gpui::Point<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center()
    }

    /// The select's trigger text and whether its list is open.
    fn select(&mut self, name: &str) -> (String, bool) {
        let screen = self.screen.clone();
        self.cx.read(|cx| {
            let s = screen
                .read(cx)
                .option_select(OPTBOT, name)
                .expect("a select");
            (s.spec().text().to_string(), s.spec().open)
        })
    }
}

// cc-parity-2.1.295-plugin-option-constructor.spec.ts.
#[test]
fn options_named_constructor_and_prototype_read_their_defaults_and_save_edits() {
    probe::enable();
    let mut app = app();
    let mut ui = open(
        &mut app,
        optbot(json!([
            {"name": "constructor", "type": "boolean", "title": "constructor",
             "description": "Boolean option, defaults to true.", "default": true},
            {"name": "prototype", "type": "string", "title": "prototype",
             "description": "String option, defaults to \"abc\".", "default": "abc"}
        ])),
    );
    let ctor = option_selector(OPTBOT, "constructor");
    let proto = option_selector(OPTBOT, "prototype");
    // The TS's `plugin-option-<name>`, then the row's id.
    assert_eq!(ctor, "plugin-option-constructor-optbot@test-mkt");
    // A closed row has no form.
    assert!(!ui.drawn(&format!("plugin-options-{OPTBOT}")));
    assert!(!ui.drawn(&ctor));
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    for k in [
        format!("plugin-options-{OPTBOT}"),
        format!("plugin-options-scope-{OPTBOT}"),
        ctor.clone(),
        proto.clone(),
        format!("plugin-option-label-constructor-{OPTBOT}"),
        format!("plugin-option-description-constructor-{OPTBOT}"),
        format!("plugin-option-label-prototype-{OPTBOT}"),
    ] {
        assert!(ui.drawn(&k), "{k}");
    }
    assert!(!ui.drawn(&format!("plugin-option-error-{OPTBOT}")));
    // Unset: the manifest defaults.
    let node = ui.node(&ctor).expect("the checkbox's node");
    assert_eq!(node.role(), Some(Role::CheckBox));
    assert_eq!(node.name(), Some("constructor"));
    assert_eq!(node.toggled(), Some(Toggled::True));
    assert!(node.focusable() && node.clickable());
    assert_eq!(ui.option_text("prototype").as_deref(), Some("abc"));
    ui.page(|p| {
        let form = p.options_form(OPTBOT).unwrap();
        assert_eq!(form.scope_tag, "(user)");
        assert_eq!(form.rows[0].label, "constructor");
        assert_eq!(
            form.rows[0].description.as_deref(),
            Some("Boolean option, defaults to true.")
        );
    });

    // Unchecking it posts `false`, and the re-read form reads it back.
    ui.data.clear_calls();
    ui.click(&ctor);
    assert_eq!(
        ui.data.calls(),
        vec![
            set_option(Scope::User, "constructor", Some(json!(false))),
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
        ]
    );
    assert_eq!(
        ui.data.scopes()[0].plugin_configs,
        json!({ OPTBOT: {"options": {"constructor": false}} })
    );
    assert_eq!(ui.node(&ctor).unwrap().toggled(), Some(Toggled::False));
    assert!(!ui.drawn(&format!("plugin-option-error-{OPTBOT}")));

    // And back.
    ui.click(&ctor);
    assert_eq!(
        ui.edits(),
        vec![
            set_option(Scope::User, "constructor", Some(json!(false))),
            set_option(Scope::User, "constructor", Some(json!(true))),
        ]
    );
    assert_eq!(ui.node(&ctor).unwrap().toggled(), Some(Toggled::True));
    // The untouched field kept its default all along.
    assert_eq!(ui.option_text("prototype").as_deref(), Some("abc"));
    // Closing the row takes the form away.
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    assert!(!ui.drawn(&ctor));
    assert_eq!(ui.option_text("prototype"), None);
}

// cc-parity-2.1.295-plugin-settings-invalid.spec.ts, test 3.
#[test]
fn a_refused_option_write_shows_in_the_options_panel() {
    probe::enable();
    let mut app = app();
    let data = optbot(json!([
        {"name": "verbose", "type": "boolean", "title": "verbose", "default": false}
    ]));
    data.edit_scope(Scope::User, |s| s.enabled_plugins.clear());
    data.edit_scope(Scope::Project, |s| {
        s.parse_error = Some(
            "Expected double-quoted property name in JSON at position 87 (line 5 column 1)".into(),
        );
    });
    data.set_option_reply(Some(Reply::Failed(BLOCKED.into())));
    let mut ui = open(&mut app, data);
    ui.click("plugin-scope-tab-project");
    assert!(ui.drawn("plugin-settings-invalid"));
    assert!(
        types::settings_invalid_body("x").contains("changing plugin options"),
        "the banner names option edits"
    );
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    let opt = option_selector(OPTBOT, "verbose");
    assert!(ui.drawn(&opt));
    assert_eq!(ui.node(&opt).unwrap().toggled(), Some(Toggled::False));
    ui.data.clear_calls();
    ui.click(&opt);

    let err = format!("plugin-option-error-{OPTBOT}");
    assert!(ui.drawn(&err));
    let shown = ui.page(|p| p.options_form(OPTBOT).unwrap().error.unwrap());
    assert_eq!(shown, BLOCKED);
    assert!(shown.contains("The file was not changed."));
    // Not checked, one POST, and no re-read after a refusal.
    assert_eq!(ui.node(&opt).unwrap().toggled(), Some(Toggled::False));
    assert_eq!(
        ui.data.calls(),
        vec![set_option(Scope::Project, "verbose", Some(json!(true)))]
    );
    // It is the form's error, not the list's.
    assert!(!ui.drawn("plugin-toggle-error"));

    // The form is remounted per scope: the error doesn't follow to the
    // User tab, nor come back with the Project tab.
    ui.click("plugin-scope-tab-user");
    assert!(ui.drawn(&opt));
    assert!(!ui.drawn(&err));
    ui.click("plugin-scope-tab-project");
    assert!(!ui.drawn(&err));
}

fn all_kinds() -> Value {
    json!([
        {"name": "mode", "type": "enum", "title": "Mode", "default": "fast", "options": ["fast", "safe"]},
        {"name": "count", "type": "number", "title": "Count", "default": 5},
        {"name": "label", "type": "string", "description": "A label."},
        {"name": "token", "type": "string", "title": "API token", "default": "hunter2", "sensitive": true}
    ])
}

#[test]
fn the_enum_select_shows_the_value_and_a_pick_saves_it() {
    let mut app = app();
    let mut ui = open(&mut app, optbot(all_kinds()));
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    let mode = option_selector(OPTBOT, "mode");
    assert!(ui.drawn(&mode));
    // Unset: the default's option.
    assert_eq!(ui.select("mode"), ("fast".into(), false));
    assert!(!ui.drawn(&format!("{mode}-list")));
    ui.data.clear_calls();

    // The list: "(default)" and the choices, by value.
    ui.click(&mode);
    assert!(ui.select("mode").1);
    for k in ["", "fast", "safe"] {
        assert!(ui.drawn(&format!("{mode}-option-{k}")), "{k}");
    }
    ui.click(&format!("{mode}-option-safe"));
    assert_eq!(
        ui.edits(),
        vec![set_option(Scope::User, "mode", Some(json!("safe")))]
    );
    assert_eq!(ui.select("mode"), ("safe".into(), false));
    assert!(!ui.drawn(&format!("{mode}-list")));

    // "(default)" clears the option: the manifest default shows again.
    ui.click(&mode);
    ui.click(&format!("{mode}-option-"));
    assert_eq!(ui.edits()[1..], [set_option(Scope::User, "mode", None)]);
    assert_eq!(ui.data.scopes()[0].plugin_configs, json!({}));
    assert_eq!(ui.select("mode"), ("fast".into(), false));

    // The option already shown: the list closes, nothing is sent.
    ui.click(&mode);
    ui.click(&format!("{mode}-option-fast"));
    assert_eq!(ui.edits().len(), 2);
    assert!(!ui.select("mode").1);

    // A value that is no choice shows "(default)" (the first option).
    ui.data.edit_scope(Scope::User, |s| {
        s.plugin_configs = json!({ OPTBOT: {"options": {"mode": "gone"}} });
    });
    ui.click("plugins-refresh");
    assert_eq!(ui.select("mode"), ("(default)".into(), false));

    // An open list closes with a scope switch (a new form), by a press
    // on the tab (a press outside the list) or without one.
    ui.click(&mode);
    assert!(ui.select("mode").1);
    ui.click("plugin-scope-tab-project");
    assert_eq!(ui.select("mode"), ("fast".into(), false));
    ui.click(&mode);
    assert!(ui.select("mode").1);
    ui.act(|p| p.set_scope(Scope::User));
    assert_eq!(ui.select("mode"), ("(default)".into(), false));
    assert!(!ui.drawn(&format!("{mode}-list")));
    // And with its row: opened again, the select is closed.
    ui.click(&mode);
    assert!(ui.select("mode").1);
    ui.act(|p| {
        p.toggle_open(OPTBOT);
        Vec::new()
    });
    assert!(!ui.drawn(&mode));
    ui.act(|p| {
        p.toggle_open(OPTBOT);
        Vec::new()
    });
    assert!(!ui.select("mode").1);
    assert!(!ui.drawn(&format!("{mode}-list")));
}

#[test]
fn the_fields_take_their_value_once_and_send_on_blur() {
    let mut app = app();
    let data = optbot(all_kinds());
    data.edit_scope(Scope::Project, |s| {
        s.plugin_configs = json!({ OPTBOT: {"options": {"label": "project's", "count": 9}} });
    });
    let mut ui = open(&mut app, data);
    ui.activate();
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    let count = option_selector(OPTBOT, "count");
    let label = option_selector(OPTBOT, "label");
    assert!(ui.drawn(&count) && ui.drawn(&label));
    assert_eq!(ui.option_text("count").as_deref(), Some("5"));
    assert_eq!(ui.option_text("label").as_deref(), Some(""));
    ui.data.clear_calls();

    // Typing sends nothing; leaving the field (a press elsewhere) does.
    ui.type_into(&label, "hello world");
    assert_eq!(ui.option_text("label").as_deref(), Some("hello world"));
    assert_eq!(ui.edits(), vec![]);
    ui.click("plugins-installed-heading");
    assert_eq!(
        ui.edits(),
        vec![set_option(Scope::User, "label", Some(json!("hello world")))]
    );
    assert_eq!(
        ui.data.scopes()[0].plugin_configs,
        json!({ OPTBOT: {"options": {"label": "hello world"}} })
    );
    // A second press elsewhere, the field no longer focused: nothing more.
    ui.click("plugins-installed-heading");
    assert_eq!(ui.edits().len(), 1);

    // A press elsewhere only blurs an option field: the install field
    // keeps its focus, as before.
    ui.click("plugin-install-input");
    ui.click("plugins-installed-heading");
    ui.cx.simulate_input("z");
    ui.settle();
    assert_eq!(ui.text(Field::Ref).as_deref(), Some("z"));
    assert_eq!(ui.edits().len(), 1);

    // The number field sends a number.
    ui.type_into(&count, "42");
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    assert_eq!(
        ui.edits()[1..],
        [set_option(Scope::User, "count", Some(json!(42)))]
    );
    // Focus and blur with nothing typed skips the write (CC 2.1.334).
    ui.click(&count);
    ui.click("plugins-installed-heading");
    assert_eq!(ui.edits().len(), 2);
    // Moving from one field to the other blurs the first.
    ui.type_into(&count, "7");
    ui.click(&label);
    assert_eq!(
        ui.edits()[2..],
        [set_option(Scope::User, "count", Some(json!(7)))]
    );
    // Emptied, or no number: the option is cleared; the field keeps what
    // was typed.
    ui.type_into(&label, "");
    ui.click("plugins-installed-heading");
    assert_eq!(ui.edits()[3..], [set_option(Scope::User, "label", None)]);
    ui.type_into(&count, "12abc");
    ui.click("plugins-installed-heading");
    assert_eq!(ui.edits()[4..], [set_option(Scope::User, "count", None)]);
    assert_eq!(ui.option_text("count").as_deref(), Some("12abc"));
    assert_eq!(ui.data.scopes()[0].plugin_configs, json!({}));

    // A refused write: the error shows, the typed text stays.
    ui.data
        .set_option_reply(Some(Reply::Failed("refused".into())));
    ui.type_into(&label, "kept");
    ui.click("plugins-installed-heading");
    assert!(ui.drawn(&format!("plugin-option-error-{OPTBOT}")));
    assert_eq!(ui.option_text("label").as_deref(), Some("kept"));
    ui.data.set_option_reply(None);

    // A press on a scope tab with a field focused: the field blurs on the
    // press (its edit goes to the scope it was typed in), the tab switches
    // on the release.
    ui.type_into(&count, "8");
    let before = ui.edits().len();
    let tab = ui.at("plugin-scope-tab-project");
    ui.cx
        .simulate_mouse_down(tab, MouseButton::Left, Modifiers::none());
    ui.settle();
    assert_eq!(
        ui.edits()[before..],
        [set_option(Scope::User, "count", Some(json!(8)))]
    );
    assert_eq!(ui.page(|p| p.scope), Scope::User);
    ui.cx
        .simulate_mouse_up(tab, MouseButton::Left, Modifiers::none());
    ui.settle();
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    ui.click("plugin-scope-tab-user");
    // A tap (press and release with no frame between): the same, the edit
    // isn't lost with the form.
    ui.type_into(&label, "tapped");
    let before = ui.edits().len();
    ui.click("plugin-scope-tab-project");
    assert_eq!(
        ui.edits()[before..],
        [set_option(Scope::User, "label", Some(json!("tapped")))]
    );
    assert_eq!(ui.page(|p| p.scope), Scope::Project);
    ui.click("plugin-scope-tab-user");
    // And on the row's header: sent, then the row closes.
    ui.type_into(&label, "closing");
    let before = ui.edits().len();
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    assert_eq!(
        ui.edits()[before..],
        [set_option(Scope::User, "label", Some(json!("closing")))]
    );
    assert!(!ui.drawn(&label));
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    assert_eq!(ui.option_text("label").as_deref(), Some("closing"));

    // Another scope: new fields with that scope's values, the error gone.
    ui.click("plugin-scope-tab-project");
    assert!(!ui.drawn(&format!("plugin-option-error-{OPTBOT}")));
    assert_eq!(ui.option_text("label").as_deref(), Some("project's"));
    assert_eq!(ui.option_text("count").as_deref(), Some("9"));
    // And an edit there writes that scope.
    let before = ui.edits().len();
    ui.type_into(&count, "10");
    ui.click("plugins-installed-heading");
    assert_eq!(
        ui.edits()[before..],
        [set_option(Scope::Project, "count", Some(json!(10)))]
    );
    // A re-read doesn't touch a field (`defaultValue`).
    ui.data.edit_scope(Scope::Project, |s| {
        s.plugin_configs = json!({ OPTBOT: {"options": {"label": "changed on disk"}} });
    });
    ui.click("plugins-refresh");
    assert_eq!(ui.option_text("label").as_deref(), Some("project's"));
}

#[test]
fn a_sensitive_option_shows_the_badge_and_never_its_value() {
    let mut app = app();
    let data = optbot(all_kinds());
    data.edit_scope(Scope::User, |s| {
        s.plugin_configs = json!({ OPTBOT: {"options": {"token": "sk-live-123"}} });
    });
    let mut ui = open(&mut app, data);
    ui.activate();
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    assert!(ui.drawn(&format!("plugin-option-sensitive-token-{OPTBOT}")));
    assert!(ui.drawn(&format!("plugin-option-label-token-{OPTBOT}")));
    // No control, no field holding the stored value or the default.
    assert!(!ui.drawn(&option_selector(OPTBOT, "token")));
    assert_eq!(ui.option_text("token"), None);
    ui.page(|p| {
        let form = p.options_form(OPTBOT).unwrap();
        let token = form.rows.iter().find(|r| r.name == "token").unwrap();
        assert_eq!(token.label, "API token");
        assert_eq!(token.control, Control::Sensitive);
        let shown = format!("{form:?}");
        assert!(!shown.contains("sk-live-123") && !shown.contains("hunter2"));
    });
    // The other options aren't badged.
    assert!(!ui.drawn(&format!("plugin-option-sensitive-label-{OPTBOT}")));
    // Nothing is sent for it.
    ui.data.clear_calls();
    ui.click(&format!("plugin-option-sensitive-token-{OPTBOT}"));
    assert_eq!(ui.edits(), vec![]);
}

#[test]
fn the_demo_linter_shows_every_kind_of_option() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    ui.click(&format!("plugin-row-head-{LINTER}"));
    for k in [
        format!("plugin-options-{LINTER}"),
        option_selector(LINTER, "severity"),
        option_selector(LINTER, "fix"),
        option_selector(LINTER, "maxWarnings"),
        option_selector(LINTER, "configPath"),
        format!("plugin-option-sensitive-apiToken-{LINTER}"),
    ] {
        assert!(ui.drawn(&k), "{k}");
    }
    // The checkbox is named by the option's title, and shows the value
    // the user scope holds.
    let fix = ui.node(&option_selector(LINTER, "fix")).unwrap();
    assert_eq!(fix.name(), Some("Fix on commit"));
    assert_eq!(fix.toggled(), Some(Toggled::True));
    // The rows without options have no form.
    ui.click(&format!("plugin-row-head-{FRONTEND}"));
    assert!(ui.drawn(&format!("plugin-details-{FRONTEND}")));
    assert!(!ui.drawn(&format!("plugin-options-{FRONTEND}")));
}

// ---- the Marketplaces section (U13p2) ------------------------------------------------

/// The marketplace specs' mocked backend: no session, nothing installed,
/// an empty catalog, and one extra marketplace in the user scope.
fn market_backend() -> FixturePluginsData {
    let f = FixturePluginsData::empty();
    f.edit_scope(Scope::User, |s| {
        s.extra_known_marketplaces =
            vec![extra_view("acme-tools", "github", "acme/claude-plugins")];
    });
    f
}

fn market_op(scope: Scope, op: Op) -> Call {
    Call::Marketplace {
        scope,
        cwd: DEMO_CWD.into(),
        op,
    }
}

impl Ui {
    /// The marketplace changes sent so far (the specs' `posts`).
    fn posts(&self) -> Vec<Call> {
        self.data
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Marketplace { .. }))
            .collect()
    }

    /// The Add button: drawn, named, and whether it is enabled.
    fn add_enabled(&mut self) -> bool {
        let node = self.node("marketplace-add-button").expect("the Add button");
        assert_eq!(node.role(), Some(Role::Button));
        assert_eq!(node.name(), Some("Add"));
        let enabled = self.page(|p| p.can_add_market());
        assert_eq!(node.disabled(), !enabled, "the node follows the model");
        enabled
    }

    /// The name warning as drawn: its text, or `None` when it isn't.
    fn name_warning(&mut self) -> Option<String> {
        let text = self.page(|p| p.market_name_lint());
        assert_eq!(self.drawn("marketplace-name-warning"), text.is_some());
        text
    }

    /// The kind select's trigger text and whether its list is open.
    fn kind_select(&mut self) -> (String, bool) {
        let screen = self.screen.clone();
        self.cx.read(|cx| {
            let s = screen.read(cx).market_select().expect("the kind select");
            (s.spec().text().to_string(), s.spec().open)
        })
    }
}

// cc-parity-2.1.295-marketplace-name.spec.ts.
#[test]
fn marketplace_add_refuses_a_name_no_plugin_can_be_installed_under() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    for k in [
        "marketplace-name-input",
        "marketplace-source-input",
        "marketplace-add-button",
        MARKET_KIND_SELECT,
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    assert!(!ui.add_enabled());

    // A reserved Anthropic name from a repo outside anthropics/: refused.
    ui.fill(Field::MarketRef, "someone/repo");
    ui.fill(Field::MarketName, "claude-plugins-official");
    assert!(
        ui.name_warning()
            .unwrap()
            .contains("reserved for Anthropic's official marketplace")
    );
    assert!(!ui.add_enabled());

    // But allowed from the anthropics org.
    ui.fill(Field::MarketRef, "anthropics/claude-plugins-official");
    assert_eq!(ui.name_warning(), None);
    assert!(ui.add_enabled());

    // A name with a space can't be the `@<marketplace>` half of a ref.
    ui.fill(Field::MarketRef, "someone/repo");
    ui.fill(Field::MarketName, "my market");
    let w = ui.name_warning().unwrap();
    assert!(w.contains("\u{201c}my market\u{201d} can't be used as a marketplace name"));
    assert!(w.contains("<plugin>@<marketplace>"));
    assert!(!ui.add_enabled());
    // Enter doesn't get past the disabled button, nor does a click.
    ui.click("marketplace-name-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    ui.click("marketplace-add-button");
    assert!(ui.posts().is_empty());

    // A valid name clears the warning and turns Add on again.
    ui.fill(Field::MarketName, "my-market");
    assert_eq!(ui.name_warning(), None);
    assert!(ui.add_enabled());
    assert!(ui.posts().is_empty());
}

// cc-parity-2.1.296-marketplace-reserved-name.spec.ts.
#[test]
fn marketplace_add_refuses_a_name_claude_code_reserves() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.fill(Field::MarketRef, "someone/repo");
    ui.fill(Field::MarketName, "constructor");
    assert!(
        ui.name_warning()
            .unwrap()
            .contains("\u{201c}constructor\u{201d} is reserved by Claude Code")
    );
    assert!(!ui.add_enabled());
    ui.click("marketplace-name-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert!(ui.posts().is_empty());

    // Other Object.prototype keys too.
    ui.fill(Field::MarketName, "toString");
    assert!(
        ui.name_warning()
            .unwrap()
            .contains("\u{201c}toString\u{201d} is reserved by Claude Code")
    );
    assert!(!ui.add_enabled());

    // The check is exact and case-sensitive.
    ui.fill(Field::MarketName, "Constructor");
    assert_eq!(ui.name_warning(), None);
    assert!(ui.add_enabled());
    assert!(ui.posts().is_empty());
}

// cc-parity-2.1.323-plugins.spec.ts, test 2.
#[test]
fn marketplace_add_accepts_npm_and_gh_names_again() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.fill(Field::MarketRef, "acme/npm-plugins");
    for name in ["gh", "pip", "npm"] {
        ui.fill(Field::MarketName, name);
        assert_eq!(ui.name_warning(), None, "{name}");
        assert!(ui.add_enabled(), "{name}");
    }
    // The built-in source names are still reserved.
    ui.fill(Field::MarketName, "builtin");
    assert!(
        ui.name_warning()
            .unwrap()
            .contains("reserved for built-in plugins")
    );
    ui.fill(Field::MarketName, "npm");
    assert_eq!(ui.name_warning(), None);

    assert!(!ui.drawn("marketplace-extra-1"));
    ui.click("marketplace-add-button");
    assert_eq!(
        ui.posts(),
        vec![market_op(
            Scope::User,
            Op::AddExtra {
                name: "npm".into(),
                source: json!({"source": "github", "repo": "acme/npm-plugins"}),
            }
        )]
    );
    // The list re-read shows it, and both fields are empty again.
    assert!(ui.drawn("marketplace-extra-1"));
    ui.page(|p| {
        let extra = p.extra_marketplaces();
        assert_eq!(extra[1].name, "npm");
        assert_eq!(extra[1].source.shown_label(), "acme/npm-plugins");
        assert_eq!(extra[1].source.kind, "github");
    });
    assert_eq!(ui.text(Field::MarketName).as_deref(), Some(""));
    assert_eq!(ui.text(Field::MarketRef).as_deref(), Some(""));
    assert!(!ui.add_enabled());
    assert!(!ui.drawn("marketplace-ref-warning"));
}

// cc-parity-2.1.325-plugin-trust-warnings.spec.ts, test 2.
#[test]
fn the_marketplace_form_shows_the_add_marketplace_note_once_a_source_is_typed() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    assert!(!ui.drawn("marketplace-trust-note"));
    ui.fill(Field::MarketName, "acme-tools");
    assert!(!ui.drawn("marketplace-trust-note"), "a name isn't a source");
    ui.fill(Field::MarketRef, "acme/claude-plugins");
    assert!(ui.drawn("marketplace-trust-note"));
    assert_eq!(
        types::MARKETPLACE_TRUST_NOTE,
        "Plugins from this marketplace can run code on your computer, with access to your files and shell. Only add marketplaces you trust."
    );
    // The note is advice, not a lint: Add stays on.
    assert!(ui.add_enabled());
    assert!(!ui.drawn("marketplace-name-warning"));
    assert!(!ui.drawn("marketplace-ref-warning"));
    ui.fill(Field::MarketRef, "");
    assert!(!ui.drawn("marketplace-trust-note"));
    ui.fill(Field::MarketRef, "acme/claude-plugins");
    assert!(ui.drawn("marketplace-trust-note"));
    // The install form's source field isn't this one (test 1 of the spec).
    ui.fill(Field::MarketRef, "");
    ui.fill(Field::Source, "acme/claude-plugins");
    assert!(!ui.drawn("marketplace-trust-note"));
}

#[test]
fn the_demo_lists_show_their_rows_and_remove_them() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, FixturePluginsData::demo());
    for k in [
        "plugin-marketplaces",
        "marketplace-extra-0",
        "marketplace-extra-0-name",
        "marketplace-extra-0-label",
        "marketplace-extra-0-kind",
        "marketplace-remove-0",
        "marketplace-extra-1",
        "marketplace-extra-1-headers",
        "marketplace-extra-1-helper",
        "marketplace-remove-1",
        "marketplace-policy-strict",
        "marketplace-policy-strict-0",
        "marketplace-policy-remove-strict-0",
        "marketplace-policy-blocked-0",
        "marketplace-policy-blocked-1",
        "marketplace-policy-blocked-1-legacy",
        "marketplace-policy-remove-blocked-1",
        "marketplace-policy-note",
        "marketplace-name-input",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    for k in [
        "marketplace-extra-0-legacy",
        "marketplace-extra-0-headers",
        "marketplace-extra-0-helper",
        "marketplace-extra-2",
        "marketplace-policy-blocked-0-legacy",
        "marketplace-policy-strict-none",
        "marketplace-policy-blocked-none",
        "marketplace-policy-error-strict",
        "marketplace-policy-error-blocked",
        "marketplace-legacy",
        "marketplace-name-warning",
        "marketplace-ref-warning",
        "marketplace-trust-note",
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
    // Remove is a named button.
    for id in [
        "marketplace-remove-0",
        "marketplace-policy-remove-blocked-1",
    ] {
        let node = ui.node(id).unwrap();
        assert_eq!(node.role(), Some(Role::Button), "{id}");
        assert_eq!(node.name(), Some("Remove"), "{id}");
        assert!(node.focusable(), "{id}");
    }
    ui.data.clear_calls();

    // An extra row's Remove: confirms first, then sends by name and re-reads.
    ui.click("marketplace-remove-0");
    assert!(ui.drawn("plugins-confirm"));
    assert!(ui.data.calls().is_empty());
    ui.click("plugins-confirm-ok");
    assert_eq!(
        ui.data.calls(),
        vec![
            market_op(
                Scope::User,
                Op::RemoveExtra {
                    name: "acme-tools".into()
                }
            ),
            Call::List {
                cwd: DEMO_CWD.into(),
                session_id: Some(DEMO_SESSION.into())
            },
        ]
    );
    assert!(!ui.drawn("marketplace-extra-1"));
    ui.page(|p| assert_eq!(p.extra_marketplaces()[0].name, "corp-internal"));

    // A policy row's Remove: confirms first, sends list, index, and expected.
    let blocked_0 = ui.page(|p| p.policy_marketplaces(Policy::Blocked)[0].clone());
    ui.click("marketplace-policy-remove-blocked-0");
    assert!(ui.drawn("plugins-confirm"));
    ui.click("plugins-confirm-ok");
    assert_eq!(
        ui.posts()[1..],
        [market_op(
            Scope::User,
            Op::RemovePolicy {
                list: Policy::Blocked,
                index: 0,
                expected: blocked_0,
            }
        )]
    );
    ui.page(|p| {
        let blocked = p.policy_marketplaces(Policy::Blocked);
        assert_eq!(blocked.len(), 1);
        assert_eq!(blocked[0].label, "old-mirror");
    });
    assert!(!ui.drawn("marketplace-policy-blocked-1"));
    ui.click("marketplace-policy-remove-strict-0");
    ui.click("plugins-confirm-ok");
    assert!(ui.drawn("marketplace-policy-strict-none"));
    assert!(!ui.drawn("marketplace-policy-strict-0"));
    assert!(!ui.drawn("marketplace-policy-blocked-none"));

    // The row that moved up is removed by its own name.
    ui.click("marketplace-remove-0");
    ui.click("plugins-confirm-ok");
    assert_eq!(
        ui.posts()[3..],
        [market_op(
            Scope::User,
            Op::RemoveExtra {
                name: "corp-internal".into()
            }
        )]
    );
    assert!(!ui.drawn("marketplace-extra-0"));

    // The other scopes list nothing: the lists are the active scope's.
    ui.click("plugin-scope-tab-project");
    assert!(ui.drawn("marketplace-policy-strict-none"));
    assert!(ui.drawn("marketplace-policy-blocked-none"));
    assert!(!ui.drawn("marketplace-policy-blocked-0"));
    ui.click("marketplace-name-input");
}

#[test]
fn a_refused_marketplace_change_shows_under_its_own_list() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    let mut ui = open(&mut app, data);
    // The route's own refusal: the name is taken.
    ui.fill(Field::MarketName, "acme-tools");
    ui.fill(Field::MarketRef, "acme/other");
    ui.click("marketplace-add-button");
    assert!(ui.drawn("marketplace-ref-warning"));
    ui.page(|p| {
        assert_eq!(
            p.market_ref_warning().as_deref(),
            Some("A marketplace named \"acme-tools\" already exists \u{2014} remove it first.")
        );
        assert_eq!(p.extra_marketplaces().len(), 2);
    });
    // The fields keep what was typed.
    assert_eq!(ui.text(Field::MarketName).as_deref(), Some("acme-tools"));
    assert_eq!(ui.text(Field::MarketRef).as_deref(), Some("acme/other"));
    // And the server's source check, for a URL the page doesn't lint.
    ui.fill(Field::MarketName, "mine");
    ui.click(MARKET_KIND_SELECT);
    ui.click("marketplace-kind-option-url");
    ui.click("marketplace-add-button");
    ui.page(|p| {
        assert_eq!(
            p.market_ref_warning().as_deref(),
            Some("URL source needs an http(s) marketplace.json URL.")
        );
    });

    // A settings file that doesn't load: each list says so on its own.
    ui.data
        .set_market_reply(Some(Reply::Failed(BLOCKED.into())));
    let blocked_1 = ui.page(|p| p.policy_marketplaces(Policy::Blocked)[1].clone());
    ui.click("marketplace-policy-remove-blocked-1");
    ui.click("plugins-confirm-ok");
    // The second row sends its own index and expected entry.
    assert_eq!(
        ui.posts().last(),
        Some(&market_op(
            Scope::User,
            Op::RemovePolicy {
                list: Policy::Blocked,
                index: 1,
                expected: blocked_1,
            }
        ))
    );
    assert!(ui.drawn("marketplace-policy-error-blocked"));
    assert!(!ui.drawn("marketplace-policy-error-strict"));
    ui.page(|p| {
        assert_eq!(p.policy_error(Policy::Blocked), Some(BLOCKED));
        assert_eq!(p.policy_marketplaces(Policy::Blocked).len(), 2);
    });
    ui.click("marketplace-policy-remove-strict-0");
    ui.click("plugins-confirm-ok");
    assert!(ui.drawn("marketplace-policy-error-strict"));
    assert!(ui.drawn("marketplace-policy-error-blocked"));
    ui.click("marketplace-remove-1");
    ui.click("plugins-confirm-ok");
    ui.page(|p| assert_eq!(p.market_ref_warning().as_deref(), Some(BLOCKED)));
    assert!(ui.drawn("marketplace-ref-warning"));
    // A list's next remove that works clears its own line only.
    ui.data.set_market_reply(None);
    ui.click("marketplace-policy-remove-strict-0");
    ui.click("plugins-confirm-ok");
    assert!(!ui.drawn("marketplace-policy-error-strict"));
    assert!(ui.drawn("marketplace-policy-error-blocked"));
    assert!(ui.drawn("marketplace-ref-warning"));
    // The errors are the section's: they stay across a scope tab.
    ui.click("plugin-scope-tab-local");
    assert!(ui.drawn("marketplace-policy-error-blocked"));
    assert!(ui.drawn("marketplace-ref-warning"));
}

#[test]
fn the_kind_select_picks_the_source_and_enter_submits_the_form() {
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.activate();
    assert_eq!(ui.kind_select(), ("github".into(), false));
    assert!(!ui.drawn("marketplace-kind-list"));
    ui.fill(Field::MarketName, "mine");
    ui.fill(Field::MarketRef, "acme/*");
    // The wildcard is refused for a github source only.
    assert!(ui.drawn("marketplace-ref-warning"));
    ui.click(MARKET_KIND_SELECT);
    assert!(ui.kind_select().1);
    for k in ["github", "url"] {
        assert!(ui.drawn(&format!("marketplace-kind-option-{k}")), "{k}");
    }
    ui.click("marketplace-kind-option-url");
    assert_eq!(ui.kind_select(), ("url".into(), false));
    assert!(!ui.drawn("marketplace-kind-list"));
    assert!(!ui.drawn("marketplace-ref-warning"));
    ui.page(|p| assert_eq!(p.markets().unwrap().kind, Kind::Url));
    assert!(ui.posts().is_empty(), "a pick sends nothing");

    // Enter in the source field submits; the URL goes as a url source.
    ui.fill(Field::MarketRef, "https://acme.dev/marketplace.json");
    ui.click("marketplace-source-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(
        ui.posts(),
        vec![market_op(
            Scope::User,
            Op::AddExtra {
                name: "mine".into(),
                source: json!({"source": "url", "url": "https://acme.dev/marketplace.json"}),
            }
        )]
    );
    ui.page(|p| {
        let m = p.markets().unwrap();
        // The fields clear; the select keeps its kind.
        assert_eq!(
            (m.name.as_str(), m.reference.as_str(), m.kind),
            ("", "", Kind::Url)
        );
        assert_eq!(p.extra_marketplaces()[1].source.kind, "url");
    });
    // Enter in the name field, and on the closed select, submit too.
    ui.fill(Field::MarketName, "second");
    ui.fill(Field::MarketRef, "https://acme.dev/two.json");
    ui.click("marketplace-name-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(ui.posts().len(), 2);
    ui.fill(Field::MarketName, "third");
    ui.fill(Field::MarketRef, "https://acme.dev/three.json");
    ui.click(MARKET_KIND_SELECT);
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.kind_select().1);
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(ui.posts().len(), 3);
    // The install form's Enter isn't this form's.
    ui.fill(Field::MarketName, "fourth");
    ui.fill(Field::MarketRef, "https://acme.dev/four.json");
    ui.click("plugin-install-input");
    ui.cx.simulate_keystrokes("enter");
    ui.settle();
    assert_eq!(ui.posts().len(), 3);
}

#[test]
fn legacy_entries_stand_for_the_add_form_until_they_are_removed() {
    let mut app = app();
    let data = FixturePluginsData::empty();
    data.edit_scope(Scope::User, |s| {
        s.extra_known_marketplaces = vec![legacy_extra_view("acme/claude-plugins")];
        s.legacy_extra = true;
    });
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("marketplace-legacy"));
    assert!(ui.drawn("marketplace-extra-0-legacy"));
    for k in [
        "marketplace-name-input",
        "marketplace-source-input",
        "marketplace-add-button",
        MARKET_KIND_SELECT,
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
    let screen = ui.screen.clone();
    assert!(ui.cx.read(|cx| screen.read(cx).market_select().is_none()));
    // The other scopes have the form; what is typed there stays, and under
    // the legacy line the note doesn't show.
    ui.click("plugin-scope-tab-project");
    assert!(ui.drawn("marketplace-add-button"));
    ui.fill(Field::MarketRef, "acme/claude-plugins");
    assert!(ui.drawn("marketplace-trust-note"));
    ui.click(MARKET_KIND_SELECT);
    assert!(ui.kind_select().1);
    ui.act(|p| p.set_scope(Scope::User));
    assert!(!ui.drawn("marketplace-trust-note"));
    assert!(!ui.drawn("marketplace-kind-list"));
    // Removing the last legacy string asks confirm(), then brings the form back.
    ui.click("marketplace-remove-0");
    assert!(ui.drawn("plugins-confirm"));
    ui.click("plugins-confirm-ok");
    assert_eq!(
        ui.posts(),
        vec![market_op(
            Scope::User,
            Op::RemoveExtra {
                name: "acme/claude-plugins".into()
            }
        )]
    );
    assert!(!ui.drawn("marketplace-legacy"));
    assert!(ui.drawn("marketplace-add-button"));
    assert!(ui.drawn("marketplace-trust-note"));
    assert_eq!(ui.kind_select(), ("github".into(), false));
    assert_eq!(
        ui.text(Field::MarketRef).as_deref(),
        Some("acme/claude-plugins")
    );
}

// ---- U50c parity view tests --------------------------------------------------------

#[test]
fn managed_org_rows_show_badge_lock_toggle_and_label_organization() {
    use std::collections::BTreeMap;

    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_managed_plugins(BTreeMap::from([
        ("org-req@acme-tools".to_owned(), true),
        (FRONTEND.to_owned(), false),
    ]));
    let mut ui = open(&mut app, data);

    // Org-required plugin appears even though not installed or in any scope,
    // shows org badge + "configured but not installed", and locked toggle.
    assert!(ui.drawn("plugin-row-org-req@acme-tools"));
    assert!(ui.drawn("plugin-org-badge-org-req@acme-tools"));
    assert!(ui.drawn("plugin-not-installed-org-req@acme-tools"));

    // Org-disabled plugin shows org badge, hides green scope badges, and locks toggle.
    assert!(ui.drawn(&format!("plugin-org-badge-{FRONTEND}")));
    assert!(!ui.drawn(&format!("plugin-scope-badge-{FRONTEND}-user")));

    ui.page(|p| {
        let req = p
            .rows()
            .into_iter()
            .find(|r| r.id == "org-req@acme-tools")
            .unwrap();
        let req_st = p.row_state(&req);
        assert_eq!(req_st.toggle_label(), "on (organization)");
        assert!(req_st.checked && req_st.toggle_disabled);

        let dis = p.rows().into_iter().find(|r| r.id == FRONTEND).unwrap();
        let dis_st = p.row_state(&dis);
        assert_eq!(dis_st.toggle_label(), "off (organization)");
        assert!(!dis_st.checked && dis_st.toggle_disabled);
    });

    // Clicking a locked toggle does not send a Toggle call.
    ui.data.clear_calls();
    ui.click("plugin-toggle-org-req@acme-tools");
    ui.click(&format!("plugin-toggle-{FRONTEND}"));
    assert!(ui.data.calls().is_empty());
}

#[test]
fn enabled_but_uninstalled_plugin_offers_install_in_catalog_when_live() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    // In demo(), `security-review@acme-tools` is enabled in project scope, NOT in `installed`,
    // and IS in `available`. With a live session, Available must offer Install for it!
    let mut ui = open(&mut app, data);
    assert!(ui.drawn(&format!("plugin-catalog-install-{SECURITY}")));
    assert!(!ui.drawn(&format!("plugin-catalog-installed-{SECURITY}")));
    // Loaded plugin still shows "installed".
    assert!(ui.drawn(&format!("plugin-catalog-installed-{FRONTEND}")));
}

#[test]
fn discover_shows_no_match_and_recovers_from_load_error() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.fail_available(Some("EACCES: permission denied"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugins-available-error"));
    assert!(ui.drawn("plugin-catalog-search"));
    ui.page(|p| assert_eq!(p.catalog_count(), "couldn't load"));

    // Clear error and refresh -> catalog loads, search with no match shows empty-search message.
    ui.data.fail_available(None);
    ui.click("plugin-catalog-refresh");
    assert!(!ui.drawn("plugins-available-error"));
    ui.fill(Field::Search, "zzzz-no-such-plugin");
    assert!(ui.drawn("plugins-available-no-match"));
    assert!(ui.drawn("plugin-catalog-search"));
}

#[test]
fn marketplace_remove_confirm_cancel_and_double_click_guard() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    let mut ui = open(&mut app, data);
    ui.data.clear_calls();

    // Cancel does not remove.
    ui.click("marketplace-remove-0");
    assert!(ui.drawn("plugins-confirm"));
    ui.click("plugins-confirm-cancel");
    assert!(!ui.drawn("plugins-confirm"));
    assert!(ui.data.calls().is_empty());

    // Hold marketplace request in flight: Remove buttons are disabled and a second click is ignored.
    ui.data.hold(Gate::Market);
    ui.click("marketplace-remove-0");
    ui.click("plugins-confirm-ok");
    assert!(ui.page(|p| p.is_removing_extra()));
    ui.click("marketplace-remove-1");
    assert!(
        !ui.drawn("plugins-confirm"),
        "second click ignored while in flight"
    );
    assert_eq!(ui.posts().len(), 1);

    ui.data.release(Gate::Market);
    ui.settle();
    assert!(!ui.page(|p| p.is_removing_extra()));
    assert_eq!(ui.page(|p| p.extra_marketplaces().len()), 1);
}

#[test]
fn anthropic_website_url_is_refused_live_and_disables_add() {
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.fill(Field::MarketName, "official");
    ui.click(MARKET_KIND_SELECT);
    ui.click("marketplace-kind-option-url");
    ui.fill(Field::MarketRef, "https://claude.com/plugins");
    assert!(ui.drawn("marketplace-ref-warning"));
    assert!(!ui.page(|p| p.can_add_market()));
    ui.data.clear_calls();
    ui.click("marketplace-add-button");
    assert!(ui.data.calls().is_empty());

    // Raw catalog URL clears the warning and enables Add.
    ui.fill(
        Field::MarketRef,
        "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/marketplace.json",
    );
    assert!(!ui.drawn("marketplace-ref-warning"));
    assert!(ui.page(|p| p.can_add_market()));
}

#[test]
fn array_option_renders_comma_list_and_preserves_untouched_on_blur() {
    let mut app = app();
    let data = optbot(json!([
        {"name": "tags", "type": "array", "title": "Tags", "default": ["alpha", "beta"]}
    ]));
    let mut ui = open(&mut app, data);
    ui.activate();
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    let tags = option_selector(OPTBOT, "tags");
    assert!(ui.drawn(&tags));
    assert!(ui.drawn(&format!("plugin-option-tags-hint-{OPTBOT}")));
    assert_eq!(ui.option_text("tags").as_deref(), Some("alpha, beta"));

    // Untouched blur does not write.
    ui.data.clear_calls();
    ui.click(&tags);
    ui.click("plugins-installed-heading");
    assert!(ui.edits().is_empty());

    // Editing saves a real string[].
    ui.type_into(&tags, "one, two");
    ui.click("plugins-installed-heading");
    assert_eq!(
        ui.edits(),
        vec![set_option(Scope::User, "tags", Some(json!(["one", "two"])))]
    );

    // Clearing falls back to manifest default and remounts the field with it.
    ui.type_into(&tags, "");
    ui.click("plugins-installed-heading");
    assert_eq!(ui.edits()[1..], [set_option(Scope::User, "tags", None)]);
    assert_eq!(ui.option_text("tags").as_deref(), Some("alpha, beta"));
}

#[test]
fn the_fields_clear_only_after_the_reread_and_the_placeholder_follows_the_kind() {
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    ui.fill(Field::MarketName, "mine");
    ui.fill(Field::MarketRef, "acme/mine");
    ui.data.hold(Gate::List);
    ui.click("marketplace-add-button");
    assert_eq!(ui.posts().len(), 1);
    // The POST answered; its re-read hasn't.
    assert_eq!(ui.text(Field::MarketName).as_deref(), Some("mine"));
    assert!(ui.drawn("plugins-loading"));
    ui.data.release(Gate::List);
    ui.settle();
    assert_eq!(ui.text(Field::MarketName).as_deref(), Some(""));
    assert_eq!(ui.text(Field::MarketRef).as_deref(), Some(""));
    assert!(ui.drawn("marketplace-extra-1"));

    let screen = ui.screen.clone();
    let placeholder = |ui: &mut Ui| {
        ui.cx
            .read(|cx| screen.read(cx).placeholder(Field::MarketRef, cx))
    };
    assert_eq!(placeholder(&mut ui).as_deref(), Some("owner/repo"));
    ui.click(MARKET_KIND_SELECT);
    ui.click("marketplace-kind-option-url");
    assert_eq!(
        placeholder(&mut ui).as_deref(),
        Some("https://\u{2026}/marketplace.json")
    );
    assert_eq!(
        ui.cx
            .read(|cx| screen.read(cx).placeholder(Field::MarketName, cx))
            .as_deref(),
        Some("name")
    );
}

// page.tsx:265: `{active && <MarketplacesSection … />}`.
#[test]
fn the_marketplaces_section_waits_for_the_active_scope() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugin-install"));
    for k in [
        "plugin-marketplaces",
        "marketplace-name-input",
        "marketplace-add-button",
        MARKET_KIND_SELECT,
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
    // Nothing to type into yet.
    ui.fill(Field::MarketName, "early");
    assert_eq!(ui.text(Field::MarketName).as_deref(), Some(""));
    ui.data.release(Gate::List);
    ui.settle();
    assert!(ui.drawn("plugin-marketplaces"));
    assert!(ui.drawn("marketplace-add-button"));
    assert_eq!(ui.kind_select(), ("github".into(), false));
}

#[test]
fn a_row_that_leaves_the_list_drops_its_open_state_and_surviving_rows_stay_open() {
    let mut app = app();
    let stay = "stay@test-mkt";
    let data = optbot(all_kinds());
    let mut stay_inst = installed("stay", "test-mkt");
    stay_inst.description = Some("Stays installed.".into());
    let mut both = vec![
        InstalledPlugin {
            user_config: all_kinds().as_array().cloned().unwrap(),
            ..installed("optbot", "test-mkt")
        },
        stay_inst.clone(),
    ];
    data.set_installed(both.clone());
    data.edit_scope(Scope::User, |s| {
        s.enabled_plugins.insert(stay.into(), Value::Bool(true));
    });

    let mut ui = open(&mut app, data);
    ui.activate();
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    ui.click(&format!("plugin-row-head-{stay}"));
    assert!(ui.drawn(&format!("plugin-details-{OPTBOT}")));
    assert!(ui.drawn(&format!("plugin-details-{stay}")));
    assert!(ui.drawn(&option_selector(OPTBOT, "label")));

    // Remove OPTBOT from both installed and scopes, then reload.
    ui.data.set_installed(vec![stay_inst]);
    ui.data.edit_scope(Scope::User, |s| {
        s.enabled_plugins.remove(OPTBOT);
    });
    ui.act(|p| p.refresh());
    assert!(!ui.drawn(&format!("plugin-row-head-{OPTBOT}")));
    assert!(!ui.drawn(&format!("plugin-details-{OPTBOT}")));
    assert!(!ui.drawn(&option_selector(OPTBOT, "label")));
    assert!(ui.drawn(&format!("plugin-details-{stay}")));

    // When OPTBOT returns on a later reload, it starts closed while `stay`
    // remains open.
    ui.data.set_installed(std::mem::take(&mut both));
    ui.data.edit_scope(Scope::User, |s| {
        s.enabled_plugins.insert(OPTBOT.into(), Value::Bool(true));
    });
    ui.act(|p| p.refresh());
    assert!(ui.drawn(&format!("plugin-row-head-{OPTBOT}")));
    assert!(!ui.drawn(&format!("plugin-details-{OPTBOT}")));
    assert!(!ui.drawn(&option_selector(OPTBOT, "label")));
    assert!(ui.drawn(&format!("plugin-details-{stay}")));
}

// CC 2.1.336 (R14z12a): single-choice enum whose choice is already its default
// is hidden unless the plugin has command hooks or a non-default value is saved.
#[test]
fn single_choice_default_enum_is_hidden_unless_command_hooks_or_non_default_saved() {
    let region = json!({
        "name": "region",
        "type": "enum",
        "title": "Region",
        "description": "Where the deploy bot runs. Only one region is available today.",
        "default": "us-east-1",
        "options": ["us-east-1"],
    });
    let tier = json!({
        "name": "tier",
        "type": "enum",
        "title": "Tier",
        "description": "Which plan the bot bills against.",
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
            description: Some("Deploys the current branch. One region today, more later.".into()),
            user_config: vec![region.clone(), tier],
            ..installed("deploybot", "acme")
        },
        InstalledPlugin {
            version: Some("1.1.0".into()),
            description: Some(
                "Same options, but its command hooks read them from settings.".into(),
            ),
            user_config: vec![region.clone()],
            has_command_hooks: true,
            ..installed("hookbot", "acme")
        },
        InstalledPlugin {
            version: Some("0.3.0".into()),
            description: Some("Only option is the single region, already the default.".into()),
            user_config: vec![region.clone()],
            ..installed("regionbot", "acme")
        },
        InstalledPlugin {
            version: Some("0.4.0".into()),
            description: Some("Has a stale non-default value saved in User scope.".into()),
            user_config: vec![region],
            ..installed("stalebot", "acme")
        },
    ]);
    data.edit_scope(Scope::User, |s| {
        for id in [
            "deploybot@acme",
            "hookbot@acme",
            "regionbot@acme",
            "stalebot@acme",
        ] {
            s.enabled_plugins.insert(id.into(), Value::Bool(true));
        }
        s.plugin_configs = json!({
            "stalebot@acme": {"options": {"region": "eu-west-1"}},
        });
    });

    let mut app = app();
    let mut ui = open(&mut app, data);

    ui.click("plugin-row-head-deploybot@acme");
    assert!(ui.drawn("plugin-options-deploybot@acme"));
    assert!(ui.drawn(&option_selector("deploybot@acme", "tier")));
    assert!(!ui.drawn(&option_selector("deploybot@acme", "region")));

    // Command hooks keep the single-choice default option.
    ui.click("plugin-row-head-hookbot@acme");
    assert!(ui.drawn("plugin-options-hookbot@acme"));
    assert!(ui.drawn(&option_selector("hookbot@acme", "region")));

    // Only option is a no-op select: details show, Options section does not.
    ui.click("plugin-row-head-regionbot@acme");
    assert!(ui.drawn("plugin-details-regionbot@acme"));
    assert!(!ui.drawn("plugin-options-regionbot@acme"));
    assert!(!ui.drawn(&option_selector("regionbot@acme", "region")));

    // Saved non-default value in User scope keeps the option so it can be reset;
    // switching to Project scope (unset) hides the Options section.
    ui.click("plugin-row-head-stalebot@acme");
    assert!(ui.drawn("plugin-options-stalebot@acme"));
    assert!(ui.drawn(&option_selector("stalebot@acme", "region")));

    ui.click("plugin-scope-tab-project");
    assert!(ui.drawn("plugin-details-stalebot@acme"));
    assert!(!ui.drawn("plugin-options-stalebot@acme"));
    assert!(!ui.drawn(&option_selector("stalebot@acme", "region")));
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

/// U21p13n: the text boxes are the TS's (page.tsx): the install fields
/// `px-2 py-1 font-mono text-xs` (:391-405), 26 px with the text 9 px in;
/// the catalog search `py-1 pl-7 pr-2 text-xs` (:554-558), 26 px with the
/// text 29 px in, both on a 16 px line 5 px down; an option's field `px-2
/// py-1 font-mono text-[11px]` on the page's 1.5 line (:1158-1167), 26.5
/// px. Not gpui-component's 32 px input with its own padding.
#[test]
fn the_text_boxes_are_the_ts_s() {
    let mut demo = app();
    let mut ui = open(&mut demo, FixturePluginsData::demo());
    ui.assert_text_box("plugin-install-input", 26., 9., 5., 16.);
    ui.assert_text_box("plugin-install-marketplace-source", 26., 9., 5., 16.);
    ui.assert_text_box("plugin-catalog-search", 26., 29., 5., 16.);
    let mut options = app();
    let mut ui = open(
        &mut options,
        optbot(json!([
            {"name": "prototype", "type": "string", "title": "prototype", "default": "abc"}
        ])),
    );
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    ui.assert_text_box(&option_selector(OPTBOT, "prototype"), 26.5, 9., 5., 16.5);
}

// ---- U21p13n1: the selects ------------------------------------------------------

impl Ui {
    /// U21p13n1: the bounds `selector` draws, in px: (left, top, width,
    /// height).
    fn frame(&mut self, selector: &str) -> (f32, f32, f32, f32) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let at = |v: gpui::Pixels| f32::from(v);
        (
            at(b.left()),
            at(b.top()),
            at(b.size.width),
            at(b.size.height),
        )
    }

    /// U21p13n1: the select `trigger`'s text, against its trigger: (left,
    /// top, line).
    fn select_text(&mut self, trigger: &str) -> (f32, f32, f32) {
        let (l, t, _, _) = self.frame(trigger);
        let (tl, tt, _, th) = self.frame(&format!("{trigger}-text"));
        (tl - l, tt - t, th)
    }
}

/// U21p13n1: the marketplace kind is the TS's `px-1.5 py-1 text-xs`
/// `<select>` (page.tsx:1382-1390) as headless Chromium draws it
/// (`rust/scripts/text-inputs-chromium.test.mjs`): 28 px, its text 11 px in
/// on Geist's 16 px `normal` line 6 px down, 69 px wide ("github", the
/// arrow's 20 px and the padding). The row is `flex flex-wrap gap-1` with
/// no `items-*`, so Chromium stretches the name, the source and Add to the
/// select's 28 px; Add is its `p-1` around a 12 px Plus, 20 px wide. Not
/// 26 px fields beside a 26 px select and a 26 px square.
#[test]
fn the_marketplace_row_is_as_tall_as_its_select() {
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app, market_backend());
    let (_, top, width, height) = ui.frame(MARKET_KIND_SELECT);
    assert_eq!(height, 28.);
    assert!((width - 69.).abs() <= 1., "the select is {width} px wide");
    assert_eq!(ui.select_text(MARKET_KIND_SELECT), (11., 6., 16.));
    for sel in ["marketplace-name-input", "marketplace-source-input"] {
        let (_, t, _, h) = ui.frame(sel);
        assert_eq!((t, h), (top, 28.), "{sel}");
    }
    ui.assert_text_box("marketplace-name-input", 28., 9., 6., 16.);
    let (_, t, w, h) = ui.frame("marketplace-add-button");
    assert_eq!((t, w, h), (top, 20., 28.), "Add");
}

/// U21p13n1: an enum option is the TS's `w-40 px-1.5 py-1 text-[11px]`
/// `<select>` (page.tsx:1095-1100) as Chromium draws it: 26 px and 160 px,
/// its text 11 px in on Geist's 14 px `normal` line (the select ignores the
/// page's 1.5) 6 px down. Not gpui-kit's default line with the text 6 px
/// in.
#[test]
fn an_enum_option_is_the_ts_s_select() {
    let mut app = app();
    let mut ui = open(
        &mut app,
        optbot(json!([
            {"name": "mode", "type": "enum", "title": "Mode", "default": "fast", "options": ["fast", "safe"]}
        ])),
    );
    ui.click(&format!("plugin-row-head-{OPTBOT}"));
    let sel = option_selector(OPTBOT, "mode");
    let (_, _, width, height) = ui.frame(&sel);
    assert_eq!((width, height), (160., 26.));
    assert_eq!(ui.select_text(&sel), (11., 6., 14.));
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
fn the_header_s_errors_are_copied_whole() {
    let long = format!("HTTP 500: {}", "a long reason ".repeat(40).trim_end());
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.set_installed_error(Some(&long));
    let mut ui = open(&mut app, data);
    assert_eq!(
        drag_copy(&mut ui.cx, "plugins-installed-error"),
        format!("live status: {long}")
    );
    ui.data.set_installed_error(None);
    ui.data.fail_list(Some("HTTP 400"));
    ui.click("plugins-refresh");
    assert_eq!(drag_copy(&mut ui.cx, "plugins-error"), "HTTP 400");
}
