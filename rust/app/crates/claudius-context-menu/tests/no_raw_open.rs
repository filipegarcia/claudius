//! No raw hand-off to the OS's URL handler (U18c4).
//!
//! `cx.open_url` launches whatever the OS registered for a URL's scheme (a
//! `file:` URL runs the file, a custom scheme starts its app), so the app's
//! crates reach it only through the two doors in `src/links.rs`:
//! `open_external` (a URL from content: http, https, mailto) and
//! `open_app_url` (a URL the app builds, in the schemes its caller names).
//! This scans every crate under `rust/app/crates` (`src`, `tests`,
//! `examples`) and fails on:
//!
//! - an `open_url(` called on a GPUI context (`cx.`, `…_cx.`, `app.`,
//!   `App::`) anywhere but inside those two functions;
//! - GPUI's `reveal_path(` or `open_with_system(` anywhere but the assets
//!   page's "Open" (`claudius-app/src/assets.rs`, U12d2: an inert type is
//!   opened through `open_app_url`, anything else only revealed);
//! - a `TextView::new(` / `TextView::markdown(` in a crate's `src` without
//!   an `.on_link_click(` in the same file: without a handler gpui-kit's
//!   `TextView` opens a clicked link with `cx.open_url` itself.
//!
//! Comment lines are skipped. The scan checks that it saw the files and the
//! call sites it exists for. The shell's own router (`Shell::open_url`,
//! called as `this.` / `self.` / `s.` / `shell.`) is not the OS's.

use std::path::{Path, PathBuf};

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
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// The receiver right before `.<name>(` at `at` in `line`: the identifier
/// (letters, digits, `_`) ending there, or `App::` for a path call.
fn receiver(line: &str, at: usize) -> &str {
    let before = &line[..at];
    if before.ends_with("App::") {
        return "App::";
    }
    let Some(dotless) = before.strip_suffix('.') else {
        return "";
    };
    let start = dotless
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    &dotless[start..]
}

fn is_gpui_context(recv: &str) -> bool {
    recv == "cx" || recv.ends_with("_cx") || recv == "app" || recv == "App::"
}

/// Every `(file, line number, function, text)` where `needle` is called on
/// a receiver `keep` accepts, outside comment lines. `function` is the last
/// `fn` declared above it in the file.
fn calls(
    files: &[PathBuf],
    needle: &str,
    keep: impl Fn(&str) -> bool,
) -> Vec<(String, usize, String, String)> {
    let root = crates();
    let mut out = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(file).unwrap();
        let mut current_fn = String::new();
        for (n, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") {
                continue;
            }
            if let Some(i) = t.find("fn ") {
                let name: String = t[i + 3..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() && (i == 0 || t[..i].ends_with(' ')) {
                    current_fn = name;
                }
            }
            let mut from = 0;
            while let Some(i) = line[from..].find(needle) {
                let at = from + i;
                let bounded = at == 0
                    || !line[..at]
                        .chars()
                        .last()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                if bounded && keep(receiver(line, at)) {
                    let rel = file
                        .strip_prefix(&root)
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('\\', "/");
                    out.push((rel, n + 1, current_fn.clone(), line.trim().to_owned()));
                }
                from = at + needle.len();
            }
        }
    }
    out
}

fn all_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates()).unwrap().flatten() {
        for sub in ["src", "tests", "examples"] {
            rust_files(&entry.path().join(sub), &mut files);
        }
    }
    files.sort();
    files
}

#[test]
fn the_os_url_handler_is_reached_only_through_the_two_doors() {
    let files = all_files();
    assert!(files.len() > 500, "scanned only {} files", files.len());
    let open_url = pat(&["open", "_url("]);
    let found = calls(&files, &open_url, is_gpui_context);
    let (doors, stray): (Vec<_>, Vec<_>) = found.into_iter().partition(|(f, _, func, _)| {
        f == "claudius-context-menu/src/links.rs"
            && (func == "open_external" || func == "open_app_url")
    });
    assert!(
        stray.is_empty(),
        "a raw OS open (use claudius_context_menu::open_external or open_app_url):\n{}",
        stray
            .iter()
            .map(|(f, n, _, t)| format!("  {f}:{n}: {t}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let funcs: Vec<&str> = doors.iter().map(|(_, _, f, _)| f.as_str()).collect();
    assert_eq!(
        funcs,
        ["open_external", "open_app_url"],
        "the two doors call the OS once each"
    );
    // The scan sees the router calls it must leave alone.
    let router = calls(&files, &open_url, |r| r == "this" || r == "s");
    assert!(router.len() > 20, "{} router calls", router.len());
}

#[test]
fn reveal_and_open_with_system_only_in_the_assets_open() {
    let files = all_files();
    for name in [pat(&["reveal", "_path("]), pat(&["open_with", "_system("])] {
        let found = calls(&files, &name, |r| !r.is_empty());
        let stray: Vec<_> = found
            .iter()
            .filter(|(f, ..)| f != "claudius-app/src/assets.rs")
            .collect();
        assert!(
            stray.is_empty(),
            "{name} outside the assets Open: {stray:?}"
        );
        if name.starts_with("reveal") {
            assert_eq!(
                found.len(),
                1,
                "the assets Open reveals what it doesn't open"
            );
        } else {
            assert!(found.is_empty(), "the assets Open opens via open_app_url");
        }
    }
}

#[test]
fn every_text_view_in_the_app_handles_its_link_clicks() {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates()).unwrap().flatten() {
        rust_files(&entry.path().join("src"), &mut files);
    }
    let ctors = [
        pat(&["TextView::", "new("]),
        pat(&["TextView::", "markdown("]),
    ];
    let handler = pat(&[".on_link", "_click("]);
    let mut seen = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        if ctors.iter().any(|c| code.contains(c.as_str())) {
            seen += 1;
            assert!(
                code.contains(&handler),
                "{} builds a TextView without on_link_click: its links would open raw",
                file.display()
            );
        }
    }
    assert!(seen >= 2, "found {seen} TextView sites");
}
