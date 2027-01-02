//! The Plugins page's rules without GPUI: the shared helpers (ports of the
//! TS unit tests cc-parity-2.1.323-enabled-plugin-value.test.ts,
//! plugin-ref-lint.test.ts's `lintPluginRef`, parse-init.test.ts's
//! `describeManagedLock`, plugin-trust.test.ts and
//! plugin-install-refresh.test.ts), the merged rows, the catalog, the
//! requests and how their answers are read, and the page model's flows,
//! each named after the TS rule it pins. The options form (U13p1):
//! plugin-config.test.ts's `readPluginOptions` and `currentOptionValue`,
//! each option type's control and what an edit sends, the `plugin-config`
//! request, and the form's flows (the error, the remounts). The
//! Marketplaces section (U13p2): `lintMarketplaceRef`, the name lint over
//! the specs' inputs, the add form's guards, the redacted source rows, the
//! `marketplaces` requests, and the section's flows (mount, add, the three
//! error lines, a stale answer).

use claudius_core::plugins::{PluginLoadError, PluginManagedLock};
use claudius_plugins::data::{self, Reply, request};
use claudius_plugins::marketplaces::{self, ExtraView, Kind, Op, Policy, SourceView, Target};
use claudius_plugins::options::{self, ConfigOption, Control, OptionKind};
use claudius_plugins::page::{After, Form, Markets, OptionRow, Origin, Out, PluginsPage, Status};
use claudius_plugins::types::{
    self, AvailablePlugin, EnabledState, InstalledPlugin, Listing, Row, Scope, ScopeView,
    SessionRow, VersionListNote,
};
use claudius_transport::Response;
use serde_json::{Value, json};

const CWD: &str = "/w/proj";
const SID: &str = "sess-1";

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn scope(s: Scope, entries: Value) -> ScopeView {
    let mut v = ScopeView::empty(s, &format!("/p/{}.json", s.as_str()));
    v.enabled_plugins = entries.as_object().cloned().unwrap_or_default();
    v
}

fn inst(name: &str, source: Option<&str>) -> InstalledPlugin {
    InstalledPlugin {
        name: name.into(),
        path: format!("/cache/{name}"),
        source: source.map(str::to_owned),
        ..Default::default()
    }
}

fn avail(name: &str, mkt: &str, category: Option<&str>) -> AvailablePlugin {
    AvailablePlugin {
        name: name.into(),
        marketplace: mkt.into(),
        category: category.map(str::to_owned),
        ..Default::default()
    }
}

/// A page over `CWD` whose session lookup found `SID` and whose reads
/// answered `listing` and `available`.
fn loaded(listing: Listing, available: Vec<AvailablePlugin>) -> PluginsPage {
    let (mut p, _) = PluginsPage::mount(CWD);
    p.sessions_settled(
        1,
        Ok(Some(vec![SessionRow {
            id: Some(SID.into()),
            cwd: Some(CWD.into()),
        }])),
    );
    p.list_settled(CWD, Ok(listing), After::Nothing);
    p.available_settled(Ok(available));
    p
}

fn three(user: Value, project: Value, local: Value) -> Vec<ScopeView> {
    vec![
        scope(Scope::User, user),
        scope(Scope::Project, project),
        scope(Scope::Local, local),
    ]
}

// ---- enabled-plugin-value.ts (cc-parity-2.1.323-enabled-plugin-value.test.ts) ----

#[test]
fn enabled_plugin_state_only_true_is_on_and_a_list_is_a_version_list() {
    let st = |v: Value| types::enabled_plugin_state(Some(&v));
    assert_eq!(st(json!(true)), EnabledState::On);
    assert_eq!(st(json!(["1.2.0"])), EnabledState::VersionList);
    assert_eq!(st(json!([])), EnabledState::VersionList);
    for v in [json!(false), Value::Null, json!(0), json!(1), json!("true")] {
        assert_eq!(st(v.clone()), EnabledState::Off, "{v}");
    }
    assert_eq!(types::enabled_plugin_state(None), EnabledState::Off);
    assert_eq!(st(json!({"channel": "beta"})), EnabledState::Off);
    assert_eq!(
        types::VERSION_LIST_NOT_ENABLED_MESSAGE,
        "Not enabled because its enabledPlugins entry is a version list. Only the value true turns on a marketplace plugin."
    );
}

#[test]
fn version_list_note_follows_scope_precedence() {
    use Scope::*;
    assert_eq!(types::version_list_note(&[], &[User], User), None);
    assert_eq!(
        types::version_list_note(&[User], &[], User),
        Some(VersionListNote {
            scopes: vec![User],
            fix_here: true
        })
    );
    assert_eq!(
        types::version_list_note(&[User], &[], Project),
        Some(VersionListNote {
            scopes: vec![User],
            fix_here: false
        })
    );
    // A higher scope's `true` wins: the plugin loads.
    assert_eq!(types::version_list_note(&[User], &[Project], User), None);
    assert_eq!(
        types::version_list_note(&[Project], &[Local], Project),
        None
    );
    // A higher scope's list overrides a lower `true`.
    assert_eq!(
        types::version_list_note(&[Local], &[User], User),
        Some(VersionListNote {
            scopes: vec![Local],
            fix_here: false
        })
    );
    // An equal precedence `true` doesn't hide it (`>` not `>=`).
    assert!(types::version_list_note(&[Project], &[Project], Project).is_some());
}

#[test]
fn the_version_list_fix_line_names_the_tabs_or_this_one() {
    let here = VersionListNote {
        scopes: vec![Scope::User],
        fix_here: true,
    };
    assert_eq!(
        here.fix_text(),
        "Tick \u{201c}enabled here\u{201d} to set it to true."
    );
    let there = VersionListNote {
        scopes: vec![Scope::User, Scope::Local],
        fix_here: false,
    };
    assert_eq!(
        there.fix_text(),
        "Open the User or Local tab and tick \u{201c}enabled here\u{201d} to set it to true."
    );
}

// ---- plugin-ref-lint.ts: lintPluginRef (plugin-ref-lint.test.ts) ----------------

#[test]
fn lint_plugin_ref_accepts_names_and_qualified_refs() {
    for ok in [
        "frontend-design",
        "a.b_c-1",
        "frontend-design@claude-plugins-official",
        "formatter@anthropic-tools@^1.0.0",
        "",
        "   ",
        "  frontend-design@official  ",
        "frontend-design --marketplace owner/repo",
        "frontend-design --marketplace git+https://example.com/mkt",
        "frontend-design@claude-plugins-official --marketplace owner/repo",
    ] {
        assert_eq!(types::lint_plugin_ref(ok), None, "{ok:?}");
    }
}

#[test]
fn lint_plugin_ref_explains_each_refusal() {
    let bad_name = |n: &str| {
        format!(
            "\u{201c}{n}\u{201d} isn't a valid plugin name \u{2014} use letters, digits, \u{201c}.\u{201d}, \u{201c}-\u{201d}, or \u{201c}_\u{201d} (starting with a letter or digit)."
        )
    };
    let cases: Vec<(&str, String)> = vec![
        ("my plugin", "A plugin reference can't contain spaces.".into()),
        ("bad!name", bad_name("bad!name")),
        ("-leading-dash", bad_name("-leading-dash")),
        ("plugin@", "Missing marketplace name after \u{201c}@\u{201d}.".into()),
        ("@marketplace", "Missing plugin name before \u{201c}@\u{201d}.".into()),
        ("plugin@bad marketplace", "A plugin reference can't contain spaces.".into()),
        (
            "plugin@bad!mkt",
            "\u{201c}bad!mkt\u{201d} isn't a valid marketplace name \u{2014} use letters, digits, \u{201c}.\u{201d}, \u{201c}-\u{201d}, or \u{201c}_\u{201d}.".into(),
        ),
        ("bad!name --marketplace owner/repo", bad_name("bad!name")),
        // The name half is checked before `@`.
        ("x!@mkt --marketplace owner/repo", bad_name("x!")),
        (
            "frontend-design --marketplace",
            "Missing a marketplace source after \u{201c}--marketplace\u{201d}.".into(),
        ),
        ("my plugin --something owner/repo", "A plugin reference can't contain spaces.".into()),
        // Four tokens aren't the flag form.
        ("a --marketplace b c", "A plugin reference can't contain spaces.".into()),
        // `--marketplacex` isn't the flag.
        ("a --marketplacex b", "A plugin reference can't contain spaces.".into()),
        // A tab or a no-break space is `\s` too.
        ("a\tb", "A plugin reference can't contain spaces.".into()),
        ("a\u{a0}b", "A plugin reference can't contain spaces.".into()),
        // Only ASCII letters and digits start a name.
        ("\u{e9}t\u{e9}", bad_name("\u{e9}t\u{e9}")),
    ];
    for (r, want) in cases {
        assert_eq!(
            types::lint_plugin_ref(r).as_deref(),
            Some(want.as_str()),
            "{r:?}"
        );
    }
}

#[test]
fn composed_ref_adds_the_marketplace_flag_only_with_a_source() {
    assert_eq!(types::composed_ref("  dataviz ", "   "), "dataviz");
    assert_eq!(
        types::composed_ref(" dataviz", " acme/claude-plugins "),
        "dataviz --marketplace acme/claude-plugins"
    );
    // A source alone still composes (the button stays disabled).
    assert_eq!(types::composed_ref("", "o/r"), " --marketplace o/r");
    assert_eq!(types::install_text("  a@b  "), "/plugin install a@b");
    assert_eq!(
        types::sent_message("a@b"),
        "Installed \u{201c}a@b\u{201d}. The list refreshes automatically."
    );
}

// ---- parse-init.ts: describeManagedLock (parse-init.test.ts:249) ----------------

#[test]
fn describe_managed_lock_words_enabled_vs_disabled_and_cleans_the_text() {
    let lock = |enabled: bool, name: &str, mkt: Option<&str>| PluginManagedLock {
        plugin_enabled: enabled,
        name: name.into(),
        marketplace: mkt.map(str::to_owned),
    };
    assert_eq!(
        types::describe_managed_lock(&lock(true, "foo", Some("corp"))),
        "Managed settings enable foo@corp, so this local copy is not accepted as that plugin."
    );
    assert_eq!(
        types::describe_managed_lock(&lock(false, "bar", None)),
        "Managed settings turn bar off, so no local copy of that plugin may load."
    );
    assert!(
        types::describe_managed_lock(&lock(true, "a\u{202e}b\nc", None)).contains("enable abc,")
    );
    for c in [
        '\u{0}', '\u{1f}', '\u{7f}', '\u{9f}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{2066}',
        '\u{2069}',
    ] {
        assert_eq!(types::clean_lock_text(&format!("a{c}b")), "ab", "{:?}", c);
    }
    // Kept: just outside the ranges.
    for c in ['\u{a0}', '\u{200d}', '\u{2065}', '\u{206a}', '\u{202f}'] {
        assert_eq!(
            types::clean_lock_text(&format!("a{c}b")).chars().count(),
            3,
            "{c:?}"
        );
    }
    let long = "x".repeat(500);
    assert_eq!(
        types::clean_lock_text(&long),
        format!("{}\u{2026}", "x".repeat(120))
    );
    assert_eq!(types::clean_lock_text(&"y".repeat(120)), "y".repeat(120));
    assert!(
        types::describe_managed_lock(&lock(true, &long, None))
            .encode_utf16()
            .count()
            < 260
    );
    // 120 UTF-16 units: an astral character counts two.
    let astral = "\u{1f600}".repeat(61);
    let cut = types::clean_lock_text(&astral);
    assert_eq!(cut, format!("{}\u{2026}", "\u{1f600}".repeat(60)));
}

// ---- plugin-trust.ts (plugin-trust.test.ts), install refresh -------------------

#[test]
fn the_trust_notes_are_the_engines_words() {
    assert_eq!(
        types::PLUGIN_RUNS_CODE_NOTE,
        "Plugins can run code on your computer, with access to your files and shell."
    );
    assert!(
        types::PLUGIN_INSTALL_TRUST_WARNING
            .starts_with(&format!("{} ", types::PLUGIN_RUNS_CODE_NOTE))
    );
    assert_eq!(
        types::PLUGIN_INSTALL_TRUST_WARNING,
        "Plugins can run code on your computer, with access to your files and shell. Make sure you trust a plugin before installing, updating, or using it. Anthropic does not control what MCP servers, files, or other software are included in plugins and cannot verify that they will work as intended or that they won't change. See each plugin's homepage for more information."
    );
    assert_eq!(
        types::MARKETPLACE_TRUST_NOTE,
        "Plugins from this marketplace can run code on your computer, with access to your files and shell. Only add marketplaces you trust."
    );
    for s in [
        types::PLUGIN_RUNS_CODE_NOTE,
        types::PLUGIN_INSTALL_TRUST_WARNING,
        types::MARKETPLACE_TRUST_NOTE,
    ] {
        assert!(!s.contains("  "));
    }
}

#[test]
fn install_refresh_delays_are_increasing_and_bounded() {
    assert_eq!(types::INSTALL_REFRESH_DELAYS_MS, [2000, 5000, 10000]);
}

// ---- formatInstalls / toLocaleString (page.tsx:587, :682) ------------------------

#[test]
fn format_installs_is_compact() {
    for (n, want) in [
        (0.0, "0"),
        (999.0, "999"),
        (1000.0, "1k"),
        (1049.0, "1k"),
        (1050.0, "1.1k"),
        (1250.0, "1.3k"),
        (1750.0, "1.8k"),
        (9_949.0, "9.9k"),
        (9_999.0, "10k"),
        (10_000.0, "10k"),
        (10_499.0, "10k"),
        (10_500.0, "11k"),
        (510_400.0, "510k"),
        (999_999.0, "1000k"),
        (1_000_000.0, "1M"),
        (1_250_000.0, "1.3M"),
        // 2.15 is 2.1499…: toFixed's exact value rounds down.
        (2_150_000.0, "2.1M"),
        (12_000_000.0, "12M"),
        (1.5, "1.5"),
        (-5.0, "-5"),
    ] {
        assert_eq!(types::format_installs(n), want, "{n}");
    }
}

#[test]
fn to_locale_string_groups_by_threes() {
    for (n, want) in [
        (0.0, "0"),
        (999.0, "999"),
        (1000.0, "1,000"),
        (512_340.0, "512,340"),
        (2_150_000.0, "2,150,000"),
        (1234.5678, "1,234.568"),
        (0.5, "0.5"),
        (-1234.0, "-1,234"),
    ] {
        assert_eq!(types::to_locale_string(n), want, "{n}");
    }
    assert_eq!(
        avail("a", "m", None).installs_title(),
        None,
        "no count, no title"
    );
    let with = AvailablePlugin {
        installs: Some(48_210.0),
        ..avail("a", "m", None)
    };
    assert_eq!(with.installs_title().unwrap(), "48,210 unique installs");
}

#[test]
fn to_fixed_rounds_ties_up_as_js() {
    assert_eq!(types::to_fixed(1.25, 1), "1.3");
    assert_eq!(types::to_fixed(1.05, 1), "1.1");
    assert_eq!(types::to_fixed(1.35, 1), "1.4");
    assert_eq!(types::to_fixed(2.5, 0), "3");
    assert_eq!(types::to_fixed(0.0, 1), "0.0");
}

// ---- the merged rows (page.tsx:90-114) -------------------------------------------

#[test]
fn merged_joins_installed_and_every_scopes_non_off_entries() {
    let installed = vec![
        inst("zeta", Some("zeta@m")),
        inst("alpha", None),
        inst("beta", Some("beta@m")),
    ];
    let scopes = three(
        json!({"beta@m": true, "gamma@m": ["1.0"], "off@m": false, "obj@m": {"x": 1}}),
        json!({"beta@m": true, "delta@m": true}),
        json!({"gamma@m": true}),
    );
    let rows = types::merged(&installed, &scopes);
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["alpha", "beta@m", "delta@m", "gamma@m", "zeta@m"]);
    let beta = &rows[1];
    assert_eq!(beta.enabled_in, [Scope::User, Scope::Project]);
    assert!(beta.installed.is_some());
    let gamma = &rows[3];
    assert_eq!(gamma.version_list_in, [Scope::User]);
    assert_eq!(gamma.enabled_in, [Scope::Local]);
    assert!(gamma.installed.is_none());
    assert!(gamma.configured_not_installed());
    // `inst.source ?? inst.name`.
    assert_eq!(rows[0].installed.as_ref().unwrap().name, "alpha");
    // Not configured anywhere and installed: no badges.
    assert!(rows[4].enabled_in.is_empty() && !rows[4].configured_not_installed());
}

#[test]
fn merged_sorts_by_locale_compare_and_a_later_duplicate_replaces_the_first() {
    let installed = vec![
        inst("B", Some("B")),
        inst("a", Some("a")),
        InstalledPlugin {
            version: Some("2".into()),
            ..inst("B", Some("B"))
        },
    ];
    let rows = types::merged(&installed, &[]);
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    // localeCompare: `a` before `B` (code units would put `B` first).
    assert_eq!(ids, ["a", "B"]);
    assert_eq!(
        rows[1].installed.as_ref().unwrap().version.as_deref(),
        Some("2")
    );
}

#[test]
fn a_version_list_alone_is_not_configured_but_not_installed() {
    let rows = types::merged(&[], &three(json!({"l@m": ["1"]}), json!({}), json!({})));
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].configured_not_installed());
}

#[test]
fn row_title_version_and_source_lines() {
    let row = |i: Option<InstalledPlugin>| Row {
        id: "id@m".into(),
        installed: i,
        enabled_in: vec![],
        version_list_in: vec![],
    };
    assert_eq!(row(None).title(), "id@m");
    assert_eq!(row(Some(inst("n", Some("n@m")))).title(), "n");
    let named = InstalledPlugin {
        display_name: Some("Nice".into()),
        version: Some("1.4.2".into()),
        ..inst("n", Some("n@m"))
    };
    assert_eq!(row(Some(named.clone())).title(), "Nice");
    assert_eq!(
        row(Some(named.clone())).version_badge().as_deref(),
        Some("v1.4.2")
    );
    assert_eq!(row(Some(named)).source_line(), Some("n@m"));
    // A source equal to the name, or empty, isn't shown; nor is an empty
    // version.
    assert_eq!(row(Some(inst("n", Some("n")))).source_line(), None);
    assert_eq!(row(Some(inst("n", Some("")))).source_line(), None);
    let empty_version = InstalledPlugin {
        version: Some(String::new()),
        ..inst("n", None)
    };
    assert_eq!(row(Some(empty_version)).version_badge(), None);
}

#[test]
fn installed_refs_are_the_ids_with_an_at() {
    let rows = types::merged(&[inst("a", None), inst("b", Some("b@m"))], &[]);
    assert_eq!(types::installed_refs(&rows), ["b@m"]);
}

// ---- the catalog (page.tsx:483-497, :565-572) -------------------------------------

#[test]
fn categories_are_the_distinct_truthy_ones_in_code_unit_order() {
    let list = vec![
        avail("a", "m", Some("productivity")),
        avail("b", "m", Some("Design")),
        avail("c", "m", Some("productivity")),
        avail("d", "m", Some("")),
        avail("e", "m", None),
        avail("f", "m", Some("design")),
        avail("g", "m", Some("Zeta")),
        avail("h", "m", Some("\u{ff5e}")),
        avail("i", "m", Some("\u{1f600}")),
    ];
    // `.sort()`: UTF-16 code units, so upper case first and an astral
    // character (a surrogate pair, 0xD83D) before U+FF5E.
    assert_eq!(
        types::categories(&list),
        [
            "Design",
            "Zeta",
            "design",
            "productivity",
            "\u{1f600}",
            "\u{ff5e}"
        ]
    );
}

#[test]
fn the_catalog_filters_by_category_then_the_trimmed_lowercased_query() {
    let list = vec![
        AvailablePlugin {
            display_name: Some("Frontend Design".into()),
            description: Some("Typography".into()),
            ..avail("frontend-design", "official", Some("development"))
        },
        avail("linter", "acme-tools", Some("development")),
        avail("notes", "official", Some("productivity")),
    ];
    let names = |q: &str, c: Option<&str>| -> Vec<String> {
        types::filter_available(&list, q, c)
            .iter()
            .map(|p| p.name.clone())
            .collect()
    };
    assert_eq!(names("", None), ["frontend-design", "linter", "notes"]);
    assert_eq!(names("  TYPO  ", None), ["frontend-design"]);
    assert_eq!(names("acme", None), ["linter"]);
    assert_eq!(names("productivity", None), ["notes"]);
    assert_eq!(names("official", Some("development")), ["frontend-design"]);
    assert_eq!(
        names("", Some("development")),
        ["frontend-design", "linter"]
    );
    assert!(names("zzz", None).is_empty());
    // The haystack joins the fields with spaces.
    assert_eq!(names("design typography", None), ["frontend-design"]);
}

#[test]
fn author_name_is_a_string_or_an_objects_name() {
    let with = |a: Value| AvailablePlugin {
        author: Some(a),
        ..avail("a", "m", None)
    };
    assert_eq!(
        with(json!("Anthropic")).author_name().as_deref(),
        Some("Anthropic")
    );
    assert_eq!(
        with(json!({"name": "Acme"})).author_name().as_deref(),
        Some("Acme")
    );
    assert_eq!(with(json!({"email": "x@y"})).author_name(), None);
    assert_eq!(with(json!(5)).author_name(), None);
    assert_eq!(avail("a", "m", None).install_ref(), "a@m");
    let named = AvailablePlugin {
        display_name: Some("A".into()),
        ..avail("a", "m", None)
    };
    assert_eq!(named.title(), "A");
}

// ---- the JSON ------------------------------------------------------------------------

#[test]
fn the_listing_reads_scopes_installed_and_errors() {
    let v = json!({
        "cwd": CWD,
        "scopes": [
            {"scope": "user", "path": "/h/.claude/settings.json", "enabledPlugins": {"a@m": true},
             "extraKnownMarketplaces": [{"name": "x", "kind": "github", "label": "o/r", "headerKeys": [], "hasHeadersHelper": false}],
             "strictKnownMarketplaces": [], "blockedMarketplaces": [], "legacyExtra": false, "pluginConfigs": {}},
            {"scope": "project", "path": "/w/.claude/settings.json", "enabledPlugins": {},
             "extraKnownMarketplaces": [], "strictKnownMarketplaces": [], "blockedMarketplaces": [],
             "legacyExtra": true, "pluginConfigs": {}, "parseError": "Unexpected end of JSON input"},
            {"scope": "nope"}
        ],
        "installed": [{"name": "a", "path": "/c/a", "source": "a@m", "version": "1.0", "displayName": "A", "description": "d", "userConfig": [{"name": "k", "type": "string"}]}],
        "installedError": null,
        "pluginErrors": [
            {"plugin": "p", "type": "t", "message": "m", "path": "/x", "managedLock": {"pluginEnabled": false, "name": "p"}},
            {"plugin": "q", "type": "u", "message": "n"},
            {"plugin": "bad"}
        ]
    });
    let l = types::listing_from_json(&v);
    assert_eq!(l.scopes.len(), 2);
    assert_eq!(l.scopes[0].scope, Scope::User);
    assert_eq!(l.scopes[0].on_count(), 1);
    assert_eq!(l.scopes[0].extra_known_marketplaces.len(), 1);
    assert_eq!(
        l.scopes[1].parse_error.as_deref(),
        Some("Unexpected end of JSON input")
    );
    assert!(l.scopes[1].legacy_extra);
    assert!(!l.scopes[0].legacy_extra);
    assert_eq!(
        l.scopes[1].tab_title(),
        "/w/.claude/settings.json doesn't load (Unexpected end of JSON input)"
    );
    assert_eq!(l.scopes[0].tab_title(), "/h/.claude/settings.json");
    assert_eq!(l.installed[0].id(), "a@m");
    assert_eq!(l.installed[0].display_name.as_deref(), Some("A"));
    assert_eq!(l.installed[0].user_config.len(), 1);
    assert_eq!(l.installed_error, None);
    assert_eq!(
        l.plugin_errors,
        vec![
            PluginLoadError {
                plugin: "p".into(),
                kind: "t".into(),
                message: "m".into(),
                path: Some("/x".into()),
                managed_lock: Some(PluginManagedLock {
                    plugin_enabled: false,
                    name: "p".into(),
                    marketplace: None
                }),
            },
            PluginLoadError {
                plugin: "q".into(),
                kind: "u".into(),
                message: "n".into(),
                path: None,
                managed_lock: None,
            },
        ]
    );
    let e = types::listing_from_json(&json!({"scopes": [], "installedError": "boom"}));
    assert_eq!(e.installed_error.as_deref(), Some("boom"));
    assert!(e.installed.is_empty() && e.plugin_errors.is_empty());
}

#[test]
fn the_catalog_and_sessions_read_as_the_page_does() {
    let a = types::available_from_json(&json!({"plugins": [
        {"marketplace": "m", "name": "n", "installs": 12, "author": null, "homepage": "https://h"},
        {"marketplace": "m", "name": "o", "installs": "12"}
    ]}));
    assert_eq!(a[0].installs, Some(12.0));
    assert_eq!(a[0].author, None);
    assert_eq!(a[0].homepage.as_deref(), Some("https://h"));
    assert_eq!(a[1].installs, None, "`typeof installs === \"number\"`");
    assert!(types::available_from_json(&json!({})).is_empty());

    assert_eq!(types::sessions_from_json(&json!({"error": "x"})), None);
    let rows =
        types::sessions_from_json(&json!([{"id": "a", "cwd": "/x"}, {"cwd": "/w"}, 5])).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(types::pick_session(Some(&rows), "/x").as_deref(), Some("a"));
    // The first match wins, even without an id.
    assert_eq!(types::pick_session(Some(&rows), "/w"), None);
    assert_eq!(types::pick_session(Some(&rows), "/none"), None);
    // No workspace, no session.
    assert_eq!(types::pick_session(Some(&rows), ""), None);
    assert_eq!(types::pick_session(None, "/x"), None);
}

// ---- the requests and their answers (usePlugins.ts) --------------------------------

#[test]
fn the_requests_are_the_hooks() {
    let r = request::list(CWD, Some("s 1"));
    assert_eq!(r.method, "GET");
    assert_eq!(r.url, "/api/plugins?cwd=%2Fw%2Fproj&sessionId=s+1");
    assert_eq!(request::list("", None).url, "/api/plugins?");
    assert_eq!(request::list("", Some("x")).url, "/api/plugins?sessionId=x");
    assert_eq!(
        request::list(CWD, Some("")).url,
        "/api/plugins?cwd=%2Fw%2Fproj"
    );
    assert_eq!(request::sessions().url, "/api/sessions");
    assert_eq!(request::available().url, "/api/plugins/available");

    let t = request::toggle(Scope::Project, CWD, "a@m", false);
    assert_eq!(t.method, "POST");
    assert_eq!(t.url, "/api/plugins");
    assert_eq!(
        std::str::from_utf8(t.body.as_deref().unwrap()).unwrap(),
        r#"{"kind":"toggle","scope":"project","cwd":"/w/proj","pluginId":"a@m","enabled":false}"#
    );
    assert_eq!(
        t.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );

    let rl = request::reload("a/b c");
    assert_eq!(rl.method, "POST");
    assert_eq!(rl.url, "/api/plugins/reload?sessionId=a%2Fb%20c");
    assert_eq!(rl.body, None);
    assert!(rl.headers.is_empty());

    let i = request::install("a/b", "/plugin install x@y");
    assert_eq!(i.method, "POST");
    assert_eq!(i.url, "/api/sessions/a%2Fb/input");
    assert_eq!(
        std::str::from_utf8(i.body.as_deref().unwrap()).unwrap(),
        r#"{"text":"/plugin install x@y"}"#
    );
}

#[test]
fn the_answers_are_read_as_the_hook_reads_them() {
    assert_eq!(
        data::read_list(&res(400, "{\"error\":\"unknown cwd\"}")),
        Err("HTTP 400".into())
    );
    assert!(data::read_list(&res(200, "{\"scopes\":[]}")).is_ok());
    // One leading BOM is dropped, as `res.json()` does.
    assert!(data::read_list(&res(200, "\u{feff}{\"scopes\":[]}")).is_ok());
    assert!(
        data::read_list(&res(200, "nope"))
            .unwrap_err()
            .contains("JSON")
    );
    assert_eq!(data::read_available(&res(500, "")), Err("HTTP 500".into()));
    assert_eq!(
        data::read_available(&res(
            200,
            "{\"plugins\":[{\"name\":\"n\",\"marketplace\":\"m\"}]}"
        ))
        .unwrap()
        .len(),
        1
    );
    // The sessions read takes the JSON whatever the status.
    assert_eq!(data::read_sessions(&res(500, "{}")), Ok(None));
    assert_eq!(
        data::read_sessions(&res(500, "[{\"id\":\"s\",\"cwd\":\"/w\"}]")),
        Ok(Some(vec![SessionRow {
            id: Some("s".into()),
            cwd: Some("/w".into())
        }]))
    );
    assert_eq!(data::read_sessions(&res(200, "[]")), Ok(Some(vec![])));

    assert_eq!(data::read_reply(&res(200, "{\"ok\":true}")), Reply::Ok);
    assert_eq!(
        data::read_reply(&res(422, "{\"error\":\"/p doesn't load\"}")),
        Reply::Failed("/p doesn't load".into())
    );
    assert_eq!(
        data::read_reply(&res(500, "")),
        Reply::Failed("HTTP 500".into())
    );
    assert_eq!(
        data::read_reply(&res(400, "{\"error\":null}")),
        Reply::Failed("HTTP 400".into())
    );
    assert_eq!(
        data::read_reply(&res(400, "{\"error\":7}")),
        Reply::Failed("7".into())
    );
    assert_eq!(
        data::rejection_message("TypeError: fetch failed"),
        "fetch failed"
    );
    assert_eq!(data::rejection_message("boom"), "boom");
}

// ---- the page model -------------------------------------------------------------------

#[test]
fn mounting_asks_the_sessions_reads_the_list_without_one_and_the_catalog() {
    let (p, outs) = PluginsPage::mount(CWD);
    assert_eq!(
        outs,
        vec![
            Out::Sessions { ticket: 1 },
            Out::List {
                cwd: CWD.into(),
                session_id: None,
                after: After::Nothing
            },
            Out::Available,
        ]
    );
    assert!(p.loading && p.available_loading);
    assert_eq!(p.scope, Scope::User);
    assert_eq!(p.catalog_count(), "loading\u{2026}");
}

#[test]
fn a_found_session_rereads_the_list_with_it_and_none_doesnt() {
    let (mut p, _) = PluginsPage::mount(CWD);
    let outs = p.sessions_settled(
        1,
        Ok(Some(vec![
            SessionRow {
                id: Some("other".into()),
                cwd: Some("/elsewhere".into()),
            },
            SessionRow {
                id: Some(SID.into()),
                cwd: Some(CWD.into()),
            },
        ])),
    );
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::Nothing
        }]
    );
    assert_eq!(p.session_id.as_deref(), Some(SID));
    // The same session again: nothing.
    assert!(
        p.sessions_settled(
            1,
            Ok(Some(vec![SessionRow {
                id: Some(SID.into()),
                cwd: Some(CWD.into())
            }]))
        )
        .is_empty()
    );

    let (mut q, _) = PluginsPage::mount(CWD);
    assert!(q.sessions_settled(1, Ok(Some(vec![]))).is_empty());
    assert!(q.sessions_settled(1, Ok(None)).is_empty());
    assert!(q.sessions_settled(1, Err("boom".into())).is_empty());
    assert_eq!(q.session_id, None);
    // A session that went away drops it and re-reads.
    let outs = p.sessions_settled(1, Err("x".into()));
    assert_eq!(p.session_id, None);
    assert_eq!(outs.len(), 1);
}

#[test]
fn a_read_shows_loading_clears_the_error_and_a_failure_keeps_the_data() {
    let mut p = loaded(
        Listing {
            scopes: three(json!({"a@m": true}), json!({}), json!({})),
            ..Default::default()
        },
        vec![],
    );
    assert!(!p.loading);
    p.list_settled(CWD, Err("HTTP 400".into()), After::Nothing);
    assert_eq!(p.error.as_deref(), Some("HTTP 400"));
    assert_eq!(p.scopes.len(), 3, "the last data stays");
    let outs = p.refresh();
    assert!(p.loading);
    assert_eq!(p.error, None);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::Nothing
        }]
    );
}

#[test]
fn the_catalog_read_keeps_error_and_says_couldnt_load() {
    let mut p = loaded(Listing::default(), vec![avail("a", "m", None)]);
    assert_eq!(p.catalog_count(), "1 of 1");
    assert_eq!(p.refresh_available(), vec![Out::Available]);
    assert!(p.available_loading);
    p.available_settled(Err("EACCES: permission denied".into()));
    assert!(p.available.is_empty());
    assert!(!p.available_loading);
    assert_eq!(
        p.available_error.as_deref(),
        Some("EACCES: permission denied")
    );
    assert_eq!(p.catalog_count(), "couldn't load");
}

#[test]
fn a_toggle_writes_the_other_state_in_the_active_scope() {
    let mut p = loaded(
        Listing {
            scopes: three(json!({"a@m": true, "l@m": ["1"]}), json!({}), json!({})),
            installed: vec![inst("a", Some("a@m"))],
            ..Default::default()
        },
        vec![],
    );
    assert!(p.enabled_here("a@m"));
    assert!(!p.enabled_here("l@m"), "a version list is off");
    assert_eq!(
        p.toggle("a@m"),
        vec![Out::Toggle {
            scope: Scope::User,
            cwd: CWD.into(),
            plugin_id: "a@m".into(),
            enabled: false
        }]
    );
    assert_eq!(
        p.toggle("l@m"),
        vec![Out::Toggle {
            scope: Scope::User,
            cwd: CWD.into(),
            plugin_id: "l@m".into(),
            enabled: true
        }]
    );
    p.set_scope(Scope::Project);
    assert!(!p.enabled_here("a@m"));
    assert_eq!(
        p.toggle("a@m"),
        vec![Out::Toggle {
            scope: Scope::Project,
            cwd: CWD.into(),
            plugin_id: "a@m".into(),
            enabled: true
        }]
    );
}

#[test]
fn a_refused_toggle_shows_its_error_until_a_toggle_succeeds() {
    let mut p = loaded(
        Listing {
            scopes: three(json!({}), json!({}), json!({})),
            ..Default::default()
        },
        vec![],
    );
    assert!(p.toggle_settled(Reply::Failed("refused".into())).is_empty());
    assert_eq!(p.toggle_error.as_deref(), Some("refused"));
    assert!(p.toggle_settled(Reply::Rejected("lost".into())).is_empty());
    assert_eq!(p.toggle_error.as_deref(), Some("lost"));
    // Ok: re-read first, then clear.
    let outs = p.toggle_settled(Reply::Ok);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::Toggled
        }]
    );
    assert_eq!(p.toggle_error.as_deref(), Some("lost"));
    // A plain read doesn't clear it (the parse error didn't change).
    p.list_settled(CWD, Ok(p_listing(&p)), After::Nothing);
    assert_eq!(p.toggle_error.as_deref(), Some("lost"));
    // The toggle's read does, whatever it answered.
    p.list_settled(CWD, Err("HTTP 500".into()), After::Toggled);
    assert_eq!(p.toggle_error, None);
}

fn p_listing(p: &PluginsPage) -> Listing {
    Listing {
        scopes: p.scopes.clone(),
        managed_plugins: p.managed_plugins.clone(),
        installed: p.installed.clone(),
        installed_live: p.installed_live,
        installed_error: p.installed_error.clone(),
        plugin_errors: p.plugin_errors.clone(),
        managed_not_read: None,
    }
}

#[test]
fn a_scope_switch_clears_the_toggle_error() {
    let mut p = loaded(Listing::default(), vec![]);
    p.toggle_settled(Reply::Failed("refused".into()));
    p.set_scope(Scope::Local);
    assert_eq!(p.scope, Scope::Local);
    assert_eq!(p.toggle_error, None);
}

// U21p6i4: the active workspace's root moves under the mounted page.

#[test]
fn a_new_root_looks_the_session_up_and_reads_the_list_again() {
    let moved = "/w/moved";
    let mut p = loaded(
        Listing {
            scopes: three(json!({"a@m": true}), json!({}), json!({})),
            ..Default::default()
        },
        vec![avail("x", "m", None)],
    );
    p.set_scope(Scope::Local);
    p.toggle_open("a@m");
    p.set_draft("x@m");
    p.toggle_settled(Reply::Failed("refused".into()));
    assert!(p.set_cwd(CWD).is_empty(), "the same root does nothing");
    assert_eq!(p.toggle_error.as_deref(), Some("refused"));
    let old = p.refresh();

    let outs = p.set_cwd(moved);
    assert_eq!(
        outs,
        vec![
            Out::Sessions { ticket: 2 },
            Out::List {
                cwd: moved.into(),
                session_id: Some(SID.into()),
                after: After::Nothing
            },
        ]
    );
    assert_eq!(p.cwd(), moved);
    assert!(p.loading);
    assert_eq!(p.toggle_error, None, "toggleErrorCtx sees another cwd");
    assert_eq!(p.scope, Scope::Local);
    // GF420: the other root's rows and what was open in them go.
    assert!(p.scopes.is_empty() && p.open.is_empty() && p.markets().is_none());
    assert_eq!(p.draft, "x@m");
    assert_eq!(p.available.len(), 1, "the catalog isn't read again");

    // The old root's lookup is dropped (`cancelled`).
    assert!(
        p.sessions_settled(
            1,
            Ok(Some(vec![SessionRow {
                id: Some("stale".into()),
                cwd: Some(moved.into()),
            }]))
        )
        .is_empty()
    );
    assert_eq!(p.session_id.as_deref(), Some(SID));
    // The old root's list: its answer is dropped, its `finally` and its
    // follow-up run.
    p.toggle_settled(Reply::Failed("refused again".into()));
    let [Out::List { cwd, .. }] = &old[..] else {
        panic!("{old:?}")
    };
    p.list_settled(cwd, Err("HTTP 500".into()), After::Toggled);
    assert_eq!(p.error, None);
    assert!(!p.loading);
    assert_eq!(p.toggle_error, None);
    // The new root's lookup finds another session, which reads again.
    let outs = p.sessions_settled(
        2,
        Ok(Some(vec![SessionRow {
            id: Some("sess-2".into()),
            cwd: Some(moved.into()),
        }])),
    );
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: moved.into(),
            session_id: Some("sess-2".into()),
            after: After::Nothing
        }]
    );
    p.list_settled(moved, Ok(Listing::default()), After::Nothing);
    assert!(p.scopes.is_empty());
    assert!(p.open.is_empty(), "its row left the list");
}

#[test]
fn the_toggle_error_drops_once_the_active_file_loads_again() {
    let broken = |e: Option<&str>| {
        let mut s = three(json!({}), json!({}), json!({}));
        s[0].parse_error = e.map(str::to_owned);
        Listing {
            scopes: s,
            ..Default::default()
        }
    };
    let mut p = loaded(broken(Some("bad")), vec![]);
    p.toggle_settled(Reply::Failed("refused".into()));
    // Still broken: kept.
    p.list_settled(CWD, Ok(broken(Some("bad"))), After::Nothing);
    assert_eq!(p.toggle_error.as_deref(), Some("refused"));
    // Another reason, still broken: kept.
    p.list_settled(CWD, Ok(broken(Some("worse"))), After::Nothing);
    assert_eq!(p.toggle_error.as_deref(), Some("refused"));
    // Loads again: dropped.
    p.list_settled(CWD, Ok(broken(None)), After::Nothing);
    assert_eq!(p.toggle_error, None);
}

#[test]
fn reload_needs_a_session_and_an_ok_rereads() {
    let (mut p, _) = PluginsPage::mount(CWD);
    assert!(p.reload().is_empty());
    assert_eq!(p.reload_title(), "Start a session to enable reload");
    let mut p = loaded(Listing::default(), vec![]);
    assert_eq!(p.reload_title(), "Reload plugins from disk");
    assert_eq!(
        p.reload(),
        vec![Out::Reload {
            session_id: SID.into()
        }]
    );
    assert!(p.reload_settled(Ok(false)).is_empty());
    assert!(p.reload_settled(Err("x".into())).is_empty());
    assert_eq!(p.reload_settled(Ok(true)).len(), 1);
}

#[test]
fn the_install_form_sends_the_composed_ref_and_clears_on_ok() {
    let mut p = loaded(Listing::default(), vec![]);
    assert!(!p.can_install(), "an empty ref");
    p.set_marketplace_source("acme/plugins");
    assert!(!p.can_install(), "a source alone");
    p.set_draft("  dataviz ");
    assert!(p.can_install());
    let outs = p.submit_install();
    assert_eq!(
        outs,
        vec![Out::Install {
            session_id: SID.into(),
            text: "/plugin install dataviz --marketplace acme/plugins".into(),
            origin: Origin::Form {
                composed: "dataviz --marketplace acme/plugins".into()
            }
        }]
    );
    assert!(p.submitting);
    assert!(!p.can_install(), "while sending");
    assert!(p.submit_install().is_empty());
    let origin = Origin::Form {
        composed: "dataviz --marketplace acme/plugins".into(),
    };
    let outs = p.install_settled(origin, Reply::Ok);
    assert_eq!(
        outs,
        [2000, 5000, 10000]
            .into_iter()
            .map(|ms| Out::RefreshLater {
                ms,
                cwd: CWD.into(),
                session_id: Some(SID.into())
            })
            .collect::<Vec<_>>()
    );
    assert!(!p.submitting);
    assert_eq!(
        p.status,
        Some(Status {
            ok: true,
            msg: types::sent_message("dataviz --marketplace acme/plugins")
        })
    );
    assert_eq!(p.draft, "");
    assert_eq!(p.marketplace_source, "");
}

#[test]
fn a_refused_install_shows_its_error_and_keeps_the_fields() {
    let mut p = loaded(Listing::default(), vec![]);
    p.set_draft("x@y");
    p.submit_install();
    let outs = p.install_settled(
        Origin::Form {
            composed: "x@y".into(),
        },
        Reply::Failed("session not found".into()),
    );
    assert!(outs.is_empty(), "no re-reads");
    assert_eq!(
        p.status,
        Some(Status {
            ok: false,
            msg: "session not found".into()
        })
    );
    assert_eq!(p.draft, "x@y");
    // A new submit clears the status first.
    p.submit_install();
    assert_eq!(p.status, None);
    // A lost connection too: its error, the fields, the button back.
    assert!(
        p.install_settled(
            Origin::Form {
                composed: "x@y".into()
            },
            Reply::Rejected("x".into())
        )
        .is_empty()
    );
    assert!(!p.submitting && p.can_install());
    assert_eq!(p.status.as_ref().unwrap().msg, "x");
    assert_eq!(p.draft, "x@y");
}

/// GF764: a catalog row whose install was lost says so and can be clicked
/// again.
#[test]
fn a_catalog_install_that_is_lost_frees_its_row() {
    let mut p = loaded(Listing::default(), vec![]);
    p.install_from_catalog("x@y");
    assert_eq!(p.installing.as_deref(), Some("x@y"));
    p.install_settled(Origin::Catalog, Reply::Rejected("connection lost".into()));
    assert_eq!(p.installing, None);
    assert_eq!(p.status.as_ref().unwrap().msg, "x@y: connection lost");
}

#[test]
fn without_a_session_the_form_is_disabled_and_the_catalog_too() {
    let (mut p, _) = PluginsPage::mount(CWD);
    p.list_settled(CWD, Ok(Listing::default()), After::Nothing);
    p.set_draft("x@y");
    assert!(!p.can_install());
    assert!(p.submit_install().is_empty());
    assert!(p.install_from_catalog("x@y").is_empty());
    assert_eq!(p.install_title(), "Open a session first");
    assert_eq!(p.catalog_install_title("x@y"), "Open a session first");
    assert_eq!(
        p.installed_heading(),
        "Installed plugins (open a session for live data)"
    );
    let q = loaded(Listing::default(), vec![]);
    assert_eq!(q.installed_heading(), "Installed plugins ");
    assert_eq!(q.install_title(), "Install with Claude Code");
    assert_eq!(q.catalog_install_title("x@y"), "Install x@y");
}

#[test]
fn a_catalog_install_sends_its_ref_and_shows_sending_until_any_answer() {
    let mut p = loaded(Listing::default(), vec![avail("x", "y", None)]);
    let outs = p.install_from_catalog("x@y");
    assert_eq!(
        outs,
        vec![Out::Install {
            session_id: SID.into(),
            text: "/plugin install x@y".into(),
            origin: Origin::Catalog
        }]
    );
    assert_eq!(p.installing.as_deref(), Some("x@y"));
    assert!(
        p.install_from_catalog("x@y").is_empty(),
        "disabled while sending"
    );
    // A refusal says so, by its plugin, and "Sending…" goes.
    assert!(
        p.install_settled(Origin::Catalog, Reply::Failed("nope".into()))
            .is_empty()
    );
    assert_eq!(p.installing, None);
    let status = p.status.clone().unwrap();
    assert_eq!((status.ok, status.msg.as_str()), (false, "x@y: nope"));
    p.install_from_catalog("x@y");
    assert_eq!(p.install_settled(Origin::Catalog, Reply::Ok).len(), 3);
    assert_eq!(p.installing, None);
}

#[test]
fn the_ref_warning_says_it_still_sends() {
    let mut p = loaded(Listing::default(), vec![]);
    assert_eq!(p.ref_warning(), None);
    p.set_draft("my plugin");
    assert_eq!(
        p.ref_warning().as_deref(),
        Some("A plugin reference can't contain spaces. It will still send as typed.")
    );
    p.set_draft("ok");
    p.set_marketplace_source("o/r");
    assert_eq!(p.ref_warning(), None, "the flag form is fine");
}

#[test]
fn category_chips_toggle_and_all_clears() {
    let mut p = loaded(
        Listing::default(),
        vec![avail("a", "m", Some("x")), avail("b", "m", Some("y"))],
    );
    assert_eq!(p.categories(), ["x", "y"]);
    p.pick_category(Some("x"));
    assert_eq!(p.category.as_deref(), Some("x"));
    assert_eq!(p.catalog_count(), "1 of 2");
    p.pick_category(Some("y"));
    assert_eq!(p.category.as_deref(), Some("y"));
    p.pick_category(Some("y"));
    assert_eq!(p.category, None, "the same chip again");
    p.pick_category(Some("x"));
    p.pick_category(None);
    assert_eq!(p.category, None);
    p.set_query("B");
    assert_eq!(p.catalog_count(), "1 of 2");
}

#[test]
fn a_catalog_entry_is_installed_when_its_ref_is_a_merged_id() {
    let p = loaded(
        Listing {
            scopes: three(json!({"c@m": ["1"]}), json!({}), json!({})),
            installed: vec![inst("a", Some("a@m")), inst("b", None)],
            ..Default::default()
        },
        vec![],
    );
    assert!(p.is_installed_ref("a@m"));
    assert!(p.is_installed_ref("c@m"), "a configured id counts too");
    assert!(!p.is_installed_ref("b"));
    assert!(!p.is_installed_ref("d@m"));
}

#[test]
fn the_user_settings_error_and_the_rows_open_state() {
    let mut s = three(json!({}), json!({}), json!({}));
    s[0].parse_error = Some("bad".into());
    let mut p = loaded(
        Listing {
            scopes: s,
            ..Default::default()
        },
        vec![],
    );
    assert_eq!(
        p.user_settings_error(),
        Some(("/p/user.json".into(), "bad".into()))
    );
    assert_eq!(
        types::install_settings_invalid("/p/user.json", "bad"),
        "Installs are recorded in /p/user.json, which doesn't load (bad). Fix it first, or the plugin won't be enabled."
    );
    p.toggle_open("a");
    assert!(p.open.contains("a"));
    p.toggle_open("a");
    assert!(!p.open.contains("a"));
    p.toggle_help();
    assert!(p.help_open);
    assert_eq!(p.chat_link(), vec![Out::Navigate("/".into())]);
    assert_eq!(
        p.open_homepage("https://h"),
        vec![Out::External("https://h".into())]
    );
}

#[test]
fn the_banner_and_headings_read_as_the_page() {
    assert_eq!(
        types::settings_invalid_title(Scope::Local),
        "Local settings file doesn't load"
    );
    assert_eq!(
        types::settings_invalid_body("Unexpected token"),
        "Unexpected token. Plugins and marketplaces in this scope are shown empty, and enabling, disabling, adding a marketplace or changing plugin options here is refused until the file is fixed \u{2014} Claudius won't overwrite it."
    );
    assert_eq!(types::load_errors_heading(1), "Plugin load error (1)");
    assert_eq!(types::load_errors_heading(2), "Plugin load errors (2)");
    assert_eq!(Scope::ALL.map(Scope::label), ["User", "Project", "Local"]);
    assert_eq!(Scope::parse("local"), Some(Scope::Local));
    assert_eq!(Scope::parse("managed"), None);
}

// ---- the options form (U13p1): plugin-config.ts and PluginOptionsForm ----------------

const OPTBOT: &str = "optbot@test-mkt";

fn opt(v: Value) -> ConfigOption {
    ConfigOption::from_json(&v).expect("an option")
}

fn values(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// The page over a live `optbot` with these options, the scopes'
/// `pluginConfigs` as given, its row open.
fn with_options(user_config: Value, configs: [Value; 3]) -> PluginsPage {
    let mut scopes = three(json!({ OPTBOT: true }), json!({}), json!({}));
    for (s, c) in scopes.iter_mut().zip(configs) {
        s.plugin_configs = c;
    }
    let mut p = loaded(
        Listing {
            scopes,
            installed: vec![InstalledPlugin {
                user_config: user_config.as_array().cloned().unwrap(),
                ..inst("optbot", Some(OPTBOT))
            }],
            ..Default::default()
        },
        Vec::new(),
    );
    p.toggle_open(OPTBOT);
    p
}

fn all_kinds() -> Value {
    json!([
        {"name": "flag", "type": "boolean", "default": true},
        {"name": "mode", "type": "enum", "title": "Mode", "default": "b", "options": ["a", "b", ""]},
        {"name": "count", "type": "number", "default": 5},
        {"name": "label", "type": "string", "description": "A label."},
        {"name": "token", "type": "string", "title": "API token", "default": "hunter2", "sensitive": true}
    ])
}

fn set_option(name: &str, value: Option<Value>, scope: Scope, form: u64) -> Out {
    Out::SetOption {
        scope,
        cwd: CWD.into(),
        plugin_id: OPTBOT.into(),
        name: name.into(),
        value,
        form,
    }
}

#[test]
fn a_user_config_entry_reads_as_the_form_reads_it() {
    let o = opt(
        json!({"name": "track", "type": "enum", "title": "Track", "description": "Which one.",
                   "default": "auto", "options": ["auto", "transform"], "sensitive": false}),
    );
    assert_eq!(
        o,
        ConfigOption {
            name: "track".into(),
            kind: OptionKind::Enum,
            title: Some("Track".into()),
            description: Some("Which one.".into()),
            default: Some(json!("auto")),
            options: vec!["auto".into(), "transform".into()],
            sensitive: false,
        }
    );
    assert_eq!(o.label(), "Track");
    assert_eq!(o.description(), Some("Which one."));
    // `o.title ?? o.name`, `o.description &&`.
    let bare = opt(json!({"name": "xray", "type": "boolean", "description": ""}));
    assert_eq!(bare.label(), "xray");
    assert_eq!(bare.description(), None);
    assert_eq!(bare.default, None);
    assert_eq!(bare.kind, OptionKind::Boolean);
    // `array` is its own kind (CC 2.1.334); `string` and anything else are Text.
    assert_eq!(
        opt(json!({"name": "n", "type": "array"})).kind,
        OptionKind::Array
    );
    for t in ["string", "weird"] {
        assert_eq!(
            opt(json!({"name": "n", "type": t})).kind,
            OptionKind::Text,
            "{t}"
        );
    }
    assert_eq!(opt(json!({"name": "n"})).kind, OptionKind::Text);
    assert_eq!(
        opt(json!({"name": "n", "type": "number"})).kind,
        OptionKind::Number
    );
    // `if (o.sensitive)`.
    assert!(opt(json!({"name": "n", "sensitive": true})).sensitive);
    assert!(!opt(json!({"name": "n", "sensitive": null})).sensitive);
    // No name, no row.
    assert_eq!(ConfigOption::from_json(&json!({"type": "string"})), None);
    assert_eq!(
        options::parse_options(&[json!({"name": "a"}), json!("x"), json!({"name": "b"})])
            .iter()
            .map(|o| o.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
}

// plugin-config.test.ts: "readPluginOptions (G3)".
#[test]
fn read_plugin_options_is_the_plugins_options_map_or_empty() {
    let pc = json!({"foo@mp": {"options": {"a": 1, "b": "x"}, "mcpServers": {"s": {"k": "v"}}}});
    assert_eq!(
        options::read_plugin_options(&pc, "foo@mp"),
        values(json!({"a": 1, "b": "x"}))
    );
    assert!(options::read_plugin_options(&json!({}), "foo@mp").is_empty());
    assert!(options::read_plugin_options(&Value::Null, "foo@mp").is_empty());
    assert!(options::read_plugin_options(&pc, "bar@mp").is_empty());
    assert!(
        options::read_plugin_options(&json!({"foo@mp": {"options": [1]}}), "foo@mp").is_empty()
    );
    assert!(options::read_plugin_options(&json!({"foo@mp": "x"}), "foo@mp").is_empty());
}

// plugin-config.test.ts: "currentOptionValue (CC 2.1.295 parity)".
#[test]
fn current_option_value_is_the_own_key_then_the_default() {
    let ctor = opt(json!({"name": "constructor", "default": true}));
    assert_eq!(
        options::current_option_value(&values(json!({})), &ctor),
        Some(&json!(true))
    );
    assert_eq!(
        options::current_option_value(&values(json!({"constructor": false})), &ctor),
        Some(&json!(false))
    );
    let to_string = opt(json!({"name": "toString", "default": "x"}));
    assert_eq!(
        options::current_option_value(&values(json!({})), &to_string),
        Some(&json!("x"))
    );
    for name in ["valueOf", "hasOwnProperty", "__proto__", "isPrototypeOf"] {
        assert_eq!(
            options::current_option_value(&values(json!({})), &opt(json!({ "name": name }))),
            None,
            "{name}"
        );
    }
    let track = opt(json!({"name": "track", "default": "auto"}));
    assert_eq!(
        options::current_option_value(&values(json!({"track": "transform"})), &track),
        Some(&json!("transform"))
    );
    assert_eq!(
        options::current_option_value(&values(json!({})), &track),
        Some(&json!("auto"))
    );
    // The round trip through `setPluginOption` and `readPluginOptions`.
    let set =
        claudius_core::plugins::set_plugin_option(None, OPTBOT, "constructor", Some(&json!(false)))
            .map(Value::Object)
            .unwrap();
    assert_eq!(
        options::current_option_value(&options::read_plugin_options(&set, OPTBOT), &ctor),
        Some(&json!(false))
    );
    let cleared =
        claudius_core::plugins::set_plugin_option(Some(&set), OPTBOT, "constructor", None);
    assert_eq!(cleared, None);
    assert_eq!(
        options::current_option_value(&options::read_plugin_options(&Value::Null, OPTBOT), &ctor),
        Some(&json!(true))
    );
}

#[test]
fn each_option_type_draws_its_control_with_the_value_or_the_default() {
    let none = values(json!({}));
    // A checkbox: `val === true`.
    let flag = opt(json!({"name": "flag", "type": "boolean", "default": true}));
    assert_eq!(
        options::control(&flag, &none),
        Control::Checkbox { checked: true }
    );
    assert_eq!(
        options::control(&flag, &values(json!({"flag": false}))),
        Control::Checkbox { checked: false }
    );
    assert_eq!(
        options::control(&flag, &values(json!({"flag": "true"}))),
        Control::Checkbox { checked: false }
    );
    assert_eq!(
        options::control(&opt(json!({"name": "flag", "type": "boolean"})), &none),
        Control::Checkbox { checked: false }
    );
    // A select: "(default)" first; a string value's option, else the first.
    let mode = opt(json!({"name": "mode", "type": "enum", "default": "b", "options": ["a", "b"]}));
    let labels: Vec<String> = vec!["(default)".into(), "a".into(), "b".into()];
    assert_eq!(
        options::control(&mode, &none),
        Control::Select {
            labels: labels.clone(),
            selected: 2
        }
    );
    assert_eq!(
        options::control(&mode, &values(json!({"mode": "a"}))),
        Control::Select {
            labels: labels.clone(),
            selected: 1
        }
    );
    for other in [json!("zzz"), json!(7), json!(null)] {
        assert_eq!(
            options::control(&mode, &values(json!({ "mode": other }))),
            Control::Select {
                labels: labels.clone(),
                selected: 0
            }
        );
    }
    // A number field: a number as JS prints it, else empty.
    let count = opt(json!({"name": "count", "type": "number", "default": 5}));
    assert_eq!(
        options::control(&count, &none),
        Control::Number { text: "5".into() }
    );
    assert_eq!(
        options::control(&count, &values(json!({"count": 1.5}))),
        Control::Number { text: "1.5".into() }
    );
    assert_eq!(
        options::control(&count, &values(json!({"count": 1e21}))),
        Control::Number {
            text: "1e+21".into()
        }
    );
    // `String(n)`, not Rust's or serde's print.
    assert_eq!(
        options::control(&count, &values(json!({"count": 0.000001}))),
        Control::Number {
            text: "0.000001".into()
        }
    );
    assert_eq!(
        options::control(&count, &values(json!({"count": 5.0}))),
        Control::Number { text: "5".into() }
    );
    assert_eq!(
        options::control(&count, &values(json!({"count": "5"}))),
        Control::Number {
            text: String::new()
        }
    );
    // A text field: a string, else empty (an array option too).
    let label = opt(json!({"name": "label", "type": "string", "default": "abc"}));
    assert_eq!(
        options::control(&label, &none),
        Control::Text { text: "abc".into() }
    );
    assert_eq!(
        options::control(&label, &values(json!({"label": "typed"}))),
        Control::Text {
            text: "typed".into()
        }
    );
    assert_eq!(
        options::control(&label, &values(json!({"label": 3}))),
        Control::Text {
            text: String::new()
        }
    );
    let list = opt(json!({"name": "list", "type": "array", "default": ["a", "b"]}));
    assert_eq!(
        options::control(&list, &none),
        Control::Array {
            text: "a, b".into()
        }
    );
    // A sensitive option of any type: the badge, no value.
    for t in ["string", "boolean", "enum", "number"] {
        let o = opt(json!({"name": "token", "type": t, "default": "hunter2", "sensitive": true}));
        assert_eq!(
            options::control(&o, &values(json!({"token": "sk-live-123"}))),
            Control::Sensitive,
            "{t}"
        );
    }
    assert_eq!(options::OPTIONS_HEADING, "Options");
    assert_eq!(options::SENSITIVE_BADGE, "sensitive \u{2014} set via CLI");
    assert_eq!(options::DEFAULT_LABEL, "(default)");
    assert_eq!(
        options::OPTION_ERROR_FALLBACK,
        "Failed to update plugin option."
    );
    assert_eq!(options::scope_tag(Scope::Local), "(local)");
}

#[test]
fn an_edit_sends_the_controls_value_or_a_clear() {
    // The checkbox: the other state.
    assert_eq!(options::checkbox_value(true), json!(false));
    assert_eq!(options::checkbox_value(false), json!(true));
    // The select: `e.target.value || undefined`.
    let mode = opt(json!({"name": "mode", "type": "enum", "options": ["a", "", "b"]}));
    assert_eq!(options::select_values(&mode), ["", "a", "", "b"]);
    assert_eq!(options::select_value(&mode, 0), None);
    assert_eq!(options::select_value(&mode, 1), Some(json!("a")));
    assert_eq!(options::select_value(&mode, 2), None);
    assert_eq!(options::select_value(&mode, 3), Some(json!("b")));
    assert_eq!(options::select_value(&mode, 4), None);
    // The text field: the text as typed (untrimmed), or a clear.
    assert_eq!(options::text_value(""), None);
    assert_eq!(options::text_value(" a b "), Some(json!(" a b ")));
    assert_eq!(options::text_value("0"), Some(json!("0")));
    // The number field: `Number(value)`, where the value of a
    // `type="number"` input is "" unless it is a valid floating-point
    // number.
    for (text, want) in [
        ("42", json!(42)),
        ("-7", json!(-7)),
        ("0", json!(0)),
        ("-0", json!(0)),
        ("007", json!(7)),
        ("1.5", json!(1.5)),
        (".5", json!(0.5)),
        ("-.5", json!(-0.5)),
        ("1e3", json!(1000)),
        ("1E+2", json!(100)),
        ("25e-1", json!(2.5)),
    ] {
        assert_eq!(options::number_value(text), Some(want), "{text}");
    }
    for text in [
        "", " ", "abc", "1.", "+1", " 1", "1 ", "1e", "e3", "1e+", "--1", "1.2.3", "0x10", "1,5",
        "Infinity", "NaN", "1e999", ".", "-",
    ] {
        assert_eq!(options::number_value(text), None, "{text:?}");
    }
    // The HTML Standard's valid floating-point number, on its own.
    for text in [
        "0", "-0", "12", "1.5", ".5", "-.5", "1e3", "1E+2", "25e-1", "1e999",
    ] {
        assert!(options::is_valid_float(text), "{text}");
    }
    for text in [
        "", "-", ".", "1.", "+1", "1e", "1e+", "1e-", "e3", "1e1.5", "1.2.3", " 1", "1 ", "0x10",
        "Infinity", "NaN", "1,5", "--1",
    ] {
        assert!(!options::is_valid_float(text), "{text:?}");
    }
    assert_eq!(
        claudius_agent::js::stringify(&options::number_value("42").unwrap()),
        "42"
    );
}

#[test]
fn the_plugin_config_request_is_the_hooks() {
    let r = request::plugin_config(
        Scope::Project,
        CWD,
        OPTBOT,
        "constructor",
        Some(&json!(false)),
    );
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "/api/plugins");
    assert_eq!(
        r.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        String::from_utf8(r.body.clone().unwrap().to_vec()).unwrap(),
        r#"{"kind":"plugin-config","scope":"project","cwd":"/w/proj","pluginId":"optbot@test-mkt","name":"constructor","value":false}"#
    );
    // `value: undefined` is left out by `JSON.stringify`.
    let clear = request::plugin_config(Scope::User, "", OPTBOT, "mode", None);
    assert_eq!(
        String::from_utf8(clear.body.clone().unwrap().to_vec()).unwrap(),
        r#"{"kind":"plugin-config","scope":"user","cwd":"","pluginId":"optbot@test-mkt","name":"mode"}"#
    );
    let n = request::plugin_config(Scope::Local, CWD, OPTBOT, "count", Some(&json!(1000)));
    assert!(
        String::from_utf8(n.body.unwrap().to_vec())
            .unwrap()
            .ends_with(r#""name":"count","value":1000}"#)
    );
}

#[test]
fn the_form_shows_for_an_open_row_with_options_in_the_active_scope() {
    let mut p = with_options(
        all_kinds(),
        [
            json!({ OPTBOT: {"options": {"flag": false, "label": "mine", "token": "sk-live-123"}} }),
            json!({ OPTBOT: {"options": {"mode": "a"}} }),
            json!({}),
        ],
    );
    let form = p.options_form(OPTBOT).expect("the form");
    assert_eq!(form.scope_tag, "(user)");
    assert_eq!(form.error, None);
    assert_eq!(
        form.rows,
        vec![
            OptionRow {
                name: "flag".into(),
                label: "flag".into(),
                description: None,
                control: Control::Checkbox { checked: false },
            },
            OptionRow {
                name: "mode".into(),
                label: "Mode".into(),
                description: None,
                control: Control::Select {
                    labels: vec!["(default)".into(), "a".into(), "b".into(), "".into()],
                    selected: 2,
                },
            },
            OptionRow {
                name: "count".into(),
                label: "count".into(),
                description: None,
                control: Control::Number { text: "5".into() },
            },
            OptionRow {
                name: "label".into(),
                label: "label".into(),
                description: Some("A label.".into()),
                control: Control::Text {
                    text: "mine".into()
                },
            },
            OptionRow {
                name: "token".into(),
                label: "API token".into(),
                description: None,
                control: Control::Sensitive,
            },
        ]
    );
    // The Project tab reads the project file's values.
    p.set_scope(Scope::Project);
    let form = p.options_form(OPTBOT).unwrap();
    assert_eq!(form.scope_tag, "(project)");
    assert_eq!(form.rows[0].control, Control::Checkbox { checked: true });
    assert_eq!(
        form.rows[1].control,
        Control::Select {
            labels: vec!["(default)".into(), "a".into(), "b".into(), "".into()],
            selected: 1,
        }
    );
    assert_eq!(
        form.rows[3].control,
        Control::Text {
            text: String::new()
        }
    );
    // A closed row has no form; nor a plugin without `userConfig`, nor one
    // with an empty one.
    p.toggle_open(OPTBOT);
    assert_eq!(p.options_form(OPTBOT), None);
    assert_eq!(p.form(OPTBOT), None);
    // Two installed entries of one id: the later one's options, as the
    // row shows the later one.
    let mut twice = with_options(all_kinds(), [json!({}), json!({}), json!({})]);
    let mut l = p_listing(&twice);
    l.installed.push(InstalledPlugin {
        user_config: vec![json!({"name": "only", "type": "boolean"})],
        ..inst("optbot", Some(OPTBOT))
    });
    twice.list_settled(CWD, Ok(l), After::Nothing);
    let names: Vec<String> = twice
        .options_form(OPTBOT)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["only"]);
    let mut bare = with_options(json!([]), [json!({}), json!({}), json!({})]);
    assert_eq!(bare.options_form(OPTBOT), None);
    assert!(bare.toggle_option(OPTBOT, "flag").is_empty());
    assert_eq!(bare.options_form("nobody@m"), None);
}

#[test]
fn a_checkbox_edit_posts_the_other_state_rereads_and_reads_it_back() {
    let mut p = with_options(all_kinds(), [json!({}), json!({}), json!({})]);
    let form = p.form(OPTBOT).unwrap().key;
    // Unset: the default (true), so the click sends false.
    assert_eq!(
        p.toggle_option(OPTBOT, "flag"),
        vec![set_option("flag", Some(json!(false)), Scope::User, form)]
    );
    // Ok: the list is read again, and nothing else changes before it lands.
    let outs = p.option_settled(OPTBOT, form, Reply::Ok);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::OptionSaved {
                plugin_id: OPTBOT.into(),
                form
            },
        }]
    );
    assert!(p.loading);
    let mut listing = p_listing(&p);
    listing.scopes[0].plugin_configs = json!({ OPTBOT: {"options": {"flag": false}} });
    p.list_settled(
        CWD,
        Ok(listing),
        After::OptionSaved {
            plugin_id: OPTBOT.into(),
            form,
        },
    );
    assert_eq!(
        p.options_form(OPTBOT).unwrap().rows[0].control,
        Control::Checkbox { checked: false }
    );
    // The same form: no remount for a re-read.
    assert_eq!(p.form(OPTBOT).unwrap().key, form);
    // And back.
    assert_eq!(
        p.toggle_option(OPTBOT, "flag"),
        vec![set_option("flag", Some(json!(true)), Scope::User, form)]
    );
    // Not a checkbox, not an option, a sensitive one: nothing.
    assert!(p.toggle_option(OPTBOT, "count").is_empty());
    assert!(p.toggle_option(OPTBOT, "nope").is_empty());
    assert!(p.toggle_option(OPTBOT, "token").is_empty());
    assert!(p.toggle_option("nobody@m", "flag").is_empty());
}

#[test]
fn a_refused_option_edit_shows_in_its_form_until_an_edit_succeeds() {
    let mut p = with_options(all_kinds(), [json!({}), json!({}), json!({})]);
    let form = p.form(OPTBOT).unwrap().key;
    let blocked = "/p/user.json doesn't load (x) \u{2014} fix it before Claudius can change plugins there. The file was not changed.";
    assert!(
        p.option_settled(OPTBOT, form, Reply::Failed(blocked.into()))
            .is_empty()
    );
    assert_eq!(p.form(OPTBOT).unwrap().error.as_deref(), Some(blocked));
    assert_eq!(
        p.options_form(OPTBOT).unwrap().error.as_deref(),
        Some(blocked)
    );
    // It isn't the toggle's error.
    assert_eq!(p.toggle_error, None);
    // The value shown is still the file's.
    assert_eq!(
        p.options_form(OPTBOT).unwrap().rows[0].control,
        Control::Checkbox { checked: true }
    );
    // A lost connection shows its message.
    assert!(
        p.option_settled(OPTBOT, form, Reply::Rejected("Failed to fetch".into()))
            .is_empty()
    );
    let lost = Some("Failed to fetch");
    assert_eq!(p.form(OPTBOT).unwrap().error.as_deref(), lost);
    p.option_settled(OPTBOT, form, Reply::Failed(blocked.into()));
    // A plain re-read keeps it.
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), After::Nothing);
    assert_eq!(p.form(OPTBOT).unwrap().error.as_deref(), Some(blocked));
    // The next ok edit clears it, once its re-read landed.
    let outs = p.option_settled(OPTBOT, form, Reply::Ok);
    assert_eq!(p.form(OPTBOT).unwrap().error.as_deref(), Some(blocked));
    let Out::List { after, .. } = outs[0].clone() else {
        panic!("{outs:?}")
    };
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), after);
    assert_eq!(p.form(OPTBOT).unwrap().error, None);
}

#[test]
fn the_form_remounts_per_scope_and_with_its_row() {
    let mut p = with_options(all_kinds(), [json!({}), json!({}), json!({})]);
    let first = p.form(OPTBOT).unwrap().key;
    p.option_settled(OPTBOT, first, Reply::Failed("refused".into()));
    // The same tab again: no remount, the error stays.
    p.set_scope(Scope::User);
    assert_eq!(
        p.form(OPTBOT),
        Some(&Form {
            key: first,
            error: Some("refused".into())
        })
    );
    // Another scope: a new form without the error (`key={scope}`).
    p.set_scope(Scope::Project);
    let second = p.form(OPTBOT).unwrap().key;
    assert_ne!(second, first);
    assert_eq!(p.form(OPTBOT).unwrap().error, None);
    // An answer to the unmounted form's edit doesn't reach the new one.
    assert!(
        p.option_settled(OPTBOT, first, Reply::Failed("late".into()))
            .is_empty()
    );
    assert_eq!(p.form(OPTBOT).unwrap().error, None);
    // Its ok still re-reads, and that re-read leaves the new form's error.
    p.option_settled(OPTBOT, second, Reply::Failed("refused again".into()));
    let outs = p.option_settled(OPTBOT, first, Reply::Ok);
    let Out::List { after, .. } = outs[0].clone() else {
        panic!("{outs:?}")
    };
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), after);
    assert_eq!(
        p.form(OPTBOT).unwrap().error.as_deref(),
        Some("refused again")
    );
    // An edit goes to the scope shown, under the mounted form.
    assert_eq!(
        p.toggle_option(OPTBOT, "flag"),
        vec![set_option(
            "flag",
            Some(json!(false)),
            Scope::Project,
            second
        )]
    );
    // Closing and opening the row: a new form again, the error gone.
    p.toggle_open(OPTBOT);
    p.toggle_open(OPTBOT);
    let third = p.form(OPTBOT).unwrap().key;
    assert!(third != second && third != first);
    assert_eq!(p.form(OPTBOT).unwrap().error, None);
    // The plugin's options leave the list (the session ended): the form
    // unmounts, and comes back new.
    p.option_settled(OPTBOT, third, Reply::Failed("refused".into()));
    let full = p_listing(&p);
    let mut without = full.clone();
    without.installed.clear();
    p.list_settled(CWD, Ok(without), After::Nothing);
    assert_eq!(p.form(OPTBOT), None);
    p.list_settled(CWD, Ok(full), After::Nothing);
    let fourth = p.form(OPTBOT).unwrap();
    assert_ne!(fourth.key, third);
    assert_eq!(fourth.error, None);
}

#[test]
fn open_rows_are_pruned_when_a_row_leaves_the_list() {
    let stay = "stay@test-mkt";
    let mut p = loaded(
        Listing {
            scopes: three(json!({ OPTBOT: true, stay: true }), json!({}), json!({})),
            installed: vec![
                InstalledPlugin {
                    user_config: all_kinds().as_array().cloned().unwrap(),
                    ..inst("optbot", Some(OPTBOT))
                },
                inst("stay", Some(stay)),
            ],
            ..Default::default()
        },
        Vec::new(),
    );
    p.toggle_open(OPTBOT);
    p.toggle_open(stay);
    let first = p.form(OPTBOT).unwrap().key;
    p.option_settled(OPTBOT, first, Reply::Failed("refused".into()));
    assert!(p.open.contains(OPTBOT));
    assert!(p.open.contains(stay));

    // A failed read keeps the last data, so open rows stay open.
    p.list_settled(CWD, Err("HTTP 500".into()), After::Nothing);
    assert!(p.open.contains(OPTBOT));
    assert!(p.open.contains(stay));
    assert_eq!(p.form(OPTBOT).unwrap().error.as_deref(), Some("refused"));

    // OPTBOT leaves the list completely (uninstalled and disabled in all
    // scopes); its `open` entry and options form are pruned, while `stay`
    // remains open.
    let full = p_listing(&p);
    let mut without_optbot = full.clone();
    without_optbot.installed.retain(|i| i.id() != OPTBOT);
    without_optbot.scopes[0].enabled_plugins.remove(OPTBOT);
    p.list_settled(CWD, Ok(without_optbot), After::Nothing);
    assert!(!p.open.contains(OPTBOT));
    assert_eq!(p.form(OPTBOT), None);
    assert!(p.open.contains(stay));

    // When OPTBOT comes back into the list, it starts closed (matching a
    // fresh `PluginRow` mount in React), and opening it mounts a fresh form.
    p.list_settled(CWD, Ok(full), After::Nothing);
    assert!(!p.open.contains(OPTBOT));
    assert_eq!(p.form(OPTBOT), None);
    assert!(p.open.contains(stay));

    p.toggle_open(OPTBOT);
    let reopened = p.form(OPTBOT).unwrap();
    assert_ne!(reopened.key, first);
    assert_eq!(reopened.error, None);
}

#[test]
fn a_select_pick_sends_the_choice_and_default_clears_it() {
    let mut p = with_options(
        all_kinds(),
        [
            json!({ OPTBOT: {"options": {"mode": "a"}} }),
            json!({}),
            json!({}),
        ],
    );
    let form = p.form(OPTBOT).unwrap().key;
    // "(default)", "a" (shown), "b", "".
    assert_eq!(
        p.pick_option(OPTBOT, "mode", 2),
        vec![set_option("mode", Some(json!("b")), Scope::User, form)]
    );
    assert_eq!(
        p.pick_option(OPTBOT, "mode", 0),
        vec![set_option("mode", None, Scope::User, form)]
    );
    // An empty choice clears too (`e.target.value || undefined`).
    assert_eq!(
        p.pick_option(OPTBOT, "mode", 3),
        vec![set_option("mode", None, Scope::User, form)]
    );
    // The one shown, or none: no change event.
    assert!(p.pick_option(OPTBOT, "mode", 1).is_empty());
    assert!(p.pick_option(OPTBOT, "mode", 4).is_empty());
    assert!(p.pick_option(OPTBOT, "flag", 1).is_empty());
}

#[test]
fn a_field_sends_on_blur_only_when_changed() {
    let mut p = with_options(all_kinds(), [json!({}), json!({}), json!({})]);
    let form = p.form(OPTBOT).unwrap().key;
    // The text field: unchanged empty blur skips the write; changed text sends.
    assert!(p.blur_option(OPTBOT, "label", "").is_empty());
    assert_eq!(
        p.blur_option(OPTBOT, "label", "hello world"),
        vec![set_option(
            "label",
            Some(json!("hello world")),
            Scope::User,
            form
        )]
    );
    // The number field: unchanged default "5" skips the write; changed number sends;
    // text that is no number or empty clears.
    assert!(p.blur_option(OPTBOT, "count", "5").is_empty());
    assert_eq!(
        p.blur_option(OPTBOT, "count", "12"),
        vec![set_option("count", Some(json!(12)), Scope::User, form)]
    );
    assert_eq!(
        p.blur_option(OPTBOT, "count", "12abc"),
        vec![set_option("count", None, Scope::User, form)]
    );
    assert_eq!(
        p.blur_option(OPTBOT, "count", ""),
        vec![set_option("count", None, Scope::User, form)]
    );
    // A number typed into the text field stays text.
    assert_eq!(
        p.blur_option(OPTBOT, "label", "12"),
        vec![set_option("label", Some(json!("12")), Scope::User, form)]
    );
    // Not a field, a sensitive option, a closed row: nothing.
    assert!(p.blur_option(OPTBOT, "flag", "x").is_empty());
    assert!(p.blur_option(OPTBOT, "mode", "x").is_empty());
    assert!(p.blur_option(OPTBOT, "token", "sk-live-123").is_empty());
    p.toggle_open(OPTBOT);
    assert!(p.blur_option(OPTBOT, "label", "x").is_empty());
}

// ---- the Marketplaces section (U13p2) ------------------------------------------------

fn body(r: &claudius_transport::Request) -> String {
    String::from_utf8(r.body.clone().unwrap().to_vec()).unwrap()
}

fn view(kind: &str, label: &str) -> Value {
    json!({"kind": kind, "label": label, "headerKeys": [], "hasHeadersHelper": false})
}

fn named(name: &str, kind: &str, label: &str) -> Value {
    json!({"name": name, "kind": kind, "label": label, "headerKeys": [], "hasHeadersHelper": false})
}

/// A page whose user scope lists one extra marketplace, one allowed and
/// two blocked sources; the project scope lists a legacy extra array.
fn with_markets() -> PluginsPage {
    let mut scopes = three(json!({}), json!({}), json!({}));
    scopes[0].extra_known_marketplaces = vec![named("acme-tools", "github", "acme/claude-plugins")];
    scopes[0].strict_known_marketplaces = vec![view("hostPattern", "*.corp.example")];
    scopes[0].blocked_marketplaces = vec![
        view("github", "shady/*"),
        view("url", "https://x.example/m.json"),
    ];
    scopes[1].extra_known_marketplaces = vec![json!({
        "name": "o/r", "kind": "legacy", "label": "o/r", "headerKeys": [],
        "hasHeadersHelper": false, "legacy": true
    })];
    scopes[1].legacy_extra = true;
    loaded(
        Listing {
            scopes,
            ..Default::default()
        },
        Vec::new(),
    )
}

fn market(scope: Scope, op: Op, mount: u64) -> Out {
    Out::Marketplace {
        scope,
        cwd: CWD.into(),
        op,
        mount,
    }
}

const WILDCARD: &str = "The \u{201c}owner/*\u{201d} wildcard only matches inside blocked/strict policy lists \u{2014} here it's taken literally and fails to clone. Name a single owner/repo instead.";

// plugin-ref-lint.ts:101-118.
#[test]
fn lint_marketplace_ref_refuses_spaces_and_the_wildcard_outside_policy_lists() {
    for ok in [
        "",
        "   ",
        "owner/repo",
        " owner/repo ",
        "https://x.example/m.json",
        "./local",
        "owner/*x",
        "*",
    ] {
        assert_eq!(
            marketplaces::lint_marketplace_ref(ok, false),
            None,
            "{ok:?}"
        );
    }
    for spaced in ["owner /repo", "a b", "a\tb", "a\u{a0}b", "owner/* x"] {
        assert_eq!(
            marketplaces::lint_marketplace_ref(spaced, false).as_deref(),
            Some("A marketplace reference can't contain spaces."),
            "{spaced:?}"
        );
        // Whitespace is refused in a policy list too.
        assert_eq!(
            marketplaces::lint_marketplace_ref(spaced, true).as_deref(),
            Some("A marketplace reference can't contain spaces."),
        );
    }
    for wild in ["owner/*", "  owner/*  ", "/*", "a/b/*"] {
        assert_eq!(
            marketplaces::lint_marketplace_ref(wild, false).as_deref(),
            Some(WILDCARD),
            "{wild:?}"
        );
        assert_eq!(marketplaces::lint_marketplace_ref(wild, true), None);
    }
}

// page.tsx:1136-1138.
#[test]
fn the_draft_source_is_the_kinds_object_over_the_trimmed_text() {
    assert_eq!(
        js_text(&marketplaces::draft_source(
            Kind::Github,
            "  acme/claude-plugins "
        )),
        r#"{"source":"github","repo":"acme/claude-plugins"}"#
    );
    assert_eq!(
        js_text(&marketplaces::draft_source(
            Kind::Url,
            " https://x.example/m.json\n"
        )),
        r#"{"source":"url","url":"https://x.example/m.json"}"#
    );
    assert_eq!(
        js_text(&marketplaces::draft_source(Kind::Github, "")),
        r#"{"source":"github","repo":""}"#
    );
    // Only a github ref is linted.
    assert_eq!(
        marketplaces::ref_lint(Kind::Github, "o/*").as_deref(),
        Some(WILDCARD)
    );
    assert_eq!(marketplaces::ref_lint(Kind::Url, "o/*"), None);
    assert_eq!(marketplaces::ref_lint(Kind::Url, "a b"), None);
    assert_eq!(Kind::ALL.map(Kind::as_str), ["github", "url"]);
    assert_eq!(Kind::default(), Kind::Github);
    assert_eq!(Kind::Github.placeholder(), "owner/repo");
    assert_eq!(Kind::Url.placeholder(), "https://\u{2026}/marketplace.json");
    assert_eq!([Kind::Github.index(), Kind::Url.index()], [0, 1]);
}

fn js_text(v: &Value) -> String {
    claudius_agent::js::stringify(v)
}

// The specs' inputs: cc-parity-2.1.295-marketplace-name,
// cc-parity-2.1.296-marketplace-reserved-name, test 2 of
// cc-parity-2.1.323-plugins.
#[test]
fn the_name_lint_gives_the_specs_messages_over_the_source_being_typed() {
    let lint = |name: &str, r: &str| marketplaces::name_lint(name, Kind::Github, r);
    // 2.1.295: a reserved Anthropic name, but for an anthropics/ repo.
    assert_eq!(
        lint("claude-plugins-official", "someone/repo").as_deref(),
        Some(
            "\u{201c}claude-plugins-official\u{201d} is reserved for Anthropic's official marketplace."
        )
    );
    assert_eq!(
        lint(
            "claude-plugins-official",
            "anthropics/claude-plugins-official"
        ),
        None
    );
    assert_eq!(
        lint(
            "claude-plugins-official",
            "  anthropics/claude-plugins-official "
        ),
        None
    );
    // The same repo text as a URL source isn't a github source.
    assert!(
        marketplaces::name_lint(
            "claude-plugins-official",
            Kind::Url,
            "anthropics/claude-plugins-official"
        )
        .is_some()
    );
    // 2.1.295: a name no ref can carry.
    assert_eq!(
        lint("my market", "someone/repo").as_deref(),
        Some(
            "\u{201c}my market\u{201d} can't be used as a marketplace name \u{2014} plugins are installed as <plugin>@<marketplace>, so use letters, digits, \u{201c}.\u{201d}, \u{201c}-\u{201d}, or \u{201c}_\u{201d} (starting with a letter or digit)."
        )
    );
    assert_eq!(lint("my-market", "someone/repo"), None);
    assert_eq!(lint("", "someone/repo"), None);
    // 2.1.296: Object.prototype's own keys, exactly.
    assert_eq!(
        lint("constructor", "someone/repo").as_deref(),
        Some(
            "\u{201c}constructor\u{201d} is reserved by Claude Code and can't be used as a marketplace name \u{2014} use another name."
        )
    );
    assert_eq!(
        lint("toString", "someone/repo").as_deref(),
        Some(
            "\u{201c}toString\u{201d} is reserved by Claude Code and can't be used as a marketplace name \u{2014} use another name."
        )
    );
    assert_eq!(lint("Constructor", "someone/repo"), None);
    // 2.1.323: the install-routing names are accepted again; the built-in
    // sources stay reserved.
    for name in ["gh", "pip", "npm"] {
        assert_eq!(lint(name, "acme/npm-plugins"), None, "{name}");
    }
    assert_eq!(
        lint("builtin", "acme/npm-plugins").as_deref(),
        Some("\u{201c}builtin\u{201d} is reserved for built-in plugins \u{2014} use another name.")
    );
}

// page.tsx:1194, :1224, :1242-1248, :1255.
#[test]
fn add_is_on_with_a_name_a_source_and_no_lint() {
    use marketplaces::can_add;
    assert!(can_add("my-market", Kind::Github, "someone/repo"));
    assert!(can_add(" my-market ", Kind::Url, "not even a url"));
    assert!(!can_add("", Kind::Github, "someone/repo"));
    assert!(!can_add("  ", Kind::Github, "someone/repo"));
    assert!(!can_add("my-market", Kind::Github, ""));
    assert!(!can_add("my-market", Kind::Github, " \t"));
    assert!(!can_add("my-market", Kind::Github, "someone/*"));
    assert!(can_add("my-market", Kind::Url, "someone/*"));
    assert!(!can_add("my market", Kind::Github, "someone/repo"));
    assert!(!can_add(
        "constructor",
        Kind::Url,
        "https://x.example/m.json"
    ));
    // The refusal wins over the ref lint in the one line.
    assert_eq!(
        marketplaces::ref_warning(Some("refused"), Kind::Github, "o/*").as_deref(),
        Some("refused")
    );
    assert_eq!(
        marketplaces::ref_warning(None, Kind::Github, "o/*").as_deref(),
        Some(WILDCARD)
    );
    assert_eq!(marketplaces::ref_warning(None, Kind::Github, "o/r"), None);
    assert_eq!(marketplaces::ref_warning(None, Kind::Url, "o/*"), None);
    // The note: once a source is typed, and not under the legacy line.
    assert!(marketplaces::shows_trust_note(false, "acme/claude-plugins"));
    assert!(!marketplaces::shows_trust_note(false, ""));
    assert!(!marketplaces::shows_trust_note(false, "  "));
    assert!(!marketplaces::shows_trust_note(true, "acme/claude-plugins"));
}

// page.tsx:1091-1117 over marketplace-settings.ts's views.
#[test]
fn a_source_row_reads_the_redacted_view() {
    let v = SourceView::from_json(&json!({
        "kind": "url", "label": "https://plugins.corp.example/marketplace.json",
        "headerKeys": ["Authorization", "X-Team"], "hasHeadersHelper": true
    }));
    assert_eq!(v.kind, "url");
    assert_eq!(
        v.shown_label(),
        "https://plugins.corp.example/marketplace.json"
    );
    assert_eq!(v.headers_mark().as_deref(), Some("\u{1f511} 2"));
    assert_eq!(
        v.headers_title(),
        "Auth headers: Authorization, X-Team (values hidden)"
    );
    assert!(v.has_headers_helper && !v.legacy);
    // One header is already a mark.
    let one = SourceView::from_json(&json!({
        "kind": "github", "label": "o/r", "headerKeys": ["Authorization"], "hasHeadersHelper": false
    }));
    assert_eq!(one.headers_mark().as_deref(), Some("\u{1f511} 1"));
    assert_eq!(
        one.headers_title(),
        "Auth headers: Authorization (values hidden)"
    );
    let plain = SourceView::from_json(&view("github", ""));
    assert_eq!(plain.shown_label(), "(empty)");
    assert_eq!(plain.headers_mark(), None);
    assert!(!plain.has_headers_helper && !plain.legacy);
    let legacy = ExtraView::from_json(&json!({
        "name": "o/r", "kind": "legacy", "label": "o/r", "headerKeys": [],
        "hasHeadersHelper": false, "legacy": true
    }));
    assert_eq!(legacy.name, "o/r");
    assert!(legacy.source.legacy);
    assert_eq!(legacy.source.kind, "legacy");
    // A row the route wouldn't send still draws.
    assert_eq!(SourceView::from_json(&json!({})), SourceView::default());
    assert_eq!(marketplaces::EMPTY_LABEL, "(empty)");
    assert_eq!(marketplaces::NONE, "None.");
    assert_eq!(marketplaces::HEADING, "Marketplaces");
    assert_eq!(marketplaces::EXTRA_TITLE, "Extra known marketplaces");
    assert_eq!(
        Policy::Strict.title(),
        "Allowed sources (strictKnownMarketplaces)"
    );
    assert_eq!(
        Policy::Blocked.title(),
        "Blocked sources (blockedMarketplaces)"
    );
    assert_eq!(
        marketplaces::LEGACY_LINE,
        "Legacy string entries present \u{2014} remove them above before adding named marketplaces."
    );
    assert_eq!(
        marketplaces::POLICY_NOTE,
        "The allowed/blocked lists are enterprise policy \u{2014} honored only from managed settings. Shown here read-only; remove clears a stale or legacy entry."
    );
    assert_eq!(
        marketplaces::INTRO,
        "Pre-register named marketplaces so plugin@name refs resolve. Rich source fields (auth headers, npm registries, monorepo paths) are preserved but edited in settings.json directly."
    );
    assert_eq!(marketplaces::HELPER_TITLE, "headersHelper command (hidden)");
    assert_eq!(
        (marketplaces::ADD_TITLE, marketplaces::REMOVE_TITLE),
        ("Add", "Remove")
    );
}

// usePlugins.ts:128-158.
#[test]
fn the_marketplace_requests_are_the_hooks() {
    let add = request::marketplaces(
        Scope::User,
        CWD,
        &Op::AddExtra {
            name: " npm ".into(),
            source: marketplaces::draft_source(Kind::Github, "acme/npm-plugins"),
        },
    );
    assert_eq!(add.method, "POST");
    assert_eq!(add.url, "/api/plugins");
    assert_eq!(
        add.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    // `{ kind, cwd, ...body }`: the cwd before the scope, the name as typed.
    assert_eq!(
        body(&add),
        r#"{"kind":"marketplaces","cwd":"/w/proj","scope":"user","op":"add-extra","name":" npm ","source":{"source":"github","repo":"acme/npm-plugins"}}"#
    );
    let url = request::marketplaces(
        Scope::Local,
        "",
        &Op::AddExtra {
            name: "m".into(),
            source: marketplaces::draft_source(Kind::Url, "https://x.example/m.json"),
        },
    );
    assert_eq!(
        body(&url),
        r#"{"kind":"marketplaces","cwd":"","scope":"local","op":"add-extra","name":"m","source":{"source":"url","url":"https://x.example/m.json"}}"#
    );
    let remove = request::marketplaces(
        Scope::Project,
        CWD,
        &Op::RemoveExtra {
            name: "acme-tools".into(),
        },
    );
    assert_eq!(
        body(&remove),
        r#"{"kind":"marketplaces","cwd":"/w/proj","scope":"project","op":"remove-extra","name":"acme-tools"}"#
    );
    let strict_expected = SourceView {
        kind: "hostPattern".into(),
        label: "*.corp.example".into(),
        header_keys: vec![],
        has_headers_helper: false,
        legacy: false,
    };
    let strict = request::marketplaces(
        Scope::User,
        CWD,
        &Op::RemovePolicy {
            list: Policy::Strict,
            index: 0,
            expected: strict_expected,
        },
    );
    assert_eq!(
        body(&strict),
        r#"{"kind":"marketplaces","cwd":"/w/proj","scope":"user","op":"remove-policy","list":"strict","index":0,"expected":{"kind":"hostPattern","label":"*.corp.example","headerKeys":[],"hasHeadersHelper":false}}"#
    );
    let blocked_expected = SourceView {
        kind: "github".into(),
        label: "shady/*".into(),
        header_keys: vec![],
        has_headers_helper: false,
        legacy: false,
    };
    let blocked = request::marketplaces(
        Scope::User,
        CWD,
        &Op::RemovePolicy {
            list: Policy::Blocked,
            index: 12,
            expected: blocked_expected,
        },
    );
    assert!(
        body(&blocked).contains(r#""op":"remove-policy","list":"blocked","index":12,"expected":"#)
    );
}

// page.tsx:265-276.
#[test]
fn the_section_mounts_with_the_active_scope_and_shows_its_lists() {
    let (mut p, _) = PluginsPage::mount(CWD);
    // No scopes yet: no section, and nothing to type into.
    assert_eq!(p.markets(), None);
    p.set_market_name("x");
    assert_eq!(p.markets(), None);
    assert!(!p.can_add_market() && !p.market_trust_note());
    assert!(p.submit_marketplace().is_empty());
    assert!(p.remove_extra_marketplace("x").is_empty());
    assert!(p.remove_policy_marketplace(Policy::Strict, 0).is_empty());

    let mut p = with_markets();
    let m = p.markets().unwrap().clone();
    assert_eq!(
        m,
        Markets {
            mount: 1,
            ..Default::default()
        }
    );
    let extra = p.extra_marketplaces();
    assert_eq!(extra.len(), 1);
    assert_eq!(
        (extra[0].name.as_str(), extra[0].source.shown_label()),
        ("acme-tools", "acme/claude-plugins")
    );
    assert_eq!(p.policy_marketplaces(Policy::Strict).len(), 1);
    assert_eq!(p.policy_marketplaces(Policy::Strict)[0].kind, "hostPattern");
    let blocked: Vec<String> = p
        .policy_marketplaces(Policy::Blocked)
        .into_iter()
        .map(|v| v.label)
        .collect();
    assert_eq!(blocked, ["shady/*", "https://x.example/m.json"]);
    assert!(!p.legacy_extra());
    // The project scope's lists; the section's own state stays.
    p.set_market_name("my-market");
    p.set_market_ref("o/r");
    p.pick_market_kind(1);
    p.set_scope(Scope::Project);
    assert!(p.legacy_extra());
    assert_eq!(p.extra_marketplaces()[0].name, "o/r");
    assert!(p.policy_marketplaces(Policy::Strict).is_empty());
    assert!(p.policy_marketplaces(Policy::Blocked).is_empty());
    let m = p.markets().unwrap();
    assert_eq!(
        (m.mount, m.name.as_str(), m.reference.as_str(), m.kind),
        (1, "my-market", "o/r", Kind::Url)
    );
    // Under the legacy line: no note, and no add past it.
    assert!(!p.market_trust_note());
    assert!(p.can_add_market());
    assert!(p.submit_marketplace().is_empty());
    // A listing without the active scope unmounts the section; the next one
    // mounts a fresh one.
    let mut l = p_listing(&p);
    let project = l.scopes.remove(1);
    p.list_settled(CWD, Ok(l.clone()), After::Nothing);
    assert_eq!(p.markets(), None);
    l.scopes.insert(1, project);
    p.list_settled(CWD, Ok(l), After::Nothing);
    assert_eq!(
        p.markets(),
        Some(&Markets {
            mount: 2,
            ..Default::default()
        })
    );
    // An option outside the select's two changes nothing.
    p.pick_market_kind(2);
    assert_eq!(p.markets().unwrap().kind, Kind::Github);
}

// page.tsx:1144-1153, :1192-1196; usePlugins.ts:135-137.
#[test]
fn add_posts_the_name_as_typed_rereads_and_then_clears_the_fields() {
    let mut p = with_markets();
    p.set_market_ref("  acme/npm-plugins ");
    assert!(p.market_trust_note());
    // No name yet: Enter doesn't get past the disabled button.
    assert!(!p.can_add_market());
    assert!(p.submit_marketplace().is_empty());
    p.set_market_name(" npm ");
    assert_eq!(p.market_name_lint(), None);
    assert!(p.can_add_market());
    p.set_scope(Scope::Local);
    let outs = p.submit_marketplace();
    assert_eq!(
        outs,
        vec![market(
            Scope::Local,
            Op::AddExtra {
                name: " npm ".into(),
                source: json!({"source": "github", "repo": "acme/npm-plugins"}),
            },
            1
        )]
    );
    // Nothing clears before the answer and its re-read.
    assert_eq!(p.markets().unwrap().name, " npm ");
    let outs = p.marketplace_settled(Target::Add, 1, Reply::Ok);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::MarketAdded { mount: 1 }
        }]
    );
    assert!(p.loading);
    assert_eq!(p.markets().unwrap().reference, "  acme/npm-plugins ");
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), After::MarketAdded { mount: 1 });
    let m = p.markets().unwrap();
    assert_eq!(
        (m.name.as_str(), m.reference.as_str(), m.error.clone()),
        ("", "", None)
    );
    assert!(!p.market_trust_note() && !p.can_add_market());
    // A lint holds the submit back.
    p.set_market_name("my market");
    p.set_market_ref("someone/repo");
    assert!(p.market_name_lint().is_some());
    assert!(p.submit_marketplace().is_empty());
    p.set_market_name("my-market");
    p.set_market_ref("someone/*");
    assert_eq!(p.market_ref_warning().as_deref(), Some(WILDCARD));
    assert!(p.submit_marketplace().is_empty());
    // A URL source isn't linted here (the server validates it).
    p.pick_market_kind(1);
    assert_eq!(p.market_ref_warning(), None);
    assert_eq!(
        p.submit_marketplace(),
        vec![market(
            Scope::Local,
            Op::AddExtra {
                name: "my-market".into(),
                source: json!({"source": "url", "url": "someone/*"}),
            },
            1
        )]
    );
}

// page.tsx:1145, :1151, :1172-1175.
#[test]
fn a_refused_add_or_remove_shows_under_the_form_until_the_next_try() {
    let mut p = with_markets();
    p.set_market_name("acme-tools");
    p.set_market_ref("acme/other");
    assert_eq!(p.submit_marketplace().len(), 1);
    let dup = "A marketplace named \"acme-tools\" already exists \u{2014} remove it first.";
    assert!(
        p.marketplace_settled(Target::Add, 1, Reply::Failed(dup.into()))
            .is_empty()
    );
    let m = p.markets().unwrap().clone();
    assert_eq!(m.error.as_deref(), Some(dup));
    // The fields stay; the policy lists' errors are their own.
    assert_eq!(
        (m.name.as_str(), m.reference.as_str()),
        ("acme-tools", "acme/other")
    );
    assert_eq!((m.strict_error, m.blocked_error), (None, None));
    assert_eq!(p.market_ref_warning().as_deref(), Some(dup));
    // It wins over a ref lint typed since.
    p.set_market_ref("acme/*");
    assert_eq!(p.market_ref_warning().as_deref(), Some(dup));
    // It stays across a scope switch and a re-read.
    p.set_scope(Scope::Local);
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), After::Nothing);
    assert_eq!(p.markets().unwrap().error.as_deref(), Some(dup));
    p.set_scope(Scope::User);
    // A rejected fetch changes nothing.
    assert!(
        p.marketplace_settled(Target::Add, 1, Reply::Rejected("Failed to fetch".into()))
            .is_empty()
    );
    assert_eq!(p.markets().unwrap().error.as_deref(), Some(dup));
    // A remove clears it first, and its own refusal shows in the same line.
    // Remove asks confirm() first; confirming sends remove-extra and clears error.
    assert!(p.remove_extra_marketplace("acme-tools").is_empty());
    assert!(p.confirm.is_some());
    assert_eq!(
        p.answer_remove(true),
        vec![market(
            Scope::User,
            Op::RemoveExtra {
                name: "acme-tools".into()
            },
            1
        )]
    );
    assert_eq!(p.markets().unwrap().error, None);
    assert_eq!(p.market_ref_warning().as_deref(), Some(WILDCARD));
    p.marketplace_settled(Target::RemoveExtra, 1, Reply::Failed("HTTP 500".into()));
    assert_eq!(p.markets().unwrap().error.as_deref(), Some("HTTP 500"));
    // An ok remove re-reads and leaves the fields alone.
    let outs = p.marketplace_settled(Target::RemoveExtra, 1, Reply::Ok);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::MarketRemoved {
                target: Target::RemoveExtra,
                mount: 1,
            }
        }]
    );
    let l = p_listing(&p);
    p.list_settled(CWD, Ok(l), After::Nothing);
    assert_eq!(p.markets().unwrap().name, "acme-tools");
    assert_eq!(p.markets().unwrap().error.as_deref(), Some("HTTP 500"));
    // The next submit clears it.
    p.set_market_ref("acme/other");
    assert_eq!(p.submit_marketplace().len(), 1);
    assert_eq!(p.markets().unwrap().error, None);
    // An answer to a section that has since remounted is dropped.
    let mut l = p_listing(&p);
    let user = l.scopes.remove(0);
    p.list_settled(CWD, Ok(l.clone()), After::Nothing);
    l.scopes.insert(0, user);
    p.list_settled(CWD, Ok(l.clone()), After::Nothing);
    assert_eq!(p.markets().unwrap().mount, 2);
    p.set_market_name("typed-since");
    p.marketplace_settled(Target::Add, 1, Reply::Failed("stale".into()));
    assert_eq!(p.markets().unwrap().error, None);
    p.list_settled(CWD, Ok(l), After::MarketAdded { mount: 1 });
    assert_eq!(p.markets().unwrap().name, "typed-since");
}

// page.tsx:1441-1505.
#[test]
fn a_policy_remove_posts_the_index_and_each_list_keeps_its_own_error() {
    let mut p = with_markets();
    let blocked_1 = p.policy_marketplaces(Policy::Blocked)[1].clone();
    assert!(p.remove_policy_marketplace(Policy::Blocked, 1).is_empty());
    assert!(p.confirm.is_some());
    assert_eq!(
        p.answer_remove(true),
        vec![market(
            Scope::User,
            Op::RemovePolicy {
                list: Policy::Blocked,
                index: 1,
                expected: blocked_1,
            },
            1
        )]
    );
    p.marketplace_settled(
        Target::Policy(Policy::Blocked),
        1,
        Reply::Failed("blocked refused".into()),
    );
    assert_eq!(p.policy_error(Policy::Blocked), Some("blocked refused"));
    assert_eq!(p.policy_error(Policy::Strict), None);
    assert_eq!(p.markets().unwrap().error, None);
    assert_eq!(p.market_ref_warning(), None);
    let strict_0 = p.policy_marketplaces(Policy::Strict)[0].clone();
    assert!(p.remove_policy_marketplace(Policy::Strict, 0).is_empty());
    assert_eq!(
        p.answer_remove(true),
        vec![market(
            Scope::User,
            Op::RemovePolicy {
                list: Policy::Strict,
                index: 0,
                expected: strict_0,
            },
            1
        )]
    );
    // The other list's error stays.
    assert_eq!(p.policy_error(Policy::Blocked), Some("blocked refused"));
    p.marketplace_settled(
        Target::Policy(Policy::Strict),
        1,
        Reply::Failed("strict refused".into()),
    );
    assert_eq!(p.policy_error(Policy::Strict), Some("strict refused"));
    assert_eq!(p.policy_error(Policy::Blocked), Some("blocked refused"));
    // A list's next remove clears its own line only; ok re-reads.
    p.remove_policy_marketplace(Policy::Blocked, 0);
    p.answer_remove(true);
    assert_eq!(p.policy_error(Policy::Blocked), None);
    assert_eq!(p.policy_error(Policy::Strict), Some("strict refused"));
    assert_eq!(
        p.marketplace_settled(Target::Policy(Policy::Blocked), 1, Reply::Ok),
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::MarketRemoved {
                target: Target::Policy(Policy::Blocked),
                mount: 1,
            }
        }]
    );
    // An extra remove doesn't touch them.
    p.remove_extra_marketplace("acme-tools");
    p.answer_remove(true);
    assert_eq!(p.policy_error(Policy::Strict), Some("strict refused"));
    // The op names its target.
    assert_eq!(
        Op::RemovePolicy {
            list: Policy::Strict,
            index: 3,
            expected: SourceView::default(),
        }
        .target(),
        Target::Policy(Policy::Strict)
    );
    assert_eq!(
        Op::RemoveExtra { name: "x".into() }.target(),
        Target::RemoveExtra
    );
    assert_eq!(
        Op::AddExtra {
            name: "x".into(),
            source: json!({})
        }
        .target(),
        Target::Add
    );
}

// ---- U50c parity tests --------------------------------------------------------------

#[test]
fn managed_plugins_listing_merged_and_row_state() {
    use std::collections::BTreeMap;

    // Listing parses managedPlugins (booleans only) and installedLive, defaulting cleanly.
    let minimal = types::listing_from_json(&json!({"scopes": []}));
    assert!(minimal.managed_plugins.is_empty());
    assert!(!minimal.installed_live);

    let full = types::listing_from_json(&json!({
        "scopes": [],
        "managedPlugins": {"req@org": true, "dis@org": false, "ignored@org": ["1.0"]},
        "installedLive": true
    }));
    assert_eq!(full.managed_plugins.get("req@org"), Some(&true));
    assert_eq!(full.managed_plugins.get("dis@org"), Some(&false));
    assert!(!full.managed_plugins.contains_key("ignored@org"));
    assert!(full.installed_live);

    // merged_with_managed adds a row for org-required even when absent from scopes/installed,
    // but never adds a row for an org-disabled plugin that isn't otherwise present.
    let managed = BTreeMap::from([
        ("req@org".to_owned(), true),
        ("dis-absent@org".to_owned(), false),
        ("dis-present@org".to_owned(), false),
    ]);
    let scopes = three(json!({"dis-present@org": true}), json!({}), json!({}));
    let rows = types::merged_with_managed(&[], &scopes, &managed);
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["dis-present@org", "req@org"]);

    // plugin_row_state derives toggle label, disabled lock, badges, and version-note eligibility.
    let normal = types::plugin_row_state(true, &[Scope::User], None);
    assert!(normal.checked);
    assert!(!normal.toggle_disabled);
    assert_eq!(normal.toggle_label(), "enabled here");
    assert!(normal.allow_version_note);
    assert_eq!(normal.enabled_badges, vec![Scope::User]);
    assert!(normal.effective_on);
    assert!(normal.org_badge.is_none());

    let req = types::plugin_row_state(false, &[Scope::User], Some(true));
    assert!(req.checked);
    assert!(req.toggle_disabled);
    assert_eq!(req.toggle_label(), "on (organization)");
    assert!(!req.allow_version_note);
    assert_eq!(req.enabled_badges, vec![Scope::User]);
    assert!(req.effective_on);
    assert_eq!(
        req.org_badge.as_ref().map(|b| (b.decision, b.label)),
        Some((true, types::ORG_REQUIRED_LABEL))
    );

    let dis = types::plugin_row_state(true, &[Scope::User], Some(false));
    assert!(!dis.checked);
    assert!(dis.toggle_disabled);
    assert_eq!(dis.toggle_label(), "off (organization)");
    assert!(!dis.allow_version_note);
    assert!(dis.enabled_badges.is_empty());
    assert!(!dis.effective_on);
    assert_eq!(
        dis.org_badge.as_ref().map(|b| (b.decision, b.label)),
        Some((false, types::ORG_DISABLED_LABEL))
    );

    // Page locks toggle and hides version-list note on org-decided rows.
    let mut p = loaded(
        Listing {
            scopes: three(
                json!({"req@org": ["1.0"], "dis@org": true}),
                json!({}),
                json!({}),
            ),
            managed_plugins: BTreeMap::from([
                ("req@org".to_owned(), true),
                ("dis@org".to_owned(), false),
            ]),
            ..Default::default()
        },
        vec![],
    );
    assert!(p.toggle("req@org").is_empty());
    assert!(p.toggle("dis@org").is_empty());
    let req_row = p.rows().into_iter().find(|r| r.id == "req@org").unwrap();
    assert_eq!(p.version_note(&req_row), None);
    // 409 from toggle surfaces as toggle_error.
    p.toggle_settled(Reply::Conflict("required by org".into()));
    assert_eq!(p.toggle_error.as_deref(), Some("required by org"));
}

#[test]
fn installed_plugin_refs_offers_install_for_enabled_but_unloaded_when_live() {
    use std::collections::BTreeMap;

    let scopes = three(
        json!({
            "loaded@m": true,
            "enabled-only@m": true,
            "disabled@m": false,
            "vlist@m": ["1.0.0"],
            "bare-local": true
        }),
        json!({}),
        json!({}),
    );
    let loaded_list = vec![inst("loaded", Some("loaded@m"))];
    let managed = BTreeMap::from([
        ("org-req@m".to_owned(), true),
        ("org-dis@m".to_owned(), false),
    ]);
    let errors = vec![PluginLoadError {
        plugin: "errored@m".into(),
        kind: "load-failed".into(),
        message: "boom".into(),
        path: None,
        managed_lock: None,
    }];

    // Live session: enabled-only and org-req are NOT considered installed (offer Install).
    let live_refs = types::installed_plugin_refs(true, &loaded_list, &scopes, &managed, &errors);
    assert!(live_refs.contains("loaded@m"));
    assert!(live_refs.contains("disabled@m"));
    assert!(live_refs.contains("vlist@m"));
    assert!(live_refs.contains("org-dis@m"));
    assert!(live_refs.contains("errored@m"));
    assert!(!live_refs.contains("enabled-only@m"));
    assert!(!live_refs.contains("org-req@m"));
    assert!(!live_refs.contains("bare-local"));

    // Non-live session: keep old reading so existing plugins don't all offer Install.
    let offline_refs = types::installed_plugin_refs(false, &[], &scopes, &managed, &[]);
    assert!(offline_refs.contains("enabled-only@m"));
    assert!(offline_refs.contains("org-req@m"));
    assert!(offline_refs.contains("disabled@m"));
}

#[test]
fn discover_load_error_and_no_match_states() {
    // read_available extracts body.error on non-ok, else HTTP <status>.
    assert_eq!(
        data::read_available(&res(500, r#"{"error":"EACCES: permission denied"}"#)),
        Err("EACCES: permission denied".into())
    );
    assert_eq!(
        data::read_available(&res(500, r#"{"error":""}"#)),
        Err("HTTP 500".into())
    );
    assert_eq!(
        data::read_available(&res(502, "<html>bad gateway</html>")),
        Err("HTTP 502".into())
    );

    assert_eq!(
        types::available_error_text("EACCES"),
        "Couldn't load the available plugins: EACCES. Refresh to try again."
    );
    assert_eq!(
        types::available_no_match_text("  foo ", None),
        "No plugins match \"foo\"."
    );
    assert_eq!(
        types::available_no_match_text("foo", Some("security")),
        "No plugins match \"foo\" in security."
    );
    assert_eq!(
        types::available_no_match_text("  ", Some("security")),
        "No plugins in security."
    );
    assert_eq!(
        types::available_no_match_text("", None),
        "No plugins in this list."
    );

    // Settling ok after an error clears available_error.
    let mut p = loaded(Listing::default(), vec![]);
    p.available_settled(Err("disk error".into()));
    assert_eq!(p.catalog_count(), "couldn't load");
    p.available_settled(Ok(vec![avail("a", "m", None)]));
    assert_eq!(p.available_error, None);
    assert_eq!(p.catalog_count(), "1 of 1");
}

#[test]
fn marketplace_remove_confirm_double_click_guard_and_409_reload() {
    let mut p = with_markets();
    assert_eq!(
        marketplaces::confirm_remove_extra("acme-tools", "acme/claude-plugins"),
        "Remove marketplace \"acme-tools\" (acme/claude-plugins) from settings?"
    );
    assert_eq!(
        marketplaces::confirm_remove_extra("acme-tools", ""),
        "Remove marketplace \"acme-tools\" from settings?"
    );

    // Cancelling confirm sends nothing.
    p.remove_extra_marketplace("acme-tools");
    assert_eq!(
        p.confirm.as_ref().map(|c| c.message.as_str()),
        Some("Remove marketplace \"acme-tools\" (acme/claude-plugins) from settings?")
    );
    assert!(p.answer_remove(false).is_empty());
    assert!(p.confirm.is_none());
    assert!(!p.is_removing_extra());

    // Confirming sets removing_extra; a second Remove click is ignored until settled.
    p.remove_extra_marketplace("acme-tools");
    assert_eq!(p.answer_remove(true).len(), 1);
    assert!(p.is_removing_extra());
    p.remove_extra_marketplace("corp-internal");
    assert!(p.confirm.is_none(), "double-click blocked while in flight");

    // 409 Conflict sets the error AND reloads the list, clearing the guard after reload.
    assert_eq!(
        data::read_reply(&res(409, r#"{"error":"already changed"}"#)),
        Reply::Conflict("already changed".into())
    );
    let outs = p.marketplace_settled(
        Target::RemoveExtra,
        1,
        Reply::Conflict("already changed".into()),
    );
    assert_eq!(
        p.markets().unwrap().error.as_deref(),
        Some("already changed")
    );
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            session_id: Some(SID.into()),
            after: After::MarketRemoved {
                target: Target::RemoveExtra,
                mount: 1,
            }
        }]
    );
    assert!(p.is_removing_extra(), "stays guarded until reload finishes");
    let l = p_listing(&p);
    p.list_settled(
        CWD,
        Ok(l),
        After::MarketRemoved {
            target: Target::RemoveExtra,
            mount: 1,
        },
    );
    assert!(!p.is_removing_extra());
}

/// Sources in any script; the values are page.tsx's `refLint`.
const NON_ASCII_SOURCES: [&str; 9] = [
    "日本語",
    "日本語/repo",
    "ownerxé/repo",
    "owner1é",
    "abcdeé/x",
    "https:/é",
    "http://é",
    "http://日本.example/m.json",
    "https://日本.example/m.json",
];

#[test]
fn a_non_ascii_url_source_is_linted() {
    for r in NON_ASCII_SOURCES {
        assert_eq!(marketplaces::anthropic_web_url_kind(r), None, "{r}");
        assert_eq!(marketplaces::ref_lint(Kind::Url, r), None, "{r}");
    }
    for url in ["https://claude.com/日本語", "HTTPS://claude.com/日本語"] {
        assert_eq!(
            marketplaces::ref_lint(Kind::Url, url),
            Some(format!(
                "{url} is an Anthropic website, so it can't be used as a plugin marketplace. To add the official marketplace, use the GitHub source anthropics/claude-plugins-official."
            ))
        );
    }
}

#[test]
fn a_non_ascii_github_source_is_linted() {
    for r in NON_ASCII_SOURCES {
        assert_eq!(marketplaces::ref_lint(Kind::Github, r), None, "{r}");
    }
    assert_eq!(
        marketplaces::ref_lint(Kind::Github, "日本語/*").as_deref(),
        Some(WILDCARD)
    );
    for url in ["https://claude.com/日本語", "HTTPS://claude.com/日本語"] {
        assert_eq!(
            marketplaces::ref_lint(Kind::Github, url),
            marketplaces::ref_lint(Kind::Url, url)
        );
    }
}

#[test]
fn anthropic_web_urls_refused_as_marketplaces_and_raw_urls_allowed() {
    // Website URLs refused with message naming official marketplace repo.
    for url in [
        "https://claude.com/plugins",
        "http://claude.ai",
        "https://www.anthropic.com/",
        "https://docs.claude.com/en/docs/claude-code/plugins",
        "https://code.claude.com/",
        "https://support.claude.com/hc",
        "https://help.anthropic.com/",
        "https://claude.com./plugins",
    ] {
        assert_eq!(
            marketplaces::anthropic_web_url_kind(url),
            Some(marketplaces::AnthropicUrlKind::Website),
            "{url}"
        );
        let msg = marketplaces::lint_marketplace_url(url).unwrap();
        assert!(
            msg.contains(marketplaces::OFFICIAL_MARKETPLACE_REPO),
            "{msg}"
        );
        assert!(msg.contains("Anthropic website"), "{msg}");
        assert!(!marketplaces::can_add("my-mkt", Kind::Url, url));
        // Also refused when pasted into the GitHub field.
        assert!(marketplaces::ref_lint(Kind::Github, url).is_some(), "{url}");
        assert!(!marketplaces::can_add("my-mkt", Kind::Github, url));
    }

    // Official repo HTML pages refused.
    for url in [
        "https://github.com/anthropics/claude-plugins-official",
        "https://github.com/anthropics/claude-plugins-official/",
        "https://github.com/anthropics/claude-plugins-official.git",
        "https://www.github.com/anthropics/claude-plugins-official/tree/main",
        "https://github.com/anthropics/claude-plugins-official/blob/main/marketplace.json",
    ] {
        assert_eq!(
            marketplaces::anthropic_web_url_kind(url),
            Some(marketplaces::AnthropicUrlKind::OfficialRepo),
            "{url}"
        );
        let msg = marketplaces::lint_marketplace_url(url).unwrap();
        assert!(
            msg.contains(marketplaces::OFFICIAL_MARKETPLACE_REPO),
            "{msg}"
        );
        assert!(msg.contains("GitHub page"), "{msg}");
        assert!(!marketplaces::can_add("my-mkt", Kind::Url, url));
    }

    // Raw catalog URLs, other Anthropic subdomains, and lookalikes allowed.
    for url in [
        "https://downloads.claude.ai/marketplace.json",
        "https://api.anthropic.com/marketplace.json",
        "https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/marketplace.json",
        "https://github.com/anthropics/claude-plugins-official/raw/main/marketplace.json",
        "https://github.com/anthropics/claude-plugins-official/blob/main/marketplace.json?raw=true",
        "https://claude.com@evil.example/marketplace.json",
        "https://notclaude.com/marketplace.json",
        "https://claude.com.evil.io/marketplace.json",
    ] {
        assert_eq!(marketplaces::anthropic_web_url_kind(url), None, "{url}");
        assert_eq!(marketplaces::lint_marketplace_url(url), None, "{url}");
        assert!(marketplaces::can_add("my-mkt", Kind::Url, url), "{url}");
    }
}

#[test]
fn array_option_formats_parses_and_skips_unchanged_blur() {
    assert_eq!(
        options::format_array_option(Some(&json!(["a", "b"]))),
        "a, b"
    );
    assert_eq!(options::format_array_option(Some(&json!("a, b"))), "");
    assert_eq!(options::format_array_option(Some(&json!([1, 2]))), "");
    assert_eq!(options::format_array_option(None), "");

    assert_eq!(
        options::parse_array_option_input("a, b"),
        Some(json!(["a", "b"]))
    );
    assert_eq!(
        options::parse_array_option_input(" , alpha ,  , beta "),
        Some(json!(["alpha", "beta"]))
    );
    assert_eq!(options::parse_array_option_input(" ,  , "), None);
    assert_eq!(options::parse_array_option_input(""), None);

    let mut p = with_options(
        json!([{"name": "tags", "type": "array", "default": ["a", "b"]}]),
        [json!({}), json!({}), json!({})],
    );
    let form = p.form(OPTBOT).unwrap().key;
    // Untouched blur skips write (preserves default / existing list).
    assert!(p.blur_option(OPTBOT, "tags", "a, b").is_empty());
    // Edited input saves real string[].
    assert_eq!(
        p.blur_option(OPTBOT, "tags", "x, y"),
        vec![set_option(
            "tags",
            Some(json!(["x", "y"])),
            Scope::User,
            form
        )]
    );
    // Clearing sends None (clear back to default).
    assert_eq!(
        p.blur_option(OPTBOT, "tags", " , "),
        vec![set_option("tags", None, Scope::User, form)]
    );
}

// ---- CC 2.1.336: plugin-option-default (R14z12a) ------------------------------

#[test]
fn installed_plugin_reads_has_command_hooks_from_json() {
    assert!(
        InstalledPlugin::from_json(&json!({"name": "a", "hasCommandHooks": true}))
            .has_command_hooks
    );
    assert!(
        !InstalledPlugin::from_json(&json!({"name": "b", "hasCommandHooks": false}))
            .has_command_hooks
    );
    assert!(!InstalledPlugin::from_json(&json!({"name": "c"})).has_command_hooks);
    assert!(
        !InstalledPlugin::from_json(&json!({"name": "d", "hasCommandHooks": "yes"}))
            .has_command_hooks
    );
}

#[test]
fn is_offerable_option_and_offerable_options_match_cc_2_1_336() {
    let region = opt(json!({
        "name": "region",
        "type": "enum",
        "title": "Region",
        "options": ["us"],
        "default": "us",
    }));
    let tier = opt(json!({
        "name": "tier",
        "type": "enum",
        "options": ["free", "pro"],
        "default": "free",
    }));
    let token = opt(json!({"name": "token", "type": "string"}));
    let no_default = opt(json!({"name": "a", "type": "enum", "options": ["us"]}));
    let other_default = opt(json!({
        "name": "a",
        "type": "enum",
        "options": ["us"],
        "default": "eu",
    }));

    // Single choice matching default is omitted unless the plugin has command hooks.
    assert!(!options::is_offerable_option(&region, false, None));
    assert!(options::is_offerable_option(&region, true, None));

    // Real choices, free-form options, and single-choice without matching default stay.
    assert!(options::is_offerable_option(&tier, false, None));
    assert!(options::is_offerable_option(&token, false, None));
    assert!(options::is_offerable_option(&no_default, false, None));
    assert!(options::is_offerable_option(&other_default, false, None));

    // A saved value that differs from the default keeps the option so it can be reset.
    let stale = values(json!({"region": "eu-west-1"}));
    let matching = values(json!({"region": "us"}));
    let empty = values(json!({}));
    assert!(options::is_offerable_option(&region, false, Some(&stale)));
    assert!(!options::is_offerable_option(
        &region,
        false,
        Some(&matching)
    ));
    assert!(!options::is_offerable_option(&region, false, Some(&empty)));

    // `offerable_options` filters a list.
    let all = vec![region.clone(), tier.clone(), token.clone()];
    let names = |v: Vec<ConfigOption>| v.into_iter().map(|o| o.name).collect::<Vec<_>>();
    assert_eq!(
        names(options::offerable_options(all.clone(), false, None)),
        ["tier", "token"]
    );
    assert_eq!(
        names(options::offerable_options(all.clone(), true, None)),
        ["region", "tier", "token"]
    );
    assert_eq!(
        names(options::offerable_options(all, false, Some(&stale))),
        ["region", "tier", "token"]
    );
}

#[test]
fn page_hides_non_offerable_options_and_empty_options_section() {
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
    let mut scopes = three(
        json!({
            "deploybot@acme": true,
            "hookbot@acme": true,
            "regionbot@acme": true,
            "stalebot@acme": true,
        }),
        json!({}),
        json!({}),
    );
    scopes[0].plugin_configs = json!({
        "stalebot@acme": {"options": {"region": "eu-west-1"}},
    });
    let mut p = loaded(
        Listing {
            scopes,
            installed: vec![
                InstalledPlugin {
                    user_config: vec![region.clone(), tier],
                    ..inst("deploybot", Some("deploybot@acme"))
                },
                InstalledPlugin {
                    user_config: vec![region.clone()],
                    has_command_hooks: true,
                    ..inst("hookbot", Some("hookbot@acme"))
                },
                InstalledPlugin {
                    user_config: vec![region.clone()],
                    ..inst("regionbot", Some("regionbot@acme"))
                },
                InstalledPlugin {
                    user_config: vec![region],
                    ..inst("stalebot", Some("stalebot@acme"))
                },
            ],
            ..Default::default()
        },
        Vec::new(),
    );
    for id in [
        "deploybot@acme",
        "hookbot@acme",
        "regionbot@acme",
        "stalebot@acme",
    ] {
        p.toggle_open(id);
    }

    // deploybot: only `tier` is offered; `region` is omitted and unpickable.
    let deploy_form = p.options_form("deploybot@acme").expect("tier is offered");
    assert_eq!(
        deploy_form
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["tier"]
    );
    assert!(p.pick_option("deploybot@acme", "region", 0).is_empty());

    // hookbot: command hooks keep `region`.
    let hook_form = p
        .options_form("hookbot@acme")
        .expect("command hooks keep region");
    assert_eq!(
        hook_form
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["region"]
    );

    // regionbot: no offerable options -> no Options section at all.
    assert!(p.form("regionbot@acme").is_none());
    assert!(p.options_form("regionbot@acme").is_none());

    // stalebot: non-default saved value in User scope keeps `region`;
    // switching to Project scope (unset) hides the Options section.
    let stale_form = p
        .options_form("stalebot@acme")
        .expect("non-default saved value keeps region");
    assert_eq!(
        stale_form
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["region"]
    );
    p.set_scope(Scope::Project);
    assert!(p.options_form("stalebot@acme").is_none());
}

/// CC 2.1.336 (U13i): the TS's `offerableOptions(installed.userConfig,
/// installed.hasCommandHooks, values)` as `rust/scripts/plugins-golden.mjs`
/// recorded it (`module.offerable` in the core's plugins golden): each row is
/// what `GET /api/plugins` sends (its `userConfig` parseUserConfig's output),
/// read through `InstalledPlugin::from_json`; with saved values, the same
/// names through the page's open row (page.tsx:868, :995), where no offered
/// option means no Options section.
#[test]
fn offerable_options_replay_the_ts_golden() {
    let fx: Value = serde_json::from_str(include_str!(
        "../../../../crates/claudius-core/tests/fixtures/plugins_golden.json"
    ))
    .unwrap();
    let cases = fx["module"]["offerable"].as_array().unwrap();
    assert!(cases.len() >= 90, "{} cases", cases.len());
    let names = |names: Vec<String>| claudius_agent::js::stringify(&Value::from(names));
    for case in cases {
        let input = case["in"].as_str().unwrap();
        let want = case["out"].as_str().unwrap();
        let v = claudius_agent::js::json_parse(input).unwrap();
        let inst = InstalledPlugin::from_json(&v["row"]);
        let saved = v.get("values").and_then(Value::as_object);
        let offered = options::offerable_options(
            options::parse_options(&inst.user_config),
            inst.has_command_hooks,
            saved,
        );
        assert_eq!(
            names(offered.into_iter().map(|o| o.name).collect()),
            want,
            "{input}"
        );
        let Some(saved) = saved else { continue };
        let id = inst.id().to_owned();
        let mut scopes = three(json!({ id.as_str(): true }), json!({}), json!({}));
        scopes[0].plugin_configs = json!({ id.as_str(): { "options": saved } });
        let mut p = loaded(
            Listing {
                scopes,
                installed: vec![inst],
                ..Default::default()
            },
            Vec::new(),
        );
        p.toggle_open(&id);
        let drawn = p
            .options_form(&id)
            .map(|f| f.rows.into_iter().map(|r| r.name).collect())
            .unwrap_or_default();
        assert_eq!(names(drawn), want, "page: {input}");
    }
}

/// GF362: with no workspace there is no project to read or write.
#[test]
fn only_the_user_scope_is_there_without_a_workspace() {
    let (mut p, _) = PluginsPage::mount("");
    for scope in [Scope::Project, Scope::Local] {
        assert_eq!(p.set_scope(scope), vec![]);
        assert_eq!(p.scope, Scope::User);
    }
    let (mut p, _) = PluginsPage::mount(CWD);
    p.set_scope(Scope::Project);
    assert_eq!(p.scope, Scope::Project);
    p.set_cwd("");
    assert_eq!(p.scope, Scope::User);
}

/// GF682.
#[test]
fn the_chat_last_in_front_is_the_session() {
    claudius_core::last_chat::used("gf682-front");
    let (mut p, _) = PluginsPage::mount(CWD);
    let rows = ["gf682-old", "gf682-front"].map(|id| SessionRow {
        id: Some(id.into()),
        cwd: Some(CWD.into()),
    });
    p.sessions_settled(1, Ok(Some(rows.to_vec())));
    assert_eq!(p.session_id.as_deref(), Some("gf682-front"));
}

/// GF774: half an emoji in a setting is saved as it was read.
#[test]
fn half_an_emoji_in_a_plugin_setting_is_written_back_whole() {
    let read = data::res_json(&res(200, r#"{"name":"m\ud83d"}"#)).unwrap();
    let name = read["name"].as_str().unwrap().to_owned();
    let r = request::marketplaces(Scope::User, CWD, &Op::RemoveExtra { name });
    let body = String::from_utf8(r.body.unwrap().to_vec()).unwrap();
    assert!(body.ends_with(r#""name":"m\ud83d"}"#), "{body}");
}
