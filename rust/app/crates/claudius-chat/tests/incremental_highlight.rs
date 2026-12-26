//! U05u: a code block's syntect highlighting resumes from the first line
//! that changed (the vendored gpui-component's `highlight_code` keeps the
//! last few blocks' parser states at line starts), so a fence streaming in
//! is no longer parsed whole on every delta. The styles must be exactly a
//! fresh parse's: checked against `highlight_code_uncached` (the whole
//! block, as before) over real code in several languages, streamed in
//! random chunks, edited at random (state-changing tokens: an unterminated
//! string or comment recolors every line after it), with CRLF, very long
//! lines, the language and the theme changing, and blocks interleaved.
//! A deterministic seed, so a failure reproduces.

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, code};
use gpui::HighlightStyle;
use gpui_kit::component::highlighter::{HighlightTheme, code_block_testing, highlight_code};

type Styles = Vec<(std::ops::Range<usize>, HighlightStyle)>;

/// The app's code theme (github-dark-default's syntax colors) and
/// gpui-component's own light and dark ones, whose colors differ.
fn themes() -> Vec<Arc<HighlightTheme>> {
    let mut app = (*HighlightTheme::default_dark()).clone();
    app.style = code::highlight_style(ThemeName::Dark);
    vec![
        Arc::new(app),
        HighlightTheme::default_light(),
        HighlightTheme::default_dark(),
    ]
}

/// splitmix64: a small deterministic generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `0..n` (`n > 0`; the slight modulo bias doesn't matter here).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The char boundary at or after `at`.
fn boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

const RUST: &str = r##"//! A module doc, then the bench's fence.
use std::collections::HashMap;

/// What a delta did to the rows: only these replies changed, in place.
#[derive(Debug, Clone)]
pub enum Updated {
    /// Rebuilt from scratch: the rows before, for the splice.
    Built(Transcript),
    /// Patched: the rows that changed, by index.
    Rows(Vec<usize>),
}

impl RowBuilder {
    /// Brings `transcript` up to date with `state`.
    pub fn update<'a>(&mut self, transcript: &'a mut Transcript, changed: &Changed) -> Updated {
        let Changed::Messages(ix) = changed else {
            return Updated::Built(self.rebuild(transcript));
        };
        /* a block comment /* nested */
           over two lines */
        let raw = r#"a raw "string" with // no comment
and a second line"#;
        let s = "an \"escaped\" string with a \
                 continuation";
        let c = 'x'; let b = b'\n'; let n = 0x1f_u8 as f64 * 1.5e3;
        let mut rows = Vec::with_capacity(ix.len());
        for &i in ix {
            match self.patch(transcript, i) {
                Some(r) => rows.push(r),
                None => return Updated::Built(self.rebuild(transcript)),
            }
        }
        rows.sort_unstable();
        Updated::Rows(rows)
    }
}

macro_rules! twice {
    ($e:expr) => {{ $e; $e }};
}
"##;

const TYPESCRIPT: &str = r#"import { useEffect, useState } from "react";
// A line comment, then a template literal across lines.
export function CodeBlock({ code, lang }: { code: string; lang?: string }) {
  const [html, setHtml] = useState<string | null>(null);
  const note = `highlighting ${lang ?? "text"}
    over ${code.split("\n").length} lines`;
  const re = /^```(\w+)?$/gm;
  /**
   * A doc comment.
   */
  useEffect(() => {
    let live = true;
    highlight(code, lang).then((out) => live && setHtml(out));
    return () => {
      live = false;
    };
  }, [code, lang]);
  return html ? <pre dangerouslySetInnerHTML={{ __html: html }} /> : <pre>{code}</pre>;
}
"#;

const PYTHON: &str = r#"#!/usr/bin/env python3
"""A module docstring
over three lines."""
import re
from dataclasses import dataclass


@dataclass
class Chunk:
    text: str
    start: int = 0

    def words(self) -> list[str]:
        '''Splits on spaces.'''
        return re.split(r"\s+", self.text)


def main(argv):
    total = sum(len(Chunk(a).words()) for a in argv)
    print(f"{total} words, {total / max(len(argv), 1):.2f} per arg")
    s = 'single'  # trailing comment
    return 0 if total else 1
"#;

const HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <!-- a comment
       over lines -->
  <style>
    body { font: 14px/1.5 system-ui; color: #333; }
    pre > code::before { content: "}"; }
  </style>
  <script>
    const fence = "<\/script>";
    function go(n) { return n > 1 ? `${n} times` : "once"; }
  </script>
</head>
<body class="chat" data-theme='dark'>
  <p>Hello &amp; welcome</p>
</body>
</html>
"#;

const BASH: &str = r#"#!/usr/bin/env bash
set -euo pipefail
name="${1:-world}"
cat <<EOF > out.txt
Hello, $name: $(date +%Y)
EOF
for f in *.rs; do
  if [[ -f "$f" && "$f" != *test* ]]; then
    echo "found '$f'" | tr a-z A-Z   # shout it
  fi
done
"#;

const C: &str = r#"#include <stdio.h>
#define MAX(a, b) \
    ((a) > (b) ? (a) : (b))

/* A block comment
 * with stars. */
static int count(const char *s) {
    int n = 0;
    while (*s) {
        if (*s++ == '\n') n++;   // lines
    }
    return n;
}

int main(void) {
    printf("%d\n", MAX(count("a\nb"), 1));
    return 0;
}
"#;

const YAML: &str = r#"name: rust
on:
  push:
    branches: [main]
jobs:
  test:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v4
      - run: |
          cargo fmt --all --check
          cargo test --workspace  # not a comment here
      - name: "quoted: string"
        env: { CARGO_INCREMENTAL: 0 }
"#;

/// Real code in several languages: (fence language, code).
fn samples() -> Vec<(&'static str, String)> {
    vec![
        ("rust", RUST.to_owned()),
        ("ts", TYPESCRIPT.to_owned()),
        ("tsx", TYPESCRIPT.to_owned()),
        ("python", PYTHON.to_owned()),
        ("html", HTML.to_owned()),
        ("bash", BASH.to_owned()),
        ("c", C.to_owned()),
        ("yaml", YAML.to_owned()),
        ("rust", RUST.replace('\n', "\r\n")),
        ("python", PYTHON.replace('\n', "\r\n")),
    ]
}

/// The kept highlighter's styles for `code`, asserted equal to a fresh
/// parse's.
#[track_caller]
fn check(language: &str, code: &str, theme: &HighlightTheme, what: &str) -> Styles {
    let kept = highlight_code(language, code, theme);
    let fresh = code_block_testing::highlight_code_uncached(language, code, theme);
    if kept != fresh {
        let first = kept
            .iter()
            .zip(&fresh)
            .position(|(a, b)| a != b)
            .unwrap_or(kept.len().min(fresh.len()));
        panic!(
            "{what}: `{language}` styles differ from a fresh parse at run {first} \
             (kept {:?}, fresh {:?}); code ({} bytes): {code:?}",
            kept.get(first),
            fresh.get(first),
            code.len()
        );
    }
    kept
}

#[test]
fn a_streamed_block_highlights_as_a_fresh_parse_at_every_prefix() {
    let themes = themes();
    let mut rng = Rng(0x05_u64 << 32 | 0x75);
    let mut checked = 0;
    // Chunks of 1 to 32 bytes; then 1 to 3 over the start of the CRLF
    // samples, so a chunk often ends between a `\r` and its `\n`. (Syntect
    // takes about half a millisecond a line in a debug build, and each check
    // parses the prefix whole once more.)
    for (language, sample) in samples() {
        let mut rounds = vec![(32, sample.len())];
        if sample.contains('\r') {
            rounds.push((3, sample.len().min(600)));
        }
        for (most, end) in rounds {
            let mut at = 0;
            while at < end {
                at = boundary(&sample, at + 1 + rng.below(most));
                let theme = &themes[rng.below(themes.len())];
                check(language, &sample[..at], theme, "streamed prefix");
                checked += 1;
            }
        }
    }
    assert!(checked > 900, "{checked} prefixes");
}

/// Tokens that change the state of the lines after them, and text.
const EDITS: &[&str] = &[
    "/*",
    "*/",
    "\"",
    "'",
    "`",
    "'''",
    "\"\"\"",
    "\n",
    "\r\n",
    "\r",
    "{",
    "}",
    "<!--",
    "-->",
    "#",
    "//",
    "${",
    "\\",
    "<<EOF\n",
    "\nEOF\n",
    "<script>",
    "</script>",
    "r#\"",
    "\"#",
    "|\n",
    "é",
    "日本",
    "let x = 1;\n",
    "    ",
    "(",
    ")",
];

#[test]
fn random_edits_anywhere_highlight_as_a_fresh_parse() {
    let themes = themes();
    let mut rng = Rng(0x0005_0075_0000_0001);
    for (language, sample) in samples() {
        for _ in 0..2 {
            let mut code = sample.clone();
            for step in 0..15 {
                let at = boundary(&code, rng.below(code.len() + 1));
                match rng.below(4) {
                    // An insert, often a token that opens or closes a string
                    // or comment.
                    0 | 1 => code.insert_str(at, EDITS[rng.below(EDITS.len())]),
                    // A delete.
                    2 => {
                        let end = boundary(&code, at + rng.below(40));
                        code.replace_range(at..end, "");
                    }
                    // A line replaced by another line of the sample.
                    _ => {
                        let line_start = code[..at].rfind('\n').map_or(0, |i| i + 1);
                        let line_end = code[at..].find('\n').map_or(code.len(), |i| at + i);
                        let lines: Vec<&str> = sample.lines().collect();
                        let other = lines[rng.below(lines.len())].to_owned();
                        code.replace_range(line_start..line_end, &other);
                    }
                }
                let theme = &themes[rng.below(themes.len())];
                check(language, &code, theme, &format!("edit {step}"));
                // Now and then the block streams on from where it is.
                if rng.below(8) == 0 {
                    for chunk in sample.split_inclusive(' ').take(rng.below(12)) {
                        code.push_str(chunk);
                        check(
                            language,
                            &code,
                            theme,
                            &format!("edit {step}, then appended"),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_unterminated_comment_or_string_recolors_every_line_after_it() {
    let theme = &themes()[0];
    for (language, sample, opener) in [
        ("rust", RUST, "/*"),
        ("c", C, "/*"),
        ("ts", TYPESCRIPT, "`"),
        ("python", PYTHON, "\"\"\""),
        ("html", HTML, "<!--"),
        ("rust", RUST, "\""),
    ] {
        let before = check(language, sample, theme, "the sample");
        // Opened on the second line: the lines after it change state.
        let at = sample.find('\n').unwrap() + 1;
        let next_line = at + sample[at..].find('\n').unwrap() + 1;
        let mut opened = sample.to_owned();
        opened.insert_str(at, opener);
        let after = check(language, &opened, theme, &format!("`{opener}` opened"));
        let tail = |styles: &Styles, shift: usize| -> Vec<_> {
            styles
                .iter()
                .filter(|(range, _)| range.start >= next_line + shift)
                .map(|(range, style)| (range.start - shift, range.end - shift, *style))
                .collect()
        };
        assert_ne!(
            tail(&before, 0),
            tail(&after, opener.len()),
            "`{opener}` in {language} changes the lines after it"
        );
        // Closed again: back to the sample's styles.
        assert_eq!(check(language, sample, theme, "closed again"), before);
    }
}

#[test]
fn very_long_lines_stream_and_edit_as_a_fresh_parse() {
    let theme = &themes()[0];
    let mut rng = Rng(0x0005_0075_0000_0002);
    // A 9 KB string literal on one line, then a line after it; a 9 KB JSON
    // array.
    let long_rust = format!(
        "fn main() {{\n    let s = \"{}\";\n    let t = 1;\n}}\n",
        "word // \\\" ".repeat(800)
    );
    let items: Vec<String> = (0..500)
        .map(|i| format!("{{\"k{i}\":[{i},\"v\"]}}"))
        .collect();
    let long_json = format!("[{}]\n", items.join(","));
    for (language, sample) in [("rust", long_rust), ("json", long_json)] {
        let mut at = 0;
        while at < sample.len() {
            at = boundary(&sample, at + 1 + rng.below(1_500));
            check(language, &sample[..at], theme, "long line streamed");
        }
        let mut code = sample.clone();
        for step in 0..4 {
            let at = boundary(&code, rng.below(code.len()));
            code.insert_str(at, EDITS[rng.below(EDITS.len())]);
            check(language, &code, theme, &format!("long line edit {step}"));
        }
    }
}

#[test]
fn languages_themes_and_interleaved_blocks_highlight_as_a_fresh_parse() {
    let themes = themes();
    let mut rng = Rng(0x0005_0075_0000_0003);
    // The same code in several languages, one after another.
    for language in [
        "rust",
        "c",
        "ts",
        "rust",
        "python",
        "rust",
        "no-such-language",
        "rust",
    ] {
        for theme in &themes {
            check(language, RUST, theme, "language switch");
        }
    }
    assert!(highlight_code("no-such-language", RUST, &*themes[0]).is_empty());
    // Six blocks streaming in turns (two of them Rust, one Rust with CRLF),
    // more than the highlighter keeps, so blocks are dropped and parsed
    // again; and a finished block highlighted again between the deltas.
    let streams: Vec<(&str, String)> = vec![
        ("rust", RUST.to_owned()),
        (
            "rust",
            RUST.replace("Updated", "Changed").replace("    ", "\t"),
        ),
        ("python", PYTHON.to_owned()),
        ("ts", TYPESCRIPT.to_owned()),
        ("rust", RUST.replace('\n', "\r\n")),
        ("bash", BASH.to_owned()),
    ];
    let mut at = vec![0; streams.len()];
    while at.iter().zip(&streams).any(|(&a, (_, s))| a < s.len()) {
        let i = rng.below(streams.len());
        let (language, sample) = &streams[i];
        if at[i] >= sample.len() {
            continue;
        }
        at[i] = boundary(sample, at[i] + 1 + rng.below(64));
        let theme = &themes[rng.below(themes.len())];
        check(language, &sample[..at[i]], theme, &format!("stream {i}"));
        if rng.below(8) == 0 {
            check("c", C, theme, "a finished block between deltas");
        }
    }
}

/// The bench's 400-line fence (`frames` with `BENCH_FENCE=10`): the
/// sample's body ten times over.
fn fence(times: usize) -> String {
    RUST.repeat(times)
}

#[test]
fn an_append_parses_only_the_last_line() {
    let theme = &themes()[0];
    code_block_testing::clear();
    let code = fence(10);
    let lines = code.lines().count() as u64;
    let parsed = code_block_testing::lines_parsed();
    check("rust", &code, theme, "the whole fence");
    assert_eq!(
        code_block_testing::lines_parsed() - parsed,
        lines,
        "a new block is parsed whole"
    );

    // A word onto the last line, a new line, a word onto that: each parses
    // the one line that changed (the code ends with a newline, so the first
    // append starts a new line).
    let mut code = code;
    for (append, most) in [
        ("let", 1),
        (" x", 1),
        (" = 1;\n", 1),
        ("}\n", 1),
        ("// a", 1),
    ] {
        code.push_str(append);
        let parsed = code_block_testing::lines_parsed();
        check("rust", &code, theme, "an append");
        assert_eq!(
            code_block_testing::lines_parsed() - parsed,
            most,
            "appending {append:?} parses the last line only"
        );
    }

    // The same code again (another theme, another text view): nothing parses.
    let parsed = code_block_testing::lines_parsed();
    for theme in themes() {
        check("rust", &code, &theme, "unchanged");
    }
    assert_eq!(
        code_block_testing::lines_parsed(),
        parsed,
        "unchanged code parses nothing"
    );

    // An edit on line 6 parses from there to the end.
    let line_6 = code.match_indices('\n').nth(4).unwrap().0 + 1;
    code.insert_str(line_6, "/* ");
    let parsed = code_block_testing::lines_parsed();
    check("rust", &code, theme, "an edit");
    assert_eq!(
        code_block_testing::lines_parsed() - parsed,
        code.lines().count() as u64 - 5,
        "an edit parses from its line on"
    );
}

#[test]
fn the_kept_parses_are_bounded() {
    let theme = &themes()[0];
    code_block_testing::clear();
    // A block of over 2,048 lines keeps at most 1,024 states (one every 4
    // lines by then), and an append to it parses fewer lines than that.
    let mut code = fence(60);
    let lines = code.lines().count();
    assert!((2_049..4_096).contains(&lines), "{lines} lines");
    highlight_code("rust", &code, &**theme);
    let (blocks, states) = code_block_testing::kept();
    assert_eq!(blocks, 1);
    assert_eq!(states, lines / 4 + 1, "a state every 4 lines of {lines}");
    for append in ["fn tail() {}\n", "// one", " more"] {
        code.push_str(append);
        let parsed = code_block_testing::lines_parsed();
        highlight_code("rust", &code, &**theme);
        let appended = code_block_testing::lines_parsed() - parsed;
        assert!((1..=4).contains(&appended), "{appended} lines parsed");
    }
    // Resumed from a spaced-out state, the styles are still a fresh parse's.
    check("rust", &code, theme, "appended to a long block");

    // Many blocks: only the last four are kept.
    for (i, (language, sample)) in samples().into_iter().enumerate() {
        check(language, &format!("{sample}// {i}\n"), theme, "many blocks");
    }
    let (blocks, states) = code_block_testing::kept();
    assert_eq!(blocks, 4, "the highlighter keeps four blocks");
    assert!(states <= 4 * 1_024, "{states} states");
}
