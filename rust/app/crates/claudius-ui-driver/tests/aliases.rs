//! The React-id alias table against the native sources: every target is a
//! `debug_selector` in `rust/app/crates/*/src` (a family's target, a
//! `format!("prefix{i}")` selector), no alias hides a native selector, and
//! the table is sorted for its binary search. A broken table fails naming
//! the alias.

use claudius_ui_driver::alias::{self, ALIASES};
use claudius_ui_driver::registry::Registry;
use claudius_ui_driver::select::{Target, resolve};

fn sources() -> Registry {
    Registry::scan(&Registry::app_crates())
}

#[test]
fn every_alias_target_is_a_debug_selector_in_the_sources() {
    let reg = sources();
    // The scan found the sources (and not just this crate's).
    assert!(reg.exact.len() > 300, "{} exact selectors", reg.exact.len());
    assert!(reg.exact.contains("composer-input"));
    assert!(reg.templates.contains("tab-"));
    // This crate's own sources are left out (`after-chars` is only in its
    // registry's unit tests).
    assert!(!reg.exact.contains("after-chars"));
    let problems = alias::problems(ALIASES, &reg);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn a_broken_table_fails_naming_the_alias() {
    let reg = sources();
    let table = [
        ("prompt-input", "composer-input"),
        // A renamed native selector.
        ("prompt-renamed", "composer-gone"),
        // A family whose template doesn't exist.
        ("session-row", "nope-row-{n}"),
        // An id the native UI kept.
        ("session-tabs", "tabs-new"),
        // Out of order.
        ("a-first", "composer-send"),
    ];
    assert_eq!(
        alias::problems(&table, &reg),
        [
            "alias `prompt-renamed`: its target `composer-gone` isn't a debug_selector in \
             rust/app/crates/*/src",
            "alias `session-row`: its target `nope-row-{n}` isn't a debug_selector in \
             rust/app/crates/*/src",
            "alias `session-tabs`: hides the native selector `session-tabs` (drop the alias)",
            "alias `a-first`: out of order or a duplicate (after `session-tabs`)",
        ]
    );
    let dup = [
        ("prompt-input", "composer-input"),
        ("prompt-input", "composer-input"),
    ];
    assert_eq!(
        alias::problems(&dup, &reg),
        ["alias `prompt-input`: out of order or a duplicate (after `prompt-input`)"]
    );
}

#[test]
fn the_specs_most_used_ids_resolve() {
    // `prompt-input` (59 specs), `prompt-send` (26), `session-tab` (8).
    assert_eq!(alias::native("prompt-input"), Some("composer-input"));
    assert_eq!(alias::native("prompt-send"), Some("composer-send"));
    assert_eq!(alias::native("session-tab"), Some("tab-{n}"));
    assert_eq!(alias::native("composer-input"), None);
    assert_eq!(alias::native("zzz"), None);
    assert_eq!(alias::native(""), None);
    let r = resolve("session-tab");
    assert_eq!(r.target, Target::Family("tab-".into()));
    assert_eq!(r.alias, Some("tab-{n}"));
    assert_eq!(r.to_string(), "`session-tab` (the React id of `tab-{n}`)");
    let r = resolve("tab-2");
    assert_eq!((r.target, r.alias), (Target::One("tab-2".into()), None));
    assert_eq!(resolve("tab-{n}").target, Target::Family("tab-".into()));
    // Every entry looks itself up (the binary search over the table).
    for (ts, native) in ALIASES {
        assert_eq!(alias::native(ts), Some(*native), "{ts}");
    }
}
