//! No test may ever relaunch an app (U19e). The swap script's relaunch and
//! the App Management link run an `open` command that is a parameter;
//! only the app uses the real one (`OPEN_BIN`, `/usr/bin/open`). This scans
//! the crate's tests (every `tests/**/*.rs` file, and each `src` file's
//! `#[cfg(test)]` part) and fails when one would use it:
//!
//! 1. `ApplyOptions::app(` (the app's options, with the real `open`) is
//!    never called.
//! 2. No `with_open_bin(..)` argument, `open_bin: ..` field or
//!    `open_app_management_settings(..)` argument names `OPEN_BIN` or
//!    `/usr/bin/open`.
//! 3. A file that runs anything (a `Command`, `apply`, the stage, `open`..)
//!    builds every `SwapScript` with `.with_open_bin(..)`: the default
//!    script (the TS's, byte for byte) is only ever compared as text, in
//!    files that run nothing (`golden.rs`, `ported.rs`).
//!
//! Comment lines are skipped. The scan checks that it saw the call sites it
//! exists for, so it can't pass by matching nothing.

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

/// The text with comment lines blanked (kept as empty lines).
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

/// The text between the `(` that ends at `open` and its matching `)`,
/// string literals skipped over.
fn call_args(text: &str, open: usize) -> &str {
    let bytes = text.as_bytes();
    let mut depth = 1;
    let mut i = open;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 1;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return &text[open..i];
            }
        }
        i += 1;
    }
    &text[open..]
}

/// The statement from `at`: up to its `;`, or the end of its block.
fn statement(text: &str, at: usize) -> &str {
    let rest = &text[at..];
    let end = [rest.find(';'), rest.find("\n}")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rest.len());
    &rest[..end]
}

fn names_real_open(arg: &str) -> bool {
    arg.contains(&pat(&["OPEN", "_BIN"])) || arg.contains(&pat(&["/usr/bin/", "open"]))
}

/// What a file runs: any of these makes it a file that starts processes.
fn runs_processes(text: &str) -> bool {
    [
        pat(&["Command", "::new("]),
        pat(&[".spa", "wn("]),
        pat(&["app", "ly("]),
        pat(&["open_app_management", "_settings("]),
        pat(&["run_", "tool("]),
        pat(&["exec_", "file("]),
        pat(&["Stager", "::new("]),
        pat(&[".out", "put()"]),
        pat(&[".sta", "tus()"]),
    ]
    .iter()
    .any(|p| text.contains(p.as_str()))
}

#[derive(Default)]
struct Seen {
    open_args: usize,
    open_fields: usize,
    link_calls: usize,
    checked_scripts: usize,
    default_scripts_in_plain_files: Vec<String>,
    running_files: Vec<String>,
}

fn scan(name: &str, text: &str, seen: &mut Seen, problems: &mut Vec<String>) {
    let text = code(text);
    let app_ctor = pat(&["ApplyOptions", "::app("]);
    if text.contains(&app_ctor) {
        problems.push(format!("{name}: calls {app_ctor}.. (the real open)"));
    }
    let with_open = pat(&["with_open", "_bin("]);
    for (at, m) in text.match_indices(&with_open) {
        seen.open_args += 1;
        let arg = call_args(&text, at + m.len());
        if names_real_open(arg) {
            problems.push(format!("{name}: {with_open}{arg})"));
        }
    }
    let field = pat(&["open_bin", ":"]);
    for (at, m) in text.match_indices(&field) {
        seen.open_fields += 1;
        let rest = &text[at + m.len()..];
        let end = rest.find([',', '\n', '}']).unwrap_or(rest.len());
        if names_real_open(&rest[..end]) {
            problems.push(format!("{name}: {field}{}", &rest[..end]));
        }
    }
    let link = pat(&["open_app_management", "_settings("]);
    for (at, m) in text.match_indices(&link) {
        if text[..at].ends_with("fn ") {
            continue;
        }
        seen.link_calls += 1;
        let args = call_args(&text, at + m.len());
        if names_real_open(args) {
            problems.push(format!("{name}: {link}{args})"));
        }
    }
    let running = runs_processes(&text);
    if running {
        seen.running_files.push(name.to_string());
    }
    let script = pat(&["SwapScript", "::new("]);
    for (at, _) in text.match_indices(&script) {
        let stmt = statement(&text, at);
        if stmt.contains(&with_open) {
            seen.checked_scripts += 1;
        } else if running {
            problems.push(format!(
                "{name}: a SwapScript without {with_open}..) in a file that runs processes: {stmt}"
            ));
        } else {
            seen.default_scripts_in_plain_files.push(name.to_string());
        }
    }
}

#[test]
fn no_test_runs_the_real_open() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut seen = Seen::default();
    let mut problems = Vec::new();

    let mut tests = Vec::new();
    rust_files(&root.join("tests"), &mut tests);
    tests.sort();
    for path in &tests {
        let name = path
            .strip_prefix(root)
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "/");
        if path.file_name().is_some_and(|n| n == THIS_FILE) {
            continue;
        }
        scan(
            &name,
            &std::fs::read_to_string(path).unwrap(),
            &mut seen,
            &mut problems,
        );
    }
    let mut srcs = Vec::new();
    rust_files(&root.join("src"), &mut srcs);
    srcs.sort();
    for path in &srcs {
        let name = path
            .strip_prefix(root)
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "/");
        let text = std::fs::read_to_string(path).unwrap();
        if let Some(at) = text.find("#[cfg(test)]") {
            scan(&name, &text[at..], &mut seen, &mut problems);
        }
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));

    // The scan saw what it guards: the apply tests' options and scripts,
    // the App Management link's calls, the default scripts that are only
    // compared as text, and the files that run processes.
    assert!(seen.open_fields >= 1, "no `open_bin:` field seen");
    assert!(seen.open_args >= 2, "no `with_open_bin(` seen");
    assert!(seen.checked_scripts >= 2, "no injected SwapScript seen");
    assert!(seen.link_calls >= 4, "no App Management call seen");
    for plain in ["tests/golden.rs", "tests/ported.rs"] {
        assert!(
            seen.default_scripts_in_plain_files
                .iter()
                .any(|n| n == plain),
            "{plain}: its default scripts weren't seen"
        );
        assert!(!seen.running_files.iter().any(|n| n == plain));
    }
    for running in [
        "tests/apply.rs",
        "tests/app_management.rs",
        "tests/stage.rs",
    ] {
        assert!(
            seen.running_files.iter().any(|n| n == running),
            "{running} not seen running processes"
        );
    }
}

#[test]
fn the_scan_catches_each_way_to_the_real_open() {
    let bad = [
        pat(&["let o = ApplyOptions", "::app(&dir, None);"]),
        pat(&[
            "SwapScript::new(1, a, b, c).with_open",
            "_bin(OPEN",
            "_BIN).build();",
        ]),
        pat(&["x.with_open", "_bin(\"/usr/bin/", "open\")"]),
        pat(&["ApplyOptions { open_bin", ": OPEN", "_BIN, ..o }"]),
        pat(&["ApplyOptions { open_bin", ": \"/usr/bin/", "open\", ..o }"]),
        pat(&[
            "open_app_management",
            "_settings(\"darwin\", OPEN",
            "_BIN).await",
        ]),
        pat(&[
            "Command::new(\"/bin/bash\");\nlet s = SwapScript",
            "::new(1, a, b, c).build();",
        ]),
    ];
    for text in &bad {
        let mut problems = Vec::new();
        scan("t.rs", text, &mut Seen::default(), &mut problems);
        assert_eq!(problems.len(), 1, "{text}: {problems:?}");
    }
    let good = [
        pat(&["SwapScript::new(1, a, b, c).build();"]),
        pat(&["// ApplyOptions", "::app(&dir, None);"]),
        pat(&[
            "Command::new(\"/bin/bash\");\nlet s = SwapScript",
            "::new(1, a, b, c)\n    .with_open",
            "_bin(&rec)\n    .build();",
        ]),
        pat(&["ApplyOptions { open_bin", ": &self.open_bin, bash }"]),
        pat(&["open_app_management", "_settings(\"darwin\", &open).await"]),
    ];
    for text in &good {
        let mut problems = Vec::new();
        scan("t.rs", text, &mut Seen::default(), &mut problems);
        assert!(problems.is_empty(), "{text}: {problems:?}");
    }
}
