//! U36c2: [`claudius_gpui_theme::clamp`]'s rule against Chromium, one test
//! per golden case.
//!
//! `tests/fixtures/clamp_golden.json` is headless Chromium's
//! `-webkit-line-clamp: 2` (playwright 1.59.1's headless shell, a static
//! page, Geist Regular 10px, the Agents description's size): per case the
//! text, the box width, the unclamped twin's lines (UTF-8 byte ranges,
//! the white space or `\n` that ends a line kept in it), the x of every
//! char boundary on the last allowed line, its grapheme boundaries
//! (`Intl.Segmenter`), the "…"'s advance, and where Chromium cut (`keep`:
//! the bytes kept before the "…"; `null` when the text is drawn whole). A
//! kept char is the one Chromium reports twice (its truncated line is
//! painted from a copy). The recorder is the clone's
//! `scratch/chrome/golden.mjs` (U36c2's report).
//!
//! Each test feeds Chromium's own lines and advances to the rule, so the
//! rule is checked apart from GPUI's line breaking.

use std::collections::HashMap;
use std::ops::Range;

use claudius_gpui_theme::clamp::{
    ELLIPSIS, collapse_white_space, is_cut, last_line_keep, visual_lines, wrap_line,
};
use serde_json::Value;

struct Case {
    text: String,
    width: f32,
    max: usize,
    ellipsis: f32,
    lines: Vec<Range<usize>>,
    x: HashMap<usize, f32>,
    graphemes: Vec<usize>,
    keep: Option<usize>,
    drawn_last_line: Option<String>,
}

fn golden() -> Value {
    serde_json::from_str(include_str!("fixtures/clamp_golden.json")).expect("the golden is JSON")
}

fn case(name: &str) -> Case {
    let g = golden();
    let c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no golden case {name}"));
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let byte = |v: &Value| v.as_u64().unwrap() as usize;
    Case {
        text: c["text"].as_str().unwrap().to_owned(),
        width: num(&c["width"]),
        max: byte(&c["lines_max"]),
        ellipsis: num(&c["ellipsis_width"]),
        lines: c["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| byte(&l["start"])..byte(&l["end"]))
            .collect(),
        x: c["x"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (byte(&p[0]), num(&p[1])))
            .collect(),
        graphemes: c["graphemes"]
            .as_array()
            .unwrap()
            .iter()
            .map(byte)
            .collect(),
        keep: c["keep"].as_u64().map(|k| k as usize),
        drawn_last_line: c["drawn_last_line"].as_str().map(str::to_owned),
    }
}

/// Runs the rule on a golden case and checks Chromium's lines and cut.
fn check(name: &str) {
    let c = case(name);
    // The lines: Chromium's soft wraps (a line start after anything but a
    // `\n`) and the text's hard breaks.
    let wraps: Vec<usize> = c
        .lines
        .iter()
        .skip(1)
        .map(|l| l.start)
        .filter(|&s| c.text.as_bytes()[s - 1] != b'\n')
        .collect();
    assert_eq!(visual_lines(&c.text, &wraps), c.lines, "{name}: the lines");
    assert_eq!(
        is_cut(&c.text, &c.lines, c.max),
        c.keep.is_some(),
        "{name}: whether Chromium ends in \"…\""
    );
    let Some(keep) = c.keep else {
        return;
    };
    let last = c.lines[c.max - 1].clone();
    let x = |b: usize| -> f32 {
        *c.x.get(&b)
            .unwrap_or_else(|| panic!("{name}: Chromium gave no x for byte {b}"))
    };
    let got = last_line_keep(&c.text, last.clone(), c.width, c.ellipsis, &c.graphemes, x);
    let drawn = |k: usize| format!("{}{ELLIPSIS}", &c.text[last.start..k]);
    assert_eq!(drawn(got), drawn(keep), "{name}: the last line");
    assert_eq!(Some(drawn(keep)), c.drawn_last_line, "{name}: the golden");
}

const CASES: &[&str] = &[
    "fits_after_the_words",
    "trims_the_last_word",
    "trims_a_comma",
    "keeps_a_comma",
    "hangs_the_wrap_space",
    "keeps_a_space_before_the_ellipsis",
    "a_long_word_on_the_last_line",
    "one_word_wider_than_the_box",
    "a_hard_break_ends_the_last_line",
    "a_hard_break_line_trimmed",
    "an_empty_last_line",
    "trailing_spaces_hang",
    "a_grapheme_at_the_cut",
    "nothing_fits_keeps_one_grapheme",
];

macro_rules! golden_case {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                check(stringify!($name));
            }
        )*
    };
}

golden_case!(
    fits_after_the_words,
    trims_the_last_word,
    trims_a_comma,
    keeps_a_comma,
    hangs_the_wrap_space,
    keeps_a_space_before_the_ellipsis,
    a_long_word_on_the_last_line,
    one_word_wider_than_the_box,
    a_hard_break_ends_the_last_line,
    a_hard_break_line_trimmed,
    an_empty_last_line,
    trailing_spaces_hang,
    a_grapheme_at_the_cut,
    nothing_fits_keeps_one_grapheme,
);

#[test]
fn every_golden_case_has_its_test() {
    let g = golden();
    let names: Vec<&str> = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, CASES);
}

/// What Chromium draws in the cases, in words (the golden's
/// `drawn_last_line`), so a re-record that changes one shows here.
#[test]
fn the_golden_reads_as_chromium_drew_it() {
    let last = |name: &str| case(name).drawn_last_line;
    let ends = |name: &str, tail: &str| {
        let l = last(name).unwrap();
        assert!(l.ends_with(tail), "{name}: {l:?}");
    };
    ends("fits_after_the_words", "rmance and API-\u{2026}");
    ends("trims_the_last_word", "performance an\u{2026}");
    ends("trims_a_comma", "es correctness\u{2026}");
    ends("keeps_a_comma", "s correctness,\u{2026}");
    ends("hangs_the_wrap_space", "s, performance\u{2026}");
    ends(
        "keeps_a_space_before_the_ellipsis",
        "what changed to \u{2026}",
    );
    ends(
        "a_hard_break_ends_the_last_line",
        "second line here\u{2026}",
    );
    ends("a_hard_break_line_trimmed", "to the very edg\u{2026}");
    assert_eq!(last("an_empty_last_line").as_deref(), Some("\u{2026}"));
    ends(
        "a_grapheme_at_the_cut",
        "ng: r\u{e9}sume\u{301} caf\u{2026}",
    );
    assert_eq!(
        last("nothing_fits_keeps_one_grapheme").as_deref(),
        Some("w\u{2026}")
    );
    assert_eq!(last("one_word_wider_than_the_box"), None);
    assert_eq!(last("trailing_spaces_hang"), None);
}

#[test]
fn white_space_after_the_last_line_is_no_more_text() {
    let text = "one\ntwo\n \t\n";
    let lines = visual_lines(text, &[]);
    // A trailing `\n` ends a line: an empty one follows (GPUI draws it).
    assert_eq!(lines, [0..4, 4..8, 8..11, 11..11]);
    assert!(!is_cut(text, &lines, 2));
    assert!(is_cut("one\ntwo\nx", &visual_lines("one\ntwo\nx", &[]), 2));
    // A no-break space is text (CSS doesn't collapse it).
    assert!(is_cut(
        "one\ntwo\n\u{a0}",
        &visual_lines("one\ntwo\n\u{a0}", &[]),
        2
    ));
    assert!(!is_cut("one", &visual_lines("one", &[]), 0));
}

#[test]
fn an_unbounded_line_keeps_its_words() {
    // No width known: the "…" follows the line's words.
    let text = "ab cd \nef";
    let keep = last_line_keep(text, 0..7, f32::INFINITY, 5., &[1, 2, 3, 4, 5, 6, 7], |b| {
        b as f32
    });
    assert_eq!(&text[..keep], "ab cd");
}

#[test]
fn wrap_line_hangs_trailing_spaces_and_keeps_overflowing_words_whole() {
    fn mono(text: &str, wrap: f32) -> Vec<&str> {
        wrap_line(text, wrap, |i| i as f32)
            .into_iter()
            .map(|(r, _)| &text[r])
            .collect()
    }
    // Trailing spaces and tabs hang (U36c2c): "aaa bbb" fits in 7 even with its space.
    assert_eq!(mono("aaa bbb ccc", 7.), ["aaa bbb ", "ccc"]);
    assert_eq!(mono("aaa bbb   ccc", 7.), ["aaa bbb   ", "ccc"]);
    assert_eq!(mono("aaa\tbbb", 3.), ["aaa\t", "bbb"]);
    // Hyphen is a UAX #14 break opportunity.
    assert_eq!(mono("API-contract", 5.), ["API-", "contract"]);
    // An unbreakable word wider than the box stays whole (U36c2d).
    let long = "Pneumonoultramicroscopicsilicovolcanoconiosis";
    assert_eq!(mono(long, 10.), [long]);
    // Multiple overflowing words each take their own line (like "wm wm wm" at 12 px).
    assert_eq!(mono("wm wm wm", 1.), ["wm ", "wm ", "wm"]);
}

#[test]
fn collapse_white_space_matches_css_normal() {
    assert_eq!(
        collapse_white_space("  hello \r\n\t  world  "),
        "hello world"
    );
    assert_eq!(collapse_white_space("a\nb\rc\u{c}d"), "a b c d");
    assert_eq!(collapse_white_space(" \t\r\n "), "");
    // U+00A0 is non-breaking and not collapsible.
    assert_eq!(collapse_white_space(" a\u{a0}b "), "a\u{a0}b");
}
