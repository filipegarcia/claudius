//! The Plugins page in a headless window (`TestAppContext`, CoreText) over
//! the fixture: the reads on mount (the session lookup, then the list with
//! the session), the header, the scope tabs, the load errors, the
//! installed rows and their badges and version-list note, a toggle and a
//! refused one, Reload, the install form (the ref lint, the sent line, the
//! cleared fields, the timed re-reads), the catalog (search, chips,
//! "Sending…", installed), the details, the settings-invalid banner, the
//! empty / loading / error states, the links, and an unmount.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_plugins::PluginsData;
use claudius_plugins::data::Reply;
use claudius_plugins::fixture::{Call, DEMO_CWD, DEMO_SESSION, FixturePluginsData, Gate};
use claudius_plugins::page::PluginsPage;
use claudius_plugins::types::{self, Scope};
use claudius_plugins::view::{Field, PluginsEvent, PluginsScreen};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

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
    cx.simulate_resize(size(px(1280.), px(2600.)));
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
fn the_catalog_error_is_an_empty_catalog() {
    let mut app = app();
    let data = FixturePluginsData::demo();
    data.fail_available(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("plugin-catalog-empty"));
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
    // Another workspace remounts over it, with its own session.
    ui.sync(Some("/Users/demo/src/docs-site"));
    ui.page(|p| {
        assert_eq!(p.cwd(), "/Users/demo/src/docs-site");
        assert_eq!(p.session_id.as_deref(), Some("0f9e8d7c-other"));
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
