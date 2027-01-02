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
//!    `div()`, `h_flex()`, `v_flex()`, a gpui-base control's `Name::new(`
//!    ([`CONTROLS`]), or a helper `name(` allowlisted for that crate in
//!    [`PRESSABLE_HELPERS`].
//! 4. The site is raw unless that constructor is a gpui-base control or
//!    allowlisted pressable helper, or `.pressable(` (or
//!    `.pressable_or_disabled(`, whose caller wires the click only while it
//!    is enabled) appears between the constructor and the `.on_click(`.
//!
//! So `div().id(..).pressable(..).on_click(..)` counts 0 and
//! `div().id(..).on_click(..)` counts 1. A helper that builds the pressable
//! elsewhere (`chip(..).on_click(..)`) is counted as raw unless `chip` is
//! allowlisted for that crate in [`PRESSABLE_HELPERS`]; otherwise, put
//! `.pressable(` in the chain that adds the `.on_click(` and it is certain to
//! count 0.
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
    ("claudius-agents-page", 0),
    // 1: the window titlebar's drag-region double-click (`ui.rs`, not a control).
    ("claudius-app", 1),
    ("claudius-assets", 0),
    // 4 (U21p11, 2026-12-26): adds the inline code chip's pointer click
    // (`view/inline_code_view.rs`); the block's a11y plan carries its link
    // node, so a `.pressable` would put a second one in the tree.
    ("claudius-chat", 4),
    ("claudius-community", 1),
    ("claudius-composer", 0),
    ("claudius-cost", 0),
    ("claudius-dialog", 0),
    ("claudius-doctor", 0),
    ("claudius-file-permissions", 0),
    ("claudius-files", 0),
    ("claudius-git", 0),
    ("claudius-hooks", 0),
    ("claudius-keybindings", 0),
    ("claudius-mcp", 0),
    ("claudius-memory", 0),
    ("claudius-notifications", 0),
    ("claudius-overlays", 1),
    ("claudius-panels", 0),
    // 1 (GF574, 2027-01-02): a checkbox's `<label>` (`view.rs` `label`). The
    // box in it is the pressable; the label only passes a pointer's click on.
    ("claudius-permissions", 1),
    ("claudius-plugins", 0),
    ("claudius-prompts", 3),
    ("claudius-release-notes", 0),
    ("claudius-schedule", 0),
    ("claudius-select", 0),
    ("claudius-skills", 0),
    ("claudius-status", 0),
    ("claudius-usage", 0),
    ("claudius-workspace-page", 0),
    ("claudius-workspaces-ui", 1),
];

/// gpui-base's controls (keyboard reachable, with their own roles): their
/// `.on_click(` isn't raw.
const CONTROLS: &[&str] = &[
    "Button", "Checkbox", "Link", "ListItem", "Radio", "Select", "Switch", "Tab", "Toggle",
];

/// Per-crate allowlist of helper functions that build a `.pressable(..)`
/// internally and return it for the caller to chain `.on_click(` (U22c2).
/// Each entry is `(crate_name, &[helper_name, ...])`, matched as `name(` at a
/// word boundary (excluding `fn name(` definitions). Only add a helper after
/// verifying that every returned element sets `.pressable(` (or
/// `.pressable_or_disabled(`, when its callers add the click only while it
/// is enabled); never allowlist a plain layout helper.
const PRESSABLE_HELPERS: &[(&str, &[&str])] = &[
    // `view.rs` `clear_button`: the search boxes' clear buttons (U21p13n3).
    ("claudius-files", &["clear_button"]),
    ("claudius-prompts", &["button", "icon_button"]),
];

/// Look up the allowlisted pressable helper names for `krate`.
fn helpers_for<'a>(allowlist: &'a [(&str, &'a [&'a str])], krate: &str) -> &'a [&'a str] {
    allowlist
        .iter()
        .find_map(|&(name, helpers)| (name == krate).then_some(helpers))
        .unwrap_or(&[])
}

/// Element constructors, with their byte offset and whether they are already
/// accessible (a gpui-base control or an allowlisted pressable helper).
fn constructors(text: &str, helpers: &[&str]) -> Vec<(usize, bool)> {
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
    for helper in helpers {
        if helper.is_empty() {
            continue;
        }
        let needle = format!("{helper}(");
        for (at, _) in text.match_indices(&needle) {
            if word_start(text, at) && !is_fn_def(text, at) {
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

/// Whether `text[at..]` is immediately preceded by the `fn` keyword (a function
/// definition like `fn chip(` rather than a call `chip(`).
fn is_fn_def(text: &str, at: usize) -> bool {
    let before = text[..at].trim_end();
    before.strip_suffix("fn").is_some_and(|prefix| {
        prefix
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

/// The raw `.on_click(` sites in one file's source, crediting `helpers` as
/// accessible constructors (see the module docs).
fn raw_on_clicks_with_helpers(source: &str, helpers: &[&str]) -> usize {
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
    let ctors = constructors(&text, helpers);
    text.match_indices(".on_click(")
        .filter(|(at, _)| match ctors.iter().rev().find(|(c, _)| c < at) {
            Some((_, true)) => false,
            Some((c, false)) => {
                let chain = &text[*c..*at];
                !(chain.contains(".pressable(") || chain.contains(".pressable_or_disabled("))
            }
            None => true,
        })
        .count()
}

/// The raw `.on_click(` sites in one file's source with no crate-specific
/// pressable helpers.
fn raw_on_clicks(source: &str) -> usize {
    raw_on_clicks_with_helpers(source, &[])
}

/// The raw `.on_click(` sites in one file's source for `krate`, using
/// `allowlist` to resolve its pressable helpers.
fn raw_on_clicks_in_crate(allowlist: &[(&str, &[&str])], krate: &str, source: &str) -> usize {
    raw_on_clicks_with_helpers(source, helpers_for(allowlist, krate))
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
        let krate = e.file_name().to_string_lossy().into_owned();
        let n = files
            .iter()
            .map(|f| {
                raw_on_clicks_in_crate(PRESSABLE_HELPERS, &krate, &fs::read_to_string(f).unwrap())
            })
            .sum();
        counts.insert(krate, n);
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
fn a_pressable_or_disabled_does_not() {
    // `<button disabled>`: the click is wired only while it is enabled.
    let src = r#"
        div()
            .id("x")
            .pressable_or_disabled(!ok, Role::Button, "X", theme)
            .when(ok, |d| d.on_click(|_, _, _| {}))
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

#[test]
fn allowlisted_helper_is_credited_only_in_its_crate() {
    let allowlist: &[(&str, &[&str])] = &[("claudius-chat", &["chip"])];
    let src = r#"
        chip(id).on_click(f)
        self.chip(id).on_click(g)
        ui::chip(id).on_click(h)
    "#;
    assert_eq!(raw_on_clicks_in_crate(allowlist, "claudius-chat", src), 0);
    assert_eq!(raw_on_clicks_in_crate(allowlist, "claudius-app", src), 3);
}

#[test]
fn allowlisted_helper_does_not_excuse_raw_div_or_lookalikes() {
    let allowlist: &[(&str, &[&str])] = &[("claudius-chat", &["chip"])];
    let mixed = r#"
        div().id("raw").on_click(a)
        chip("ok").on_click(b)
        div().id("raw2").on_click(e)
    "#;
    assert_eq!(raw_on_clicks_in_crate(allowlist, "claudius-chat", mixed), 2);
    assert_eq!(
        raw_on_clicks_in_crate(allowlist, "claudius-chat", r#"my_chip("x").on_click(c)"#),
        1
    );
    assert_eq!(
        raw_on_clicks_in_crate(allowlist, "claudius-chat", r#"chip_btn("x").on_click(d)"#),
        1
    );
}

#[test]
fn allowlisted_helper_fn_definition_does_not_mask_raw_click() {
    let allowlist: &[(&str, &[&str])] = &[("claudius-chat", &["chip"])];
    let src = r#"
        fn chip(id: &str) -> impl IntoElement {
            other(id).on_click(f)
        }
    "#;
    assert_eq!(raw_on_clicks_in_crate(allowlist, "claudius-chat", src), 1);
}

#[test]
fn pressable_helpers_table_has_no_duplicate_crates_or_empty_names() {
    let mut seen = std::collections::BTreeSet::new();
    for &(krate, helpers) in PRESSABLE_HELPERS {
        assert!(
            seen.insert(krate),
            "duplicate crate in PRESSABLE_HELPERS: {krate}"
        );
        for &helper in helpers {
            assert!(
                !helper.is_empty(),
                "empty helper name in PRESSABLE_HELPERS for {krate}"
            );
        }
    }
}

/// The lines of code (not comments) of every crate's `src` that `refused`
/// names, as `file:line`.
fn lines_where(refused: impl Fn(&str) -> bool) -> Vec<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for e in fs::read_dir(crates).unwrap().flatten() {
        rs_files(&e.path().join("src"), &mut files);
    }
    assert!(files.len() > 100, "the scan finds the crates");
    let mut found = Vec::new();
    for f in files {
        for (n, line) in fs::read_to_string(&f).unwrap().lines().enumerate() {
            if !line.trim_start().starts_with("//") && refused(line) {
                // One spelling on Windows too.
                let at = f.strip_prefix(crates).unwrap().display().to_string();
                let at = at.replace('\\', "/");
                found.push(format!("{at}:{}", n + 1));
            }
        }
    }
    found.sort();
    found
}

/// GF839: a repeating GPUI animation draws the whole window at the screen's
/// rate for as long as it shows.
#[test]
fn no_animation_without_end_draws_the_window() {
    let found = lines_where(|line| line.contains(".repeat()"));
    assert!(
        found.is_empty(),
        "use `claudius_gpui_theme::motion::{{pulse, spin}}`:\n{}",
        found.join("\n")
    );
}

/// GF927: macOS speaks the value of an alert or a status, never its name, so
/// both are made with the text they say.
#[test]
fn every_message_is_made_with_its_text() {
    let found = lines_where(|line| {
        let line = line.replace("Role::AlertDialog", "");
        line.contains("Role::Alert") || line.contains("Role::Status")
    });
    let found: Vec<_> = found
        .into_iter()
        .filter(|at| !at.starts_with("claudius-a11y/"))
        .collect();
    assert!(
        found.is_empty(),
        "use `claudius_a11y::Messages::a11y_message`:\n{}",
        found.join("\n")
    );
}

/// The span of the call whose `(` is at `open`, its strings left out of the
/// count of parentheses.
fn call(text: &str, open: usize) -> std::ops::Range<usize> {
    let (mut depth, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in text[open..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return open..open + i + 1;
                }
            }
            _ => {}
        }
    }
    open..text.len()
}

/// The reads and writes of files in the tasks that `source` runs on the UI
/// thread (`cx.spawn`), not in what they hand to a background one.
fn files_in_ui_tasks(source: &str) -> Vec<String> {
    let code: Vec<&str> = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let mut code = code.join("\n");
    for off in ["background_spawn(", "background_executor()"] {
        let mut from = 0;
        while let Some(at) = code[from..].find(off).map(|i| from + i) {
            let end = match off.ends_with("()") {
                // `.spawn(…)` on the next line, or another call.
                true => code[at + off.len()..].trim_start().starts_with(".spawn("),
                false => true,
            };
            let open = at + off.len() + if off.ends_with("()") { 1 } else { 0 };
            if end && let Some(paren) = code[open - 1..].find('(').map(|i| open - 1 + i) {
                let span = call(&code, paren);
                code.replace_range(span, "");
            }
            from = at + off.len() - 1;
        }
    }
    let mut found = Vec::new();
    for start in ["cx.spawn(", "cx.spawn_in("] {
        for (at, _) in code.match_indices(start) {
            let body = &code[call(&code, at + start.len() - 1)];
            for line in body.lines() {
                let touches = ["std::fs::", ".canonicalize()", ".is_file()", ".is_dir()"];
                if touches.iter().any(|t| line.contains(t)) {
                    found.push(line.trim().to_owned());
                }
            }
        }
    }
    found
}

/// GF877: a file on a slow disk or a network folder that doesn't answer
/// stops every window while the UI thread waits for it.
#[test]
fn no_ui_task_waits_for_a_file() {
    let bad = "cx.spawn(async move |this, cx| {\n    let _ = std::fs::write(a, \"(\");\n})";
    assert_eq!(files_in_ui_tasks(bad).len(), 1);
    let good = "cx.spawn(async move |this, cx| {\n    let w = cx.background_spawn(async move { std::fs::write(a, b) });\n    cx.background_executor()\n        .spawn(async move { std::fs::read(a) })\n        .await;\n})";
    assert_eq!(files_in_ui_tasks(good), Vec::<String>::new());
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for e in fs::read_dir(crates).unwrap().flatten() {
        rs_files(&e.path().join("src"), &mut files);
    }
    let found: Vec<String> = files
        .iter()
        .flat_map(|f| {
            let lines = files_in_ui_tasks(&fs::read_to_string(f).unwrap());
            let at = f.strip_prefix(crates).unwrap().display().to_string();
            lines.into_iter().map(move |l| format!("{at}: {l}"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "read and write files in `cx.background_spawn`:\n{}",
        found.join("\n")
    );
}

/// GF870: macOS doesn't quit an app while a sheet is open on a window.
#[test]
fn no_question_is_a_system_sheet() {
    let found = lines_where(|line| line.contains("window.prompt("));
    assert!(
        found.is_empty(),
        "use `claudius_dialog`:\n{}",
        found.join("\n")
    );
}
