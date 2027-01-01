//! GF921: the Files and Git editors color only the lines a key changes, not
//! the whole file. The colors must be a whole parse's, whatever the edits:
//! random ones over real code (as claudius-chat's `incremental_highlight`),
//! at several cursors at once, and through a real editor.

#![cfg(target_os = "macos")]

use std::ops::Range;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_kit::base::input::a11y_testing::text_runs_built;
use gpui_kit::component::highlighter::editor_testing::{self, Editor as Parse, lines_parsed};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, RopeExt as _};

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

/// The highlight name of each byte: a run may be split where a line was
/// parsed anew.
fn names(len: usize, highlights: &[(Range<usize>, &'static str)]) -> Vec<&'static str> {
    let mut names = vec![""; len];
    for (range, name) in highlights {
        names[range.clone()].fill(name);
    }
    names
}

#[test]
fn random_edits_color_as_a_whole_parse() {
    let mut rng = Rng(921);
    let mut parsed = 0;
    let mut whole = 0;
    for (language, code) in samples() {
        let mut editor = Parse::new(language, &code).expect(language);
        for step in 0..60 {
            // One key, or the same at up to three cursors (from the last one,
            // as the editor applies them).
            let mut at: Vec<usize> = (0..1 + rng.below(3))
                .map(|_| boundary(editor.text(), rng.below(editor.text().len() + 1)))
                .collect();
            at.sort_unstable();
            at.dedup();
            let new = EDITS[rng.below(EDITS.len())];
            let mut end = editor.text().len();
            for start in at.into_iter().rev() {
                let to = match rng.below(3) {
                    0 => boundary(editor.text(), start + rng.below(30)).min(end),
                    _ => start,
                };
                editor.edit(start..to.max(start), new);
                end = start;
            }
            parsed += editor.settle();
            whole += editor.text().lines().count() as u64;
            let expected = names(
                editor.text().len(),
                &editor_testing::whole(language, editor.text()),
            );
            let got = names(editor.text().len(), editor.highlights());
            if let Some(at) = (0..got.len()).find(|&i| got[i] != expected[i]) {
                panic!(
                    "{language}, step {step}, {new:?}: byte {at} is {:?}, not {:?}, in\n{}",
                    got[at],
                    expected[at],
                    editor.text()
                );
            }
        }
    }
    assert!(parsed < whole, "{parsed} lines of {whole}");
}

struct Host(Entity<EditorState>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(Editor::new(&self.0).h_full())
    }
}

/// Lines of 39 bytes.
fn lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("    let value_{i:04} = compute({i:04}, 7);\n"))
        .collect()
}

struct Ui {
    editor: Entity<EditorState>,
    cx: VisualTestContext,
}

fn open(text: String) -> Ui {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language("rust")
                        .searchable(false)
                        .default_value(text)
                });
                cx.new(|_| Host(editor))
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.run_until_parked();
    let editor = cx.read(|cx| host.read(cx).0.clone());
    Ui { editor, cx }
}

impl Ui {
    fn cursor(&mut self, at: usize) {
        let editor = self.editor.clone();
        self.cx.update(|window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                let at = state.text().offset_to_position(at);
                state.set_cursor_position(at, window, cx);
            });
        });
        self.cx.run_until_parked();
    }

    /// Types `key`; the lines parsed for it here (not in the background).
    fn key(&mut self, key: &str) -> u64 {
        let before = lines_parsed();
        self.cx.simulate_input(key);
        self.cx.run_until_parked();
        lines_parsed() - before
    }
}

/// A key in the middle of a 60 KB file parsed its 1,500 lines.
#[test]
fn a_key_in_a_large_file_parses_its_line_only() {
    let mut ui = open(lines(1500));
    ui.cursor(30_007);
    let first = ui.key("x");
    assert!(first <= 8, "{first} lines for the first key");
    let next = ui.key("y");
    assert!((1..=8).contains(&next), "{next} lines for the next one");
}

/// Past 64 KB the whole file is parsed in the background, and back under it
/// the next key takes a whole parse once.
#[test]
fn a_file_that_grows_past_the_limit_and_back_is_colored_again() {
    let text = lines(1500);
    let long = "// a long comment line\n".repeat(500);
    let mut ui = open(text);
    ui.cursor(30_000);
    let editor = ui.editor.clone();
    ui.cx.update(|window, cx| {
        editor.update(cx, |state, cx| state.insert(long, window, cx));
    });
    ui.cx.run_until_parked();
    assert_eq!(ui.key("a"), 0, "in the background");
    ui.cx.update(|window, cx| {
        editor.update(cx, |state, cx| state.set_value(lines(100), window, cx));
    });
    ui.cx.run_until_parked();
    ui.cursor(2_000);
    let next = ui.key("b");
    assert!((1..=100).contains(&next), "{next} lines");
    let after = ui.key("c");
    assert!((1..=8).contains(&after), "{after} lines");
}

/// GF922: 300 letters taken by held Backspace (or Delete) come back with one
/// undo, as one change: one event and one parse, not 300.
#[test]
fn undoing_many_deletes_is_one_change() {
    for (key, at) in [("backspace", 30_000), ("delete", 30_000)] {
        let text = lines(1500);
        let mut ui = open(text.clone());
        ui.cursor(at);
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let (n, editor) = (changes.clone(), ui.editor.clone());
        let _events = ui.cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, e: &InputEvent, _| {
                n.set(n.get() + usize::from(matches!(e, InputEvent::Change)));
            })
        });
        for _ in 0..300 {
            ui.cx.simulate_keystrokes(key);
        }
        ui.cx.run_until_parked();
        let value = |ui: &mut Ui| ui.cx.read(|cx| editor.read(cx).value().to_string());
        let deleted = value(&mut ui);
        assert_eq!(deleted.len(), text.len() - 300, "{key}");
        for (stroke, then) in [("cmd-z", &text), ("cmd-shift-z", &deleted)] {
            changes.set(0);
            let parsed = lines_parsed();
            ui.cx.simulate_keystrokes(stroke);
            ui.cx.run_until_parked();
            assert!(value(&mut ui) == *then, "{key}, {stroke}");
            assert_eq!(changes.get(), 1, "{key}, {stroke}");
            let parsed = lines_parsed() - parsed;
            assert!(parsed <= 40, "{key}, {stroke}: {parsed} lines");
        }
    }
}

/// GF929: with a screen reader on, the editor's text is described again for
/// a key, not for each draw.
#[test]
fn a_draw_describes_the_text_to_a_screen_reader_once() {
    let mut ui = open(lines(1500));
    ui.cursor(30_000);
    ui.cx.simulate_a11y_activation();
    let draw = |ui: &mut Ui| {
        ui.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        ui.cx.run_until_parked();
    };
    draw(&mut ui);
    let first = text_runs_built();
    assert!(first > 0, "the screen reader is on");
    for _ in 0..10 {
        draw(&mut ui);
    }
    assert_eq!(text_runs_built() - first, 0, "draws");
    ui.cx.simulate_input("x");
    draw(&mut ui);
    assert!((1..=2).contains(&(text_runs_built() - first)), "a key");
}
