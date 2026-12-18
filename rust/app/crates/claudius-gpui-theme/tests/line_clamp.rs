//! Every port of Tailwind's `line-clamp-N` draws Chromium's last line:
//! `claudius_gpui_theme::clamp::clamped_text` (U36c2), not GPUI's own
//! clamp.
//!
//! GPUI's `line_clamp(n)` is not the browser's: bare, it draws no "…", it
//! counts only soft wraps and its wrapped-line cache doesn't key on the
//! clamp (`claudius-chat/tests/gpui_line_clamp.rs` pins all three); with
//! `text_ellipsis()` (U36c, U36c1) it ends in "…" but fills the last line
//! with the next line's words (`LineWrapper::truncate_wrapped_line`,
//! "…and API-co…" where Chromium draws "…and API-…").
//!
//! **The matcher** is a source scan, as `claudius-a11y/tests/ratchet.rs`'s:
//! each crate's `src/**/*.rs` under `rust/app/crates`, lines whose first
//! non-blank characters are `//` skipped. A `.line_clamp(` is a GPUI clamp
//! still to port: only the files in [`PENDING`] may have one, each with
//! its task, and those must still end in the ellipsis (`.text_ellipsis()`
//! before the chain's next `.child(`, `.children(` or `;`). An entry whose
//! file has no `.line_clamp(` left fails, so the list only shrinks. The
//! ported sites call `clamped_text(`.

use std::fs;
use std::path::{Path, PathBuf};

/// Files that still clamp with GPUI's `line_clamp`, and the task that
/// ports them to `clamped_text`.
const PENDING: &[(&str, &str)] = &[
    // The loop prompt (schedule/page.tsx:1002), another agent's file.
    ("claudius-schedule/src/view.rs", "U36c2a"),
    // The failed hook's reason (SystemPill.tsx:330, `line-clamp-3` in a
    // `whitespace-pre-wrap` box; opened, it is not clamped).
    ("claudius-chat/src/view.rs", "U36c2b"),
];

/// The ports of `line-clamp-2` that draw Chromium's last line: Agents,
/// Skills, Plugins, the notifications drawer, the four panel lines and
/// the Sessions page.
const PORTED: usize = 9;

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rust/app/crates")
        .to_path_buf()
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// A clamp site: the file (relative to `rust/app/crates`), its line, and
/// whether it ends in the ellipsis.
#[derive(Debug)]
struct Site {
    file: String,
    line: usize,
    ellipsis: bool,
}

/// A file's code lines (comments skipped), joined, with each byte's
/// source line.
fn code_of(src: &str) -> (String, Vec<usize>) {
    let mut code = String::new();
    let mut line_of = Vec::new();
    for (i, l) in src.lines().enumerate() {
        if l.trim_start().starts_with("//") {
            continue;
        }
        code.push_str(l);
        code.push('\n');
        line_of.resize(code.len(), i + 1);
    }
    (code, line_of)
}

/// The `.line_clamp(` sites in `src` (one file's text), comments skipped.
fn sites_in(file: &str, src: &str) -> Vec<Site> {
    let (code, line_of) = code_of(src);
    let mut out = Vec::new();
    for (at, _) in code.match_indices(".line_clamp(") {
        let rest = &code[at..];
        let end = [".child(", ".children(", ";"]
            .iter()
            .filter_map(|t| rest.find(t))
            .min()
            .unwrap_or(rest.len());
        out.push(Site {
            file: file.to_owned(),
            line: line_of[at],
            ellipsis: rest[..end].contains(".text_ellipsis()"),
        });
    }
    out
}

/// The `clamped_text(` calls in `src`, comments skipped (its definition,
/// `fn clamped_text(`, aside).
fn ports_in(src: &str) -> usize {
    let (code, _) = code_of(src);
    code.match_indices("clamped_text(")
        .filter(|(at, _)| !code[..*at].ends_with("fn "))
        .count()
}

/// Every crate's `src` files: (path relative to `rust/app/crates`, text).
fn sources() -> Vec<(String, String)> {
    let root = crates_dir();
    let mut crates: Vec<PathBuf> = fs::read_dir(&root)
        .expect("rust/app/crates")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("src").is_dir())
        .collect();
    crates.sort();
    let mut out = Vec::new();
    for c in crates {
        let mut files = Vec::new();
        rs_files(&c.join("src"), &mut files);
        files.sort();
        for f in files {
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, fs::read_to_string(&f).unwrap()));
        }
    }
    out
}

fn all_sites() -> Vec<Site> {
    sources()
        .iter()
        .flat_map(|(rel, src)| sites_in(rel, src))
        .collect()
}

#[test]
fn every_line_clamp_draws_chromium_s_last_line() {
    let sites = all_sites();
    let gpui: Vec<&Site> = sites
        .iter()
        .filter(|s| !PENDING.iter().any(|(f, _)| *f == s.file))
        .collect();
    assert!(
        gpui.is_empty(),
        "GPUI's `.line_clamp(..)` fills the last line with the next line's \
         words; port it with `claudius_gpui_theme::clamp::clamped_text`: \
         {gpui:#?}"
    );
    let ports: usize = sources().iter().map(|(_, src)| ports_in(src)).sum();
    assert!(ports >= PORTED, "{ports} `clamped_text(` calls");
}

#[test]
fn a_pending_clamp_still_ends_in_an_ellipsis() {
    let sites = all_sites();
    let bare: Vec<&Site> = sites.iter().filter(|s| !s.ellipsis).collect();
    assert!(
        bare.is_empty(),
        "`.line_clamp(..)` without `.text_ellipsis()` (the browser's \
         `line-clamp` ends in \"…\"): {bare:#?}"
    );
}

#[test]
fn a_pending_entry_still_has_a_gpui_clamp() {
    let sites = all_sites();
    for (file, why) in PENDING {
        assert!(
            sites.iter().any(|s| s.file == *file),
            "{file} ({why}) has no `.line_clamp(` left: drop its PENDING entry"
        );
    }
}

#[test]
fn the_matcher_reads_a_chain_up_to_its_child() {
    let src = "\
div()
    .line_clamp(2)
    .text_ellipsis()
    .child(a);
div().line_clamp(3).text_ellipsis().child(b);
div()
    .line_clamp(2)
    .text_color(c)
    .text_ellipsis()
    .child(d);
// .line_clamp(9) in a comment
div()
    .line_clamp(2)
    .child(e)
    .text_ellipsis();
d.when(x, |d| d.line_clamp(2).text_ellipsis())
    .child(f);
d.line_clamp(2).children(g).text_ellipsis();
";
    let got: Vec<(usize, bool)> = sites_in("x.rs", src)
        .into_iter()
        .map(|s| (s.line, s.ellipsis))
        .collect();
    // The ellipsis after the `.child(` belongs to the parent, not the clamp.
    assert_eq!(
        got,
        [
            (2, true),
            (5, true),
            (7, true),
            (13, false),
            (16, true),
            (18, false)
        ]
    );
}

#[test]
fn the_matcher_counts_the_ports_not_the_definition_or_comments() {
    let src = "\
pub fn clamped_text(text: T, lines: usize) -> ClampedText {
div().child(clamped_text(desc, 2));
    // clamped_text(in, a_comment)
let t = clamp::clamped_text(p, 2);
";
    assert_eq!(ports_in(src), 2);
}
