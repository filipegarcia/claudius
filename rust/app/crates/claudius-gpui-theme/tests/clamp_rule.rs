//! U36c2: [`claudius_gpui_theme::clamp`]'s rule against Chromium, one test
//! per golden case; U36c2b: the same for `white-space: pre-wrap`.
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
//! painted from a copy). U36c2 recorded the first 14 cases; U36c2a added
//! the Schedule loop prompt at the aside's width, re-recording U36c2's 14
//! byte for byte. Both goldens' recorder is `rust/scripts/clamp-golden.mjs`
//! (U36c2m moved it there from the par scratch dirs; it re-records every
//! case byte for byte).
//!
//! `tests/fixtures/clamp_pre_wrap_golden.json` (U36c2b, the same recorder)
//! is `white-space: pre-wrap; -webkit-line-clamp: 3` in Geist Mono 10.5px
//! on 20 px lines (the failed hook's reason, SystemPill.tsx:329-330), with
//! the same fields and two more: `ellipsis_x`, where the "…" was painted
//! (read from its ink, with the text transparent: pre-wrap can put it
//! after spaces, which a copy doesn't show), and `box_height`, the clamped
//! box's height (its lines).
//!
//! U36c2e/f/h (the same recorder, which re-records every earlier case byte
//! for byte) appended cases with tabs, with Blink's breaks in a URL, a
//! path and ASCII punctuation, and with a lone `\r` set through the DOM
//! (`dom` cases: as React sets the text; a static page's parser would turn
//! it into `\n`), and one `\r` case to the normal golden.
//!
//! `tests/fixtures/clamp_text_golden.json` (U36c2e/f/h,
//! `rust/scripts/clamp-text-golden.mjs`, recorded twice byte for byte)
//! holds the text rules apart from any clamp: Blink's break opportunities
//! between every two printable ASCII characters in six contexts (`pairs`),
//! every opportunity in some realistic and non-ASCII strings (`sweeps`,
//! UTF-8 byte offsets), and lines with tabs in Geist Mono and Geist
//! (`tabs`: each char's x, the font's space advance).
//!
//! Each clamp test feeds Chromium's own lines and advances to the rule,
//! so the rule is checked apart from the line breaking (`wrap_line`,
//! U36c2c) and GPUI's shaping; `tests/clamp_view.rs` checks them together.

use std::collections::HashMap;
use std::ops::Range;

use claudius_gpui_theme::clamp::{
    ELLIPSIS, Spaces, TAB_SIZE, ascii_break, break_opportunities, collapse_white_space, is_cut,
    laid_out, last_line_keep, line_advance, tab_stop, visual_lines, wrap_line, wrap_line_by,
};
use icu_segmenter::LineSegmenter;
use serde_json::Value;

const NORMAL: &str = include_str!("fixtures/clamp_golden.json");
const PRE_WRAP: &str = include_str!("fixtures/clamp_pre_wrap_golden.json");
const TEXT: &str = include_str!("fixtures/clamp_text_golden.json");

struct Case {
    name: String,
    text: String,
    spaces: Spaces,
    width: f32,
    max: usize,
    ellipsis: f32,
    lines: Vec<Range<usize>>,
    x: HashMap<usize, f32>,
    graphemes: Vec<usize>,
    keep: Option<usize>,
    drawn_last_line: Option<String>,
    /// The clamped box's height (`pre-wrap` golden only).
    box_height: Option<f32>,
}

fn golden(json: &str) -> Value {
    serde_json::from_str(json).expect("the golden is JSON")
}

fn case_in(json: &str, name: &str) -> Case {
    let g = golden(json);
    let c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no golden case {name}"));
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let byte = |v: &Value| v.as_u64().unwrap() as usize;
    Case {
        name: name.to_owned(),
        text: c["text"].as_str().unwrap().to_owned(),
        spaces: match c["white_space"].as_str().unwrap() {
            "pre-wrap" => Spaces::PreWrap,
            "normal" | "pre-line" => Spaces::Normal,
            other => panic!("{name}: white-space {other}"),
        },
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
        box_height: c["box_height"].as_f64().map(|h| h as f32),
    }
}

fn case(name: &str) -> Case {
    case_in(NORMAL, name)
}

fn pre_wrap_case(name: &str) -> Case {
    case_in(PRE_WRAP, name)
}

/// Chromium's lines of what the box lays out ([`laid_out`]): a line, or
/// the part of one, past it is white space that makes no line.
fn laid_out_lines(c: &Case) -> (&str, Vec<Range<usize>>) {
    let text = laid_out(&c.text, c.spaces);
    let end = text.len();
    let mut lines: Vec<Range<usize>> = c
        .lines
        .iter()
        .filter(|l| l.start <= end)
        .map(|l| l.start..l.end.min(end))
        .collect();
    lines.dedup();
    (text, lines)
}

/// What the rule makes of a golden case with `spaces` (the case's own, or
/// another to show what it would miss): its lines, whether it is cut, and
/// the drawn last line.
fn rule(c: &Case, spaces: Spaces) -> (Vec<Range<usize>>, bool, Option<String>) {
    let (text, lines) = laid_out_lines(c);
    // Chromium's soft wraps (a line start after anything but a `\n`).
    let wraps: Vec<usize> = lines
        .iter()
        .skip(1)
        .map(|l| l.start)
        .filter(|&s| s < text.len() && text.as_bytes()[s - 1] != b'\n')
        .collect();
    let got = visual_lines(text, &wraps);
    let cut = is_cut(text, &got, c.max, spaces);
    let last = cut.then(|| {
        let line = got[c.max - 1].clone();
        let x = |b: usize| -> f32 {
            *c.x.get(&b)
                .unwrap_or_else(|| panic!("{}: Chromium gave no x for byte {b}", c.name))
        };
        let keep = last_line_keep(
            text,
            line.clone(),
            c.width,
            c.ellipsis,
            &c.graphemes,
            x,
            spaces,
        );
        format!("{}{ELLIPSIS}", &text[line.start..keep])
    });
    (got, cut, last)
}

/// Runs the rule on a golden case and checks Chromium's lines and cut.
fn check_case(c: &Case) {
    let name = &c.name;
    let (text, lines) = laid_out_lines(c);
    let (got, cut, last) = rule(c, c.spaces);
    assert_eq!(got, lines, "{name}: the lines");
    assert_eq!(
        cut,
        c.keep.is_some(),
        "{name}: whether Chromium ends in \"…\""
    );
    if let Some(h) = c.box_height {
        assert_eq!(
            h,
            20. * got.len().min(c.max) as f32,
            "{name}: the box's lines (20 px each)"
        );
    }
    let Some(keep) = c.keep else {
        return;
    };
    let start = lines[c.max - 1].start;
    let drawn = format!("{}{ELLIPSIS}", &text[start..keep]);
    assert_eq!(
        last.as_deref(),
        Some(drawn.as_str()),
        "{name}: the last line"
    );
    assert_eq!(Some(drawn), c.drawn_last_line, "{name}: the golden");
}

fn check(name: &str) {
    check_case(&case(name));
}

fn check_pre_wrap(name: &str) {
    check_case(&pre_wrap_case(name));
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
    "schedule_loop_prompt_at_the_aside_width",
    "a_lone_cr_is_a_space",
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
    schedule_loop_prompt_at_the_aside_width,
    a_lone_cr_is_a_space,
);

const PRE_WRAP_CASES: &[&str] = &[
    "pre_wrap_hard_lines",
    "pre_wrap_spaces_before_a_break",
    "pre_wrap_keeps_the_wrap_space",
    "pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap",
    "pre_wrap_cuts_in_a_run_of_spaces",
    "pre_wrap_an_indented_line_cut",
    "pre_wrap_an_empty_last_line",
    "pre_wrap_a_line_of_spaces",
    "pre_wrap_a_final_break_makes_no_line",
    "pre_wrap_a_final_blank_line_is_a_line",
    "pre_wrap_final_spaces_after_a_break_are_a_line",
    "pre_wrap_final_spaces_hang",
    "pre_wrap_final_spaces_and_a_break",
    "pre_wrap_a_final_line_of_spaces_fits",
    "pre_wrap_a_tab",
    "pre_wrap_a_tab_before_a_break",
    "pre_wrap_a_line_too_long_before_its_break",
    "pre_wrap_a_run_wider_than_the_box",
    "hook_reason_at_the_chat_width",
    "pre_wrap_tabs_set_at_8_columns",
    "pre_wrap_a_tab_on_a_wrapped_line",
    "pre_wrap_a_tab_hangs_at_the_wrap",
    "pre_wrap_two_tabs_after_a_stop",
    "pre_wrap_a_url_breaks_after_its_query",
    "pre_wrap_a_path_breaks_after_its_dashes",
    "pre_wrap_pipes_and_equals_do_not_break",
    "pre_wrap_a_lone_cr_is_no_line_break",
    "pre_wrap_crlf_ends_a_line",
    "pre_wrap_a_lone_cr_blocks_a_break",
    "hook_reason_with_tabs_at_the_chat_width",
    "pre_wrap_a_tab_stops_from_its_wrapped_line_s_start",
    "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap",
];

macro_rules! pre_wrap_case {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                check_pre_wrap(stringify!($name));
            }
        )*
    };
}

pre_wrap_case!(
    pre_wrap_hard_lines,
    pre_wrap_spaces_before_a_break,
    pre_wrap_keeps_the_wrap_space,
    pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap,
    pre_wrap_cuts_in_a_run_of_spaces,
    pre_wrap_an_indented_line_cut,
    pre_wrap_an_empty_last_line,
    pre_wrap_a_line_of_spaces,
    pre_wrap_a_final_break_makes_no_line,
    pre_wrap_a_final_blank_line_is_a_line,
    pre_wrap_final_spaces_after_a_break_are_a_line,
    pre_wrap_final_spaces_hang,
    pre_wrap_final_spaces_and_a_break,
    pre_wrap_a_final_line_of_spaces_fits,
    pre_wrap_a_tab,
    pre_wrap_a_tab_before_a_break,
    pre_wrap_a_line_too_long_before_its_break,
    pre_wrap_a_run_wider_than_the_box,
    hook_reason_at_the_chat_width,
    pre_wrap_tabs_set_at_8_columns,
    pre_wrap_a_tab_on_a_wrapped_line,
    pre_wrap_a_tab_hangs_at_the_wrap,
    pre_wrap_two_tabs_after_a_stop,
    pre_wrap_a_url_breaks_after_its_query,
    pre_wrap_a_path_breaks_after_its_dashes,
    pre_wrap_pipes_and_equals_do_not_break,
    pre_wrap_a_lone_cr_is_no_line_break,
    pre_wrap_crlf_ends_a_line,
    pre_wrap_a_lone_cr_blocks_a_break,
    hook_reason_with_tabs_at_the_chat_width,
    pre_wrap_a_tab_stops_from_its_wrapped_line_s_start,
    pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap,
);

fn names(json: &str) -> Vec<String> {
    golden(json)["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn every_golden_case_has_its_test() {
    assert_eq!(names(NORMAL), CASES);
    assert_eq!(names(PRE_WRAP), PRE_WRAP_CASES);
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
    ends(
        "schedule_loop_prompt_at_the_aside_width",
        "report back with a shor\u{2026}",
    );
    // U36c2h: a `\r` in `normal` is white space: a wrap's (the second line
    // starts with the collapsed "\r "), and a space between two words.
    assert_eq!(
        last("a_lone_cr_is_a_space").as_deref(),
        Some("\r writes a summary of what changed\rto\u{2026}")
    );
}

/// The pre-wrap golden in words: the spaces that end the third line stay
/// before the "…", and a blank line or a line of spaces after it is a
/// line.
#[test]
fn the_pre_wrap_golden_reads_as_chromium_drew_it() {
    let last = |name: &str| pre_wrap_case(name).drawn_last_line;
    let is = |name: &str, want: &str| {
        assert_eq!(last(name).as_deref(), Some(want), "{name}");
    };
    is("pre_wrap_hard_lines", "line 3 of the trace\u{2026}");
    is("pre_wrap_spaces_before_a_break", "third line   \u{2026}");
    is(
        "pre_wrap_keeps_the_wrap_space",
        "not find its token error: the \u{2026}",
    );
    is(
        "pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap",
        &format!("error: missing token{}\u{2026}", " ".repeat(10)),
    );
    is(
        "pre_wrap_cuts_in_a_run_of_spaces",
        &format!("key:{}\u{2026}", " ".repeat(26)),
    );
    is(
        "pre_wrap_an_indented_line_cut",
        "(/Users/me/project/hooks/check\u{2026}",
    );
    is("pre_wrap_an_empty_last_line", "\u{2026}");
    is("pre_wrap_a_line_of_spaces", "      \u{2026}");
    is("pre_wrap_a_final_blank_line_is_a_line", "three\u{2026}");
    is(
        "pre_wrap_final_spaces_after_a_break_are_a_line",
        "three\u{2026}",
    );
    is("pre_wrap_a_tab", "\tindented by a tab\u{2026}");
    is("pre_wrap_a_tab_before_a_break", "third\t\u{2026}");
    is(
        "pre_wrap_a_line_too_long_before_its_break",
        "abcdefghijklmnopqrstuvwxyz0123\u{2026}",
    );
    is(
        "pre_wrap_a_run_wider_than_the_box",
        &format!("ab{}\u{2026}", " ".repeat(28)),
    );
    // U36c2e: tab stops every 8 columns from the line's start (a line
    // after a soft wrap too); a tab that hangs past the box at a wrap is
    // cut like the spaces that end a line.
    is(
        "pre_wrap_tabs_set_at_8_columns",
        "ab\tcdef\tgh\tij \u{2026}",
    );
    is("pre_wrap_a_tab_on_a_wrapped_line", "ab\tcd efgh\u{2026}");
    is(
        "pre_wrap_a_tab_hangs_at_the_wrap",
        "abcdefghijklmnopqrstuvwxyz012\u{2026}",
    );
    is("pre_wrap_two_tabs_after_a_stop", "abcdefgh\t\tij\u{2026}");
    // U36c2f: no break after "/" or "." ("see " and "  at " are lines of
    // their own), nor around "|" and "=".
    is("pre_wrap_a_url_breaks_after_its_query", "see \u{2026}");
    is("pre_wrap_a_path_breaks_after_its_dashes", "  at \u{2026}");
    is(
        "pre_wrap_pipes_and_equals_do_not_break",
        "key=value|other=thing|third=en\u{2026}",
    );
    // U36c2h: a lone "\r" is no line break, nor a break opportunity; a
    // "\r\n" keeps its "\r" (it takes no room) before the "…".
    is("pre_wrap_a_lone_cr_is_no_line_break", "more\u{2026}");
    is("pre_wrap_crlf_ends_a_line", "three\r\u{2026}");
    is(
        "pre_wrap_a_lone_cr_blocks_a_break",
        "abcdefghijklmnopqrstu-\rvwxyzabc\u{2026}",
    );
    // A Go trace at the chat's width: its tab-indented path breaks after a
    // "-", not after a "/".
    is(
        "hook_reason_with_tabs_at_the_chat_width",
        "\t/Users/me/projects/claudius-hooks/pre-tool-\u{2026}",
    );
    // A tab on a line that starts at a soft wrap: its stop is one column
    // on from that line's 23 letters (from the hard line's start it would
    // be two, and "abcdefg" would not fit).
    is(
        "pre_wrap_a_tab_stops_from_its_wrapped_line_s_start",
        "abcdefghijklmnopqrstuvw\tabcdef\u{2026}",
    );
    is(
        "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap",
        "more\u{2026}",
    );
    let lines = |name: &str| {
        let c = pre_wrap_case(name);
        c.lines
            .iter()
            .map(|l| c.text[l.clone()].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lines("pre_wrap_a_url_breaks_after_its_query")[3],
        "https://example.com/docs/hooks/configure?"
    );
    assert_eq!(
        lines("pre_wrap_a_path_breaks_after_its_dashes")[3],
        "/usr/local/lib/node_modules/some-"
    );
    assert_eq!(
        lines("pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap")[1],
        "abcdefghijklmnopqrstuvw\tabcdefg "
    );
    assert_eq!(
        lines("pre_wrap_a_lone_cr_is_no_line_break")[0],
        "10%\r50%\r100%\n"
    );
    for name in [
        "pre_wrap_a_final_break_makes_no_line",
        "pre_wrap_final_spaces_hang",
        "pre_wrap_final_spaces_and_a_break",
        "pre_wrap_a_final_line_of_spaces_fits",
    ] {
        assert_eq!(last(name), None, "{name}");
        assert_eq!(pre_wrap_case(name).box_height, Some(60.), "{name}");
    }
}

/// The normal rule on the pre-wrap golden: it drops the spaces (and tabs,
/// and a `\r`) that end the last line, so its "…" comes too soon after a
/// break's spaces, a wrap's, a run cut in two and a line of spaces; and it
/// reads a final blank line or line of spaces as no text, so it draws no
/// "…". It agrees on the rest.
#[test]
fn the_normal_rule_misses_pre_wrap() {
    let mut missed = Vec::new();
    for name in PRE_WRAP_CASES {
        let c = pre_wrap_case(name);
        let (_, cut, last) = rule(&c, Spaces::Normal);
        if (cut, last.as_ref()) != (c.keep.is_some(), c.drawn_last_line.as_ref()) {
            missed.push(*name);
        }
    }
    assert_eq!(
        missed,
        [
            "pre_wrap_spaces_before_a_break",
            "pre_wrap_keeps_the_wrap_space",
            "pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap",
            "pre_wrap_a_line_of_spaces",
            "pre_wrap_a_final_blank_line_is_a_line",
            "pre_wrap_final_spaces_after_a_break_are_a_line",
            "pre_wrap_a_tab_before_a_break",
            "pre_wrap_a_run_wider_than_the_box",
            "hook_reason_at_the_chat_width",
            "pre_wrap_tabs_set_at_8_columns",
            "pre_wrap_a_url_breaks_after_its_query",
            "pre_wrap_a_path_breaks_after_its_dashes",
            "pre_wrap_crlf_ends_a_line",
        ]
    );
}

#[test]
fn white_space_after_the_last_line_is_no_more_text() {
    let n = Spaces::Normal;
    let text = "one\ntwo\n \t\n";
    let lines = visual_lines(text, &[]);
    // A trailing `\n` ends a line: an empty one follows (GPUI draws it).
    assert_eq!(lines, [0..4, 4..8, 8..11, 11..11]);
    assert!(!is_cut(text, &lines, 2, n));
    assert!(is_cut(
        "one\ntwo\nx",
        &visual_lines("one\ntwo\nx", &[]),
        2,
        n
    ));
    // A no-break space is text (CSS doesn't collapse it).
    assert!(is_cut(
        "one\ntwo\n\u{a0}",
        &visual_lines("one\ntwo\n\u{a0}", &[]),
        2,
        n
    ));
    assert!(!is_cut("one", &visual_lines("one", &[]), 0, n));
}

/// What a box lays out of its text's end (`laid_out`): all of the white
/// space in `normal`; in `pre-wrap`, its last `\n` and the spaces and tabs
/// after its last line's words, but not a line of spaces or a blank line.
#[test]
fn the_white_space_at_the_end_that_makes_no_line() {
    let n = |t| laid_out(t, Spaces::Normal);
    assert_eq!(n("one\ntwo \t\n\n"), "one\ntwo");
    assert_eq!(n("  "), "");
    let p = |t| laid_out(t, Spaces::PreWrap);
    assert_eq!(p("one\ntwo\n"), "one\ntwo");
    assert_eq!(p("one\ntwo\n\n"), "one\ntwo\n");
    assert_eq!(p("one\ntwo \t "), "one\ntwo");
    assert_eq!(p("one\ntwo  \n"), "one\ntwo");
    assert_eq!(p("one\n   "), "one\n   ");
    assert_eq!(p("one\n   \n"), "one\n   ");
    assert_eq!(p("   "), "   ");
    assert_eq!(p("\u{a0}"), "\u{a0}");
    assert_eq!(p(""), "");
    // A pre-wrap box past its lines is cut whatever its last line holds.
    let text = p("one\ntwo\n\n");
    assert!(is_cut(text, &visual_lines(text, &[]), 2, Spaces::PreWrap));
    assert!(!is_cut(text, &visual_lines(text, &[]), 2, Spaces::Normal));
}

#[test]
fn an_unbounded_line_keeps_its_words() {
    // No width known: the "…" follows the line's words (in pre-wrap, its
    // spaces too).
    let text = "ab cd \nef";
    let x = |b| b as f32;
    let g = [1, 2, 3, 4, 5, 6, 7];
    let keep = last_line_keep(text, 0..7, f32::INFINITY, 5., &g, x, Spaces::Normal);
    assert_eq!(&text[..keep], "ab cd");
    let keep = last_line_keep(text, 0..7, f32::INFINITY, 5., &g, x, Spaces::PreWrap);
    assert_eq!(&text[..keep], "ab cd ");
}

/// U36c2c's breaker on the pre-wrap golden, apart from GPUI's shaping:
/// each hard line of what the box lays out, wrapped by [`wrap_line_by`]
/// at the case's width with Geist Mono's 6.3 px column a char (a `\r`
/// takes none) and each tab at its [`tab_stop`] from its line's start
/// ([`line_advance`]), starts its lines where Chromium did, in every case.
/// A wrap's space, and a run of spaces at a wrap, hang
/// (`pre_wrap_keeps_the_wrap_space`,
/// `pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap`); blank lines and lines
/// of spaces are lines. Before U36c2f, UAX #14 broke after the "/" of
/// "(/Users/me/" where Chromium breaks before the "("
/// (`pre_wrap_an_indented_line_cut`), and the tab cases were left out.
#[test]
fn wrap_line_breaks_the_pre_wrap_golden_as_chromium() {
    const COLUMN: f32 = 6.3;
    let all = names(PRE_WRAP);
    let mut differ = Vec::new();
    for name in &all {
        let c = pre_wrap_case(name);
        let (text, lines) = laid_out_lines(&c);
        let chromium: Vec<usize> = lines.iter().map(|l| l.start).collect();
        let mut ours = Vec::new();
        let mut at = 0;
        for hard in text.split('\n') {
            let x = |i: usize| COLUMN * hard[..i].chars().filter(|&c| c != '\r').count() as f32;
            ours.extend(
                wrap_line_by(hard, c.width, |r| line_advance(hard, r, x, COLUMN))
                    .into_iter()
                    .map(|(r, _)| at + r.start),
            );
            at += hard.len() + 1;
        }
        if ours != chromium {
            differ.push((name.clone(), ours, chromium));
        }
    }
    assert_eq!(all.len(), 32, "{all:?}");
    assert!(differ.is_empty(), "{differ:?}");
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

fn text_golden() -> Value {
    golden(TEXT)
}

/// U36c2f: Blink's line-break table, measured between every two printable
/// ASCII characters in six contexts (`pairs`: the text before and after
/// the pair; pre-wrap, and normal for two): [`break_opportunities`] breaks
/// between the two exactly where Chromium does, 53,016 pairs. The context
/// changes one thing: a "-" before a digit breaks only after a letter or
/// a digit.
#[test]
fn ascii_pairs_break_where_chromium_breaks() {
    let g = text_golden();
    let pairs = g["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 6);
    let (mut checked, mut wrong) = (0, Vec::new());
    for ctx in pairs {
        let (pre, post) = (ctx["pre"].as_str().unwrap(), ctx["post"].as_str().unwrap());
        let rows = ctx["rows"].as_object().unwrap();
        assert_eq!(rows.len(), 94, "{pre:?} {post:?}");
        for (a, row) in rows {
            let row = row.as_str().unwrap();
            for b in '!'..='~' {
                let text = format!("{pre}{a}{b}{post}");
                let ours = break_opportunities(&text).contains(&(pre.len() + a.len()));
                if ours != row.contains(b) {
                    wrong.push(format!("{pre}{a}|{b}{post}: ours {ours}"));
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 6 * 94 * 94);
    assert!(wrong.is_empty(), "{} pairs: {wrong:?}", wrong.len());
    // The table in words: after "-" and "?", before an opening bracket
    // after some punctuation, and nowhere after "/", "." or ":".
    assert!(ascii_break('-', 'a') && ascii_break('?', 'a') && ascii_break('.', '('));
    assert!(!ascii_break('/', 'a') && !ascii_break('.', 'a') && !ascii_break(':', '/'));
    assert!(!ascii_break('a', '(') && !ascii_break('-', '/') && !ascii_break('?', ')'));
}

/// U36c2f: every opportunity Chromium has in the `sweeps` strings (stack
/// traces, a URL, ASCII punctuation, spaces before closing punctuation,
/// accented Latin, dashes and quotes, CJK, emoji, U+00A0, U+200B, and
/// U36c2h's lone `\r`s): [`break_opportunities`] has the same, and the
/// text's end.
#[test]
fn break_opportunities_are_chromium_s() {
    let g = text_golden();
    let sweeps = g["sweeps"].as_array().unwrap();
    assert_eq!(sweeps.len(), 14);
    let mut wrong = Vec::new();
    for s in sweeps {
        let text = s["text"].as_str().unwrap();
        let want: Vec<usize> = s["breaks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_u64().unwrap() as usize)
            .collect();
        let mut ours = break_opportunities(text);
        assert_eq!(ours.pop(), Some(text.len()), "{text:?}");
        if ours != want {
            wrong.push((text, ours, want));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What U36c2f changed, against UAX #14 alone (`icu_segmenter`, as the
/// clamp broke before, and GPUI's own wrapper until U36c2k gave it the
/// clamp's rule, `tests/gpui_wrap.rs`): UAX #14 breaks
/// after a "/" before a letter, after a "|" and after a `\r`, where
/// Chromium doesn't, and not after the spaces before a ")", where
/// Chromium does.
#[test]
fn uax14_alone_is_not_chromium_s_breaker() {
    let uax = |t: &str| -> Vec<usize> {
        LineSegmenter::new_for_non_complex_scripts(Default::default())
            .segment_str(t)
            .filter(|&b| b > 0)
            .collect()
    };
    let t = "(/Users/me/x";
    assert_eq!(uax(t), [2, 8, 11, 12]);
    assert_eq!(break_opportunities(t), [12]);
    let t = "x|y";
    assert_eq!(uax(t), [2, 3]);
    assert_eq!(break_opportunities(t), [3]);
    let t = "a ) b";
    assert_eq!(uax(t), [4, 5]);
    assert_eq!(break_opportunities(t), [2, 4, 5]);
    // UAX #14's `\r` is a mandatory break; Chromium's holds its
    // neighbours together.
    let t = "a-\rbc";
    assert_eq!(uax(t), [3, 5]);
    assert_eq!(break_opportunities(t), [5]);
}

/// U36c2e: Chromium's tab stops on every `tabs` line (Geist Mono 10.5, 11
/// and 12px, Geist 10 and 13px): the text after each tab starts at
/// [`tab_stop`] of the pen before it, within Chromium's 1/64 px rounding;
/// a stop nearer than half a space is skipped (Geist 10px: from 18.78 px
/// to 40, from 18.73 px to 20).
#[test]
fn tabs_stop_where_chromium_stops() {
    let g = text_golden();
    let tabs = g["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 39);
    let mut seen = 0;
    for t in tabs {
        let text = t["text"].as_str().unwrap();
        let space = t["space"].as_f64().unwrap() as f32;
        let x: HashMap<usize, f32> = t["x"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p[0].as_u64().unwrap() as usize,
                    p[1].as_f64().unwrap() as f32,
                )
            })
            .collect();
        for (i, _) in text.match_indices('\t') {
            let (pen, want) = (x[&i], x[&(i + 1)]);
            let got = tab_stop(pen, space);
            assert!(
                (got - want).abs() <= 1. / 64.,
                "{text:?} at {pen}: Chromium {want}, ours {got}"
            );
            seen += 1;
        }
    }
    assert_eq!(seen, 42);
}

#[test]
fn a_tab_stops_every_8_spaces_from_the_line_s_start() {
    assert_eq!(TAB_SIZE, 8.);
    // Geist Mono 10.5px: 6.3 px a space, a stop every 50.4 px.
    assert!((tab_stop(0., 6.3) - 50.4).abs() < 1e-4);
    assert!((tab_stop(12.6, 6.3) - 50.4).abs() < 1e-4);
    assert!((tab_stop(50.4, 6.3) - 100.8).abs() < 1e-4);
    // Geist 10px: 2.5 px a space; half a space short of a stop moves on.
    assert_eq!(tab_stop(18.7, 2.5), 20.);
    assert_eq!(tab_stop(18.8, 2.5), 40.);
    assert_eq!(tab_stop(5., 0.), 5.);
    // From the line's start: "abcdefghij\tx" at 10 px a char, 10 px a
    // space (a stop every 80 px) sets the "x" at 160 from byte 0, at 80
    // from byte 5 (a line that starts there).
    let text = "abcdefghij\tx";
    let x = |i: usize| i as f32 * 10.;
    assert_eq!(line_advance(text, 0..text.len(), x, 10.), 170.);
    assert_eq!(line_advance(text, 5..text.len(), x, 10.), 90.);
    assert_eq!(line_advance(text, 5..10, x, 10.), 50.);
    // A line without a tab is its shaped advance.
    assert_eq!(line_advance("abc", 1..3, x, 10.), 20.);
}

/// [`wrap_line_by`] measures each candidate line from its own start, so a
/// tab on a line that starts at a soft wrap stops 8 columns from there
/// (golden `pre_wrap_a_tab_on_a_wrapped_line`); a tab that ends a line
/// hangs (golden `pre_wrap_a_tab_hangs_at_the_wrap`).
#[test]
fn wrap_line_by_sets_tabs_from_each_line_s_start() {
    let text = "abcdefghij ab\tcd";
    let x = |i: usize| i as f32 * 10.;
    let lines: Vec<(&str, f32)> = wrap_line_by(text, 105., |r| line_advance(text, r, x, 10.))
        .into_iter()
        .map(|(r, w)| (&text[r], w))
        .collect();
    // "ab" 20, the tab to 80, "cd" to 100: it fits 105 from its own line's
    // start (from the hard line's, the tab would stop at 160).
    assert_eq!(lines, [("abcdefghij ", 100.), ("ab\tcd", 100.)]);
    let text = "abcdefgh\tx";
    let lines: Vec<&str> = wrap_line_by(text, 85., |r| line_advance(text, r, x, 10.))
        .into_iter()
        .map(|(r, _)| &text[r])
        .collect();
    assert_eq!(lines, ["abcdefgh\t", "x"]);
}

#[test]
fn shared_breaker_keeps_hard_breaks_and_utf8_byte_offsets() {
    // The clamp splits hard lines first. GPUI may pass the entire string.
    assert!(break_opportunities("").is_empty());
    assert_eq!(break_opportunities("é\n\nx-1"), [3, 4, 6, 7]);
    assert_eq!(break_opportunities("a/b\n  c"), [4, 6, 7]);
}
