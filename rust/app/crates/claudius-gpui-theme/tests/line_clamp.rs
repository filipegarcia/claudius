//! Every port of Tailwind's `line-clamp-N` is `.line_clamp(N)` with
//! `.text_ellipsis()` (U36c, U36c1).
//!
//! The browser's `line-clamp` cuts the text to N lines and ends the last one
//! in "…". GPUI's bare `line_clamp` does neither on its own: it draws no
//! "…", it counts only soft wraps (text with its own line breaks stays as
//! tall as it is), and its wrapped-line cache doesn't key on the clamp
//! (`claudius-chat/tests/gpui_line_clamp.rs` pins all three). With
//! `text_ellipsis` the text is cut first and ends in "…"
//! (`LineWrapper::truncate_wrapped_line`).
//!
//! **The matcher** is a source scan, as `claudius-a11y/tests/ratchet.rs`'s:
//! each crate's `src/**/*.rs` under `rust/app/crates`, lines whose first
//! non-blank characters are `//` skipped. A `.line_clamp(` is ported when
//! `.text_ellipsis()` comes before the chain's next `.child(`,
//! `.children(` or `;`. [`PENDING`] lists the files whose sites may still
//! be bare, each with its task; an entry whose file has no bare site left
//! fails, so the list only shrinks.

use std::fs;
use std::path::{Path, PathBuf};

/// Files whose clamps may still lack the ellipsis, and the task that adds it.
const PENDING: &[(&str, &str)] = &[(
    "claudius-app/src/sessions/view.rs",
    "U36c1a: the Sessions page, in par/briefs/WIP-FILES.txt (claudius-9a's claimed work)",
)];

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

/// The `.line_clamp(` sites in `src` (one file's text), comments skipped.
fn sites_in(file: &str, src: &str) -> Vec<Site> {
    // The code lines, joined, with each byte's source line.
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

fn all_sites() -> Vec<Site> {
    let root = crates_dir();
    let mut crates: Vec<PathBuf> = fs::read_dir(&root)
        .expect("rust/app/crates")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("src").is_dir())
        .collect();
    crates.sort();
    let mut sites = Vec::new();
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
            let src = fs::read_to_string(&f).unwrap();
            sites.extend(sites_in(&rel, &src));
        }
    }
    sites
}

#[test]
fn every_line_clamp_ends_in_an_ellipsis() {
    let sites = all_sites();
    // The scan sees the ports (agents, chat, skills, schedule,
    // notifications, the four panels and the pending files').
    assert!(sites.len() >= 10, "{sites:#?}");
    let bare: Vec<&Site> = sites
        .iter()
        .filter(|s| !s.ellipsis && !PENDING.iter().any(|(f, _)| *f == s.file))
        .collect();
    assert!(
        bare.is_empty(),
        "`.line_clamp(..)` without `.text_ellipsis()` (the browser's \
         `line-clamp` ends in \"…\"): {bare:#?}"
    );
}

#[test]
fn a_pending_entry_still_has_a_bare_clamp() {
    let sites = all_sites();
    for (file, why) in PENDING {
        assert!(
            sites.iter().any(|s| s.file == *file && !s.ellipsis),
            "{file} ({why}) has no bare `.line_clamp(` left: drop its PENDING entry"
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
