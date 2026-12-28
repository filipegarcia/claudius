//! No test may reach the real updater (U19f, in U19e's `no_real_open`
//! spirit): the feed, a download, the markers in the real `~/.claude`, the
//! swap script, `/usr/bin/open` or the app's quit. Tests and examples drive
//! `FixtureOps`; only the app builds the real one.
//!
//! This scans the test and example files of this crate and of claudius-app
//! (`tests/**/*.rs`, `examples/**/*.rs`) and fails when one names the real
//! updater or its dangerous halves: `NativeOps` (and its `from_process`),
//! `ApplyOptions` (whose `app(..)` relaunches with the real `open`),
//! `OPEN_BIN` or `/usr/bin/open`, the feed client and the stage
//! (`FeedClient`, `Stager`, `StageOptions`), the swap script (`SwapScript`,
//! `BASH_BIN`), or claudius-self-update's `apply`, `check_after_launch`,
//! marker writers and `open_app_management_settings`, by path or in a
//! `use` list.
//!
//! It also checks the other side: the only `ApplyOptions::app(` and
//! `OPEN_BIN` in this crate's and claudius-app's sources are `ops.rs`'s, the
//! fixture names none of them, and `NativeOps::from_process()` is built in
//! claudius-app's `main.rs` alone. Comment lines are skipped; the scan
//! checks that it saw the files and the call sites it exists for.

use std::path::{Path, PathBuf};

const THIS_FILE: &str = "no_real_open.rs";

/// Built so this file's own text never matches what it looks for.
fn pat(parts: &[&str]) -> String {
    parts.concat()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The text with comment lines blanked.
fn code(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.trim_start().starts_with("//") {
                ""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Names a test or example must never use, anywhere in its code.
fn forbidden_tokens() -> Vec<String> {
    vec![
        pat(&["Native", "Ops"]),
        pat(&["from_", "process("]),
        pat(&["Apply", "Options"]),
        pat(&["OPEN", "_BIN"]),
        pat(&["/usr/bin/", "open"]),
        pat(&["Feed", "Client"]),
        pat(&["Stage", "r::"]),
        pat(&["Stage", "r;"]),
        pat(&["Stage", "Options"]),
        pat(&["Swap", "Script"]),
        pat(&["BASH", "_BIN"]),
        pat(&["self_update::", "apply"]),
        pat(&["self_update::", "open_app_management_settings"]),
        pat(&["self_update::", "check_after_launch"]),
        pat(&["self_update::", "markers"]),
        pat(&["self_update::", "stage::Stager"]),
    ]
}

/// Items a test or example must never import from claudius-self-update.
const FORBIDDEN_IMPORTS: &[&str] = &[
    "apply",
    "open_app_management_settings",
    "check_after_launch",
    "persist_pending_update",
    "consume_pending_update",
    "write_installed_release",
    "clear_staged_bundles",
    "Stager",
];

/// The `use claudius_self_update::…;` statements' items.
fn imports(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let head = pat(&["use claudius_", "self_update::"]);
    let mut rest = code;
    while let Some(i) = rest.find(&head) {
        let after = &rest[i + head.len()..];
        let end = after.find(';').unwrap_or(after.len());
        let list = &after[..end];
        for item in list
            .split(|c: char| c == ',' || c == '{' || c == '}' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            out.push(item.rsplit("::").next().unwrap_or(item).to_string());
        }
        rest = &after[end..];
    }
    out
}

/// What's wrong with one test or example file's text.
fn violations(text: &str) -> Vec<String> {
    let code = code(text);
    let mut out = Vec::new();
    for t in forbidden_tokens() {
        if code.contains(&t) {
            out.push(format!("names `{t}`"));
        }
    }
    for item in imports(&code) {
        if FORBIDDEN_IMPORTS.contains(&item.as_str()) {
            out.push(format!("imports `{item}` from claudius-self-update"));
        }
    }
    out
}

fn test_and_example_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for krate in ["claudius-updater", "claudius-app"] {
        for dir in ["tests", "examples"] {
            rust_files(&crates().join(krate).join(dir), &mut files);
        }
    }
    files.retain(|f| f.file_name().is_none_or(|n| n != THIS_FILE));
    files
}

#[test]
fn no_test_or_example_reaches_the_real_updater() {
    let files = test_and_example_files();
    let updater_tests = files
        .iter()
        .filter(|f| f.starts_with(crates().join("claudius-updater").join("tests")))
        .count();
    let app_tests = files
        .iter()
        .filter(|f| f.starts_with(crates().join("claudius-app").join("tests")))
        .count();
    assert!(
        updater_tests >= 3 && app_tests > 50,
        "the scan finds the tests: {updater_tests} / {app_tests}"
    );
    let mut bad = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for v in violations(&text) {
            bad.push(format!("{}: {v}", f.display()));
        }
    }
    assert!(
        bad.is_empty(),
        "tests and examples drive FixtureOps, never the real updater:\n{}",
        bad.join("\n")
    );
}

#[test]
fn only_ops_rs_names_the_real_open_and_only_main_builds_the_real_updater() {
    let mut sources = Vec::new();
    for krate in ["claudius-updater", "claudius-app"] {
        rust_files(&crates().join(krate).join("src"), &mut sources);
    }
    assert!(sources.len() > 30, "the scan finds the sources");
    let app_options = pat(&["ApplyOptions::", "app("]);
    let open_bin = pat(&["OPEN", "_BIN"]);
    let build = pat(&["NativeOps::", "from_process()"]);
    let mut seen: Vec<(String, &str)> = Vec::new();
    for f in &sources {
        let code = code(&std::fs::read_to_string(f).unwrap());
        let name = f
            .strip_prefix(crates())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (t, label) in [
            (&app_options, "app options"),
            (&open_bin, "open"),
            (&build, "build"),
        ] {
            for _ in code.matches(t.as_str()) {
                seen.push((name.clone(), label));
            }
        }
        if name.ends_with("fixture.rs") {
            assert!(
                violations(&code).is_empty(),
                "{name}: {:?}",
                violations(&code)
            );
        }
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            ("claudius-app/src/main.rs".to_string(), "build"),
            ("claudius-updater/src/ops.rs".to_string(), "app options"),
            ("claudius-updater/src/ops.rs".to_string(), "open"),
            ("claudius-updater/src/ops.rs".to_string(), "open"),
        ]
    );
}

#[test]
fn the_scan_flags_what_it_should() {
    let bad = [
        pat(&["let ops = Native", "Ops::from_process();"]),
        pat(&["apply(&s, &Apply", "Options::app(\"/m\", None))"]),
        pat(&["open_app_management_settings(\"darwin\", OPEN", "_BIN)"]),
        pat(&["let p = \"/usr/bin/", "open\";"]),
        pat(&["use claudius_", "self_update::{UpdaterStatus, apply};"]),
        pat(&[
            "use claudius_",
            "self_update::open_app_management_settings;",
        ]),
        pat(&["let f = Feed", "Client::from_env(|_| None);"]),
    ];
    for b in bad {
        assert!(!violations(&b).is_empty(), "{b}");
    }
    let good = [
        "use claudius_self_update::{RELEASES_URL, UpdaterStatus};",
        "t.run(|u, cx| u.open_app_management_settings(cx));",
        "// the real one is NativeOps (a comment)",
        "let ops = FixtureOps::armed();",
    ];
    for g in good {
        assert!(violations(g).is_empty(), "{g}: {:?}", violations(g));
    }
}
