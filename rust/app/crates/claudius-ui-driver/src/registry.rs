//! The `debug_selector`s the native sources define, read from
//! `rust/app/crates/*/src/**/*.rs` (this crate's own sources left out).
//!
//! GPUI keeps a frame's selectors in a private map (`Frame::debug_bounds`)
//! and only answers `VisualTestContext::debug_bounds(selector)`, so the
//! driver can't list what a frame registered. It lists instead which of the
//! selectors the sources define are drawn ([`crate::Drive`]'s panics), and
//! the alias test checks each alias target against them.
//!
//! What counts, from a small Rust lexer (comments, strings, raw strings and
//! char literals skipped properly):
//! - **exact**: a string literal inside a `debug_selector(..)` call, or one
//!   bound by `let name = "…"` / `let name = format!("…")` (no placeholder)
//!   where `name` is used inside a `debug_selector(..)` call of that file;
//! - **templates**: a `format!("prefix{x}")` (one placeholder, at the end)
//!   in a file that calls `debug_selector(..)`: the per-index selectors
//!   (`format!("tab-{idx}")`) are built that way, often passed through
//!   helpers, so a template counts wherever its file draws selectors;
//! - **loose**: every selector-shaped string literal of such a file, for the
//!   panics' "drawn now" list only (a selector passed in from a match arm
//!   or a helper isn't exact; probing a literal that isn't one costs
//!   nothing).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The selectors found in a tree of crates.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Registry {
    /// Selectors given as literals to (or bound for) `debug_selector`.
    pub exact: BTreeSet<String>,
    /// The literal prefixes of `format!("prefix{x}")` selectors.
    pub templates: BTreeSet<String>,
    /// Every selector-shaped literal in a file that draws selectors.
    pub loose: BTreeSet<String>,
}

impl Registry {
    /// `rust/app/crates`, from this crate's manifest.
    pub fn app_crates() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates/claudius-ui-driver has a parent")
            .to_path_buf()
    }

    /// The scan of `rust/app/crates`, plus the running test's own
    /// `tests/` (cargo sets `CARGO_MANIFEST_DIR` for it), so a fixture
    /// view's selectors list too; once per test binary.
    pub fn global() -> &'static Registry {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let mut reg = Registry::scan(&Self::app_crates());
            if let Some(dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
                let mut files = Vec::new();
                collect_rs(&Path::new(&dir).join("tests"), &mut files);
                files.sort();
                for f in files {
                    if let Ok(src) = std::fs::read_to_string(&f) {
                        reg.add_source(&src);
                    }
                }
            }
            reg
        })
    }

    /// Scans `<crates>/*/src/**/*.rs`, leaving this crate out.
    pub fn scan(crates: &Path) -> Registry {
        let mut reg = Registry::default();
        let mut files = Vec::new();
        let Ok(dirs) = std::fs::read_dir(crates) else {
            return reg;
        };
        for d in dirs.flatten() {
            if d.file_name() == env!("CARGO_PKG_NAME") {
                continue;
            }
            collect_rs(&d.path().join("src"), &mut files);
        }
        files.sort();
        for f in files {
            if let Ok(src) = std::fs::read_to_string(&f) {
                reg.add_source(&src);
            }
        }
        reg
    }

    /// Adds what one source file defines.
    pub fn add_source(&mut self, src: &str) {
        let toks = lex(src);
        // `debug_selector ( … )` spans: their literals and the names used.
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for i in 0..toks.len() {
            if toks[i] == Tok::Ident("debug_selector".into())
                && toks.get(i + 1) == Some(&Tok::Punct('('))
            {
                let mut depth = 0usize;
                let mut j = i + 1;
                while j < toks.len() {
                    match toks[j] {
                        Tok::Punct('(') => depth += 1,
                        Tok::Punct(')') => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                spans.push((i + 2, j));
            }
        }
        if spans.is_empty() {
            return;
        }
        let mut used: BTreeSet<&str> = BTreeSet::new();
        for &(a, b) in &spans {
            for t in &toks[a..b.min(toks.len())] {
                match t {
                    Tok::Str(s) => match shape(s) {
                        Shape::Plain => {
                            self.exact.insert(s.clone());
                        }
                        Shape::Template(p) => {
                            self.templates.insert(p);
                        }
                        Shape::Other => {}
                    },
                    Tok::Ident(n) => {
                        used.insert(n);
                    }
                    Tok::Punct(_) => {}
                }
            }
        }
        // `let name = "…"` / `let name = format!("…")`, `name` used above.
        let mut bound: BTreeMap<&str, &str> = BTreeMap::new();
        for i in 0..toks.len() {
            if toks[i] != Tok::Ident("let".into()) {
                continue;
            }
            let at = if toks.get(i + 1) == Some(&Tok::Ident("mut".into())) {
                i + 2
            } else {
                i + 1
            };
            let Some(Tok::Ident(name)) = toks.get(at) else {
                continue;
            };
            // Past an optional type annotation, to the `=`.
            let mut j = at + 1;
            while j < toks.len() && j < i + 8 && toks[j] != Tok::Punct('=') {
                j += 1;
            }
            if toks.get(j) != Some(&Tok::Punct('=')) {
                continue;
            }
            let lit = match (toks.get(j + 1), toks.get(j + 2), toks.get(j + 3)) {
                (Some(Tok::Str(s)), _, _) => Some(s),
                (Some(Tok::Ident(f)), Some(Tok::Punct('!')), Some(Tok::Punct('(')))
                    if f == "format" =>
                {
                    match toks.get(j + 4) {
                        Some(Tok::Str(s)) => Some(s),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(s) = lit {
                bound.insert(name, s);
            }
        }
        for (name, s) in bound {
            if used.contains(name) {
                match shape(s) {
                    Shape::Plain => {
                        self.exact.insert(s.to_owned());
                    }
                    Shape::Template(p) => {
                        self.templates.insert(p);
                    }
                    Shape::Other => {}
                }
            }
        }
        // Templates anywhere in the file, and the loose literals.
        for i in 0..toks.len() {
            if let Tok::Str(s) = &toks[i] {
                let in_format = i >= 3
                    && toks[i - 1] == Tok::Punct('(')
                    && toks[i - 2] == Tok::Punct('!')
                    && toks[i - 3] == Tok::Ident("format".into());
                match shape(s) {
                    Shape::Template(p) if in_format => {
                        self.templates.insert(p);
                    }
                    Shape::Plain if selector_shaped(s) => {
                        self.loose.insert(s.clone());
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether `selector` is defined: an exact selector, or, for a family
    /// (`"tab-{n}"`), a template with its prefix.
    pub fn defines(&self, selector: &str) -> bool {
        match selector.strip_suffix("{n}") {
            Some(prefix) => self.templates.contains(prefix),
            None => self.exact.contains(selector),
        }
    }

    /// The candidates to probe for a "drawn now" list: the exact and loose
    /// selectors, and each template with the indices `0..per_template`.
    pub fn candidates(&self, per_template: usize) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self.exact.union(&self.loose).cloned().collect();
        for p in &self.templates {
            for i in 0..per_template {
                out.insert(format!("{p}{i}"));
            }
        }
        out
    }
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

enum Shape {
    /// No placeholder.
    Plain,
    /// One placeholder, at the end, after a non-empty prefix.
    Template(String),
    Other,
}

fn shape(s: &str) -> Shape {
    match s.find('{') {
        None => Shape::Plain,
        Some(0) => Shape::Other,
        Some(i) => {
            let rest = &s[i..];
            if rest.ends_with('}') && rest[1..].find(['{', '}']) == Some(rest.len() - 2) {
                Shape::Template(s[..i].to_owned())
            } else {
                Shape::Other
            }
        }
    }
}

/// `tab-2`, `nav-nav.chat`, `sys-Settings`, `composer`: a lowercase
/// letter, then letters, digits, `-`, `_` or `.`.
fn selector_shaped(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| c.is_ascii_lowercase())
        && it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Ident(String),
    /// A string literal's text, escapes left as written.
    Str(String),
    Punct(char),
}

/// Identifiers, string literals and punctuation; comments, whitespace,
/// numbers, char literals and lifetimes dropped.
fn lex(src: &str) -> Vec<Tok> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < c.len() {
                if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if ch == '"' {
            let mut s = String::new();
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && i + 1 < c.len() {
                    s.push(c[i]);
                    i += 1;
                }
                s.push(c[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if (ch == 'r' || ch == 'b')
            && raw_start(&c, i).is_some()
            && (i == 0 || !is_ident(c[i - 1]))
        {
            let (hashes, body) = raw_start(&c, i).unwrap_or_default();
            let mut j = body;
            let mut s = String::new();
            while j < c.len() {
                if c[j] == '"' && (1..=hashes).all(|k| c.get(j + k) == Some(&'#')) {
                    break;
                }
                s.push(c[j]);
                j += 1;
            }
            i = j + 1 + hashes;
            out.push(Tok::Str(s));
        } else if ch == '\'' {
            // A char literal ('x', '\n', '\u{1F600}') or a lifetime ('a).
            if c.get(i + 1) == Some(&'\\') {
                i += 2;
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if c.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
                while i < c.len() && is_ident(c[i]) {
                    i += 1;
                }
            }
        } else if is_ident(ch) {
            let start = i;
            while i < c.len() && is_ident(c[i]) {
                i += 1;
            }
            let word: String = c[start..i].iter().collect();
            if !ch.is_ascii_digit() {
                out.push(Tok::Ident(word));
            }
        } else {
            if !ch.is_whitespace() {
                out.push(Tok::Punct(ch));
            }
            i += 1;
        }
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// At `r"`, `r#"`, `br"` …: the number of `#`s and where the body starts.
fn raw_start(c: &[char], i: usize) -> Option<(usize, usize)> {
    let mut j = i;
    if c[j] == 'b' {
        j += 1;
    }
    if c.get(j) != Some(&'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0;
    while c.get(j) == Some(&'#') {
        hashes += 1;
        j += 1;
    }
    (c.get(j) == Some(&'"')).then_some((hashes, j + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(src: &str) -> Registry {
        let mut r = Registry::default();
        r.add_source(src);
        r
    }

    #[test]
    fn literals_in_calls_and_bound_names_are_exact() {
        let r = reg(r#"
            fn a() {
                let label_selector = format!("tab-label-{idx}");
                let mut plain = "bound-plain";
                let unused = "not-a-selector";
                div().debug_selector(|| "direct".into())
                     .debug_selector(move || label_selector.clone())
                     .debug_selector(move || { let x = plain; x.into() })
                     .debug_selector(|| format!("row-{i}"))
                     .debug_selector(|| pick(one(two()), "nested-deep").into())
                     .debug_selector(|| format!("mid-{i}-tail"))
                     .debug_selector(|| format!("pair-{a}-{b}"))
                     .debug_selector(|| format!("{ID}-status"));
                let shapes = ["Upper", "has space", "ok-shape"];
                let hint = "hint-{n}";
            }
        "#);
        assert_eq!(
            r.exact,
            ["bound-plain", "direct", "nested-deep"]
                .map(String::from)
                .into()
        );
        assert_eq!(r.templates, ["row-", "tab-label-"].map(String::from).into());
        assert!(r.loose.contains("not-a-selector") && r.loose.contains("ok-shape"));
        assert!(!r.loose.contains("Upper") && !r.loose.contains("has space"));
        assert!(r.defines("direct") && r.defines("row-{n}") && r.defines("tab-label-{n}"));
        assert!(!r.defines("not-a-selector") && !r.defines("row-1") && !r.defines("direct{n}"));
    }

    #[test]
    fn comments_chars_and_raw_strings_are_skipped() {
        let r = reg(r##"
            // .debug_selector(|| "in-a-comment".into())
            /* .debug_selector(|| "in-a-block".into()) /* nested */ */
            fn b<'a>(x: &'a str) {
                let q = '"';
                let p = '(';
                let raw = r#"" .debug_selector(|| "raw")"#;
                div().debug_selector(|| "after-chars".into());
            }
        "##);
        assert_eq!(r.exact, ["after-chars".to_owned()].into());
    }

    #[test]
    fn scan_reads_each_crates_src_but_this_ones() {
        let root = std::env::temp_dir().join(format!("ui-driver-scan-{}", std::process::id()));
        let file = |rel: &str, src: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, src).unwrap();
        };
        let call = |s: &str| format!("fn f() {{ div().debug_selector(|| \"{s}\".into()); }}");
        file("other/src/view/deep.rs", &call("theirs"));
        file("other/src/notes.txt", &call("not-rust"));
        file("other/tests/t.rs", &call("a-test"));
        file(
            concat!(env!("CARGO_PKG_NAME"), "/src/lib.rs"),
            &call("ours"),
        );
        let r = Registry::scan(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(r.exact, ["theirs".to_owned()].into());
    }

    #[test]
    fn a_file_without_selectors_adds_nothing() {
        let r = reg(r#"fn c() { let s = format!("tab-{i}"); let t = "loose"; }"#);
        assert_eq!(r, Registry::default());
    }

    #[test]
    fn candidates_expand_the_templates() {
        let r = reg(
            r#"fn d() { div().debug_selector(|| format!("t-{i}")).debug_selector(|| "x".into()); }"#,
        );
        let c = r.candidates(3);
        assert_eq!(c, ["t-0", "t-1", "t-2", "x"].map(String::from).into());
    }
}
