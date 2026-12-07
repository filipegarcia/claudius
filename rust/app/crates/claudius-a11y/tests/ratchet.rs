//! The raw-`.on_click(` ratchet (U22c): per crate under `rust/app/crates`,
//! the clickable elements that are neither [`claudius_a11y::Pressable`] nor a
//! gpui-base control, against the checked-in [`CEILING`]. A count may only
//! fall: when a crate's count rises above its row, this fails. New native UI
//! uses `pressable` (or a gpui-base control), so VoiceOver and the keyboard
//! reach it.
//!
//! **The matcher** is a source scan, deliberately simple:
//! 1. Each crate's `src/**/*.rs` (not its tests or examples). Lines whose
//!    first non-blank characters are `//` (comments, docs) are skipped.
//! 2. Every `.on_click(` is a click site.
//! 3. Its element is the nearest element constructor before it in the file:
//!    `div()`, `h_flex()`, `v_flex()`, or a gpui-base control's
//!    `Name::new(` ([`CONTROLS`]).
//! 4. The site is raw unless that constructor is a gpui-base control, or
//!    `.pressable(` appears between the constructor and the `.on_click(`.
//!
//! So `div().id(..).pressable(..).on_click(..)` counts 0 and
//! `div().id(..).on_click(..)` counts 1. A helper that builds the pressable
//! elsewhere (`chip(..).on_click(..)`) is matched against whatever
//! constructor precedes the call: put `.pressable(` in the chain that adds
//! the `.on_click(` and it is certain to count 0.
//!
//! When a crate's count falls, lower its row (the failure of a later rise
//! is only as strict as the table). A crate missing from the table has a
//! ceiling of 0.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The counts on 2026-12-07 (U22c), the clone of HEAD plus the pages then
/// waiting to merge. Lower a row when its crate's count falls.
const CEILING: &[(&str, usize)] = &[
    ("claudius-agents-page", 10),
    ("claudius-app", 105),
    ("claudius-assets", 9),
    ("claudius-chat", 38),
    ("claudius-community", 42),
    ("claudius-composer", 21),
    ("claudius-cost", 15),
    ("claudius-dialog", 1),
    ("claudius-doctor", 4),
    ("claudius-file-permissions", 3),
    ("claudius-files", 20),
    ("claudius-git", 44),
    ("claudius-hooks", 12),
    ("claudius-keybindings", 5),
    ("claudius-mcp", 13),
    ("claudius-memory", 12),
    ("claudius-notifications", 6),
    ("claudius-overlays", 5),
    ("claudius-panels", 29),
    ("claudius-permissions", 10),
    ("claudius-plugins", 14),
    ("claudius-prompts", 37),
    ("claudius-release-notes", 8),
    ("claudius-schedule", 14),
    ("claudius-select", 1),
    ("claudius-skills", 8),
    ("claudius-status", 26),
    ("claudius-usage", 21),
    ("claudius-workspace-page", 11),
    ("claudius-workspaces-ui", 38),
];

/// gpui-base's controls (keyboard reachable, with their own roles): their
/// `.on_click(` isn't raw.
const CONTROLS: &[&str] = &[
    "Button", "Checkbox", "Link", "ListItem", "Radio", "Select", "Switch", "Tab", "Toggle",
];

/// Element constructors, with their byte offset and whether they are a
/// gpui-base control.
fn constructors(text: &str) -> Vec<(usize, bool)> {
    let mut found = Vec::new();
    for plain in ["div()", "h_flex()", "v_flex()"] {
        for (at, _) in text.match_indices(plain) {
            if word_start(text, at) {
                found.push((at, false));
            }
        }
    }
    for control in CONTROLS {
        let needle = format!("{control}::new(");
        for (at, _) in text.match_indices(&needle) {
            if word_start(text, at) {
                found.push((at, true));
            }
        }
    }
    found.sort_unstable();
    found
}

/// Whether `text[at..]` starts a word (`div()` but not `subdiv()`).
fn word_start(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
}

/// The raw `.on_click(` sites in one file's source (see the module docs).
fn raw_on_clicks(source: &str) -> usize {
    let text: String = source
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("//") {
                ""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let ctors = constructors(&text);
    text.match_indices(".on_click(")
        .filter(|(at, _)| match ctors.iter().rev().find(|(c, _)| c < at) {
            Some((_, true)) => false,
            Some((c, false)) => !text[*c..*at].contains(".pressable("),
            None => true,
        })
        .count()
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

/// Every crate under `rust/app/crates` with its raw count.
fn counts() -> BTreeMap<String, usize> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut counts = BTreeMap::new();
    for e in fs::read_dir(crates).unwrap().flatten() {
        let src = e.path().join("src");
        if !src.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        rs_files(&src, &mut files);
        let n = files
            .iter()
            .map(|f| raw_on_clicks(&fs::read_to_string(f).unwrap()))
            .sum();
        counts.insert(e.file_name().to_string_lossy().into_owned(), n);
    }
    counts
}

#[test]
fn no_crate_has_more_raw_on_clicks_than_its_ceiling() {
    let counts = counts();
    assert!(
        counts.len() > 20 && counts.contains_key("claudius-app"),
        "the scan finds the app's crates: {counts:?}"
    );
    let ceiling: BTreeMap<&str, usize> = CEILING.iter().copied().collect();
    let mut over = Vec::new();
    let mut fell = Vec::new();
    for (krate, &n) in &counts {
        let max = ceiling.get(krate.as_str()).copied().unwrap_or(0);
        if n > max {
            over.push(format!("{krate}: {n} raw .on_click( (ceiling {max})"));
        } else if n < max {
            fell.push(format!("    (\"{krate}\", {n}),"));
        }
    }
    if !fell.is_empty() {
        eprintln!(
            "raw .on_click( counts fell; lower these rows:\n{}",
            fell.join("\n")
        );
    }
    assert!(
        over.is_empty(),
        "raw .on_click( sites rose. Make the new clickable elements \
         `.pressable(role, label, theme)` (claudius-a11y) or gpui-base controls:\n{}",
        over.join("\n")
    );
}

#[test]
fn a_plain_clickable_div_counts() {
    let src = r#"
        fn f() -> impl IntoElement {
            div().id("x").on_click(|_, _, _| {})
        }
    "#;
    assert_eq!(raw_on_clicks(src), 1);
}

#[test]
fn a_pressable_does_not() {
    let src = r#"
        div()
            .id("x")
            .pressable(Role::Button, "X", theme)
            .on_click(|_, _, _| {})
    "#;
    assert_eq!(raw_on_clicks(src), 0);
}

#[test]
fn only_the_nearest_constructor_counts() {
    // The pressable belongs to the first div; the second's click is raw.
    let src = r#"
        div().id("a").pressable(Role::Button, "A", t).on_click(a)
            .child(h_flex().id("b").on_click(b))
            .child(v_flex().id("c").pressable(Role::Tab, "C", t).on_click(c))
    "#;
    assert_eq!(raw_on_clicks(src), 1);
}

#[test]
fn a_gpui_base_control_does_not_count() {
    let src = r#"
        Button::new("save").label("Save").on_click(save)
        Checkbox::new("c").on_click(c)
        Switch::new("s").checked(true).on_click(s)
    "#;
    assert_eq!(raw_on_clicks(src), 0);
}

#[test]
fn comments_and_lookalikes_are_ignored() {
    let src = r#"
        // div().id("x").on_click(f)
        /// Call `.on_click(` on it.
        subdiv().on_click(f)
    "#;
    // `subdiv()` isn't `div()`: there is no constructor, so it counts.
    assert_eq!(raw_on_clicks(src), 1);
    assert_eq!(raw_on_clicks("    // .on_click(\n"), 0);
}

#[test]
fn a_click_with_no_constructor_before_it_counts() {
    assert_eq!(raw_on_clicks("chip(id).on_click(f)"), 1);
}

#[test]
fn a_custom_constructor_is_not_a_gpui_base_control() {
    // `Vec::new(` and friends aren't elements: the nearest is the div.
    let src = r#"div().id("x").child(Vec::new()).on_click(f)"#;
    assert_eq!(raw_on_clicks(src), 1);
}

#[test]
fn a_lookalike_of_a_control_is_not_one() {
    // `MyButton` isn't gpui-base's `Button`: no constructor, so it counts.
    assert_eq!(raw_on_clicks(r#"MyButton::new("x").on_click(f)"#), 1);
    assert_eq!(raw_on_clicks(r#"Button::new("x").on_click(f)"#), 0);
}
